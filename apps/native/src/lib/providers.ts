/**
 * Provider catalog — the ids mirror `ProviderKind::as_str` on the Rust
 * side and are what every `keystore_*`/`model_*` command expects.
 * Shared by the prefs Providers tab and the onboarding BYOK step so the
 * two surfaces can never drift.
 */
import type { CompatApiMode } from './commands';

export interface ProviderDef {
  /** `ProviderKind::as_str` — the id every command expects. */
  id: string;
  label: string;
  /** Placeholder for the key input (empty when no key field renders). */
  keyPlaceholder: string;
  /** Runs without a stored key — Ollama's daemon, open compat endpoints. */
  keyOptional?: boolean;
  /** OpenAI-compatible endpoint: name + base URL fields, free-text model. */
  compat?: boolean;
  /** Mirrors `llm::static_models` first entry — what the provider answers
   * with when `providers.models.<id>` is empty. Absent for live-list
   * providers (Ollama/compatible), which are unusable until a model is
   * picked. */
  defaultModel?: string;
  /** Local coding-agent CLI — no key field; detection via agents_status. */
  cli?: boolean;
  /** Curated datalist hints when the live model list is empty (cli
   * agents with documented aliases). */
  suggestedModels?: string[];
  /** Fixed effort levels (mirrors `AgentSpec.effort` Options) —
   * renders the EFFORT row as a select. */
  effortOptions?: string[];
  /** Free-text effort token (opencode's `model#variant`) — the EFFORT
   * row renders as an input and merges into `--model`. */
  effortFree?: boolean;
  /** Agents-tab pill badges after the row name — vendor + capability
   * surface. Static catalog truth mirroring the backend spec table
   * (same hand-maintained contract as `effortOptions`). */
  badges?: string[];
  /** The model list is fetched live from the CLI itself — mirrors
   * `fetch_model_list`'s devin/opencode/codex/pi/gemini-cli arms.
   * Backs the Model row's "synced from CLI" label hint in the
   * expanded card. */
  liveModels?: boolean;
}

export const PROVIDERS: ProviderDef[] = [
  {
    id: 'openai',
    label: 'OpenAI',
    keyPlaceholder: 'sk-…',
    defaultModel: 'gpt-4o',
  },
  {
    id: 'anthropic',
    label: 'Anthropic',
    keyPlaceholder: 'sk-ant-…',
    defaultModel: 'claude-sonnet-4-5',
  },
  {
    id: 'gemini',
    label: 'Gemini',
    keyPlaceholder: 'AIza…',
    defaultModel: 'gemini-2.5-pro',
  },
  {
    id: 'openrouter',
    label: 'OpenRouter',
    keyPlaceholder: 'sk-or-…',
    defaultModel: 'openai/gpt-4o-mini',
  },
  { id: 'ollama', label: 'Ollama', keyPlaceholder: '', keyOptional: true },
  {
    id: 'compatible',
    label: 'OpenAI-compatible',
    keyPlaceholder: 'key — optional on open endpoints',
    keyOptional: true,
    compat: true,
  },
  {
    id: 'claude-code',
    label: 'Claude Code',
    keyPlaceholder: '',
    keyOptional: true,
    cli: true,
    suggestedModels: ['sonnet', 'opus', 'haiku'],
    effortOptions: ['low', 'medium', 'high', 'xhigh', 'max'],
    badges: ['Anthropic', 'effort'],
  },
  {
    id: 'codex',
    label: 'Codex CLI',
    keyPlaceholder: '',
    keyOptional: true,
    cli: true,
    // Verified against `codex debug models` (2026-11): `minimal` was never real; `max`/`ultra` were missing.
    effortOptions: ['low', 'medium', 'high', 'xhigh', 'max', 'ultra'],
    badges: ['OpenAI', 'effort', 'live models'],
    liveModels: true,
  },
  {
    id: 'opencode',
    label: 'OpenCode',
    keyPlaceholder: '',
    keyOptional: true,
    cli: true,
    effortFree: true,
    badges: ['open-source', 'effort', 'live models'],
    liveModels: true,
  },
  {
    id: 'gemini-cli',
    label: 'Gemini CLI',
    keyPlaceholder: '',
    keyOptional: true,
    cli: true,
    badges: ['Google', 'live models'],
    liveModels: true,
  },
  {
    id: 'devin',
    label: 'Devin',
    keyPlaceholder: '',
    keyOptional: true,
    cli: true,
    // Short names always resolve to the family's latest (docs.devin.ai/cli/models)
    suggestedModels: ['swe', 'opus', 'sonnet', 'codex', 'gemini'],
    badges: ['Cognition', 'live models'],
    liveModels: true,
  },
  {
    id: 'pi',
    label: 'Pi',
    keyPlaceholder: '',
    keyOptional: true,
    cli: true,
    effortOptions: ['off', 'minimal', 'low', 'medium', 'high', 'xhigh', 'max'],
    // `@earendil-works/pi-coding-agent` — Earendil Works' open-source
    // coding agent, not Inflection's Pi assistant.
    badges: ['open-source', 'effort', 'live models'],
    liveModels: true,
  },
];

