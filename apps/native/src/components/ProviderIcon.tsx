/**
 * The provider brand mark — `@dev.icons/react` and react-icons' Simple
 * Icons where the brand ships one, Remix for the logos simple-icons
 * delisted (OpenAI, Grok, Zhipu), bundled SVGs from `public/` for Pi
 * and Hunyuan, a letter monogram as the last resort. `compatible`
 * endpoints aren't a brand of their own — the configured name/URL is
 * keyword-matched so a DeepSeek / MiniMax / Doubao key shows its own
 * mark instead of a generic one.
 */

import {
  SiAnthropic,
  SiBytedance,
  SiGooglegemini,
  SiHuggingface,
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

// Keyword → mark, checked against `${compat.name} ${compat.base_url}`.
const COMPAT: [RegExp, Mark][] = [
  [/deepseek/i, { Icon: RiDeepseekFill }],
  [/minimax/i, { Icon: SiMinimax }],
  [/doubao|volcengine|bytedance/i, { Icon: SiBytedance }],
  [/qwen|dashscope|tongyi|alibaba|aliyun/i, { Icon: QwenIcon }],
  [/x\.ai|xai|grok/i, { Icon: SiX }],
  [/mistral/i, { Icon: SiMistralai }],
  [/huggingface|hf\.co/i, { Icon: SiHuggingface }],
  [/openrouter/i, { Icon: SiOpenrouter }],
  [/ollama|:11434/i, { Icon: SiOllama }],
  // Hunyuan's own mark — bundled SVG from `public/`.
  [/tencent|hunyuan/i, { src: '/hunyuan.svg' }],
  [/moonshot|kimi/i, { Icon: KimiIcon }],
  [/zhipu|bigmodel|glm-/i, { Icon: RiZhipuAiFill }],
  [/groq/i, { Icon: RiGrokAiFill }],
];

/** The mark for a provider id; compat endpoints resolve by keyword so a
 * DeepSeek-shaped endpoint doesn't render the generic fallback. */
export const providerMark = (
  provider: string,
  compatName = '',
  compatBase = '',
): Mark => {
  if (provider === 'compatible') {
    const hay = `${compatName} ${compatBase}`;
    const hit = COMPAT.find(([re]) => re.test(hay));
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
  className,
}: {
  provider: string;
  compatName?: string;
  compatBase?: string;
  className?: string;
}) => {
  const mark = providerMark(provider, compatName, compatBase);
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
