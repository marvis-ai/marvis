# CLI Agent Model Lists Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Give claude-code, codex, gemini-cli, and pi real model lists in the Settings → Providers → Agents picker, sourced live from their own binaries (or the Anthropic API for claude), with curated static fallbacks — replacing today's bare free-text input.

**Architecture:** Four new fetch arms in `fetch_model_list` (`src-tauri/src/commands/providers.rs`) mirroring the existing devin/opencode pattern: resolve the agent binary, spawn a probe (`codex debug models`, `pi --list-models`, `gemini --list-models`), parse with pure functions, fall back to curated static lists on any failure. claude-code instead reuses the keystore's anthropic key against `GET api.anthropic.com/v1/models`. Everything flows through the existing `ModelListsCache` unchanged; the webview popover needs no changes — it already renders grouped/flat lists whenever groups come back non-empty.

**Tech Stack:** Rust (tauri 2, tokio, reqwest, serde_json), React/TypeScript webview catalog, bun test + cargo test.

## Global Constraints

- Spec: `docs/superpowers/specs/2026-11-28-cli-agent-model-lists-design.md` — read it first.
- Project rules in `AGENTS.md` apply: Rust errors `Result<T, String>`-style at command boundary (not needed here — no new commands), `cargo test` in `src-tauri` must stay green, webview tests in `apps/native/src/__tests__/`, run with `bun test` from `apps/native`.
- The every-failure-is-[] contract: probe failure, spawn failure, non-zero exit, parse failure, or empty output → fall back to the curated static list; if even that is empty, `[]`. Nothing is surfaced in the UI.
- The wire shape of `model_list_available` (`Vec<ModelGroup>`) is UNCHANGED.
- **Repo hazard:** the user commits concurrently on this branch. Stage ONLY files you intentionally change — never `git add -A`, never amend, never stash.
- Verified facts from research (2026-11-28, this machine): `pi --list-models` output is auth-dependent (this machine shows only openrouter rows); pi's `--model` accepts `provider/id` form; codex catalog visibility values observed are `list`/`hide`.

## Spec deviation disclosure (data-driven, in spec spirit)

While capturing fixtures after spec approval, the live `codex debug models` output showed `gpt-5.6-terra` supports a SIXTH effort level `ultra` beyond the spec-pinned `low/medium/high/xhigh/max`. Task 1 sets codex's webview `effortOptions` to the union in canonical order — `['low','medium','high','xhigh','max','ultra']` — matching the user's "list all their efforts" intent. The cost model is unchanged from the spec: a level a specific model doesn't support errors at ask time with the normal surface.

---

### Task 1: codex — probe `codex debug models` + parser + fallback + effort correction

**Files:**
- Modify: `apps/native/src-tauri/src/llm/agents.rs` — add `codex_models` + `parse_codex_models` + fallback const + tests (test module starts ~line 1465)
- Modify: `apps/native/src-tauri/src/commands/providers.rs` — add the codex arm to `fetch_model_list` (~line 600, next to the devin/opencode arms)
- Modify: `apps/native/src/lib/providers.ts` — codex entry: fix `effortOptions`, add `liveModels` + pill
- Test: `apps/native/src/__tests__/components/prefs/ProviderCard.test.tsx` — codex pill assertions

**Interfaces:**
- Consumes: `spec_for(ProviderKind::Codex)`, `resolve_binary(&entry, spec)`, `cfg.agents.entry_for("codex")`, `cfg.agents.workdir_for("codex")`, `VALIDATE_TIMEOUT` — all existing, used identically in the devin arm of `fetch_model_list`.
- Produces: `pub async fn codex_models(bin: &Path, workdir: &str) -> Vec<String>` in `llm/agents.rs` — same shape as the existing `opencode_models`.

- [ ] **Step 1: Write the failing parser tests**

In the `mod tests` block of `apps/native/src-tauri/src/llm/agents.rs` add:

