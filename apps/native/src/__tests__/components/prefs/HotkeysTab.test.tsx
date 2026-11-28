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

const invokes: { command: string; args?: unknown }[] = [];
mock.module('@tauri-apps/api/core', () => ({
  convertFileSrc: (path: string) => path,
  invoke: (command: string, args?: unknown) => {
    invokes.push({ command, args });
    if (command === 'config_set') {
      return Promise.resolve({});
    }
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
  invokes.length = 0;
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

test('groups global and in-app hotkeys with descriptions', async () => {
  await act(async () => root.render(<HotkeysTab data={data} />));
  const text = host.textContent ?? '';
  const order = [
    'Global hotkeys',
    'Bring Marvis to front',
    'Start Listening',
    'In-app hotkeys',
    'Start / stop screen recording',
    'History',
    'Lock bar position',
    'Settings',
  ];
  let at = -1;
  for (const part of order) {
    const next = text.indexOf(part, at + 1);
    expect(next, `${part} should appear in order`).toBeGreaterThan(at);
    at = next;
  }
  for (const description of [
    'Raises and focuses the bar without opening the input.',
    'Starts a meeting transcription session.',
    'Starts or stops ambient screen recording.',
    'Opens the conversation history card.',
    'Prevents or allows dragging the bar.',
    'Opens Settings while the bar is active.',
    'Enter sends; Shift+Enter adds a line.',
    'Sends the Ask with the current screen frame.',
  ]) {
    expect(text).toContain(description);
  }
  expect(host.querySelectorAll('button[title="Click to rebind"]').length).toBe(5);
});

test('rebinding uses the physical key when macOS Option transforms key', async () => {
  await act(async () => root.render(<HotkeysTab data={data} />));
  const button = host.querySelectorAll<HTMLButtonElement>(
    'button[title="Click to rebind"]',
  )[2];
  await act(async () => button.click());
  await act(async () => {
    window.dispatchEvent(
      new window.KeyboardEvent('keydown', {
        key: '®',
        code: 'KeyR',
        metaKey: true,
        altKey: true,
        bubbles: true,
        cancelable: true,
      }),
    );
  });
  expect(invokes).toContainEqual({
    command: 'config_set',
    args: { key: 'hotkeys.toggle_capture', value: 'Cmd+Alt+R' },
  });
});
