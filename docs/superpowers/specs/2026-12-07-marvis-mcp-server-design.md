# Marvis as a Local MCP Server for Agent CLIs — Design

Date: 2026-12-07
Scope: `apps/native` — Rust core (new `tools/mcpserver.rs`, `tools/mod.rs`,
`ask/tools.rs`, `llm/agents.rs`, `src/bin/marvis_mcp_shim.rs`, build
staging), webview (`components/prefs/ToolsTab.tsx` copy only), tests on
both sides.

## Context

Marvis's built-in tools (screen capture, clipboard, open-url, …) work only
in the native-API agent loop. Agent CLI providers (codex, claude, devin, …)
receive the conversation as a serialized prompt and run their own closed
agent loop — `AgentProvider::stream_chat` accepts the `ToolSpec` slice and
deliberately ignores it (`tool_calls: vec![]` in `llm/agents.rs`). The user
hit this in practice: a screen-capture request through the codex provider
produced "I can't see your screen, send me a screenshot" even though the
`screen_capture` switch was on.

All three target CLIs are themselves MCP clients. The bridge: Marvis
exposes its built-in tools as a local MCP server, and each CLI invocation
is pointed at it. Because tool execution can only happen inside the app
process (capture machinery, approval UI) while CLIs spawn MCP servers as
stdio child processes, the architecture is a shim + socket pair.

Decisions made during brainstorming: CLI scope is **codex + claude +
devin** for v1 (gemini/opencode/pi deferred); the Tools catalog rows
remain the single visibility surface — a disabled tool is advertised
nowhere, including the MCP socket.

## Goals

- Any supported CLI provider can call Marvis's built-in tools through
  standard MCP tool calls, with zero changes to how the user talks.
- Every CLI-originated call passes the **same approval gate** as the
  native loop — same `ask:tool` card in the same Ask conversation, same
  `[tools].allowed` grants, same "always allow" write-back.
- `screen_capture` returns real image content the CLI's model can see.
- No persistent mutation of codex/claude CLI configs — injection is
  per-invocation. Devin is the exception (persistent registration, its
  only supported surface).

## Non-Goals

- Gemini/opencode/pi injection — follow-up once their MCP config
  surfaces are verified.
