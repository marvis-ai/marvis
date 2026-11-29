/// <reference types="bun-types" />
import { afterEach, beforeEach, expect, mock, test } from 'bun:test';
import { GlobalWindow } from 'happy-dom';
import { act } from 'react';
import { providerFor } from '@/lib/providers';

// A module-scope window lets react-dom import; each test re-seats the
// globals — other files' tests swap in their own GlobalWindow mid-suite.
let win = new GlobalWindow();
Object.assign(globalThis, {
  window: win,
  document: win.document,
  navigator: win.navigator,
  IS_REACT_ACT_ENVIRONMENT: true,
});
const { createRoot } = await import('react-dom/client');

// The popover self-fetches `model_list_available` on mount — per-provider
// canned lists; anything else reaching the bridge is a contract break.
const lists: Record<string, string[]> = {
  'claude-code': ['sonnet', 'opus', 'haiku'],
  opencode: ['openai/gpt-5.2', 'anthropic/claude-opus-4-5'],
  openai: ['gpt-4o', 'gpt-4o-mini'],
};
// devin's wire shape is family-grouped (`families` → `ModelGroup[]`);
// flat providers report a single unlabeled group.
const grouped: Record<string, { label: string; models: string[] }[]> = {
  devin: [
    { label: 'SWE-2.1', models: ['swe', 'swe-2-1', 'swe-2-1-xhigh'] },
    { label: 'Claude Opus 4.6', models: ['opus', 'claude-opus-4-6'] },
  ],
};
const fetches: string[] = [];
mock.module('@tauri-apps/api/core', () => ({
  convertFileSrc: (path: string) => path,
  invoke: (command: string, args?: Record<string, unknown>) => {
    if (command === 'model_list_available') {
      const p = args!.provider as string;
      fetches.push(p);
      return Promise.resolve(
        grouped[p] ?? [{ label: '', models: lists[p] ?? [] }],
      );
    }
    throw new Error(`Unexpected command: ${command}`);
  },
}));

const { ModelPopover } = await import('@/components/ModelPopover');

const modelCalls: string[] = [];
// [value, close] tuples — the gesture contract: deliberate picks (a
// listbox click, Enter) ask the card to close the popover; a blur
// commit reports close=false because the webview blurs a focused input
// on ANY outside mousedown (including the trigger's own press).
const effortCalls: [string, boolean][] = [];
const closeCalls: boolean[] = [];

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
        onEffort={(v, close) => effortCalls.push([v, close])}
        onOpenSettings={() => {}}
        onClose={() => closeCalls.push(true)}
      />,
    ),
  );

let host: HTMLDivElement;
let root: ReturnType<typeof createRoot>;
beforeEach(() => {
  modelCalls.length = 0;
  effortCalls.length = 0;
  closeCalls.length = 0;
  fetches.length = 0;
  // Fresh realm per test — `host`, rendered inputs, and `win` stay in one
  // happy-dom document no matter what earlier files left behind.
  win = new GlobalWindow();
  Object.assign(globalThis, {
    window: win,
    document: win.document,
    navigator: win.navigator,
    IS_REACT_ACT_ENVIRONMENT: true,
  });
  host = document.createElement('div');
  document.body.appendChild(host);
  root = createRoot(host);
});
afterEach(async () => {
  await act(async () => root.unmount());
  host.remove();
});

test('a plain cli def has no effort surface at all', async () => {
  // gemini-cli: no effortOptions, no effortFree — the row must not render;
  // with an empty live list and no suggestions the model falls back to a
  // free-text input + (empty) datalist.
  await render('gemini-cli', 'model');
  expect(document.querySelector('[aria-label="Gemini CLI effort"]')).toBeNull();
  expect(document.body.textContent).not.toContain('Effort');
  expect(
    document.querySelector('input[aria-label="Gemini CLI model"]'),
  ).not.toBeNull();
  expect(
    document.querySelectorAll('datalist#mp-gemini-cli option').length,
  ).toBe(0);
});

test('claude-code renders effort as a listbox over its fixed options', async () => {
  await render('claude-code', 'effort', 'sonnet', 'high');
  const box = document.querySelector(
    '[role="listbox"][aria-label="Claude Code effort"]',
  );
  expect(box).not.toBeNull();
  const opts = [...box!.querySelectorAll('[role="option"]')];
  expect(opts.map((o) => o.textContent)).toEqual([
    'Default',
    'low',
    'medium',
    'high',
    'xhigh',
    'max',
  ]);
  expect(opts[3].getAttribute('aria-selected')).toBe('true');
});

