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
let writeError: string | null = null;
/** One-shot deferral gates for the race-condition regressions: armed
 *  with a pending promise, the matching branch's resolution waits on it
 *  and the gate is consumed (capture-and-null) on first use. */
let configGetGate: Promise<void> | null = null;
let writeGate: Promise<void> | null = null;
const invocations: [string, unknown][] = [];
const listeners = new Set<() => void>();

/** The payload serde actually emits — `skip_serializing_if` drops every
 *  empty vec/map, so `servers` is absent with no rows and `args`/`env`
 *  are absent on rows that don't use them, and `disabled` is absent
 *  unless true (`is_false`). Mocks that hand back fully-populated keys
 *  hide the omission crashes this suite guards. */
const wireMcp = (rows: McpServerPref[]) => {
  if (rows.length === 0) return {};
  return {
    servers: rows.map((s) => {
      const row: Record<string, unknown> = { name: s.name, command: s.command };
      if (s.args && s.args.length > 0) row.args = s.args;
      if (s.env && Object.keys(s.env).length > 0) row.env = s.env;
      if (s.disabled) row.disabled = true;
      return row;
    }),
  };
};

mock.module('@tauri-apps/api/core', () => ({
  convertFileSrc: (path: string) => path,
  invoke: (command: string, args?: Record<string, unknown>) => {
    if (command === 'config_get') {
      if (configGetGate) {
        const gate = configGetGate;
        configGetGate = null;
        return gate.then(() => ({ mcp: wireMcp(servers) }));
      }
      return Promise.resolve({ mcp: wireMcp(servers) });
    }
    if (command === 'config_set') {
      invocations.push(['config_set', args]);
      if (writeError) {
        const err = writeError;
        writeError = null;
        return Promise.reject(err);
      }
      if (args!.key === 'mcp.servers') {
        servers = args!.value as McpServerPref[];
      }
      if (writeGate) {
        const gate = writeGate;
        writeGate = null;
        return gate.then(() => ({ mcp: wireMcp(servers) }));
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
  writeError = null;
  configGetGate = null;
  writeGate = null;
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

/** Native setter + happy-dom Event — the exact MemoryTab.test.tsx
 *  pattern (`win.HTMLInputElement` — the bare globals don't exist in
 *  these tests): the patched React setter would update the input's
 *  value tracker and swallow the synthetic change. */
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

const clickButton = async (text: string) => {
  const button = Array.from(host.querySelectorAll('button')).find(
    (b) => b.textContent === text,
  ) as HTMLButtonElement;
  expect(button).toBeTruthy();
  await act(async () => button.click());
};

const jsonToggle = () =>
  Array.from(host.querySelectorAll('button')).find(
    (b) => b.textContent === 'JSON',
  ) as HTMLButtonElement;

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

test('removing the server being edited writes the filtered list and closes the editor', async () => {
  servers = [
    { name: 'filesystem', command: 'npx', args: [], env: {} },
    { name: 'other', command: 'x', args: [], env: {} },
  ];
  await act(async () => root.render(<McpSection />));
  const edit = Array.from(host.querySelectorAll('button')).find(
    (b) => b.textContent === 'Edit',
  ) as HTMLButtonElement;
  await act(async () => edit.click());
  expect(host.querySelector('[data-mcp-editor]')).not.toBeNull();
  expect(jsonToggle().disabled).toBe(true);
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
  expect(host.querySelector('[data-mcp-editor]')).toBeNull();
  expect(jsonToggle().disabled).toBe(false);
});

test('the editor parses args lines and KEY=VALUE env into the write', async () => {
  await act(async () => root.render(<McpSection />));
  const addButton = Array.from(host.querySelectorAll('button')).find(
    (b) => b.textContent === 'Add server',
  ) as HTMLButtonElement;
  await act(async () => addButton.click());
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

test('the JSON toggle serializes the confirmed list into the textarea', async () => {
  servers = [{ name: 'fs', command: 'npx', args: ['-y', 's'], env: { K: 'v' } }];
  await act(async () => root.render(<McpSection />));
  await clickButton('JSON');
  const textarea = host.querySelector(
    '[aria-label="MCP servers JSON"]',
  ) as HTMLTextAreaElement;
  expect(textarea).toBeTruthy();
  expect(JSON.parse(textarea.value)).toEqual({
    mcpServers: { fs: { command: 'npx', args: ['-y', 's'], env: { K: 'v' } } },
  });
});

test('pasting a provider snippet writes the parsed rows and returns to form mode', async () => {
  await act(async () => root.render(<McpSection />));
  await clickButton('JSON');
  const snippet = JSON.stringify(
    {
      mcpServers: {
        filesystem: {
          command: 'npx',
          args: ['-y', '@modelcontextprotocol/server-filesystem', '/tmp'],
        },
      },
    },
    null,
    2,
  );
  await set('MCP servers JSON', snippet);
  await clickButton('Save');
  await act(async () => Promise.resolve());
  const write = invocations.find(([c]) => c === 'config_set');
  expect(write).toBeTruthy();
  const args = write![1] as { key: string; value: McpServerPref[] };
  expect(args.key).toBe('mcp.servers');
  expect(args.value).toEqual([
    {
      name: 'filesystem',
      command: 'npx',
      args: ['-y', '@modelcontextprotocol/server-filesystem', '/tmp'],
      env: {},
    },
  ]);
  // Success exits JSON mode — the row renders in the form list.
  expect(host.querySelector('[aria-label="MCP servers JSON"]')).toBeNull();
  expect(host.textContent).toContain('filesystem');
});

test('malformed JSON shows the error, writes nothing, and stays in JSON mode', async () => {
  await act(async () => root.render(<McpSection />));
  await clickButton('JSON');
  await set('MCP servers JSON', '{nope');
  await clickButton('Save');
  await act(async () => Promise.resolve());
  expect(host.textContent).toContain('Invalid JSON');
  expect(invocations.some(([c]) => c === 'config_set')).toBe(false);
  expect(host.querySelector('[aria-label="MCP servers JSON"]')).toBeTruthy();
});

test('a server-side rejection surfaces the error and keeps the draft', async () => {
  await act(async () => root.render(<McpSection />));
  await clickButton('JSON');
  const draft = JSON.stringify({ mcpServers: { BAD: { command: 'x' } } });
  await set('MCP servers JSON', draft);
  writeError = 'invalid mcp server name "BAD" — 1–32 chars of a-z, 0-9, \'-\'';
  await clickButton('Save');
  await act(async () => Promise.resolve());
  expect(host.textContent).toContain('invalid mcp server name');
  const textarea = host.querySelector(
    '[aria-label="MCP servers JSON"]',
  ) as HTMLTextAreaElement;
  expect(textarea).toBeTruthy();
  expect(textarea.value).toBe(draft);
});

test('Cancel discards the draft and returns to form mode unchanged', async () => {
  servers = [{ name: 'fs', command: 'npx', args: [], env: {} }];
  await act(async () => root.render(<McpSection />));
  await clickButton('JSON');
  await set('MCP servers JSON', '{"mcpServers":{}}');
  await clickButton('Cancel');
  expect(invocations.some(([c]) => c === 'config_set')).toBe(false);
  expect(host.querySelector('[aria-label="MCP servers JSON"]')).toBeNull();
  expect(host.textContent).toContain('fs');
});

test('a config-changed event while editing does not clobber the draft', async () => {
  servers = [{ name: 'fs', command: 'npx', args: [], env: {} }];
  await act(async () => root.render(<McpSection />));
  await clickButton('JSON');
  await set('MCP servers JSON', '{"mcpServers":{}}');
  servers = [{ name: 'other', command: 'x', args: [], env: {} }];
  await act(async () => listeners.forEach((l) => l()));
  const textarea = host.querySelector(
    '[aria-label="MCP servers JSON"]',
  ) as HTMLTextAreaElement;
  expect(textarea.value).toBe('{"mcpServers":{}}');
});

test('the JSON toggle is disabled while a form edit is open', async () => {
  await act(async () => root.render(<McpSection />));
  expect(jsonToggle().disabled).toBe(false);
  // Open the form-mode Add-server editor (the bottom row's button).
  const add = Array.from(host.querySelectorAll('button')).find(
    (b) => b.textContent === 'Add server' && !b.closest('[data-mcp-editor]'),
  ) as HTMLButtonElement;
  await act(async () => add.click());
  expect(jsonToggle().disabled).toBe(true);
});

test('the JSON toggle stays disabled until the first config load lands', async () => {
  // F1 regression: entering JSON mode before `config_get` resolves would
  // snapshot an empty confirmed list — saving it would wipe the real
  // servers — so the toggle gates on the first load.
  let resolve!: () => void;
  configGetGate = new Promise<void>((r) => {
    resolve = r;
  });
  await act(async () => root.render(<McpSection />));
  expect(jsonToggle().disabled).toBe(true);
  resolve();
  await act(async () => Promise.resolve());
  await act(async () => Promise.resolve());
  expect(jsonToggle().disabled).toBe(false);
});

test('the JSON toggle is disabled while a removal write is in flight', async () => {
  // F2 regression: removal writes are serialized but never blocked JSON
  // entry — a snapshot taken mid-write still held the removed row, and
  // saving it resurrected the row as an absolute replacement.
  servers = [
    { name: 'filesystem', command: 'npx', args: [], env: {} },
    { name: 'other', command: 'x', args: [], env: {} },
  ];
  await act(async () => root.render(<McpSection />));
  expect(jsonToggle().disabled).toBe(false);
  let resolve!: () => void;
  writeGate = new Promise<void>((r) => {
    resolve = r;
  });
  const trash = host.querySelector(
    'button[aria-label="Remove filesystem"]',
  ) as HTMLButtonElement;
  await act(async () => trash.click());
  expect(jsonToggle().disabled).toBe(true);
  resolve();
  await act(async () => Promise.resolve());
  await act(async () => Promise.resolve());
  expect(jsonToggle().disabled).toBe(false);
});

test('saving JSON disables the controls until the write settles', async () => {
  // F3 regression: the write fired while the textarea and Save/Cancel
  // stayed live — cancelling away or re-editing meant the settling
  // write's mode switch or error landed in the wrong context.
  servers = [{ name: 'fs', command: 'npx', args: [], env: {} }];
  await act(async () => root.render(<McpSection />));
  await clickButton('JSON');
  let resolve!: () => void;
  writeGate = new Promise<void>((r) => {
    resolve = r;
  });
  const snippet = JSON.stringify({
    mcpServers: { replacement: { command: 'x' } },
  });
  await set('MCP servers JSON', snippet);
  await clickButton('Save');
  const textarea = host.querySelector(
    '[aria-label="MCP servers JSON"]',
  ) as HTMLTextAreaElement;
  expect(textarea).toBeTruthy();
  expect(textarea.disabled).toBe(true);
  const cancel = Array.from(host.querySelectorAll('button')).find(
    (b) => b.textContent === 'Cancel',
  ) as HTMLButtonElement;
  const save = Array.from(host.querySelectorAll('button')).find(
    (b) => b.textContent === 'Save',
  ) as HTMLButtonElement;
  expect(cancel.disabled).toBe(true);
  expect(save.disabled).toBe(true);
  resolve();
  await act(async () => Promise.resolve());
  await act(async () => Promise.resolve());
  // The settled write exits to form mode showing the written rows.
  expect(host.querySelector('[aria-label="MCP servers JSON"]')).toBeNull();
  expect(host.textContent).toContain('replacement');
});

test('the row switch writes the toggled disabled flag', async () => {
  servers = [{ name: 'fs', command: 'npx', args: [], env: {} }];
  await act(async () => root.render(<McpSection />));
  const toggle = host.querySelector('button[role="switch"]') as HTMLButtonElement;
  expect(toggle).toBeTruthy();
  expect(toggle.getAttribute('aria-checked')).toBe('true'); // live by default
  await act(async () => toggle.click());
  await act(async () => Promise.resolve());
  const write = invocations.find(([c]) => c === 'config_set');
  const args = write![1] as { value: McpServerPref[] };
  expect(args.value[0].disabled).toBe(true);
});

test('a disabled row renders the disabled state line and an off switch', async () => {
  servers = [{ name: 'fs', command: 'npx', args: [], env: {}, disabled: true }];
  status = [
    { name: 'fs', command: 'npx', args: [], state: 'disabled', error: null, tools: [] },
  ];
  await act(async () => root.render(<McpSection />));
  expect(host.textContent).toContain('disabled');
  const toggle = host.querySelector('button[role="switch"]') as HTMLButtonElement;
  expect(toggle.getAttribute('aria-checked')).toBe('false');
});

test('editing a disabled row in the form preserves the flag', async () => {
  servers = [{ name: 'fs', command: 'npx', args: [], env: {}, disabled: true }];
  await act(async () => root.render(<McpSection />));
  const edit = Array.from(host.querySelectorAll('button')).find(
    (b) => b.textContent === 'Edit',
  ) as HTMLButtonElement;
  await act(async () => edit.click());
  await set('Server command', 'uvx');
  const save = Array.from(host.querySelectorAll('button')).find(
    (b) => b.textContent === 'Save' && b.closest('[data-mcp-editor]'),
  ) as HTMLButtonElement;
  await act(async () => save.click());
  await act(async () => Promise.resolve());
  const write = invocations.find(([c]) => c === 'config_set');
  const args = write![1] as { value: McpServerPref[] };
  expect(args.value[0].command).toBe('uvx');
  expect(args.value[0].disabled).toBe(true);
});

test('json mode round-trips the disabled flag', async () => {
  servers = [{ name: 'fs', command: 'npx', args: [], env: {}, disabled: true }];
  await act(async () => root.render(<McpSection />));
  await clickButton('JSON');
  const textarea = host.querySelector('[aria-label="MCP servers JSON"]') as HTMLTextAreaElement;
  expect(JSON.parse(textarea.value).mcpServers.fs.disabled).toBe(true);
});

test('editing a server renders the editor inline under its row, not the bottom slot', async () => {
  servers = [
    { name: 'alpha', command: 'npx', args: [], env: {} },
    { name: 'beta', command: 'uvx', args: [], env: {} },
  ];
  await act(async () => root.render(<McpSection />));
  // Rows render in order — the first Edit button belongs to alpha.
  const firstEdit = Array.from(host.querySelectorAll('button')).find((b) => b.textContent === 'Edit') as HTMLButtonElement;
  await act(async () => firstEdit.click());
  const editor = host.querySelector('[data-mcp-editor]') as HTMLElement;
  expect(editor).toBeTruthy();
  // Inline placement: the editor sits inside the same row wrapper as alpha's
  // row — its parent chain contains the alpha label before any beta row.
  const wrapper = editor.parentElement;
  expect(wrapper?.textContent).toContain('alpha');
  expect(wrapper?.textContent).not.toContain('beta');
  // And the bottom New server row is visible at the same time.
  expect(host.textContent).toContain('New server');
});

/** The exact interleaving the review caught: the row list (and its
 *  switch) stays live while the form editor is open below it, so Edit
 *  → toggle → Save is a real user path. The save must carry the row's
 *  disabled state at WRITE time — after the queued toggle write lands —
 *  never the snapshot from when Edit was clicked. */
const editToggleSave = async () => {
  const edit = Array.from(host.querySelectorAll('button')).find(
    (b) => b.textContent === 'Edit',
  ) as HTMLButtonElement;
  await act(async () => edit.click());
  // The editor is open — the row switch is still rendered and enabled.
  const toggle = host.querySelector('button[role="switch"]') as HTMLButtonElement;
  expect(toggle).toBeTruthy();
  expect(toggle.disabled).toBe(false);
  await act(async () => toggle.click());
  await act(async () => Promise.resolve());
  const save = Array.from(host.querySelectorAll('button')).find(
    (b) => b.textContent === 'Save' && b.closest('[data-mcp-editor]'),
  ) as HTMLButtonElement;
  await act(async () => save.click());
  await act(async () => Promise.resolve());
  await act(async () => Promise.resolve());
  return invocations.filter(([c]) => c === 'config_set');
};

test('a form save after a mid-edit disable toggle writes the live disabled state, not the Edit-time snapshot', async () => {
  servers = [{ name: 'fs', command: 'npx', args: [], env: {} }];
  await act(async () => root.render(<McpSection />));
  const writes = await editToggleSave();
  // First the switch's own write, then the form save.
  expect(writes).toHaveLength(2);
  const toggleArgs = writes[0][1] as { value: McpServerPref[] };
  expect(toggleArgs.value[0].disabled).toBe(true);
  // The save must not resurrect the live-at-Edit-time snapshot — the
  // user deliberately disabled the row after opening the editor.
  const saveArgs = writes[1][1] as { value: McpServerPref[] };
  expect(saveArgs.value[0].name).toBe('fs');
  expect(saveArgs.value[0].disabled).toBe(true);
});

test('a form save after a mid-edit re-enable omits the disabled key entirely', async () => {
  // The other direction of the same interleaving: the row starts
  // disabled, the user re-enables it with the editor open, then saves.
  // Absent means live — the key must not come back from the stale draft.
  servers = [{ name: 'fs', command: 'npx', args: [], env: {}, disabled: true }];
  await act(async () => root.render(<McpSection />));
  const writes = await editToggleSave();
  expect(writes).toHaveLength(2);
  const toggleArgs = writes[0][1] as { value: McpServerPref[] };
  expect('disabled' in toggleArgs.value[0]).toBe(false);
  const saveArgs = writes[1][1] as { value: McpServerPref[] };
  expect(saveArgs.value[0].name).toBe('fs');
  expect('disabled' in saveArgs.value[0]).toBe(false);
});
