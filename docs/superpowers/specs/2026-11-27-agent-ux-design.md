# Agent providers UX — Agents tab, composer chip, effort, Pi — design

Status: draft · Date: 2026-11-27 · Branch: `feature/add_code_agents_to_marvis`

Follow-up to `2026-11-27-agent-providers-design.md` (implemented on this
branch). Five asks: group agents into their own Settings sub-tab with a
visible "who answers" marker, a composer chip showing + changing the active
provider/model, per-agent model selection with an **effort** row, a Rescan
button for agent detection, and a sixth agent — **Pi**.

## Non-goals (this slice)

- Effort for API providers — `providers.efforts` is stored generically, but
  only agent CLIs consume it. OpenAI `reasoning_effort` / Anthropic
  `thinking` request-body wiring is a flagged follow-up.
- `providers.order` stays a single flat chain — the Agents tab is a *view*
  over it, not a second chain.
- Agent session resume, per-session workdir pickers, tool-call cards,
  ACP/permission bridge — still the later agent phase.
- MCP, `--provider` wiring for pi, `devin --process-model`.

## 1. Settings → Providers: Agents sub-tab

`ProvidersTab` `SubTab` gains `'agents'`; order: **LLM · Agents · Vision ·
Voice**.

- `llmDefs = defs.filter(d => !d.cli)`, `agentDefs = defs.filter(d => d.cli)`
  — each tab renders only its group. Vision/Voice unchanged.
- **Group-priority control** at the top of the Agents tab: a two-segment
  toggle `LLMs first | Agents first`. Derived from the flat order:
  `agentsFirst = first cli index < first non-cli index` (all-LLM-disabled
  edge cases resolve to whichever group exists). Toggling commits
  `ordered = firstGroupIds ++ secondGroupIds` via `providersReorder` —
  internal group order preserved, and any legacy interleaved order
  normalizes to clean groups on first write (self-healing).
- **Intra-group drag** stays: `move`/`drop` operate on the visible group's
  id list, then the committed order is rebuilt as
  `agentsFirst ? agentIds' ++ llmIds : llmIds ++ agentIds'` — an agent can
  never land mid-LLM-list.
- **"Answering" marker**: `isPrimary` (already `data.selected?.provider ===
  def.id`) upgrades from the subtle tag to a green dot + "answering" label,
  rendered identically in both tabs.
- **Rescan button** in the Agents toolbar: `agentsStatus()` again →
  `data.setAgents(...)`. `Prefs.tsx` currently does NOT pass `setAgents`
  into the `data` bundle — `PrefsData` gains `setAgents` and the bundle
  passes it through (one-line type + one-line object change). Button shows
  a spinner/disabled state while the probe runs; no caching — every call
  re-probes all binaries.

## 2. Composer model chip

New `components/bar/ModelChip.tsx`, mounted in `Bar.tsx`'s composer row
when `showInputRow` (before the trailing send/stop affordances).

- Bar fetches `modelGetSelected()` on mount and re-resolves on
  `EV_CONFIG_CHANGED` (the existing subscription is extended — reorder /
  enable / model writes all re-resolve the head).
- Chip content: status dot (green = provider usable, gray = none) +
  `providerLabel(sel.provider, compatName)` + `· <model>`; model blank →
  provider label alone (agents on CLI-default model). `sel === null` →
  "No provider" (gray dot). Truncated; `title` carries the full string.
- Click → `ModelPopover` (shared component, §5) anchored above the chip —
  same overlay idiom as the preset palette. Footer link "Open execution
  settings" deep-links to the right Providers sub-tab (§6).

## 3. Pi agent

- `ProviderKind::Pi` → id `"pi"`, appended after `devin` in
  `ProviderKind::ALL` (len 12 — default order keeps agents behind API
  providers; contract tests follow).
- `PI_SPEC = AgentSpec { bin: "pi", probe_args: &["--version"],
  prompt_via: PromptVia::Stdin, auth_hint: "run `pi` once to sign in" }`.
- argv: `pi --mode json` + `--model <m>`? + effort args (§5), prompt on
  stdin. `--provider` is NOT wired — provider selection stays pi-config.
- `PiParser`: `EventParser` over pi's JSONL events (`--mode json` emits
  `turn_start`, `message_*` delta/end, `tool_execution_*`, `agent_end`,
  `error` per the pi-mono docs). Delta-gated like `ClaudeParser`;
  `type=="error"` → `Err(Cli)`; clean-exit-empty → `Cli("pi: no output")`
  — the uniform rule all agents keep.
