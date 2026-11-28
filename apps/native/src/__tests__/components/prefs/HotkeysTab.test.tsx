/// <reference types="bun-types" />
import { afterEach, beforeEach, expect, mock, test } from 'bun:test';
import { GlobalWindow } from 'happy-dom';
import { act } from 'react';
import type { Config } from '@/lib/commands';
import type { PrefsData } from '@/components/prefs/types';

const win = new GlobalWindow();
Object.assign(globalThis, {
  window: win,
  document: win.document,
  navigator: win.navigator,
  IS_REACT_ACT_ENVIRONMENT: true,
});
const { createRoot } = await import('react-dom/client');

mock.module('@tauri-apps/api/core', () => ({
  convertFileSrc: (path: string) => path,
  invoke: (command: string) => {
    throw new Error(`Unexpected command: ${command}`);
  },
}));

const { HotkeysTab } = await import('@/components/prefs/HotkeysTab');

const config = {
  hotkeys: {
    bring_to_front: 'CmdOrCtrl+Alt+Space',
    toggle_capture: 'CmdOrCtrl+Alt+R',
    start_listen: 'CmdOrCtrl+Alt+T',
    show_history: 'CmdOrCtrl+Alt+H',
    toggle_lock: 'CmdOrCtrl+Shift+L',
  },
} as unknown as Config;

const data: PrefsData = {
  status: { keys: [] },
  config,
  selected: null,
  section: '',
  agents: [],
  setStatus: () => {},
  setConfig: () => {},
  setSelected: () => {},
  setAgents: () => {},
};

let host: HTMLDivElement;
let root: ReturnType<typeof createRoot>;
beforeEach(() => {
  host = document.createElement('div');
  document.body.appendChild(host);
  root = createRoot(host);
});
afterEach(async () => {
  await act(async () => root.unmount());
  host.remove();
});

test('shows bring-to-front instead of the retired start-conversation hotkey', async () => {
  await act(async () => root.render(<HotkeysTab data={data} />));
  expect(host.textContent).toContain('Bring Marvis to front');
  expect(host.textContent).not.toContain('Start conversation');
});
