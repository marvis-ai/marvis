# MCP Import Fidelity & Per-Server Disable — Design

Date: 2026-12-04
Scope: `apps/native` — Rust core (`config/prefs.rs`, `tools/mcp.rs`,
`commands/tools.rs`), webview (`lib/mcp-json.ts`, `lib/commands.ts`,
`components/prefs/McpSection.tsx`), tests on both sides.

## Context

The JSON editor shipped 2026-12-03 accepts only stdio-shaped entries and
rejects a bulk paste at the first non-conforming one. Real-world configs
(e.g. the user's own Devin `mcp_config.json`, 17 entries) fail on three
counts:

1. **Remote entries** (`serverUrl`/`url`/`transport`) — rejected outright,
   because Marvis's MCP runtime is stdio-only. Yet the industry-standard
   bridge (`npx mcp-remote`) makes them runnable today; the user's own
   config already uses it for `mcp-server-neon`.
2. **Fail-fast parsing** — the first bad entry kills the whole paste;
   nothing imports.
3. **`disabled`/`enabled` keys dropped** — Marvis has no per-server
   enable/disable concept, so disabled servers would import as live.

Decision made during brainstorming: implement full per-server `disabled`
support end-to-end (chosen over skip-on-import and import-as-active),
plus auto-bridging remote entries, error collection, and name
normalization.

## Goals

- A realistic agent-CLI config paste imports in one shot: stdio entries
  as-is, remote entries auto-bridged, disabled states preserved.
- Users can toggle any server off without deleting its row: no spawn,
  no tool advertising, grants and cached specs survive.
- Paste ergonomics: all entry errors surface in one save attempt, and
  names normalize into the `[a-z0-9-]` namespace leniently.

## Non-goals

- Native HTTP/SSE transport in the Rust core — bridging through
  `mcp-remote` is the interim; a future spec can replace it.
- OAuth flows — `headers` are plaintext in `config.toml`, same threat
  model as `env` (documented, never logged).
- Per-tool enable/disable — the granularity stays per-server.
- Changing spawn semantics — servers still spawn lazily on first use;
  edits apply on the next Ask or Reload.

## Architecture

### Rust: `disabled` rows + lifecycle

`McpServerPref` gains `disabled: bool` with
`#[serde(default, skip_serializing_if = "is_false")]` (the existing
helper) — absent/false means live, so existing configs are unchanged on
the wire. TS mirrors as `disabled?: boolean`.

**Lifecycle:** `McpService::ensure_all` filters disabled rows out of the
reconcile set before anything else. That reuses the existing removal
machinery verbatim — a disabled server's slot is tombstoned and any live
child killed, exactly as if the row had left the config; re-enabling
respawns lazily on the next reconcile. No new state machine.

**Status:** `McpService::status` reports `state: "disabled"` for
disabled rows regardless of slot contents — the state vocabulary becomes
`alive | dead | not_spawned | disabled`. Disabled rows report no cached
tools in the payload (the slot is tombstoned in practice).

**Validation cap:** `validate_mcp_servers` raises the count cap 16 →
32. Disabled rows never spawn, so the cap remains write-time hygiene
against crafted invokes, not a real budget. Name/charset/length rules
unchanged.

### Webview: JSON parser upgrades (`lib/mcp-json.ts`)

Parse direction — applied per entry:

1. **Remote auto-bridge.** An entry whose `command` is absent/invalid
   AND carries `url`/`serverUrl`/`server_url` (string) or
   `type`/`transport` of `http`/`sse` converts to the bridge row:
   `command: "npx"`, `args: ["-y", "mcp-remote", <url>]`. A `headers`
   object appends, per key, two args: `"--header"`, `"<key>: <value>"`
   (single-arg form — Marvis spawns children directly without shell
   arg-splitting, so the Windows arg-mangling caveat in mcp-remote's
   docs does not apply). A missing/empty url is a parse error naming
   the entry. An entry with BOTH valid `command` and a url keeps its
   command — stdio wins, url is an ignored unknown key.
2. **`disabled`/`enabled` keys.** `disabled: true` marks the row;
   otherwise `enabled: false` marks it (Devin/Cursor use both shapes).
   Non-boolean values are ignored. Everything else unknown stays
   ignored.
3. **Name normalization.** Keys normalize before validation:
   lowercase, runs of characters outside `[a-z0-9-]` collapse to a
   single `-`, leading/trailing `-` trimmed (`MiniMax` → `minimax`).
   Empty-after-normalization and post-normalization duplicate names are
   errors naming the original key.
4. **Error collection.** Parsing no longer returns at the first bad
   entry: valid entries accumulate, errors accumulate, and the result
   carries either the full rows (zero errors) or ALL errors joined —
   one save attempt surfaces every problem at once.

Serialize direction:

- Rows emit `"disabled": true` when set — round-trip fidelity with
  Devin/Cursor-format configs. Bridged entries serialize in their
  stored (bridged) form: the bridge IS the row; there is no hidden
  original.

The remote-server explanatory error message added 2026-12-04 becomes
unreachable for bridgeable shapes and shrinks to genuinely broken
entries (e.g. `transport: "http"` with no url anywhere).

### Webview: UI (`McpSection.tsx`)

- Each server row gains a small enable/disable switch reusing the
  Providers-tab switch pattern; flipping it writes the whole list with
  that row's `disabled` inverted, through the existing serialized write
  chain. The switch is disabled while any write is in flight (the
  `pendingWrites` gate already exists).
- The state line reads `disabled` for disabled rows — before the
  not-started/dead/tools vocabulary.
- **Form editor fidelity bug fixed:** `draftFor`/`parseDraft` currently
  rebuild rows as `{name, command, args, env}` — editing any row would
  silently drop its `disabled` flag. The draft carries `disabled`
  through (hidden, not a form field — the row toggle is the control).
- JSON mode is unchanged mechanically; the text simply round-trips
  `disabled` now.

## Error handling summary

| Case | Behavior |
| --- | --- |
| Remote entry, valid url | Auto-bridged; no error |
| `type`/`transport` remote, no url key | Parse error naming the entry |
| `headers` non-object or non-string values | Parse error naming the entry |
| Multiple bad entries | All errors listed in one save error |
| Name normalizes to empty / collides | Parse error naming the original key(s) |
| Toggling a server off | Next Ask/Reload kills the child; grants and cache survive |
| Toggling back on | Lazily respawns on next use — same as any not-spawned server |

## Testing

**Rust** (`cargo test`, `src-tauri`):

- `disabled` round-trips config write/read; omitted when false on the
  wire.
- Cap: 17 rows accepted, 33 rejected.
- `ensure_all` with a disabled row: no spawn; a previously-alive server
  that becomes disabled is killed (reconcile-through-removal).
- `status` reports `state: "disabled"` for disabled rows.

**Webview parser** (`src/__tests__/lib/mcp-json.test.ts`):

- url/serverUrl/server_url/transport entries bridge to the exact
  mcp-remote args; headers append `--header` pairs in order.
- command+url keeps command; `type: "http"` without url errors.
- `disabled: true` / `enabled: false` / both absent map correctly;
  serialization emits `disabled` only when true.
- Name normalization cases; collision and empty-name errors.
- Multi-entry paste with several bad entries: error names all of them;
  the user's real-world 17-entry shape (with secrets stripped) parses
  to the expected rows.

**Webview UI** (`src/__tests__/components/prefs/McpSection.test.tsx`):

- Toggle flips the row's `disabled` in the write payload.
- Disabled rows render the `disabled` state line.
- Editing a row in the form preserves its `disabled` flag end-to-end.
- JSON mode round-trips `disabled` (serialize shows it, parse reads it).

## Documentation

`AGENTS.md` and the README mention MCP where relevant — update only if
they claim stdio-only or no-disable (check at implementation time; no
doc machinery otherwise).
