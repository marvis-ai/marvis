/// <reference types="bun-types" />
import { afterEach, beforeEach, expect, mock, test } from 'bun:test';
import { GlobalWindow } from 'happy-dom';
import { act } from 'react';
import type { Config } from '@/lib/commands';
import type { PrefsData } from '@/components/prefs/types';

// A module-scope window lets react-dom import; each test re-seats the
// globals — other files' tests swap in their own GlobalWindow mid-suite.
// base-ui/floating-ui reach DOM constructors (HTMLElement, Node,
// requestAnimationFrame…) off the realm global, so the window's own
// props land on globalThis — Node's originals win the `in` check and
// stay put, window/document/navigator override explicitly below.
const seat = (w: GlobalWindow) => {
  const g = globalThis as Record<string, unknown>;
  for (const key of Object.getOwnPropertyNames(w)) {
    if (!(key in globalThis)) {
      g[key] = (w as unknown as Record<string, unknown>)[key];
    }
  }
  Object.assign(globalThis, {
    window: w,
    document: w.document,
    navigator: w.navigator,
    requestAnimationFrame: w.requestAnimationFrame.bind(w),
    cancelAnimationFrame: w.cancelAnimationFrame.bind(w),
    IS_REACT_ACT_ENVIRONMENT: true,
  });
};
let win = new GlobalWindow();
seat(win);
const { createRoot } = await import('react-dom/client');

// The Providers surface lazily fetches model lists on expand only —
// the deep-link render itself touches nothing; anything reaching the
// bridge is a contract break. AboutTab's `@tauri-apps/api/app` is
// mocked directly: its real module pulls `image.js`, which extends a
// `Resource` export sibling files' core mocks don't provide.
mock.module('@tauri-apps/api/core', () => ({
  convertFileSrc: (path: string) => path,
  transformCallback: () => 0,
  invoke: (command: string) => {
    if (command === 'model_list_available') return Promise.resolve([]);
    if (command === 'model_get_selected') return Promise.resolve(null);
    if (command === 'tools_status') return Promise.resolve({ tools: [] });
    if (command === 'config_get') return Promise.resolve({ mcp: { servers: [] } });
    if (command === 'mcp_status') return Promise.resolve({ servers: [] });
    throw new Error(`Unexpected command: ${command}`);
  },
}));
mock.module('@tauri-apps/api/app', () => ({
  getVersion: () => Promise.resolve('0.0.0-test'),
}));

const { SettingsMode } = await import('@/components/prefs/SettingsMode');

const config = {
  app: {
    onboarding_done: true,
    appearance: 'auto',
    accent: '',
    main_language: 'en',
  },
  providers: {
    order: ['openai', 'devin'],
    disabled: [],
    models: {},
    efforts: {},
  },
  compat: { name: '', base_url: '' },
  vision: { provider: '', models: {} },
} as unknown as Config;

const data = (section: string): PrefsData => ({
  status: { keys: [] },
  config,
  selected: null,
  section,
  agents: [],
  setStatus: () => {},
  setConfig: () => {},
  setSelected: () => {},
  setAgents: () => {},
});

const panels = () => host.querySelectorAll('[role="tabpanel"]');
const llmPanel = () => panels()[0] as HTMLElement;
const agentsPanel = () => panels()[1] as HTMLElement;

let host: HTMLDivElement;
let root: ReturnType<typeof createRoot>;
beforeEach(() => {
  win = new GlobalWindow();
  seat(win);
  host = document.createElement('div');
  document.body.appendChild(host);
  root = createRoot(host);
});
afterEach(async () => {
  await act(async () => root.unmount());
  host.remove();
});

test('section providers.agents lands the Providers tab on its agents sub-tab', async () => {
  await act(async () =>
    root.render(<SettingsMode data={data('providers.agents')} />),
  );
  // The Providers surface is the one up — its sub-tab panels exist.
  expect(agentsPanel().hasAttribute('hidden')).toBe(false);
  expect(llmPanel().hasAttribute('hidden')).toBe(true);
});

test('section providers.llm lands the Providers tab on its llm sub-tab', async () => {
  await act(async () =>
    root.render(<SettingsMode data={data('providers.llm')} />),
  );
  expect(llmPanel().hasAttribute('hidden')).toBe(false);
  expect(agentsPanel().hasAttribute('hidden')).toBe(true);
});

test('section tools lands the Tools tab', async () => {
  await act(async () =>
    root.render(<SettingsMode data={data('tools')} />),
  );
  // The nav button shares the label — the pane's h2 is the tell.
  expect(host.querySelector('h2')?.textContent).toBe('Tools');
});

test('an empty section keeps the default General tab', async () => {
  await act(async () => root.render(<SettingsMode data={data('')} />));
  // No Providers tabpanels mount — the deep-link effect stays inert.
  expect(panels()).toHaveLength(0);
  expect(host.textContent).toContain('General');
});

test('a section without a sub-tab clears a stale deep-link seed', async () => {
  await act(async () =>
    root.render(<SettingsMode data={data('providers.agents')} />),
  );
  expect(agentsPanel().hasAttribute('hidden')).toBe(false);
  const click = async (label: string) => {
    const btn = Array.from(host.querySelectorAll('nav button')).find(
      b => b.textContent === label,
    ) as HTMLButtonElement;
    await act(async () => btn.click());
  };
  // A later plain show carries no sub — the seed must clear so a
  // Providers remount lands the default LLM sub-tab, not the stale
  // agents link overriding the user's manual pick.
  await act(async () => root.render(<SettingsMode data={data('')} />));
  await click('General');
  await click('Providers');
  expect(llmPanel().hasAttribute('hidden')).toBe(false);
  expect(agentsPanel().hasAttribute('hidden')).toBe(true);
});
