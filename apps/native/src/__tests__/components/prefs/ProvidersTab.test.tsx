/// <reference types="bun-types" />
import { afterEach, beforeEach, expect, mock, test } from 'bun:test';
import { GlobalWindow } from 'happy-dom';
import { act } from 'react';
import type { AgentStatus, Config } from '@/lib/commands';
import type { PrefsData } from '@/components/prefs/types';
import { PROVIDERS } from '@/lib/providers';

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

const calls: unknown[][] = [];
mock.module('@tauri-apps/api/core', () => ({
  convertFileSrc: (path: string) => path,
  // `@tauri-apps/api/event` (pulled in transitively by lib/commands)
  // still resolves the real core module's surface through this mock.
  transformCallback: () => 0,
  invoke: (command: string, args?: Record<string, unknown>) => {
    if (command === 'providers_reorder') {
      calls.push(['providers_reorder', args!.order]);
      return Promise.resolve(config);
    }
    if (command === 'provider_set_enabled') return Promise.resolve(config);
    if (command === 'agents_status') {
      calls.push(['agents_status']);
      return Promise.resolve(rescanRows);
    }
    if (command === 'model_get_selected')
      return Promise.resolve({ provider: 'openai', model: 'gpt-4o' });
    if (command === 'model_list_available') return Promise.resolve([]);
    throw new Error(`Unexpected command: ${command}`);
  },
}));

const { ProvidersTab } = await import('@/components/prefs/ProvidersTab');

const config = {
  providers: {
    // Interleaved on purpose — the sub-tabs split it by group.
    order: ['openai', 'devin', 'codex', 'ollama'],
    disabled: [],
    models: {},
    efforts: {},
  },
  compat: { name: '', base_url: '' },
} as unknown as Config;

const agentRow = (id: string): AgentStatus => ({
  id,
  installed: false,
  resolved_path: '',
  version: '',
  auth_hint: '',
  workdir: '',
});
const agentRows = PROVIDERS.filter((d) => d.cli).map((d) => agentRow(d.id));
const rescanRows = [agentRow('devin')];

const agentWrites: AgentStatus[][] = [];
const data: PrefsData = {
  status: { keys: [] },
  config,
  selected: { provider: 'openai', model: 'gpt-4o' },
  section: '',
  agents: agentRows,
  setStatus: () => {},
  setConfig: () => {},
  setSelected: () => {},
  setAgents: (a) => agentWrites.push(a),
};

const panels = () => host.querySelectorAll('[role="tabpanel"]');
const llmPanel = () => panels()[0] as HTMLElement;
const agentsPanel = () => panels()[1] as HTMLElement;
/** The drag grip's aria-label carries the provider's display name. */
const rowOrder = (panel: HTMLElement) =>
  [...panel.querySelectorAll('[data-prov-row]')].map(
    (row) =>
      row
        .querySelector('span[aria-label^="Reorder"]')
        ?.getAttribute('aria-label') ?? '',
  );
const button = (panel: HTMLElement, text: string) =>
  [...panel.querySelectorAll('button')].find(
    (b) => b.textContent === text,
  ) as HTMLButtonElement;

let host: HTMLDivElement;
let root: ReturnType<typeof createRoot>;
beforeEach(() => {
  calls.length = 0;
  agentWrites.length = 0;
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

test('llm and agents tabs split the flat order by group', async () => {
  await act(async () => root.render(<ProvidersTab data={data} />));
  // llmDefs = the non-cli subsequence (order position preserved), then
  // every catalog llm missing from `order` appended by orderedProviders.
  expect(rowOrder(llmPanel()).slice(0, 2)).toEqual([
    'Reorder OpenAI',
    'Reorder Ollama',
  ]);
  expect(rowOrder(agentsPanel()).slice(0, 2)).toEqual([
    'Reorder Devin',
    'Reorder Codex CLI',
  ]);
  // No cross-group leakage: the only rows under LLM are non-cli defs.
  expect(rowOrder(llmPanel())).toHaveLength(
    PROVIDERS.filter((d) => !d.cli).length,
  );
  expect(rowOrder(agentsPanel())).toHaveLength(
    PROVIDERS.filter((d) => d.cli).length,
  );
  expect(rowOrder(llmPanel())).not.toContain('Reorder Devin');
  expect(rowOrder(agentsPanel())).not.toContain('Reorder OpenAI');
});

test('"Agents first" commits agents-concatenated order', async () => {
  await act(async () => root.render(<ProvidersTab data={data} />));
  await act(async () => button(agentsPanel(), 'Agents first').click());
  expect(calls).toContainEqual([
    'providers_reorder',
    // Every agent id ahead of every llm id; each group's subsequence
    // keeps its prior relative order.
    [
      'devin',
      'codex',
      'claude-code',
      'opencode',
      'gemini-cli',
      'pi',
      'openai',
      'ollama',
      'anthropic',
      'gemini',
      'openrouter',
      'compatible',
    ],
  ]);
});

test('Rescan re-probes agents and writes setAgents', async () => {
  await act(async () => root.render(<ProvidersTab data={data} />));
  await act(async () => button(agentsPanel(), 'Rescan').click());
  expect(calls).toContainEqual(['agents_status']);
  expect(agentWrites).toEqual([rescanRows]);
});

test('the chain head shows the answering marker', async () => {
  await act(async () => root.render(<ProvidersTab data={data} />));
  const openaiRow = llmPanel().querySelector('[data-prov-row]')!;
  expect(openaiRow.textContent).toContain('answering');
  // Only the head — no other row carries it.
  expect(
    [...llmPanel().querySelectorAll('[data-prov-row]')].filter((r) =>
      r.textContent!.includes('answering'),
    ),
  ).toHaveLength(1);
});

test('subSeed=agents lands on the Agents sub-tab', async () => {
  await act(async () =>
    root.render(
      <ProvidersTab
        data={data}
        subSeed='agents'
      />,
    ),
  );
  expect(agentsPanel().hasAttribute('hidden')).toBe(false);
  expect(llmPanel().hasAttribute('hidden')).toBe(true);
});