- Exposing downstream `mcp:server:tool` tools (Marvis's own MCP clients)
  back through the server — CLIs can configure those servers themselves;
  chaining adds no capability.
- OAuth, remote transports, or serving anything beyond the local user.
- Registering Marvis in CLI configs the user runs outside Marvis's
  provider path (except devin's persistent registration, below).

## Architecture

```
codex/claude/devin ──spawns──> marvis-mcp-shim ──unix socket──> Marvis app
  (its MCP client)             (stdio MCP server)  (~/.marvis/mcp.sock)
                                                          │
                                            tools/list · tools/call
                                            → ToolRegistry → approval gate
                                            → execute → MCP result
```

### 1. The in-app MCP server (`tools/mcpserver.rs`, new)

- Listens on a unix domain socket at `~/.marvis/mcp.sock` (parent dir
  0700; socket file owned by the user). Starts with the app; the path is
  stable across restarts so shim invocations never need updating.
- Speaks standard MCP over newline-delimited JSON-RPC — the mirror of
  the client codec in `tools/mcp.rs`, shared framing helpers where they
  fit. Implements exactly: `initialize`, `notifications/initialized`
  (ignored), `tools/list`, `tools/call`, `ping`. Unknown methods error
  per JSON-RPC.
- `tools/list` returns `ToolRegistry::specs(disabled)` mapped to MCP
  shape (`name`/`description`/`inputSchema`) — the same seam the native
  loop advertises from, so Settings toggles apply identically. The
  disabled list is re-read per request so toggles take effect on the
  next CLI call without restarting anything.
- `tools/call` routes into the approval gate (§3) then
  `ToolRegistry::execute`. Results map to MCP content:
  - text → `{ "type": "text", "text": … }` (the existing 8000-char cap
    applies in `execute`)
  - `image_jpeg` present → an additional `{ "type": "image",
    "data": base64, "mimeType": "image/jpeg" }` part alongside a short
    text part describing the capture
  - errors → `isError: true` with the message, never a transport failure
- Concurrency: one task per connection; calls within a connection are
  handled in order of receipt (CLIs issue them serially in practice).

### 2. The shim (`src/bin/marvis_mcp_shim.rs`, new bin target)

- A second cargo binary in the same crate, staged beside the app
  executable by the existing build script (same distribution pattern as
  the whisper sidecar; dev builds resolve from `target/debug`).
- Behavior: connect to `~/.marvis/mcp.sock`; forward stdin→socket and
  socket→stdout byte-for-byte. NDJSON is line-oriented in both
  directions, so no re-framing is needed — strictly a byte pipe with a
  handshake preamble.
- `--session <token>` argv: on connect, writes one line
  `{"marvis_session":"<token>"}` **before** forwarding anything — the
  app uses it to route approvals (§3). Not part of the MCP stream;
  consumed and stripped by the server before protocol parsing.
- Marvis not running / socket missing → exit with a plain stderr
  message ("Marvis is not running — start Marvis to use its tools").
  The CLI surfaces that as the server's startup failure, which is the
  honest truth.

### 3. Approval routing — per-ask session token

The approval gate (`ask/tools.rs`) is conversation-scoped: cards emit
`ask:tool` into a specific Ask's stream and resolve through
`PendingApproval` oneshots. CLI-originated calls must land in the Ask
that spawned the CLI — concurrent asks must not cross.

- When the pipeline spawns a CLI with MCP injection, it mints a random
  session token and passes it as a shim argv (`--session`).
- The socket server keys each connection by its handshake token;
  `tools/call` on that connection runs through `resolve_call` (made
  crate-visible) with the emit/cancel context of the matching in-flight
  ask, exactly as if the CLI's model had emitted a native tool call.
- Unknown/missing token (a shim launched outside Marvis, e.g. the
  user's own devin usage) → the call still passes the gate, but the
  approval surfaces in the **front-most Ask window if one is active;
  otherwise the call is rejected** with a clear message ("needs Marvis
  approval context — invoke through a Marvis Ask"). Grants still apply:
  an always-allowed tool executes with no card anywhere. This is the
  conservative default — nothing executes silently without either a
  grant or a visible approval.

### 4. Per-CLI injection (`llm/agents.rs`)

The argv builder gains MCP wiring per CLI, active only for CLI-provider
asks (native providers untouched):

- **codex**: config overrides, same surface as the existing effort
  override —
  `-c mcp_servers.marvis.command="<shim>"`
  `-c 'mcp_servers.marvis.args=["--session","<token>"]'`
  (values are TOML fragments; verified empirically during implementation
  against the installed binary).
- **claude**: `--mcp-config` inline JSON —
  `{"mcpServers":{"marvis":{"command":"<shim>","args":["--session","<token>"]}}}`
  (the flag accepts JSON strings per its help text; verified at impl).
  No `--strict-mcp-config` — the user's own claude MCP servers keep
  working alongside.
- **devin**: persistent registration — devin CLI has no per-invocation
  MCP surface (verified: `devin mcp add` writes the user config). On
  the first devin-provider ask, if `devin mcp list` lacks `marvis`,
  Marvis runs `devin mcp add marvis -- <shim>` once. Additive and
  reversible (`devin mcp remove marvis`); the row then exists for devin
  usage outside Marvis too, where the shim errors honestly when Marvis
  is not running. Because the registration is static it cannot carry a
  per-ask session token, so **all devin-originated calls take the
  unknown-token path** (§3): granted tools execute anywhere; ungranted
  tools surface their approval card in the front-most active Ask
  window — which in practice is the devin ask itself — and are rejected
  when no Ask is active. Accepted limitation, revisited if it grates.

### 5. Tools catalog UI

Copy-only change in `ToolsTab.tsx`: the section blurb notes that the
same rows govern what agent CLIs (codex/claude/devin) can call through
Marvis's local MCP bridge — same switches, same grants. No new rows, no
new state.

## Data Shapes

Handshake preamble (shim → server, one line, stripped before MCP):

```json
{"marvis_session": "01J…"}
```

`tools/call` result for screen_capture (success):

```json
{
  "content": [
    { "type": "text", "text": "captured primary display 3024×1964" },
    { "type": "image", "data": "<base64 jpeg>", "mimeType": "image/jpeg" }
  ]
}
```

## Error Handling

- Socket missing/unconnectable in shim → stderr truth, nonzero exit.
- Server socket bind failure at app start (stale file) → remove stale
  socket once, retry once, then log and disable the feature for the
  session (native loop unaffected).
- Tool errors inside `execute` → MCP `isError` results; the transport
  stays up.
- Approval denied/cancelled → `isError` result carrying the denial, so
  the CLI's model can choose differently instead of hanging.

## Testing

- **Rust unit**: NDJSON server codec round-trip; initialize handshake;
  tools/list shape mapping incl. disabled filtering; call routing
  reaches `ToolRegistry::execute`; image results map to MCP image
  content; unknown-token rejection path.
- **Rust integration**: spawn the real shim against a fixture socket —
  bytes pipe both ways, preamble stripped, clean exit on socket loss.
- **Empirical CLI verification** (implementation-time, user has all
  three binaries): `codex exec` with the `-c` injection lists/calls
  marvis tools; claude `--mcp-config` inline JSON accepted; `devin mcp
  list` shows the registered row.
- **Webview**: copy change renders; no logic changes.

## Security Notes

- The socket is a same-user trust boundary: any local process running
  as the user can connect, but every ungranted call still requires a
  visible approval — nothing executes silently. Socket dir is 0700.
- The session token is unguessable per-ask randomness, but it is a
  routing key, not a credential — the approval gate is the security
  boundary, exactly as in the native loop.
- No secrets transit the shim; approval answers never leave the app
  except as yes/no execution outcomes.