test('opencode renders effort as a free-text variant field', async () => {
  // `effortFree` merges into `--model` as model#variant — without a model
  // there is nothing to attach the variant to, so the field stays disabled.
  await render('opencode', 'effort');
  let input = document.querySelector(
    'input[aria-label="OpenCode effort"]',
  ) as HTMLInputElement;
  expect(input).not.toBeNull();
  expect(input.disabled).toBe(true);
  expect(document.body.textContent).toContain('requires a model set');

  await render('opencode', 'effort', 'openai/gpt-5.2', 'fast');
  input = document.querySelector(
    'input[aria-label="OpenCode effort"]',
  ) as HTMLInputElement;
  expect(input.disabled).toBe(false);
  expect(input.value).toBe('fast');
});

test('a fixed-option effort pick reports close=true', async () => {
  // A deliberate listbox pick is a closing gesture — the popover has
  // nothing left to do once the value lands.
  await render('claude-code', 'effort', 'sonnet', 'high');
  const box = document.querySelector(
    '[role="listbox"][aria-label="Claude Code effort"]',
  )!;
  const low = [...box.querySelectorAll('[role="option"]')].find(
    (o) => o.textContent === 'low',
  )!;
  await act(async () =>
    low.dispatchEvent(
      new win.MouseEvent('click', { bubbles: true }) as unknown as Event,
    ),
  );
  expect(effortCalls).toEqual([['low', true]]);
});

test('the free-text effort input reports close=false on blur, close=true on Enter', async () => {
  // WKWebView blurs a focused input on ANY button mousedown — including
  // the effort trigger's own press. If the blur commit asked the card
  // to close, the trailing click would reopen the popover and the
  // trigger could never close it. Enter stays a deliberate commit.
  await render('opencode', 'effort', 'openai/gpt-5.2', '');
  const input = document.querySelector(
    'input[aria-label="OpenCode effort"]',
  ) as HTMLInputElement;
  const setValue = Object.getOwnPropertyDescriptor(
    Object.getPrototypeOf(input),
    'value',
  )!.set!;
  setValue.call(input, 'fast');
  await act(async () =>
    input.dispatchEvent(
      new win.Event('input', { bubbles: true }) as unknown as Event,
    ),
  );
  await act(async () =>
    input.dispatchEvent(
      new win.Event('focusout', { bubbles: true }) as unknown as Event,
    ),
  );
  expect(effortCalls).toEqual([['fast', false]]);
  await act(async () =>
    input.dispatchEvent(
      new win.KeyboardEvent('keydown', {
        key: 'Enter',
        bubbles: true,
      }) as unknown as Event,
    ),
  );
  expect(effortCalls).toEqual([
    ['fast', false],
    ['fast', true],
  ]);
});

test('the model listbox commits through onModel', async () => {
  // A live list renders the listbox; a remembered model missing from the
  // list stays pinned as the first option so the pick never looks lost.
  await render('claude-code', 'model', 'stale-model');
  const box = document.querySelector(
    '[role="listbox"][aria-label="Claude Code model"]',
  )!;
  const opts = [...box.querySelectorAll('[role="option"]')];
  expect(opts.map((o) => o.textContent)).toEqual([
    'CLI default',
    'stale-model',
    'sonnet',
    'opus',
    'haiku',
  ]);
  await act(async () =>
    opts[3].dispatchEvent(
      new win.MouseEvent('click', { bubbles: true }) as unknown as Event,
    ),
  );
  expect(modelCalls).toEqual(['opus']);
});

test('option mousedown is prevented so the input cannot blur away the pick', async () => {
  // With the free-text input focused, a real browser blurs it on the
  // option's mousedown — the blur committed the stale text and unmounted
  // the row before its click could land, so the pick was swallowed and
  // the OLD value was written back. preventDefault keeps the focus.
  await render('claude-code', 'model', 'sonnet');
  const box = document.querySelector(
    '[role="listbox"][aria-label="Claude Code model"]',
  )!;
  const opts = [...box.querySelectorAll('[role="option"]')];
  const opus = opts.find((o) => o.textContent === 'opus')!;
  const ev = new win.MouseEvent('mousedown', {
    bubbles: true,
    cancelable: true,
  }) as unknown as Event;
  opus.dispatchEvent(ev);
  expect((ev as MouseEvent).defaultPrevented).toBe(true);
  await act(async () =>
    opus.dispatchEvent(
      new win.MouseEvent('click', { bubbles: true }) as unknown as Event,
    ),
  );
  expect(modelCalls).toEqual(['opus']);
});

