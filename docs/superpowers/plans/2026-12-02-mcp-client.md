# MCP Client Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Speak MCP over stdio so any standard server's tools appear in the same registry, approval gate, and Settings surface as the built-in tools — servers spawn lazily, survive death with one honest retry, and are editable in Settings → Tools.

**Architecture:** `[[mcp.servers]]` rows in `config.toml` (name/command/args/env) drive a new `tools/mcp.rs` module: a hand-rolled newline-delimited JSON-RPC 2.0 client (`Rpc`, transport-agnostic over async pipes — the seam a future HTTP transport uses) plus an `McpService` lifecycle owner (lazy spawn, `initialize` → `notifications/initialized` → `tools/list` handshake, tools cached as `mcp:<server>:<tool>`, death → error results + exactly one respawn on the next send). `ToolRegistry` holds `Arc<McpService>` and routes `mcp:`-prefixed names through it, so the ask loop, the approval gate, `tools_status`, and preset narrowing (later milestone) all get MCP-aware behavior through the one registry API they already use. Settings → Tools gains an MCP server editor plus per-server state via new `mcp_status`/`mcp_reload` commands.

**Tech Stack:** Rust (Tauri 2), tokio (`process`/`io-util` — already present via `features = ["full"]`, VERIFIED in `Cargo.toml:37`; **no new dependencies** — the rmcp crate is deliberately rejected for dependency-tree weight), serde_json, parking_lot; React 19 webview (Vite + Tailwind 4, bun).

**Spec:** `docs/superpowers/specs/2026-12-01-tools-skills-mcp-design.md` (milestone 3 only)

**Scope:** This plan ships ONLY the spec's milestone 3: MCP client + `[[mcp.servers]]` config + Settings section. The preset-allowlist milestone (4) is NOT in scope. Milestones 1–2 (llm tool types, adapters, registry, eight built-ins, agentic loop, approval card, Tools tab) are already shipped — this plan extends them.

## Global Constraints

- bun for all JS package/script work; `cargo test` in `apps/native/src-tauri` for Rust; `bun test` for webview tests under `apps/native/src/__tests__/` only (mirror the source layout).
- React components: arrow functions, named exports, `Icon`-suffixed lucide names via `@marvis/ui` (its export list is explicit — new icons must be added to `packages/ui/src/index.ts`; this plan needs none — `RefreshCwIcon`/`Trash2Icon` already exist).
- IPC boundary: every command gets a typed wrapper in `src/lib/commands.ts`; every event an `EV_*` const + payload type in `src/lib/events.ts`; components never call `invoke()`/`listen()` directly — `useTauriEvent` only. (This plan adds NO new events — MCP has no live event stream; `mcp_status` is the read model.)
- Rust commands: `Result<T, String>` errors as user-surfaceable strings (no internal paths, keys, env values, or panic text), snake_case params (JS sends camelCase), register in `tauri::generate_handler!` and mirror in `commands.ts` in the same commit.
- `#[serde(default)]` on every config section/field; malformed hand-edited rows drop in `Config::normalize` while write-path validation rejects.
- Config writes: `config::save` (atomic) then `let _ = app.emit("config:changed", &updated);` — the established convention.
- **Never hold a `parking_lot` guard across `.await`** — clone out, drop, then await. `tokio::sync::Mutex` only when a guard must cross `.await` (the per-server lifecycle `gate`). Never hold any state lock across `run_on_main_thread`/menu calls.
- Lock order for this plan: per-server `gate` (tokio) → server `state`/`params` (parking_lot) → and the service `servers` map → server `state` (map first, state second — never the reverse). `state`/`params` are leaf locks.
- Secrets: MCP server `env` values must never appear in logs or error strings, and are never emitted outside the config channel (`config_get`/`config:changed` already carries the whole non-secret config — `mcp_status` does NOT echo `env`). Server stderr drains at `log::debug` only.
- MCP tool output is untrusted content — the existing `<tools>` system-prompt directive already covers it; MCP results feed back as text exactly like built-ins.
- Every task ends green (`cargo test` / `bun test` passing) and committed. Work from the repo root `/Users/chenillen/Codes/Projects/MarvisLLC/marvis`.
- AGENTS.md rules 10–21 apply throughout.

## Verified code anchors (read these before editing)