```rust
    #[test]
    fn parse_codex_models_drops_hidden_and_keeps_order() {
        let v: Value = serde_json::from_str(
            r#"{"models":[
              {"slug":"gpt-reserve","visibility":"hide","supported_in_api":true},
              {"slug":"gpt-6-luna","visibility":"list","supported_in_api":true},
              {"slug":"gpt-5.6-terra","visibility":"list","supported_in_api":true},
              {"slug":"gpt-5.6-luna","visibility":"list","supported_in_api":true},
              {"slug":"codex-auto-review","visibility":"hide","supported_in_api":true}
            ]}"#,
        )
        .unwrap();
        assert_eq!(
            parse_codex_models(&v),
            vec![
                "gpt-6-luna".to_string(),
                "gpt-5.6-terra".to_string(),
                "gpt-5.6-luna".to_string()
            ]
        );
    }

    #[test]
    fn or_fallback_prefers_live_and_fills_when_empty() {
        assert_eq!(
            or_fallback(vec!["a".to_string()], &["b"]),
            vec!["a".to_string()]
        );
        assert_eq!(or_fallback(Vec::new(), &["b"]), vec!["b".to_string()]);
        assert!(or_fallback(Vec::new(), &[]).is_empty());
    }

    #[test]
    fn parse_codex_models_tolerates_missing_fields_and_bad_shapes() {
        // visibility absent means visible — only the explicit "hide" is dropped.
        let v: Value = serde_json::from_str(
            r#"{"models":[{"slug":"gpt-6-luna"},{"nope":1},"not-an-object"]}"#,
        )
        .unwrap();
        assert_eq!(parse_codex_models(&v), vec!["gpt-6-luna".to_string()]);
        assert!(parse_codex_models(&serde_json::json!({"models": null})).is_empty());
        assert!(parse_codex_models(&serde_json::json!([])).is_empty());
    }
```

- [ ] **Step 2: Run tests to verify they fail**

Run: `cd apps/native/src-tauri && cargo test parse_codex_models 2>&1 | tail -5`
Expected: FAIL — `cannot find function parse_codex_models in this scope` (compile error)

- [ ] **Step 3: Implement the parser, probe, and fallback in agents.rs**

Add next to `opencode_models` (keep the existing doc-comment style — why, not what):

