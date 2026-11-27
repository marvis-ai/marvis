# Coding-agent CLIs as Ask providers — Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Five local coding-agent CLIs (Claude Code, Codex, OpenCode, Gemini
CLI, Devin) become ordinary Ask providers — headless invocation, streamed
text replies through the existing `ask:*` contract.

**Architecture:** Each CLI gets a `Provider` impl in `llm/agents.rs` built
from an `AgentSpec` (binary name, argv builder, line parser, probe args).
One spawn harness (`tokio::process`, `kill_on_drop`) drains stdout lines
into `ParsedLine`s. Agents join `providers.order` keyless; a new `[agents]`
config section carries `workdir`/`command`/`extra_args`. Settings shows
detection status via a new `agents_status` command.

**Tech Stack:** Rust/Tauri 2 (`tokio::process`, `serde_json`), React/TS
webview, `bun test` + `cargo test`.

Spec: `docs/superpowers/specs/2026-11-27-agent-providers-design.md`

## Global Constraints

- bun only: `bun add`, `bun test`, `bun run build:dev` — never npm/pnpm.
- Tests live ONLY under `apps/native/src/__tests__/` mirroring source layout.
- Arrow-function components, named exports, `@/` alias imports in webview.
- Icons via `Icon`-suffixed lucide names through `@marvis/ui`.
- Commands: `Result<T, String>`, user-surfaceable error strings only
  (no internal paths/keys); register in `generate_handler!` AND wrap in
  `commands.ts` in the same edit; update the `lib.rs` source contract tests.
- `page.tsx`-equivalent files stay server components — N/A here.
- Rust: no `parking_lot`/`std` guard held across `.await`; blocking spawns
  via `tokio::process` (async) — never `std::process` inside async fns.
- Every `ParsedLine` consumer reuses `TokenUsage::merge` — do not sum usage.
- Markdown tables in docs use `| --- | --- |` with spaces.

## File Structure

| File | Responsibility |
| --- | --- |
| `src-tauri/src/llm/mod.rs` | `ProviderKind` gains 5 agent variants; `LlmError::Cli`; `model_optional()`/`is_cli()` |
| `src-tauri/src/llm/agents.rs` | `AgentSpec` table, `AgentProvider`, prompt serializer, spawn/drain harness, per-agent parsers, `resolve_binary` |
| `src-tauri/src/config/prefs.rs` | `AgentPrefs`/`AgentEntry`, `apply_agents_config`, `entry_for`/`workdir_for` |
| `src-tauri/src/config/mod.rs` | `Config.agents` field + default |
| `src-tauri/src/commands/providers.rs` | cli exclusions in key mgmt, `provider_candidates` cli arm, devin live model list |
| `src-tauri/src/commands/agents.rs` | `agents_status` command (NEW file) |
| `src-tauri/src/commands/config.rs` | `agents.*` dispatch arm |
| `src-tauri/src/commands/mod.rs` | `mod agents;` re-export |
| `src-tauri/src/lib.rs` | `agents_status` in `generate_handler!` |
| `src-tauri/src/tests.rs` | contract-test additions |
| `src/lib/providers.ts` | five `cli` ProviderDefs |
| `src/lib/commands.ts` | `AgentStatus`/`AgentPrefs` types, `agentsStatus()` wrapper, `Config.agents` |
| `src/views/Prefs.tsx` | load `agentsStatus` into `PrefsData` |
| `src/components/prefs/types.ts` | `PrefsData.agents` |
| `src/components/prefs/ProviderCard.tsx` | `def.cli` render branch |
| `src/components/prefs/Onboarding.tsx` | skip `cli` defs |
| `src/__tests__/lib/providers.test.ts` | `orderedProviders` new ids |
| `src/__tests__/components/prefs/ProviderCard.test.tsx` | cli row behavior (NEW) |

---

### Task 1: `ProviderKind` agent variants + `LlmError::Cli`

**Files:**

- Modify: `apps/native/src-tauri/src/llm/mod.rs`
- Modify: `apps/native/src-tauri/src/commands/providers.rs:16-18`

**Interfaces:**

- Produces: `ProviderKind::{ClaudeCode, Codex, Opencode, GeminiCli, Devin}`
  with ids `"claude-code"|"codex"|"opencode"|"gemini-cli"|"devin"`;
  `ProviderKind::model_optional(&self) -> bool`;
  `ProviderKind::is_cli(&self) -> bool`;
  `LlmError::Cli(String)`.

- [ ] **Step 1: Write the failing tests**

Append to `mod tests` inside `src-tauri/src/llm/mod.rs` (create the
`#[cfg(test)] mod tests` at the end of the file if absent):

```rust
#[test]
fn agent_ids_roundtrip() {
    for (kind, id) in [
        (ProviderKind::ClaudeCode, "claude-code"),
        (ProviderKind::Codex, "codex"),
        (ProviderKind::Opencode, "opencode"),
        (ProviderKind::GeminiCli, "gemini-cli"),
        (ProviderKind::Devin, "devin"),
    ] {
        assert_eq!(kind.as_str(), id);
        assert_eq!(ProviderKind::from_str(id), Some(kind));
    }
}

#[test]
fn agents_are_key_optional_model_optional_cli_never_vision() {
    for kind in [
        ProviderKind::ClaudeCode,
        ProviderKind::Codex,
        ProviderKind::Opencode,
        ProviderKind::GeminiCli,
        ProviderKind::Devin,
    ] {
        assert!(kind.key_optional(), "{kind:?}");
        assert!(kind.model_optional(), "{kind:?}");
        assert!(kind.is_cli(), "{kind:?}");
        assert!(!kind.is_vision(), "{kind:?}");
        assert!(super::static_models(kind).is_empty(), "{kind:?}");
        // Agent ids stay out of key management — auth is the CLI's own login.
        assert!(!crate::commands::is_key_management_provider(kind.as_str()));
    }
    // API providers unchanged.
    assert!(!ProviderKind::OpenAi.is_cli());
    assert!(!ProviderKind::OpenAi.model_optional());
    assert!(!ProviderKind::Ollama.model_optional());
    assert_eq!(ProviderKind::from_str("claude"), None); // bare name rejected
}

#[test]
fn agents_append_after_compatible_in_catalog() {
    let ids: Vec<&str> = ProviderKind::ALL.iter().map(|k| k.as_str()).collect();
    assert_eq!(
        ids,
        [
            "openai", "anthropic", "gemini", "openrouter", "ollama",
            "compatible", "claude-code", "codex", "opencode",
            "gemini-cli", "devin",
        ]
    );
}
```

- [ ] **Step 2: Run tests to verify they fail**

Run: `cd apps/native/src-tauri && cargo test agent_ -- --nocapture`
Expected: compile error — `ClaudeCode` etc. do not exist.

- [ ] **Step 3: Implement**

In `ProviderKind` add the five variants after `Compatible`:

```rust
    /// Local coding-agent CLIs — spawned headless per ask; auth is each
    /// CLI's own login, not a stored key.
    ClaudeCode,
    Codex,
    Opencode,
    GeminiCli,
    Devin,
```

`ALL` becomes:

```rust
    pub const ALL: [ProviderKind; 11] = [
        ProviderKind::OpenAi,
        ProviderKind::Anthropic,
        ProviderKind::Gemini,
        ProviderKind::OpenRouter,
        ProviderKind::Ollama,
        ProviderKind::Compatible,
        ProviderKind::ClaudeCode,
        ProviderKind::Codex,
        ProviderKind::Opencode,
        ProviderKind::GeminiCli,
        ProviderKind::Devin,
    ];
```

`from_str` gains:

```rust
            "claude-code" => Some(Self::ClaudeCode),
            "codex" => Some(Self::Codex),
            "opencode" => Some(Self::Opencode),
            "gemini-cli" => Some(Self::GeminiCli),
            "devin" => Some(Self::Devin),
```

`as_str` gains the mirror arms. Then:

```rust
    /// Coding-agent CLIs — `llm::agents` adapters spawning local binaries
    /// under the user's own agent login.
    pub fn is_cli(&self) -> bool {
        matches!(
            self,
            Self::ClaudeCode | Self::Codex | Self::Opencode | Self::GeminiCli | Self::Devin
        )
    }

    /// Providers that may answer with no model configured — agent CLIs
    /// use the account's default model when `providers.models.<id>` is empty.
    pub fn model_optional(&self) -> bool {
        self.is_cli()
    }
```

Extend `key_optional`:

```rust
    pub fn key_optional(&self) -> bool {
        matches!(self, Self::Ollama | Self::Compatible) || self.is_cli()
    }
```