- `ToolRegistry` (immutable built-in catalog): `src-tauri/src/tools/mod.rs:55-126` — `tools: Vec<BuiltInTool>`, `by_name: HashMap<String, usize>`; `specs(&self, disabled: &[String]) -> Vec<ToolSpec>` (:83), `is_known(&self, name) -> bool` (:91), `async execute(&self, name, args: Value, ctx: &ToolContext) -> Result<ToolOutput, String>` (:99) with `TOOL_CONTENT_CAP = 8000` truncation inside (:62,113). `ToolOutput { content: String, image_jpeg: Option<Vec<u8>> }` pub(crate) (:18). `ToolContext { app: Option<AppHandle>, shot: fn() -> anyhow::Result<Option<Frame>> }` (:35).
- The agentic loop: `src-tauri/src/ask/tools.rs` — `MAX_TOOL_CALLS = 8` (:38); `ToolRunConfig` fields (:66-86): `specs`, `registry: Arc<ToolRegistry>`, `ctx`, `pending`, `run`, `session_id`, `config: Arc<Mutex<Config>>`, `app: Option<AppHandle>`, `max_calls`; `resolve_call`'s `is_known` gate (:151) and `execute_call` → `registry.execute` (:122-140). Unknown/disabled/denied all become `is_error` `ToolResult`s — MCP slots in unchanged.
- Specs snapshot + `ToolRunConfig` construction: `src-tauri/src/ask/mod.rs` — the config-lock tuple at :738-797 (`deps.tools.specs(&cfg.tools.disabled)` at :795) and the `tool_run` build at :873-892; the spawned task starts at :898, `send_chain` invoked at :920 with `tools: tool_run` at :947.
- `Deps<'a>`: `ask/mod.rs:207-237` (`tools` at :224); constructed in `state.rs:131-149`; `AppState.tools` at `state.rs:65`, prod literal `lib.rs:215`, test literal `state.rs:208`. `AppState::user_path` async capture at `state.rs:154-158`, sync `Option<&str>` read in `Deps` at :147.
- Config: `config/mod.rs` — `Config` sections :22-46, `normalize()` :84-199 (the `[tools]` hygiene at :173-198 ALREADY keeps `mcp:`-prefixed grants in `allowed` and strips them from `disabled`), `save_to` atomic :203. `config/prefs.rs` — `ToolPrefs` :499-508 (the copy pattern), `apply_prompts_config`/`validate_custom` whole-list-write pattern at :282-298 and `presets.rs:146-160`. `commands/config.rs` `config_set` dispatch chain :96-99.
- Commands: `commands/tools.rs` — `tools_status` (:7), `tool_set_disabled` (:28 — note it gates on `state.tools.is_known`, which becomes MCP-aware in Task 4: an explicit `mcp:` reject must be added), `tool_set_grant` (:56 — already accepts `mcp:` names by design). Registration: `lib.rs:386-388` (`tools_status, tool_set_disabled, tool_set_grant,`). Contract tests: `src/tests.rs` (the `include_str!` + `concat!` pattern, e.g. :40-60).
- Webview: `src/lib/commands.ts` — `ToolInfo`/`toolsStatus`/`toolSetDisabled`/`toolSetGrant` :379-397; `Config` interface :217-230; `configSet` :952. `src/components/prefs/ToolsTab.tsx` (the whole file — refresh on `EV_CONFIG_CHANGED` :40, per-row badge+revoke+switch). `src/components/prefs/PresetsTab.tsx` — the list-editor pattern this plan copies for the MCP editor (confirmed-list ref + serialized `writes` chain :38-64, inline editor row :146-212). `src/components/prefs/bits.tsx` — `PrefRow`/`Switch`/`Tag`. `src/lib/events.ts:201` `EV_CONFIG_CHANGED`, `useTauriEvent` :225.
- Login-shell PATH: `shellenv.rs` (why GUI apps can't resolve `npx`); `llm/agents.rs:605-607` (`apply_env_path` — the exact pattern MCP spawns copy) and :808-826 (`kill_on_drop(true)` + stderr drain task spawn pattern).
- `futures_util` is a direct dependency (`Cargo.toml:40`) — `join_all` is available for concurrent per-server ensures.
- Test conventions: `ask/tests.rs` — `ToolRegistry::new()` construction sites at :4916, :4990, :5073, :5137 (mechanical signature-update sites in Task 4), the `tool_run` helper at :4887-4908. `tools/mod.rs` tests at :128-147. `src/tests.rs` contract tests.

## Design decisions (binding for every task)

1. **The seam is a registry delegate, not loop routing.** `ToolRegistry::new(mcp: Arc<McpService>)` stores the service; `is_known`/`specs`/`execute` route `mcp:`-prefixed names internally. Justification: every consumer — the loop's gates, kick's spec build, `tools_status`, and milestone-4 preset narrowing — already talks to the registry; routing in `ask/tools.rs` would fork all of those call sites (and the grant/disabled config logic) instead of one constructor.
2. **"First tool use" (spec) = the first time the server's tool list is needed** — the first Ask send that advertises tools (plus defensively any `tools/call` hitting a never-spawned slot). Each send runs `ensure_all` inside the spawned stream task BEFORE building `ToolRunConfig.specs` — spawn+handshake is bounded per server (30 s, concurrent across servers) so a broken server stalls one send once, never app start, and MCP tools advertise from the very first send.
3. **Death semantics (spec: "single retry, no restart loop"):** per distinct spawn params (row + env PATH), a dead server earns exactly ONE automatic respawn, attempted by the next send's `ensure_all`. A retry failure (or no retry left) leaves the server dead until `mcp_reload` or a config/PATH change re-arms the budget. In-flight calls at death error as `ToolResult`s; calls hitting a dead server error fast WITHOUT respawning inline.
4. **Advertising vs knowing:** `specs()` (the advertised merge) yields ALIVE servers' cached tools only — a dead server's tools are never advertised. `is_known` resolves against the cache that survives death, so a model calling a just-died server mid-run gets an honest "server is dead" error instead of "unknown tool".
5. **`tools/call` budget:** 120 s timeout (the spec is silent; a hung third-party server must not wedge a run the user can't stop — `execute_call` is not cancel-aware). Timeout = transport failure: kill + mark dead. Handshake budget: 30 s total (a cold `npx -y` package download is the slow case).
6. **`isError: true` in a `tools/call` result maps to `Err`** — the loop turns it into an `is_error` `ToolResult` either way; the server stays alive (tool-level errors are not deaths). JSON-RPC error responses likewise. Only transport failures (pipe EOF, write error, timeout, spawn/handshake failure) mark death.
7. **Config writes reconcile lazily** — no auto-respawn on `config_set('mcp.servers')`. Removed servers' children die on the next send's `ensure_all` or immediately on `mcp_reload`; the Settings copy says so. (Deliberate spec-minimal choice — reload is the explicit convergence path.)
8. **Test fixture:** `src-tauri/tests/fixtures/fake_mcp_server.py` — a complete line-delimited JSON-RPC echo server in python3 (present on macOS dev machines). Framing is unit-tested against `tokio::io::duplex` pairs (no child needed); the fixture covers real spawn/handshake/call/death integration and every fixture test SKIPS gracefully when `python3` is absent.

---

### Task 1: `[[mcp.servers]]` config — prefs, validation, normalize, `config_set` key, TS types

The config foundation everything later reads. Follows the `prompts.custom` whole-list-write pattern exactly: write-path validation rejects bad rows, load-path normalization drops them.

**Files:**

- Modify: `apps/native/src-tauri/src/config/prefs.rs`
- Modify: `apps/native/src-tauri/src/config/mod.rs`
- Modify: `apps/native/src-tauri/src/config/tests.rs`
- Modify: `apps/native/src-tauri/src/commands/config.rs` (one dispatch line + doc)
- Modify: `apps/native/src/lib/commands.ts` (mirror types)

**Interfaces — produces (Tasks 3/5/6 consume):**

```rust
// config/prefs.rs
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct McpPrefs {
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub servers: Vec<McpServerPref>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct McpServerPref {
    pub name: String,                    // [a-z0-9-], 1–32, unique — the mcp:<name>:<tool> segment
    pub command: String,                 // spawn binary (PATH-resolved or absolute)
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub args: Vec<String>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub env: BTreeMap<String, String>,
}

pub(crate) fn validate_mcp_server(s: &McpServerPref) -> Result<(), String>;
pub(crate) fn validate_mcp_servers(list: Vec<McpServerPref>) -> Result<Vec<McpServerPref>, String>;
pub(crate) fn apply_mcp_config(mcp: &mut McpPrefs, key: &str, value: &serde_json::Value) -> Result<bool, String>;
```

```rust
// config/mod.rs — Config gains:
    /// stdio MCP servers — see [`McpPrefs`].
    pub mcp: McpPrefs,
```

```ts
// commands.ts
export interface McpServerPref { name: string; command: string; args: string[]; env: Record<string, string>; }
export interface McpPrefs { servers: McpServerPref[]; }
// Config gains:  mcp: McpPrefs;
```

- [ ] **Step 1: Write the failing config tests**

In `apps/native/src-tauri/src/config/tests.rs` append (note: the file already has `tempfile_dir` and `use super::*`):

```rust
// ---------------------------------------------------------------------------
// `[mcp]` — stdio server rows: validate on write, drop on load.
// ---------------------------------------------------------------------------

fn server(name: &str, command: &str) -> McpServerPref {
    McpServerPref {
        name: name.into(),
        command: command.into(),
        args: vec!["-y".into()],
        env: std::collections::BTreeMap::new(),
    }
}

#[test]
fn mcp_servers_validate_on_write() {
    let ok = validate_mcp_servers(vec![server("filesystem", "npx")]).unwrap();
    assert_eq!(ok[0].name, "filesystem");

    // Names: non-empty, unique, [a-z0-9-] only.
    assert!(validate_mcp_servers(vec![server("", "npx")]).is_err());
    assert!(validate_mcp_servers(vec![server("Bad Name", "npx")]).is_err());
    assert!(validate_mcp_servers(vec![server("UPPER", "npx")]).is_err());
    assert!(validate_mcp_servers(vec![server("under_score", "npx")]).is_err());
    assert!(validate_mcp_servers(vec![server(&"x".repeat(33), "npx")]).is_err());
    assert!(validate_mcp_servers(vec![server("a-b-1", "npx")]).is_ok());
    assert!(
        validate_mcp_servers(vec![server("dup", "npx"), server("dup", "other")]).is_err(),
        "duplicate names reject"
    );
    // Command: non-empty after trim.
    assert!(validate_mcp_servers(vec![server("fs", "  ")]).is_err());
    // Fields trim on write.
    let trimmed = validate_mcp_servers(vec![server(" fs ", " npx ")]).unwrap();
    assert_eq!(trimmed[0].name, "fs");
    assert_eq!(trimmed[0].command, "npx");
}

#[test]
fn mcp_servers_apply_through_config_key() {
    let mut mcp = McpPrefs::default();
    let rows = vec![server("fs", "npx")];
    assert!(
        apply_mcp_config(&mut mcp, "mcp.servers", serde_json::to_value(&rows).unwrap()).unwrap()
    );
    assert_eq!(mcp.servers.len(), 1);
    // Unknown keys pass through untouched.
    assert!(!apply_mcp_config(&mut mcp, "mcp.other", json!(1)).unwrap());
    // A rejected write leaves the old list intact.
    assert!(
        apply_mcp_config(&mut mcp, "mcp.servers", json!([{ "name": "", "command": "x" }])).is_err()
    );
    assert_eq!(mcp.servers.len(), 1);
}

#[test]
fn mcp_servers_serde_roundtrip_and_normalize_drops() {
    let dir = tempfile_dir();
    let path = dir.join("config.toml");
    std::fs::write(
        &path,
        "[[mcp.servers]]\n\
         name = \"filesystem\"\n\
         command = \"npx\"\n\
         args = [\"-y\", \"@modelcontextprotocol/server-filesystem\", \"/tmp\"]\n\
         env = { LOG_LEVEL = \"error\" }\n\
         \n\
         [[mcp.servers]]\n\
         name = \"Bad Name\"\n\
         command = \"npx\"\n\
         \n\
         [[mcp.servers]]\n\
         name = \"filesystem\"\n\
         command = \"duplicate-drops\"\n",
    )
    .unwrap();
    let cfg = Config::load_from(&path).unwrap();
    // The valid row survives with its full shape; the malformed row and
    // the duplicate drop in normalize.
    assert_eq!(cfg.mcp.servers.len(), 1);
    let row = &cfg.mcp.servers[0];
    assert_eq!(row.name, "filesystem");
    assert_eq!(row.args.len(), 3);
    assert_eq!(row.env.get("LOG_LEVEL").map(String::as_str), Some("error"));

    // A config written before the section existed loads defaults, and
    // the section round-trips through save.
    std::fs::write(&path, "[app]\nonboarding_done = true\n").unwrap();
    let cfg = Config::load_from(&path).unwrap();
    assert!(cfg.mcp.servers.is_empty());
    cfg.save_to(&path).unwrap();
    let reloaded = Config::load_from(&path).unwrap();
    assert!(reloaded.mcp.servers.is_empty());
}
```

Run it — expect compile errors (`validate_mcp_servers` etc. don't exist):

```
cd apps/native/src-tauri && cargo test config:: 2>&1 | tail -5
```

Expected failure: `error[E0425]: cannot find function 'validate_mcp_servers' in this scope` (and friends).

- [ ] **Step 2: Implement the prefs types + validation**

In `apps/native/src-tauri/src/config/prefs.rs`, after the `ToolPrefs` block (line ~508), add:

```rust
/// `[mcp]` — stdio MCP servers, one `[[mcp.servers]]` row each. Servers
/// spawn lazily on first use (never at startup), so a broken row can't
/// slow the app down; the runtime lifecycle lives in `tools::mcp`.
/// `env` is plaintext in `config.toml` (0644) like every non-secret
/// pref — document it honestly, never log or echo the values.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct McpPrefs {
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub servers: Vec<McpServerPref>,
}

/// One `[[mcp.servers]]` row. `name` is the `mcp:<name>:<tool>`
/// namespace segment — uniqueness/charset enforced below because tool
/// names parse on it. `command`/`args`/`env` are the spawn contract:
/// the child inherits the app environment plus the login-shell PATH,
/// with `env` winning over both.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct McpServerPref {
    pub name: String,
    pub command: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub args: Vec<String>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub env: BTreeMap<String, String>,
}

/// One server row's shape — `name` is 1–32 chars of `[a-z0-9-]`
/// (lowercase only: it's a machine namespace, not a label), `command`
/// non-empty. The count/length caps are write-time hygiene against
/// crafted invokes, not real budgets.
pub(crate) fn validate_mcp_server(s: &McpServerPref) -> Result<(), String> {
    let name_ok = !s.name.is_empty()
        && s.name.len() <= 32
        && s
            .name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-');
    if !name_ok {
        return Err(format!(
            "invalid mcp server name {:?} — 1–32 chars of a-z, 0-9, '-'",
            s.name
        ));
    }
    if s.command.is_empty() || s.command.len() > 256 {
        return Err(format!(
            "mcp server {:?} needs a non-empty command (≤256 chars)",
            s.name
        ));
    }
    if s.args.len() > 64 || s.args.iter().any(|a| a.len() > 1024) {
        return Err(format!("mcp server {:?} has too many/long args", s.name));
    }
    if s.env.len() > 64
        || s
            .env
            .iter()
            .any(|(k, v)| k.is_empty() || k.len() > 128 || v.len() > 1024)
    {
        return Err(format!("mcp server {:?} has too many/long env vars", s.name));
    }
    Ok(())
}

/// `config_set('mcp.servers')` validation — a whole-list replace like
/// `prompts.custom`: the write REJECTS on the first bad row. Returns
/// the list with `name`/`command` trimmed.
pub(crate) fn validate_mcp_servers(list: Vec<McpServerPref>) -> Result<Vec<McpServerPref>, String> {
    if list.len() > 16 {
        return Err("at most 16 mcp servers".to_string());
    }
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::with_capacity(list.len());
    for mut s in list {
        s.name = s.name.trim().to_string();
        s.command = s.command.trim().to_string();
        validate_mcp_server(&s)?;
        if !seen.insert(s.name.clone()) {
            return Err(format!("duplicate mcp server name {:?}", s.name));
        }
        out.push(s);
    }
    Ok(out)
}

/// Apply the `mcp.*` config command keys — same handled-shape as
/// [`apply_prompts_config`].
pub(crate) fn apply_mcp_config(
    mcp: &mut McpPrefs,
    key: &str,
    value: &serde_json::Value,
) -> Result<bool, String> {
    match key {
        "mcp.servers" => {
            let raw: Vec<McpServerPref> = serde_json::from_value(value.clone())
                .map_err(|e| format!("mcp.servers must be an array of servers: {e}"))?;
            *mcp = McpPrefs {
                servers: validate_mcp_servers(raw)?,
            };
            Ok(true)
        }
        _ => Ok(false),
    }
}
```

- [ ] **Step 3: Wire `Config` + normalize + `config_set`**

In `apps/native/src-tauri/src/config/mod.rs`:

1. `Config` struct: after the `tools` field (:45) add:

```rust
    /// stdio MCP server rows — see [`McpPrefs`].
    pub mcp: McpPrefs,
```

1. `impl Default for Config`: after `tools: ToolPrefs::default(),` add `mcp: McpPrefs::default(),`.

2. In `normalize()`, immediately after the `[tools]` block ends (after the `self.tools.allowed.retain(...)` statement, :195-198) add:

```rust
        // `[mcp].servers` — like `[[prompts.custom]]`: malformed rows
        // and duplicate names drop; valid rows keep their full shape
        // (args/env are the spawn contract — opaque here).
        let mut seen = std::collections::HashSet::new();
        self.mcp.servers.retain_mut(|s| {
            s.name = s.name.trim().to_string();
            s.command = s.command.trim().to_string();
            validate_mcp_server(s).is_ok() && seen.insert(s.name.clone())
        });
```

In `apps/native/src-tauri/src/commands/config.rs`:

1. In the dispatch chain, after the `apply_agents_config` line (:99) add:

```rust
            key if config::apply_mcp_config(&mut cfg.mcp, key, &value)? => {}
```

1. In the doc comment's key list, extend the sentence after `` `prompts.custom` `` coverage — add: `` `mcp.servers` (array of `{name, command, args, env}` server rows — replaces the whole list; rejected rows fail the write), ``.

- [ ] **Step 4: Mirror the TS types**

In `apps/native/src/lib/commands.ts`, after the `ToolPrefs` interface (:211-214) add:

```ts
/** One `[[mcp.servers]]` row — a lazily-spawned stdio MCP server.
 *  `env` is plaintext in config.toml (0644) like every non-secret pref —
 *  never put real secrets in it. */
export interface McpServerPref {
  /** `[a-z0-9-]{1,32}`, unique — the `mcp:<name>:<tool>` namespace segment. */
  name: string;
  command: string;
  args: string[];
  env: Record<string, string>;
}

/** `[mcp]` section — stdio MCP server rows. */
export interface McpPrefs {
  servers: McpServerPref[];
}
```

In the `Config` interface (:217-230) after `tools: ToolPrefs;` add `mcp: McpPrefs;`.

Also extend the `configSet` doc comment (:941-951) key list with `` `mcp.servers` (array of `{name, command, args, env}` rows — replaces the whole list), ``.

- [ ] **Step 5: Run tests + typecheck, then commit**

```
cd apps/native/src-tauri && cargo test config:: 2>&1 | tail -5
cd apps/native && bun run check-types
```

Expect: all config tests pass; typecheck clean (the `Config` type addition is additive — every consumer reads fields, none construct the whole object literally except test mocks; if a test mock breaks, add `mcp: { servers: [] }` to it).

Commit:

```
git add -A && git commit -m "config: add [[mcp.servers]] prefs with validation"
```

---

### Task 2: `tools/mcp.rs` — newline-delimited JSON-RPC client core

The transport layer: framing + id-demux over generic async pipes, unit-tested against `tokio::io::duplex` — no child process, no MCP semantics yet. This IS the transport seam: `Rpc` knows nothing about stdio, so a future HTTP transport slots behind the same `call`/`notify` surface.

**Files:**

- Create: `apps/native/src-tauri/src/tools/mcp.rs`
- Modify: `apps/native/src-tauri/src/tools/mod.rs` (one `mod` line)

**Interfaces — produces (Task 3 consumes):**

```rust
pub(crate) enum RpcError {
    Transport(String),  // pipe dead/EOF/write failure/timeout — marks the server dead
    Server(String),     // JSON-RPC error object from a LIVE child — server stays up
}

pub(crate) struct Rpc { ... }
impl Rpc {
    pub(crate) fn new<W, R>(writer: W, reader: R, child: Option<tokio::process::Child>) -> Self
    where W: tokio::io::AsyncWrite + Unpin + Send + 'static,
          R: tokio::io::AsyncBufRead + Unpin + Send + 'static;
    pub(crate) async fn call(&self, method: &str, params: serde_json::Value) -> Result<serde_json::Value, RpcError>;
    pub(crate) async fn notify(&self, method: &str) -> Result<(), RpcError>;
    pub(crate) fn kill(&self);
}
```

- [ ] **Step 1: Write the failing framing tests**

Create `apps/native/src-tauri/src/tools/mcp.rs` containing ONLY this much for now (so the test file compiles against nothing — the red state is the missing items):

```rust
//! mcp — the MCP client: newline-delimited JSON-RPC 2.0 over a stdio
//! child process, hand-rolled on `tokio::process` (no rmcp dependency).
//! This module is the spec's transport seam: [`Rpc`] knows framing and
//! id-demux over generic async pipes and nothing about stdio — a future
//! HTTP transport replaces the pipe wiring, not the `call`/`notify`
//! surface. The lifecycle owner ([`McpService`]) lands in Task 3.

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

    /// Wire an `Rpc` to a scripted peer over a duplex pair — the test
    /// plays the server end by hand: read one request line, write one
    /// response line. No child process, no flakes.
    fn rpc_pair() -> (
        Rpc,
        tokio::io::BufReader<tokio::io::ReadHalf<tokio::io::DuplexStream>>,
        tokio::io::WriteHalf<tokio::io::DuplexStream>,
    ) {
        let (client, server) = tokio::io::duplex(64 * 1024);
        let (server_read, server_write) = tokio::io::split(server);
        let (client_read, client_write) = tokio::io::split(client);
        (
            Rpc::new(client_write, BufReader::new(client_read), None),
            BufReader::new(server_read),
            server_write,
        )
    }

    /// Read one request line off the server end and parse it.
    async fn read_request(
        reader: &mut tokio::io::BufReader<tokio::io::ReadHalf<tokio::io::DuplexStream>>,
    ) -> serde_json::Value {
        let mut line = String::new();
        reader.read_line(&mut line).await.unwrap();
        serde_json::from_str(line.trim()).unwrap()
    }

    #[tokio::test]
    async fn call_frames_one_json_object_per_line() {
        let (rpc, mut server_r, mut server_w) = rpc_pair();
        let server = tokio::spawn(async move {
            let req = read_request(&mut server_r).await;
            // Newline-delimited JSON-RPC 2.0 — no Content-Length headers.
            assert_eq!(req["jsonrpc"], "2.0");
            assert_eq!(req["method"], "tools/list");
            assert_eq!(req["params"], json!({}));
            let id = req["id"].as_u64().unwrap();
            server_w
                .write_all(
                    format!(
                        "{}\n",
                        json!({"jsonrpc":"2.0","id":id,"result":{"tools":[]}})
                    )
                    .as_bytes(),
                )
                .await
                .unwrap();
            server_w.flush().await.unwrap();
        });
        let result = rpc.call("tools/list", json!({})).await.unwrap();
        assert_eq!(result["tools"], json!([]));
        server.await.unwrap();
    }

    #[tokio::test]
    async fn responses_demux_by_id_out_of_order() {
        let (rpc, mut server_r, mut server_w) = rpc_pair();
        let server = tokio::spawn(async move {
            let first = read_request(&mut server_r).await;
            let second = read_request(&mut server_r).await;
            // Answer in REVERSE order — each call must still resolve its
            // own response.
            for req in [second, first] {
                let id = req["id"].as_u64().unwrap();
                let method = req["method"].as_str().unwrap().to_string();
                server_w
                    .write_all(
                        format!("{}\n", json!({"jsonrpc":"2.0","id":id,"result":{"method":method}}))
                            .as_bytes(),
                    )
                    .await
                    .unwrap();
            }
            server_w.flush().await.unwrap();
        });
        let (a, b) = tokio::join!(rpc.call("one", json!({})), rpc.call("two", json!({})));
        assert_eq!(a.unwrap()["method"], "one");
        assert_eq!(b.unwrap()["method"], "two");
        server.await.unwrap();
    }

    #[tokio::test]
    async fn error_objects_map_to_server_errors() {
        let (rpc, mut server_r, mut server_w) = rpc_pair();
        let server = tokio::spawn(async move {
            let req = read_request(&mut server_r).await;
            let id = req["id"].as_u64().unwrap();
            server_w
                .write_all(
                    format!(
                        "{}\n",
                        json!({"jsonrpc":"2.0","id":id,"error":{"code":-32601,"message":"method not found"}})
                    )
                    .as_bytes(),
                )
                .await
                .unwrap();
            server_w.flush().await.unwrap();
        });
        let err = rpc.call("nope", json!({})).await.unwrap_err();
        assert!(matches!(err, RpcError::Server(ref m) if m == "method not found"));
        server.await.unwrap();
    }

    #[tokio::test]
    async fn eof_fails_pending_calls_as_transport() {
        let (rpc, mut server_r, server_w) = rpc_pair();
        let server = tokio::spawn(async move {
            let _req = read_request(&mut server_r).await;
            drop(server_w); // close the pipe without answering — child-death shape
        });
        let err = rpc.call("tools/call", json!({})).await.unwrap_err();
        assert!(matches!(err, RpcError::Transport(_)));
        server.await.unwrap();
    }

    #[tokio::test]
    async fn notifications_carry_no_id() {
        let (rpc, mut server_r, _server_w) = rpc_pair();
        let server = tokio::spawn(async move {
            let req = read_request(&mut server_r).await;
            assert_eq!(req["method"], "notifications/initialized");
            assert!(req.get("id").is_none());
        });
        rpc.notify("notifications/initialized").await.unwrap();
        server.await.unwrap();
    }
}
```

Also register the module — in `apps/native/src-tauri/src/tools/mod.rs` after `pub(crate) mod builtins;` (:5) add:

```rust
pub(crate) mod mcp;
```

Run it — expect compile errors (`Rpc`, `RpcError` don't exist):

```
cd apps/native/src-tauri && cargo test tools::mcp 2>&1 | tail -5
```

Expected failure: `error[E0433]: failed to resolve: use of unresolved module or unlinked crate 'super'` / missing `Rpc` — the test module can't compile because the types don't exist.

- [ ] **Step 2: Implement the `Rpc` core**

In `apps/native/src-tauri/src/tools/mcp.rs`, insert the full implementation BETWEEN the module doc comment and the `#[cfg(test)]` block:

```rust
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use parking_lot::Mutex;
use serde_json::{json, Value};
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncWrite, AsyncWriteExt};
use tokio::sync::oneshot;

/// Why one rpc failed — the distinction drives the lifecycle:
/// `Transport` means the pipe/child is dead (the server is marked dead
/// and respawned on the next send); `Server` is a JSON-RPC error object
/// from a LIVE child — a tool-level outcome, the server stays up.
#[derive(Debug)]
pub(crate) enum RpcError {
    Transport(String),
    Server(String),
}

impl std::fmt::Display for RpcError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Transport(e) | Self::Server(e) => f.write_str(e),
        }
    }
}

/// One frame = one compact JSON object + `\n`. Newline-delimited
/// JSON-RPC — no Content-Length headers (the stdio framing MCP's
/// newline mode uses).
async fn write_frame(writer: &mut (dyn AsyncWrite + Unpin), frame: &Value) -> Result<(), String> {
    let mut bytes = serde_json::to_vec(frame).map_err(|e| e.to_string())?;
    bytes.push(b'\n');
    writer
        .write_all(&bytes)
        .await
        .map_err(|e| format!("write failed: {e}"))?;
    writer
        .flush()
        .await
        .map_err(|e| format!("flush failed: {e}"))
}

type Pending = Arc<Mutex<HashMap<u64, oneshot::Sender<Result<Value, RpcError>>>>>;

/// The demux loop: one JSON object per line; messages carrying an `id`
/// resolve their pending call (`result` → `Ok`, non-null `error` →
/// `Server`), anything else — notifications, server→client requests we
/// don't support (`capabilities: {}` told the server not to send any) —
/// is debug-logged and dropped. EOF or a read failure ends the loop and
/// fails every outstanding call with `Transport` — that EOF IS the
/// child-death signal the lifecycle relies on.
async fn read_loop<R>(mut reader: R, pending: Pending)
where
    R: AsyncBufRead + Unpin,
{
    let mut line = String::new();
    loop {
        line.clear();
        match reader.read_line(&mut line).await {
            Ok(0) => break, // EOF — the child closed stdout (dead or exiting)
            Ok(_) => {
                let trimmed = line.trim();
                if trimmed.is_empty() {
                    continue;
                }
                let Ok(msg) = serde_json::from_str::<Value>(trimmed) else {
                    log::debug!("mcp rpc: dropping non-JSON line ({trimmed:.80})");
                    continue;
                };
                let Some(id) = msg.get("id").and_then(Value::as_u64) else {
                    log::debug!("mcp rpc: dropping id-less message ({trimmed:.80})");
                    continue;
                };
                let Some(tx) = pending.lock().remove(&id) else {
                    log::debug!("mcp rpc: response for unknown id {id}");
                    continue;
                };
                if let Some(err) = msg.get("error").filter(|e| !e.is_null()) {
                    let message = err
                        .get("message")
                        .and_then(Value::as_str)
                        .unwrap_or("unknown server error");
                    let _ = tx.send(Err(RpcError::Server(message.to_string())));
                } else {
                    let _ = tx.send(Ok(msg.get("result").cloned().unwrap_or(Value::Null)));
                }
            }
            Err(e) => {
                log::debug!("mcp rpc: read failed: {e}");
                break;
            }
        }
    }
    // The pipe is dead — every outstanding call errors as Transport.
    for (_, tx) in pending.lock().drain() {
        let _ = tx.send(Err(RpcError::Transport(
            "the server closed the pipe".to_string(),
        )));
    }
}

/// One JSON-RPC 2.0 peer over newline-delimited async pipes. The writer
/// half hides behind a tokio mutex so `call`/`notify` take `&self`;
/// responses demux into per-id oneshots on the reader task spawned in
/// [`Rpc::new`]. `pending` is a parking_lot leaf lock — sync critical
/// sections only, never held across an `.await` (rule 14).
pub(crate) struct Rpc {
    writer: tokio::sync::Mutex<Box<dyn AsyncWrite + Unpin + Send>>,
    pending: Pending,
    next_id: AtomicU64,
    /// The stdio child, when this pipe is a process. Spawned with
    /// `kill_on_drop(true)`, so dropping the last `Rpc` ref reaps it;
    /// [`Rpc::kill`] is the explicit path reload/reconcile use. `None`
    /// in pipe tests.
    child: Mutex<Option<tokio::process::Child>>,
}

impl Rpc {
    /// Wire one pipe pair — the child's stdin/stdout in prod, a
    /// `tokio::io::duplex` pair in tests. `child` is the process the
    /// pipes belong to, owned here so transport and process share one
    /// lifetime. Must be constructed inside a tokio runtime (the reader
    /// task spawns here).
    pub(crate) fn new<W, R>(
        writer: W,
        reader: R,
        child: Option<tokio::process::Child>,
    ) -> Self
    where
        W: AsyncWrite + Unpin + Send + 'static,
        R: AsyncBufRead + Unpin + Send + 'static,
    {
        let pending: Pending = Arc::new(Mutex::new(HashMap::new()));
        tokio::spawn(read_loop(reader, Arc::clone(&pending)));
        Self {
            writer: tokio::sync::Mutex::new(Box::new(writer)),
            pending,
            next_id: AtomicU64::new(1),
            child: Mutex::new(child),
        }
    }

    /// One request/response round. The id registers BEFORE the write so
    /// a fast reply can't race the map insert; a write failure is
    /// `Transport` (the pipe is dead) and the entry rolls back.
    pub(crate) async fn call(&self, method: &str, params: Value) -> Result<Value, RpcError> {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = oneshot::channel();
        self.pending.lock().insert(id, tx);
        let frame = json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": method,
            "params": params,
        });
        let write_result = {
            let mut writer = self.writer.lock().await;
            write_frame(&mut **writer, &frame).await
        };
        if let Err(e) = write_result {
            self.pending.lock().remove(&id);
            return Err(RpcError::Transport(e));
        }
        // A dropped sender means the reader loop ended — same EOF shape.
        rx.await.unwrap_or_else(|_| {
            Err(RpcError::Transport(
                "the server closed the pipe".to_string(),
            ))
        })
    }

    /// A notification — no `id`, no response. `notifications/initialized`
    /// is the only one the handshake sends.
    pub(crate) async fn notify(&self, method: &str) -> Result<(), RpcError> {
        let frame = json!({ "jsonrpc": "2.0", "method": method });
        let mut writer = self.writer.lock().await;
        write_frame(&mut **writer, &frame)
            .await
            .map_err(RpcError::Transport)
    }

    /// Kill the child process (no-op for pipe transports or an
    /// already-taken child). `start_kill` is synchronous — the reap
    /// finishes in the background, and the stdout EOF it causes is what
    /// errors any in-flight calls as `Transport`.
    pub(crate) fn kill(&self) {
        if let Some(mut child) = self.child.lock().take() {
            let _ = child.start_kill();
        }
    }
}
```

- [ ] **Step 3: Run the framing tests + commit**

```
cd apps/native/src-tauri && cargo test tools::mcp 2>&1 | tail -5
```

Expect: 5 tests pass. Then commit:

```
git add -A && git commit -m "mcp: add newline-delimited JSON-RPC client core"
```

---

### Task 3: `tools/mcp.rs` — `McpService` lifecycle (lazy spawn, cache, death, reload)

The stateful owner: per-server slots, the ensure/spawn/death state machine, `execute` for `tools/call`, plus the python fixture integration tests. No consumers yet — the registry wires in Task 4.

**Files:**

- Modify: `apps/native/src-tauri/src/tools/mcp.rs`
- Create: `apps/native/src-tauri/tests/fixtures/fake_mcp_server.py`

**Interfaces — produces (Tasks 4/5 consume):**

```rust
pub(crate) struct McpService { ... }
impl McpService {
    pub(crate) fn new() -> Self;
    /// Send-time reconcile — spawn missing/changed/dead-retryable servers concurrently, kill removed ones. Never errors.
    pub(crate) async fn ensure_all(&self, rows: &[McpServerPref], env_path: Option<&str>);
    /// ALIVE servers' cached namespaced specs — the advertised merge.
    pub(crate) fn specs(&self) -> Vec<ToolSpec>;
    /// Cache-based — alive OR dead servers' tools resolve.
    pub(crate) fn is_known(&self, name: &str) -> bool;
    /// One tools/call on a namespaced name — lazy-spawns NotSpawned, errors fast on Dead.
    pub(crate) async fn execute(&self, name: &str, args: Value) -> Result<crate::tools::ToolOutput, String>;
    /// Kill everything, reset retry budgets, re-ensure. `mcp_reload`'s body.
    pub(crate) async fn reload(&self, rows: &[McpServerPref], env_path: Option<&str>);
    /// Read-only status per configured row — never spawns.
    pub(crate) fn status(&self, rows: &[McpServerPref]) -> Vec<McpServerStatus>;
}

pub(crate) struct McpServerStatus {
    pub name: String,
    pub command: String,
    pub args: Vec<String>,
    pub state: &'static str,   // "alive" | "dead" | "not_spawned"
    pub tools: Vec<ToolSpec>,  // cached namespaced specs (kept through death)
    pub error: Option<String>,
}
```

- [ ] **Step 1: Write the failing fixture + tests**

Create `apps/native/src-tauri/tests/fixtures/fake_mcp_server.py` exactly:

```python
#!/usr/bin/env python3
"""Fake MCP server for marvis's integration tests — newline-delimited
JSON-RPC 2.0 over stdin/stdout. Canned answers for initialize /
tools/list / tools/call; the `die` tool exits the process mid-call so
death-path tests have a real corpse."""
import json
import os
import sys

TOOLS = [
    {
        "name": "echo",
        "description": "Echo back the text argument.",
        "inputSchema": {
            "type": "object",
            "properties": {"text": {"type": "string"}},
            "required": ["text"],
        },
    },
    {
        "name": "fail",
        "description": "Always returns an error result.",
        "inputSchema": {"type": "object", "properties": {}},
    },
    {
        "name": "die",
        "description": "Kill the server process mid-call.",
        "inputSchema": {"type": "object", "properties": {}},
    },
]


def reply(id_, result):
    sys.stdout.write(json.dumps({"jsonrpc": "2.0", "id": id_, "result": result}) + "\n")
    sys.stdout.flush()


def error(id_, code, message):
    sys.stdout.write(
        json.dumps({"jsonrpc": "2.0", "id": id_, "error": {"code": code, "message": message}}) + "\n"
    )
    sys.stdout.flush()


for line in sys.stdin:
    line = line.strip()
    if not line:
        continue
    try:
        msg = json.loads(line)
    except json.JSONDecodeError:
        continue
    method = msg.get("method")
    id_ = msg.get("id")
    if method == "initialize":
        reply(id_, {
            "protocolVersion": "2025-03-26",
            "capabilities": {},
            "serverInfo": {"name": "fake-mcp", "version": "0.0.1"},
        })
    elif method == "notifications/initialized":
        pass  # a notification — never answered
    elif method == "tools/list":
        reply(id_, {"tools": TOOLS})
    elif method == "tools/call":
        params = msg.get("params") or {}
        name = params.get("name")
        args = params.get("arguments") or {}
        if name == "echo":
            reply(id_, {"content": [{"type": "text", "text": str(args.get("text", ""))}]})
        elif name == "fail":
            reply(id_, {"content": [{"type": "text", "text": "boom"}], "isError": True})
        elif name == "die":
            os._exit(1)  # die mid-call: no response, pipes close
        else:
            error(id_, -32602, "unknown tool")
    elif id_ is not None:
        error(id_, -32601, "method not found")
```

In `apps/native/src-tauri/src/tools/mcp.rs`, REPLACE the entire `#[cfg(test)] mod tests` block with the union of the existing Task-2 tests (keep them verbatim — they must still pass) and the new tests below. Add these imports inside the test module: `use crate::config::McpServerPref;` and `use std::collections::BTreeMap;`.

```rust
    // ------------------------------------------------------------------
    // McpService lifecycle — real spawns of the python fixture; every
    // test skips gracefully when python3 is absent.
    // ------------------------------------------------------------------

    /// `python3` on PATH? Probed once — dev machines have it; a minimal
    /// CI image may not, and integration coverage must degrade, not fail.
    fn python3_available() -> bool {
        static HAVE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        *HAVE.get_or_init(|| {
            std::process::Command::new("python3")
                .arg("--version")
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .status()
                .map(|s| s.success())
                .unwrap_or(false)
        })
    }

    fn fake_row(name: &str) -> McpServerPref {
        McpServerPref {
            name: name.into(),
            command: "python3".into(),
            args: vec![format!(
                "{}/tests/fixtures/fake_mcp_server.py",
                env!("CARGO_MANIFEST_DIR")
            )],
            env: BTreeMap::new(),
        }
    }

    fn row(name: &str, command: &str) -> McpServerPref {
        McpServerPref {
            name: name.into(),
            command: command.into(),
            args: vec![],
            env: BTreeMap::new(),
        }
    }

    #[tokio::test]
    async fn handshake_spawns_lazily_and_caches_namespaced_tools() {
        if !python3_available() {
            eprintln!("python3 missing — skipping");
            return;
        }
        let svc = McpService::new();
        // Nothing spawned before the first ensure — status reads the
        // config rows without touching the lifecycle.
        let rows = vec![fake_row("fake")];
        let before = svc.status(&rows);
        assert_eq!(before[0].state, "not_spawned");
        assert!(svc.specs().is_empty());

        svc.ensure_all(&rows, None).await;
        let specs = svc.specs();
        let names: Vec<&str> = specs.iter().map(|t| t.name.as_str()).collect();
        assert_eq!(names, ["mcp:fake:echo", "mcp:fake:fail", "mcp:fake:die"]);
        let echo = &specs[0];
        assert_eq!(echo.description, "Echo back the text argument.");
        assert!(echo.parameters["properties"]["text"].is_object());
        assert!(svc.is_known("mcp:fake:echo"));
        assert!(!svc.is_known("mcp:fake:nope"));
        assert!(!svc.is_known("echo"));
        let after = svc.status(&rows);
        assert_eq!(after[0].state, "alive");
        assert_eq!(after[0].tools.len(), 3);
        assert!(after[0].error.is_none());
    }

    #[tokio::test]
    async fn execute_echoes_and_iserror_does_not_kill_the_server() {
        if !python3_available() {
            eprintln!("python3 missing — skipping");
            return;
        }
        let svc = McpService::new();
        let rows = vec![fake_row("fake")];
        svc.ensure_all(&rows, None).await;

        let out = svc
            .execute("mcp:fake:echo", json!({"text": "hello"}))
            .await
            .unwrap();
        assert_eq!(out.content, "hello");
        assert!(out.image_jpeg.is_none());

        // isError → Err, but the server is a live tool-level failure —
        // a following call still works.
        let err = svc.execute("mcp:fake:fail", json!({})).await.unwrap_err();
        assert!(err.contains("boom"), "{err}");
        assert_eq!(svc.status(&rows)[0].state, "alive");
        let out = svc
            .execute("mcp:fake:echo", json!({"text": "still alive"}))
            .await
            .unwrap();
        assert_eq!(out.content, "still alive");
    }

    #[tokio::test]
    async fn child_death_errors_in_flight_and_respawns_once_on_ensure() {
        if !python3_available() {
            eprintln!("python3 missing — skipping");
            return;
        }
        let svc = McpService::new();
        let rows = vec![fake_row("fake")];
        svc.ensure_all(&rows, None).await;

        // `die` kills the child mid-call — the in-flight call errors,
        // the server marks dead but its cache survives for is_known.
        let err = svc.execute("mcp:fake:die", json!({})).await.unwrap_err();
        assert!(err.contains("pipe"), "{err}");
        let dead = svc.status(&rows);
        assert_eq!(dead[0].state, "dead");
        assert!(dead[0].error.is_some());
        assert_eq!(dead[0].tools.len(), 3, "the cache survives death");
        assert!(svc.is_known("mcp:fake:echo"), "dead but still known");
        assert!(svc.specs().is_empty(), "dead servers never advertise");

        // Calls hitting the dead server error fast WITHOUT respawning —
        // the retry belongs to the next send's ensure.
        let err = svc.execute("mcp:fake:echo", json!({"text": "x"})).await.unwrap_err();
        assert!(err.contains("dead"), "{err}");
        assert_eq!(svc.status(&rows)[0].state, "dead");

        // The next send's ensure is the single automatic retry.
        svc.ensure_all(&rows, None).await;
        assert_eq!(svc.status(&rows)[0].state, "alive");
        let out = svc
            .execute("mcp:fake:echo", json!({"text": "back"}))
            .await
            .unwrap();
        assert_eq!(out.content, "back");
    }

    #[tokio::test]
    async fn spawn_failure_marks_dead_and_retry_budget_is_single() {
        if !python3_available() {
            eprintln!("python3 missing — skipping");
            return;
        }
        let svc = McpService::new();
        let rows = vec![row("ghost", "marvis-no-such-binary-xyz")];
        svc.ensure_all(&rows, None).await;
        let dead = svc.status(&rows);
        assert_eq!(dead[0].state, "dead");
        assert!(dead[0].error.is_some());
        assert!(dead[0].tools.is_empty());

        // Second ensure consumes the single retry (spawn fails again —
        // still dead); third ensure is a no-op — the budget is spent.
        svc.ensure_all(&rows, None).await;
        assert_eq!(svc.status(&rows)[0].state, "dead");
        svc.ensure_all(&rows, None).await;
        assert_eq!(svc.status(&rows)[0].state, "dead");
        // A config change re-arms: same name, fixed command respawns.
        let fixed = vec![fake_row("ghost")];
        svc.ensure_all(&fixed, None).await;
        assert_eq!(svc.status(&fixed)[0].state, "alive");
    }

    #[tokio::test]
    async fn reload_respawns_and_removed_servers_die() {
        if !python3_available() {
            eprintln!("python3 missing — skipping");
            return;
        }
        let svc = McpService::new();
        let rows = vec![fake_row("fake")];
        svc.ensure_all(&rows, None).await;
        assert_eq!(svc.status(&rows)[0].state, "alive");

        // Reload keeps the row and comes back alive with fresh tools.
        svc.reload(&rows, None).await;
        assert_eq!(svc.status(&rows)[0].state, "alive");
        assert_eq!(svc.status(&rows)[0].tools.len(), 3);

        // A row leaving the config dies on the next ensure — its slot
        // disappears and the name stops resolving.
        svc.ensure_all(&[], None).await;
        assert!(!svc.is_known("mcp:fake:echo"));
        assert!(svc.specs().is_empty());
    }

    #[tokio::test]
    async fn unknown_and_malformed_names_error_before_any_spawn() {
        let svc = McpService::new();
        assert!(svc.execute("mcp:nope:echo", json!({})).await.is_err());
        assert!(svc.execute("mcp:no-second-colon", json!({})).await.is_err());
        assert!(svc.execute("echo", json!({})).await.is_err());
    }

    // ------------------------------------------------------------------
    // Pure state-machine + parsing units.
    // ------------------------------------------------------------------

    // NOTE: `#[tokio::test]`, not `#[test]` — constructing the fixture
    // `Rpc` spawns the reader task, which panics outside a runtime.
    #[tokio::test]
    async fn ensure_decision_matrix() {
        let alive = ServerState::Alive {
            rpc: Arc::new(Rpc::new(
                tokio::io::sink(),
                BufReader::new(tokio::io::empty()),
                None,
            )),
            tools: vec![],
        };
        assert_eq!(ensure_decision(&alive, false), EnsureDecision::Skip);
        assert_eq!(ensure_decision(&alive, true), EnsureDecision::Respawn);
        assert_eq!(
            ensure_decision(&ServerState::NotSpawned, false),
            EnsureDecision::Spawn
        );
        assert_eq!(
            ensure_decision(&ServerState::NotSpawned, true),
            EnsureDecision::Spawn
        );
        let dead_fresh = ServerState::Dead {
            retried: false,
            error: "x".into(),
            tools: vec![],
        };
        assert_eq!(ensure_decision(&dead_fresh, false), EnsureDecision::Retry);
        assert_eq!(ensure_decision(&dead_fresh, true), EnsureDecision::Spawn);
        let dead_spent = ServerState::Dead {
            retried: true,
            error: "x".into(),
            tools: vec![],
        };
        assert_eq!(ensure_decision(&dead_spent, false), EnsureDecision::Skip);
        assert_eq!(ensure_decision(&dead_spent, true), EnsureDecision::Spawn);
    }

    #[test]
    fn parse_tools_list_namespaces_and_drops_malformed() {
        let result = json!({
            "tools": [
                {"name": "read_file", "description": "Read.", "inputSchema": {"type": "object", "properties": {}}},
                {"name": "no_schema"},
                {"name": "bad:colon"},
                {"noname": true}
            ]
        });
        let tools = parse_tools_list("fs", &result).unwrap();
        assert_eq!(tools.len(), 2);
        assert_eq!(tools[0].name, "mcp:fs:read_file");
        assert_eq!(tools[0].description, "Read.");
        assert_eq!(tools[1].name, "mcp:fs:no_schema");
        assert_eq!(tools[1].description, "");
        assert_eq!(tools[1].parameters["type"], "object");
        assert!(parse_tools_list("fs", &json!({"nope": 1})).is_err());
    }

    #[test]
    fn parse_call_result_concatenates_text_and_maps_iserror() {
        let ok = parse_call_result(&json!({
            "content": [
                {"type": "text", "text": "one"},
                {"type": "text", "text": "two"}
            ]
        }))
        .unwrap();
        assert_eq!(ok.content, "one\n\ntwo");
        assert!(ok.image_jpeg.is_none());

        let noted = parse_call_result(&json!({
            "content": [
                {"type": "text", "text": "head"},
                {"type": "image", "data": "..."}
            ]
        }))
        .unwrap();
        assert!(noted.content.contains("head"));
        assert!(noted.content.contains("1 non-text content block(s) omitted"));

        let err = parse_call_result(&json!({
            "content": [{"type": "text", "text": "boom"}],
            "isError": true
        }))
        .unwrap_err();
        assert_eq!(err, "boom");

        let empty = parse_call_result(&json!({})).unwrap();
        assert_eq!(empty.content, "");
    }
```

Run it — expect compile errors (`McpService`, `ensure_decision`, `parse_tools_list`, `parse_call_result`, `ServerState`, `EnsureDecision` don't exist):

```
cd apps/native/src-tauri && cargo test tools::mcp 2>&1 | tail -5
```

- [ ] **Step 2: Implement `McpService` + the lifecycle**

In `apps/native/src-tauri/src/tools/mcp.rs`, append after the `impl Rpc` block (before the test module). This is the complete implementation:

```rust
// ---------------------------------------------------------------------------
// McpService — the per-server lifecycle owner. Servers spawn LAZILY on
// first use (never at startup), one child per configured row, kept alive
// and reused across sends. Death semantics (spec): the in-flight call
// errors, the server marks dead, and the next send's `ensure_all` makes
// exactly ONE respawn attempt per distinct spawn params — no restart
// loop; `mcp_reload` (or a config/PATH change) re-arms the budget.
//
// Lock discipline: `servers` (the map) is taken for sync lookups only
// and always BEFORE a slot's `state`; a slot's tokio `gate` serializes
// its lifecycle (spawn/handshake/call/reload) across awaits; `state` and
// `params` are parking_lot leaf locks — sync critical sections, never
// held across `.await`.
// ---------------------------------------------------------------------------

use crate::config::McpServerPref;
use crate::llm::ToolSpec;
use crate::tools::ToolOutput;

/// The whole spawn+initialize+tools/list handshake shares one budget —
/// a cold `npx -y` package download is the slow case; a wedged server
/// must never stall a send past it.
const HANDSHAKE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(30);

/// One `tools/call`'s budget. Built-ins are quick OS calls, but MCP
/// tools are third-party code — a hung server must not wedge a run the
/// user can't stop (execute isn't cancel-aware). Timeout is a transport
/// failure: the server is killed and marked dead.
const CALL_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(120);

/// The inputs one spawn runs with — the config row plus the login-shell
/// PATH snapshot. Compared as a unit: a config edit OR the PATH capture
/// landing late both count as a change (respawn + fresh retry budget).
#[derive(Debug, Clone, PartialEq, Eq)]
struct SpawnParams {
    row: McpServerPref,
    env_path: Option<String>,
}

/// One server's runtime shape. `Dead` keeps the tool cache: `is_known`
/// still resolves the names so a mid-run caller gets an honest
/// "server is dead" error rather than a hallucination-shaped
/// "unknown tool".
enum ServerState {
    /// Never spawned, or reset by `reload` — the next ensure spawns.
    NotSpawned,
    /// Handshake done; `rpc` is the live pipe, `tools` the cached list.
    Alive { rpc: Arc<Rpc>, tools: Vec<ToolSpec> },
    /// Spawn failed or the child died. `retried` = the single automatic
    /// respawn for the current params has been consumed — further sends
    /// don't retry (no restart loop) until reload or a params change.
    Dead {
        retried: bool,
        error: String,
        tools: Vec<ToolSpec>,
    },
}

/// What one ensure pass does with one server — the spawn/no-spawn
/// decision as pure data so the retry-budget rules stay unit-testable.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum EnsureDecision {
    /// Alive on the desired params, or dead with its retry spent.
    Skip,
    /// Kill the live child first — a config/PATH change respawns.
    Respawn,
    /// Plain spawn — first use, post-reload, or a params change out of `Dead`.
    Spawn,
    /// The one automatic retry a death earns — failure consumes the budget.
    Retry,
}

fn ensure_decision(state: &ServerState, params_changed: bool) -> EnsureDecision {
    match (state, params_changed) {
        (ServerState::Alive { .. }, true) => EnsureDecision::Respawn,
        (ServerState::Alive { .. }, false) => EnsureDecision::Skip,
        (ServerState::NotSpawned, _) => EnsureDecision::Spawn,
        (ServerState::Dead { retried: true, .. }, false) => EnsureDecision::Skip,
        (ServerState::Dead { retried: false, .. }, false) => EnsureDecision::Retry,
        (ServerState::Dead { .. }, true) => EnsureDecision::Spawn,
    }
}

/// `tools/list`'s result → namespaced specs. Entries missing a string
/// `name` — or carrying a colon, which would break the
/// `mcp:<server>:<tool>` parse — drop; a missing `inputSchema`
/// advertises an empty object schema. A result with no tools array at
/// all is a handshake failure.
fn parse_tools_list(server: &str, result: &Value) -> Result<Vec<ToolSpec>, String> {
    let Some(tools) = result.get("tools").and_then(Value::as_array) else {
        return Err("tools/list returned no tools array".to_string());
    };
    Ok(tools
        .iter()
        .filter_map(|t| {
            let name = t.get("name")?.as_str()?;
            if name.is_empty() || name.contains(':') {
                return None;
            }
            Some(ToolSpec {
                name: format!("mcp:{server}:{name}"),
                description: t
                    .get("description")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string(),
                parameters: t
                    .get("inputSchema")
                    .filter(|s| s.is_object())
                    .cloned()
                    .unwrap_or_else(|| json!({"type": "object", "properties": {}})),
            })
        })
        .collect())
}

/// `tools/call`'s result → execution output. Text content blocks
/// concatenate with blank lines; non-text blocks don't survive the
/// text-only tool channel — they drop with a count note so the model
/// knows something was there. `isError: true` maps to `Err` — the
/// loop's error-result path either way; the server stays alive (a
/// tool-level error is not a death).
fn parse_call_result(result: &Value) -> Result<ToolOutput, String> {
    static EMPTY: Vec<Value> = Vec::new();
    let content = result
        .get("content")
        .and_then(Value::as_array)
        .unwrap_or(&EMPTY);
    let mut texts: Vec<&str> = Vec::new();
    let mut non_text = 0usize;
    for block in content {
        if block.get("type").and_then(Value::as_str) == Some("text") {
            if let Some(text) = block.get("text").and_then(Value::as_str) {
                texts.push(text);
                continue;
            }
        }
        non_text += 1;
    }
    let mut out = texts.join("\n\n");
    if non_text > 0 {
        if !out.is_empty() {
            out.push_str("\n\n");
        }
        out.push_str(&format!("[{non_text} non-text content block(s) omitted]"));
    }
    if result.get("isError").and_then(Value::as_bool) == Some(true) {
        Err(if out.is_empty() {
            "the tool reported an error".to_string()
        } else {
            out
        })
    } else {
        Ok(ToolOutput {
            content: out,
            image_jpeg: None,
        })
    }
}

/// Spawn + `initialize` + `notifications/initialized` + `tools/list` as
/// one bounded budget. Any failure drops the half-built `Rpc` — the
/// child dies via `kill_on_drop`. Error strings carry the server name
/// and command (user-authored config) but NEVER env values.
async fn handshake(params: &SpawnParams) -> Result<(Arc<Rpc>, Vec<ToolSpec>), String> {
    let name = params.row.name.clone();
    match tokio::time::timeout(HANDSHAKE_TIMEOUT, handshake_inner(params)).await {
        Ok(r) => r,
        Err(_) => Err(format!(
            "server {name:?} did not answer within {}s",
            HANDSHAKE_TIMEOUT.as_secs()
        )),
    }
}

async fn handshake_inner(params: &SpawnParams) -> Result<(Arc<Rpc>, Vec<ToolSpec>), String> {
    let row = &params.row;
    let mut cmd = tokio::process::Command::new(&row.command);
    cmd.args(&row.args)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true);
    if let Some(path) = &params.env_path {
        // A GUI-launched app inherits the bare system PATH — the
        // login-shell capture is what resolves `npx` and friends
        // (agents spawns do exactly this — llm/agents.rs apply_env_path).
        cmd.env("PATH", path);
    }
    // The row's own env wins over everything, PATH included — explicit
    // config beats inheritance. Values are never logged anywhere.
    cmd.envs(&row.env);
    // A long-lived console child must not pin a console window open on
    // Windows — GUI-subsystem parents spawn console-subsystem children
    // with one unless CREATE_NO_WINDOW.
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000); // CREATE_NO_WINDOW
    }
    let mut child = cmd
        .spawn()
        .map_err(|e| format!("spawn {:?}: {e}", row.command))?;
    let stdin = child
        .stdin
        .take()
        .ok_or_else(|| "server stdin did not pipe".to_string())?;
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| "server stdout did not pipe".to_string())?;
    // stderr is the server's own diagnostic channel — drain it or a
    // chatty server blocks on a full pipe. Debug-level only (it can
    // carry anything the server chooses to print); the drain task dies
    // with the pipe.
    if let Some(stderr) = child.stderr.take() {
        let name = row.name.clone();
        tokio::spawn(async move {
            let mut lines = tokio::io::BufReader::new(stderr).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                log::debug!("mcp[{name}] stderr: {line}");
            }
        });
    }
    let rpc = Arc::new(Rpc::new(stdin, tokio::io::BufReader::new(stdout), Some(child)));
    rpc.call(
        "initialize",
        json!({
            "protocolVersion": "2025-03-26",
            "capabilities": {},
            "clientInfo": { "name": "marvis", "version": env!("CARGO_PKG_VERSION") },
        }),
    )
    .await
    .map_err(|e| format!("initialize: {e}"))?;
    rpc.notify("notifications/initialized")
        .await
        .map_err(|e| format!("initialized notification: {e}"))?;
    let listed = rpc
        .call("tools/list", json!({}))
        .await
        .map_err(|e| format!("tools/list: {e}"))?;
    let tools = parse_tools_list(&row.name, &listed)?;
    Ok((rpc, tools))
}