- **Verify-at-impl**: `pi` is not installed on the dev machine — parser
  fixtures are built from the documented event families. If a real
  install shows a different schema (or `--mode json` isn't usable),
  the documented fallback is `pi -p` + the plain-text passthrough parser
  (`devin`'s) — same contingency pattern gemini carried.
- Webview: `{ id: 'pi', label: 'Pi', keyPlaceholder: '', keyOptional: true,
  cli: true }` in `PROVIDERS`; `CLI_BINS.pi = 'pi'`. Uninstalled here →
  `agents_status` row shows "not found" — no special-casing.

## 4. Model selection — live lists + curated hints

- `model_list_available` gains an `Opencode` arm → new
  `agents::opencode_models(bin, workdir)`: spawn `opencode models`
  (confirmed 2026-11-27: prints `provider/model` ids, one per line),
  collect non-empty trimmed lines. Same every-failure-is-`[]` contract.
- `ProviderDef` gains `suggestedModels?: string[]` — static datalist
  options used when the live list is empty. Only `claude-code` gets one
  (`['sonnet','opus','haiku']` — documented, stable aliases); the others
  stay free-text.
- "Synced from CLI" badge on the model popover when `def.cli &&
  liveModels.length > 0`. Deviation from the brainstorm note: no `source`
  field is added to `model_list_available` — `def.cli` + non-empty list is
  sufficient inference and avoids a contract change for existing callers.

## 5. Effort selection

`[providers]` gains `efforts: BTreeMap<String, String>` — per-provider
effort memory, parallel to `providers.models`. Empty/absent = provider
default (no flag passed). TS `Config.providers` gains
`efforts: Record<string, string>`.

`AgentSpec` gains `effort: EffortKind`:

```rust
pub enum EffortKind {
    /// No effort surface — the UI row is hidden.
    None,
    /// Fixed level set → select control; `effort_args` renders the flag.
    Options(&'static [&'static str]),
    /// Free-text token (opencode's model#variant).
    Free,
}
```

| agent | effort kind | `effort_args(model, effort)` |
| --- | --- | --- |
| `claude-code` | `["low","medium","high","xhigh","max"]` (confirmed via `--help`) | `--effort <v>` |
| `codex` | `["minimal","low","medium","high","xhigh"]` — verify value set at impl | `-c model_reasoning_effort="<v>"` (TOML-quoted, one arg) |
| `opencode` | Free | merges into `--model`: emits `--model <model>#<effort>` only when `model` non-empty; effort alone is dropped (UI hints "requires a model") |
| `pi` | `["off","minimal","low","medium","high","xhigh"]` — verify at impl | `--thinking <v>` |
| `gemini-cli` / `devin` | None | — |

- `AgentProvider` gains `effort: String`; `make_agent_provider` takes it;
  `provider_args` reads `cfg.providers.efforts.get(id)` alongside model;
  `argv()` applies effort args after model args, before `extra_args`
  (`extra_args` still wins any conflict — it's appended last).
- New command `provider_set_effort(provider: String, effort: String) ->
  Result<Config, String>`: rejects unknown provider ids and —
  `EffortKind::Options` — values outside the set; empty effort removes the
  entry. Writes config + emits `config:changed`. Registered in
  `generate_handler!`, wrapped in `commands.ts`, added to the `lib.rs`
  contract test.
- Webview `ProviderDef` gains `effortOptions?: string[]` + `effortFree?:
  boolean` for cli defs (mirrors `AgentSpec` — same duplication pattern as
  `CLI_BINS`).

## 6. Shared `ModelPopover` + prefs deep-link

- New `components/ModelPopover.tsx`: the overlay the agent card's model
  field and the composer chip both open. Sections in order:
  1. `MODEL` label + control — `<select>` over the live list (or
     `suggestedModels` fallback datalist/`Input` free-text),
     preselected to `providers.models.<id>`;
  2. `EFFORT` label + control — select over `effortOptions`, or free-text
     `Input` when `effortFree`; includes an empty "Default" choice.
     **Only rendered when the provider has an effort surface** (all API
     providers, gemini-cli, devin hide it);
  3. footer — "Synced from CLI" badge (conditional) + "Open execution
     settings" link.
- Agent card (`ProviderCard` `def.cli` branch): the model row becomes a
  trigger button showing the remembered model (or "Default model") that
  opens this popover. LLM provider cards keep today's inline
  Input+datalist — surgical change, their UI isn't being redesigned here.
- Commit paths: `modelSetSelected(provider, v)` /
  `providerSetEffort(provider, v)` → `config:changed` → all surfaces
  refresh.
- **Deep-link**: `show_prefs(app, mode)` gains `section: Option<&str>`
  (3 existing callers pass `None`). `prefs:mode` emit becomes
  `{mode, section}`; the `prefs_mode` resync command returns
  `{mode, section}` (internal contract — only `Prefs.tsx` consumes it;
  `commands.ts` type updated). `window_show_settings` gains an optional
  `section` param — tray/`Cmd+,` pass none; the popover passes
  `providers.agents` (cli head) or `providers.llm`. `SettingsMode` routes
  `providers.*` to the Providers sidebar item and seeds `ProvidersTab`'s
  initial sub-tab; unknown/empty sections → `providers` root, llm sub-tab.

## Testing

- Rust: `PiParser` fixtures (documented pi JSONL families);
  `opencode_models` line parsing; `argv()` effort args per agent —
  claude flag, codex `-c` TOML quoting, opencode `model#effort` merge +
  effort-without-model drop, `None` kinds emit nothing; `provider_set_effort`
  validation (unknown id, value outside Options, empty clears);
  `ProviderKind::ALL` = 12 contract updates.
- Webview: `ProvidersTab` — agents tab lists only cli defs, group toggle
  rebuilds order as group-concat, intra-group drag can't cross groups,
  Rescan re-invokes `agentsStatus`; `ModelChip` — renders
  provider·model / "No provider", popover commits via
  `modelSetSelected`; `ModelPopover` — effort row only for
  effort-capable defs; `Prefs` — `prefs:mode {section}` routing.
- Suites: `cargo test` + `bun test` + `tsc --noEmit` green.

## Verify-at-implementation

- `pi --mode json` event schema — **unverifiable locally** (`pi` not
  installed); fixtures from pi-mono docs, fallback to `pi -p` documented.
- `codex -c model_reasoning_effort=` accepted value set (docs list
  minimal/low/medium/high/xhigh — confirm against `codex --version` on
  the dev box or a live `codex exec` run).
- `pi --thinking` flag name + level vocabulary (same blocker — verify on
  first machine with pi installed).
- `opencode run --model provider/model#variant` — suffix form confirmed
  via `--help`; variant vocabulary is provider/model-dependent (hence
  `EffortKind::Free`).