`static_models`: add the five kinds to the `&[]` arm —
`ProviderKind::Ollama | ProviderKind::Compatible | ProviderKind::ClaudeCode |
ProviderKind::Codex | ProviderKind::Opencode | ProviderKind::GeminiCli |
ProviderKind::Devin => &[]`.

New `LlmError` variant after `MultimodalUnsupported`:

```rust
    /// A spawned agent CLI failed — missing binary, non-zero exit, or an
    /// error event on its stream. Message is user-surfaceable.
    #[error("agent CLI error: {0}")]
    Cli(String),
```

In `commands/providers.rs` keep agent ids out of key management:

```rust
pub(crate) fn is_key_management_provider(provider: &str) -> bool {
    if provider == "deepgram" {
        return true;
    }
    match ProviderKind::from_str(provider) {
        Some(kind) => !kind.is_cli(), // agents authenticate via their own login
        None => false,
    }
}
```

And in `model_validate_key`, right after the `from_str` guard:

```rust
    if kind.is_cli() {
        return json!({ "ok": false, "error": "agent providers sign in through their own CLI — no key needed" });
    }
```

(`model_validate_key` currently binds `let Some(kind) = ... else` — insert
the check immediately after that binding.)

- [ ] **Step 4: Run tests to verify they pass**

Run: `cd apps/native/src-tauri && cargo test agent_ providerkind 2>/dev/null; cargo test agent_ids agents_are agents_append`
Expected: 3 PASS.

- [ ] **Step 5: Commit**

```bash
git add apps/native/src-tauri/src/llm/mod.rs apps/native/src-tauri/src/commands/providers.rs
git commit -m "llm: add coding-agent provider kinds and Cli error variant"
```

---

### Task 2: `[agents]` config section

**Files:**

- Modify: `apps/native/src-tauri/src/config/prefs.rs`
- Modify: `apps/native/src-tauri/src/config/mod.rs` (Config field + default)
- Modify: `apps/native/src-tauri/src/commands/config.rs` (dispatch arm)
- Modify: `apps/native/src-tauri/src/config/tests.rs`

**Interfaces:**

- Consumes: `ProviderKind::{from_str, is_cli}` (Task 1).
- Produces: `AgentEntry { command: String, workdir: String, extra_args: Vec<String> }`;
  `AgentPrefs { workdir: String, agents: BTreeMap<String, AgentEntry> }`;
  `AgentPrefs::entry_for(&self, id: &str) -> AgentEntry` (cloned, default when absent);
  `AgentPrefs::workdir_for(&self, id: &str) -> String` (entry → shared → `$HOME`);
  `config::apply_agents_config(&mut AgentPrefs, key, value) -> Result<bool, String>`;
  `Config.agents`.

- [ ] **Step 1: Write the failing tests**

Append to `src-tauri/src/config/tests.rs`:

```rust
#[test]
fn agents_section_deserializes_partials_and_resolves_workdir() {
    let cfg: Config = toml::from_str(
        r#"
[agents]
workdir = "/tmp/shared"

[agents.codex]
command = "/opt/codex/bin/codex"
workdir = "/tmp/codex-ws"
extra_args = ["--sandbox", "workspace-write"]
"#,
    )
    .unwrap();
    assert_eq!(cfg.agents.workdir, "/tmp/shared");
    let codex = cfg.agents.entry_for("codex");
    assert_eq!(codex.command, "/opt/codex/bin/codex");
    assert_eq!(codex.extra_args, ["--sandbox", "workspace-write"]);
    assert_eq!(cfg.agents.workdir_for("codex"), "/tmp/codex-ws");
    // Unconfigured agent → shared workdir; absent agent entry → defaults.
    assert_eq!(cfg.agents.workdir_for("devin"), "/tmp/shared");
    assert_eq!(cfg.agents.entry_for("devin").command, "");
}

#[test]
fn apply_agents_config_validates_id_and_values() {
    let mut agents = AgentPrefs::default();
    assert!(apply_agents_config(
        &mut agents,
        "agents.workdir",
        &json!("/tmp/ws")
    )
    .unwrap());
    assert_eq!(agents.workdir, "/tmp/ws");

    assert!(apply_agents_config(
        &mut agents,
        "agents.devin.command",
        &json!("/usr/local/bin/devin")
    )
    .unwrap());
    assert_eq!(agents.entry_for("devin").command, "/usr/local/bin/devin");

    assert!(apply_agents_config(
        &mut agents,
        "agents.claude-code.extra_args",
        &json!(["--permission-mode", "plan"])
    )
    .unwrap());
    assert_eq!(
        agents.entry_for("claude-code").extra_args,
        ["--permission-mode", "plan"]
    );

    // Unknown agent id, non-cli provider id, and wrong value shapes all fail.
    assert!(apply_agents_config(&mut agents, "agents.bogus.command", &json!("x")).is_err());
    assert!(apply_agents_config(&mut agents, "agents.openai.command", &json!("x")).is_err());
    assert!(apply_agents_config(&mut agents, "agents.devin.extra_args", &json!("nope")).is_err());
    assert!(apply_agents_config(&mut agents, "agents.workdir", &json!(42)).is_err());
}
```

(`json!` is already importable in tests.rs via `use super::*;` — verify
`serde_json::json` is in scope; add `use serde_json::json;` if not.)

- [ ] **Step 2: Run tests to verify they fail**

Run: `cd apps/native/src-tauri && cargo test agents_`
Expected: compile error — `AgentPrefs`/`apply_agents_config` don't exist.

- [ ] **Step 3: Implement**

In `prefs.rs`, after `MemoryPrefs`/`apply_memory_config` (before
`ProviderPrefs`):

```rust
/// `[agents]` — local coding-agent CLIs. The shared `workdir` is the
/// spawn cwd for every agent that doesn't override it; `agents.<id>`
/// entries carry a binary path override, a per-agent workdir, and raw
/// extra args appended to every invocation (the permission escape
/// hatch — e.g. `["--sandbox","workspace-write"]` for codex).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AgentPrefs {
    /// Shared spawn cwd; empty resolves to the user's home dir.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub workdir: String,
    /// Per-agent entries keyed by `ProviderKind::as_str` id — `flatten`
    /// puts `[agents.<id>]` tables here.
    #[serde(skip_serializing_if = "BTreeMap::is_empty", flatten)]
    pub entries: BTreeMap<String, AgentEntry>,
}

/// One `[agents.<id>]` entry — every field optional.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AgentEntry {
    /// Binary path override; empty → PATH lookup of the canonical name.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub command: String,
    /// Per-agent spawn cwd; empty → `[agents].workdir`.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub workdir: String,
    /// Extra argv appended to every headless invocation.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub extra_args: Vec<String>,
}

impl AgentPrefs {
    /// The configured entry for `id` — defaults when absent.
    pub fn entry_for(&self, id: &str) -> AgentEntry {
        self.entries.get(id).cloned().unwrap_or_default()
    }

    /// Spawn cwd resolution: per-agent override → shared → home dir.
    pub fn workdir_for(&self, id: &str) -> String {
        if let Some(w) = self
            .entries
            .get(id)
            .map(|e| e.workdir.trim())
            .filter(|w| !w.is_empty())
        {
            return w.to_string();
        }
        if !self.workdir.trim().is_empty() {
            return self.workdir.trim().to_string();
        }
        std::env::var("HOME")
            .or_else(|_| std::env::var("USERPROFILE"))
            .unwrap_or_else(|_| "/".to_string())
    }
}

/// Apply the `agents.*` config keys: `agents.workdir` (shared cwd) and
/// `agents.<id>.{command,workdir,extra_args}`. The `<id>` must name a
/// cli agent kind — writes for API providers or unknown ids are
/// rejected so a typo can't mint a dead entry.
pub(crate) fn apply_agents_config(
    agents: &mut AgentPrefs,
    key: &str,
    value: &serde_json::Value,
) -> Result<bool, String> {
    if key == "agents.workdir" {
        agents.workdir = value
            .as_str()
            .ok_or("agents.workdir must be a string")?
            .trim()
            .to_string();
        return Ok(true);
    }
    let Some(rest) = key.strip_prefix("agents.") else {
        return Ok(false);
    };
    let Some((id, field)) = rest.split_once('.') else {
        return Ok(false);
    };
    let known = ProviderKind::from_str(id).is_some_and(|k| k.is_cli());
    if !known {
        return Err(format!("unknown agent id {id:?}"));
    }
    let entry = agents.entries.entry(id.to_string()).or_default();
    match field {
        "command" | "workdir" => {
            let v = value
                .as_str()
                .ok_or_else(|| format!("{key} must be a string"))?
                .trim()
                .to_string();
            if field == "command" {
                entry.command = v;
            } else {
                entry.workdir = v;
            }
        }
        "extra_args" => {
            let arr = value
                .as_array()
                .ok_or_else(|| format!("{key} must be an array of strings"))?;
            entry.extra_args = arr
                .iter()
                .map(|v| {
                    v.as_str()
                        .map(str::to_string)
                        .ok_or_else(|| format!("{key} entries must be strings"))
                })
                .collect::<Result<_, _>>()?;
        }
        _ => return Ok(false),
    }
    Ok(true)
}
```

