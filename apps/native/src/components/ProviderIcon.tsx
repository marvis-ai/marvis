/**
 * The provider brand mark — `@dev.icons/react` and react-icons' Simple
 * Icons where the brand ships one, Remix for the logos simple-icons
 * delisted (OpenAI, Grok, Zhipu), bundled SVGs from `public/` for Pi
 * and Hunyuan, a letter monogram as the last resort. The model id is
 * the strongest brand signal: aggregators (`compatible` endpoints like
 * SiliconFlow, OpenRouter, ollama, opencode) aren't a brand of their
 * own, so a `deepseek-ai/...` or `google/gemini-...` pick shows its own
 * mark no matter who serves it. `compatible` endpoints fall back to a
 * name/URL keyword match for keywordless models, then the provider's
 * own mark, then the generic sparkles.
 */

import {
  SiAnthropic,
  SiBytedance,
  SiGooglegemini,
  SiHuggingface,
  SiMeta,
  SiMinimax,
  SiMistralai,
  SiOllama,
  SiOpencode,
  SiOpenrouter,
  SiX,
} from 'react-icons/si';
import {
  DevinIcon,
  QwenIcon,
  ClaudeIcon,
  CodexIcon,
  KimiIcon,
} from '@dev.icons/react';
import {
  RiOpenaiFill,
  RiGrokAiFill,
  RiZhipuAiFill,
  RiDeepseekFill,
} from 'react-icons/ri';
import { GoogleGeminiIcon } from '@dev.icons/react/mono';
import { LuSparkles } from 'react-icons/lu';
import { cn } from '@/lib/classes';

import type { IconType } from 'react-icons';
import type { Icon as DevIconType } from '@dev.icons/react';

type Mark =
  | { Icon: IconType | DevIconType }
  | { mono: string }
  | { src: string };

const BY_ID: Record<string, Mark> = {
  openai: { Icon: RiOpenaiFill }, // simple-icons delisted OpenAI
  codex: { Icon: CodexIcon }, // OpenAI's agent CLI
  anthropic: { Icon: SiAnthropic },
  'claude-code': { Icon: ClaudeIcon },
  gemini: { Icon: GoogleGeminiIcon },
  'gemini-cli': { Icon: SiGooglegemini },
  openrouter: { Icon: SiOpenrouter },
  qwen: { Icon: QwenIcon },
  ollama: { Icon: SiOllama },
  opencode: { Icon: SiOpencode },
  devin: { Icon: DevinIcon },
  // Pi's own mark — a bundled SVG from `public/` (no icon-set glyph).
  pi: { src: '/pi-coding-agent.svg' },
};

// Brand keyword → mark. Checked against the model id first (vendor
// prefixes like `deepseek-ai/…`, `google/…`, `anthropic/…` name the
// family whoever serves it), then — for `compatible` — against
// `${compat.name} ${compat.base_url}`. Order matters for ids carrying
// two tokens: deepseek first (its distills embed `qwen`/`llama`), and
// llama ahead of gpt (`…-gptq` quants are llama finetunes).
const BRAND: [RegExp, Mark][] = [
  [/deepseek/i, { Icon: RiDeepseekFill }],
  [/minimax/i, { Icon: SiMinimax }],
  [/doubao|volcengine|bytedance/i, { Icon: SiBytedance }],
  [/qwen|dashscope|tongyi|alibaba|aliyun/i, { Icon: QwenIcon }],
  [/x\.ai|x-ai|xai|grok/i, { Icon: SiX }],
  [/mistral/i, { Icon: SiMistralai }],
  [/llama/i, { Icon: SiMeta }],
  [/moonshot|kimi/i, { Icon: KimiIcon }],
  [/zhipu|z-ai|bigmodel|glm-/i, { Icon: RiZhipuAiFill }],
  [/anthropic|claude/i, { Icon: SiAnthropic }],
  [/openai|gpt/i, { Icon: RiOpenaiFill }],
  [/gemini|google/i, { Icon: GoogleGeminiIcon }],
  [/huggingface|hf\.co/i, { Icon: SiHuggingface }],
  [/openrouter/i, { Icon: SiOpenrouter }],
  [/ollama|:11434/i, { Icon: SiOllama }],
  // Hunyuan's own mark — bundled SVG from `public/`.
  [/tencent|hunyuan/i, { src: '/hunyuan.svg' }],
  [/groq/i, { Icon: RiGrokAiFill }],
];

/** The mark for what actually answers: the model id keyword-matches
 * first — an aggregator's pick shows its own brand — then a compat
 * endpoint's name/URL (a DeepSeek-shaped endpoint behind a custom
 * model name), then the provider's catalog mark, then sparkles. */
export const providerMark = (
  provider: string,
  compatName = '',
  compatBase = '',
  model = '',
): Mark => {
  const byModel = BRAND.find(([re]) => re.test(model));
  if (byModel) return byModel[1];
  if (provider === 'compatible') {
    const hay = `${compatName} ${compatBase}`;
    const hit = BRAND.find(([re]) => re.test(hay));
    if (hit) return hit[1];
  }
  return BY_ID[provider] ?? { Icon: LuSparkles };
};

// Every mark renders as one quiet silhouette in the theme's muted
// foreground — brand colors never fight the bar's palette. Component
// marks take it via `fill` overrides (the `:not([fill=none])` guard
// keeps stroke-drawn lucide paths hollow); `<img>` svg files can't be
// reached by CSS, so brightness(0) flattens them to a black silhouette
// and `.is-dark` inverts that to white — quiet in both themes.
const TINT = 'text-fg-2 fill-current [&_*:not([fill=none])]:fill-current';
const IMG_TINT = 'opacity-50 brightness-0 dark:invert';

export const ProviderIcon = ({
  provider,
  compatName,
  compatBase,
  model,
  className,
}: {
  provider: string;
  compatName?: string;
  compatBase?: string;
  model?: string;
  className?: string;
}) => {
  const mark = providerMark(provider, compatName, compatBase, model);
  if ('src' in mark) {
    return (
      <img
        src={mark.src}
        alt=''
        aria-hidden='true'
        className={cn('flex-none object-contain', IMG_TINT, className)}
      />
    );
  }
  if ('mono' in mark) {
    return (
      <span
        aria-hidden='true'
        className={cn(
          'flex items-center justify-center font-bold leading-none',
          TINT,
          className,
        )}>
        {mark.mono}
      </span>
    );
  }
  return (
    <mark.Icon
      aria-hidden='true'
      className={cn('flex-none', TINT, className)}
    />
  );
};
