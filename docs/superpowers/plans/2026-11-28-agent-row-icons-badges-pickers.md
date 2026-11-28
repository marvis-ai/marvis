# Agent Row Icons, Badges & Inline Pickers Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Agents-tab provider rows gain brand icon tiles and pill badges, and the expanded cli card replaces its single popover trigger with inline MODEL/EFFORT picker rows.

**Architecture:** All webview work in `apps/native/src` — no Rust changes. Static badge/live-list metadata joins the frontend `ProviderDef` catalog; `ModelPopover` (whose only consumer is the settings card — the bar's `ModelChip` is display-only) gains a required `surface: 'model' | 'effort'` prop that filters its sections inside the unchanged portaled shell.

**Tech Stack:** React 19, TypeScript, Tailwind v4, Bun test + happy-dom, Tauri 2.

**Spec:** `docs/superpowers/specs/2026-11-28-agent-row-icons-badges-pickers-design.md`

## Global Constraints

- Tests live under `src/__tests__/` only, mirroring the source layout (AGENTS.md §21) — run with `bun test` in `apps/native`
- Typecheck: `bun run check-types` in `apps/native`
- Components are arrow functions with named exports; imports inside `apps/native/src` use the `@/` alias
- Icons come from `@marvis/ui` with `Icon`-suffixed names (`ChevronDownIcon`)
- No native `<select>`/`<datalist>` popups for the pickers — the frameless-webview overlay problem documented in `ModelPopover` stands; the listbox stays buttons-in-a-portal
- The popover's positioning/outside-press logic must not change — only section rendering is filtered
- LLM-tab rows (non-cli defs) stay exactly as-is — icons/badges/rows are cli-only

---

### Task 1: Catalog badges/liveModels + row-head icon tile, pills, collapsed model text

**Files:**

- Modify: `apps/native/src/lib/providers.ts`
- Modify: `apps/native/src/components/prefs/ProviderCard.tsx`
- Test: `apps/native/src/__tests__/components/prefs/ProviderCard.test.tsx`

**Interfaces:**

- Consumes: existing `ProviderIcon` (`@/components/ProviderIcon`) — props `provider`, optional `compatName`/`compatBase`/`model`, `className`
- Produces: `ProviderDef.badges?: string[]`, `ProviderDef.liveModels?: boolean` — Task 3 consumes `liveModels` for the Model row label; nothing else consumes these fields

- [ ] **Step 1: Write the failing tests**

In `apps/native/src/__tests__/components/prefs/ProviderCard.test.tsx`, parameterize the render helper so non-devin defs can render. Change the `render` function (currently line ~93) from:

```tsx
const render = (agents: AgentStatus[], c = config(), enabled = false) =>
  act(async () =>
    root.render(
      <ProviderCard
        def={providerFor('devin')!}
        data={prefsData(agents, c)}
        enabled={enabled}
        isPrimary={false}
        onToggleEnabled={() => {}}
        drag={drag}
      />,
    ),
  );
```

to:

```tsx
const render = (agents: AgentStatus[], c = config(), enabled = false, defId = 'devin') =>
  act(async () =>
    root.render(
      <ProviderCard
        def={providerFor(defId)!}
        data={prefsData(agents, c)}
        enabled={enabled}
        isPrimary={false}
        onToggleEnabled={() => {}}
        drag={drag}
      />,
    ),
  );
```

Then add these tests at the end of the file:

```tsx
test('cli row head carries the brand tile and catalog pills', async () => {
  await render([installed]);
  // The tile sits inside the expander, marked for tests like data-prov-row.
  const tile = expander().querySelector('[data-agent-tile]');
  expect(tile).not.toBeNull();
  // devin's mark is a component icon — an svg inside the tile.
  expect(tile!.querySelector('svg')).not.toBeNull();
  expect(expander().textContent).toContain('Cognition');
  expect(expander().textContent).toContain('live models');
});

test('cli collapsed state text is the picked model or CLI default', async () => {
  await render([installed], config('devin-1'));
  expect(expander().textContent).toContain('devin-1');
  await render([installed]);
  expect(expander().textContent).toContain('CLI default');
  // A missing binary keeps the one detection note — never a model.
  await render([missing]);
  expect(expander().textContent).toContain('not installed');
  expect(expander().textContent).not.toContain('CLI default');
});

test('non-cli rows render neither tile nor pills', async () => {
  await render([installed], config(), false, 'openai');
  expect(expander().querySelector('[data-agent-tile]')).toBeNull();
  expect(expander().textContent).not.toContain('Cognition');
  expect(expander().textContent).not.toContain('effort');
});
```

- [ ] **Step 2: Run tests to verify they fail**

Run: `cd /Users/chenillen/Codes/Projects/MarvisLLC/marvis/apps/native && bun test src/__tests__/components/prefs/ProviderCard.test.tsx 2>&1 | tail -20`
Expected: 3 FAILs — no `[data-agent-tile]` in the DOM, no 'Cognition'/'CLI default' text.

- [ ] **Step 3: Add the catalog fields**

In `apps/native/src/lib/providers.ts`, add to the `ProviderDef` interface after the `effortFree` field (line ~32):

```ts
  /** Agents-tab pill badges after the row name — vendor + capability
   * surface. Static catalog truth mirroring the backend spec table
   * (same hand-maintained contract as `effortOptions`). */
  badges?: string[];
  /** The model list is fetched live from the CLI itself — mirrors
   * `fetch_model_list`'s devin/opencode arms. Backs the Model row's
   * "synced from CLI" label hint in the expanded card. */
  liveModels?: boolean;
```

Then the catalog entries — add `badges`/`liveModels` to each cli def:

- `claude-code` entry: add `badges: ['Anthropic', 'effort'],`
- `codex` entry: add `badges: ['OpenAI', 'effort'],`
- `opencode` entry: add `badges: ['open-source', 'live models'],` and `liveModels: true,`
- `gemini-cli` entry: add `badges: ['Google'],`
- `devin` entry: add `badges: ['Cognition', 'live models'],` and `liveModels: true,`
- `pi` entry: add `badges: ['Inflection', 'effort'],`

- [ ] **Step 4: Render the tile + pills and the cli state text in ProviderCard**

In `apps/native/src/components/prefs/ProviderCard.tsx`:

Add the import (after the `ModelPopover` import, line ~66):

```tsx
import { ProviderIcon } from '@/components/ProviderIcon';
```

In the row head, inside the expander `<button>`, insert the tile right after the status-dot `<span>` (the one ending with `bg-[color-mix(in_oklch,var(--fg)_20%,transparent)]` fallback, ~line 385) and before the name span:

```tsx
          {def.cli && (
            <span
              data-agent-tile
              className='grid size-7 flex-none place-items-center rounded-md border border-border bg-fg-soft'>
              <ProviderIcon
                provider={def.id}
                className='size-4'
              />
            </span>
          )}
```

Insert the pills right after the name `<span className='text-[13.5px] font-semibold'>{label}</span>` (~line 386):

```tsx
          {def.cli &&
            def.badges?.map((b) => (
              <span
                key={b}
                className='flex-none rounded-full border border-border px-1.5 py-px text-[10px] font-medium text-muted-foreground'>
                {b}
              </span>
            ))}
```

Change the cli arm of `stateText` (~line 179) from:

```tsx
  const stateText = def.cli
    ? agent?.installed
      ? ''
      : 'not installed'
```

to:

```tsx
  const stateText = def.cli
    ? agent?.installed
      ? remembered || 'CLI default'
      : 'not installed'
```

- [ ] **Step 5: Run tests to verify they pass**

Run: `cd /Users/chenillen/Codes/Projects/MarvisLLC/marvis/apps/native && bun test src/__tests__/components/prefs/ProviderCard.test.tsx 2>&1 | tail -10`
Expected: all PASS, including the pre-existing tests.

- [ ] **Step 6: Typecheck + full suite**

Run: `cd /Users/chenillen/Codes/Projects/MarvisLLC/marvis/apps/native && bun run check-types && bun test 2>&1 | tail -5`
Expected: no type errors; full suite green.

- [ ] **Step 7: Commit**

```bash
cd /Users/chenillen/Codes/Projects/MarvisLLC/marvis
git add apps/native/src/lib/providers.ts apps/native/src/components/prefs/ProviderCard.tsx apps/native/src/__tests__/components/prefs/ProviderCard.test.tsx
git commit -m "Agents-tab rows gain brand tiles, pill badges, collapsed model text"
```

---

### Task 2: ModelPopover `surface` prop

**Files:**

- Modify: `apps/native/src/components/ModelPopover.tsx`
- Test: `apps/native/src/__tests__/components/ModelPopover.test.tsx`

**Interfaces:**

- Consumes: nothing from Task 1
- Produces: `ModelPopover` props gain required `surface: 'model' | 'effort'` — Task 3's card rows pass it; in `'effort'` the popover never invokes `model_list_available`

- [ ] **Step 1: Update the existing tests to pass `surface` and add the new failing tests**

In `apps/native/src/__tests__/components/ModelPopover.test.tsx`:

Track list fetches — add near the top of the file with the other module state (after line ~31):

```tsx
const fetches: string[] = [];
```

and inside the mock's `model_list_available` arm, record before resolving:

```tsx
    if (command === 'model_list_available') {
      const p = args!.provider as string;
      fetches.push(p);
      return Promise.resolve(
        grouped[p] ?? [{ label: '', models: lists[p] ?? [] }],
      );
    }
```

Change the `render` helper (lines ~52-70) to take a surface parameter:

```tsx
const render = (
  defId: string,
  surface: 'model' | 'effort',
  rememberedModel = '',
  rememberedEffort = '',
) =>
  act(async () =>
    root.render(
      <ModelPopover
        def={providerFor(defId)!}
        rememberedModel={rememberedModel}
        rememberedEffort={rememberedEffort}
        surface={surface}
        placement='down'
        onModel={(v) => modelCalls.push(v)}
        onEffort={(v) => effortCalls.push(v)}
        onOpenSettings={() => {}}
        onClose={() => closeCalls.push(true)}
      />,
    ),
  );
```

Reset `fetches` in `beforeEach` with the other arrays:

```tsx
  fetches.length = 0;
```

Update every existing test's render call (they currently pass `(defId, rememberedModel?, rememberedEffort?)`):

- `'a plain cli def has no effort surface at all'` → `render('gemini-cli', 'model')`
- `'claude-code renders effort as a listbox over its fixed options'` → `render('claude-code', 'effort', 'sonnet', 'high')`
- `'opencode renders effort as a free-text variant field'` → `render('opencode', 'effort')` and `render('opencode', 'effort', 'openai/gpt-5.2', 'fast')`
- `'the model listbox commits through onModel'` → `render('claude-code', 'model', 'stale-model')`
- `'option mousedown is prevented…'` → `render('claude-code', 'model', 'sonnet')`
- `'the opening click cannot close the popover…'` → `render('claude-code', 'model')`
- `'the CLI-default option is always present…'` → `render('claude-code', 'model', 'sonnet')`
- `'the empty option reads Default on non-cli defs'` → `render('openai', 'model')`
- `'the search field filters live…'` → `render('devin', 'model')`
- `'family groups render sticky headers…'` → `render('devin', 'model')`

Then add the new failing tests at the end of the file:

```tsx
test('the effort surface omits all model UI and never fetches the list', async () => {
  await render('claude-code', 'effort', 'sonnet', 'high');
  expect(fetches).toEqual([]);
  expect(
    document.querySelector('input[aria-label="Claude Code model"]'),
  ).toBeNull();
  expect(
    document.querySelector('[role="listbox"][aria-label="Claude Code model"]'),
  ).toBeNull();
  // The effort section itself still renders.
  expect(
    document.querySelector('[role="listbox"][aria-label="Claude Code effort"]'),
  ).not.toBeNull();
});

test('the model surface omits the effort section', async () => {
  await render('claude-code', 'model', 'sonnet', 'high');
  expect(fetches).toEqual(['claude-code']);
  expect(
    document.querySelector('[aria-label="Claude Code effort"]'),
  ).toBeNull();
  expect(document.body.textContent).not.toContain('Effort');
  expect(
    document.querySelector('[role="listbox"][aria-label="Claude Code model"]'),
  ).not.toBeNull();
});
```

- [ ] **Step 2: Run tests to verify they fail**

Run: `cd /Users/chenillen/Codes/Projects/MarvisLLC/marvis/apps/native && bun test src/__tests__/components/ModelPopover.test.tsx 2>&1 | tail -20`
Expected: FAILs — TypeScript/boolean render errors or missing surface behavior (`surface` prop doesn't exist; effort surface still renders model UI).

Note: the existing `'a plain cli def…'` test asserts `document.body.textContent` lacks 'Effort' — keep it as-is; it stays true under `'model'`.

- [ ] **Step 3: Implement the `surface` prop**

In `apps/native/src/components/ModelPopover.tsx`:

Update the header comment's first paragraph (lines 1-7) — the sharing description is stale (the bar chip no longer opens it) and the surface split is the new contract:

```tsx
/**
 * The cli card's model/effort popover — the expanded provider row's
 * MODEL and EFFORT fields each open it with a `surface` filtering
 * which section renders: model (search + grouped listbox + datalist)
 * or effort (fixed-options listbox / free-text variant). Model listing
 * self-fetches on mount — but only in the model surface; the effort
 * surface never invokes `model_list_available`.
 *
 * Native <select>/<datalist> are deliberately avoided — their popups
 * are native overlays that can fail to appear inside a fixed portal in
 * the frameless webview. The listbox is plain buttons; nothing can
 * suppress it.
 *
 * Positioning: the popover is PORTALED to `document.body` and placed
 * with `position: fixed` measured from an invisible anchor marker —
 * an `absolute` box inside the card's scroll column can be clipped by
 * `overflow`, trapped by a stacking context, or opened below the fold;
 * none of that applies here. `placement` stays the preferred side.
 */
```

Add `surface` to the destructured props and type (lines ~54-72):

```tsx
export const ModelPopover = ({
  def,
  rememberedModel,
  rememberedEffort,
  surface,
  placement,
  onModel,
  onEffort,
  onOpenSettings,
  onClose,
}: {
  def: ProviderDef;
  rememberedModel: string;
  rememberedEffort: string;
  surface: 'model' | 'effort';
  placement: 'up' | 'down';
  onModel: (v: string) => void;
  onEffort: (v: string) => void;
  onOpenSettings: () => void;
  onClose: () => void;
}) => {
```

Guard the fetch effect (lines ~81-92):

```tsx
  useEffect(() => {
    // The effort surface renders no model UI — skip the fetch entirely.
    if (surface !== 'effort') {
      void modelListAvailable(def.id)
        .then((list) => {
          logJs(`[model-pick] mount+list ${def.id}: ${list.length} groups`);
          setGroups(list);
        })
        .catch((e) => {
          logJs(`[model-pick] list FAILED ${def.id}: ${String(e)}`);
          setGroups([]);
        });
    }
    return () => logJs(`[model-pick] unmount ${def.id}`);
  }, [def.id, surface]);
```

Wrap the model section — everything from `<p className={LBL}>Model</p>` through the `</datalist>`-bearing cli block (lines ~194-270) — in `{surface === 'model' && (…)}`. Concretely, change:

```tsx
          <p className={LBL}>Model</p>
          {(def.cli || all.length > 0) && (
```

to:

```tsx
          {surface === 'model' && <p className={LBL}>Model</p>}
          {surface === 'model' && (def.cli || all.length > 0) && (
```

change the listbox block opening from:

```tsx
          {hasList && (
```

to:

```tsx
          {surface === 'model' && hasList && (
```

and the cli datalist from:

```tsx
          {def.cli && (
            <datalist id={`mp-${def.id}`}>
```

to:

```tsx
          {surface === 'model' && def.cli && (
            <datalist id={`mp-${def.id}`}>
```

Wrap the effort section opening (line ~272) from:

```tsx
          {hasEffort && (
```

to:

```tsx
          {surface === 'effort' && hasEffort && (
```

The footer (`<div className='mt-2.5 flex items-center justify-between'>`) stays unconditional.

- [ ] **Step 4: Run tests to verify they pass**

Run: `cd /Users/chenillen/Codes/Projects/MarvisLLC/marvis/apps/native && bun test src/__tests__/components/ModelPopover.test.tsx 2>&1 | tail -10`
Expected: all PASS.

Note: `ModelPopover`'s only production caller is `ProviderCard`, which Task 3 updates — until then `bun run check-types` will fail on the missing `surface` prop there. That is expected mid-plan; do not "fix" it by giving `surface` a default.

- [ ] **Step 5: Commit**

```bash
cd /Users/chenillen/Codes/Projects/MarvisLLC/marvis
git add apps/native/src/components/ModelPopover.tsx apps/native/src/__tests__/components/ModelPopover.test.tsx
git commit -m "ModelPopover gains a surface prop filtering model vs effort sections"
```

---

### Task 3: Card inline MODEL / EFFORT rows

**Files:**

- Modify: `apps/native/src/components/prefs/ProviderCard.tsx`
- Test: `apps/native/src/__tests__/components/prefs/ProviderCard.test.tsx`

**Interfaces:**

- Consumes: `ProviderDef.liveModels`/`badges` (Task 1), `ModelPopover`'s required `surface` prop (Task 2)
- Produces: nothing consumed elsewhere — the card's picker UX is terminal

- [ ] **Step 1: Write the failing tests**

In `apps/native/src/__tests__/components/prefs/ProviderCard.test.tsx`:

Add `provider_set_effort` to the mock invoke (inside the `invoke` mock, after the `provider_set_enabled` arm ~line 40):

```tsx
    if (command === 'provider_set_effort') {
      calls.push([
        'provider_set_effort',
        args!.provider as string,
        args!.effort as string,
      ]);
      return Promise.resolve(config());
    }
```

Add a claude-code agent row next to the `missing` const (~line 72):

```tsx
const claudeInstalled: AgentStatus = {
  id: 'claude-code',
  installed: true,
  resolved_path: '/opt/claude/bin/claude',
  version: 'claude 2.1.0',
  auth_hint: '',
  workdir: '',
};
```

Rewrite the existing test `'cli row model trigger opens the popover; a pick writes model_set_selected'` (lines ~144-175) for the new row structure:

```tsx
test('cli model row opens the model-surface popover; a pick writes model_set_selected', async () => {
  // The MODEL row's trigger is a full-width field labeled with the
  // remembered model; clicking it opens `ModelPopover` in the model
  // surface — the listbox self-fetches the live list.
  await render([installed], config('devin-1'));
  await act(async () => expander().click());
  const trigger = host.querySelector(
    'button[aria-label="Devin model picker"]',
  ) as HTMLButtonElement;
  expect(trigger).not.toBeNull();
  expect(trigger.textContent).toContain('devin-1');
  await act(async () => trigger.click());
  const box = document.querySelector(
    '[role="listbox"][aria-label="Devin model"]',
  );
  expect(box).not.toBeNull();
  const opts = [...box!.querySelectorAll('[role="option"]')];
  expect(opts.map((o) => o.textContent)).toEqual([
    'CLI default',
    'devin-1',
    'devin-mini',
  ]);
  await act(async () =>
    opts[2].dispatchEvent(
      new win.MouseEvent('click', { bubbles: true }) as unknown as Event,
    ),
  );
  expect(calls).toContainEqual(['model_set_selected', 'devin', 'devin-mini']);
  // A pick closes the popover.
  expect(
    document.querySelector('[role="listbox"][aria-label="Devin model"]'),
  ).toBeNull();
});
```

Add these tests at the end of the file:

```tsx
test('devin rows: synced-hint label, no effort row', async () => {
  // devin's list is live-fetched from the CLI — the label says so — and
  // devin has no effort surface, so the EFFORT row never renders.
  // (One def per test: re-rendering the same root with a different def
  // keeps the card's `open` state and confuses the expander clicks.)
  await render([installed]);
  await act(async () => expander().click());
  expect(host.textContent).toContain('Model · synced from CLI');
  expect(host.querySelector('button[aria-label="Devin effort picker"]')).toBeNull();
});

test('claude-code rows: aliases label, effort row showing Default', async () => {
  // claude-code has no live list (only curated aliases) and a fixed
  // effort surface — the trigger shows Default when nothing is remembered.
  await render([claudeInstalled], config(), false, 'claude-code');
  await act(async () => expander().click());
  expect(host.textContent).toContain('Model · aliases');
  expect(host.textContent).not.toContain('synced from CLI');
  const trigger = host.querySelector(
    'button[aria-label="Claude Code effort picker"]',
  ) as HTMLButtonElement;
  expect(trigger).not.toBeNull();
  expect(trigger.textContent).toContain('Default');
});

test('the effort row opens the effort-surface popover; a pick writes provider_set_effort', async () => {
  await render([claudeInstalled], config(), false, 'claude-code');
  await act(async () => expander().click());
  const trigger = host.querySelector(
    'button[aria-label="Claude Code effort picker"]',
  ) as HTMLButtonElement;
  await act(async () => trigger.click());
  // Effort surface — no model listbox, no model fetch.
  expect(
    document.querySelector('[role="listbox"][aria-label="Claude Code model"]'),
  ).toBeNull();
  const box = document.querySelector(
    '[role="listbox"][aria-label="Claude Code effort"]',
  );
  expect(box).not.toBeNull();
  const high = [...box!.querySelectorAll('[role="option"]')].find(
    (o) => o.textContent === 'high',
  )!;
  await act(async () =>
    high.dispatchEvent(
      new win.MouseEvent('click', { bubbles: true }) as unknown as Event,
    ),
  );
  expect(calls).toContainEqual(['provider_set_effort', 'claude-code', 'high']);
  // A pick closes the popover.
  expect(
    document.querySelector('[role="listbox"][aria-label="Claude Code effort"]'),
  ).toBeNull();
});

test('the model trigger reads CLI default when nothing is remembered', async () => {
  await render([installed]);
  await act(async () => expander().click());
  const trigger = host.querySelector(
    'button[aria-label="Devin model picker"]',
  ) as HTMLButtonElement;
  expect(trigger.textContent).toContain('CLI default');
});
```

- [ ] **Step 2: Run tests to verify they fail**

Run: `cd /Users/chenillen/Codes/Projects/MarvisLLC/marvis/apps/native && bun test src/__tests__/components/prefs/ProviderCard.test.tsx 2>&1 | tail -20`
Expected: FAILs — no `button[aria-label="Devin model picker"]` in the DOM (the old trigger has no such label).

- [ ] **Step 3: Implement the inline rows**

In `apps/native/src/components/prefs/ProviderCard.tsx`:

Add `ChevronDownIcon` to the `@marvis/ui` import (line ~36):

```tsx
import { ChevronDownIcon, ChevronRightIcon, GripVerticalIcon, Input } from '@marvis/ui';
```

Replace the state — change `const [modelOpen, setModelOpen] = useState(false);` (~line 116) to:

```tsx
  const [openPicker, setOpenPicker] = useState<'model' | 'effort' | null>(
    null,
  );
```

Near the `remembered` const (~line 139), add the derived values:

```tsx
  /** This provider's remembered effort (`providers.efforts.<id>`). */
  const rememberedEffort = config?.providers.efforts?.[def.id] ?? '';
  /** cli defs with an effort surface render the EFFORT row — hidden
   * for gemini-cli/devin exactly as the combined popover hid it. */
  const hasEffortSurface = !!def.effortOptions?.length || !!def.effortFree;
  /** The MODEL row's source hint — live-list first: devin has both a
   * live list and aliases, and the live hint wins. */
  const modelRowLabel = def.liveModels
    ? 'Model · synced from CLI'
    : def.suggestedModels?.length
      ? 'Model · aliases'
      : 'Model';
```

Update the stale header-comment lines (22-28) — the cli description now reads:

```
 * Cli providers (local coding-agent CLIs) have no key field at all:
 * the row's state comes from `agents_status` — the collapsed head shows
 * the brand tile, catalog pills, and the picked model (only a missing
 * binary earns a "not installed" note) while the open body shows the
 * resolved path + version, or the install hint. A card whose binary is
 * missing grays and its switch locks off, whatever the config's enabled
 * flag says. Their model+effort fields are inline rows opening the
 * shared `ModelPopover` in its model or effort surface.
```

Add the popover element factory inside the component, just before the `return` (after the `label` const ~line 347):

```tsx
  /** One popover element per surface — only one row's popover is open
   * at a time (`openPicker`), and the element mounts inside that row's
   * trigger wrapper so the anchor measurement pins to the right field. */
  const renderPopover = (surface: 'model' | 'effort') => (
    <ModelPopover
      surface={surface}
      def={def}
      rememberedModel={remembered}
      rememberedEffort={rememberedEffort}
      placement='down'
      onModel={(v) => {
        logJs(`[model-pick] set ${def.id} ${JSON.stringify(v)}`);
        void modelSetSelected(def.id, v)
          .then((sel) => {
            logJs(`[model-pick] resolved ${JSON.stringify(sel)}`);
            data.setSelected(sel);
          })
          .catch((e) => logJs(`[model-pick] set FAILED ${String(e)}`));
        setOpenPicker(null);
      }}
      onEffort={(v) => {
        void providerSetEffort(def.id, v).then(data.setConfig);
        setOpenPicker(null);
      }}
      onOpenSettings={() => void windowShowSettings('providers.agents')}
      onClose={() => setOpenPicker(null)}
    />
  );
```

Restructure the model row block — replace the entire `<div className='mt-2.5 flex items-center gap-2'>…</div>` block (lines ~573-668, spanning the cli trigger, the compat datalist input, and the hosted select) with:

```tsx
        {def.cli ? (
          <div className='mt-2.5 flex flex-col gap-2'>
            <div className='flex items-center gap-2'>
              <span className={LBL}>{modelRowLabel}</span>
              <span className='relative flex min-w-0 flex-1'>
                <button
                  type='button'
                  aria-label={`${label} model picker`}
                  className={cn(
                    FIELD,
                    'flex cursor-pointer items-center gap-1.5 text-left',
                    !remembered && 'text-muted-foreground',
                  )}
                  onClick={() =>
                    setOpenPicker((p) => (p === 'model' ? null : 'model'))
                  }>
                  <span className='min-w-0 flex-1 truncate'>
                    {remembered || 'CLI default'}
                  </span>
                  <ChevronDownIcon className='size-3 flex-none text-muted-foreground' />
                </button>
                {openPicker === 'model' && renderPopover('model')}
              </span>
            </div>
            {hasEffortSurface && (
              <div className='flex items-center gap-2'>
                <span className={LBL}>Effort</span>
                <span className='relative flex min-w-0 flex-1'>
                  <button
                    type='button'
                    aria-label={`${label} effort picker`}
                    className={cn(
                      FIELD,
                      'flex cursor-pointer items-center gap-1.5 text-left',
                      !rememberedEffort && 'text-muted-foreground',
                    )}
                    onClick={() =>
                      setOpenPicker((p) => (p === 'effort' ? null : 'effort'))
                    }>
                    <span className='min-w-0 flex-1 truncate'>
                      {rememberedEffort || 'Default'}
                    </span>
                    <ChevronDownIcon className='size-3 flex-none text-muted-foreground' />
                  </button>
                  {openPicker === 'effort' && renderPopover('effort')}
                </span>
              </div>
            )}
          </div>
        ) : (
          <div className='mt-2.5 flex items-center gap-2'>
            <span className={LBL}>Model</span>
            {def.compat ? (
              <>
                <Input
                  className={FIELD}
                  list={`models-${def.id}`}
                  value={modelText}
                  onChange={(e) => setModelText(e.target.value)}
                  onBlur={() => modelText.trim() && chooseModel(modelText.trim())}
                  onKeyDown={(e) =>
                    e.key === 'Enter' &&
                    modelText.trim() &&
                    chooseModel(modelText.trim())
                  }
                  placeholder='model id — e.g. llama-3.3-70b-versatile'
                  autoComplete='off'
                  aria-label='Compatible model id'
                />
                <datalist id={`models-${def.id}`}>
                  {(models ?? []).map((m) => (
                    <option
                      key={m}
                      value={m}
                    />
                  ))}
                </datalist>
              </>
            ) : (
              <select
                className={MODEL_SEL}
                value={resolvedModel}
                disabled={
                  saving ||
                  modelOptions().length === 0 ||
                  (!isSet && def.id !== 'ollama')
                }
                onChange={(e) => chooseModel(e.target.value)}
                aria-label={`${label} model`}>
                <option value=''>
                  {models === null
                    ? 'Loading…'
                    : modelOptions().length === 0
                      ? 'No models found'
                      : 'Select model'}
                </option>
                {modelOptions().map((m) => (
                  <option
                    key={m}
                    value={m}>
                    {m}
                  </option>
                ))}
              </select>
            )}
          </div>
        )}
```

(The compat and hosted-select branches are verbatim moves of the existing code — only the cli branch is new.)

- [ ] **Step 4: Run tests to verify they pass**

Run: `cd /Users/chenillen/Codes/Projects/MarvisLLC/marvis/apps/native && bun test src/__tests__/components/prefs/ProviderCard.test.tsx 2>&1 | tail -10`
Expected: all PASS.

- [ ] **Step 5: Typecheck + full suite**

Run: `cd /Users/chenillen/Codes/Projects/MarvisLLC/marvis/apps/native && bun run check-types && bun test 2>&1 | tail -5`
Expected: no type errors (the `surface` prop is now supplied at the only call site); full suite green — including `ProvidersTab.test.tsx` and `ModelChip.test.tsx`, which should be unaffected.

- [ ] **Step 6: Commit**

```bash
cd /Users/chenillen/Codes/Projects/MarvisLLC/marvis
git add apps/native/src/components/prefs/ProviderCard.tsx apps/native/src/__tests__/components/prefs/ProviderCard.test.tsx
git commit -m "Cli cards select model and effort through inline rows opening surface-filtered popovers"
```

---

### Task 4: Visual verification in the running app

**Files:** none — manual verification only.

- [ ] **Step 1: Run the dev app and inspect**

Run: `cd /Users/chenillen/Codes/Projects/MarvisLLC/marvis && bun run build:dev` (stages the sidecar, starts vite on 1420 + the Tauri shell). In Settings → Providers → Agents verify against the spec:

- Collapsed cli rows show: grip · dot · icon tile · name · pills · model-or-`CLI default` state text · chevron, and the answering marker/switch unchanged
- LLM-tab rows are visually unchanged (no tile, no pills)
- Expanding a cli card shows the MODEL row (source-hint label) and — for claude-code/codex/opencode/pi — the EFFORT row; gemini-cli/devin have no EFFORT row
- The model popover opens downward from the MODEL field, filters/searches/picks as before, and a pick closes it
- The effort popover shows only effort options (no model search); a pick closes it and the trigger updates after config reload
- The bar's ModelChip is unchanged (it never used the popover)

- [ ] **Step 2: Commit anything the visual pass surfaced**

Only if a real defect appeared — cosmetic taste adjustments go through the user first.