In `config/mod.rs` add to `struct Config` (after `memory`) and to
`Default::default()`:

```rust
    /// Local coding-agent CLIs — see [`AgentPrefs`].
    pub agents: AgentPrefs,
```

In `commands/config.rs` add the dispatch arm next to the other `apply_*`
calls (before `"compat.name"`):

```rust
            key if config::apply_agents_config(&mut cfg.agents, key, &value)? => {}
```

`Config::normalize`: keep it simple — drop unknown agent ids from
`agents.agents` alongside the existing provider-key hygiene. Find the
`normalize` fn's `known` closure usage and add:

```rust
        self.agents
            .entries
            .retain(|id, _| ProviderKind::from_str(id).is_some_and(|k| k.is_cli()));
```

- [ ] **Step 4: Run tests to verify they pass**

Run: `cd apps/native/src-tauri && cargo test agents_`
Expected: 2 PASS; `cargo test config` still green.

- [ ] **Step 5: Commit**

```bash
git add apps/native/src-tauri/src/config/ apps/native/src-tauri/src/commands/config.rs
git commit -m "config: add [agents] section for cli agent entries"
```

---

### Task 3: `llm/agents.rs` — spec table, serializer, spawn harness

**Files:**

- Create: `apps/native/src-tauri/src/llm/agents.rs`
- Modify: `apps/native/src-tauri/src/llm/mod.rs` (`mod agents;` + re-exports)

**Interfaces:**

- Consumes: `ChatMessage`, `ContentPart`, `LlmError`, `ParsedLine`,
  `Provider`, `StreamReply`, `TokenUsage`, `VALIDATE_TIMEOUT` (mod.rs);
  `AgentEntry` (Task 2).
- Produces:

  ```rust
  pub struct AgentSpec {
      pub bin: &'static str,
      pub probe_args: &'static [&'static str],
      pub prompt_via: PromptVia,
      pub auth_hint: &'static str,
  }
  pub enum PromptVia { Stdin, TempFile }
  pub fn spec_for(kind: ProviderKind) -> Option<&'static AgentSpec>;
  pub fn resolve_binary(entry: &AgentEntry, spec: &AgentSpec) -> Option<PathBuf>;
  pub fn make_agent_provider(
      kind: ProviderKind, model: String, entry: AgentEntry, workdir: String,
  ) -> Option<Box<dyn Provider>>;
  pub(crate) fn serialize_prompt(msgs: &[ChatMessage]) -> String;
  ```

- Parsers (`pub(crate)`, one per agent, struct with `line(&mut self, &str)
  -> Result<ParsedLine, LlmError>`): `ClaudeParser`, `CodexParser`,
  `OpencodeParser`, `GeminiParser`, `DevinParser` — implemented in Task 4;
  Task 3 lands the harness against `DevinParser` (plain text) so it is
  end-to-end testable alone.

- [ ] **Step 1: Write the failing tests**

`agents.rs` ends with `#[cfg(test)] mod tests`. First batch — serializer
and binary resolution:

```rust
    #[test]
    fn serialize_prompt_renders_system_history_and_user_turn() {
        let msgs = vec![
            ChatMessage::text(Role::System, "be brief"),
            ChatMessage::text(Role::User, "first"),
            ChatMessage::text(Role::Assistant, "answer one"),
            ChatMessage::text(Role::User, "what about <screen_context>x</screen_context>?"),
        ];
        let p = serialize_prompt(&msgs);
        assert_eq!(
            p,
            "be brief\n\nUser:\nfirst\n\nAssistant:\nanswer one\n\nUser:\nwhat about <screen_context>x</screen_context>?"
        );
    }

    #[test]
    fn resolve_binary_prefers_config_then_path() {
        let spec = spec_for(ProviderKind::Devin).unwrap();
        // Config override that exists wins.
        let fake = std::env::temp_dir().join("marvis-fake-devin-bin");
        std::fs::write(&fake, "#!/bin/sh\nexit 0\n").unwrap();
        let entry = AgentEntry {
            command: fake.to_string_lossy().to_string(),
            ..Default::default()
        };
        assert_eq!(resolve_binary(&entry, spec).as_deref(), Some(fake.as_path()));
        std::fs::remove_file(&fake).unwrap();
        // Missing override falls through to PATH (may or may not exist —
        // assert only that it doesn't return the missing path).
        let entry = AgentEntry {
            command: "/definitely/missing/devin".into(),
            ..Default::default()
        };
        assert_ne!(
            resolve_binary(&entry, spec).as_deref(),
            Some(std::path::Path::new("/definitely/missing/devin"))
        );
    }
```

And the harness test — a fake agent shell script emitting known stdout,
driven through `AgentProvider::stream_chat`. `for_test` takes the spec
plus a resolved bin path so no real CLI is needed. Gate `#[cfg(unix)]`:

```rust
    #[cfg(unix)]
    #[tokio::test]
    async fn spawned_agent_streams_stdout_and_reports_errors() {
        // Fake agent — drains stdin, echoes two lines.
        let dir = std::env::temp_dir().join(format!("marvis-fake-agent-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let bin = dir.join("fake-agent");
        std::fs::write(&bin, "#!/bin/sh\ncat >/dev/null\nprintf 'line one\\nline two\\n'\n").unwrap();
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).unwrap();
        let spec = AgentSpec {
            bin: bin.to_str().unwrap().to_owned().leak(),
            probe_args: &["--version"],
            prompt_via: PromptVia::Stdin,
            auth_hint: "",
        };
        let spec: &'static AgentSpec = Box::leak(Box::new(spec));
        let p = AgentProvider::for_test(spec, bin.clone());
        let mut tokens = Vec::new();
        let reply = p
            .stream_chat(
                &[ChatMessage::text(Role::User, "hi")],
                &mut |t: &str| tokens.push(t.to_string()),
            )
            .await
            .unwrap();
        assert_eq!(tokens, ["line one\n", "line two\n"]);
        assert_eq!(reply.full, "line one\nline two\n");
        assert!(reply.usage.is_none());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[tokio::test]
    async fn image_parts_reject_multimodal_upfront() {
        let spec = spec_for(ProviderKind::Devin).unwrap();
        let p = AgentProvider::for_test(spec, "/bin/cat".into());
        let msgs = vec![ChatMessage::user_with_image("see", vec![1, 2])];
        let err = p.stream_chat(&msgs, &mut |_| {}).await.unwrap_err();
        assert!(matches!(err, LlmError::MultimodalUnsupported));
    }
```

(`Box::leak` mints the `&'static AgentSpec` the constructor needs — the
fake spec dies with the test process, which is fine for tests.)

- [ ] **Step 2: Run tests to verify they fail**

Run: `cd apps/native/src-tauri && cargo test agents::`
Expected: compile error — module doesn't exist.

- [ ] **Step 3: Implement `llm/agents.rs`**

New module `mod agents;` in `llm/mod.rs` (after `mod anthropic;`,
alphabetical) plus `pub(crate) use agents::make_agent_provider;` and
`pub(crate) use agents::{resolve_binary, spec_for};`.