/// One server's slot in the service map. `gate` serializes the
/// lifecycle across awaits; `state`/`params` are the sync-readable
/// snapshots `specs`/`is_known`/`status` use without awaiting.
struct ServerSlot {
    gate: tokio::sync::Mutex<()>,
    state: Mutex<ServerState>,
    /// The params of the last spawn attempt/success — compared against
    /// each ensure's desired params (`!=` = config/PATH change).
    params: Mutex<SpawnParams>,
}

impl ServerSlot {
    fn new(params: SpawnParams) -> Self {
        Self {
            gate: tokio::sync::Mutex::new(()),
            state: Mutex::new(ServerState::NotSpawned),
            params: Mutex::new(params),
        }
    }

    /// The cache preserved across a death transition — alive or dead
    /// both carry it; `NotSpawned` has none.
    fn cached_tools(&self) -> Vec<ToolSpec> {
        match &*self.state.lock() {
            ServerState::Alive { tools, .. } | ServerState::Dead { tools, .. } => tools.clone(),
            ServerState::NotSpawned => Vec::new(),
        }
    }

    /// Spawn per the slot's stored params and swap the state — the one
    /// write side every spawn path (ensure, lazy execute, reload)
    /// shares. Caller must hold `gate`. Failure lands the server in
    /// `Dead` with `retried` exactly as the decision computed it —
    /// `true` only when THIS spawn was the single automatic retry.
    async fn spawn_in_slot(&self, retried_on_failure: bool) -> Result<(Arc<Rpc>, Vec<ToolSpec>), String> {
        let params = self.params.lock().clone();
        match handshake(&params).await {
            Ok((rpc, tools)) => {
                *self.state.lock() = ServerState::Alive {
                    rpc: Arc::clone(&rpc),
                    tools: tools.clone(),
                };
                Ok((rpc, tools))
            }
            Err(error) => {
                let tools = self.cached_tools();
                *self.state.lock() = ServerState::Dead {
                    retried: retried_on_failure,
                    error: error.clone(),
                    tools,
                };
                Err(error)
            }
        }
    }

