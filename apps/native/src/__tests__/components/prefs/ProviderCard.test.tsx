/// <reference types="bun-types" />
import { afterEach, beforeEach, expect, mock, test } from 'bun:test';
import { GlobalWindow } from 'happy-dom';
import { act } from 'react';
import type { AgentStatus, Config } from '@/lib/commands';
import type { PrefsData } from '@/components/prefs/types';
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

const calls: (string | number | boolean | null)[][] = [];
mock.module('@tauri-apps/api/core', () => ({
  convertFileSrc: (path: string) => path,
  invoke: (command: string, args?: Record<string, unknown>) => {
    if (command === 'model_list_available')
      return Promise.resolve([
        { label: '', models: ['devin-1', 'devin-mini'] },
      ]);
    if (command === 'model_set_selected') {
      calls.push([
        'model_set_selected',
        args!.provider as string,
        args!.model as string,
      ]);
      return Promise.resolve({
        provider: args!.provider,
        model: args!.model,
      });
    }
    if (command === 'model_get_selected') return Promise.resolve(null);
    if (command === 'config_set') {
      calls.push(['config_set', args!.key as string, args!.value as string]);
      return Promise.resolve(config());
    }
    if (command === 'provider_set_enabled') return Promise.resolve(config);
    if (command === 'provider_set_effort') {
      calls.push([
        'provider_set_effort',
        args!.provider as string,
        args!.effort as string,
      ]);
      return Promise.resolve(config());
    }
    throw new Error(`Unexpected command: ${command}`);
  },
}));

const { ProviderCard } = await import('@/components/prefs/ProviderCard');

// `efforts` is intentionally absent — `skip_serializing_if` omits the
// whole table when empty, and the popover wiring must not index into it.
const config = (devinModel = '') =>
  ({
    providers: {
      order: [],
      disabled: [],
      models: devinModel ? { devin: devinModel } : {},
    },
    compat: { name: '', base_url: '' },
  }) as unknown as Config;

const installed: AgentStatus = {
  id: 'devin',
  installed: true,
  resolved_path: '/opt/devin/bin/devin',
  version: 'devin 0.4.2',
  auth_hint: 'run `devin auth login` to sign in',
  workdir: '/Users/test/work',
};
const missing: AgentStatus = {
  ...installed,
  installed: false,
  resolved_path: '',
  version: '',
};
const claudeInstalled: AgentStatus = {
  id: 'claude-code',
  installed: true,
  resolved_path: '/opt/claude/bin/claude',
  version: 'claude 2.1.0',
  auth_hint: '',
  workdir: '',
};
const codexInstalled: AgentStatus = {
  id: 'codex',
  installed: true,
  resolved_path: '/opt/codex/bin/codex',
  version: 'codex 0.9.1',
  auth_hint: '',
  workdir: '',
};
const opencodeInstalled: AgentStatus = {
  id: 'opencode',
  installed: true,
  resolved_path: '/opt/opencode/bin/opencode',
  version: 'opencode 0.9.1',
  auth_hint: '',
  workdir: '',
};
const piInstalled: AgentStatus = {
  id: 'pi',
  installed: true,
  resolved_path: '/opt/pi/bin/pi',
  version: 'pi 0.9.0',
  auth_hint: '',
  workdir: '',
};
const geminiInstalled: AgentStatus = {
  id: 'gemini-cli',
  installed: true,
  resolved_path: '/opt/gemini/bin/gemini',
  version: 'gemini 0.9.0',
  auth_hint: '',
  workdir: '',
};

const prefsData = (agents: AgentStatus[], c: Config): PrefsData => ({
  status: { keys: [] },
  config: c,
  selected: null,
  section: '',
  agents,
  setStatus: () => {},
  setConfig: () => {},
  setSelected: () => {},
  setAgents: () => {},
});

const drag = {
  grip: { onDragStart: () => {}, onDragEnd: () => {}, onKeyDown: () => {} },
  row: { onDragOver: () => {}, onDragLeave: () => {}, onDrop: () => {} },
  active: false,
  over: false,
};

const render = (agents: AgentStatus[], c = config(), enabled = false, defId = 'devin') =>
  act(async () =>
    root.render(
      <ProviderCard
        def={providerFor(defId)!}
        data={prefsData(agents, c)}
        enabled={enabled}
        isPrimary={false}
        onToggleEnabled={() => {}}
        drag={drag}
      />,
    ),
  );

const enableSwitch = () =>
  host.querySelector('button[role="switch"]') as HTMLButtonElement | null;
const expander = () =>
  host.querySelector('button[aria-expanded]') as HTMLButtonElement;

