# Agent rows — icons, pill badges, inline model/effort pickers — design

Status: draft · Date: 2026-11-28 · Branch: `feature/add_code_agents_to_marvis`

Follow-up to `2026-11-27-agent-ux-design.md` (implemented on this branch).
Three asks, inspired by a reference providers design: brand **icons** in the
Agents-tab rows, **pill badges** per CLI, and **better model/effort
selection** — inline labeled rows in the expanded card replacing the single
popover trigger. All webview work; no Rust changes.

## Non-goals (this slice)

- LLM-tab rows stay as-is — icons/badges are scoped to the Agents tab (the
  reference's "Local CLI" surface; extending to API providers is a separate
  decision).
- No auth-status detection ("Authentication required" in the reference) —
  marvis probes binaries, not logins; auth failure still surfaces at send
  time. The reference's per-agent **Test** button is likewise out.
- The bar's `ModelChip` keeps the combined popover — only the settings card
  changes how the popover is invoked.
- No native `<select>` for the pickers — the frameless-webview overlay
  problem documented in `ModelPopover` still stands; the listbox stays
  buttons-in-a-portal.

## 1. Icons in agent rows

Each cli row head gains a rounded tile between the drag grip and the name:
`size-7 rounded-md border border-border bg-fg-soft`, the agent's
`ProviderIcon` mark centered inside at `size-4`. `ProviderIcon` already
carries marks for all six cli ids (claude-code, codex, opencode, gemini-cli,
devin, pi) — this is a render-site change, not new brand assets. The tile
keeps the house quiet-tint style (`text-fg-2` silhouette), not brand colors.

For cli rows the tile is passed **without** a `model` prop — the row
represents the CLI itself, so the catalog `BY_ID` mark is wanted, not the
model-keyword brand resolution the bar chip uses.

## 2. Pill badges

`ProviderDef` gains `badges?: string[]` — static per-cli metadata rendered
as small pills right after the name:
`rounded-full border border-border px-1.5 py-px text-[10px] font-medium
text-muted-foreground`. Catalog content:

| id | badges |
| --- | --- |
| claude-code | `Anthropic` `effort` |
| codex | `OpenAI` `effort` |
| opencode | `open-source` `live models` |
| gemini-cli | `Google` |
| devin | `Cognition` `live models` |
| pi | `Inflection` `effort` |

Vendor pill carries what the reference's tagline conveyed; capability pills
(`effort` = has an effort surface, `live models` = the model list is synced
from the CLI) are the scanning-useful facts. They mirror existing truth:
`effortOptions`/`effortFree` for the effort pill, the `fetch_model_list`
live arms for the live-models pill — the strings are static catalog data,
not derived at runtime, so a backend surface change must update the catalog
(same contract as `effortOptions` already keeps).

## 3. Inline MODEL / EFFORT rows in the expanded card

The cli card body currently ends in one trigger button opening the combined
`ModelPopover`. That trigger is replaced by labeled rows, each a full-width
dropdown-styled button (`FIELD` styling, value left, `ChevronDownIcon`
right, muted when empty):

- **Model** — label carries the list's source hint, live-list first:
  `Model · synced from CLI` for devin/opencode (the `fetch_model_list`
  live arms), else `Model · aliases` when `suggestedModels` is present
  (claude-code), else plain `Model`. (Devin has both a live list and
  aliases — the live hint wins, the aliases still seed the popover's
  datalist as today.) Value: the remembered model id or `CLI default`.
  Clicking opens `ModelPopover` with `surface='model'`.
- **Effort** — renders only when the def has an effort surface
  (`effortOptions`/`effortFree`), hidden for gemini-cli/devin exactly as
  today. Value: the remembered effort or `Default`. Clicking opens
  `ModelPopover` with `surface='effort'`.

`ModelPopover` gains a required `surface: 'both' | 'model' | 'effort'`
prop — every call site passes it explicitly (the bar chip passes `'both'`
and is otherwise untouched). The surface filters which sections render —
model search + listbox, effort select/input, footer — inside the *same*
portaled, anchor-positioned shell. No positioning/outside-press logic changes. In the
`'effort'`-only surface the model section is omitted entirely (including
its self-fetch — `modelListAvailable` doesn't fire); in `'model'`-only the
effort section is omitted. The settings deep-link footer stays in all
surfaces.

Only one row's popover is open at a time — the card holds a single
`openPicker: 'model' | 'effort' | null` state instead of today's boolean.

The collapsed cli row's state text gains the picked model where today an
installed cli shows nothing: `remembered || 'CLI default'` (mono, right
side as now), matching the reference's "Model CLI default" line. The
`not installed` note is unchanged.

## Files touched

- `src/lib/providers.ts` — `badges` field + catalog content (also exported
  type doc)
- `src/components/prefs/ProviderCard.tsx` — icon tile + pills in the cli
  row head, state-text model, the two inline picker rows replacing the
  single trigger, `openPicker` state
- `src/components/ModelPopover.tsx` — `surface` prop filtering sections
- `src/components/bar/ModelChip.tsx` — pass `surface='both'` explicitly
  (no behavior change)
- `src/__tests__/components/prefs/ProvidersTab.test.tsx` /
  `ModelPopover`-related tests — updated for the new structure; new cases:
  badges render per catalog, icon tile present on cli rows (absent on LLM
  rows), `surface` filtering (model-only omits effort, effort-only omits
  model + skips the list fetch), collapsed-row model text

## Verification

- `bun test` in `apps/native` (webview tests, per AGENTS.md §21)
- TypeScript: `bunx tsc --noEmit` (or the repo's typecheck script if present)
- Manual: `bun run build:dev` — expand each cli card, exercise both pickers,
  confirm the bar chip's combined popover is unchanged
