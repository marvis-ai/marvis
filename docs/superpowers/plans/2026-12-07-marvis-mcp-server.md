# Marvis as a Local MCP Server for Agent CLIs — Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Agent CLI providers (codex, claude, devin) can call Marvis's built-in tools through a local MCP bridge — shim binary + in-app socket server — with every call passing the same approval gate as the native loop.

**Architecture:** Spec: `docs/superpowers/specs/2026-12-07-marvis-mcp-server-design.md`. The shim is a dumb stdio↔unix-socket byte pipe; the app hosts the real MCP server; per-ask session tokens route approval cards into the correct Ask conversation.

**Tech Stack:** Rust (Tauri 2, tokio), no new crates beyond what exists (check `Cargo.toml` before assuming — serde_json/tokio are present).

## Global Constraints

- Rust verification: `cargo test` from `apps/native/src-tauri`. Webview: `bun test` / `bun run check-types` from `apps/native`.
- Rule 14 (AGENTS.md): never hold a `parking_lot` guard across `.await`; clone data out first.
- Errors crossing the IPC/user boundary are user-surfaceable strings — no internal paths beyond the shim/socket paths, no panic text.
- NDJSON framing: one compact JSON object + `\n` per frame, both directions — mirrors the client codec in `tools/mcp.rs`.
- The approval gate is the security boundary. Nothing in this plan creates a path where an ungranted tool executes without a visible card.
- The pipeline/stream files are intricate — implementers must READ the actual call sites before editing and match existing patterns exactly. Where this plan says "verify at impl", do it against the installed binaries and record the result in the task report.

## File Structure

| File | Responsibility |
| --- | --- |
| `src/tools/mcpserver.rs` | In-app MCP server: socket listener, codec, session routing, method handlers |
| `src/tools/mod.rs` | Module wiring; `ToolRegistry` is reused untouched |
| `src/bin/marvis_mcp_shim.rs` | The stdio↔socket shim binary |
| `src/ask/tools.rs` | `resolve_call`/`execute_call` made crate-visible; shared gate context |
| `src/ask/stream.rs` | CLI-ask registration of the session token context |
| `src/llm/agents.rs` | MCP injection in the argv builder (codex/claude) |
| `src/commands/providers.rs` | Token minting + passing into provider construction |
| `src/state.rs` | `AppState` fields: server handle + session map |
| `src/lib.rs` | Startup wiring |
| `scripts/build-marvis.sh` | Shim staging beside the executable |
| `apps/native/src/components/prefs/ToolsTab.tsx` | Copy-only blurb update |

---

### Task 1: MCP server core — socket listener, codec, handshake, tools/list

**Files:**

- Create: `apps/native/src-tauri/src/tools/mcpserver.rs`
- Modify: `apps/native/src-tauri/src/tools/mod.rs` (module decl)

**Interfaces:**

- Consumes: `ToolRegistry::specs(disabled)` for the tool list; `[tools].disabled` from `Config`.
- Produces: `McpServer` handle with `pub(crate) fn start(socket_path, registry, config, sessions) -> tokio task` shape (final signature settles in Task 4 when the session map lands — Task 1 stubs sessions as a type alias). Later tasks rely on the codec + connection handling being correct.

- [ ] **Step 1: Write the failing tests**

Create the test module inside `mcpserver.rs` with tests driving the design (they will not compile until the module exists):

