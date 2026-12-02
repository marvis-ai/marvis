/// <reference types="bun-types" />
import { afterEach, beforeEach, expect, jest, mock, test } from 'bun:test';
import { GlobalWindow } from 'happy-dom';
import { act } from 'react';
import type { Config } from '@/lib/commands';

// Same harness as the component tests — a module-scope window lets
// react-dom import; each test re-seats the globals.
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

// Per-test invoke behavior: the mock delegates to a re-seatable handler
// so one test can wedge a single command while the rest resolve.
let invokeHandler: (command: string) => Promise<unknown> = () => {
  throw new Error('invokeHandler not seeded');
};
mock.module('@tauri-apps/api/core', () => ({
  convertFileSrc: (path: string) => path,
  invoke: (command: string) => invokeHandler(command),
}));
mock.module('@tauri-apps/api/event', () => ({
  listen: () => Promise.resolve(() => {}),
}));
mock.module('@tauri-apps/api/window', () => ({
  getCurrentWindow: () => ({ setTitle: () => Promise.resolve() }),
}));
mock.module('@tauri-apps/api/app', () => ({
  getVersion: () => Promise.resolve('0.0.0-test'),
}));

const { default: Prefs } = await import('@/views/Prefs');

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

// Benign resolutions for the bootstrap five plus the surfaces the
// settings mode lazily touches on mount.
const resolveBoot = (command: string): Promise<unknown> => {
  if (command === 'prefs_mode') {
    return Promise.resolve({ mode: 'settings', section: '' });
  }
  if (command === 'keystore_status') return Promise.resolve({ keys: [] });
  if (command === 'config_get') return Promise.resolve(config);
  if (command === 'model_get_selected') return Promise.resolve(null);
  if (command === 'agents_status') return Promise.resolve([]);
  if (command === 'model_list_available') return Promise.resolve([]);
  if (command === 'tools_status') return Promise.resolve({ tools: [] });
  if (command === 'mcp_status') return Promise.resolve({ servers: [] });
  return Promise.resolve(null);
};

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
  jest.useRealTimers();
  await act(async () => root.unmount());
  host.remove();
});

test('a bootstrap invoke that never resolves surfaces a named failure instead of blanking forever', async () => {
  jest.useFakeTimers();
  invokeHandler = (command) => {
    // The wedged-command failure mode: the bridge never answers.
    if (command === 'keystore_status') return new Promise(() => {});
    return resolveBoot(command);
  };
  await act(async () => root.render(<Prefs />));
  // Before the deadline the shell is still silent — the control half of
  // the regression: nothing has surfaced yet.
  expect(host.textContent).not.toContain('Failed to load');
  await act(async () => {
    jest.advanceTimersByTime(8100);
  });
  // Past the deadline the retry surface names the wedged command —
  // before the fix this window stayed blank glass forever.
  expect(host.textContent).toContain('keystore_status timed out');
});

test('a rejecting bootstrap invoke surfaces the failure detail on the retry card', async () => {
  invokeHandler = (command) => {
    if (command === 'config_get') return Promise.reject(new Error('nope'));
    return resolveBoot(command);
  };
  await act(async () => root.render(<Prefs />));
  expect(host.textContent).toContain('Failed to load');
});

test('a healthy bootstrap lands the settings mode', async () => {
  invokeHandler = resolveBoot;
  await act(async () => root.render(<Prefs />));
  expect(host.textContent).toContain('General');
  expect(host.textContent).not.toContain('Failed to load');
});
