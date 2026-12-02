/// <reference types="bun-types" />
import { afterEach, beforeEach, expect, mock, test } from 'bun:test';
import { GlobalWindow } from 'happy-dom';
import { act } from 'react';
import type { ToolInfo } from '@/lib/commands';

const win = new GlobalWindow();
Object.assign(globalThis, {
  window: win,
  document: win.document,
  navigator: win.navigator,
  IS_REACT_ACT_ENVIRONMENT: true,
});
const { createRoot } = await import('react-dom/client');

let tools: ToolInfo[] = [];
let statusCalls = 0;
const commands: (string | number | boolean | null)[][] = [];
const listeners = new Set<() => void>();
mock.module('@tauri-apps/api/core', () => ({
  convertFileSrc: (path: string) => path,
  invoke: (command: string, args?: Record<string, unknown>) => {
    if (command === 'tools_status') {
      statusCalls += 1;
      return Promise.resolve({ tools });
    }
    if (command === 'tool_set_disabled') {
      commands.push([
        'tool_set_disabled',
        args!.name as string,
        args!.disabled as boolean,
      ]);
      return Promise.resolve({});
    }
    if (command === 'tool_set_grant') {
      commands.push([
        'tool_set_grant',
        args!.name as string,
        args!.granted as boolean,
      ]);
      return Promise.resolve({});
    }
    if (command === 'config_get') {
      return Promise.resolve({ mcp: { servers: [] } });
    }
    if (command === 'mcp_status') {
      return Promise.resolve({ servers: [] });
    }
    throw new Error(`Unexpected command: ${command}`);
  },
}));
mock.module('@tauri-apps/api/event', () => ({
  listen: (_name: string, handler: (event: { payload: unknown }) => void) => {
    const emit = () => handler({ payload: {} });
    listeners.add(emit);
    return Promise.resolve(() => {
      listeners.delete(emit);
    });
  },
}));

const { ToolsTab } = await import('@/components/prefs/ToolsTab');

const tool = (over: Partial<ToolInfo>): ToolInfo => ({
  name: 'clipboard_read',
  description: 'Read the clipboard text.',
  parameters: {},
  enabled: true,
  granted: false,
  ...over,
});

let host: HTMLDivElement;
let root: ReturnType<typeof createRoot>;
beforeEach(() => {
  tools = [];
  statusCalls = 0;
  commands.length = 0;
  listeners.clear();
  host = document.createElement('div');
  document.body.appendChild(host);
  root = createRoot(host);
});
afterEach(async () => {
  await act(async () => root.unmount());
  host.remove();
});

test('renders catalog rows with switch state and the grant badge', async () => {
  tools = [
    tool({ name: 'clipboard_read', description: 'Read the clipboard.' }),
    tool({
      name: 'clipboard_write',
      description: 'Write the clipboard.',
      granted: true,
    }),
    tool({
      name: 'notify',
      description: 'Post a notification.',
      enabled: false,
    }),
  ];
  await act(async () => root.render(<ToolsTab />));
  expect(host.textContent).toContain('clipboard_read');
  expect(host.textContent).toContain('Read the clipboard.');
  expect(host.textContent).toContain('always allowed');
  // Enabled, granted, and disabled rows each carry their own switch state.
  const read = host.querySelector(
    'button[aria-label="Disable clipboard_read"]',
  );
  expect(read?.getAttribute('aria-checked')).toBe('true');
  const notify = host.querySelector('button[aria-label="Enable notify"]');
  expect(notify?.getAttribute('aria-checked')).toBe('false');
});

test('the enabled switch writes tool_set_disabled and flips locally', async () => {
  tools = [tool({ name: 'clipboard_read' })];
  await act(async () => root.render(<ToolsTab />));
  const sw = host.querySelector(
    'button[aria-label="Disable clipboard_read"]',
  ) as HTMLButtonElement;
  await act(async () => sw.click());
  await act(async () => Promise.resolve());
  expect(commands).toContainEqual(['tool_set_disabled', 'clipboard_read', true]);
  // The local patch re-renders without waiting on a refetch.
  const after = host.querySelector('button[aria-label="Enable clipboard_read"]');
  expect(after?.getAttribute('aria-checked')).toBe('false');
});

test('revoke writes tool_set_grant and drops the badge', async () => {
  tools = [tool({ name: 'clipboard_write', granted: true })];
  await act(async () => root.render(<ToolsTab />));
  const revoke = host.querySelector(
    'button[aria-label="Revoke clipboard_write"]',
  ) as HTMLButtonElement;
  await act(async () => revoke.click());
  await act(async () => Promise.resolve());
  expect(commands).toContainEqual(['tool_set_grant', 'clipboard_write', false]);
  expect(host.textContent).not.toContain('always allowed');
  expect(
    host.querySelector('button[aria-label="Revoke clipboard_write"]'),
  ).toBeNull();
});

test('config:changed refetches the catalog', async () => {
  tools = [tool({ name: 'clipboard_read' })];
  await act(async () => root.render(<ToolsTab />));
  expect(statusCalls).toBe(1);
  // The backend-side state moved — the broadcast triggers a resync read.
  tools = [tool({ name: 'notify', description: 'Post a notification.' })];
  for (const emit of listeners) emit();
  await act(async () => Promise.resolve());
  expect(statusCalls).toBe(2);
  expect(host.textContent).toContain('notify');
});

test('mcp rows carry a tag instead of the disable switch', async () => {
  tools = [
    tool({ name: 'clipboard_read' }),
    tool({
      name: 'mcp:filesystem:read_file',
      description: 'Read a file.',
      granted: true,
    }),
  ];
  await act(async () => root.render(<ToolsTab />));
  // The built-in keeps its switch; the MCP row shows the tag and no switch.
  expect(host.querySelector('button[aria-label="Disable clipboard_read"]')).toBeTruthy();
  expect(host.querySelector('button[aria-label="Disable mcp:filesystem:read_file"]')).toBeNull();
  expect(host.querySelector('button[aria-label="Enable mcp:filesystem:read_file"]')).toBeNull();
  expect(host.textContent).toContain('mcp');
  // The grant badge + revoke still render for the MCP row.
  expect(host.querySelector('button[aria-label="Revoke mcp:filesystem:read_file"]')).toBeTruthy();
});