```rust
#[cfg(test)]
mod tests {
    use super::*;

    /// In-memory duplex pipe stand-in for the socket — the server's
    /// connection handler is transport-agnostic over AsyncRead+AsyncWrite.
    async fn serve_pair() -> (tokio::io::DuplexStream, tokio::task::JoinHandle<()>) {
        let (client, server) = tokio::io::duplex(64 * 1024);
        let registry = test_registry();
        let config = test_config(std::sync::Arc::new(|_| {}));
        let handle = tokio::spawn(handle_connection(server, registry, config));
        (client, handle)
    }

    async fn rpc(client: &mut tokio::io::DuplexStream, frame: serde_json::Value) -> serde_json::Value {
        use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
        let mut bytes = serde_json::to_vec(&frame).unwrap();
        bytes.push(b'\n');
        client.write_all(&bytes).await.unwrap();
        let mut line = String::new();
        BufReader::new(client).read_line(&mut line).await.unwrap();
        serde_json::from_str(&line).unwrap()
    }

    #[tokio::test]
    async fn initialize_handshake_advertises_tools_capability() {
        let (mut client, _h) = serve_pair().await;
        let r = rpc(&mut client, serde_json::json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-03-26","capabilities":{},"clientInfo":{"name":"t","version":"0"}}})).await;
        assert_eq!(r["id"], 1);
        assert!(r["result"]["capabilities"]["tools"].is_object());
        assert!(r["result"]["serverInfo"]["name"].as_str().unwrap().contains("marvis"));
    }

    #[tokio::test]
    async fn tools_list_mirrors_the_registry_shape() {
        let (mut client, _h) = serve_pair().await;
        let r = rpc(&mut client, serde_json::json!({"jsonrpc":"2.0","id":2,"method":"tools/list"})).await;
        let tools = r["result"]["tools"].as_array().unwrap();
        assert!(tools.iter().any(|t| t["name"] == "screen_capture"));
        let sc = tools.iter().find(|t| t["name"] == "screen_capture").unwrap();
        assert!(sc["description"].is_string());
        assert!(sc["inputSchema"].is_object());
    }

    #[tokio::test]
    async fn tools_list_omits_disabled_tools() {
        // same as above but with screen_capture in [tools].disabled —
        // the catalog switch governs the socket identically.
        // (implement per the disabled-filtering variant of serve_pair)
    }

    #[tokio::test]
    async fn unknown_method_is_a_jsonrpc_error_not_a_drop() {
        let (mut client, _h) = serve_pair().await;
        let r = rpc(&mut client, serde_json::json!({"jsonrpc":"2.0","id":9,"method":"bogus/nope"})).await;
        assert!(r["error"].is_object());
        assert_eq!(r["error"]["code"], -32601);
    }

    #[tokio::test]
    async fn notifications_get_no_response() {
        // notifications/initialized (no id) must not produce a frame —
        // assert via a timeout read. Also: ping WITH an id answers {}.
    }
}
```

(`test_registry`/`test_config` helpers: registry via `ToolRegistry::new(Arc::new(McpService::new()))`; config as the shared locked value the handlers read per request — see step 2.)

- [ ] **Step 2: Implement `mcpserver.rs`**

