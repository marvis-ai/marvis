# CLI Agent Model Lists — Design

**Date:** 2026-11-28
**Status:** approved-in-conversation, spec pending review

## Problem

Settings → Providers → Agents: the model picker only lists models for devin
(`devin models list`) and opencode (`opencode models`). For claude-code, codex,
gemini-cli, and pi the backend returns an empty list, so the popover degrades
to a bare free-text input — users must know model ids by heart. Verified in the
running app: `model_list_available codex: fresh fetch -> 0 groups`.

Additionally, codex's hardcoded effort levels (`minimal/low/medium/high/xhigh`)
are factually wrong for the current CLI: `codex debug models` shows the real
levels are `low/medium/high/xhigh/max` — marvis offers an unsupported `minimal`
and omits `max`.

## Verified capability research (probed on this machine, 2026-11-28)

| CLI | Live source | Format |
| --- | --- | --- |
| codex | `codex debug models` | JSON: `{models: [{slug, display_name, description, default_reasoning_level, supported_reasoning_levels: [{effort, description}], visibility, supported_in_api, ...}]}` |
| pi | `pi --list-models` | whitespace-aligned table, header `provider model context max-out thinking images`, 413 rows, sorted by provider |
| gemini-cli | `gemini --list-models` | human format: unindented `id (Name)` lines followed by indented `Description:`/`Context limit:` metadata; includes the `auto` pseudo-model |
| claude-code | none — no probe exists in the CLI (verified: no subcommand, `claude models` starts a session) | n/a |

Pi additionally ships `--list-models <pattern>` filtering and its `--model`
flag accepts `provider/id` patterns — the emitted picker value format is pinned
below. Codex's catalog is auth-dependent (entries carry
`available_access_programs`); whatever the binary reports is by definition what
this user's install can use — strictly better than an API-key listing.

## Design

Extend `fetch_model_list` (`src-tauri/src/commands/providers.rs`) with four new
arms, following the existing devin/opencode pattern: resolve the binary through
`resolve_binary` + the agent entry (path overrides honored), spawn, parse,
fall back on failure. Everything flows through the existing `ModelListsCache`
+ background refresh unchanged — the cache contract (`[]` on any failure,
non-empty lists cached) is untouched.

### codex — `codex debug models` (live, no fallback needed beyond static)

- Spawn `codex debug models` with the agent's workdir; parse stdout as JSON.
- Rows: entries mapped to their `slug`. Entries with `visibility: "hide"`
  are EXCLUDED — hidden rows are internal/reserve slugs not meant for
  interactive picking. `supported_in_api` is deliberately NOT a filter:
  a ChatGPT-authed CLI session can use rows the API cannot, and excluding a
  pickable row is worse than listing one that errors at ask time. The
  implementer spot-checks the filter against what the codex TUI's own model
  picker offers for the probing machine's auth state and notes the result in
  the task report.
- Flat single group (one unlabeled group — no meaningful families in a
  5-row catalog).
- Fallback when the probe fails/empty: curated static list (verified current
  at implementation: the `gpt-5.x`/`gpt-6` codex slugs).
- **Effort correction:** codex's `effortOptions` in the webview catalog change
  to `low/medium/high/xhigh/max` (drop `minimal`, add `max`) — the verified
  levels of the current CLI. Sourcing efforts dynamically per-model is
  explicitly OUT of scope (YAGNI: levels are uniform across the visible
  catalog in practice; a mismatch errors at ask time with the normal surface).
  Effort-level descriptions in the picker UI are likewise out of scope.
  Amended 2026-11-29 (user-approved): `ultra` is added to the static surface —
  the live catalog carries it on `gpt-5.6-terra` only, so the union is the
  pickable list and a non-terra pick errors at ask time with the normal
  surface, exactly the mismatch tradeoff this section already accepts.

### pi — `pi --list-models` (live)

- Spawn `pi --list-models`; parse the table: skip the header line; each data
  line splits into exactly 6 whitespace-separated tokens
  `provider model context max-out thinking images`; rows that don't split
  cleanly are skipped.
- Group by the `provider` column — one `ModelGroup` per provider, label = the
  provider id, preserving first-seen order (the output is already
  provider-sorted).