    /// One ensure pass: reconcile the slot with the desired params —
    /// spawn lazily, respawn on change, retry a death exactly once.
    /// Never errors: outcomes live in the state for
    /// `specs`/`execute`/`status` to read.
    async fn ensure_one(self: &Arc<Self>, desired: &SpawnParams) {
        // Cheap pre-check outside the gate — the under-gate re-check is
        // authoritative (a concurrent ensure may have reconciled first).
        // Each leaf lock is taken and dropped in turn, never nested.
        let changed = *self.params.lock() != *desired;
        if ensure_decision(&self.state.lock(), changed) == EnsureDecision::Skip {
            return;
        }
        let _gate = self.gate.lock().await;
        let changed = *self.params.lock() != *desired;
        let decision = ensure_decision(&self.state.lock(), changed);
        match decision {
            EnsureDecision::Skip => {}
            EnsureDecision::Spawn | EnsureDecision::Retry | EnsureDecision::Respawn => {
                if decision == EnsureDecision::Respawn {
                    if let ServerState::Alive { rpc, .. } = &*self.state.lock() {
                        rpc.kill();
                    }
                }
                *self.params.lock() = desired.clone();
                // Only the Retry spawn consumes the budget — a params-
                // changed or first spawn failing leaves it intact.
                let _ = self.spawn_in_slot(decision == EnsureDecision::Retry).await;
            }
        }
    }

