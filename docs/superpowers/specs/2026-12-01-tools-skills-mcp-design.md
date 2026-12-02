# Tools, Skills & MCP — Design

Date: 2026-12-01  
Scope: `apps/native` — Rust core (`llm`, `ask`, new `tools`/`mcp` modules),
`config.toml`, Tauri command/event contract, and the bar + Settings webview.

## Context

Marvis's Ask pipeline streams a single completion per send: `send_chain`
walks a failover chain of `ProviderCandidate`s, each answered by
`Provider::stream_chat` over plain text messages (`ChatMessage` = role +
text/image parts). The roadmap's Phase 3 — "Let Ask act, not just
answer" — adds typed tool declarations, execution inside the Rust core,
an in-bar approval gate, an MCP client for stdio servers, and skill
bundles (prompt preset + tool allowlist).

Decisions made during brainstorming:

- **All of Phase 3 in one design** — tool framework, starter tools, MCP
  client, and preset-based skills.
- **All six HTTP providers** get tool calling (OpenAI, Anthropic, Gemini,
  OpenRouter, Ollama, Compatible). CLI-agent providers keep their own
  native tools and are excluded from this loop.
- **Approval per call**, with grants: *Allow once*, *Always allow*
  (persisted globally per tool, revocable in Settings), *Deny*.
- **MCP: stdio now**, behind a transport trait that leaves room for
  remote HTTP later. Servers configured via `config.toml` plus a Settings
  section.
- **Skills = presets with a tool allowlist** — arming a preset narrows
  the advertised tool set for that send.
- **Tools always available** — every Ask send advertises the enabled set.
- **Fixed cap** — 8 tool calls per run, then a final tool-less request.
- **Starter tools**: clipboard read/write, open URL, open app,
  insert text, notify, window list, on-demand screen capture.

## Goals

- Let the model call declared tools during Ask; execute them in the Rust
  core; feed results back until the model answers or the cap is hit.
- Gate every first-time tool call behind an in-bar approval card;
  "Always allow" persists a global per-tool grant in `config.toml`.
- Ship eight audited built-in tools covering the desktop-assistant core
  (clipboard, open, insert, notify, window list, screen capture).
- Speak MCP over stdio so any standard server's tools appear in the same
  registry, approval gate, and preset allowlists as built-ins.
- Let prompt presets carry a tool allowlist, graduating them toward
  shareable skill bundles.
- Keep the consent-first architecture: nothing acts silently, secrets
  never cross to the webview, tool output is treated as untrusted data.

## Non-goals

- Remote MCP transports (HTTP/SSE) — the trait seam exists; shipping is
  a later spec.
- Computer-use input synthesis beyond `insert_text` (no click, drag,
  scroll, or global hotkey tools).
- Filesystem and shell tools — deferred; they carry the largest risk
  surface and can arrive as MCP servers or a later built-in slice.
- Web search / web fetch built-ins.
- Tool use in Listen summaries, dictation, session titles, or memory
  extraction — Ask only.
- Tool calls inside CLI-agent providers (Claude Code, Codex, etc.) —
  they already have native tools.
- Persisting tool-call transcripts into `marvis.db` — tool exchanges are
  run-scoped plumbing, not chat history.
- Parallel tool-call execution — calls run sequentially.

## Architecture

Approach A (core-orchestrated loop): `llm` gains shared tool types and
each adapter translates to its wire format; a new `ask/tools` module owns
the agentic loop inside `send_chain`; a `tools` module owns the registry
and execution; `mcp` is a `ToolSource` behind the same registry.

### New modules (`src-tauri/src/`)

| Module | Responsibility |
| --- | --- |
| `tools/mod.rs` | Shared `ToolSpec`/`ToolCall`/`ToolResult` types (re-exported through `llm` where the message model needs them), `ToolRegistry` — the single catalog merging built-ins and MCP tools; `execute(name, args) -> Result<String, String>` |
| `tools/builtins/` | The starter tools, `#[cfg]`-gated per OS like `capture/`/`permissions/`: `clipboard_read`, `clipboard_write`, `open_url`, `open_app`, `notify`, `insert_text`, `window_list`, `screen_capture` |
| `tools/mcp.rs` | MCP client: `McpServer` config, `McpTransport` trait (stdio impl now), JSON-RPC `initialize` / `notifications/initialized` / `tools/list` / `tools/call` over child stdin/stdout |
| `ask/tools.rs` | The agentic loop wrapping `stream_once`: collect calls → approval → execute → append → recall, capped at 8 |