/** Canonical binary names for the cli defs — mirrors `spec.bin` in
 * `llm/agents.rs` (the PATH lookup fallback). The not-installed note
 * needs it: `agents_status` only returns `resolved_path` for binaries
 * that resolved. */
export const CLI_BINS: Record<string, string> = {
  'claude-code': 'claude',
  codex: 'codex',
  opencode: 'opencode',
  'gemini-cli': 'gemini',
  devin: 'devin',
  pi: 'pi',
};

export const providerFor = (id: string): ProviderDef | undefined =>
  PROVIDERS.find((p) => p.id === id);

/** The fallback image-describer pick list (Settings → Providers → Vision)
 * — mirrors `ProviderKind::is_vision` on the Rust side. Anthropic and
 * Ollama read images but aren't offered; answering providers and agents
 * receive images directly first. */
export const VISION_PROVIDERS: ProviderDef[] = PROVIDERS.filter((p) =>
  ['openai', 'gemini', 'openrouter', 'compatible'].includes(p.id),
);

/** What a reader pick resolves to when `vision.models.<id>` is empty —
 * mirrors `llm::vision_default_model` (cheap/fast vision models, not
 * the chat flagships). Compatible has no default — free-text only. */
export const VISION_DEFAULT_MODEL: Record<string, string> = {
  openai: 'gpt-4o-mini',
  gemini: 'gemini-2.5-flash',
  openrouter: 'google/gemini-2.0-flash-001',
};

export const compatApiMode = (raw: string | undefined): CompatApiMode =>
  raw === 'responses' || raw === 'chat' ? raw : 'auto';

export const compatGenerationPath = (
  mode: CompatApiMode,
): 'responses' | 'chat/completions' =>
  mode === 'chat' ? 'chat/completions' : 'responses';

/**
 * The catalog in the user's failover order (`config.providers.order`).
 * Unknown ids are skipped; catalog entries missing from `order` append
 * at the end — mirroring `Config::normalize`, so the list never drops a
 * provider even before the first reorder lands.
 */
export const orderedProviders = (
  order: string[] | undefined,
): ProviderDef[] => {
  if (!order) {
    return PROVIDERS;
  }
  const seen = new Set<string>();
  const out: ProviderDef[] = [];
  for (const id of order) {
    const def = providerFor(id);
    if (def && !seen.has(id)) {
      seen.add(id);
      out.push(def);
    }
  }
  for (const def of PROVIDERS) {
    if (!seen.has(def.id)) {
      out.push(def);
    }
  }
  return out;
};

/** Display name for a provider row — the compat endpoint gets its
 * configured name (or a host-derived one), the rest use the catalog label. */
export const providerLabel = (id: string, compatName: string): string => {
  if (id === 'compatible') {
    return compatName || 'OpenAI-compatible';
  }
  return providerFor(id)?.label ?? id;
};