Module structure (write complete doc comments in the codebase's style):

```rust
//! mcpserver — Marvis as an MCP server: the mirror of `mcp.rs`'s
//! client. NDJSON-RPC over a unix socket; CLIs reach it through the
//! shim. `tools/list` feeds from the same registry seam as the native
//! loop so Settings toggles govern both identically.
```

Key components:

1. **`write_frame`** — copy the client codec's helper shape (compact JSON + `\n`), generic over `AsyncWrite`.
2. **Connection handling** — `async fn handle_connection(stream, registry, config)`:
   - First line may be the session preamble `{"marvis_session":"…"}`. If the first parsed object has that key, capture the token and DO NOT treat it as JSON-RPC. Anything else is protocol traffic from byte zero. (Task 3 consumes the token; Task 1 parses and discards it — structure the handler so the token threads through.)
   - Then per line: parse JSON; messages with `method` but no `id` are notifications → ignore; messages with both → dispatch.
   - Dispatch: `initialize` → result with `protocolVersion` echoing the client's if offered else `"2025-03-26"`, `capabilities: {"tools": {}}`, `serverInfo: {"name": "marvis", "version": env!("CARGO_PKG_VERSION")}`; `ping` → `{}`; `tools/list` → the registry mapping; `tools/call` → Task 2 (for now return method-not-found… no — implement the Task-2 stub `{"error": {"code": -32601}}` ONLY if tools/call is genuinely deferred; cleaner: implement the full dispatch match now with a `todo` arm that errors `-32601` and Task 2 fills it).
   - `tools/list` mapping: read `disabled` out of the locked config in one short block (rule 14 — drop the guard before any await), then `registry.specs(&disabled)` → `[{"name","description","inputSchema"}]` where inputSchema comes from the ToolSpec's parameters field (check the real field name in `llm/mod.rs` — verify at impl).
   - Malformed JSON line → JSON-RPC parse error (-32700) with id null, keep the connection alive.
3. **The listener** — `pub(crate) async fn serve(path: PathBuf, registry: Arc<ToolRegistry>, config: Arc<Mutex<Config>>)`: bind `tokio::net::UnixListener`; stale socket handling: if bind fails with AddrInUse, remove the file and retry once, then log and give up (feature disabled, app unaffected). Accept loop spawns `handle_connection` per connection.
4. Parent dir: create `~/.marvis` if missing with 0700 perms (unix perms via `std::os::unix::fs::PermissionsExt` — the app is macOS-first; Windows is out of scope for the socket, guard with `#[cfg(unix)]` and make the whole module unix-only).

- [ ] **Step 3: Run tests + commit**

`cargo test mcpserver` green, then full `cargo test` green. Commit:
`mcpserver: unix-socket mcp server core — handshake, tools/list mirroring the registry seam`

---

### Task 2: tools/call execution — grant fast path, image mapping, honest errors

**Files:**

- Modify: `apps/native/src-tauri/src/tools/mcpserver.rs`
- Modify: `apps/native/src-tauri/src/ask/tools.rs` (visibility only)

**Interfaces:**

- Consumes: `ToolRegistry::execute`; `[tools].disabled`/`[tools].allowed` from config.
- Produces: `tools/call` fully working for granted tools. Task 3 adds the card path for ungranted ones.

- [ ] **Step 1: Failing tests**

```rust
#[tokio::test]
async fn tools_call_granted_executes_and_returns_text_content() {
    // clipboard_write granted in test config → result.content[0].type == "text"
    // and isError absent/false.
}

#[tokio::test]
async fn tools_call_ungranted_rejected_with_approval_context_message() {
    // no grant, no session routing yet (Task 3) → isError:true, message
    // names the approval requirement.
}

#[tokio::test]
async fn tools_call_unknown_tool_is_error_result_not_transport_error() {
    // isError:true content, NOT a jsonrpc error object — the CLI's model
    // reads tool errors as tool results.
}

#[tokio::test]
async fn tools_call_disabled_tool_rejected_even_when_granted() {
    // disabled beats allowed — same precedence as the native gate.
}

#[tokio::test]
async fn screen_capture_result_maps_jpeg_to_image_content() {
    // needs a registry whose shot seam returns a fixture frame — check
    // how ask/tests.rs stubs ToolContext.shot and mirror it; assert the
    // image part shape {type:"image", data, mimeType:"image/jpeg"}.
}
```

- [ ] **Step 2: Implement**

In the dispatch, `tools/call`:
1. Validate params: `name` string present, `arguments` object or absent (default `{}`).
2. Read config once (short guard): disabled? → isError "disabled". granted? → execute. Neither → the Task-2 rejection (Task 3 replaces with the card path): isError with the approval-context message from the spec.
3. Execute via `registry.execute(name, args, &ctx)`. The `ToolContext` needs construction — mirror what the pipeline builds (app handle + `shot_fullscreen`); thread it into the server at startup wiring (it is `Clone`).
4. Map `ToolOutput`: text part first; `image_jpeg` → second part `{type:"image", data: base64, mimeType:"image/jpeg"}`. **base64 encoding** — check `Cargo.toml` for an existing base64 dependency first (the app processes images somewhere — `rg base64 Cargo.toml`); if absent use `base64` crate at a version ≥7 days old, added via `cargo add`.
5. Error → `isError: true`, single text part with the message.

Visibility in `ask/tools.rs`: nothing needed yet — Task 2 talks to the registry directly, NOT resolve_call (the gate's card machinery lands in Task 3). The disabled/grant config checks are trivially reimplemented inline here (3 lines each) — do NOT refactor the gate in this task.

- [ ] **Step 3: Verify + commit** — `cargo test` green. Commit:
`mcpserver: tools/call execution — grant fast path, mcp image content, isError honesty`

---

### Task 3: Session routing + approval cards for CLI-originated calls

**Files:**

- Modify: `apps/native/src-tauri/src/tools/mcpserver.rs`
- Modify: `apps/native/src-tauri/src/ask/tools.rs`
- Modify: `apps/native/src-tauri/src/ask/stream.rs`
- Modify: `apps/native/src-tauri/src/state.rs`

**Interfaces:**

- Consumes: Task 2's call path.
- Produces: `McpSessions` registry type; ungranted calls route through the real approval gate.

This is the intricate task. Design before writing test code — the implementer must first read `ask/stream.rs` around the `stream_once`/`stream_with_tools` fork (line ~137) and `ToolRunConfig` construction, then implement:

- [ ] **Step 1: The session registry type**

```rust
/// In `state.rs` (or `tools/mcpserver.rs` — decide by import weight):
/// token → everything resolve_call needs. Written when a CLI-provider
/// ask run starts, removed when it ends (RAII guard in the stream task).
pub(crate) struct McpAskContext {
    pub session_id: i64,
    pub run: i64,
    pub emit: std::sync::Arc<dyn Fn(&str, serde_json::Value) + Send + Sync>,
    pub cancel: tokio_util::sync::CancellationToken,
}
pub(crate) type McpSessions =
    std::sync::Arc<parking_lot::Mutex<std::collections::HashMap<String, McpAskContext>>>;
```

Verify the real types of session/run ids and the Cancel type at impl — mirror exactly what `ToolRunConfig` already carries. `McpAskContext` does NOT duplicate registry/config/pending — those live on `AppState` already and the server holds them from startup.

- [ ] **Step 2: Generalize the gate**

In `ask/tools.rs`: make `resolve_call` and `execute_call` `pub(crate)`. Their existing signature takes `&ToolRunConfig` — the MCP path constructs an equivalent `ToolRunConfig` from `McpAskContext` + shared state. Check `ToolRunConfig`'s real fields at impl; if construction requires pipeline-only internals, extract the minimal shared subset into a struct both paths build — smallest possible refactor, no behavior change to the native loop. Existing tests in ask/tests.rs must pass unmodified.

- [ ] **Step 3: Wire registration in `stream.rs`**

At the CLI-provider ask path: when the provider `is_cli()`, mint a random token (`uuid` — check Cargo.toml for an existing uuid dep first; else use timestamp+random suffix from `rand` or whatever exists — verify what's already vendored), insert `McpAskContext` into the sessions map BEFORE spawning the CLI, remove it when the run ends (implement as a drop guard so cancel/error paths clean up too). The token must reach provider construction — see Task 5's interface; plumb it through whichever construction seam the pipeline actually uses (verify: providers are built in `commands/providers.rs` candidate resolution — the token plumbing may need a per-run override path; implement the minimal channel, e.g. an `Arc<Mutex<Option<String>>>` the pipeline sets before the chain resolves, or thread it through ChainOpts — read the real flow first).

- [ ] **Step 4: The card path in mcpserver**

Replace Task 2's rejection: ungranted call → look up the connection's session token in the map:
- Found → build the gate inputs and `resolve_call` with the stored emit/cancel — the card lands in that exact Ask conversation. Deny/cancel/drop → isError denial (existing gate behavior).
- Not found → spec policy: if exactly one entry is in the map, route there (the call had to come from the only in-flight CLI ask). If zero entries → isError approval-context rejection. If multiple → front-most is unknowable: reject with a message naming the ambiguity. (Simple, conservative, honest.)
- Still: disabled beats everything; granted executes with no lookup at all.

- [ ] **Step 5: Tests + verify + commit**

Tests: registration insertion/removal lifecycle; card emission through a captured emit closure; deny path; single-entry fallback routing; zero-entry rejection. Full `cargo test` green. Commit:
`mcpserver: session-routed approval cards — cli-origin calls pass the native gate`

---

### Task 4: The shim binary + staging

**Files:**

- Create: `apps/native/src-tauri/src/bin/marvis_mcp_shim.rs`
- Modify: `apps/native/src-tauri/scripts/build-marvis.sh` (or wherever staging lives — verify)
- Test: integration test in the shim or `tests/`

**Interfaces:**

- Consumes: `~/.marvis/mcp.sock` served by Task 1.
- Produces: an executable CLIs can spawn as a stdio MCP server. Task 5 references its resolved path.

- [ ] **Step 1: Implement the shim**

```rust
//! marvis-mcp-shim — stdio↔unix-socket byte pipe. CLIs spawn this as
//! their MCP server; the real server is the running Marvis app.
//! `--session <token>` writes one preamble line before piping.
```

Behavior (implement exactly):
1. Parse `--session <token>` (manual argv parse — no clap dependency for a 60-line shim).
2. Connect `tokio::net::UnixStream` to `~/.marvis/mcp.sock` (resolve `~` via `$HOME` — no dirs crate unless already vendored; check).
3. Failure → eprintln exactly: `marvis-mcp-shim: cannot connect to Marvis (is Marvis running?)` + exit 1.
4. If session given: write `{"marvis_session":"<token>"}\n` first.
<!-- coderabbit-ai-generated:v1 -->

<!-- coderabbit-ai-generated-section:v1:b1f5d60550b9fd915a241f78492577a038578800ea74062aef0338fba1cc9488 -->

5. Race the stdin→socket and socket→stdout copies with `tokio::select!`. On the first EOF, drop the pending copy and both socket halves, then exit 0 without waiting for the other direction. Exit the shim process explicitly after cleanup so an outstanding Tokio stdin read cannot keep runtime shutdown waiting. If a copy fails first, report the error on stderr and exit 1.

<!-- /coderabbit-ai-generated:v1 -->
6. No logging to stdout EVER (it is the protocol pipe); diagnostics to stderr only.

- [ ] **Step 2: Integration test**

In `src-tauri/tests/` or the shim's cfg(test) — spawn a fixture unix listener that records the first line, spawn the real shim binary (`env!("CARGO_BIN_EXE_marvis_mcp_shim")` — cargo provides this for bin targets), pipe a frame in, assert: preamble arrived stripped-correct, bytes round-trip, clean exit.

- [ ] **Step 3: Staging**

Read `scripts/build-marvis.sh` — extend to copy `target/debug/marvis_mcp_shim` (or release) beside the executable, mirroring the whisper-cli staging pattern. Verify: after `bun run build:dev`, the shim sits where the app resolves it. Add the shim's runtime path resolution helper where the app needs it in Task 5 — `std::env::current_exe()` sibling, same as `bundled_whisper` (find that function and mirror it).

- [ ] **Step 4: Verify + commit** — `cargo test` green; manual smoke: run the shim against a `nc -U` listener. Commit:
`mcpserver: the shim — stdio/unix-socket byte pipe, staged beside the executable`

---

### Task 5: CLI injection — codex + claude argv, devin registration

**Files:**

- Modify: `apps/native/src-tauri/src/llm/agents.rs`
- Modify: `apps/native/src-tauri/src/commands/providers.rs`

**Interfaces:**

- Consumes: shim path resolution (Task 4), session token channel (Task 3).
- Produces: codex/claude invocations carry MCP config; devin self-registers on first use.

- [ ] **Step 1: Empirical verification FIRST (before writing injection code)**

Against the user's installed binaries — record exact outputs in the task report:
```bash
# codex: does the dotted-key override parse? (offline smoke — expect the server to appear in codex's startup diagnostics or fail visibly)
codex exec --skip-git-repo-check -c mcp_servers.marvis.command="/bin/cat" -c 'mcp_servers.marvis.args=["--session","t"]' "say hi" 2>&1 | head -20
# claude: inline JSON accepted?
claude --help 2>&1 | grep -A3 'mcp-config'
```
Adjust the exact injection shape to what the binaries actually accept. If codex's `-c` dotted keys reject nested arrays, fall back to a temp config file pattern and record why.

- [ ] **Step 2: `agents.rs` injection**

`AgentProvider` gains `mcp_bridge: Option<McpBridge>` where `McpBridge { shim_path: PathBuf, session_token: String }` — construction extended in `make_agent_provider` (optional param, None in tests). In `argv()`:
- codex: extend the `-c` series with the two overrides (command path as a TOML-quoted string; args as a TOML array).
- claude: `--mcp-config` with the inline JSON object from the spec.
- devin/gemini/opencode/pi: no argv change (devin is Task-3-of-this-task below; the rest out of scope).
Watch quoting: paths with spaces (`/Applications/Open Design…` precedent exists in this very codebase's user base) must survive — TOML-quote string values.

- [ ] **Step 3: devin persistent registration**

When a devin ask is constructed AND the shim exists: run `devin mcp list` (parse output); if `marvis` absent, run `devin mcp add marvis -- <shim-path>` — once per app run at most (cache the check in a OnceCell/AtomicBool). Failures: log and continue the ask without the bridge (degraded, not broken). Implement behind a small function in agents.rs or providers.rs — smallest reasonable seam, honest errors in logs.

- [ ] **Step 4: Tests + verify + commit**

Unit: argv shapes per CLI with injection present/absent; quoting correctness for paths with spaces. Full `cargo test` green. Commit:
`agents: inject the marvis mcp bridge into codex/claude argv; devin persistent registration`

---

### Task 6: Catalog copy + end-to-end verification

**Files:**

- Modify: `apps/native/src/components/prefs/ToolsTab.tsx`
- Modify: `apps/native/src/__tests__/components/prefs/ToolsTab.test.tsx` if it asserts the blurb text

- [ ] **Step 1: Copy update**

Extend the section blurb: after the MCP sentence, add that the same rows govern what agent CLIs (codex/claude/devin) may call through Marvis's local MCP bridge — same switches, same grants. Match the existing terse copy style; no new state, no new logic.

- [ ] **Step 2: End-to-end verification (manual, recorded in the report)**

1. `bun run build:dev` — app runs, shim staged.
2. `ls ~/.marvis/mcp.sock` exists while the app runs.
3. Real ask through codex: "what's on my screen" → approval card appears in the Ask conversation → approve → the answer describes the actual screen. Record the transcript.
4. Same through claude. Same through devin.
5. Toggle `screen_capture` off in Settings → the CLI ask no longer offers it (the model reports no such tool or fails the call).
6. "Always allow" grant → second capture asks no card.

- [ ] **Step 3: Full suite + commit**

`cargo test` + `bun test` + `bun run check-types` all green. Commit:
`prefs: tools catalog copy covers the cli mcp bridge; e2e verified`

---

## Self-Review Notes

- **Spec coverage:** socket server (T1), shim (T4), execution+images (T2), approval routing (T3), injection (T5), catalog copy + e2e (T6) — all spec sections map to exactly one task.
- **Sequencing dependencies:** T1→T2→T3 strictly ordered; T4 independent of T2/T3 (parallelizable); T5 needs T3's token channel + T4's shim; T6 last.
- **Riskiest integration:** the token plumbing through provider construction (T3 Step 3 / T5) — the pipeline resolves providers through candidate chains, and the seam may resist threading. If it does, the fallback is the sessions-map single-entry routing doing most of the work anyway; implementers must surface this early if hit, not improvise silently.
- **Known deferrals:** gemini/opencode/pi injection; Windows sockets; devin's static-token limitation per the spec.
