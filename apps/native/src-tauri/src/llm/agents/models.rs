//! Live cli model-list probes — spawn the binary's listing command,
//! parse its output into [`ModelGroup`]s, fall back to the curated
//! static rows on any failure (the every-failure-is-[] contract the
//! picker depends on). Independent of the ask-time spawn harness.
//! Every probe carries `env_path` (the login-shell capture) into the
//! child's PATH — shimmed clis exec `node` by name even when the
//! binary itself resolved absolute.

use std::future::Future;
use std::path::Path;

use serde_json::Value;

use crate::llm::{CONNECT_TIMEOUT, VALIDATE_TIMEOUT};

/// One section of a cli model listing — devin's `families` group their
/// variants under a `family_label`; every flat listing reports a single
/// `label: ""` group so the popover renders one shape for all providers.
#[derive(Clone, serde::Serialize)]
pub(crate) struct ModelGroup {
    pub label: String,
    pub models: Vec<String>,
}

/// `devin models list --format json` → family-grouped model ids for the
/// Settings listbox. Any failure → empty (the every-failure-is-[]
/// contract `model_list_available` already keeps for Ollama/compatible).
pub async fn devin_models(bin: &Path, workdir: &str, env_path: &str) -> Vec<ModelGroup> {
    let fut = tokio::process::Command::new(bin)
        .args(["models", "list", "--format", "json"])
        .env("PATH", env_path)
        .current_dir(workdir)
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true)
        .output();
    let Ok(Ok(o)) = tokio::time::timeout(VALIDATE_TIMEOUT, fut).await else {
        log::warn!("devin models list: timed out or spawn failed (bin {bin:?}, cwd {workdir})");
        return Vec::new();
    };
    if !o.status.success() {
        log::warn!(
            "devin models list: exit {:?} — {}",
            o.status.code(),
            String::from_utf8_lossy(&o.stderr).trim()
        );
        return Vec::new();
    }
    let Ok(v) = serde_json::from_slice::<serde_json::Value>(&o.stdout) else {
        log::warn!(
            "devin models list: unparsable json ({} bytes)",
            o.stdout.len()
        );
        return Vec::new();
    };
    let groups = parse_devin_groups(&v);
    log::info!(
        "devin models list: {} groups, {} rows",
        groups.len(),
        groups.iter().map(|g| g.models.len()).sum::<usize>()
    );
    groups
}

/// `models list --format json` → family groups. Observed shape (devin
/// 3000.x): `{"families":[{"family_label","slug","aliases":[…],
/// "variants":[{"model_uid":"swe-2-1",…}]}]}` — each family's aliases
/// (short names like `swe`/`opus`, always-latest ids devin accepts for
/// `--model`) lead its variant list. Older/alternate shapes: a bare
/// array or `{"models":[…]}` of id/name entries → one unlabeled group.
pub(crate) fn parse_devin_groups(v: &Value) -> Vec<ModelGroup> {
    if let Some(families) = v["families"].as_array() {
        return families
            .iter()
            .map(|f| {
                let label = f["family_label"]
                    .as_str()
                    .or_else(|| f["slug"].as_str())
                    .unwrap_or_default()
                    .to_string();
                let mut models: Vec<String> = f["aliases"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|a| a.as_str().map(String::from))
                    .collect();
                models.extend(
                    f["variants"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(|m| {
                            m["model_uid"]
                                .as_str()
                                .or_else(|| m["id"].as_str())
                                .or_else(|| m["name"].as_str())
                                .map(String::from)
                        }),
                );
                ModelGroup { label, models }
            })
            .filter(|g| !g.models.is_empty())
            .collect();
    }
    let models: Vec<String> = v
        .as_array()
        .or_else(|| v["models"].as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|m| {
                    m["id"]
                        .as_str()
                        .or_else(|| m["name"].as_str())
                        .map(String::from)
                })
                .collect()
        })
        .unwrap_or_default();
    if models.is_empty() {
        Vec::new()
    } else {
        vec![ModelGroup {
            label: String::new(),
            models,
        }]
    }
}

/// `opencode models` → plain `provider/model` lines (confirmed against
/// the installed binary). Any failure → empty, matching devin_models.
pub async fn opencode_models(bin: &Path, workdir: &str, env_path: &str) -> Vec<String> {
    let fut = tokio::process::Command::new(bin)
        .args(["models"])
        .env("PATH", env_path)
        .current_dir(workdir)
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true)
        .output();
    let Ok(Ok(o)) = tokio::time::timeout(VALIDATE_TIMEOUT, fut).await else {
        return Vec::new();
    };
    if !o.status.success() {
        return Vec::new();
    }
    String::from_utf8_lossy(&o.stdout)
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(String::from)
        .collect()
}

/// Curated last-resort list for `codex debug models` failures — the
/// visible slugs of the 2026-11 catalog probe. Static, so it rots; the
/// live probe is the real source and this only papers over spawn problems.
pub(crate) const CODEX_MODELS_FALLBACK: &[&str] = &["gpt-6-luna", "gpt-5.6-terra", "gpt-5.6-luna"];