```rust
//! Coding-agent CLI adapters — local binaries spawned headless per ask.
//! Each agent is an [`AgentSpec`] (binary, argv, line parser, probe);
//! one harness spawns it under `tokio::process` with `kill_on_drop` so
//! `stream_once`'s cancel-select kills the child with the future.
//! Prompt goes via stdin (or a temp file for `devin -p --prompt-file`);
//! stdout lines parse into `ParsedLine`s — the same token/usage shape
//! the HTTP adapters produce.

use std::collections::HashMap;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;

use serde_json::Value;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

use super::{
    ChatMessage, ContentPart, LlmError, ParsedLine, Provider, Role, StreamReply, TokenUsage,
    VALIDATE_TIMEOUT,
};
use crate::config::AgentEntry;

/// How the serialized prompt reaches the agent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PromptVia {
    /// Write to the child's stdin, then close it.
    Stdin,
    /// `--prompt-file <path>` — write a temp file, deleted after exit.
    TempFile,
}

/// One agent's static invocation contract.
pub struct AgentSpec {
    /// Canonical binary name (PATH lookup fallback).
    pub bin: &'static str,
    /// `validate()` / `agents_status` probe — exit 0 = installed.
    pub probe_args: &'static [&'static str],
    pub prompt_via: PromptVia,
    /// Human login hint for not-authed output ("run `claude login`").
    pub auth_hint: &'static str,
}

const CLAUDE_SPEC: AgentSpec = AgentSpec {
    bin: "claude",
    probe_args: &["--version"],
    prompt_via: PromptVia::Stdin,
    auth_hint: "run `claude` once to sign in",
};
const CODEX_SPEC: AgentSpec = AgentSpec {
    bin: "codex",
    probe_args: &["--version"],
    prompt_via: PromptVia::Stdin,
    auth_hint: "run `codex login` to sign in",
};
const OPENCODE_SPEC: AgentSpec = AgentSpec {
    bin: "opencode",
    probe_args: &["--version"],
    prompt_via: PromptVia::Stdin,
    auth_hint: "run `opencode auth login` to sign in",
};
const GEMINI_SPEC: AgentSpec = AgentSpec {
    bin: "gemini",
    probe_args: &["--version"],
    prompt_via: PromptVia::Stdin,
    auth_hint: "run `gemini` once to sign in",
};
const DEVIN_SPEC: AgentSpec = AgentSpec {
    bin: "devin",
    probe_args: &["auth", "status"],
    prompt_via: PromptVia::TempFile,
    auth_hint: "run `devin auth login` to sign in",
};

/// The spec for a cli `ProviderKind`, `None` for API providers.
pub fn spec_for(kind: ProviderKind) -> Option<&'static AgentSpec> {
    match kind {
        ProviderKind::ClaudeCode => Some(&CLAUDE_SPEC),
        ProviderKind::Codex => Some(&CODEX_SPEC),
        ProviderKind::Opencode => Some(&OPENCODE_SPEC),
        ProviderKind::GeminiCli => Some(&GEMINI_SPEC),
        ProviderKind::Devin => Some(&DEVIN_SPEC),
        _ => None,
    }
}

/// The agent's binary: `entry.command` when it exists on disk, else a
/// PATH search for `spec.bin`. `None` = not installed.
pub fn resolve_binary(entry: &AgentEntry, spec: &AgentSpec) -> Option<PathBuf> {
    let configured = PathBuf::from(entry.command.trim());
    if !entry.command.trim().is_empty() && configured.is_file() {
        return Some(configured);
    }
    let bin = spec.bin;
    if Path::new(bin).is_file() {
        return Some(PathBuf::from(bin)); // spec bin is already a path (tests)
    }
    std::env::var_os("PATH").and_then(|paths| {
        std::env::split_paths(&paths)
            .map(|dir| dir.join(bin))
            .find(|p| p.is_file())
    })
}
```

Prompt serializer + message→text:

```rust
/// `msgs` → one prompt: system verbatim, then `User:`/`Assistant:`
/// blocks, final turn last. Images never reach this — callers reject
/// multimodal upfront.
pub(crate) fn serialize_prompt(msgs: &[ChatMessage]) -> String {
    let mut out = String::new();
    for (i, m) in msgs.iter().enumerate() {
        if i > 0 {
            out.push_str("\n\n");
        }
        let text: String = m
            .content
            .iter()
            .filter_map(|p| match p {
                ContentPart::Text(t) => Some(t.as_str()),
                ContentPart::ImageJpeg(_) => None,
            })
            .collect::<Vec<_>>()
            .join("\n");
        match m.role {
            Role::System => out.push_str(&text),
            Role::User => {
                out.push_str("User:\n");
                out.push_str(&text);
            }
            Role::Assistant => {
                out.push_str("Assistant:\n");
                out.push_str(&text);
            }
        }
    }
    out
}
```

`AgentProvider` + harness:

```rust
/// Stderr kept for error reporting — bounded so a verbose failure can't
/// grow memory.
const STDERR_CAP: usize = 8 * 1024;

/// stderr/output substrings that mean "the agent isn't signed in" —
/// mapped to `LlmError::Auth` for failover parity with HTTP 401s.
const AUTH_PATTERNS: &[&str] = &[
    "not logged in",
    "not authenticated",
    "sign in",
    "login required",
    "unauthorized",
    "authentication required",
];

/// One CLI agent adapter. `bin` is the resolved path at construction —
/// a missing binary can't produce a provider at all.
pub struct AgentProvider {
    spec: &'static AgentSpec,
    bin: PathBuf,
    model: String,
    entry: AgentEntry,
    workdir: String,
}

impl AgentProvider {
    /// Test/dev constructor — `bin` is taken verbatim.
    pub(crate) fn for_test(spec: &'static AgentSpec, bin: PathBuf) -> Self {
        Self {
            spec,
            bin,
            model: String::new(),
            entry: AgentEntry::default(),
            workdir: "/tmp".into(),
        }
    }

    fn new(
        spec: &'static AgentSpec,
        bin: PathBuf,
        model: String,
        entry: AgentEntry,
        workdir: String,
    ) -> Self {
        Self { spec, bin, model, entry, workdir }
    }

    /// Headless argv for this agent (prompt excluded — `prompt_via`
    /// decides delivery). `extra_args` always land last.
    fn argv(&self, prompt_file: Option<&Path>) -> Vec<String> {
        let mut args: Vec<String> = Vec::new();
        let model = self.model.trim();
        match self.spec.bin {
            "claude" => {
                args.extend([
                    "-p".into(),
                    "--output-format".into(), "stream-json".into(),
                    "--verbose".into(),
                    "--include-partial-messages".into(),
                ]);
                if !model.is_empty() {
                    args.extend(["--model".into(), model.into()]);
                }
            }
            "codex" => {
                args.extend(["exec".into(), "--json".into(), "--skip-git-repo-check".into()]);
                if !model.is_empty() {
                    args.extend(["-m".into(), model.into()]);
                }
            }
            "opencode" => {
                args.extend(["run".into(), "--format".into(), "json".into()]);
                if !model.is_empty() {
                    args.extend(["-m".into(), model.into()]);
                }
            }
            "gemini" => {
                args.extend(["-p".into(), "--output-format".into(), "stream-json".into()]);
                if !model.is_empty() {
                    args.extend(["-m".into(), model.into()]);
                }
            }
            "devin" => {
                args.push("-p".into());
                if let Some(f) = prompt_file {
                    args.extend(["--prompt-file".into(), f.to_string_lossy().into()]);
                }
                if !model.is_empty() {
                    args.extend(["--model".into(), model.into()]);
                }
            }
            _ => {}
        }
        args.extend(self.entry.extra_args.iter().cloned());
        args
    }

    async fn stream_chat_inner(
        &self,
        msgs: &[ChatMessage],
        on_token: &mut (dyn FnMut(&str) + Send),
    ) -> Result<StreamReply, LlmError> {
        if msgs
            .iter()
            .any(|m| m.content.iter().any(|p| matches!(p, ContentPart::ImageJpeg(_))))
        {
            return Err(LlmError::MultimodalUnsupported);
        }
        let prompt = serialize_prompt(msgs);

        // Prompt delivery: temp file for `devin`, stdin otherwise.
        let prompt_file = match self.spec.prompt_via {
            PromptVia::TempFile => {
                let path = std::env::temp_dir().join(format!(
                    "marvis-agent-prompt-{}-{}.txt",
                    std::process::id(),
                    std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .map(|d| d.as_millis())
                        .unwrap_or_default()
                ));
                tokio::fs::write(&path, &prompt)
                    .await
                    .map_err(|e| LlmError::Cli(format!("prompt file: {e}")))?;
                Some(path)
            }
            PromptVia::Stdin => None,
        };

        let mut cmd = tokio::process::Command::new(&self.bin);
        cmd.args(self.argv(prompt_file.as_deref()))
            .current_dir(&self.workdir)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .kill_on_drop(true);
        let mut child = cmd
            .spawn()
            .map_err(|e| LlmError::Cli(format!("{}: {e}", self.bin.display())))?;

        if self.spec.prompt_via == PromptVia::Stdin {
            let mut stdin = child
                .stdin
                .take()
                .ok_or_else(|| LlmError::Cli("agent stdin unavailable".into()))?;
            stdin
                .write_all(prompt.as_bytes())
                .await
                .map_err(|e| LlmError::Cli(format!("agent stdin: {e}")))?;
            drop(stdin); // EOF — the CLI starts only once stdin closes on some agents
        }

        // stderr drains on its own task into a bounded tail.
        let stderr = child.stderr.take();
        let stderr_task = tokio::spawn(async move {
            let mut tail = Vec::new();
            if let Some(err) = stderr {
                let mut r = BufReader::new(err);
                let mut buf = [0u8; 4096];
                use tokio::io::AsyncReadExt;
                while let Ok(n) = r.read(&mut buf).await {
                    if n == 0 {
                        break;
                    }
                    tail.extend_from_slice(&buf[..n]);
                    if tail.len() > STDERR_CAP {
                        tail.drain(..tail.len() - STDERR_CAP);
                    }
                }
            }
            tail
        });

        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| LlmError::Cli("agent stdout unavailable".into()))?;
        let mut lines = BufReader::new(stdout).lines();
        let mut parser = parser_for_spec(self.spec);
        let mut full = String::new();
        let mut usage = TokenUsage::default();
        while let Ok(Some(line)) = lines.next_line().await {
            for parsed in parser.line(&line)?.into_iter() {
                if let Some(t) = parsed.token {
                    on_token(&t);
                    full.push_str(&t);
                }
                if let Some(u) = parsed.usage {
                    usage.merge(&u);
                }
            }
        }
        let status = child
            .wait()
            .await
            .map_err(|e| LlmError::Cli(format!("agent wait: {e}")))?;
        let stderr_tail = String::from_utf8_lossy(&stderr_task.await.unwrap_or_default())
            .trim()
            .to_string();
        if let Some(path) = prompt_file {
            let _ = tokio::fs::remove_file(path).await;
        }
        if !status.success() {
            return Err(map_exit_error(status.code(), &stderr_tail, &full, self.spec));
        }
        if full.is_empty() && !stderr_tail.is_empty() {
            return Err(map_exit_error(status.code(), &stderr_tail, &full, self.spec));
        }
        Ok(StreamReply {
            full,
            usage: (!usage.is_empty()).then_some(usage),
        })
    }

    async fn validate_inner(&self) -> Result<(), LlmError> {
        let out = tokio::process::Command::new(&self.bin)
            .args(self.spec.probe_args)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::piped())
            .kill_on_drop(true)
            .output();
        match tokio::time::timeout(super::VALIDATE_TIMEOUT, out).await {
            Ok(Ok(o)) if o.status.success() => Ok(()),
            Ok(Ok(o)) => Err(map_exit_error(
                o.status.code(),
                &String::from_utf8_lossy(&o.stderr),
                "",
                self.spec,
            )),
            Ok(Err(e)) => Err(LlmError::Cli(format!("{}: {e}", self.bin.display()))),
            Err(_) => Err(LlmError::Cli(format!(
                "{}: probe timed out",
                self.bin.display()
            ))),
        }
    }
}
```

