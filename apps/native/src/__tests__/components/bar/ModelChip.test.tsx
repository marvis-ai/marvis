/// <reference types="bun-types" />
import { afterEach, beforeEach, expect, mock, test } from 'bun:test';
import { GlobalWindow } from 'happy-dom';
import { act } from 'react';
import type { Config, ModelSelection } from '@/lib/commands';
import { SiAnthropic, SiOpencode, SiOpenrouter, SiX } from 'react-icons/si';
import { RiOpenaiFill, RiDeepseekFill } from 'react-icons/ri';
import { LuSparkles } from 'react-icons/lu';
import { CodexIcon, DevinIcon, QwenIcon } from '@dev.icons/react';
import { GoogleGeminiIcon } from '@dev.icons/react/mono';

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

// The chip is display-only — a bar pill can't host a popover — so any
// command reaching the bridge is a contract break. The mock throws on
// everything; a stray invoke fails the test that made it.
mock.module('@tauri-apps/api/core', () => ({
  convertFileSrc: (path: string) => path,
  transformCallback: () => 0,
  invoke: (command: string) => {
    throw new Error(`display-only chip invoked: ${command}`);
  },
}));

const { ModelChip } = await import('@/components/bar/ModelChip');
const { providerMark } = await import('@/components/ProviderIcon');

const config = {
  providers: {
    order: [],
    disabled: [],
    models: { devin: 'devin-1', openai: 'gpt-4o' },
  },
  compat: { name: '', base_url: '' },
} as unknown as Config;

const devinSel: ModelSelection = { provider: 'devin', model: 'devin-1' };

const render = (selection: ModelSelection | null, cfg = config) =>
  act(async () =>
    root.render(
      <ModelChip
        selection={selection}
        config={cfg}
      />,
    ),
  );

const pill = () => host.querySelector('[title]') as HTMLElement;
const reveal = () =>
  host.querySelector('.group-hover\\:max-w-36') as HTMLElement;