    /// The live pipe for one call, spawning lazily when the server was
    /// never started (the spec's literal "spawn on first tool use" — a
    /// reload-mid-run edge lands here). Caller must hold `gate`. Dead
    /// servers error fast WITHOUT respawning — the retry belongs to the
    /// next send's ensure, never inline (no restart loop).
    async fn live_or_spawn(&self, server: &str, full_name: &str) -> Result<Arc<Rpc>, String> {
        enum Step {
            Call(Arc<Rpc>),
            Spawn,
        }
        let step = {
            let state = self.state.lock();
            match &*state {
                ServerState::Alive { rpc, tools } => {
                    if tools.iter().any(|t| t.name == full_name) {
                        Step::Call(Arc::clone(rpc))
                    } else {
                        return Err(format!("unknown tool {full_name:?}"));
                    }
                }
                ServerState::NotSpawned => Step::Spawn,
                ServerState::Dead { error, tools, .. } => {
                    if tools.iter().any(|t| t.name == full_name) {
                        return Err(format!(
                            "mcp server {server:?} is dead ({error}) — it respawns on the next Ask"
                        ));
                    }
                    return Err(format!("unknown tool {full_name:?}"));
                }
            }
        };
        match step {
            Step::Call(rpc) => Ok(rpc),
            Step::Spawn => {
                let (rpc, tools) = self.spawn_in_slot(false).await?;
                if tools.iter().any(|t| t.name == full_name) {
                    Ok(rpc)
                } else {
                    Err(format!("unknown tool {full_name:?}"))
                }
            }
        }
    }
}

/// `mcp_status`'s per-server row — wire-shaped (the command serializes
/// it); `state` is the settings badge vocabulary.
pub(crate) struct McpServerStatus {
    pub name: String,
    pub command: String,
    pub args: Vec<String>,
    /// `alive` | `dead` | `not_spawned`.
    pub state: &'static str,
    /// The cached namespaced specs — non-empty only after a successful
    /// handshake, kept through death so the UI still shows what the
    /// server offers.
    pub tools: Vec<ToolSpec>,
    pub error: Option<String>,
}

/// The MCP lifecycle owner — `Arc`'d in `AppState` like `tools`/`memory`
/// and shared into the registry. All interior-mutable; `&self` throughout.
pub(crate) struct McpService {
    servers: Mutex<HashMap<String, Arc<ServerSlot>>>,
}

impl McpService {
    pub(crate) fn new() -> Self {
        Self {
            servers: Mutex::new(HashMap::new()),
        }
    }

    /// The send-time reconcile: configured rows spawn lazily
    /// (concurrently — one slow server must not serialize the others),
    /// changed rows respawn, removed rows die. Never errors — per-server
    /// outcomes live in the slots.
    pub(crate) async fn ensure_all(&self, rows: &[McpServerPref], env_path: Option<&str>) {
        // Drop slots whose server left the config — kill first so a
        // removed server's child never lingers. Map lock before state
        // lock, both synchronous.
        {
            let mut map = self.servers.lock();
            let configured: std::collections::HashSet<&str> =
                rows.iter().map(|r| r.name.as_str()).collect();
            let removed: Vec<String> = map
                .keys()
                .filter(|k| !configured.contains(k.as_str()))
                .cloned()
                .collect();
            for name in removed {
                if let Some(slot) = map.remove(&name) {
                    if let ServerState::Alive { rpc, .. } = &*slot.state.lock() {
                        rpc.kill();
                    }
                }
            }
        }
        let ensures: Vec<_> = rows
            .iter()
            .map(|row| {
                let desired = SpawnParams {
                    row: row.clone(),
                    env_path: env_path.map(str::to_string),
                };
                let slot = self
                    .servers
                    .lock()
                    .entry(row.name.clone())
                    .or_insert_with(|| Arc::new(ServerSlot::new(desired.clone())))
                    .clone();
                async move { slot.ensure_one(&desired).await }
            })
            .collect();
        futures_util::future::join_all(ensures).await;
    }

    /// Live MCP specs for the advertised merge — ALIVE servers only: a
    /// dead server's tools stay `is_known` (the cache survives) but are
    /// never advertised to the model.
    pub(crate) fn specs(&self) -> Vec<ToolSpec> {
        self.servers
            .lock()
            .values()
            .flat_map(|slot| match &*slot.state.lock() {
                ServerState::Alive { tools, .. } => tools.clone(),
                _ => Vec::new(),
            })
            .collect()
    }

    /// `mcp:<server>:<tool>` names resolve while their cache survives —
    /// alive OR dead (a dead server's calls error honestly instead of
    /// falling to "unknown tool").
    pub(crate) fn is_known(&self, name: &str) -> bool {
        let Some((server, _tool)) = name
            .strip_prefix("mcp:")
            .and_then(|rest| rest.split_once(':'))
        else {
            return false;
        };
        let servers = self.servers.lock();
        let Some(slot) = servers.get(server) else {
            return false;
        };
        match &*slot.state.lock() {
            ServerState::Alive { tools, .. } | ServerState::Dead { tools, .. } => {
                tools.iter().any(|t| t.name == name)
            }
            ServerState::NotSpawned => false,
        }
    }

    /// One `tools/call` on a namespaced `mcp:<server>:<tool>` name — the
    /// registry routes here without knowing anything about MCP. The
    /// gate serializes the server's pipe; the call itself is bounded by
    /// [`CALL_TIMEOUT`]. A transport failure kills + marks the server
    /// dead (the in-flight error the spec calls for); server-error
    /// responses and `isError` results leave it alive.
    pub(crate) async fn execute(&self, name: &str, args: Value) -> Result<ToolOutput, String> {
        let Some((server, tool)) = name
            .strip_prefix("mcp:")
            .and_then(|rest| rest.split_once(':'))
        else {
            return Err(format!("unknown tool {name:?}"));
        };
        let slot = self
            .servers
            .lock()
            .get(server)
            .cloned()
            .ok_or_else(|| format!("unknown tool {name:?}"))?;
        let _gate = slot.gate.lock().await;
        let rpc = slot.live_or_spawn(server, name).await?;
        let result = match tokio::time::timeout(
            CALL_TIMEOUT,
            rpc.call("tools/call", json!({ "name": tool, "arguments": args })),
        )
        .await
        {
            Ok(r) => r,
            Err(_) => Err(RpcError::Transport(format!(
                "the call did not answer within {}s",
                CALL_TIMEOUT.as_secs()
            ))),
        };
        match result {
            Ok(value) => parse_call_result(&value),
            // Error strings stay BARE — the loop's `execute_call` already
            // wraps every error as `tool {name:?} failed: {e}`; the full
            // namespaced name there carries the server identity.
            Err(RpcError::Server(message)) => Err(message),
            Err(RpcError::Transport(message)) => {
                // The pipe is dead — mark the server so the next send's
                // ensure respawns it exactly once. The cache rides along
                // so `is_known` keeps resolving the names.
                let tools = slot.cached_tools();
                rpc.kill();
                *slot.state.lock() = ServerState::Dead {
                    retried: false,
                    error: message.clone(),
                    tools,
                };
                Err(message)
            }
        }
    }

    /// `mcp_reload` — kill every server, reset the retry budgets, then
    /// run the same reconcile a send would. Configured rows come back
    /// with a fresh `tools/list`; dead ones get a full new budget.
    pub(crate) async fn reload(&self, rows: &[McpServerPref], env_path: Option<&str>) {
        let slots: Vec<Arc<ServerSlot>> = self.servers.lock().values().cloned().collect();
        for slot in slots {
            let _gate = slot.gate.lock().await;
            if let ServerState::Alive { rpc, .. } = &*slot.state.lock() {
                rpc.kill();
            }
            *slot.state.lock() = ServerState::NotSpawned;
        }
        self.ensure_all(rows, env_path).await;
    }

    /// `mcp_status`'s read model — one row per CONFIGURED server (the
    /// rows drive the list; a never-ensured server reports
    /// `not_spawned`). Read-only: status never spawns.
    pub(crate) fn status(&self, rows: &[McpServerPref]) -> Vec<McpServerStatus> {
        rows.iter()
            .map(|row| {
                let fallback = || McpServerStatus {
                    name: row.name.clone(),
                    command: row.command.clone(),
                    args: row.args.clone(),
                    state: "not_spawned",
                    tools: Vec::new(),
                    error: None,
                };
                let servers = self.servers.lock();
                let Some(slot) = servers.get(&row.name) else {
                    return fallback();
                };
                let state = slot.state.lock();
                match &*state {
                    ServerState::Alive { tools, .. } => McpServerStatus {
                        name: row.name.clone(),
                        command: row.command.clone(),
                        args: row.args.clone(),
                        state: "alive",
                        tools: tools.clone(),
                        error: None,
                    },
                    ServerState::Dead { error, tools, .. } => McpServerStatus {
                        name: row.name.clone(),
                        command: row.command.clone(),
                        args: row.args.clone(),
                        state: "dead",
                        tools: tools.clone(),
                        error: Some(error.clone()),
                    },
                    ServerState::NotSpawned => fallback(),
                }
            })
            .collect()
    }
}
```

Two small compile fixes the new code needs — both inside the same file:

1. `use std::sync::Arc;` already exists from Task 2 — the `Arc` usages resolve. `use parking_lot::Mutex` also exists. Verify no duplicate imports (the new `use` lines added in this step go BELOW the existing ones — keep them together at the top if the compiler warns about ordering; it won't error either way).
2. `ToolOutput` is `pub(crate)` in `tools/mod.rs` — the `use crate::tools::ToolOutput;` resolves because `mcp` is a child of `tools`.

Run the tests:

```
cd apps/native/src-tauri && cargo test tools::mcp 2>&1 | tail -15
```

Expect: all tests pass — the 5 framing tests, 3 pure units, 6 integration tests (or graceful skips without python3 — the skip prints a note and passes).

- [ ] **Step 3: Commit**

```
git add -A && git commit -m "mcp: add lazy server lifecycle service"
```

---

### Task 4: Registry routing + ask-loop wiring — the merge seam

The central integration: `ToolRegistry` delegates `mcp:` names to `McpService`, `specs()` merges live MCP tools, and kick's spec build moves inside the spawned task where the handshake can be awaited. The loop itself — approval gate, budgets, error folding — is untouched: MCP tools are just names in the registry.

**Files:**

- Modify: `apps/native/src-tauri/src/tools/mod.rs`
- Modify: `apps/native/src-tauri/src/tools/mcp.rs` (nothing — reference only)
- Modify: `apps/native/src-tauri/src/state.rs` (`mcp` field + `deps()` + `for_test`)
- Modify: `apps/native/src-tauri/src/lib.rs` (prod literal)
- Modify: `apps/native/src-tauri/src/ask/mod.rs` (`Deps` field + kick rewiring)
- Modify: `apps/native/src-tauri/src/ask/tests.rs` (mechanical constructor updates)

**Interfaces — consumes:** `McpService::{new, ensure_all, specs, is_known, execute}` (Task 3).

**Interfaces — produces:**

```rust
// tools/mod.rs — changed signatures:
impl ToolRegistry {
    pub(crate) fn new(mcp: Arc<crate::tools::mcp::McpService>) -> Self;
    // specs/is_known unchanged in signature, now MCP-aware:
    //   specs() = built-ins minus disabled, THEN alive MCP tools appended.
    //   is_known(name) = built-in OR cached MCP name.
    // execute() routes `mcp:`-prefixed names to the service BEFORE the
    // built-in lookup; the TOOL_CONTENT_CAP truncation applies to both.
}

// state.rs — AppState gains:
    pub(crate) mcp: Arc<crate::tools::mcp::McpService>,
// ask/mod.rs — Deps gains:
    pub mcp: Arc<crate::tools::mcp::McpService>,