### `llm` changes

- `ContentPart` gains `ToolCall(ToolCall)` and `ToolResult(ToolResult)`
  variants. Assistant messages carry `ToolCall` parts; tool output
  returns as `ToolResult` parts in tool-role messages. Each adapter maps
  these to its native shape:
  - **OpenAI** (Responses API): `function_call` / `function_call_output`
    items; `tools` array with `type: "function"`.
  - **Anthropic**: `tool_use` content blocks in assistant messages,
    `tool_result` blocks in user messages.
  - **Gemini**: `functionCall` / `functionResponse` parts +
    `functionDeclarations` in `tools`.
  - **Ollama**: `tools` array + `tool_calls` in messages (Ollama's
    OpenAI-compatible shape).
  - **Compatible**: whichever API mode is active (`compat.api_mode`) —
    Responses or legacy chat-completions tool format.
  - **OpenRouter** rides the OpenAI adapter path.
- `StreamReply` gains `tool_calls: Vec<ToolCall>` — a reply may carry
  text, calls, or both.
- `Provider::stream_chat` gains a `tools: &[ToolSpec]` parameter.
  Adapters that cannot honor tools (e.g. a text-only local model)
  ignore it — the model simply answers in text, today's behavior.
- CLI-agent providers (`ProviderKind::is_cli()`) are excluded from the
  tool loop entirely; `stream_chat` on the HTTP path is the only entry.

### Shared types (in `llm`, since `ChatMessage` needs them)

```rust
pub struct ToolSpec {
    pub name: String,               // "clipboard_write", "mcp:fs:read_file"
    pub description: String,
    pub parameters: serde_json::Value, // JSON Schema object
}

pub struct ToolCall {
    pub id: String,                 // provider-assigned call id
    pub name: String,
    pub arguments: serde_json::Value,
}

pub struct ToolResult {
    pub call_id: String,
    pub name: String,
    pub content: String,            // text fed back to the model
    pub is_error: bool,
    /// Set only by `screen_capture` — the loop converts it into an
    /// `ImageJpeg` content part on the tool message.
    pub image_jpeg: Option<Vec<u8>>,
}
```

## Data flow

### The agentic loop

Inside `send_chain`, `stream_candidate` gains a tool loop around
`stream_once`:

```
loop (calls_used < 8):
    stream_once(provider, msgs, tools) → reply { text?, tool_calls? }
    ├─ no calls → Done (existing persist + ask:done path)
    └─ calls → for EACH call, sequentially:
         0. Unknown or disabled tool name → `ToolResult{is_error}`
            immediately, no card (the model hallucinated or the tool
            was removed mid-run).
         1. Check preset allowlist ∩ enabled set — a call outside the
            armed preset's allowlist is denied without a card.
         2. Check [tools].allowed grant → skip card if granted.
         3. emit ask:tool{run, session_id, call_id, tool, summary}
            → await oneshot (resolved by ask_tool_respond, cancel, or stop)
         4. decision:
            allow_once → execute → ToolResult
            always    → persist grant → execute → ToolResult
            deny      → ToolResult{is_error, "user declined"}
         5. append assistant message (text + ToolCall parts), then
            ToolResult messages to msgs
    calls_used += n; on cap → final stream_once with tools = []
```

Properties:

- **Streaming text still flows** — preamble text alongside calls already
  reached the webview via `ask:chunk`; the persisted assistant row gets
  the assembled full text at `ask:done`.
- **Sequential approval** — one card at a time; parallel tool calls from
  the model queue and approve one-by-one.
- **Denial is data, not failure** — a denied or errored call feeds
  `is_error` back so the model can respond gracefully.