```rust
/// Curated last-resort list for `codex debug models` failures — the
/// visible slugs of the 2026-11 catalog probe. Static, so it rots; the
/// live probe is the real source and this only papers over spawn problems.
pub(crate) const CODEX_MODELS_FALLBACK: &[&str] =
    &["gpt-6-luna", "gpt-5.6-terra", "gpt-5.6-luna"];

/// `codex debug models` → the raw model catalog as JSON. `visibility:
/// "hide"` rows are internal/reserve slugs — dropped. `supported_in_api`
/// is deliberately ignored: a ChatGPT-authed session can use rows the API
/// cannot. Any failure → empty, matching opencode_models.
pub async fn codex_models(bin: &Path, workdir: &str) -> Vec<String> {
    let fut = tokio::process::Command::new(bin)
        .args(["debug", "models"])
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
fn parse_codex_models(v: &Value) -> Vec<String> {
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
```

- [ ] **Step 4: Run tests to verify they pass**

Run: `cd apps/native/src-tauri && cargo test parse_codex_models 2>&1 | tail -5`
Expected: PASS — `2 passed`

- [ ] **Step 5: Wire the fetch arm in providers.rs**

In `fetch_model_list` in `apps/native/src-tauri/src/commands/providers.rs`, add this arm to the `match` BEFORE the catch-all `Some(kind)` arm (directly after the `Some(ProviderKind::Opencode)` block):

```rust
        Some(ProviderKind::Codex) => {
            let state = app.state::<AppState>();
            let (bin, workdir) = {
                let cfg = state.config.lock();
                let entry = cfg.agents.entry_for("codex");
                (
                    llm::agents::spec_for(ProviderKind::Codex)
                        .and_then(|s| llm::agents::resolve_binary(&entry, s)),
                    cfg.agents.workdir_for("codex"),
                )
            };
            let live = match bin {
                Some(bin) => llm::agents::codex_models(&bin, &workdir).await,
                None => Vec::new(),
            };
            flat(llm::agents::or_fallback(
                live,
                llm::agents::CODEX_MODELS_FALLBACK,
            ))
        }
```

Note the export chain: `codex_models` is `pub` in agents.rs; check how `devin_models` is re-exported (`llm/agents.rs` declares `pub async fn`, and `llm/mod.rs` has `pub(crate) use agents::...` or the providers.rs path uses `llm::agents::devin_models` directly — mirror exactly whatever the opencode arm uses for its call path; `CODEX_MODELS_FALLBACK` is `pub(crate)` so the same path works).

- [ ] **Step 6: Fix codex's effortOptions + live flags in the webview catalog**

In `apps/native/src/lib/providers.ts`, the codex entry currently has
`effortOptions: ['minimal', 'low', 'medium', 'high', 'xhigh']` and
`badges: ['OpenAI', 'effort']`. Change to:

```typescript
    effortOptions: ['low', 'medium', 'high', 'xhigh', 'max', 'ultra'],
    badges: ['OpenAI', 'effort', 'live models'],
    liveModels: true,
```

Rationale (leave a one-line comment above effortOptions mirroring the house why-comment style): verified against `codex debug models` on 2026-11 — `minimal` was never in the real catalog, `max`/`ultra` were missing.

- [ ] **Step 7: Update/extend webview tests**

Run `grep -rn "minimal" apps/native/src/__tests__/` — update every assertion that pins codex's old effort levels to the new six-level list. Then in `apps/native/src/__tests__/components/prefs/ProviderCard.test.tsx` extend the codex-related badge assertions: the row now carries `live models` in addition to `OpenAI`/`effort` (mirror how the devin row asserts `live models`). If no codex row render test exists, add one mirroring the pi/opencode row test — the file already has an `opencodeInstalled`/`piInstalled` fixture pattern; add `codexInstalled` with id 'codex' and assert all three pills.

- [ ] **Step 8: Verify**

Run: `cd apps/native/src-tauri && cargo test 2>&1 | tail -3` — all green
Run: `cd apps/native && bun test 2>&1 | tail -3` — all green
Run: `cd apps/native && bun run check-types 2>&1 | tail -2` — clean

- [ ] **Step 9: Commit**

```bash
git add apps/native/src-tauri/src/llm/agents.rs apps/native/src-tauri/src/commands/providers.rs apps/native/src/lib/providers.ts apps/native/src/__tests__
git commit -m "codex: live model list via debug catalog probe + corrected effort levels"
```

---

### Task 2: pi — probe `pi --list-models` + table parser + provider grouping + fallback

**Files:**
- Modify: `apps/native/src-tauri/src/llm/agents.rs` — add `pi_models` + `parse_pi_models` + fallback const + tests
- Modify: `apps/native/src-tauri/src/commands/providers.rs` — add the pi arm
- Modify: `apps/native/src/lib/providers.ts` — pi entry: add `liveModels` + pill
- Test: `apps/native/src/__tests__/components/prefs/ProviderCard.test.tsx`

**Interfaces:**
- Consumes: same binary-resolution pattern as Task 1 with `ProviderKind::Pi` / `"pi"`.
- Produces: `pub async fn pi_models(bin: &Path, workdir: &str) -> Vec<ModelGroup>` — GROUPED like `devin_models` (pi rows carry a provider column), NOT flat.

- [ ] **Step 1: Write the failing parser tests**

In the agents.rs test module:

```rust
    #[test]
    fn parse_pi_models_groups_by_provider_and_strips_tilde() {
        let out = "\
provider    model                                               context  max-out  thinking  images
openrouter  ~anthropic/claude-fable-latest                      1M       128K     yes       yes
openrouter  openai/gpt-4.1                                      1.0M     32.8K    no        yes
minimax     MiniMax-M3.1-Flash                                  200K     128K     yes       no
";
        let groups = parse_pi_models(out);
        assert_eq!(groups.len(), 2);
        assert_eq!(groups[0].label, "openrouter");
        assert_eq!(
            groups[0].models,
            vec![
                "openrouter/anthropic/claude-fable-latest".to_string(),
                "openrouter/openai/gpt-4.1".to_string()
            ]
        );
        assert_eq!(groups[1].label, "minimax");
        assert_eq!(
            groups[1].models,
            vec!["minimax/MiniMax-M3.1-Flash".to_string()]
        );
    }

    #[test]
    fn parse_pi_models_skips_malformed_and_blank_lines() {
        let out = "\
provider    model     context  max-out  thinking  images

openrouter  short
openrouter  openai/gpt-4.1  1.0M  32.8K  no  yes
garbage line with no structure at all
";
        let groups = parse_pi_models(out);
        assert_eq!(groups.len(), 1);
        assert_eq!(
            groups[0].models,
            vec!["openrouter/openai/gpt-4.1".to_string()]
        );
        assert!(parse_pi_models("").is_empty());
        assert!(parse_pi_models("provider  model  context  max-out  thinking  images\n").is_empty());
    }
```

- [ ] **Step 2: Run tests to verify they fail**

Run: `cd apps/native/src-tauri && cargo test parse_pi_models 2>&1 | tail -5`
Expected: FAIL — compile error, function not found

- [ ] **Step 3: Implement the parser, probe, and fallback in agents.rs**

```rust
/// Curated last-resort rows for `pi --list-models` failures, in the
/// `provider/id` emission form the parser produces. pi is
/// provider-agnostic; one flagship per major provider keeps the picker
/// usable offline without pretending to know pi's full catalog.
pub(crate) const PI_MODELS_FALLBACK: &[&str] = &[
    "anthropic/claude-sonnet-4-5",
    "openai/gpt-5.2",
    "google/gemini-3-pro",
];

/// `pi --list-models` → a whitespace-aligned table with a header row
/// (`provider model context max-out thinking images`). Emitted values are
/// `<provider>/<model>` — the form pi's own `--model` flag resolves
/// (verified 2026-11-28: pi's pattern matching treats the combined form
/// as canonical). The `~` alias/latest display marker is stripped — the
/// unmarked form is what `--model` expects. Any failure → empty.
pub async fn pi_models(bin: &Path, workdir: &str) -> Vec<ModelGroup> {
    let fut = tokio::process::Command::new(bin)
        .args(["--list-models"])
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
fn parse_pi_models(out: &str) -> Vec<ModelGroup> {
    let mut groups: Vec<ModelGroup> = Vec::new();
    for line in out.lines() {
        let cols: Vec<&str> = line.split_whitespace().collect();
        if cols.len() != 6 || cols[0] == "provider" {
            continue;
        }
        let (provider, model) = (cols[0], cols[1].trim_start_matches('~'));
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
```

- [ ] **Step 4: Run tests to verify they pass**

Run: `cd apps/native/src-tauri && cargo test parse_pi_models 2>&1 | tail -5`
Expected: PASS — `2 passed`

- [ ] **Step 5: Wire the fetch arm in providers.rs**

After the codex arm from Task 1, same shape but pi needs the fallback inside a GROUP (flat() would lose the grouping — use the fallback as a single unlabeled group only when the live grouped probe came back empty):

```rust
        Some(ProviderKind::Pi) => {
            let state = app.state::<AppState>();
            let (bin, workdir) = {
                let cfg = state.config.lock();
                let entry = cfg.agents.entry_for("pi");
                (
                    llm::agents::spec_for(ProviderKind::Pi)
                        .and_then(|s| llm::agents::resolve_binary(&entry, s)),
                    cfg.agents.workdir_for("pi"),
                )
            };
            let live = match bin {
                Some(bin) => llm::agents::pi_models(&bin, &workdir).await,
                None => Vec::new(),
            };
            if live.is_empty() {
                flat(llm::agents::PI_MODELS_FALLBACK
                    .iter()
                    .map(|s| s.to_string())
                    .collect())
            } else {
                live
            }
        }
```

- [ ] **Step 6: Catalog flags for pi**

In `apps/native/src/lib/providers.ts`, the pi entry: change `badges: ['open-source', 'effort']` to `badges: ['open-source', 'effort', 'live models']` and add `liveModels: true,` after the badges line (mirror the opencode entry's field order).

- [ ] **Step 7: Webview test for the pi pill**

In `ProviderCard.test.tsx` extend the pi row assertions: it now carries `live models` in addition to `open-source`/`effort` (the pi fixture `piInstalled` already exists from the previous feature).

- [ ] **Step 8: Verify**

Run: `cd apps/native/src-tauri && cargo test 2>&1 | tail -3` — green
Run: `cd apps/native && bun test 2>&1 | tail -3` — green

- [ ] **Step 9: Commit**

```bash
git add apps/native/src-tauri/src/llm/agents.rs apps/native/src-tauri/src/commands/providers.rs apps/native/src/lib/providers.ts apps/native/src/__tests__
git commit -m "pi: live model list via --list-models table probe, provider-grouped"
```

---

### Task 3: gemini-cli — probe `gemini --list-models` + parser + fallback

**Files:**
- Modify: `apps/native/src-tauri/src/llm/agents.rs` — add `gemini_models` + `parse_gemini_models` + fallback const + tests
- Modify: `apps/native/src-tauri/src/commands/providers.rs` — add the gemini-cli arm
- Modify: `apps/native/src/lib/providers.ts` — gemini-cli entry: add `liveModels` + pill
- Test: `apps/native/src/__tests__/components/prefs/ProviderCard.test.tsx`

**Interfaces:**
- Consumes: same binary-resolution pattern with `ProviderKind::GeminiCli`; the config entry id is `"gemini-cli"` (verified — `ProviderKind::GeminiCli.as_str()`; the binary name `gemini` in `GEMINI_SPEC` is unrelated to the config key).
- Produces: `pub async fn gemini_models(bin: &Path, workdir: &str) -> Vec<String>` — flat, same shape as `opencode_models`.

- [ ] **Step 1: Write the failing parser tests**

This is the COMPLETE real output captured from `gemini --list-models` on 2026-11-28 — use it verbatim as the fixture:

```rust
    #[test]
    fn parse_gemini_models_extracts_ids_and_includes_auto() {
        let out = "\
Available Gemini Models:

auto (Auto)
  Description:   Let Gemini CLI decide the best model for the task: gemini-2.5-pro, gemini-3.5-flash
  Context limit: 1,048,576 input tokens / 65,536 output tokens

gemini-2.5-pro (gemini-2.5-pro)
  Context limit: 1,048,576 input tokens / 65,536 output tokens

gemini-3.5-flash (gemini-3.5-flash)
  Context limit: 1,048,576 input tokens / 65,536 output tokens

gemini-3.1-flash-lite (gemini-3.1-flash-lite)
  Context limit: 1,048,576 input tokens / 65,536 output tokens
";
        assert_eq!(
            parse_gemini_models(out),
            vec![
                "auto".to_string(),
                "gemini-2.5-pro".to_string(),
                "gemini-3.5-flash".to_string(),
                "gemini-3.1-flash-lite".to_string()
            ]
        );
    }

    #[test]
    fn parse_gemini_models_empty_and_noise() {
        assert!(parse_gemini_models("").is_empty());
        assert!(parse_gemini_models("Available Gemini Models:\n").is_empty());
        // metadata-only text yields nothing — ids require the parenthetical
        assert!(parse_gemini_models("  Context limit: 1,048,576\n").is_empty());
    }
```

- [ ] **Step 2: Run tests to verify they fail**

Run: `cd apps/native/src-tauri && cargo test parse_gemini_models 2>&1 | tail -5`
Expected: FAIL — compile error, function not found

- [ ] **Step 3: Implement the parser, probe, and fallback in agents.rs**

```rust
/// Curated last-resort rows for `gemini --list-models` failures — the
/// verified 2026-11 lineup. Same rot caveat as the other fallbacks.
pub(crate) const GEMINI_MODELS_FALLBACK: &[&str] =
    &["auto", "gemini-2.5-pro", "gemini-3.5-flash", "gemini-3.1-flash-lite"];

/// `gemini --list-models` → human-format report: unindented `id (Name)`
/// entries followed by indented `Description:`/`Context limit:` metadata.
/// Any failure → empty, matching opencode_models.
pub async fn gemini_models(bin: &Path, workdir: &str) -> Vec<String> {
    let fut = tokio::process::Command::new(bin)
        .args(["--list-models"])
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
fn parse_gemini_models(out: &str) -> Vec<String> {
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
```

- [ ] **Step 4: Run tests to verify they pass**

Run: `cd apps/native/src-tauri && cargo test parse_gemini_models 2>&1 | tail -5`
Expected: PASS — `2 passed`

- [ ] **Step 5: Wire the fetch arm in providers.rs**

After the pi arm — same resolution boilerplate with `entry_for("gemini-cli")` / `workdir_for("gemini-cli")`, calling `llm::agents::gemini_models`, wrapped in `flat(llm::agents::or_fallback(live, llm::agents::GEMINI_MODELS_FALLBACK))`. Mirror the codex arm exactly, substituting `ProviderKind::GeminiCli` and the gemini config id/probe/fallback names.

- [ ] **Step 6: Catalog flags for gemini-cli**

In `apps/native/src/lib/providers.ts`, the gemini-cli entry: change `badges: ['Google']` to `badges: ['Google', 'live models']` and add `liveModels: true,`.

- [ ] **Step 7: Webview test for the gemini pill**

In `ProviderCard.test.tsx` add a gemini-cli row assertion (needs a `geminiInstalled` fixture mirroring `piInstalled` — id 'gemini-cli'): `Google` + `live models` pills present.

- [ ] **Step 8: Verify**

Run: `cd apps/native/src-tauri && cargo test 2>&1 | tail -3` — green
Run: `cd apps/native && bun test 2>&1 | tail -3` — green

- [ ] **Step 9: Commit**

```bash
git add apps/native/src-tauri/src/llm/agents.rs apps/native/src-tauri/src/commands/providers.rs apps/native/src/lib/providers.ts apps/native/src/__tests__
git commit -m "gemini-cli: live model list via --list-models probe"
```

---

### Task 4: claude-code — anthropic API reuse + aliases-leading groups + static fallback

**Files:**
- Modify: `apps/native/src-tauri/src/llm/agents.rs` — add `anthropic_models` + `parse_anthropic_page` + fallback const + tests
- Modify: `apps/native/src-tauri/src/commands/providers.rs` — add the claude-code arm (keystore access — different from the binary arms, see below)
- No webview changes (claude deliberately keeps the `aliases` hint and stays without `liveModels` — spec-mandated)

**Interfaces:**
- Consumes: keystore read pattern — `app.state::<AppState>().keystore.lock().key(ProviderKind::Anthropic.as_str())` returns `Option<String>` (see the OpenRouter arm in `fetch_model_list` for the exact lock-drop-before-await idiom); reqwest usage mirrors `llm/compat.rs`'s `list_models` (`connect_timeout` + `timeout` on the client builder; `CONNECT_TIMEOUT` is `pub(crate)` in `llm/mod.rs`).
- Produces: `pub async fn anthropic_models(api_key: &str) -> Vec<String>` — dated model ids across all pages, or empty on any failure.

- [ ] **Step 1: Write the failing parser tests**

```rust
    #[test]
    fn parse_anthropic_page_collects_model_ids_and_cursor() {
        let v: Value = serde_json::from_str(
            r#"{
              "data": [
                {"id":"claude-opus-5-5","type":"model","display_name":"Claude Opus 5.5"},
                {"id":"claude-sonnet-5-5","type":"model","display_name":"Claude Sonnet 5.5"},
                {"id":"ignored","type":"not-a-model"}
              ],
              "has_more": true,
              "first_id": "claude-opus-5-5",
              "last_id": "claude-sonnet-5-5"
            }"#,
        )
        .unwrap();
        let (ids, next) = parse_anthropic_page(&v);
        assert_eq!(
            ids,
            vec![
                "claude-opus-5-5".to_string(),
                "claude-sonnet-5-5".to_string()
            ]
        );
        assert_eq!(next, Some("claude-sonnet-5-5".to_string()));
    }

    #[test]
    fn parse_anthropic_page_terminal_page_has_no_cursor() {
        let v: Value = serde_json::from_str(
            r#"{"data":[{"id":"claude-haiku-5-5","type":"model"}],"has_more":false,"last_id":"claude-haiku-5-5"}"#,
        )
        .unwrap();
        let (ids, next) = parse_anthropic_page(&v);
        assert_eq!(ids, vec!["claude-haiku-5-5".to_string()]);
        assert_eq!(next, None);
        assert!(parse_anthropic_page(&serde_json::json!({})).0.is_empty());
    }
```

- [ ] **Step 2: Run tests to verify they fail**

Run: `cd apps/native/src-tauri && cargo test parse_anthropic_page 2>&1 | tail -5`
Expected: FAIL — compile error, function not found

- [ ] **Step 3: Implement the parser, fetch, and fallback in agents.rs**

```rust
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
    let mut ids = Vec::new();
    let mut after: Option<String> = None;
    loop {
        let mut req = client
            .get("https://api.anthropic.com/v1/models")
            .header("x-api-key", api_key)
            .header("anthropic-version", "2023-06-01")
            .query(&[("limit", "100")]);
        if let Some(cursor) = &after {
            req = req.query(&[("after_id", cursor.as_str())]);
        }
        let Ok(resp) = req.send().await else {
            return Vec::new();
        };
        if !resp.status().is_success() {
            return Vec::new();
        }
        let Ok(body) = resp.json::<serde_json::Value>().await else {
            return Vec::new();
        };
        let (mut page, next) = parse_anthropic_page(&body);
        ids.append(&mut page);
        match next {
            Some(cursor) => after = Some(cursor),
            None => return ids,
        }
    }
}

/// One `/v1/models` page → (`type:"model"` ids, cursor for the next page
/// when `has_more`). Defensive about missing fields throughout.
fn parse_anthropic_page(v: &Value) -> (Vec<String>, Option<String>) {
    let ids = v["data"]
        .as_array()
        .map(|arr| {
            arr.iter()
                .filter(|m| m["type"].as_str() == Some("model"))
                .filter_map(|m| m["id"].as_str().map(String::from))
                .collect()
        })
        .unwrap_or_default();
    let next = if v["has_more"].as_bool().unwrap_or(false) {
        v["last_id"].as_str().map(String::from)
    } else {
        None
    };
    (ids, next)
}
```

`CONNECT_TIMEOUT` lives in `llm/mod.rs` (verified: `pub(crate) const CONNECT_TIMEOUT` at line 41) — add it to the existing `use` in agents.rs that already imports `VALIDATE_TIMEOUT` (line ~19). `Value` is already imported in agents.rs (used by `parse_devin_groups`).

- [ ] **Step 4: Run tests to verify they pass**

Run: `cd apps/native/src-tauri && cargo test parse_anthropic_page 2>&1 | tail -5`
Expected: PASS — `2 passed`

- [ ] **Step 5: Wire the fetch arm in providers.rs**

After the gemini arm. claude-code is the odd one out — no binary probe, keyed API instead:

```rust
        Some(ProviderKind::ClaudeCode) => {
            // Not a binary probe — claude has no machine-readable listing
            // (verified). The keystore's anthropic key unlocks the live
            // API; without it the static aliases+ids carry the picker.
            let key = app
                .state::<AppState>()
                .keystore
                .lock()
                .key(ProviderKind::Anthropic.as_str());
            let live = match key {
                Some(k) if !k.is_empty() => llm::agents::anthropic_models(&k).await,
                _ => Vec::new(),
            };
            let dated = llm::agents::or_fallback(live, llm::agents::CLAUDE_MODELS_FALLBACK);
            vec![
                llm::agents::ModelGroup {
                    label: "aliases".to_string(),
                    models: llm::agents::CLAUDE_ALIASES
                        .iter()
                        .map(|s| s.to_string())
                        .collect(),
                },
                llm::agents::ModelGroup {
                    label: "models".to_string(),
                    models: dated,
                },
            ]
        }
```

Check `ModelGroup`'s visibility: it's `pub(crate)` in agents.rs — constructible from providers.rs. The `keystore` field access pattern — copy the exact locking idiom from the OpenRouter arm above it (the guard is a temporary that drops before `.await`).

- [ ] **Step 6: Verify**

Run: `cd apps/native/src-tauri && cargo test 2>&1 | tail -3` — green
Run: `cd apps/native && bun test 2>&1 | tail -3` — green (no webview changes, but confirm nothing regressed)

- [ ] **Step 7: Commit**

```bash
git add apps/native/src-tauri/src/llm/agents.rs apps/native/src-tauri/src/commands/providers.rs
git commit -m "claude-code: model list via anthropic api key reuse, aliases leading"
```

---

### Task 5: Visual verification with the live probes

**Files:** none — verification only.

- [ ] **Step 1: Real-binary smoke check of the fetch path**

This machine has all six CLIs installed. Run the dev app (`cd /Users/chenillen/Codes/Projects/MarvisLLC/marvis && bun run build:dev` — or reuse the user's running instance if their dev session is up) and in Settings → Providers → Agents verify:

- codex's MODEL popover lists `gpt-6-luna` / `gpt-5.6-terra` / `gpt-5.6-luna` — no free-text-only input
- codex's EFFORT popover shows `low/medium/high/xhigh/max/ultra` — `minimal` gone, `max`/`ultra` present
- pi's MODEL popover shows provider-grouped rows (`openrouter/…` on this machine — hundreds of rows, searchable)
- gemini-cli's MODEL popover lists `auto` + the gemini ids
- claude-code's MODEL popover shows the `aliases` group leading (opus/sonnet/haiku/fable) plus dated ids (live if the user has an anthropic key stored; static otherwise)
- rows for codex/gemini/pi carry the `live models` pill; claude does not

Fallback path verification: temporarily impossible-config simulation is NOT required — the unit-tested fallback logic covers it; don't mutate the user's config.

If the full Tauri dev loop is impractical in the executing context, the playwright harness from the previous feature is at `/tmp/marvis-visual` — but NOTE its mock returns canned `model_list_available` data, so it verifies only rendering, not the probes. The probes are Rust-side and unit-tested; a real-app pass is strongly preferred here. Document honestly which verification was performed in the task report.

- [ ] **Step 2: Commit anything the visual pass surfaced**

Only real defects — cosmetic taste goes through the user first.
