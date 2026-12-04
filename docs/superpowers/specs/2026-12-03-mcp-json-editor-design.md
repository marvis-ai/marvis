# MCP JSON Editor — Design

Date: 2026-12-03
Scope: `apps/native` webview only — `src/components/prefs/McpSection.tsx`
and its tests. No Rust changes, no command/event contract changes.

## Context

Marvis configures MCP servers through Settings → Tools → MCP servers: a
per-server form with separate fields for name, command, args (one per
line), and env (`KEY=VALUE` per line). Rows persist as `[[mcp.servers]]`
in `~/.marvis/config.toml` through whole-list `configSet('mcp.servers',
rows)` writes, validated server-side by `validate_mcp_servers`.

Two friction points surfaced in user feedback:

1. **The form is unfamiliar** — users don't know how to decompose a
   server launch line into command/args/env fields.
2. **Providers publish JSON, not TOML and not forms** — every MCP
   server README shows the Claude Desktop / Cursor style snippet:

   ```json
   {
     "mcpServers": {
       "filesystem": {
         "command": "npx",
         "args": ["-y", "@modelcontextprotocol/server-filesystem", "/path"]
       }
     }
   }
   ```

   There is currently no way to paste that snippet into Marvis — users
   must manually transcribe it into form fields.

Decision made during brainstorming: **JSON editor pane in the GUI** —
Settings shows the whole server list as editable JSON alongside the
form. Storage stays in `config.toml`; no separate `mcp.json` file on
disk. Rejected alternatives: paste-JSON import into the form only
(doesn't allow bulk editing) and a real `mcp.json` file (a second
storage system, migration logic, and a larger refactor for marginal
gain over the editor pane).

## Goals

- Let a user paste a provider's `mcpServers` snippet verbatim and have
  it become working server rows after one save.
- Let power users bulk-edit the whole server list as JSON.
- Keep the form as the simple path — JSON mode is additive, not a
  replacement.
- Reuse the existing write path end-to-end: same `configSet` key, same
  server-side validation, same serialized write chain.

## Non-goals

- A separate `mcp.json` file on disk or any change to how/where rows
  persist.
- Paste-JSON inside the per-server form — JSON mode covers paste
  workflows.
- Syntax highlighting, schema validation as-you-type, or line numbers —
  a plain textarea, consistent with the existing args/env editors.
- Remote/HTTP MCP server config keys (`url`, `type: "http"`) — stdio
  only, as today; unknown keys are ignored on parse, not interpreted.
- Any Rust or IPC contract change.
- Write-path lifecycle hardening across settings-tab remounts. The
  section's write chain is component-instance state; a write started
  before a tab switch settles invisibly to a remounted instance (a
  pre-existing shape the form editor shares). Accepted as a documented
  residual during implementation review (2026-12-03) — the race needs
  sub-10ms interleavings or an already-broken invoke bridge; a future
  hardening pass can thread the write chain through module-level state
  for both modes.

## Architecture

All changes live in `McpSection.tsx` (plus a small pure parsing module).
No new Tauri commands: the write goes through the existing
`configSet('mcp.servers', rows)` whole-list replace, so server-side
`validate_mcp_servers` remains the authoritative validation.

### UI structure

The MCP servers section header gains a **Form / JSON** segmented toggle
beside the existing Reload button.

- **Form mode** — exactly what exists today: server rows, Edit/Remove,
  the Add-server editor. Unchanged.
- **JSON mode** — rows and forms are replaced by one full-width
  monospace `<textarea>` (~14 rows, same `INPUT` styling as the
  args/env textareas) containing the serialized list, with Cancel /
  Save buttons below it.

Entering JSON mode serializes the confirmed list into the textarea in
canonical form (below). Cancel discards the draft and returns to Form
mode. Save parses, converts, and writes; on success the section returns
to Form mode showing the confirmed result.

While a JSON draft is being edited, `EV_CONFIG_CHANGED` refreshes must
not clobber the textarea — the draft is independent state, the same
isolation the form's `editing` draft already has. The toggle is
disabled while a form-mode edit is open (and vice versa), so there is
never more than one unsaved draft.

### JSON format