- **Cap enforcement** — at 8 calls the loop issues one final request
  with an empty tool list so the model must answer in text.
- **Preset narrowing** — an armed preset's `tools` list intersects the
  enabled set; absent/empty means all enabled tools.

### Approval flow

- `EV_ASK_TOOL = 'ask:tool'` → `{run, session_id, call_id, tool,
  summary}` where `summary` is a human-readable, truncated rendering of
  the arguments.
- `ask_tool_respond` command → `{run, call_id, decision}` with
  `decision ∈ {allow_once, always, deny}`.
- Resync rides the existing `ask_runs` snapshot: each run entry gains
  `pending_tools: [{call_id, tool, summary}]`, so a webview reload
  mid-approval re-renders the card from the same query every other
  live-tail resync already uses (the `*_status` pattern — an emit can
  land before the listener registers).
- Stop / new send / cancel resolves every pending oneshot as `deny`.
- `always` writes the tool name into `[tools] allowed` in `config.toml`
  (atomic save, same as other config writes) and takes effect
  immediately for subsequent sends. A failed grant write downgrades to
  `allow_once` for this run — never blocks execution.

### MCP lifecycle

- Servers spawn **lazily on first tool use** — a broken server can't
  slow app start. One child process per configured server, kept alive
  in `AppState` and reused across sends.
- On spawn: JSON-RPC `initialize` → `notifications/initialized` →
  `tools/list`; results cached in the registry as `mcp:<server>:<tool>`
  names. `tools/list` also refreshes on an explicit `mcp_reload` command.
- Child death → in-flight call returns an error `ToolResult`; the server
  is marked dead and respawns on the next send (single retry, no
  restart loop).
- MCP tools pass through the **same approval gate** as built-ins —
  third-party tool code is untrusted by definition.
- `mcp:<server>:<tool>` namespacing prevents collisions with built-ins
  and gives presets/MCP config a stable reference.

## Configuration (`config.toml`)

```toml
[tools]
allowed = ["clipboard_write", "open_url"]   # "Always allow" grants
disabled = ["insert_text"]                  # built-ins hidden from the model

[[mcp.servers]]
name = "filesystem"
command = "npx"
args = ["-y", "@modelcontextprotocol/server-filesystem", "/path"]
env = { LOG_LEVEL = "error" }                # optional

[[prompts.custom]]
# existing id/name/text fields +
tools = ["open_url", "mcp:filesystem:read_file"]
```

- `Config` gains `tools: ToolPrefs` (`allowed: Vec<String>`,
  `disabled: Vec<String>`) and `mcp: McpPrefs` (`servers:
  Vec<McpServer>`); `Preset` gains `tools: Vec<String>` — all
  `#[serde(default)]`, normalized like existing sections (unknown tool
  names in `allowed`/`disabled`/preset lists are dropped at load;
  `disabled` only accepts built-in names — MCP tools are disabled by
  removing their server).
- `config_set` validation: MCP server rows require a non-empty `name`
  (unique, `[a-z0-9-]`) and `command`; preset `tools` entries must match
  `^[a-z0-9_]+$` or `^mcp:[a-z0-9-]+:.+$`.

## Built-in tools

| Tool | Args | Notes |
| --- | --- | --- |
| `clipboard_read` | — | Returns clipboard text (empty → "clipboard is empty") |
| `clipboard_write` | `text` | Writes UTF-8 text to the clipboard |
| `open_url` | `url` | `https?://` only, opened via the existing `opener` plugin — no `file://`, no custom schemes |
| `open_app` | `name` | App display name or bundle id / `.desktop` id — macOS `open -a`, Windows ShellExecute, Linux `gio launch`/`xdg-open` fallback |
| `notify` | `title`, `body` | Native notification via `tauri-plugin-notification` (new dependency + capability) |
| `insert_text` | `text` | Types into the focused field — macOS `osascript`/CGEvent, Windows SendInput, Linux ydotool/AT-SPI; returns `is_error` where unsupported |
| `window_list` | — | Frontmost + open window titles per OS (macOS `CGWindowList`, Windows EnumWindows, Linux portal/`wmctrl`-free fallback) |
| `screen_capture` | — | Fresh full-frame JPEG via the existing capture pipeline, returned to the model as an image part on the next turn |

