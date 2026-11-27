/// <reference types="bun-types" />
import { afterEach, beforeEach, expect, mock, test } from 'bun:test';
import { GlobalWindow } from 'happy-dom';
import { act } from 'react';
import type { Config, ModelSelection } from '@/lib/commands';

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

// The chip's popover self-fetches `model_list_available` on open; a pick
// writes `model_set_selected`, and "Execution settings" deep-links
// through `window_show_settings`. Anything else reaching the bridge is
// a contract break.
const calls: unknown[][] = [];
const lists: Record<string, { label: string; models: string[] }[]> = {
  devin: [{ label: '', models: ['devin-1', 'devin-mini'] }],
  openai: [{ label: '', models: ['gpt-4o', 'gpt-4o-mini'] }],
};
mock.module('@tauri-apps/api/core', () => ({
  convertFileSrc: (path: string) => path,
  // `@tauri-apps/api/event` (pulled in transitively) still resolves the
  // real core module's surface through this mock.
  transformCallback: () => 0,
  invoke: (command: string, args?: Record<string, unknown>) => {
    if (command === 'model_list_available') {
      return Promise.resolve(lists[args!.provider as string] ?? []);
    }
    if (command === 'model_set_selected') {
      calls.push(['model_set_selected', args!.provider, args!.model]);
      return Promise.resolve({
        provider: args!.provider,
        model: args!.model,
      });
    }
    if (command === 'provider_set_effort') return Promise.resolve(config);
    if (command === 'window_show_settings') {
      calls.push(['window_show_settings', args!.section]);
      return Promise.resolve();
    }
    throw new Error(`Unexpected command: ${command}`);
  },
}));

const { ModelChip } = await import('@/components/bar/ModelChip');

// `efforts` is intentionally absent — `skip_serializing_if` omits the
// whole table when empty, so this is the shape every pre-feature config
// takes on the wire.
const config = {
  providers: {
    order: [],
    disabled: [],
    models: { devin: 'devin-1', openai: 'gpt-4o' },
  },
  compat: { name: '', base_url: '' },
} as unknown as Config;

const devinSel: ModelSelection = { provider: 'devin', model: 'devin-1' };

const selections: (ModelSelection | null)[] = [];
const render = (selection: ModelSelection | null) =>
  act(async () =>
    root.render(
      <ModelChip
        selection={selection}
        config={config}
        onSelection={(s) => selections.push(s)}
        onConfig={() => {}}
      />,
    ),
  );

const chip = () => host.querySelector('button') as HTMLButtonElement;
const settingsLink = () =>
  [...document.querySelectorAll('button')].find(
    (b) => b.textContent === 'Execution settings',
  ) as HTMLButtonElement;

let host: HTMLDivElement;
let root: ReturnType<typeof createRoot>;
beforeEach(() => {
  calls.length = 0;
  selections.length = 0;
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

test('the chip labels provider · model; an empty chain reads No provider', async () => {
  await render(devinSel);
  expect(host.textContent).toContain('Devin · devin-1');
  expect(chip().disabled).toBe(false);

  await render(null);
  expect(host.textContent).toContain('No provider');
  // No selection means nothing to pop — the chip stays disabled.
  expect(chip().disabled).toBe(true);
});

test('click opens the popover; a pick fires model_set_selected', async () => {
  await render(devinSel);
  await act(async () => chip().click());
  const box = document.querySelector(
    '[role="listbox"][aria-label="Devin model"]',
  );
  expect(box).not.toBeNull();
  const opt = [...box!.querySelectorAll('[role="option"]')].find(
    (o) => o.textContent === 'devin-mini',
  )!;
  await act(async () =>
    opt.dispatchEvent(
      new win.MouseEvent('click', { bubbles: true }) as unknown as Event,
    ),
  );
  expect(calls).toContainEqual(['model_set_selected', 'devin', 'devin-mini']);
  // The resolved chain head is handed back to the bar.
  expect(selections).toEqual([{ provider: 'devin', model: 'devin-mini' }]);
  // A pick closes the popover.
  expect(
    document.querySelector('[role="listbox"][aria-label="Devin model"]'),
  ).toBeNull();
});

test('the popover still opens when providers.efforts is absent entirely', async () => {
  // Regression: `config?.providers.efforts[def.id]` used to TypeError on
  // exactly this config shape — the field is omitted when empty.
  await render(devinSel);
  await act(async () => chip().click());
  expect(
    document.querySelector('[role="listbox"][aria-label="Devin model"]'),
  ).not.toBeNull();
});

test('a cli selection deep-links Execution settings to providers.agents', async () => {
  await render(devinSel);
  await act(async () => chip().click());
  await act(async () => settingsLink().click());
  expect(calls).toContainEqual(['window_show_settings', 'providers.agents']);
});

test('an llm selection deep-links Execution settings to providers.llm', async () => {
  await render({ provider: 'openai', model: 'gpt-4o' });
  await act(async () => chip().click());
  await act(async () => settingsLink().click());
  expect(calls).toContainEqual(['window_show_settings', 'providers.llm']);
});