The canonical serialized form is exactly what providers publish, so a
snippet paste is verbatim-compatible:

```json
{
  "mcpServers": {
    "fs": {
      "command": "npx",
      "args": ["-y", "@modelcontextprotocol/server-filesystem", "/Users/you/dir"],
      "env": { "SOME_KEY": "value" }
    },
    "fetch": {
      "command": "uvx",
      "args": ["mcp-server-fetch"]
    }
  }
}
```

Serialization rules (write direction, entering JSON mode):

- Always emit the `{"mcpServers": {...}}` wrapper, 2-space indent.
- Server name is the object key (not a `name` field inside).
- `args` omitted when empty, `env` omitted when empty.
- An empty list serializes as `{ "mcpServers": {} }` with a comment-free
  placeholder example in the textarea's `placeholder` attribute.

Parsing rules (read direction, on Save) — lenient in the user's favor:

1. Parse JSON; on failure report `Invalid JSON: <parse error>` and
   write nothing.
2. If the top-level object has an `mcpServers` key, unwrap it;
   otherwise treat the top-level object itself as the server map.
   (Providers sometimes document only the inner fragment.)
3. Each entry must be an object with a non-empty string `command`;
   `args` optional array of strings; `env` optional object of
   string→string. Unknown keys (`type`, `description`, …) are ignored.
   Shape violations produce a plain-language error naming the server
   key, e.g. `"fs": "args" must be an array of strings`.
4. The map converts to the rows array `{name, command, args, env}[]` —
   insertion order of the JSON object — and is handed to the existing
   `write((current) => rows)` whole-list chain. Server-side validation
   (name charset, count caps) stays authoritative; its rejection
   surfaces in the same save-error line the form uses.
5. `{ "mcpServers": {} }` is valid and clears the list — a power-user
   editor honors the user's intent.

The parser is a pure exported function in a new `src/lib/mcp-json.ts`
(`serializeMcpServers(rows) → string`, `parseMcpServersJson(text) →
{rows?, error?}`) so it is unit-testable without rendering the section.

### State management

JSON mode adds two pieces of state to `McpSection`: the mode
(`'form' | 'json'`) and the textarea draft string. Everything else
reuses what exists: the `confirmed` ref, the serialized `writes` chain,
the `EV_CONFIG_CHANGED` refresh. After a successful save,
`confirmed.current` already updates through the existing `write`
helper; the mode flips back to `'form'`.

## Error handling summary

| Failure | Behavior |
| --- | --- |
| Malformed JSON | `Invalid JSON: …` under the textarea, no write |
| Wrong shape per entry | Plain-language error naming the server key, no write |
| Server-side rejection (bad name, >16 servers, …) | Same save-error line as form mode, no mode exit |
| `{}` / empty server map | Valid — clears the list |
| Config-changed event mid-edit | Refresh of read-only state only; draft untouched |

## Testing

`src/lib/mcp-json.ts` gets pure unit tests in
`src/__tests__/lib/mcp-json.test.ts`:

- Round-trip: rows → serialize → parse yields the same rows.
- Provider snippet verbatim paste (wrapped form) parses to correct rows.
- Bare server map (no `mcpServers` wrapper) parses identically.
- Unknown keys ignored; missing `args`/`env` default to empty.
- Malformed JSON, non-string `command`, non-array `args`, non-object
  `env` each produce the expected error and no rows.
- Empty object yields an empty rows array.

`src/__tests__/components/prefs/McpSection.test.tsx` extends the
existing suite:

- Toggle switches modes; JSON mode shows the serialized confirmed list.
- Editing JSON + Save calls `configSet('mcp.servers', …)` with the
  parsed rows.
- Provider-snippet paste end-to-end produces the correct write payload.
- Parse error → error shown, `configSet` never called.
- Server-side rejection → error shown, stays in JSON mode with draft
  intact.
- Cancel discards the draft and returns to Form mode unchanged.
- `EV_CONFIG_CHANGED` while editing does not clobber the textarea.
- Toggle disabled while a form-mode edit is open.

Run with `bun test` per project convention. Rust verification
(`cargo test`) is unaffected — no Rust changes.