```

- [ ] **Step 1: Write the failing routing tests**

In `apps/native/src-tauri/src/tools/mod.rs`'s test module (:128-147), replace the tests with (note the constructor change everywhere and the two new routing tests):

```rust
#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    fn registry() -> ToolRegistry {
        ToolRegistry::new(Arc::new(crate::tools::mcp::McpService::new()))
    }

    #[tokio::test]
    async fn specs_filter_disabled() {
        let r = registry();
        assert_eq!(r.specs(&[]).len(), 8);
        let specs = r.specs(&["notify".to_string()]);
        assert_eq!(specs.len(), 7);
        assert!(!specs.iter().any(|s| s.name == "notify"));
    }

    #[test]
    fn is_known_covers_catalog() {
        let r = registry();
        assert!(r.is_known("clipboard_write"));
        assert!(!r.is_known("nope"));
        // MCP names route to the service — an empty service knows nothing.
        assert!(!r.is_known("mcp:x:y"));
    }

    #[tokio::test]
    async fn mcp_names_route_to_the_service_and_cap_applies() {
        // No live server: the service errors unknown/dead honestly, and
        // the error surfaces through the same channel as built-ins.
        let r = registry();
        let ctx = ToolContext {
            app: None,
            shot: || Ok(None),
        };
        let err = r
            .execute("mcp:ghost:echo", serde_json::json!({}), &ctx)
            .await
            .unwrap_err();
        assert!(err.contains("mcp:ghost:echo"), "{err}");
    }
}
```

In `apps/native/src-tauri/src/tools/mcp.rs`'s test module, add the end-to-end routing test (it belongs near the fixture tests — reuse `python3_available`/`fake_row`):

```rust
    #[tokio::test]
    async fn registry_routes_mcp_calls_end_to_end() {
        if !python3_available() {
            eprintln!("python3 missing — skipping");
            return;
        }
        let svc = Arc::new(McpService::new());
        svc.ensure_all(&[fake_row("fake")], None).await;
        let registry = crate::tools::ToolRegistry::new(Arc::clone(&svc));
        // The merged catalog: 8 built-ins plus the fixture's 3 tools.
        let specs = registry.specs(&[]);
        assert_eq!(specs.len(), 11);
        assert!(specs.iter().any(|s| s.name == "mcp:fake:echo"));
        assert!(registry.is_known("mcp:fake:echo"));
        let ctx = crate::tools::ToolContext {
            app: None,
            shot: || Ok(None),
        };
        let out = registry
            .execute("mcp:fake:echo", json!({"text": "routed"}), &ctx)
            .await
            .unwrap();
        assert_eq!(out.content, "routed");
    }
```

Run — expect compile errors (`ToolRegistry::new` takes no arguments yet, `Deps` has no `mcp`):

```
cd apps/native/src-tauri && cargo test tools:: 2>&1 | tail -5
```

- [ ] **Step 2: Rework `ToolRegistry` as the delegate**

In `apps/native/src-tauri/src/tools/mod.rs`:

1. After `use crate::llm::ToolSpec;` (:13) add:

```rust
use std::sync::Arc;

use crate::tools::mcp::McpService;
```

1. Replace the struct (:53-58) and constructor (:65-79):

```rust
/// The built-in catalog plus the MCP delegate — `mcp:`-prefixed names
/// route to the service for `is_known`/`execute`, and live MCP specs
/// merge into `specs`. The registry itself stays immutable after
/// startup; the service owns the dynamic lifecycle. CATALOG order is
/// the Settings list order and the order specs are advertised; MCP
/// tools append after built-ins.
pub(crate) struct ToolRegistry {
    tools: Vec<BuiltInTool>,
    by_name: HashMap<String, usize>,
    mcp: Arc<McpService>,
}
```

```rust
    pub(crate) fn new(mcp: Arc<McpService>) -> Self {
        let tools: Vec<BuiltInTool> = builtins::CATALOG
            .iter()
            .map(|(spec, run)| BuiltInTool {
                spec: spec(),
                run: *run,
            })
            .collect();
        let by_name = tools
            .iter()
            .enumerate()
            .map(|(i, t)| (t.spec.name.clone(), i))
            .collect();
        Self { tools, by_name, mcp }
    }
```

1. Replace `specs`/`is_known`/`execute` (:81-119):

```rust
    /// Advertised specs: enabled built-ins minus `disabled` names,
    /// then the live MCP merge (alive servers only — the service
    /// decides). `specs` is the seam preset narrowing also uses.
    pub(crate) fn specs(&self, disabled: &[String]) -> Vec<ToolSpec> {
        let mut specs: Vec<ToolSpec> = self
            .tools
            .iter()
            .filter(|t| !disabled.iter().any(|d| d == &t.spec.name))
            .map(|t| t.spec.clone())
            .collect();
        specs.extend(self.mcp.specs());
        specs
    }

    /// Built-in or cached MCP name — the loop's one known/unknown gate.
    pub(crate) fn is_known(&self, name: &str) -> bool {
        self.by_name.contains_key(name) || self.mcp.is_known(name)
    }

    /// Unknown names error — the loop maps that to an `is_error` tool
    /// result, never a run failure. `mcp:`-prefixed names route to the
    /// service (async pipe IO); built-ins run on the blocking pool
    /// (OS calls) with the context cloned in because the closure must
    /// be `'static`. The content cap bounds both paths.
    pub(crate) async fn execute(
        &self,
        name: &str,
        args: Value,
        ctx: &ToolContext,
    ) -> Result<ToolOutput, String> {
        let mut out = if name.starts_with("mcp:") {
            self.mcp.execute(name, args).await?
        } else {
            let Some(&i) = self.by_name.get(name) else {
                return Err(format!("unknown tool {name:?}"));
            };
            let run = self.tools[i].run;
            let ctx = ctx.clone();
            tokio::task::spawn_blocking(move || run(&args, &ctx))
                .await
                .map_err(|e| format!("tool task failed: {e}"))??
        };
        if out.content.chars().count() > TOOL_CONTENT_CAP {
            let mut head: String = out.content.chars().take(TOOL_CONTENT_CAP).collect();
            head.push_str("\n[truncated]");
            out.content = head;
        }
        Ok(out)
    }
```

1. The `impl Default for ToolRegistry` block (:122-126) — delete it entirely. Nothing constructs the registry through `Default` (verified: only `new()` call sites exist, all updated in this task) and a default would silently mint a SECOND disconnected service.

2. Update the module doc (:1-3): the registry merges built-ins with MCP-provided tools through the `McpService` delegate — replace "(later plan)" phrasing:

```rust
//! tools — the Ask agentic loop's execution layer. The registry merges
//! built-in tools (builtins::CATALOG) with MCP-provided tools (the
//! `mcp` module's lazily-spawned stdio servers); every call passes the
//! same approval gate in `ask/tools.rs`.
```

- [ ] **Step 3: AppState + Deps wiring**

In `apps/native/src-tauri/src/state.rs`:

1. After the `tools` field (:65) add:

```rust
    /// The MCP server lifecycle — lazily-spawned stdio children whose
    /// tools merge into the registry above (it holds a clone of this
    /// same `Arc`; the field exists for `ensure_all`/`reload`/`status`,
    /// which the registry API doesn't cover).
    pub(crate) mcp: Arc<crate::tools::mcp::McpService>,
```

1. In `deps()` (:132-148) after `tools: Arc::clone(&self.tools),` add:

```rust
            mcp: Arc::clone(&self.mcp),
```

1. In `for_test` (:195-229): insert a `let` binding BEFORE the `Self {` literal so the test harness shares ONE service exactly like prod. At the top of the fn body add:

```rust
        // One shared service, same as prod: the registry delegates to
        // it and the field serves ensure/reload/status — a test that
        // ever populates one must see it in the other.
        let mcp = Arc::new(crate::tools::mcp::McpService::new());
```

and inside the literal, replace `tools: Arc::new(crate::tools::ToolRegistry::new()),` with:

```rust
            tools: Arc::new(crate::tools::ToolRegistry::new(Arc::clone(&mcp))),
            mcp,
```

(`Arc` already resolves in state.rs — it's used for every other field.)

In `apps/native/src-tauri/src/lib.rs`, in the `app.manage(AppState { ... })` literal — BEFORE it (just above `app.manage`, :205) add:

```rust
            // One MCP service, shared: the registry delegates `mcp:`
            // tool routing to it, the ask pipeline ensures/spawns
            // through it, and the commands read its status.
            let mcp = Arc::new(tools::mcp::McpService::new());
```

and change the `tools` line (:215) plus add the field:

```rust
                tools: Arc::new(tools::ToolRegistry::new(Arc::clone(&mcp))),
                mcp,
```

In `apps/native/src-tauri/src/ask/mod.rs` — `Deps` (:207-237): after the `tools` field (:220-224) add:

```rust
    /// The MCP lifecycle — `Arc`'d like `tools`: the spawned task's
    /// first act is `ensure_all` (lazy spawn/respawn) before the spec
    /// build, and the registry shares the same service for execution.
    pub mcp: Arc<crate::tools::mcp::McpService>,
```

- [ ] **Step 4: Rewire `kick` — async spec build inside the spawned task**

In `apps/native/src-tauri/src/ask/mod.rs`:

1. In the config-lock tuple (:738-797): drop `tool_specs` — the tuple becomes `(candidates, vision, language, instruction, preset_hit, memory)`. Remove the trailing tuple element AND its comment (:793-796):

```rust
                crate::memory::prepare_hook(
                    &cfg,
                    &ks,
                    Arc::clone(&deps.db),
                    Arc::clone(&deps.memory),
                    changed,
                    consent,
                ),
            )
        };
```

(the `deps.tools.specs(&cfg.tools.disabled)` element and its `// The advertised tool set` comment are gone; the destructure at :738 drops `, tool_specs`.)

1. Replace the pre-flight `tool_run` block (:873-892, the comment starting "The agentic loop's per-run config" through the closing `});`) with:

```rust
        // The tool wiring rides into the spawned task as Arcs — the
        // spec build happens in there because the MCP handshake is
        // async: the first send pays the bounded spawn so MCP tools
        // advertise from the very first run. `user_path` snapshots the
        // same login-shell PATH the chain resolution above uses.
        // `pending_tools` clones HERE, in pre-flight: the task's `emit`
        // closure moves `svc`, after which the service is unreachable.
        let tools_registry = Arc::clone(&deps.tools);
        let mcp = Arc::clone(&deps.mcp);
        let config = Arc::clone(&deps.config);
        let user_path = deps.user_path.map(str::to_string);
        let pending_tools = Arc::clone(&svc.pending_tools);
```

1. Inside the spawned task, immediately BEFORE `let _ = send_chain(` (:920), insert:

```rust
            // MCP servers spawn lazily HERE — never at startup, never in
            // sync pre-flight. `ensure_all` reconciles the config rows
            // (spawn missing, respawn changed, retry each death once)
            // concurrently and bounded per server; then the spec build
            // merges whatever is alive. `None` when nothing survives
            // `[tools].disabled` and no MCP tool connected — the chain
            // streams plain, exactly like before tools existed.
            let tool_run = {
                let rows = config.lock().mcp.servers.clone();
                if !rows.is_empty() {
                    mcp.ensure_all(&rows, user_path.as_deref()).await;
                }
                let disabled = config.lock().tools.disabled.clone();
                let specs = tools_registry.specs(&disabled);
                (!specs.is_empty()).then(|| tools::ToolRunConfig {
                    specs,
                    registry: Arc::clone(&tools_registry),
                    ctx: crate::tools::ToolContext {
                        app: Some(app.clone()),
                        shot: crate::capture::shot_fullscreen,
                    },
                    pending: pending_tools,
                    run: gen,
                    session_id,
                    config: Arc::clone(&config),
                    app: Some(app.clone()),
                    max_calls: tools::MAX_TOOL_CALLS,
                })
            };
```

(The `tools: tool_run` entry in `ChainOpts` at :947 is unchanged — it now picks up the task-local binding.)

- [ ] **Step 5: Mechanical constructor updates in `ask/tests.rs`**

The four construction sites (:4916, :4990, :5073, :5137) all read `let registry = Arc::new(crate::tools::ToolRegistry::new());` — change each to:

```rust
    let registry = Arc::new(crate::tools::ToolRegistry::new(Arc::new(
        crate::tools::mcp::McpService::new(),
    )));
```

Nothing else in the loop tests changes — `ToolRunConfig`'s shape is untouched and an empty service contributes no specs, so all existing assertions (including the `log[0]` advertised-names checks) hold.

- [ ] **Step 6: Run the full Rust suite + commit**

```
cd apps/native/src-tauri && cargo test 2>&1 | tail -8
```

Expect: whole suite green — the loop tests unchanged, the routing tests passing. Then commit:

```
git add -A && git commit -m "tools: route mcp tools through the registry and ask loop"
```

---

### Task 5: Commands — `mcp_status`, `mcp_reload`, registration, the `tool_set_disabled` guard

The IPC surface. House rule: registration in `tauri::generate_handler!` and the `commands.ts` mirror land in the same commit, and the contract test in `src/tests.rs` asserts both.

**Files:**

- Modify: `apps/native/src-tauri/src/commands/tools.rs`
- Modify: `apps/native/src-tauri/src/lib.rs` (registration)
- Modify: `apps/native/src-tauri/src/tests.rs` (contract test)
- Modify: `apps/native/src/lib/commands.ts` (typed wrappers — same commit)

**Interfaces — produces (Task 6 consumes):**

```rust
#[tauri::command] pub(crate) fn mcp_status(state: State<'_, AppState>) -> serde_json::Value;
#[tauri::command] pub(crate) async fn mcp_reload(app: AppHandle) -> Result<serde_json::Value, String>;
// Payload shape, both commands:
// { "servers": [{ "name": String, "command": String, "args": [String],
//                "state": "alive"|"dead"|"not_spawned", "error": String|null,
//                "tools": [{ "name": String, "description": String, "granted": bool }] }] }
```

```ts
export interface McpToolStatus { name: string; description: string; granted: boolean; }
export interface McpServerStatus {
  name: string; command: string; args: string[];
  state: 'alive' | 'dead' | 'not_spawned';
  error: string | null;
  tools: McpToolStatus[];
}
export const mcpStatus: () => Promise<{ servers: McpServerStatus[] }>
export const mcpReload: () => Promise<{ servers: McpServerStatus[] }>
```

- [ ] **Step 1: Write the failing contract test**

In `apps/native/src-tauri/src/tests.rs`, append (following the file's established `concat!` pattern so the asserts can't self-satisfy):

```rust
/// The MCP command surface: status is a sync read (never spawns),
/// reload is the async kill+respawn recovery path, and both are
/// registered. `tool_set_disabled` must reject `mcp:` names — MCP
/// tools can't be individually disabled (remove their server), and
/// the registry merge would otherwise accept them.
#[test]
fn mcp_commands_are_registered_and_disable_rejects_mcp_names() {
    let source = include_str!("lib.rs");
    assert!(source.contains(concat!("mcp", "_status,")));
    assert!(source.contains(concat!("mcp", "_reload,")));
    let commands = include_str!("commands/tools.rs");
    assert!(commands.contains("fn mcp_status("));
    assert!(commands.contains("async fn mcp_reload("));
    let body = commands
        .split("fn tool_set_disabled(")
        .nth(1)
        .and_then(|rest| rest.split("\n#[tauri::command").next())
        .expect("tool_set_disabled body not found");
    assert!(
        body.contains("mcp:"),
        "tool_set_disabled must reject mcp:-prefixed names"
    );
}
```

Run it — expect failure:

```
cd apps/native/src-tauri && cargo test mcp_commands 2>&1 | tail -5
```

Expected: `assertion failed: source.contains(concat!("mcp", "_status,"))`.

- [ ] **Step 2: Implement the commands + the guard**

In `apps/native/src-tauri/src/commands/tools.rs`, append:

```rust
/// The shared payload builder — `mcp_status` reads it, `mcp_reload`
/// returns it after the respawn so the Settings section swaps state in
/// one render. `env` deliberately does NOT ride along: the values are
/// the user's spawn secrets-adjacent config, and the status channel
/// doesn't need them (the editor round-trips `env` through config).
fn mcp_status_payload(
    mcp: &crate::tools::mcp::McpService,
    rows: &[crate::config::McpServerPref],
    allowed: &[String],
) -> serde_json::Value {
    let servers: Vec<serde_json::Value> = mcp
        .status(rows)
        .into_iter()
        .map(|s| {
            json!({
                "name": s.name,
                "command": s.command,
                "args": s.args,
                "state": s.state,
                "error": s.error,
                "tools": s.tools.iter().map(|t| json!({
                    "name": t.name,
                    "description": t.description,
                    "granted": allowed.contains(&t.name),
                })).collect::<Vec<_>>(),
            })
        })
        .collect();
    json!({ "servers": servers })
}

/// Settings → Tools MCP section read model: one row per configured
/// server with its runtime state and cached tools. Read-only — never
/// spawns. `granted` merges `[tools].allowed` so the section renders
/// grant badges without a second config round-trip.
#[tauri::command]
pub(crate) fn mcp_status(state: State<'_, AppState>) -> serde_json::Value {
    let (rows, allowed) = {
        let cfg = state.config.lock();
        (cfg.mcp.servers.clone(), cfg.tools.allowed.clone())
    };
    mcp_status_payload(&state.mcp, &rows, &allowed)
}

/// Kill + respawn every configured server and refresh its tool list —
/// the Settings section's recovery path for wedged/dead servers and
/// the convergence point after editing rows. Awaits the login-shell
/// PATH capture so respawns resolve `npx` exactly like a send would.
/// Returns the same payload `mcp_status` reads.
#[tauri::command]
pub(crate) async fn mcp_reload(app: AppHandle) -> Result<serde_json::Value, String> {
    let state = app.state::<AppState>();
    let rows = state.config.lock().mcp.servers.clone();
    let env_path = state.user_path().await.to_string();
    state.mcp.reload(&rows, Some(&env_path)).await;
    let allowed = state.config.lock().tools.allowed.clone();
    Ok(mcp_status_payload(&state.mcp, &rows, &allowed))
}
```