`screen_capture` is the one tool whose result isn't text — its
`ToolResult.image_jpeg` carries the frame and the loop appends an
`ImageJpeg` part to the tool message, so vision-capable models see it
and text-only models get the existing multimodal fallback path.

## Webview surface

- **Approval card** in the ask card: tool name, arg summary, and
  `Allow once / Always allow / Deny`. Pending state survives resync via
  `ask_runs`' `pending_tools` entries.
- **Settings → Tools**: built-in tool toggles (writes `[tools] disabled`
  or per-tool flags), MCP server list editor (add/remove/edit →
  `config.toml`), `allowed` grants list with revoke.
- **Preset editor**: tool multi-select populated from the live registry
  (built-ins + connected MCP tools).

## Error handling

| Failure | Behavior |
| --- | --- |
| Tool execution error (bad args, OS denial) | `ToolResult{is_error}` back to the model — run continues |
| MCP spawn/JSON-RPC failure | Error `ToolResult`; server marked dead until respawn |
| Provider ignores `tools` | Model answers text-only — today's behavior |
| Approval pending + stop/new send | Pending oneshots resolve `deny`; run ends normally |
| Webview reload mid-approval | `ask_runs` `pending_tools` resync re-renders the card |
| `always` grant write fails | Downgrades to `allow_once` for this run; `log::warn` |
| `insert_text` unsupported on OS | `is_error` "not supported on this platform" |

## Security & privacy

- **Untrusted tool output**: MCP results, window titles, and screen
  captures are data, not instructions — the system prompt gains a short
  directive saying so, and the approval gate remains the hard boundary.
- **`open_url` scheme allowlist**: `https?://` only.
- **Secrets**: MCP env vars live in `config.toml` (0644, same as other
  non-secret prefs — documented honestly like `keys.json`); nothing
  secret is emitted to the webview. Approval cards truncate long arg
  values.
- **`insert_text` is the highest-risk built-in** — it synthesizes input
  into whatever is focused. It always requires approval on first use
  and is included in the `allowed` grant system like every other tool;
  Settings can disable it independently.

## Testing

- **Rust** (`cargo test` in `src-tauri`):
  - Registry: built-in + MCP merge, namespacing, allowlist narrowing,
    grant checks.
  - Each built-in tool: arg validation, OS-error mapping (platform
    modules tested where feasible, `#[cfg(test)]` fakes elsewhere).
  - MCP: JSON-RPC framing, `initialize`/`tools/list`/`tools/call`
    against an in-process fake server (duplex streams, no real child
    needed for framing tests; one spawn test with a shell script).
  - Adapters: per-provider `request_body`/`parse_event` tool
    serialize/parse tests following the existing test pattern.
  - `send_chain`: scripted fake `Provider` emitting `tool_calls`,
    scripted approval decisions, cap enforcement, deny → `is_error`
    feedback, preset narrowing.
- **Webview** (`bun test` under `src/__tests__/`): approval card
  render + decision wiring, `pending_tools` resync, Settings tools
  section, preset tool picker.
- **Manual QA**: real MCP server round-trip, grant → revoke, deny →
  model fallback, `insert_text` per OS.

## Milestones (for the implementation plan)

1. `llm` tool types + `Provider::stream_chat` signature + adapter
   translations (all six HTTP providers). — *plan: ask-tools-core tasks 1–6*
2. `tools` registry + eight built-ins + `ask/tools` loop + approval
   events/commands + webview card + Settings → Tools tab + grants
   persistence. — *plan: ask-tools-core tasks 7–13*
3. MCP client + `[[mcp.servers]]` config + Settings section. — *follow-up plan*
4. Preset `tools` allowlist + preset-editor picker. — *follow-up plan*
5. Cross-cutting: grants persistence, resync, docs (README/ROADMAP
   status flips). — *folded into plan 2 (ask-tools-core tasks 7, 10, 13)*
