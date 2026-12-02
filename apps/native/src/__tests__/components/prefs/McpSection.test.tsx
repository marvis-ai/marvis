/// <reference types="bun-types" />
import { afterEach, beforeEach, expect, mock, test } from 'bun:test';
import { GlobalWindow } from 'happy-dom';
import { act } from 'react';
import type { McpServerPref, McpServerStatus } from '@/lib/commands';

const win = new GlobalWindow();
Object.assign(globalThis, {
  window: win,
  document: win.document,
  navigator: win.navigator,
  IS_REACT_ACT_ENVIRONMENT: true,
});
const { createRoot } = await import('react-dom/client');

let servers: McpServerPref[] = [];
let status: McpServerStatus[] = [];
const invocations: [string, unknown][] = [];
const listeners = new Set<() => void>();

/** The payload serde actually emits — `skip_serializing_if` drops every
 *  empty vec/map, so `servers` is absent with no rows and `args`/`env`
 *  are absent on rows that don't use them. Mocks that hand back
 *  fully-populated keys hide the omission crashes this suite guards. */
const wireMcp = (rows: McpServerPref[]) => {
  if (rows.length === 0) return {};
  return {
    servers: rows.map((s) => {
      const row: Record<string, unknown> = { name: s.name, command: s.command };
      if (s.args && s.args.length > 0) row.args = s.args;
      if (s.env && Object.keys(s.env).length > 0) row.env = s.env;
      return row;
    }),
  };
};