- Emitted model value: `<provider>/<model>` — the form pi's `--model` flag
  accepts. Implementer verifies against the real binary with a probe test
  (spawn `pi --print --model <value>` shape or pi's own validation); if pi
  rejects the combined form for rows whose model column already contains a
  slash, the emitted form is pinned to whatever the binary accepts — the
  parser tests must cover whichever form is chosen.
- Some model ids carry a `~` prefix (pi's alias/latest marker). Whether the
  picker emits them verbatim or rewrites/strips the prefix is pinned by the
  same binary-acceptance probe as the `provider/id` form above — implementer
  verifies what `pi --model` accepts and the parser tests cover the chosen
  behavior; rows pi cannot accept as written are dropped rather than emitted
  broken.
- Fallback: curated static list in `provider/id` form (small — one or two
  current flagship rows per major provider).
- pi's thinking levels stay the static seven (`off…max`) — already correct.

### gemini-cli — `gemini --list-models` (live)

- Spawn `gemini --list-models`; parse: unindented non-empty lines are model
  entries; the id is the first whitespace-delimited token (the parenthetical
  display name is dropped); indented lines are metadata and skipped.
  `auto` is included — it is a real selectable CLI feature.
- Flat single group.
- Fallback: curated static list (verified current at implementation).
- gemini-cli has no effort surface — nothing else changes.

### claude-code — API-key reuse + curated static (as approved in conversation)

- If the keystore holds an `anthropic` key: `GET https://api.anthropic.com/v1/models`
  with headers `x-api-key` and `anthropic-version: 2023-06-01`; response shape
  `{data: [{id, display_name, created_at, type}], has_more, first_id, last_id}`
  — paginate while `has_more` using `?after_id=<last_id>`. Rows: `id` of
  entries with `type: "model"`.
- The aliases `opus`/`sonnet`/`haiku`/`fable` (verified in `claude --help`)
  always lead as a first group labeled `aliases` — aliases are the durable
  picks and the API never returns them; dated ids follow in a second group
  labeled `models`.
- Fallback (no key, or fetch empty/failed): curated static — the same aliases
  group plus current dated ids verified at implementation time.
- The accepted mismatch caveat (user-approved): a live API listing reflects
  what the API key can use, which a claude.ai-subscription CLI session may
  not share — a bad pick errors at ask time with the normal surface.

### Webview changes — minimal

- `lib/providers.ts` catalog flags: codex, gemini-cli, and pi gain
  `liveModels: true` and the `live models` pill (they are genuinely
  binary-probed now). claude-code deliberately does NOT — its list is only
  conditionally live, and its `aliases` source hint stays truthful either way.
- No popover/row changes: the existing filter+listbox UI renders whenever
  groups come back; the free-text-only appearance was purely a consequence of
  empty groups. The filter input remains the escape hatch for unlisted ids.

### Error handling

Every arm honors the established contract: spawn failure, non-zero exit,
parse failure, or empty result → fall back to the curated static list where
one is defined (codex/pi/gemini/claude all define one), and if even that is
empty, `[]` — the popover degrades to today's free-text input. No error is
surfaced in the UI for listing failures, matching the existing
"every-failure-is-[]" contract; fetch outcomes are logged like today.

## Testing

- Rust unit tests with captured real fixtures (fixture outputs recorded from
  the probed binaries during research): the pi table parser (clean rows,
  `~`-prefixed ids, malformed lines skipped), the gemini parser (id extraction,
  `auto` included, metadata skipped), the codex JSON parser (`visibility:hide`
  excluded, `supported_in_api:false` excluded), the anthropic paginator
  (multi-page accumulation, `type` filtering).
- Fallback tests: probe failure yields the static list for each arm.
- `cargo test` per project rules; the `lib.rs` command-contract test module
  stays green (no command surface changes — `model_list_available` is
  unchanged on the wire).
- Webview: `providers.ts` catalog assertions for the three new `liveModels`
  flags/pills; existing popover tests already cover grouped rendering.
- Manual verification: real binaries on this machine — each of the four
  pickers shows its list in the running app.

## Out of scope

- Per-model dynamic effort levels (codex catalog carries them; the static
  corrected list is sufficient)
- Effort-level descriptions in the picker UI
- pi thinking-capability surfacing (the data exists in the table; YAGNI)
- Any change to how models/efforts are passed at spawn time (argv templates
  untouched)
