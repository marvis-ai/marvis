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
mock.module('@tauri-apps/api/core', () => ({
  convertFileSrc: (path: string) => path,
  invoke: (command: string, args?: Record<string, unknown>) => {
    if (command === 'model_list_available') {
      return Promise.resolve(lists[args!.provider as string] ?? []);
    }
    throw new Error(`Unexpected command: ${command}`);
  },
}));

const { ModelPopover } = await import('@/components/ModelPopover');

const modelCalls: string[] = [];
const effortCalls: string[] = [];
const closeCalls: boolean[] = [];

const render = (
  defId: string,
  rememberedModel = '',
  rememberedEffort = '',
) =>
  act(async () =>
    root.render(
      <ModelPopover
        def={providerFor(defId)!}
        rememberedModel={rememberedModel}
        rememberedEffort={rememberedEffort}
        placement='down'
        onModel={(v) => modelCalls.push(v)}
        onEffort={(v) => effortCalls.push(v)}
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
  await render('gemini-cli');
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
  await render('claude-code', 'sonnet', 'high');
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
  await render('opencode');
  let input = document.querySelector(
    'input[aria-label="OpenCode effort"]',
  ) as HTMLInputElement;
  expect(input).not.toBeNull();
  expect(input.disabled).toBe(true);
  expect(document.body.textContent).toContain('requires a model set');

  await render('opencode', 'openai/gpt-5.2', 'fast');
  input = document.querySelector(
    'input[aria-label="OpenCode effort"]',
  ) as HTMLInputElement;
  expect(input.disabled).toBe(false);
  expect(input.value).toBe('fast');
});

test('the model listbox commits through onModel', async () => {
  // A live list renders the listbox; a remembered model missing from the
  // list stays pinned as the first option so the pick never looks lost.
  await render('claude-code', 'stale-model');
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
  await render('claude-code', 'sonnet');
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

test('the CLI-default option is always present, even with a model remembered', async () => {
  // Revert path: once a model is picked the '' option must stay in the
  // listbox or there is no way back to the CLI default.
  await render('claude-code', 'sonnet');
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
  await render('openai');
  const box = document.querySelector(
    '[role="listbox"][aria-label="OpenAI model"]',
  )!;
  expect(box.querySelector('[role="option"]')!.textContent).toBe('Default');
});

test('clearing the free-text field commits the empty revert path', async () => {
  // `''` writes providers.models.<id>='' → model_for falls back to the
  // provider default — same destination as the select's `''` option, so
  // the input can't guard it out.
  await render('gemini-cli');
  const input = document.querySelector(
    'input[aria-label="Gemini CLI model"]',
  ) as HTMLInputElement;
  // React's input-value tracker only sees changes made through the
  // prototype setter, not a direct `input.value =`.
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
  await type('gemini-2.5-pro');
  await type('   ');
  await act(async () =>
    input.dispatchEvent(
      new win.Event('focusout', { bubbles: true }) as unknown as Event,
    ),
  );
  expect(modelCalls).toEqual(['']);
});