mock.module('@tauri-apps/api/core', () => ({
  convertFileSrc: (path: string) => path,
  invoke: (command: string, args?: Record<string, unknown>) => {
    if (command === 'config_get') {
      return Promise.resolve({ mcp: wireMcp(servers) });
    }
    if (command === 'config_set') {
      invocations.push(['config_set', args]);
      if (args!.key === 'mcp.servers') {
        servers = args!.value as McpServerPref[];
      }
      return Promise.resolve({ mcp: wireMcp(servers) });
    }
    if (command === 'mcp_status') {
      return Promise.resolve({ servers: status });
    }
    if (command === 'mcp_reload') {
      invocations.push(['mcp_reload', args]);
      return Promise.resolve({ servers: status });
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

const { McpSection } = await import('@/components/prefs/McpSection');

const aliveRow: McpServerStatus = {
  name: 'filesystem',
  command: 'npx',
  args: ['-y', '@modelcontextprotocol/server-filesystem', '/tmp'],
  state: 'alive',
  error: null,
  tools: [
    { name: 'mcp:filesystem:read_file', description: 'Read a file.', granted: false },
    { name: 'mcp:filesystem:write_file', description: 'Write a file.', granted: true },
  ],
};

let host: HTMLDivElement;
let root: ReturnType<typeof createRoot>;
beforeEach(() => {
  servers = [];
  status = [];
  invocations.length = 0;
  listeners.clear();
  host = document.createElement('div');
  document.body.appendChild(host);
  root = createRoot(host);
});
afterEach(async () => {
  await act(async () => root.unmount());
  host.remove();
});

test('an empty [mcp] table — no servers key on the wire — renders the empty state instead of crashing', async () => {
  // The blank-settings regression: serde omits `servers` when empty,
  // servers state went undefined, `.map` threw in render, and with no
  // error boundary React unmounted the whole window tree.
  servers = [];
  await act(async () => root.render(<McpSection />));
  expect(host.textContent).toContain('No MCP servers configured');
});

test('server rows without args/env keys on the wire render their command line', async () => {
  // Rows that use no args/env arrive without those keys at all — the
  // command line must not spread undefined.
  servers = [{ name: 'bare', command: 'mcp-server', args: [], env: {} }];
  await act(async () => root.render(<McpSection />));
  expect(host.textContent).toContain('bare');
  expect(host.textContent).toContain('mcp-server');
});

test('server rows render command, state, and tool visibility', async () => {
  servers = [
    { name: 'filesystem', command: 'npx', args: ['-y', 'fs-server'], env: {} },
    { name: 'broken', command: 'nope', args: [], env: {} },
  ];
  status = [
    aliveRow,
    {
      name: 'broken',
      command: 'nope',
      args: [],
      state: 'dead',
      error: 'spawn "nope": No such file or directory',
      tools: [],
    },
  ];
  await act(async () => root.render(<McpSection />));
  expect(host.textContent).toContain('filesystem');
  expect(host.textContent).toContain('npx -y fs-server');
  expect(host.textContent).toContain('2 tools');
  // Connected-tools visibility: names render under the server.
  expect(host.textContent).toContain('mcp:filesystem:read_file');
  // The dead server shows its error honestly.
  expect(host.textContent).toContain('dead');
  expect(host.textContent).toContain('No such file or directory');
});

test('a never-spawned server reads as not started', async () => {
  servers = [{ name: 'lazy', command: 'npx', args: [], env: {} }];
  status = [
    { name: 'lazy', command: 'npx', args: [], state: 'not_spawned', error: null, tools: [] },
  ];
  await act(async () => root.render(<McpSection />));
  expect(host.textContent).toContain('not started');
});

test('removing a server writes the filtered list', async () => {
  servers = [
    { name: 'filesystem', command: 'npx', args: [], env: {} },
    { name: 'other', command: 'x', args: [], env: {} },
  ];
  await act(async () => root.render(<McpSection />));
  const trash = host.querySelector(
    'button[aria-label="Remove filesystem"]',
  ) as HTMLButtonElement;
  await act(async () => trash.click());
  await act(async () => Promise.resolve());
  const write = invocations.find(([c]) => c === 'config_set');
  expect(write).toBeTruthy();
  const args = write![1] as { key: string; value: McpServerPref[] };
  expect(args.key).toBe('mcp.servers');
  expect(args.value.map((s) => s.name)).toEqual(['other']);
});

test('the editor parses args lines and KEY=VALUE env into the write', async () => {
  await act(async () => root.render(<McpSection />));
  const addButton = Array.from(host.querySelectorAll('button')).find(
    (b) => b.textContent === 'Add server',
  ) as HTMLButtonElement;
  await act(async () => addButton.click());
  // Native setter + happy-dom Event — the exact MemoryTab.test.tsx
  // pattern (`win.HTMLInputElement` — the bare globals don't exist in
  // these tests): the patched React setter would update the input's
  // value tracker and swallow the synthetic change.
  const set = async (label: string, value: string) => {
    const field = host.querySelector(`[aria-label="${label}"]`) as
      | HTMLInputElement
      | HTMLTextAreaElement;
    expect(field).toBeTruthy();
    const proto =
      field.tagName === 'TEXTAREA'
        ? win.HTMLTextAreaElement.prototype
        : win.HTMLInputElement.prototype;
    Object.getOwnPropertyDescriptor(proto, 'value')!.set!.call(field, value);
    await act(async () =>
      field.dispatchEvent(new win.Event('input', { bubbles: true }) as unknown as Event),
    );
  };
  await set('Server name', 'filesystem');
  await set('Server command', 'npx');
  await set('Server args', '-y\n@modelcontextprotocol/server-filesystem\n/tmp');
  await set('Server env', 'LOG_LEVEL=error\nDEBUG=1');
  const save = Array.from(host.querySelectorAll('button')).find(
    (b) => b.textContent === 'Add server' && b.closest('[data-mcp-editor]'),
  ) as HTMLButtonElement;
  await act(async () => save.click());
  await act(async () => Promise.resolve());
  const write = invocations.find(([c]) => c === 'config_set');
  expect(write).toBeTruthy();
  const args = write![1] as { value: McpServerPref[] };
  expect(args.value).toHaveLength(1);
  expect(args.value[0].name).toBe('filesystem');
  expect(args.value[0].command).toBe('npx');
  expect(args.value[0].args).toEqual(['-y', '@modelcontextprotocol/server-filesystem', '/tmp']);
  expect(args.value[0].env).toEqual({ LOG_LEVEL: 'error', DEBUG: '1' });
});

test('reload invokes mcp_reload and swaps state in', async () => {
  servers = [{ name: 'filesystem', command: 'npx', args: [], env: {} }];
  status = [aliveRow];
  await act(async () => root.render(<McpSection />));
  const reload = host.querySelector(
    'button[aria-label="Reload MCP servers"]',
  ) as HTMLButtonElement;
  await act(async () => reload.click());
  await act(async () => Promise.resolve());
  expect(invocations.some(([c]) => c === 'mcp_reload')).toBe(true);
});