test("the opening click cannot close the popover — outside-press is mousedown, not click", async () => {
  // The pill's click that mounts this popover keeps bubbling to
  // `document`; a `click` listener registered during that same dispatch
  // saw the opening gesture as an outside press and closed instantly
  // (popover mounted — list fetched — but never visible). mousedown is
  // the right primitive: the opener's mousedown already fired before
  // the listener exists, so a bare `click` must never close it while a
  // real press outside still does.
  await render('claude-code', 'model');
  const pop = document.querySelector('[role="listbox"]')!.closest('div')!;
  document.dispatchEvent(
    new win.MouseEvent('click', { bubbles: true }) as unknown as Event,
  );
  expect(closeCalls).toEqual([]);
  const inside = pop.querySelector('[role="option"]')!;
  inside.dispatchEvent(
    new win.MouseEvent('mousedown', { bubbles: true }) as unknown as Event,
  );
  expect(closeCalls).toEqual([]);
  document.body.dispatchEvent(
    new win.MouseEvent('mousedown', { bubbles: true }) as unknown as Event,
  );
  expect(closeCalls).toEqual([true]);
});

test('the CLI-default option is always present, even with a model remembered', async () => {
  // Revert path: once a model is picked the '' option must stay in the
  // listbox or there is no way back to the CLI default.
  await render('claude-code', 'model', 'sonnet');
  const box = document.querySelector(
    '[role="listbox"][aria-label="Claude Code model"]',
  )!;
  const first = box.querySelector('[role="option"]')!;
  expect(first.textContent).toBe('CLI default');
  await act(async () =>
    first.dispatchEvent(
      new win.MouseEvent('click', { bubbles: true }) as unknown as Event,
    ),
  );
  expect(modelCalls).toEqual(['']);
});

test('the empty option reads Default on non-cli defs', async () => {
  // "CLI default" only makes sense for agent defs — an LLM provider's
  // fallback is its catalog defaultModel, so the label stays generic.
  await render('openai', 'model');
  const box = document.querySelector(
    '[role="listbox"][aria-label="OpenAI model"]',
  )!;
  expect(box.querySelector('[role="option"]')!.textContent).toBe('Default');
});

test('the search field filters live and only Enter commits a typed id', async () => {
  // The input is search-only — blur must NOT commit (search text would
  // overwrite the selection); Enter on the typed text is the commit.
  await render('devin', 'model');
  const input = document.querySelector(
    'input[aria-label="Devin model"]',
  ) as HTMLInputElement;
  const setValue = Object.getOwnPropertyDescriptor(
    Object.getPrototypeOf(input),
    'value',
  )!.set!;
  const type = async (v: string) => {
    setValue.call(input, v);
    await act(async () =>
      input.dispatchEvent(
        new win.Event('input', { bubbles: true }) as unknown as Event,
      ),
    );
  };
  // Starts empty — a remembered model used to fill it, so typing
  // searched the concatenated string and matched nothing.
  expect(input.value).toBe('');
  await type('opus');
  const box = document.querySelector(
    '[role="listbox"][aria-label="Devin model"]',
  )!;
  const opts = [...box.querySelectorAll('[role="option"]')].map(
    (o) => o.textContent,
  );
  // 'opus' matches the alias row AND the variant; 'swe' rows drop out;
  // the empty label group ('Claude Opus 4.6') hides only if it has no
  // matching rows.
  expect(opts).toEqual(['CLI default', 'opus', 'claude-opus-4-6']);
  // Blur/focusout commits nothing.
  await act(async () =>
    input.dispatchEvent(
      new win.Event('focusout', { bubbles: true }) as unknown as Event,
    ),
  );
  expect(modelCalls).toEqual([]);
  await act(async () =>
    input.dispatchEvent(
      new win.KeyboardEvent('keydown', {
        key: 'Enter',
        bubbles: true,
      }) as unknown as Event,
    ),
  );
  expect(modelCalls).toEqual(['opus']);
});

test('family groups render sticky headers over their variants', async () => {
  await render('devin', 'model');
  const box = document.querySelector(
    '[role="listbox"][aria-label="Devin model"]',
  )!;
  const headers = [...box.querySelectorAll('[role="group"] > p')].map(
    (p) => p.textContent,
  );
  expect(headers).toEqual(['SWE-2.1', 'Claude Opus 4.6']);
  const opts = [...box.querySelectorAll('[role="option"]')].map(
    (o) => o.textContent,
  );
  // CLI default leads; aliases (swe, opus) precede their family's
  // variants inside each group.
  expect(opts).toEqual([
    'CLI default',
    'swe',
    'swe-2-1',
    'swe-2-1-xhigh',
    'opus',
    'claude-opus-4-6',
  ]);
});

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