let host: HTMLDivElement;
let root: ReturnType<typeof createRoot>;
beforeEach(() => {
  calls.length = 0;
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

test('cli row hides the key field and enables only when installed', async () => {
  await render([missing]);
  expect(host.querySelector('input[aria-label="Devin API key"]')).toBeNull();
  expect(enableSwitch()!.disabled).toBe(true);

  await render([installed]);
  expect(host.querySelector('input[aria-label="Devin API key"]')).toBeNull();
  expect(enableSwitch()!.disabled).toBe(false);
});

test('cli model row opens the model-surface popover; a pick writes model_set_selected', async () => {
  // The MODEL row's trigger is a full-width field labeled with the
  // remembered model; clicking it opens `ModelPopover` in the model
  // surface — the listbox self-fetches the live list.
  await render([installed], config('devin-1'));
  await act(async () => expander().click());
  const trigger = host.querySelector(
    'button[aria-label="Devin model picker"]',
  ) as HTMLButtonElement;
  expect(trigger).not.toBeNull();
  expect(trigger.textContent).toContain('devin-1');
  await act(async () => trigger.click());
  const box = document.querySelector(
    '[role="listbox"][aria-label="Devin model"]',
  );
  expect(box).not.toBeNull();
  const opts = [...box!.querySelectorAll('[role="option"]')];
  expect(opts.map((o) => o.textContent)).toEqual([
    'CLI default',
    'devin-1',
    'devin-mini',
  ]);
  await act(async () =>
    opts[2].dispatchEvent(
      new win.MouseEvent('click', { bubbles: true }) as unknown as Event,
    ),
  );
  expect(calls).toContainEqual(['model_set_selected', 'devin', 'devin-mini']);
  // A pick closes the popover.
  expect(
    document.querySelector('[role="listbox"][aria-label="Devin model"]'),
  ).toBeNull();
});

test('a second press on an open picker trigger closes it', async () => {
  await render([installed], config('devin-1'));
  await act(async () => expander().click());
  const trigger = host.querySelector(
    'button[aria-label="Devin model picker"]',
  ) as HTMLButtonElement;
  // Open it.
  await act(async () => trigger.click());
  expect(
    document.querySelector('[role="listbox"][aria-label="Devin model"]'),
  ).not.toBeNull();
  // The real second press: mousedown THEN click. The mousedown must not
  // be treated as an outside press — or the click reopens instead of closing.
  await act(async () => {
    trigger.dispatchEvent(
      new win.MouseEvent('mousedown', { bubbles: true }) as unknown as Event,
    );
  });
  await act(async () => trigger.click());
  expect(
    document.querySelector('[role="listbox"][aria-label="Devin model"]'),
  ).toBeNull();
});

test('a press outside an open picker still closes it', async () => {
  await render([installed], config('devin-1'));
  await act(async () => expander().click());
  const trigger = host.querySelector(
    'button[aria-label="Devin model picker"]',
  ) as HTMLButtonElement;
  await act(async () => trigger.click());
  expect(
    document.querySelector('[role="listbox"][aria-label="Devin model"]'),
  ).not.toBeNull();
  await act(async () => {
    document.body.dispatchEvent(
      new win.MouseEvent('mousedown', { bubbles: true }) as unknown as Event,
    );
  });
  expect(
    document.querySelector('[role="listbox"][aria-label="Devin model"]'),
  ).toBeNull();
});

test('cli head hides the path; the open body shows path · version + workdir note', async () => {
  await render([installed]);
  // Collapsed: the head row carries no detection detail at all (the
  // body stays in the DOM under `hidden`, so assert on the head
  // button itself, not the host).
  expect(expander().textContent).not.toContain('/opt/devin/bin/devin');
  expect(expander().textContent).not.toContain('devin 0.4.2');
  await act(async () => expander().click());
  expect(host.textContent).toContain('/opt/devin/bin/devin');
  expect(host.textContent).toContain('devin 0.4.2');
  // The spec's read-only workdir line: the CLI runs its own tools in
  // the resolved spawn cwd while the chat shows text only.
  expect(host.textContent).toContain('/Users/test/work');
  expect(host.textContent).toContain('the CLI runs its own tools there');
});

test('cli row shows install hint when the binary is missing', async () => {
  await render([missing]);
  // The collapsed head carries the one detection note a missing
  // binary earns — no path ever lands here.
  expect(expander().textContent).toContain('not installed');
  await act(async () => expander().click());
  expect(host.textContent).toContain(
    'devin not found on PATH — install it and reopen Settings',
  );
  expect(enableSwitch()!.disabled).toBe(true);
  expect(
    host.querySelector('span[title="Install the CLI first"]'),
  ).not.toBeNull();
});

test('a missing binary grays the card and locks the switch off even when enabled in config', async () => {
  // Fresh configs carry no `disabled` entries — a never-installed cli
  // would otherwise render as an active pink-ON row that can't answer.
  await render([missing], config(), true);
  const row = host.querySelector('[data-prov-row]') as HTMLElement;
  expect(row.className).toContain('opacity-55');
  expect(enableSwitch()!.disabled).toBe(true);
  expect(enableSwitch()!.getAttribute('aria-checked')).toBe('false');

  // Installed + enabled is the live row: no dimming, switch on and free.
  await render([installed], config(), true);
  const liveRow = host.querySelector('[data-prov-row]') as HTMLElement;
  expect(liveRow.className).not.toContain('opacity-55');
  expect(enableSwitch()!.disabled).toBe(false);
  expect(enableSwitch()!.getAttribute('aria-checked')).toBe('true');
});

test('cli row head carries the brand tile and catalog pills', async () => {
  await render([installed]);
  // The tile sits inside the expander, marked for tests like data-prov-row.
  const tile = expander().querySelector('[data-agent-tile]');
  expect(tile).not.toBeNull();
  // devin's mark is a component icon — an svg inside the tile.
  expect(tile!.querySelector('svg')).not.toBeNull();
  expect(expander().textContent).toContain('Cognition');
  expect(expander().textContent).toContain('live models');
});

test('cli collapsed state text is the picked model or CLI default', async () => {
  await render([installed], config('devin-1'));
  expect(expander().textContent).toContain('devin-1');
  await render([installed]);
  expect(expander().textContent).toContain('CLI default');
  // A missing binary keeps the one detection note — never a model.
  await render([missing]);
  expect(expander().textContent).toContain('not installed');
  expect(expander().textContent).not.toContain('CLI default');
});

test('non-cli rows render neither tile nor pills', async () => {
  await render([installed], config(), false, 'openai');
  expect(expander().querySelector('[data-agent-tile]')).toBeNull();
  expect(expander().textContent).not.toContain('Cognition');
  expect(expander().textContent).not.toContain('effort');
});

test('devin rows: synced-hint label, no effort row', async () => {
  // devin's list is live-fetched from the CLI — the label says so — and
  // devin has no effort surface, so the EFFORT row never renders.
  // (One def per test: re-rendering the same root with a different def
  // keeps the card's `open` state and confuses the expander clicks.)
  await render([installed]);
  await act(async () => expander().click());
  expect(host.textContent).toContain('Model · synced from CLI');
  expect(host.querySelector('button[aria-label="Devin effort picker"]')).toBeNull();
});

test('claude-code rows: aliases label, effort row showing Default', async () => {
  // claude-code has no live list (only curated aliases) and a fixed
  // effort surface — the trigger shows Default when nothing is remembered.
  await render([claudeInstalled], config(), false, 'claude-code');
  await act(async () => expander().click());
  expect(host.textContent).toContain('Model · aliases');
  expect(host.textContent).not.toContain('synced from CLI');
  const trigger = host.querySelector(
    'button[aria-label="Claude Code effort picker"]',
  ) as HTMLButtonElement;
  expect(trigger).not.toBeNull();
  expect(trigger.textContent).toContain('Default');
});

test('the effort row opens the effort-surface popover; a pick writes provider_set_effort', async () => {
  await render([claudeInstalled], config(), false, 'claude-code');
  await act(async () => expander().click());
  const trigger = host.querySelector(
    'button[aria-label="Claude Code effort picker"]',
  ) as HTMLButtonElement;
  await act(async () => trigger.click());
  // Effort surface — no model listbox, no model fetch.
  expect(
    document.querySelector('[role="listbox"][aria-label="Claude Code model"]'),
  ).toBeNull();
  const box = document.querySelector(
    '[role="listbox"][aria-label="Claude Code effort"]',
  );
  expect(box).not.toBeNull();
  const high = [...box!.querySelectorAll('[role="option"]')].find(
    (o) => o.textContent === 'high',
  )!;
  await act(async () =>
    high.dispatchEvent(
      new win.MouseEvent('click', { bubbles: true }) as unknown as Event,
    ),
  );
  expect(calls).toContainEqual(['provider_set_effort', 'claude-code', 'high']);
  // A pick closes the popover.
  expect(
    document.querySelector('[role="listbox"][aria-label="Claude Code effort"]'),
  ).toBeNull();
});

test('codex row head carries OpenAI, effort, and live models pills', async () => {
  await render([codexInstalled], config(), false, 'codex');
  expect(expander().textContent).toContain('OpenAI');
  expect(expander().textContent).toContain('effort');
  expect(expander().textContent).toContain('live models');
});

test('pi row head carries open-source, effort, and live models pills, never Inflection', async () => {
  // Pi is the open-source `@earendil-works/pi-coding-agent` CLI — the
  // vendor pill must not claim Inflection's Pi assistant.
  await render([piInstalled], config(), false, 'pi');
  expect(expander().textContent).toContain('open-source');
  expect(expander().textContent).toContain('effort');
  expect(expander().textContent).toContain('live models');
  expect(expander().textContent).not.toContain('Inflection');
});

test('gemini-cli row head carries Google and live models pills', async () => {
  await render([geminiInstalled], config(), false, 'gemini-cli');
  expect(expander().textContent).toContain('Google');
  expect(expander().textContent).toContain('live models');
});

test('opencode row head carries all three pills including effort', async () => {
  // `effortFree` IS an effort surface per the catalog contract — the
  // pill belongs on the row exactly as `effortOptions` earns it.
  await render([opencodeInstalled], config(), false, 'opencode');
  expect(expander().textContent).toContain('open-source');
  expect(expander().textContent).toContain('effort');
  expect(expander().textContent).toContain('live models');
});

test('opencode: a blur commit keeps the effort popover open so the trigger can close it', async () => {
  // WKWebView blurs a focused input on any button mousedown. With the
  // free-text input focused, pressing the effort trigger fired the blur
  // commit, and the card — which closed the popover on EVERY emission —
  // closed it; the trailing click then REOPENED the popover, so the
  // trigger could never close it. Blur commits now report close=false:
  // the write still lands, but only the click toggles the popover.
  const c = {
    providers: {
      order: [],
      disabled: [],
      models: { opencode: 'openai/gpt-5.2' },
    },
    compat: { name: '', base_url: '' },
  } as unknown as Config;
  await render([opencodeInstalled], c, false, 'opencode');
  await act(async () => expander().click());
  const trigger = host.querySelector(
    'button[aria-label="OpenCode effort picker"]',
  ) as HTMLButtonElement;
  await act(async () => trigger.click());
  const input = document.querySelector(
    'input[aria-label="OpenCode effort"]',
  ) as HTMLInputElement;
  expect(input).not.toBeNull();
  // Type a variant — uncontrolled input, native setter + input event.
  const setValue = Object.getOwnPropertyDescriptor(
    Object.getPrototypeOf(input),
    'value',
  )!.set!;
  setValue.call(input, 'fast');
  await act(async () =>
    input.dispatchEvent(
      new win.Event('input', { bubbles: true }) as unknown as Event,
    ),
  );
  // The trigger press blurs the input — the commit lands…
  await act(async () =>
    input.dispatchEvent(
      new win.Event('focusout', { bubbles: true }) as unknown as Event,
    ),
  );
  expect(calls).toContainEqual(['provider_set_effort', 'opencode', 'fast']);
  // …but the popover must still be open.
  expect(
    document.querySelector('input[aria-label="OpenCode effort"]'),
  ).not.toBeNull();
  // The trailing click then closes it — pre-fix it reopened instead.
  await act(async () => {
    trigger.dispatchEvent(
      new win.MouseEvent('mousedown', { bubbles: true }) as unknown as Event,
    );
  });
  await act(async () => trigger.click());
  expect(
    document.querySelector('input[aria-label="OpenCode effort"]'),
  ).toBeNull();
});

test('the model trigger reads CLI default when nothing is remembered', async () => {
  await render([installed]);
  await act(async () => expander().click());
  const trigger = host.querySelector(
    'button[aria-label="Devin model picker"]',
  ) as HTMLButtonElement;
  expect(trigger.textContent).toContain('CLI default');
});

test('compatible provider writes api mode and shows the mode-aware endpoint', async () => {
  const c = {
    ...config(),
    compat: {
      name: 'Groq',
      base_url: 'https://api.groq.com/openai/v1',
      api_mode: 'auto',
    },
  } as unknown as Config;
  await render([], c, false, 'compatible');
  await act(async () => expander().click());

  expect(host.textContent).toContain('https://api.groq.com/openai/v1/responses');
  const responses = [...host.querySelectorAll('button')].find(
    (b) => b.textContent === 'Responses',
  ) as HTMLButtonElement;
  await act(async () => responses.click());
  expect(calls).toContainEqual(['config_set', 'compat.api_mode', 'responses']);
});