let host: HTMLDivElement;
let root: ReturnType<typeof createRoot>;
beforeEach(() => {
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

test('the pill carries the full label in its title and reveals the model on hover', async () => {
  await render(devinSel);
  // A span, not a button — nothing here is clickable.
  expect(host.querySelector('button')).toBeNull();
  expect(pill().title).toBe('Devin · devin-1');
  // The reveal span holds the model name, collapsed at rest.
  expect(reveal().textContent).toBe('devin-1');
  expect(reveal().className).toContain('max-w-0');
  // The Devin mark renders as an svg (dev.icons).
  expect(host.querySelector('svg')).not.toBeNull();
  // No popover markup exists anywhere.
  expect(document.querySelector('[role="listbox"]')).toBeNull();
});

test('an empty chain reads No provider', async () => {
  await render(null);
  expect(pill().title).toBe('No provider');
  expect(reveal().textContent).toBe('No provider');
});

test('the chip mark follows the selected model for a compatible chain head', async () => {
  const cfg = {
    ...config,
    compat: { name: 'SiliconFlow', base_url: 'https://api.siliconflow.cn/v1' },
  } as unknown as Config;
  await render(
    { provider: 'compatible', model: 'deepseek-ai/DeepSeek-V4.1-Flash' },
    cfg,
  );
  const deepseekSvg = host.querySelector('svg')?.outerHTML;
  await render({ provider: 'compatible', model: 'Qwen/Qwen3-8B' }, cfg);
  const qwenSvg = host.querySelector('svg')?.outerHTML;
  // Same endpoint, different model families — the marks must differ.
  expect(deepseekSvg).not.toBeNull();
  expect(qwenSvg).not.toBeNull();
  expect(deepseekSvg).not.toBe(qwenSvg);
});

test('a model-less selection reveals the provider name', async () => {
  await render({ provider: 'openai', model: '' });
  expect(pill().title).toBe('OpenAI');
  expect(reveal().textContent).toBe('OpenAI');
});

// `Mark` is a union — pull the icon member out for reference checks.
const iconOf = (mark: ReturnType<typeof providerMark>) =>
  'Icon' in mark ? mark.Icon : null;

test('providerMark resolves brand icons for catalog ids', async () => {
  // OpenAI's mark comes from Remix — simple-icons delisted it; codex
  // uses its own dev.icons mark.
  expect(providerMark('openai')).toEqual({ Icon: RiOpenaiFill });
  // dev.icons components are forwardRef objects — `toBe` compares the
  // reference; `toEqual` would diff the exotic object's internals.
  expect(iconOf(providerMark('codex'))).toBe(CodexIcon);
  expect(iconOf(providerMark('devin'))).toBe(DevinIcon);
  expect(providerMark('opencode')).toEqual({ Icon: SiOpencode });
  // Pi and Hunyuan ship their own SVGs from `public/` — no icon-set
  // glyph covers them.
  expect(providerMark('pi')).toEqual({ src: '/pi-coding-agent.svg' });
  expect(providerMark('compatible', '', 'https://hunyuan.tencent.com')).toEqual(
    {
      src: '/hunyuan.svg',
    },
  );
});

test('providerMark detects famous compat endpoints by name or URL', async () => {
  expect(providerMark('compatible', '', 'https://api.deepseek.com')).toEqual({
    Icon: RiDeepseekFill,
  });
  expect(providerMark('compatible', 'xAI', '')).toEqual({ Icon: SiX });
  expect(providerMark('compatible', 'Doubao', '')).toBeDefined();
  // An unrecognized endpoint falls back to the generic sparkles mark.
  expect(providerMark('compatible', 'my lab', 'http://10.0.0.2:8000')).toEqual(
    expect.objectContaining({ Icon: expect.anything() }),
  );
});

test('providerMark follows the model brand through aggregator providers', async () => {
  // A brand-neutral endpoint can't keyword-match — SiliconFlow carries
  // every vendor, so the model id is the only brand signal.
  expect(
    providerMark(
      'compatible',
      'SiliconFlow',
      'https://api.siliconflow.cn/v1',
      'deepseek-ai/DeepSeek-V4.1-Flash',
    ),
  ).toEqual({ Icon: RiDeepseekFill });
  expect(
    iconOf(
      providerMark(
        'compatible',
        'SiliconFlow',
        'https://api.siliconflow.cn/v1',
        'Qwen/Qwen3-8B',
      ),
    ),
  ).toBe(QwenIcon);
  // OpenRouter defers to the model the same way.
  expect(
    providerMark('openrouter', '', '', 'anthropic/claude-opus-4.5'),
  ).toEqual({ Icon: SiAnthropic });
  expect(
    iconOf(providerMark('openrouter', '', '', 'google/gemini-4-carbon')),
  ).toBe(GoogleGeminiIcon);
  // Model-first is uniform — an opencode gateway model names its brand too.
  expect(
    providerMark('opencode', '', '', 'opencode-go/deepseek-v4-pro'),
  ).toEqual({ Icon: RiDeepseekFill });
});

test('providerMark falls through model miss → endpoint → provider mark → sparkles', async () => {
  // A branded endpoint behind a custom-named (keywordless) model still
  // resolves by URL.
  expect(
    providerMark('compatible', '', 'https://api.deepseek.com', 'my-finetune'),
  ).toEqual({ Icon: RiDeepseekFill });
  // OpenRouter serving an unrecognized model keeps its own mark.
  expect(
    providerMark('openrouter', '', '', 'nousresearch/hermes-3'),
  ).toEqual({ Icon: SiOpenrouter });
  // Nothing recognized anywhere — the generic sparkles fallback.
  expect(
    providerMark('compatible', 'my lab', 'http://10.0.0.2:8000', 'foo-9b'),
  ).toEqual({ Icon: LuSparkles });
  // A first-party model with no vendor keyword keeps the provider mark.
  expect(iconOf(providerMark('devin', '', '', 'swe-2-1-max'))).toBe(DevinIcon);
});
