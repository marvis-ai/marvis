/**
 * The provider brand mark — react-icons' Simple Icons where the brand
 * ships one (`si`), Remix's OpenAI mark for the logo simple-icons
 * delisted, and a letter monogram for brands with no published mark
 * (Devin, Pi). `compatible` endpoints aren't a brand of their own — the
 * configured name/URL is keyword-matched so a DeepSeek / MiniMax /
 * Doubao key shows its own mark instead of a generic one.
 */
import type { IconType } from 'react-icons';
import {
  SiAlibabacloud,
  SiAnthropic,
  SiBytedance,
  SiClaude,
  SiDeepseek,
  SiGooglegemini,
  SiHuggingface,
  SiMinimax,
  SiMistralai,
  SiOllama,
  SiOpencode,
  SiOpenrouter,
  SiX,
} from 'react-icons/si';
import { RiOpenaiFill } from 'react-icons/ri';
import { LuSparkles } from 'react-icons/lu';
import { cn } from '@/lib/classes';

type Mark = { Icon: IconType } | { mono: string };

const BY_ID: Record<string, Mark> = {
  openai: { Icon: RiOpenaiFill }, // simple-icons delisted OpenAI
  codex: { Icon: RiOpenaiFill }, // OpenAI's agent CLI
  anthropic: { Icon: SiAnthropic },
  'claude-code': { Icon: SiClaude },
  gemini: { Icon: SiGooglegemini },
  'gemini-cli': { Icon: SiGooglegemini },
  openrouter: { Icon: SiOpenrouter },
  ollama: { Icon: SiOllama },
  opencode: { Icon: SiOpencode },
  devin: { mono: 'D' },
  pi: { mono: 'π' },
};

// Keyword → mark, checked against `${compat.name} ${compat.base_url}`.
const COMPAT: [RegExp, Mark][] = [
  [/deepseek/i, { Icon: SiDeepseek }],
  [/minimax/i, { Icon: SiMinimax }],
  [/doubao|volcengine|bytedance/i, { Icon: SiBytedance }],
  [/qwen|dashscope|tongyi|alibaba|aliyun/i, { Icon: SiAlibabacloud }],
  [/x\.ai|xai|grok/i, { Icon: SiX }],
  [/mistral/i, { Icon: SiMistralai }],
  [/huggingface|hf\.co/i, { Icon: SiHuggingface }],
  [/openrouter/i, { Icon: SiOpenrouter }],
  [/ollama|:11434/i, { Icon: SiOllama }],
  [/tencent|hunyuan/i, { mono: 'T' }],
  [/moonshot|kimi/i, { mono: 'M' }],
  [/zhipu|bigmodel|glm-/i, { mono: 'Z' }],
  [/groq/i, { mono: 'G' }],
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
  if ('mono' in mark) {
    return (
      <span
        aria-hidden='true'
        className={cn(
          'flex items-center justify-center font-bold leading-none',
          className,
        )}>
        {mark.mono}
      </span>
    );
  }
  return (
    <mark.Icon aria-hidden='true' className={cn('flex-none', className)} />
  );
};