/// `codex debug models` → the raw model catalog as JSON. `visibility:
/// "hide"` rows are internal/reserve slugs — dropped. `supported_in_api`
/// is deliberately ignored: a ChatGPT-authed session can use rows the API
/// cannot. Any failure → empty, matching opencode_models.
pub async fn codex_models(bin: &Path, workdir: &str, env_path: &str) -> Vec<String> {
    let fut = tokio::process::Command::new(bin)
        .args(["debug", "models"])
        .env("PATH", env_path)
        .current_dir(workdir)
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true)
        .output();
    let Ok(Ok(o)) = tokio::time::timeout(VALIDATE_TIMEOUT, fut).await else {
        return Vec::new();
    };
    if !o.status.success() {
        return Vec::new();
    }
    let Ok(v) = serde_json::from_slice::<serde_json::Value>(&o.stdout) else {
        return Vec::new();
    };
    parse_codex_models(&v)
}

/// The static-fallback selection every probe arm shares: a non-empty
/// live list wins untouched; an empty one (any failure — the probes can't
/// distinguish) yields the curated rows.
pub(crate) fn or_fallback(models: Vec<String>, fallback: &[&str]) -> Vec<String> {
    if models.is_empty() {
        fallback.iter().map(|s| s.to_string()).collect()
    } else {
        models
    }
}

/// `{models: [{slug, visibility, …}]}` → visible slugs in catalog order.
pub(crate) fn parse_codex_models(v: &Value) -> Vec<String> {
    v["models"]
        .as_array()
        .map(|arr| {
            arr.iter()
                .filter(|m| m["visibility"].as_str() != Some("hide"))
                .filter_map(|m| m["slug"].as_str().map(String::from))
                .collect()
        })
        .unwrap_or_default()
}

/// Curated last-resort rows for `pi --list-models` failures, in the
/// `provider/id` emission form the parser produces. pi's catalog is
/// auth-dependent, so no row is universal — these are exact catalog ids
/// verified against pi 1.6.1's openrouter catalog (dated rows, not
/// rolling `~` aliases) so they resolve exactly wherever openrouter is
/// authed rather than fuzzy-binding a near row.
pub(crate) const PI_MODELS_FALLBACK: &[&str] = &[
    "openrouter/anthropic/claude-sonnet-5.5",
    "openrouter/openai/gpt-5.1",
    "openrouter/google/gemini-3.1-pro-preview",
];

/// `pi --list-models` → a whitespace-aligned table with a header row
/// (`provider model context max-out thinking images`). Emitted values are
/// `<provider>/<model>` with the model column VERBATIM — a leading `~`
/// is part of pi's canonical id (its rolling-alias marker), not display
/// decoration: pi 1.6.1's `resolveModelReference` exact-matches the id
/// after the provider prefix, so stripping the tilde degrades resolution
/// to a fuzzy substring match that can bind the wrong row once dated and
/// alias rows overlap. Any failure → empty.
pub async fn pi_models(bin: &Path, workdir: &str, env_path: &str) -> Vec<ModelGroup> {
    let fut = tokio::process::Command::new(bin)
        .args(["--list-models"])
        .env("PATH", env_path)
        .current_dir(workdir)
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true)
        .output();
    let Ok(Ok(o)) = tokio::time::timeout(VALIDATE_TIMEOUT, fut).await else {
        return Vec::new();
    };
    if !o.status.success() {
        return Vec::new();
    }
    parse_pi_models(&String::from_utf8_lossy(&o.stdout))
}

/// Table text → provider groups in first-seen order. Rows must split into
/// exactly six tokens (ids and limits are all single-token); anything else
/// — header, blanks, noise — is skipped.
pub(crate) fn parse_pi_models(out: &str) -> Vec<ModelGroup> {
    let mut groups: Vec<ModelGroup> = Vec::new();
    for line in out.lines() {
        let cols: Vec<&str> = line.split_whitespace().collect();
        if cols.len() != 6 || cols[0] == "provider" {
            continue;
        }
        let (provider, model) = (cols[0], cols[1]);
        let value = format!("{provider}/{model}");
        match groups.iter_mut().find(|g| g.label == provider) {
            Some(g) => g.models.push(value),
            None => groups.push(ModelGroup {
                label: provider.to_string(),
                models: vec![value],
            }),
        }
    }
    groups
}

/// Curated last-resort rows for `gemini --list-models` failures — the
/// verified 2026-11 lineup. Same rot caveat as the other fallbacks.
pub(crate) const GEMINI_MODELS_FALLBACK: &[&str] = &[
    "auto",
    "gemini-2.5-pro",
    "gemini-3.5-flash",
    "gemini-3.1-flash-lite",
];

/// `gemini --list-models` → human-format report: unindented `id (Name)`
/// entries followed by indented `Description:`/`Context limit:` metadata.
/// Any failure → empty, matching opencode_models.
pub async fn gemini_models(bin: &Path, workdir: &str, env_path: &str) -> Vec<String> {
    let fut = tokio::process::Command::new(bin)
        .args(["--list-models"])
        .env("PATH", env_path)
        .current_dir(workdir)
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true)
        .output();
    let Ok(Ok(o)) = tokio::time::timeout(VALIDATE_TIMEOUT, fut).await else {
        return Vec::new();
    };
    if !o.status.success() {
        return Vec::new();
    }
    parse_gemini_models(&String::from_utf8_lossy(&o.stdout))
}