Exit→error mapping:

```rust
/// Non-zero exit (or empty success with stderr noise) → the most
/// useful error we can offer: auth patterns → `Auth`, stderr tail →
/// `Cli`, nothing at all → a generic `Cli`.
fn map_exit_error(
    code: Option<i32>,
    stderr: &str,
    stdout: &str,
    spec: &AgentSpec,
) -> LlmError {
    let hay = format!("{stderr}\n{stdout}").to_lowercase();
    if AUTH_PATTERNS.iter().any(|p| hay.contains(p)) {
        return LlmError::Auth;
    }
    let detail = stderr.trim();
    let code = code.map(|c| format!("exit {c}")).unwrap_or_default();
    let msg = if detail.is_empty() {
        format!("{} failed {code}", spec.bin)
    } else {
        let tail: String = detail.chars().take(500).collect();
        format!("{} {code}: {tail}", spec.bin)
    };
    LlmError::Cli(msg.trim().to_string())
}
```

Factory + parser trait (parsers land in Task 4 — `DevinParser` included
here so the harness compiles/testable):

```rust
/// A CLI event parser: one stdout line → zero+ yields. Stateful where a
/// protocol needs it (opencode's cumulative parts, claude's no-delta
/// result fallback).
pub(crate) trait AgentParser {
    fn line(&mut self, line: &str) -> Result<Vec<ParsedLine>, LlmError>;
}

/// Spec → its parser constructor.
fn parser_for_spec(spec: &AgentSpec) -> Box<dyn AgentParser> {
    match spec.bin {
        "claude" => Box::new(ClaudeParser::default()),
        "codex" => Box::new(CodexParser),
        "opencode" => Box::new(OpencodeParser::default()),
        "gemini" => Box::new(GeminiParser),
        _ => Box::new(DevinParser), // devin + test fakes: plain text
    }
}

/// Build the adapter for a cli `ProviderKind`. `None` when the binary
/// can't be resolved — `provider_candidates` treats it as unusable.
pub fn make_agent_provider(
    kind: ProviderKind,
    model: String,
    entry: AgentEntry,
    workdir: String,
) -> Option<Box<dyn Provider>> {
    let spec = spec_for(kind)?;
    let bin = resolve_binary(&entry, spec)?;
    Some(Box::new(AgentProvider::new(spec, bin, model, entry, workdir)))
}

/// Plain-text passthrough: `devin -p` writes the reply to stdout.
/// Each line re-emits with its newline so formatting survives.
pub(crate) struct DevinParser;

impl AgentParser for DevinParser {
    fn line(&mut self, line: &str) -> Result<Vec<ParsedLine>, LlmError> {
        Ok(vec![ParsedLine {
            token: Some(format!("{line}\n")),
            usage: None,
        }])
    }
}
```

`Provider` impl + `Debug`:

```rust
impl Provider for AgentProvider {
    fn stream_chat<'a>(
        &'a self,
        msgs: &'a [ChatMessage],
        on_token: &'a mut (dyn FnMut(&str) + Send),
    ) -> Pin<Box<dyn Future<Output = Result<StreamReply, LlmError>> + Send + 'a>> {
        Box::pin(async move { self.stream_chat_inner(msgs, on_token).await })
    }

    fn validate<'a>(&'a self) -> Pin<Box<dyn Future<Output = Result<(), LlmError>> + Send + 'a>> {
        Box::pin(async move { self.validate_inner().await })
    }
}

impl std::fmt::Debug for AgentProvider {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AgentProvider")
            .field("bin", &self.bin)
            .field("model", &self.model)
            .field("workdir", &self.workdir)
            .finish()
    }
}
```

- [ ] **Step 4: Run tests to verify they pass**

Run: `cd apps/native/src-tauri && cargo test agents::`
Expected: serializer + resolve + spawn + multimodal tests PASS (the
parser stubs from Task 4 must exist — see Task order note: implement
`DevinParser` in this task; declare `ClaudeParser`/`CodexParser`/
`OpencodeParser`/`GeminiParser` as `todo!()`-free minimal structs whose
`line` returns `Err(LlmError::Cli("unimplemented".into()))` — Task 4
replaces them; OR implement Task 4's parsers now and skip this step's
stubs. Choose ONE: land the stubs here, parsers next task.)

- [ ] **Step 5: Commit**

```bash
git add apps/native/src-tauri/src/llm/
git commit -m "llm/agents: spawn harness, spec table, prompt serializer"
```

---

### Task 4: Per-agent event parsers

**Files:**

- Modify: `apps/native/src-tauri/src/llm/agents.rs` (replace Task 3 stubs)

**Interfaces:**

- Consumes: `AgentParser`, `ParsedLine`, `TokenUsage`, `LlmError`.
- Produces: `ClaudeParser`, `CodexParser`, `OpencodeParser`,
  `GeminiParser` — each `Default`-constructible with
  `line(&mut self, &str) -> Result<Vec<ParsedLine>, LlmError>`.

- [ ] **Step 1: Write the failing parser tests** (fixtures captured from
  each CLI's documented event shapes — verify against the installed
  binary during execution; the parser is judged against these)