And in the same file, inside `tool_set_disabled` (:28-51) — BEFORE the `is_known` check — insert the guard (MCP names became `is_known` in Task 4; without this they'd be disablable, contradicting the config rule):

```rust
    if name.starts_with("mcp:") {
        return Err(
            "mcp tools can't be disabled individually — remove their server instead".to_string(),
        );
    }
```

- [ ] **Step 3: Register in `generate_handler!`**

In `apps/native/src-tauri/src/lib.rs`, after `tool_set_grant,` (:388) add:

```rust
            mcp_status,
            mcp_reload,
```

- [ ] **Step 4: Mirror the wrappers in `commands.ts` (same commit)**

In `apps/native/src/lib/commands.ts`, in the tools section (after `toolSetGrant`, :394-397) add:

```ts
/** `mcp_status`/`mcp_reload` per-tool row — a cached namespaced MCP
 *  tool with its grant state merged server-side. */
export interface McpToolStatus {
  name: string;
  description: string;
  granted: boolean;
}

/** `mcp_status`/`mcp_reload` per-server row — `state` drives the
 *  badge: `alive` (tools cached), `dead` (error carried, cache kept),
 *  `not_spawned` (never needed yet — servers spawn lazily). */
export interface McpServerStatus {
  name: string;
  command: string;
  args: string[];
  state: 'alive' | 'dead' | 'not_spawned';
  error: string | null;
  tools: McpToolStatus[];
}

/** Per-configured-server runtime state — read-only, never spawns. */
export const mcpStatus = () => invoke<{ servers: McpServerStatus[] }>('mcp_status');

/** Kill + respawn every server and refresh its tools — the recovery
 *  path after editing rows or un-wedging a dead server. Resolves to
 *  the same payload as `mcpStatus`. */
export const mcpReload = () => invoke<{ servers: McpServerStatus[] }>('mcp_reload');
```

- [ ] **Step 5: Run + commit**

```
cd apps/native/src-tauri && cargo test 2>&1 | tail -5
cd apps/native && bun run check-types
```

Expect green on both. Commit:

```
git add -A && git commit -m "commands: add mcp_status and mcp_reload"
```

---

### Task 6: Webview — Settings → Tools MCP section + MCP rows in the tool list

The visible surface: the Tools tab renders MCP tools (no disable switch — an `mcp` tag instead) and gains the server list editor below, following `PresetsTab`'s confirmed-list + serialized-writes pattern exactly.

**Files:**

- Create: `apps/native/src/components/prefs/McpSection.tsx`
- Modify: `apps/native/src/components/prefs/ToolsTab.tsx`
- Create: `apps/native/src/__tests__/components/prefs/McpSection.test.tsx`
- Modify: `apps/native/src/__tests__/components/prefs/ToolsTab.test.tsx` (one added test)

**Interfaces — consumes:** `mcpStatus`/`mcpReload`/`McpServerStatus`/`McpServerPref` + `configSet('mcp.servers')` + `configGet` (Task 5/Task 1), `toolSetGrant` (existing).

- [ ] **Step 1: Write the failing McpSection test**

Create `apps/native/src/__tests__/components/prefs/McpSection.test.tsx` exactly:

```tsx
/// <reference types="bun-types" />
import { afterEach, beforeEach, expect, mock, test } from 'bun:test';
import { GlobalWindow } from 'happy-dom';
import { act } from 'react';
import type { McpServerPref, McpServerStatus } from '@/lib/commands';

const win = new GlobalWindow();
Object.assign(globalThis, {
  window: win,
  document: win.document,
  navigator: win.navigator,
  IS_REACT_ACT_ENVIRONMENT: true,
});
const { createRoot } = await import('react-dom/client');

let servers: McpServerPref[] = [];
let status: McpServerStatus[] = [];
const invocations: [string, unknown][] = [];
const listeners = new Set<() => void>();
mock.module('@tauri-apps/api/core', () => ({
  convertFileSrc: (path: string) => path,
  invoke: (command: string, args?: Record<string, unknown>) => {
    if (command === 'config_get') {
      return Promise.resolve({ mcp: { servers } });
    }
    if (command === 'config_set') {
      invocations.push(['config_set', args]);
      if (args!.key === 'mcp.servers') {
        servers = args!.value as McpServerPref[];
      }
      return Promise.resolve({ mcp: { servers } });
    }
    if (command === 'mcp_status') {
      return Promise.resolve({ servers: status });
    }
    if (command === 'mcp_reload') {
      invocations.push(['mcp_reload', args]);
      return Promise.resolve({ servers: status });
    }
    throw new Error(`Unexpected command: ${command}`);
  },
}));
mock.module('@tauri-apps/api/event', () => ({
  listen: (_name: string, handler: (event: { payload: unknown }) => void) => {
    const emit = () => handler({ payload: {} });
    listeners.add(emit);
    return Promise.resolve(() => {
      listeners.delete(emit);
    });
  },
}));

const { McpSection } = await import('@/components/prefs/McpSection');

const aliveRow: McpServerStatus = {
  name: 'filesystem',
  command: 'npx',
  args: ['-y', '@modelcontextprotocol/server-filesystem', '/tmp'],
  state: 'alive',
  error: null,
  tools: [
    { name: 'mcp:filesystem:read_file', description: 'Read a file.', granted: false },
    { name: 'mcp:filesystem:write_file', description: 'Write a file.', granted: true },
  ],
};

let host: HTMLDivElement;
let root: ReturnType<typeof createRoot>;
beforeEach(() => {
  servers = [];
  status = [];
  invocations.length = 0;
  listeners.clear();
  host = document.createElement('div');
  document.body.appendChild(host);
  root = createRoot(host);
});
afterEach(async () => {
  await act(async () => root.unmount());
  host.remove();
});

test('server rows render command, state, and tool visibility', async () => {
  servers = [
    { name: 'filesystem', command: 'npx', args: ['-y', 'fs-server'], env: {} },
    { name: 'broken', command: 'nope', args: [], env: {} },
  ];
  status = [
    aliveRow,
    {
      name: 'broken',
      command: 'nope',
      args: [],
      state: 'dead',
      error: 'spawn "nope": No such file or directory',
      tools: [],
    },
  ];
  await act(async () => root.render(<McpSection />));
  expect(host.textContent).toContain('filesystem');
  expect(host.textContent).toContain('npx -y fs-server');
  expect(host.textContent).toContain('2 tools');
  // Connected-tools visibility: names render under the server.
  expect(host.textContent).toContain('mcp:filesystem:read_file');
  // The dead server shows its error honestly.
  expect(host.textContent).toContain('dead');
  expect(host.textContent).toContain('No such file or directory');
});

test('a never-spawned server reads as not started', async () => {
  servers = [{ name: 'lazy', command: 'npx', args: [], env: {} }];
  status = [
    { name: 'lazy', command: 'npx', args: [], state: 'not_spawned', error: null, tools: [] },
  ];
  await act(async () => root.render(<McpSection />));
  expect(host.textContent).toContain('not started');
});

test('removing a server writes the filtered list', async () => {
  servers = [
    { name: 'filesystem', command: 'npx', args: [], env: {} },
    { name: 'other', command: 'x', args: [], env: {} },
  ];
  await act(async () => root.render(<McpSection />));
  const trash = host.querySelector(
    'button[aria-label="Remove filesystem"]',
  ) as HTMLButtonElement;
  await act(async () => trash.click());
  await act(async () => Promise.resolve());
  const write = invocations.find(([c]) => c === 'config_set');
  expect(write).toBeTruthy();
  const args = write![1] as { key: string; value: McpServerPref[] };
  expect(args.key).toBe('mcp.servers');
  expect(args.value.map((s) => s.name)).toEqual(['other']);
});

test('the editor parses args lines and KEY=VALUE env into the write', async () => {
  await act(async () => root.render(<McpSection />));
  const addButton = Array.from(host.querySelectorAll('button')).find(
    (b) => b.textContent === 'Add server',
  ) as HTMLButtonElement;
  await act(async () => addButton.click());
  // Native setter + happy-dom Event — the exact MemoryTab.test.tsx
  // pattern (`win.HTMLInputElement` — the bare globals don't exist in
  // these tests): the patched React setter would update the input's
  // value tracker and swallow the synthetic change.
  const set = async (label: string, value: string) => {
    const field = host.querySelector(`[aria-label="${label}"]`) as
      | HTMLInputElement
      | HTMLTextAreaElement;
    expect(field).toBeTruthy();
    const proto =
      field.tagName === 'TEXTAREA'
        ? win.HTMLTextAreaElement.prototype
        : win.HTMLInputElement.prototype;
    Object.getOwnPropertyDescriptor(proto, 'value')!.set!.call(field, value);
    await act(async () =>
      field.dispatchEvent(new win.Event('input', { bubbles: true }) as unknown as Event),
    );
  };
  await set('Server name', 'filesystem');
  await set('Server command', 'npx');
  await set('Server args', '-y\n@modelcontextprotocol/server-filesystem\n/tmp');
  await set('Server env', 'LOG_LEVEL=error\nDEBUG=1');
  const save = Array.from(host.querySelectorAll('button')).find(
    (b) => b.textContent === 'Add server' && b.closest('[data-mcp-editor]'),
  ) as HTMLButtonElement;
  await act(async () => save.click());
  await act(async () => Promise.resolve());
  const write = invocations.find(([c]) => c === 'config_set');
  expect(write).toBeTruthy();
  const args = write![1] as { value: McpServerPref[] };
  expect(args.value).toHaveLength(1);
  expect(args.value[0].name).toBe('filesystem');
  expect(args.value[0].command).toBe('npx');
  expect(args.value[0].args).toEqual(['-y', '@modelcontextprotocol/server-filesystem', '/tmp']);
  expect(args.value[0].env).toEqual({ LOG_LEVEL: 'error', DEBUG: '1' });
});

test('reload invokes mcp_reload and swaps state in', async () => {
  servers = [{ name: 'filesystem', command: 'npx', args: [], env: {} }];
  status = [aliveRow];
  await act(async () => root.render(<McpSection />));
  const reload = host.querySelector(
    'button[aria-label="Reload MCP servers"]',
  ) as HTMLButtonElement;
  await act(async () => reload.click());
  await act(async () => Promise.resolve());
  expect(invocations.some(([c]) => c === 'mcp_reload')).toBe(true);
});
```

Run it — expect failure (the component doesn't exist):

```
cd apps/native && bun test src/__tests__/components/prefs/McpSection.test.tsx 2>&1 | tail -5
```

Expected failure: module resolution error for `@/components/prefs/McpSection`.

- [ ] **Step 2: Implement `McpSection.tsx`**

Create `apps/native/src/components/prefs/McpSection.tsx` exactly:

```tsx
/**
 * McpSection — the Tools tab's MCP server list. Rows persist as
 * `[[mcp.servers]]` in config.toml through whole-list `mcp.servers`
 * writes (the `prompts.custom` pattern — confirmed-list ref plus a
 * serialized write chain); runtime state reads from `mcp_status` and
 * Reload re-spawns everything through `mcp_reload`. Servers spawn
 * LAZILY — a row the model has never needed reads "not started", and
 * edits apply on the next Ask or Reload (no respawn on save). `env`
 * is plaintext in config.toml like every non-secret pref — never put
 * real secrets in it.
 */
import { useEffect, useRef, useState } from 'react';
import { RefreshCwIcon, Trash2Icon } from '@marvis/ui';
import {
  configGet,
  configSet,
  mcpReload,
  mcpStatus,
  type McpServerPref,
  type McpServerStatus,
} from '@/lib/commands';
import { EV_CONFIG_CHANGED, useTauriEvent } from '@/lib/events';
import {
  BTN_OUTLINE,
  BTN_PRIMARY,
  BTN_SM,
  ICON_BTN,
  PRF_ROW,
  PRF_ROWS,
  PROV_ERR,
  PR_LABEL,
  PR_SUB,
  cn,
} from '@/lib/classes';
import { PrefRow } from './bits';

const INPUT =
  'w-full rounded-lg border border-border bg-input-well px-2.5 py-1.5 text-[12.5px] text-foreground outline-none transition-[border-color,box-shadow] duration-(--motion-fast) ease-(--ease) focus:border-accent focus:shadow-(--focus-ring)';

/** One editor draft — args/env edit as line-oriented text and parse on
 *  save: args one per line, env as `KEY=VALUE` lines. */
interface Draft {
  name: string;
  command: string;
  argsText: string;
  envText: string;
}

const draftFor = (s?: McpServerPref): Draft => ({
  name: s?.name ?? '',
  command: s?.command ?? '',
  argsText: (s?.args ?? []).join('\n'),
  envText: Object.entries(s?.env ?? {})
    .map(([k, v]) => `${k}=${v}`)
    .join('\n'),
});

/** Parse the draft into a row — server-side validation is authoritative
 *  (`validate_mcp_servers`); the client only rejects shape it can't
 *  even represent (env lines without `=`). */
const parseDraft = (
  draft: Draft,
): { row?: McpServerPref; error?: string } => {
  const args = draft.argsText
    .split('\n')
    .map((l) => l.trimEnd())
    .filter((l) => l.length > 0);
  const env: Record<string, string> = {};
  for (const line of draft.envText.split('\n')) {
    const trimmed = line.trim();
    if (!trimmed) continue;
    const eq = trimmed.indexOf('=');
    if (eq <= 0) {
      return { error: `env line ${JSON.stringify(trimmed)} needs KEY=VALUE` };
    }
    env[trimmed.slice(0, eq)] = trimmed.slice(eq + 1);
  }
  return {
    row: {
      name: draft.name.trim(),
      command: draft.command.trim(),
      args,
      env,
    },
  };
};

/** The state badge's text — alive carries the connected-tool count,
 *  dead its error, and a never-needed server reads honestly as not
 *  started (lazy spawn). */
const stateLine = (s?: McpServerStatus): string => {
  if (!s || s.state === 'not_spawned') return 'not started — spawns on first use';
  if (s.state === 'dead') return `dead — ${s.error ?? 'unknown error'}`;
  return `${s.tools.length} tool${s.tools.length === 1 ? '' : 's'}`;
};

export const McpSection = () => {
  const [servers, setServers] = useState<McpServerPref[]>([]);
  const [status, setStatus] = useState<McpServerStatus[]>([]);
  const [error, setError] = useState('');
  const [saveError, setSaveError] = useState('');
  const [editing, setEditing] = useState<Draft | null>(null);
  /** The row name being edited — `null`-ish for a new row (rename =
   *  replace in place at the same list slot). */
  const [editingName, setEditingName] = useState<string | null>(null);
  const [reloading, setReloading] = useState(false);
  const confirmed = useRef<McpServerPref[]>([]);
  const writes = useRef(Promise.resolve());

  const refresh = () => {
    void configGet()
      .then((c) => {
        confirmed.current = c.mcp.servers;
        setServers(c.mcp.servers);
      })
      .catch(() => setError('Could not load MCP servers'));
    void mcpStatus()
      .then((r) => setStatus(r.servers))
      .catch(() => {});
  };
  // eslint-disable-next-line react-hooks/exhaustive-deps
  useEffect(refresh, []);
  useTauriEvent(EV_CONFIG_CHANGED, refresh);

  /** Whole-list writes, serialized — build the next list only after the
   *  previous write confirmed (the PresetsTab pattern). A rejected
   *  write leaves the confirmed list intact and never wedges the chain. */
  const write = (update: (current: McpServerPref[]) => McpServerPref[]) => {
    const result = writes.current.then(async () => {
      const config = await configSet('mcp.servers', update(confirmed.current));
      confirmed.current = config.mcp.servers;
      setServers(config.mcp.servers);
    });
    writes.current = result.catch(() => {});
    return result;
  };

  const startNew = () => {
    setEditingName(null);
    setSaveError('');
    setEditing(draftFor());
  };

  const save = () => {
    if (!editing) return;
    const { row, error: parseError } = parseDraft(editing);
    setSaveError(parseError ?? '');
    if (!row) return;
    void write((current) =>
      editingName === null
        ? [...current, row]
        : current.map((s) => (s.name === editingName ? row : s)),
    )
      .then(() => setEditing(null))
      .catch((e) => setSaveError(typeof e === 'string' ? e : 'Save failed'));
  };

  const reload = () => {
    setReloading(true);
    setError('');
    void mcpReload()
      .then((r) => setStatus(r.servers))
      .catch(() => setError('Reload failed'))
      .finally(() => setReloading(false));
  };

  const commandLine = (s: McpServerPref) => [s.command, ...s.args].join(' ');

  return (
    <>
      <div className='mt-6 mb-2 flex items-center justify-between'>
        <h3 className='text-[13px] font-[550]'>MCP servers</h3>
        <button
          type='button'
          aria-label='Reload MCP servers'
          className={cn(BTN_SM, BTN_OUTLINE, 'inline-flex items-center gap-1.5')}
          disabled={reloading}
          onClick={reload}>
          <RefreshCwIcon className='size-3' />
          {reloading ? 'Reloading…' : 'Reload'}
        </button>
      </div>
      <p className={PR_SUB}>
        Stdio MCP servers — their tools join the list above as{' '}
        <code>mcp:name:tool</code> and pass the same approval gate. Servers
        spawn on first use; edits apply on the next Ask or Reload.
      </p>

      <div className={PRF_ROWS}>
        {servers.map((s) => {
          const st = status.find((r) => r.name === s.name);
          return (
            <div key={s.name}>
              <PrefRow
                label={s.name}
                sub={
                    <>
                      {commandLine(s)}
                      <br />
                      {stateLine(st)}
                    </>
                }>
                <button
                  type='button'
                  className={cn(BTN_SM, BTN_OUTLINE)}
                  onClick={() => {
                    setEditingName(s.name);
                    setSaveError('');
                    setEditing(draftFor(s));
                  }}>
                  Edit
                </button>
                <button
                  type='button'
                  aria-label={`Remove ${s.name}`}
                  className={ICON_BTN}
                  onClick={() =>
                    void write((current) => current.filter((x) => x.name !== s.name)).catch(
                      () => {},
                    )
                  }>
                  <Trash2Icon className='size-3.5' />
                </button>
              </PrefRow>
              {st && st.tools.length > 0 && (
                <div className='border-b border-border px-3.5 pb-2'>
                  {st.tools.map((t) => (
                    <div key={t.name} className='py-0.5 text-[11.5px] text-muted-foreground'>
                      <code>{t.name}</code>
                      {t.description ? ` — ${t.description}` : ''}
                      {t.granted && ' · always allowed'}
                    </div>
                  ))}
                </div>
              )}
            </div>
          );
        })}
        {servers.length === 0 && !editing && (
          <div className={cn(PRF_ROW, 'border-b-0')}>
            <div className={PR_SUB}>No MCP servers configured.</div>
          </div>
        )}

        {editing ? (
          <div data-mcp-editor className={cn(PRF_ROW, 'flex-col items-stretch gap-2.5 border-b-0')}>
            <div className='flex gap-2'>
              <input
                aria-label='Server name'
                maxLength={32}
                placeholder='Name — a-z 0-9 -'
                className={cn(INPUT, 'w-40')}
                value={editing.name}
                onChange={(e) => setEditing({ ...editing, name: e.target.value })}
              />
              <input
                aria-label='Server command'
                placeholder='Command — e.g. npx'
                className={INPUT}
                value={editing.command}
                onChange={(e) => setEditing({ ...editing, command: e.target.value })}
              />
            </div>
            <textarea
              aria-label='Server args'
              placeholder={'Args — one per line, e.g.\n-y\n@modelcontextprotocol/server-filesystem'}
              className={cn(INPUT, 'min-h-16 resize-y font-mono text-[11.5px] leading-relaxed')}
              value={editing.argsText}
              onChange={(e) => setEditing({ ...editing, argsText: e.target.value })}
            />
            <textarea
              aria-label='Server env'
              placeholder={'Env — KEY=VALUE per line (optional). Plaintext in config.toml — no real secrets.'}
              className={cn(INPUT, 'min-h-10 resize-y font-mono text-[11.5px] leading-relaxed')}
              value={editing.envText}
              onChange={(e) => setEditing({ ...editing, envText: e.target.value })}
            />
            {saveError && <p className={PROV_ERR}>{saveError}</p>}
            <div className='flex justify-end gap-2'>
              <button
                type='button'
                className={cn(BTN_SM, BTN_OUTLINE)}
                onClick={() => setEditing(null)}>
                Cancel
              </button>
              <button
                type='button'
                className={cn(BTN_SM, BTN_PRIMARY)}
                disabled={!editing.name.trim() || !editing.command.trim()}
                onClick={save}>
                {editingName === null ? 'Add server' : 'Save'}
              </button>
            </div>
          </div>
        ) : (
          <div className={cn(PRF_ROW, 'border-b-0')}>
            <div>
              <div className={PR_LABEL}>New server</div>
              <div className={PR_SUB}>
                The name becomes the <code>mcp:name:…</code> namespace for its tools.
              </div>
            </div>
            <span className='inline-flex flex-none items-center gap-2'>
              <button type='button' className={cn(BTN_SM, BTN_OUTLINE)} onClick={startNew}>
                Add server
              </button>
            </span>
          </div>
        )}
      </div>
      {error && <p className={PROV_ERR}>{error}</p>}
    </>
  );
};
```

Verify against the test expectations: `bun test src/__tests__/components/prefs/McpSection.test.tsx` — NOTE the editor test finds the save button by `data-mcp-editor` proximity and the add-row button by exact text `Add server`; both exist in this markup. If `bun test` reveals happy-dom quirks in the input setter helper (it uses the native setter + `input` event because React 19 tracks value) and a simpler `change`-event dispatch works equally, adjust the TEST helper — not the component.

- [ ] **Step 3: Render MCP rows in the Tools list + mount the section**

In `apps/native/src/components/prefs/ToolsTab.tsx`:

1. Import at the top with the other imports:

```tsx
import { McpSection } from './McpSection';
```

1. In the row renderer (:80-104), replace the trailing `<Switch … />` element with the conditional — MCP tools can't be individually disabled, so they carry a tag instead of the switch (the grant badge + Revoke above stay shared):

```tsx
              {t.name.startsWith('mcp:') ? (
                <span className='flex-none rounded-full border border-border px-1.5 py-px text-[10px] font-medium text-muted-foreground'>
                  mcp
                </span>
              ) : (
                <Switch
                  checked={t.enabled}
                  onChange={(on) => void setEnabled(t, on)}
                  ariaLabel={`${t.enabled ? 'Disable' : 'Enable'} ${t.name}`}
                />
              )}
```

1. Update the explainer paragraph (:71-75) — append one sentence:

```tsx
        MCP server tools appear here as <code>mcp:name:tool</code> once
        connected — they can't be individually disabled; remove or edit
        their server below instead.
```

1. Render the section at the bottom — immediately before the closing `</>` (after the error line :111), add:

```tsx
      <McpSection />
```

Hmm — careful: the error `<p>` and the section order — put `<McpSection />` BEFORE `{error && …}`? No: keep the error where it is (it belongs to the built-in list) and append `<McpSection />` after it — the MCP section renders its own errors. Either is fine visually; pick after-the-error for reading order.

1. Add the row test — in `apps/native/src/__tests__/components/prefs/ToolsTab.test.tsx` append:

```tsx
test('mcp rows carry a tag instead of the disable switch', async () => {
  tools = [
    tool({ name: 'clipboard_read' }),
    tool({
      name: 'mcp:filesystem:read_file',
      description: 'Read a file.',
      granted: true,
    }),
  ];
  await act(async () => root.render(<ToolsTab />));
  // The built-in keeps its switch; the MCP row shows the tag and no switch.
  expect(host.querySelector('button[aria-label="Disable clipboard_read"]')).toBeTruthy();
  expect(host.querySelector('button[aria-label="Disable mcp:filesystem:read_file"]')).toBeNull();
  expect(host.querySelector('button[aria-label="Enable mcp:filesystem:read_file"]')).toBeNull();
  expect(host.textContent).toContain('mcp');
  // The grant badge + revoke still render for the MCP row.
  expect(host.querySelector('button[aria-label="Revoke mcp:filesystem:read_file"]')).toBeTruthy();
});
```

NOTE: this test file's `invoke` mock throws on unexpected commands — `McpSection` inside `ToolsTab` now invokes `config_get`/`mcp_status` on mount. Extend the mock in `ToolsTab.test.tsx` so these resolve benignly:

```tsx
    if (command === 'config_get') {
      return Promise.resolve({ mcp: { servers: [] } });
    }
    if (command === 'mcp_status') {
      return Promise.resolve({ servers: [] });
    }
```

(add both arms right before the `throw new Error(...)` line :43).

- [ ] **Step 4: Run webview tests + typecheck, then commit**

```
cd apps/native && bun test 2>&1 | tail -8
cd apps/native && bun run check-types
```

Expect all green. Commit:

```
git add -A && git commit -m "prefs: add MCP servers section to Tools tab"
```

---

### Task 7: Docs + final verification

- [ ] **Step 1: ROADMAP status flip**

In `ROADMAP.md` (:83), the MCP row reads `| MCP client (stdio servers) | exploring | Adopt the industry's tool format instead of inventing one — follow-up plan;`ToolRunConfig.specs`is the narrowing seam |`. Replace with:

```markdown
| MCP client (stdio servers) | shipped | `[[mcp.servers]]` rows spawn lazily on first use — newline-delimited JSON-RPC `initialize`/`tools/list`/`tools/call`, tools merge into the registry + approval gate as `mcp:<server>:<tool>`; death errors in-flight calls and earns one respawn per send; Settings → Tools edits rows, shows state/tools, and reloads — spec: `docs/superpowers/specs/2026-12-01-tools-skills-mcp-design.md` |
```

In `README.md` — check the Features list for the tools bullet added by the ask-tools-core work (grep `approval`); if present, extend that bullet's tool mention to include MCP servers (one clause — e.g. "built-in and MCP (stdio) tools"); if no such bullet exists, leave README untouched. The `guarded tool execution (MCP)` mention at README:214 is in the Phases 2–4 outlook line — leave it (it describes the phase, not the feature list).

- [ ] **Step 2: Full verification**

```
cd apps/native/src-tauri && cargo test 2>&1 | tail -8
cd apps/native && bun test 2>&1 | tail -8
cd apps/native && bun run check-types
cd apps/native && bun run build 2>&1 | tail -5
```

All must pass. `bun run build` (tsc + vite build) catches any type drift `check-types` shares but confirms the bundle builds.

Manual QA note for the user (do NOT perform — list it in the final report): configure a real server — e.g. `[[mcp.servers]]` `name = "filesystem"`, `command = "npx"`, `args = ["-y", "@modelcontextprotocol/server-filesystem", "/tmp"]` — send an Ask that reads a file, watch the approval card show `mcp:filesystem:read_file`, then kill the server mid-run and watch the error result + next-send respawn.

- [ ] **Step 3: Commit**

```
git add -A && git commit -m "docs: mark mcp client shipped in roadmap and readme"
```

---

## Self-review notes (resolved during planning)

- **The spec's "spawn on first tool use" is bootstrapped by advertising.** Literal first-use spawning can never fire (a server whose tools were never advertised is never called), so "first use" resolves to the first send needing the tool list — `ensure_all` runs inside the spawned task before the spec build, bounded at 30 s per server and concurrent across servers. Cost model: one bounded delay per server per app run, never at startup.
- **The retry budget is per distinct spawn params** (row + login-shell PATH). A config edit or the PATH capture landing late re-arms it — that's what lets a fixed row recover without `mcp_reload`, and keeps "no restart loop" honest for a permanently broken row.
- **`tool_set_disabled` needed a new guard**: Task 4 makes `is_known` MCP-aware, so without the explicit `mcp:` reject, MCP tools became disablable — contradicting the spec's "MCP tools are disabled by removing their server" (already encoded in `Config::normalize`, which strips `mcp:` names from `[tools].disabled`).
- **`for_test` shares ONE service exactly like prod** (a `let` binding before the struct literal) — the invariant "the registry's delegate IS the AppState field" holds everywhere, so a future test that populates the service can't silently diverge.
- **`svc` is unreachable inside the spawned task after the `emit` closure moves it** — `pending_tools` must clone in pre-flight. This is the kind of capture-ordering compile error the implementer would otherwise hit mid-task.
- **`mcp.execute` error strings are bare** — the loop's `execute_call` already wraps every error as `tool {name:?} failed: {e}`, and the namespaced tool name there carries the server identity; prefixing inside the service would double the prefix the model reads.
- **`ToolRegistry`'s `Default` impl is deleted** — a default would mint a second disconnected service silently, and no call site uses it (verified by grep: only `new()` constructions exist).
- **No new events.** MCP has no live stream — state changes are user-initiated (reload) or send-scoped; `mcp_status` is the read model and `config:changed` covers row edits. Rule 12's resync pairing is satisfied because there is no stream to resync.
- **120 s call timeout is a judgment call the spec doesn't mention** — documented in the plan; without it a hung third-party server wedges the run past the user's Stop button (`execute_call` is not cancel-aware, same as built-ins, but built-ins are short-lived first-party OS calls).
- **Windows `CREATE_NO_WINDOW`** is included for MCP spawns even though agent spawns don't use it — MCP servers are long-lived background processes, so a pinned console window would be permanent rather than flash-and-exit. (The agents gap is pre-existing and out of scope — noted here, not fixed.)
- **`env` values never leave the config channel** — `mcp_status` omits them entirely; error strings carry name/command only; stderr drains at `log::debug` and contains only what the server itself prints.
- **Milestone-4 seam:** preset narrowing will intersect `registry.specs()` output — since the merge lives inside `specs`, no further MCP work is needed there.