/// Entry lines are the unindented `<id> (<name>)` shape — the leading
/// parenthetical is what separates a model entry from the `Available …:`
/// title and from wrapped description text. The id is the first token.
pub(crate) fn parse_gemini_models(out: &str) -> Vec<String> {
    out.lines()
        .filter(|l| !l.starts_with(char::is_whitespace))
        .filter_map(|l| {
            let mut parts = l.splitn(2, '(');
            let id = parts.next()?.trim();
            let has_parens = parts.next().is_some();
            (has_parens && !id.is_empty() && !id.contains(char::is_whitespace))
                .then(|| id.to_string())
        })
        .collect()
}

/// Durable claude aliases — always emitted as the leading group, live or
/// static: they're the always-latest picks `claude --model` documents
/// ('fable', 'opus', 'sonnet' in `--help`, haiku long-established) and the
/// API never returns them.
pub(crate) const CLAUDE_ALIASES: &[&str] = &["opus", "sonnet", "haiku", "fable"];

/// Static dated ids for the no-key/offline fallback — current undated ids
/// per the public models.dev catalog of 2026-11. Rot caveat as always.
pub(crate) const CLAUDE_MODELS_FALLBACK: &[&str] = &[
    "claude-opus-5-5",
    "claude-sonnet-5-5",
    "claude-haiku-5-5",
    "claude-fable-5-2",
];

/// Real catalogs are dozens of rows at limit=100; twenty pages is far
/// past generous, so needing another means upstream pagination is broken.
const ANTHROPIC_MAX_PAGES: usize = 20;

/// `GET api.anthropic.com/v1/models` — paginated (`has_more` + `after_id=
/// <last_id>`, page size 100). Any failure mid-pagination discards the
/// whole fetch: a partial list masquerading as complete is worse than the
/// static fallback.
pub async fn anthropic_models(api_key: &str) -> Vec<String> {
    let Ok(client) = reqwest::Client::builder()
        .connect_timeout(CONNECT_TIMEOUT)
        .timeout(VALIDATE_TIMEOUT)
        .build()
    else {
        return Vec::new();
    };
    collect_anthropic_models(|after| {
        let client = &client;
        async move {
            let mut req = client
                .get("https://api.anthropic.com/v1/models")
                .header("x-api-key", api_key)
                .header("anthropic-version", "2023-06-01")
                .query(&[("limit", "100")]);
            if let Some(cursor) = &after {
                req = req.query(&[("after_id", cursor.as_str())]);
            }
            let resp = req.send().await.ok()?;
            if !resp.status().is_success() {
                return None;
            }
            resp.json::<Value>().await.ok()
        }
    })
    .await
}

/// The pagination loop, with page fetching injected so its failure
/// contract is testable without network. Broken schema, a stuck cursor,
/// or the page cap all discard the partial accumulation.
pub(crate) async fn collect_anthropic_models<F, Fut>(mut fetch_page: F) -> Vec<String>
where
    F: FnMut(Option<String>) -> Fut,
    Fut: Future<Output = Option<Value>>,
{
    let mut ids = Vec::new();
    let mut after: Option<String> = None;
    for _ in 0..ANTHROPIC_MAX_PAGES {
        let Some(body) = fetch_page(after.clone()).await else {
            return Vec::new();
        };
        match parse_anthropic_page(&body) {
            AnthropicPage::Terminal(mut page) => {
                ids.append(&mut page);
                return ids;
            }
            AnthropicPage::More(mut page, cursor) => {
                if after.as_deref() == Some(cursor.as_str()) {
                    return Vec::new();
                }
                ids.append(&mut page);
                after = Some(cursor);
            }
            AnthropicPage::Broken => return Vec::new(),
        }
    }
    Vec::new()
}

/// One `/v1/models` page, split by what pagination may do next. `Broken`
/// is any schema contradiction — missing or non-boolean `has_more`, or
/// continuation without a usable cursor — and must fail the whole fetch.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum AnthropicPage {
    Terminal(Vec<String>),
    More(Vec<String>, String),
    Broken,
}

/// One `/v1/models` page → `type:"model"` ids plus its pagination state.
/// Defensive about missing fields throughout.
pub(crate) fn parse_anthropic_page(v: &Value) -> AnthropicPage {
    let ids = v["data"]
        .as_array()
        .map(|arr| {
            arr.iter()
                .filter(|m| m["type"].as_str() == Some("model"))
                .filter_map(|m| m["id"].as_str().map(String::from))
                .collect()
        })
        .unwrap_or_default();
    match v["has_more"].as_bool() {
        Some(false) => AnthropicPage::Terminal(ids),
        Some(true) => match v["last_id"].as_str().filter(|s| !s.is_empty()) {
            Some(cursor) => AnthropicPage::More(ids, cursor.to_string()),
            None => AnthropicPage::Broken,
        },
        None => AnthropicPage::Broken,
    }
}