```rust
    #[test]
    fn claude_stream_events_yield_deltas_and_result_usage() {
        let mut p = ClaudeParser::default();
        let init = p
            .line(r#"{"type":"system","subtype":"init","session_id":"s1"}"#)
            .unwrap();
        assert!(init.is_empty());
        let delta = p
            .line(r#"{"type":"stream_event","event":{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"Hello"}}}"#)
            .unwrap();
        assert_eq!(delta[0].token.as_deref(), Some("Hello"));
        let result = p
            .line(r#"{"type":"result","subtype":"success","is_error":false,"result":"Hello world","usage":{"input_tokens":10,"output_tokens":2}}"#)
            .unwrap();
        assert!(result.iter().all(|l| l.token.is_none()));
        assert_eq!(result[0].usage.unwrap().input, Some(10));
        assert_eq!(result[0].usage.unwrap().output, Some(2));
    }

    #[test]
    fn claude_result_emits_text_when_no_deltas_streamed() {
        let mut p = ClaudeParser::default();
        let out = p
            .line(r#"{"type":"result","subtype":"success","is_error":false,"result":"only text","usage":{}}"#)
            .unwrap();
        assert_eq!(out[0].token.as_deref(), Some("only text"));
    }

    #[test]
    fn claude_error_result_fails() {
        let mut p = ClaudeParser::default();
        let err = p
            .line(r#"{"type":"result","subtype":"error","is_error":true,"result":"boom"}"#)
            .unwrap_err();
        assert!(matches!(err, LlmError::Cli(_)));
    }

    #[test]
    fn codex_items_and_usage() {
        let mut p = CodexParser;
        assert!(p.line(r#"{"type":"thread.started","thread_id":"t1"}"#).unwrap().is_empty());
        assert!(p.line(r#"{"type":"item.completed","item":{"id":"i1","type":"agent_message","text":"done deal"}}"#)
            .unwrap()[0]
            .token
            .as_deref()
            == Some("done deal"));
        let usage = p
            .line(r#"{"type":"turn.completed","usage":{"input_tokens":100,"output_tokens":9}}"#)
            .unwrap();
        assert_eq!(usage[0].usage.unwrap().input, Some(100));
    }

    #[test]
    fn opencode_cumulative_text_emits_suffix_deltas() {
        let mut p = OpencodeParser::default();
        let a = p
            .line(r#"{"type":"text","part":{"id":"p1","text":"Hello"}}"#)
            .unwrap();
        assert_eq!(a[0].token.as_deref(), Some("Hello"));
        // Same part, cumulative text → only the suffix streams.
        let b = p
            .line(r#"{"type":"text","part":{"id":"p1","text":"Hello world"}}"#)
            .unwrap();
        assert_eq!(b[0].token.as_deref(), Some(" world"));
        // A second part tracks independently.
        let c = p
            .line(r#"{"type":"text","part":{"id":"p2","text":"new part"}}"#)
            .unwrap();
        assert_eq!(c[0].token.as_deref(), Some("new part"));
        assert!(p.line(r#"{"type":"tool_use","part":{"tool":"bash"}}"#).unwrap().is_empty());
        assert!(p.line(r#"{"type":"error","error":{"data":{"message":"nope"}}}"#).is_err());
    }

    #[test]
    fn gemini_delta_and_result_events() {
        let mut p = GeminiParser;
        // Event names verified against `gemini -p --output-format
        // stream-json` — delta messages carry {"role":"assistant","content":"…"}
        // and a final stats/result object carries usage.
        let d = p
            .line(r#"{"type":"message","timestamp":0,"role":"assistant","content":"Hi","delta":true}"#)
            .unwrap();
        assert_eq!(d[0].token.as_deref(), Some("Hi"));
        let u = p
            .line(r#"{"type":"result","timestamp":0,"status":"success","stats":{"input_tokens":5,"output_tokens":1}}"#)
            .unwrap();
        assert_eq!(u[0].usage.unwrap().input, Some(5));
    }
```

- [ ] **Step 2: Run tests to verify they fail**

Run: `cd apps/native/src-tauri && cargo test agents::`
Expected: FAIL — stub parsers error.

- [ ] **Step 3: Implement the parsers** in `agents.rs` (replacing stubs):

```rust
/// `claude -p --output-format stream-json --include-partial-messages`:
/// `stream_event` carries `content_block_delta` text deltas; the final
/// `result` line carries usage and the full text — emitted only when no
/// deltas streamed (older builds without partial messages).
#[derive(Default)]
pub(crate) struct ClaudeParser {
    emitted: bool,
}

impl AgentParser for ClaudeParser {
    fn line(&mut self, line: &str) -> Result<Vec<ParsedLine>, LlmError> {
        let Ok(v) = serde_json::from_str::<Value>(line) else {
            return Ok(vec![]); // noise lines are not protocol
        };
        match v["type"].as_str() {
            Some("stream_event") => {
                let text = v["event"]["delta"]["text"].as_str().unwrap_or_default();
                if text.is_empty() {
                    return Ok(vec![]);
                }
                self.emitted = true;
                Ok(vec![ParsedLine {
                    token: Some(text.to_string()),
                    usage: None,
                }])
            }
            Some("result") => {
                if v["is_error"].as_bool().unwrap_or(false) {
                    let msg = v["result"].as_str().unwrap_or("agent error").to_string();
                    return Err(map_exit_error(None, &msg, "", &CLAUDE_SPEC));
                }
                let usage = TokenUsage {
                    input: v["usage"]["input_tokens"].as_u64(),
                    output: v["usage"]["output_tokens"].as_u64(),
                };
                let mut out = Vec::new();
                if !self.emitted {
                    if let Some(t) = v["result"].as_str().filter(|s| !s.is_empty()) {
                        out.push(ParsedLine {
                            token: Some(t.to_string()),
                            usage: None,
                        });
                    }
                }
                if !usage.is_empty() {
                    out.push(ParsedLine::usage(usage));
                }
                Ok(out)
            }
            _ => Ok(vec![]),
        }
    }
}

/// `codex exec --json`: `item.completed` agent_message items carry the
/// reply text; `turn.completed` reports usage; `error`/`turn.failed`
/// abort.
pub(crate) struct CodexParser;

impl AgentParser for CodexParser {
    fn line(&mut self, line: &str) -> Result<Vec<ParsedLine>, LlmError> {
        let Ok(v) = serde_json::from_str::<Value>(line) else {
            return Ok(vec![]);
        };
        match v["type"].as_str() {
            Some("item.completed")
                if v["item"]["type"].as_str() == Some("agent_message") =>
            {
                Ok(vec![ParsedLine {
                    token: v["item"]["text"].as_str().map(String::from),
                    usage: None,
                }])
            }
            Some("turn.completed") => Ok(vec![ParsedLine::usage(TokenUsage {
                input: v["usage"]["input_tokens"].as_u64(),
                output: v["usage"]["output_tokens"].as_u64(),
            })]),
            Some("error") | Some("turn.failed") => Err(LlmError::Cli(
                v["error"]["message"]
                    .as_str()
                    .or_else(|| v["message"].as_str())
                    .unwrap_or("codex turn failed")
                    .to_string(),
            )),
            _ => Ok(vec![]),
        }
    }
}

/// `opencode run --format json`: `text` events carry CUMULATIVE
/// `part.text` per `part.id` — the stream emits only the new suffix.
/// `error` events abort; tool/step events are ignored (text-only view).
#[derive(Default)]
pub(crate) struct OpencodeParser {
    parts: HashMap<String, String>,
}

impl AgentParser for OpencodeParser {
    fn line(&mut self, line: &str) -> Result<Vec<ParsedLine>, LlmError> {
        let Ok(v) = serde_json::from_str::<Value>(line) else {
            return Ok(vec![]);
        };
        match v["type"].as_str() {
            Some("text") => {
                let id = v["part"]["id"].as_str().unwrap_or_default().to_string();
                let text = v["part"]["text"].as_str().unwrap_or_default();
                let prev = self.parts.insert(id, text.to_string()).unwrap_or_default();
                let suffix = text.strip_prefix(&prev).unwrap_or(text);
                Ok(if suffix.is_empty() {
                    vec![]
                } else {
                    vec![ParsedLine {
                        token: Some(suffix.to_string()),
                        usage: None,
                    }]
                })
            }
            Some("error") => Err(LlmError::Cli(
                v["error"]["data"]["message"]
                    .as_str()
                    .or_else(|| v["error"]["name"].as_str())
                    .unwrap_or("opencode error")
                    .to_string(),
            )),
            _ => Ok(vec![]),
        }
    }
}

/// `gemini -p --output-format stream-json`: assistant `message` events
/// with `"delta":true` carry text; the terminal `result` event carries
/// stats. Event names verified against the installed binary — adjust
/// here, never the caller.
pub(crate) struct GeminiParser;

impl AgentParser for GeminiParser {
    fn line(&mut self, line: &str) -> Result<Vec<ParsedLine>, LlmError> {
        let Ok(v) = serde_json::from_str::<Value>(line) else {
            return Ok(vec![]);
        };
        match v["type"].as_str() {
            Some("message") if v["role"].as_str() == Some("assistant") => {
                Ok(vec![ParsedLine {
                    token: v["content"].as_str().map(String::from),
                    usage: None,
                }])
            }
            Some("result") => {
                if v["status"].as_str() == Some("error") {
                    return Err(LlmError::Cli(
                        v["error"]["message"]
                            .as_str()
                            .unwrap_or("gemini error")
                            .to_string(),
                    ));
                }
                Ok(vec![ParsedLine::usage(TokenUsage {
                    input: v["stats"]["input_tokens"].as_u64(),
                    output: v["stats"]["output_tokens"].as_u64(),
                })])
            }
            _ => Ok(vec![]),
        }
    }
}
```

- [ ] **Step 4: Run tests to verify they pass**

Run: `cd apps/native/src-tauri && cargo test agents::`
Expected: all parser + harness tests PASS.

- [ ] **Step 5: Commit**

```bash
git add apps/native/src-tauri/src/llm/agents.rs
git commit -m "llm/agents: per-agent event parsers"
```

---

### Task 5: Chain wiring + `agents_status` + devin live models

**Files:**

- Modify: `apps/native/src-tauri/src/commands/providers.rs`
- Create: `apps/native/src-tauri/src/commands/agents.rs`
- Modify: `apps/native/src-tauri/src/commands/mod.rs` (`mod agents;` + `pub(crate) use agents::*;`)
- Modify: `apps/native/src-tauri/src/lib.rs` (`agents_status,` in `generate_handler!`)
- Modify: `apps/native/src-tauri/src/tests.rs` (contract asserts)

**Interfaces:**

- Consumes: `make_agent_provider`, `resolve_binary`, `spec_for` (Task 3);
  `AgentPrefs::entry_for`/`workdir_for` (Task 2); `is_cli`/`model_optional`
  (Task 1).
- Produces: command `agents_status` →
  `Vec<{id:String, installed:bool, resolved_path:String, version:String,
  auth_hint:String, workdir:String}>`.

- [ ] **Step 1: Write the failing tests**

In `src-tauri/src/tests.rs`:

```rust
/// `agents_status` is registered, wraps the spec table, and stays
/// callable at any gate (status probes are read-only).
#[test]
fn agents_status_is_in_the_command_contract() {
    let lib = include_str!("lib.rs");
    assert!(lib.contains(concat!("agents", "_status,")));
    let src = include_str!("commands/agents.rs");
    assert!(src.contains("pub(crate) async fn agents_status("));
    assert!(src.contains("spec_for("));
    assert!(src.contains("resolve_binary("));
}

/// Agent candidates: no key requirement, no model requirement, but the
/// binary must resolve — a missing CLI must never head the chain.
#[test]
fn agent_candidates_require_resolvable_binary() {
    let src = include_str!("commands/providers.rs");
    assert!(src.contains("kind.is_cli()"));
    assert!(src.contains("resolve_binary("));
    assert!(src.contains("model_optional()"));
}
```

- [ ] **Step 2: Run tests to verify they fail**

Run: `cd apps/native/src-tauri && cargo test agents_status agent_candidates`
Expected: FAIL — `agents_status` and the candidate arm don't exist.

- [ ] **Step 3: Implement**

`commands/providers.rs` — inside `provider_candidates`' `filter_map`, add
a cli arm before the generic provider construction:

```rust
        .filter_map(|id| {
            let kind = ProviderKind::from_str(id)?;
            if kind.is_cli() {
                // Agents: no key, no required model — but the binary
                // must resolve or the candidate can't answer.
                let entry = cfg.agents.entry_for(id);
                let workdir = cfg.agents.workdir_for(id);
                let model = cfg.providers.model_for(id);
                return llm::agents::make_agent_provider(kind, model, entry, workdir)
                    .map(|provider| ProviderCandidate {
                        id: id.clone(),
                        provider: std::sync::Arc::from(provider),
                        model,
                    });
            }
            let api_key = ks.key(id);
            // … existing generic path unchanged …
```

(`provider` field is `Arc<dyn llm::Provider>` — `Arc::from` converts
`Box<dyn Provider>` directly, matching how the existing arm constructs
its candidate.)

Also in `model_list_available`, add a `Devin` arm before the catch-all:

```rust
        Some(ProviderKind::Devin) => {
            let (bin, workdir) = {
                let cfg = state.config.lock();
                let entry = cfg.agents.entry_for("devin");
                (
                    llm::agents::spec_for(ProviderKind::Devin)
                        .and_then(|s| llm::agents::resolve_binary(&entry, s)),
                    cfg.agents.workdir_for("devin"),
                )
            };
            match bin {
                Some(bin) => llm::agents::devin_models(&bin, &workdir).await,
                None => Vec::new(),
            }
        }
```

New `commands/agents.rs`:

```rust
use crate::*;

/// One row of the `agents_status` payload — detection for the
/// Settings → Providers cli rows and `model_list_available`'s live
/// agent lists. `installed`/`resolved_path`/`version` describe the
/// binary; `auth_hint` is the static per-agent login guidance shown
/// when a send fails auth; `workdir` is the resolved spawn cwd.
#[derive(serde::Serialize)]
pub(crate) struct AgentStatus {
    id: String,
    installed: bool,
    resolved_path: String,
    version: String,
    auth_hint: String,
    workdir: String,
}

/// Probe every cli agent's binary — installed?, where, which version.
/// Read-only and safe at any gate; each probe is a `--version`-style
/// spawn bounded by a short timeout so a hung binary can't stall prefs.
#[tauri::command]
pub(crate) async fn agents_status(state: State<'_, AppState>) -> Vec<AgentStatus> {
    let cfg = state.config.lock().clone();
    let mut out = Vec::new();
    for kind in ProviderKind::ALL.iter().filter(|k| k.is_cli()) {
        let spec = llm::agents::spec_for(*kind).expect("cli kinds have specs");
        let entry = cfg.agents.entry_for(kind.as_str());
        let workdir = cfg.agents.workdir_for(kind.as_str());
        let bin = llm::agents::resolve_binary(&entry, spec);
        let version = match &bin {
            Some(bin) => probe_version(bin, spec.probe_args).await,
            None => String::new(),
        };
        out.push(AgentStatus {
            id: kind.as_str().to_string(),
            installed: bin.is_some(),
            resolved_path: bin
                .map(|b| b.to_string_lossy().into_owned())
                .unwrap_or_default(),
            version,
            auth_hint: spec.auth_hint.to_string(),
            workdir,
        });
    }
    out
}

/// `<bin> --version`-ish probe → first non-empty stdout line, bounded.
async fn probe_version(bin: &std::path::Path, args: &[&str]) -> String {
    let fut = tokio::process::Command::new(bin)
        .args(args)
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true)
        .output();
    match tokio::time::timeout(std::time::Duration::from_secs(5), fut).await {
        Ok(Ok(o)) if o.status.success() => String::from_utf8_lossy(&o.stdout)
            .lines()
            .find(|l| !l.trim().is_empty())
            .unwrap_or_default()
            .trim()
            .chars()
            .take(80)
            .collect(),
        _ => String::new(),
    }
}
```

`commands/mod.rs`: add `mod agents;` and `pub(crate) use agents::*;`.
`lib.rs`: add `agents_status,` to `generate_handler!`.
`llm/agents.rs`: make `spec_for`/`resolve_binary` reachable — they are
`pub`; ensure `pub(crate) mod agents` in `llm/mod.rs` (not just `mod`).

`devin_models` in `llm/agents.rs` (appended):

```rust
/// `devin models list --format json` → model ids for the Settings
/// datalist. Any failure → empty (the every-failure-is-[] contract
/// `model_list_available` already keeps for Ollama/compatible).
pub async fn devin_models(bin: &Path, workdir: &str) -> Vec<String> {
    let fut = tokio::process::Command::new(bin)
        .args(["models", "list", "--format", "json"])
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
    // Accept either a bare array or {"models":[…]}; each entry's id/name.
    let list = v.as_array().or_else(|| v["models"].as_array());
    list.map(|arr| {
        arr.iter()
            .filter_map(|m| {
                m["id"].as_str().or_else(|| m["name"].as_str()).map(String::from)
            })
            .collect()
    })
    .unwrap_or_default()
}
```

- [ ] **Step 4: Run tests to verify they pass**

Run: `cd apps/native/src-tauri && cargo test`
Expected: all green including the new contract tests.

- [ ] **Step 5: Commit**

```bash
git add apps/native/src-tauri/src/
git commit -m "commands: agents_status, cli candidates, devin live models"
```

---

### Task 6: Webview — provider defs, prefs data, cli card branch

**Files:**

- Modify: `apps/native/src/lib/providers.ts`
- Modify: `apps/native/src/lib/commands.ts` (types + wrapper)
- Modify: `apps/native/src/components/prefs/types.ts`
- Modify: `apps/native/src/views/Prefs.tsx`
- Modify: `apps/native/src/components/prefs/ProviderCard.tsx`
- Modify: `apps/native/src/components/prefs/Onboarding.tsx` (skip cli defs — locate the `PROVIDERS`/`providerFor` iteration and filter)
- Create: `apps/native/src/__tests__/lib/providers.test.ts`
- Create: `apps/native/src/__tests__/components/prefs/ProviderCard.test.tsx`

**Interfaces:**

- Consumes: `agents_status` payload shape (Task 5); existing
  `ProviderDef`, `PrefsData`, `ProviderCard` props.
- Produces: `ProviderDef.cli?: boolean`; `AgentStatus` type;
  `agentsStatus()`; `PrefsData.agents: AgentStatus[]`;
  `providerFor(id)` returns cli defs too.

- [ ] **Step 1: Write the failing tests**

`src/__tests__/lib/providers.test.ts`:

```ts
import { describe, expect, test } from 'bun:test';
import { orderedProviders, providerFor, PROVIDERS } from '@/lib/providers';

describe('agent cli providers', () => {
  test('catalog gains the five cli defs after compatible', () => {
    expect(PROVIDERS.map((p) => p.id)).toEqual([
      'openai', 'anthropic', 'gemini', 'openrouter', 'ollama',
      'compatible', 'claude-code', 'codex', 'opencode',
      'gemini-cli', 'devin',
    ]);
    for (const id of ['claude-code', 'codex', 'opencode', 'gemini-cli', 'devin']) {
      expect(providerFor(id)?.cli).toBe(true);
      expect(providerFor(id)?.keyOptional).toBe(true);
    }
  });

  test('orderedProviders keeps config order and appends missing ids', () => {
    const ordered = orderedProviders(['devin', 'openai']);
    expect(ordered[0].id).toBe('devin');
    expect(ordered[1].id).toBe('openai');
    expect(ordered).toHaveLength(PROVIDERS.length);
    // Unknown ids skip; agents present even before first reorder.
    expect(ordered.some((d) => d.id === 'claude-code')).toBe(true);
  });
});
```

`src/__tests__/components/prefs/ProviderCard.test.tsx` — follow the
existing test setup style (look at `__tests__/components/prefs/MemoryTab.test.tsx`
for the happy-dom render + invoke-mock pattern; mirror its mocking of
`@/lib/commands`). Required cases:

```ts
// cli row: renders no key input; usable iff installed; model field is
// free text whose commit calls model_set_selected; not-installed shows
// the install hint and a disabled enable switch.
test('cli row hides the key field and enables only when installed', ...)
test('cli row free-text model writes model_set_selected', ...)
test('cli row shows path · version when installed', ...)
test('cli row shows install hint when the binary is missing', ...)
```

- [ ] **Step 2: Run tests to verify they fail**

Run: `bun test src/__tests__/lib/providers.test.ts src/__tests__/components/prefs/ProviderCard.test.tsx`
Expected: FAIL — `cli` defs/`PrefsData.agents` don't exist.

- [ ] **Step 3: Implement**

`providers.ts` — extend `ProviderDef` and append five defs:

```ts
export interface ProviderDef {
  id: string;
  label: string;
  keyPlaceholder: string;
  keyOptional?: boolean;
  compat?: boolean;
  defaultModel?: string;
  /** Local coding-agent CLI — no key field; detection via agents_status. */
  cli?: boolean;
}
```

Append (after `compatible`):

```ts
  { id: 'claude-code', label: 'Claude Code', keyPlaceholder: '', keyOptional: true, cli: true },
  { id: 'codex', label: 'Codex CLI', keyPlaceholder: '', keyOptional: true, cli: true },
  { id: 'opencode', label: 'OpenCode', keyPlaceholder: '', keyOptional: true, cli: true },
  { id: 'gemini-cli', label: 'Gemini CLI', keyPlaceholder: '', keyOptional: true, cli: true },
  { id: 'devin', label: 'Devin', keyPlaceholder: '', keyOptional: true, cli: true },
```

`commands.ts` — types + wrapper:

```ts
/** `agents_status` row — detection for Settings → Providers cli rows. */
export interface AgentStatus {
  id: string;
  installed: boolean;
  resolved_path: string;
  version: string;
  auth_hint: string;
  workdir: string;
}

export interface AgentEntry {
  command: string;
  workdir: string;
  extra_args: string[];
}

/** Serde `flatten`s the per-agent entries onto this object —
 * `{workdir: string, "<agent-id>": AgentEntry}`; there is no
 * `agents`/`entries` key on the wire. */
export interface AgentPrefs {
  workdir: string;
  [agentId: string]: AgentEntry | string;
}

export const agentsStatus = () => invoke<AgentStatus[]>('agents_status');
```

Add `agents: AgentPrefs;` to `interface Config`.

`prefs/types.ts`: `agents: AgentStatus[];` on `PrefsData`.

`Prefs.tsx`: add `agentsStatus` to the boot `Promise.all` (4th → 5th
tuple), store `const [agents, setAgents] = useState<AgentStatus[]>([])`,
pass `agents` + a no-op-needed setter into the `PrefsData` object (match
how `status`/`config`/`selected` flow — `setAgents` isn't required by
`PrefsData`; read-only load is fine).

`ProviderCard.tsx` — `def.cli` branch:

- `isSet` → `agent?.installed ?? false` where
  `const agent = data.agents.find((a) => a.id === def.id)`.
- `usable` → `def.cli ? !!agent?.installed : (existing expr)`.
- `enableHint` → `'Install the CLI first'` when not installed.
- `stateText` → installed ? `` `${agent.resolved_path} · ${agent.version}` `` : `'not installed'`.
- Body (`open` section): `def.cli &&` block renders — detection note
  (`PROV_NOTE`): path + version, or "`<bin>` not found on PATH — install
  it and reopen Settings"; a free-text Model `Input` mirroring the
  compat free-text field (`list=` + `<datalist>` populated from
  `models`), committing via `chooseModel`; a read-only workdir line
  (`agents.workdir` resolved, from `agent.workdir`); and a
  `PROV_NOTE` line: "Runs its own tools in that folder — the chat shows
  text only." No key `Input`, no Save button.
- Keep the `<select>` for non-cli defs; cli defs use the compat-style
  `Input`+`datalist` (model lists are free-form).

`Onboarding.tsx`: wherever provider defs iterate for the BYOK step,
filter `PROVIDERS.filter((d) => !d.cli)` — grep for `PROVIDERS` usage in
that file and wrap.

- [ ] **Step 4: Run tests to verify they pass**

Run: `bun test src/__tests__` then `bun test` (full suite)
Expected: all green.

- [ ] **Step 5: Commit**

```bash
git add apps/native/src/
git commit -m "prefs: cli agent provider rows with detection status"
```

---

### Task 7: Verification sweep

**Files:** none — verification only.

- [ ] **Step 1: Full test suite**

```bash
cd apps/native/src-tauri && cargo test
cd ../../.. && bun test
```

Expected: all green.

- [ ] **Step 2: Verify event formats against installed binaries** (the
spec's verify-at-impl list — run whichever CLIs exist on the machine):

```bash
claude -p "say hi" --output-format stream-json --verbose --include-partial-messages </dev/null | head -30
echo "say hi" | codex exec --json --skip-git-repo-check | head -30
opencode run --format json "say hi" | head -30
gemini -p "say hi" --output-format stream-json </dev/null | head -30
```

Adjust the Task 4 parsers/fixtures to the OBSERVED event shapes — never
the tests to match a guessed schema. Note deviations in the spec's
verify list and mark them resolved.

- [ ] **Step 3: Manual smoke** — `bun run build:dev`, enable one agent in
Settings → Providers (detection line shows path · version), send an ask,
confirm streamed reply + `ask:done` provider id; cancel mid-stream and
confirm the child process is gone (`pgrep -fl 'claude -p'` empty).

- [ ] **Step 4: Commit any adjustments** — parser fixes, spec verify-list
resolution notes.
