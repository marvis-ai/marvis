/**
 * Typed wrappers over the Rust command surface in `src-tauri/src/lib.rs`.
 * Names and arg keys must match `tauri::generate_handler!` exactly —
 * Tauri rejects invokes whose arg keys don't line up with the Rust
 * parameter names.
 */
import { invoke } from '@tauri-apps/api/core';

// ---------------------------------------------------------------------------
// Shared payload types (serialized shapes from lib.rs / storage.rs /
// config.rs / permissions.rs — serde field names are authoritative)
// ---------------------------------------------------------------------------

/** `keystore_status` return / `keystore:changed` payload. Masked only —
 * `keys.json` is plaintext on disk but never serialized that way. */
export interface KeystoreStatus {
  /** `[provider, masked | null]` pairs — never plaintext keys. */
  keys: [string, string | null][];
}

/** `app:state` event payload value. */
export type Gate = 'needs_permission' | 'main';

export interface AppStatePayload {
  gate: Gate;
}

/** `PermissionState` serde camelCase from permissions.rs. */
export type PermissionState =
  | 'notDetermined'
  | 'restricted'
  | 'denied'
  | 'authorized';

/** `permissions_status` return. */
export interface PermissionsStatus {
  gate: Gate;
  screen: boolean;
  mic: PermissionState;
}

/** `capture_status` return — `target` is the picked scope label,
 *  null on the auto primary-display path. */
export type CaptureStatus = {
  running: boolean;
  frames: number;
  target: { kind: 'display' | 'window' | 'app'; label: string } | null;
};

/** `model_get_selected` / `model_set_selected` return. `null` from
 * `model_get_selected` means no usable provider (all disabled or
 * unconfigured). */
export interface ModelSelection {
  provider: string;
  model: string;
}

/** `model_validate_key` return — validation failures are data, not errors.
 * Deepgram success includes an explicit no-live-probe message; normal LLM
 * keys are live-validated. */
export type ModelValidation =
  | { ok: true; message?: string }
  | { ok: false; error: string };

/** `[providers]` section — the failover chain + enable switches + the
 * per-provider model memory that replaced `[models] llm_*`. */
export interface ProviderPrefs {
  /** Failover priority — the user's drag order, catalog ids only. */
  order: string[];
  /** Switched-off ids — skipped at ask time, kept in `order`. */
  disabled: string[];
  /** `providers.models.<id>` — each provider's remembered model. */
  models: Record<string, string>;
  /** `providers.efforts.<id>` — agent CLI effort/thinking level.
   * `skip_serializing_if` omits the whole table when empty, so the key
   * is absent on every config that predates the field. */
  efforts?: Record<string, string>;
}

/** `[models]` section of `config.toml` — STT only on the wire; the
 * legacy `llm_*` fields are read-but-never-serialized migration
 * carriers on the Rust side. */
export interface ModelPrefs {
  stt_provider: string;
  stt_model: string;
}

/** `[window]` section — `skip_serializing_if` means keys may be absent. */
export interface WindowPrefs {
  bar_x?: number;
  bar_y?: number;
  /** `true` freezes the bar's position (pointer drags suppressed). */
  bar_locked?: boolean;
}

/** `[app]` section — first-run state + the appearance/accent prefs. */
export interface AppPrefs {
  /** `false` until the wizard finishes (or is finished early). */
  onboarding_done: boolean;
  /** `'auto' | 'light' | 'dark'` — validated server-side. */
  appearance: string;
  /** `#rrggbb` — the one hue the UI derives (`--accent` and every
   * `color-mix` off it). `''` in a file reads as the spec default. */
  accent: string;
  /** `'en' | 'zh' | 'ja' | 'ko' | 'fr' | 'es'` — the default output
   * language for chat replies and summaries, and the STT hint. */
  main_language: string;
}

/** `compat.api_mode` — the wire API a compatible endpoint uses. */
export type CompatApiMode = 'auto' | 'responses' | 'chat';

/** `[compat]` section — the OpenAI-compatible endpoint (DESIGN.md §6). */
export interface CompatPrefs {
  name: string;
  base_url: string;
  api_mode: CompatApiMode;
}

/** `[vision]` section — the fallback image describer. Images go straight
 * to the answering provider or agent; `provider` is a vision-capable id
 * invoked once after a multimodal rejection, or `''` (off — the rejection
 * fails over to the next chain provider). `models.<id>` is its per-provider
 * model memory, same shape as `providers.models`. Keys and the compat
 * endpoint are shared with the provider rows above. */
export interface VisionPrefs {
  provider: string;
  models: Record<string, string>;
}

/** `[recording]` section — ambient screen capture + voice-summary prefs. */
export interface RecordingPrefs {
  /** `true` = capture starts on entering Main; `false` = manual only —
   * the bar's record toggle still works. */
  auto_screenshots: boolean;
  /** `8 | 4 | 2` — screen frame-rate cap; a write restarts a live capture. */
  fps: number;
  /** Summary focus instruction (template text or custom); `''` = Meeting. */
  summary_prompt: string;
}

/** `presets_list` row — built-ins (`b:` ids) then `prompts.custom`
 *  (`u:` ids). No kind field: a `text` containing `{input}` expands
 *  into the sent message (with `{lang}` → the param badge's language);
 *  anything else appends silently to that send's system prompt. */
export interface Preset {
  id: string;
  name: string;
  text: string;
}

/** `[prompts]` section — user presets only. */
export interface PromptPrefs {
  custom: Preset[];
}

/** `[memory]` section — the consent-gated local memory extractor. Off by
 *  default; `provider`/`model` are a DEDICATED selection independent of
 *  the Ask failover chain (`''`/`''` = unconfigured). */
export interface MemoryPrefs {
  enabled: boolean;
  provider: string;
  model: string;
}

/** `memory_list` / `memory_update` row (storage.rs `Memory`). */
export interface Memory {
  id: number;
  category: 'identity' | 'preference';
  attribute: string;
  value: string;
  confidence: number;
  basis: 'explicit' | 'inferred';
  source: 'automatic' | 'manual';
  source_session_id: number | null;
  source_message_id: number | null;
  created_at: number;
  updated_at: number;
}

/** `[agents.<id>]` entry — binary path override, per-agent spawn cwd,
 *  and raw extra argv appended to every invocation. */
export interface AgentEntry {
  command: string;
  workdir: string;
  extra_args: string[];
}

/** `[agents]` section — local coding-agent CLIs. Serde `flatten`s the
 *  per-cli-agent entries onto this object, so the wire shape is
 *  `{workdir: string, "<agent-id>": AgentEntry}` — there is no
 *  `agents`/`entries` key. The shared `workdir` is the spawn cwd for
 *  agents without a per-entry override. */
export interface AgentPrefs {
  workdir: string;
  [agentId: string]: AgentEntry | string;
}

/** `agents_status` row — detection for Settings → Providers cli rows. */
export interface AgentStatus {
  id: string;
  installed: boolean;
  resolved_path: string;
  version: string;
  auth_hint: string;
  workdir: string;
}

/** `[tools]` section — "Always allow" grants plus built-in disables.
 *  `allowed` may hold `mcp:<server>:<tool>` names (grantable but never
 *  disablable — removing an MCP tool means removing its server). */
export interface ToolPrefs {
  allowed: string[];
  disabled: string[];
}

/** One `[[mcp.servers]]` row — a lazily-spawned stdio MCP server.
 *  `env` is plaintext in config.toml (0644) like every non-secret pref —
 *  never put real secrets in it. `skip_serializing_if` omits `args`/`env`
 *  on the wire when empty, so both keys are absent on most rows. */
export interface McpServerPref {
  /** `[a-z0-9-]{1,32}`, unique — the `mcp:<name>:<tool>` namespace segment. */
  name: string;
  command: string;
  args?: string[];
  env?: Record<string, string>;
  /** Toggled off in Settings — never spawned. Absent means live. */
  disabled?: boolean;
}

/** `[mcp]` section — stdio MCP server rows. `skip_serializing_if` omits
 *  `servers` when empty, so the key is absent on every config with no
 *  rows — read as `config.mcp.servers ?? []`. */
export interface McpPrefs {
  servers?: McpServerPref[];
}

/** `config_get` / `config_set` return / `config:changed` payload. */
export interface Config {
  app: AppPrefs;
  models: ModelPrefs;
  providers: ProviderPrefs;
  recording: RecordingPrefs;
  hotkeys: Record<string, string>;
  window: WindowPrefs;
  compat: CompatPrefs;
  vision: VisionPrefs;
  prompts: PromptPrefs;
  memory: MemoryPrefs;
  agents: AgentPrefs;
  tools: ToolPrefs;
  mcp: McpPrefs;
}

/** `session_list` row (storage.rs `Session`; `kind` is the `type` column). */
export interface Session {
  id: number;
  kind: string;
  title: string | null;
  /** Retained recording path (`~/.marvis/audios/recording_*.wav`) — listen only. */
  audio_file: string | null;
  /** STT engine label that captured the session — listen only; null on
   *  ask rows and sessions written before the column existed. */
  stt: string | null;
  started_at: number;
  ended_at: number | null;
  last_active_at: number;
}

/** A managed image attached to a `messages` row (storage.rs
 *  `MessageAttachment`) — `path` points under `~/.marvis/attachments`
 *  and renders via `convertFileSrc`; `name` is the original filename
 *  (alt text). Empty on text-only turns and rows written before
 *  attachments existed. */
export interface MessageAttachment {
  id: number;
  message_id: number;
  name: string;
  path: string;
  mime: string;
  bytes: number;
  /** Order within the message — the provider image-part order. */
  position: number;
}

/** `session_get` row (storage.rs `Message`). */
export interface Message {
  id: number;
  session_id: number;
  role: string;
  content: string;
  /** Attached images — user rows only. */
  attachments: MessageAttachment[];
  /** Answering-provider metadata — assistant rows only; `null` on rows
   * written before the columns existed and on user rows. */
  provider: string | null;
  model: string | null;
  tokens_in: number | null;
  tokens_out: number | null;
  /** The armed `instruct` preset id — user rows only. */
  preset: string | null;
  ts: number;
}

export interface Transcript {
  /** Start in the retained recording; null for older turns. */
  audio_start_ms: number | null;
  id: number;
  session_id: number;
  speaker: 'me' | 'them';
  /** Diarized voice cluster within `speaker`'s channel — null when the
   * session ran without diarization or the turn was unlabelable. */
  speaker_idx: number | null;
  content: string;
  ts: number;
}

export interface ListenSummary {
  id: number;
  session_id: number;
  tldr: string;
  bullets: string[];
  follow_ups: string[];
  topic: string | null;
  created_at: number;
  updated_at: number;
}

// ---------------------------------------------------------------------------
// keystore
// ---------------------------------------------------------------------------

export const keystoreStatus = () => invoke<KeystoreStatus>('keystore_status');

/** Stores the key after validation: normal LLM keys are live-probed;
 * Deepgram keys are trimmed and accepted after non-empty shape validation
 * without a live provider probe. */
export const keystoreSetKey = (provider: string, key: string) =>
  invoke<KeystoreStatus>('keystore_set_key', { provider, key });

export const keystoreRemoveKey = (provider: string) =>
  invoke<KeystoreStatus>('keystore_remove_key', { provider });

// ---------------------------------------------------------------------------
// models
// ---------------------------------------------------------------------------

/** Probe a candidate key without storing it. */
export const modelValidateKey = (provider: string, key: string) =>
  invoke<ModelValidation>('model_validate_key', { provider, key });

export const modelGetSelected = () =>
  invoke<ModelSelection | null>('model_get_selected');

/** Writes `providers.models.<id>` — per-provider model memory, not the
 * failover order (that's `providersReorder`). Returns the EFFECTIVE
 * selection (chain head) — `null` when no provider is usable. */
export const modelSetSelected = (provider: string, model: string) =>
  invoke<ModelSelection | null>('model_set_selected', { provider, model });

/** One section of `model_list_available` — devin's `families` group
 *  their variants under a `family_label`; flat listings report a single
 *  `label: ""` group. */
export interface ModelGroup {
  label: string;
  models: string[];
}

/** Static per-provider list; Ollama resolves its daemon's `/api/tags`,
 *  agent CLIs their own listings (devin's family groups). */
export const modelListAvailable = (provider: string) =>
  invoke<ModelGroup[]>('model_list_available', { provider });

/** Persist the drag order — must be a permutation of the catalog ids. */
export const providersReorder = (order: string[]) =>
  invoke<Config>('providers_reorder', { order });

/** Flip one provider's enabled switch (`providers.disabled`). */
export const providerSetEnabled = (provider: string, enabled: boolean) =>
  invoke<Config>('provider_set_enabled', { provider, enabled });

/** Writes `providers.efforts.<id>` — the agent's effort level; `''`
 * clears to provider default. Returns the full Config. */
export const providerSetEffort = (provider: string, effort: string) =>
  invoke<Config>('provider_set_effort', { provider, effort });

// ---------------------------------------------------------------------------
// agents — local coding-agent CLIs
// ---------------------------------------------------------------------------

/** Probe every cli agent's binary — installed?, where, which version.
 *  Read-only; missing binaries resolve as data, not errors. */
export const agentsStatus = () => invoke<AgentStatus[]>('agents_status');

// ---------------------------------------------------------------------------
// tools — the ask agentic loop's built-in catalog + Settings toggles
// ---------------------------------------------------------------------------

/** `tools_status` row — one built-in's spec merged with its
 *  enabled/granted state (`enabled` = not in `[tools].disabled`,
 *  `granted` = in `[tools].allowed`). */
export interface ToolInfo {
  name: string;
  description: string;
  parameters: Record<string, unknown>;
  enabled: boolean;
  granted: boolean;
}

/** Every built-in tool, enabled or not — the Settings → Tools list. */
export const toolsStatus = () => invoke<{ tools: ToolInfo[] }>('tools_status');

/** Toggle a built-in — writes `[tools].disabled`. */
export const toolSetDisabled = (name: string, disabled: boolean) =>
  invoke<Config>('tool_set_disabled', { name, disabled });

/** Grant/revoke "always allow" — writes `[tools].allowed`. Accepts
 *  `mcp:<server>:<tool>` names so MCP grants work when they land. */
export const toolSetGrant = (name: string, granted: boolean) =>
  invoke<Config>('tool_set_grant', { name, granted });

/** `mcp_status`/`mcp_reload` per-tool row — a cached namespaced MCP
 *  tool with its grant state merged server-side. */
export interface McpToolStatus {
  name: string;
  description: string;
  granted: boolean;
}

/** `mcp_status`/`mcp_reload` per-server row — `state` drives the
 *  badge: `alive` (tools cached), `dead` (error carried, cache kept),
 *  `not_spawned` (never needed yet — servers spawn lazily). */
export interface McpServerStatus {
  name: string;
  command: string;
  args: string[];
  state: 'alive' | 'dead' | 'not_spawned' | 'disabled';
  error: string | null;
  tools: McpToolStatus[];
}

/** Per-configured-server runtime state — read-only, never spawns. */
export const mcpStatus = () => invoke<{ servers: McpServerStatus[] }>('mcp_status');

/** Kill + respawn every server and refresh its tools — the recovery
 *  path after editing rows or un-wedging a dead server. Resolves to
 *  the same payload as `mcpStatus`. */
export const mcpReload = () => invoke<{ servers: McpServerStatus[] }>('mcp_reload');

// ---------------------------------------------------------------------------
// ask
// ---------------------------------------------------------------------------

/** One normalized image heading to `ask_send` — `jpegBase64` is the
 *  webview-normalized JPEG (no `data:` prefix); `name` is the original
 *  filename kept as display metadata only. */
export interface AskImageInput {
  name: string;
  jpegBase64: string;
}

/** `ask_send` options — every field optional; see `askSend`. */
export interface AskSendOpts {
  /** The bar's Cmd/Ctrl+Enter — the explicit attach flag; a screen read
   *  runs even when the text shows no intent. */
  withScreen?: boolean;
  /** Bind the send to a listen doc — its own ask session (one chat per
   *  doc), its summary+transcript as the meeting context. */
  listenId?: number;
  /** Arm a preset for this send only. */
  presetId?: string;
  /** The `{lang}` badge's edited value (`undefined` → the configured
   *  main language). */
  presetLang?: string;
  /** Normalized image attachments — already JPEG-encoded via
   *  `image-attachments.ts`; max four, each ≤20 MiB pre-normalization. */
  attachments?: AskImageInput[];
}

/** Fire-and-forget: returns after pre-flight; tokens stream as `ask:*`.
 *  Resolves `false` when the send was refused — that session already
 *  has a live run — so the composer can keep the draft. */
export const askSend = (text: string, opts: AskSendOpts = {}) =>
  invoke<boolean>('ask_send', {
    text,
    withScreen: opts.withScreen ?? false,
    listenId: opts.listenId,
    presetId: opts.presetId,
    presetLang: opts.presetLang,
    attachments: opts.attachments ?? [],
  });

/** The bar's camera affordance — a screen-only ask (fixed prompt,
 *  frame required). */
export const askSendScreenOnly = () => invoke<void>('ask_send_screen_only');

/** Regenerate the last reply — re-asks the session's last user turn
 *  without persisting a duplicate user row. */
export const askRetry = () => invoke<void>('ask_retry');

export const askClose = () => invoke<void>('ask_close');

/** The composer's stop — cancels ONE session's in-flight run; every
 *  other session's run streams on. (`ask_close` is collapse-only.) */
export const askStop = (sessionId: number) =>
  invoke<void>('ask_stop', { sessionId });

/** `ask_runs` row — one run's resync snapshot, keyed by the session it
 *  writes into. */
export interface AskRunSnapshot {
  /** The session the run belongs to — `null` on the sessionless
   *  pre-flight orphan (errors that fire before a session exists). */
  session_id: number | null;
  /** The run's generation — the newest-run bound for stale packets
   *  (`run` on every `ask:*` event). */
  run?: number;
  state: 'idle' | 'loading' | 'streaming';
  question: string;
  response: string;
  /** Last `ask:error` payload or `null` — re-delivers a pre-flight
   * error that fired before this webview's `listen()` was up. */
  error: { message: string; needs_setup?: boolean } | null;
  /** The in-flight user turn's persisted attachments — mirrors the
   * `loading` event's `attachments` key for resync. */
  attachments: MessageAttachment[];
  /** Tool approvals still waiting on the user for this run — the
   * approval card resyncs them on remount (the `ask:tool` emit can
   * race the webview's listener). Absent on the sessionless orphan. */
  pending_tools?: {
    call_id: string;
    tool: string;
    summary: string;
    session_id: number | null;
  }[];
}

/** Every run's tail — a remounting chat folds its own session's entry;
 *  the activity mirror folds them all. */
export const askRuns = () => invoke<AskRunSnapshot[]>('ask_runs');

/** Answer a pending tool approval — `run` + `callId` come from the
 * `ask:tool` event (or `AskRunSnapshot.pending_tools` on resync).
 * Unknown/expired keys are a silent no-op server-side. */
export const askToolRespond = (
  run: number,
  callId: string,
  decision: 'allow_once' | 'always' | 'deny',
) => invoke<void>('ask_tool_respond', { run, callId, decision });

// ---------------------------------------------------------------------------
// presets
// ---------------------------------------------------------------------------

/** The merged preset list — built-ins then customs. */
export const presetsList = () => invoke<Preset[]>('presets_list');

/** Open the preset palette — the small glass overlay left-aligned to
 *  `anchorX` (the composer caret's x in viewport px; omitted →
 *  pointer/center fallback) and, while a card is up, popped above
 *  `anchorY` (the composer row's top edge in viewport px — the row is
 *  the card's bottom footer, nowhere near the pill edge when the card
 *  grows down). `query` seeds the filter (a `/token`'s name part);
 *  `focused` picks the mode — wand/right-click pass true (key-focused
 *  menu), a `/`-typed open passes false so the composer keeps typing
 *  (the filter then streams over `palette:query` and nav keys forward
 *  over `palette:key`). */
export const presetsPaletteOpen = (
  anchorX?: number,
  anchorY?: number,
  query?: string,
  focused?: boolean,
) => invoke<void>('presets_palette_open', { anchorX, anchorY, query, focused });

/** A palette row pick — the backend closes the palette, refocuses the
 *  bar, and emits the chosen preset as `bar:preset-pick`. */
export const presetsPaletteSelect = (id: string) =>
  invoke<void>('presets_palette_select', { id });

/** The palette's keyed dismiss (Esc — click-away blur and the bar's
 *  own blur hide it without this call). */
export const presetsPaletteClose = () => invoke<void>('presets_palette_close');

/** Forward a composer key to the unfocused palette — `/`-mode nav
 *  (`ArrowUp`, `ArrowDown`, `Enter`, `Tab`, `Escape`, `Home`, `End`)
 *  rides `palette:key`. */
export const presetsPaletteKey = (key: string) =>
  invoke<void>('presets_palette_key', { key });

/** Push the composer's `/token` as the palette's live filter query. */
export const presetsPaletteQuery = (query: string) =>
  invoke<void>('presets_palette_query', { query });

/** The palette view's content-height report — the window hugs the
 *  list (auto-fit, capped + scrolling server-side). */
export const presetsPaletteHeight = (height: number) =>
  invoke<void>('presets_palette_height', { height });

// ---------------------------------------------------------------------------
// listen
// ---------------------------------------------------------------------------

export interface ListenErrorPayload {
  message: string;
  needs_setup: boolean;
}

export interface ListenStatus {
  state: 'idle' | 'listening' | 'paused' | 'error';
  provider: string | null;
  session_id: number | null;
  audio_file: string | null;
  turns: number;
  mic: boolean;
  error: ListenErrorPayload | null;
  /** Session start epoch — elapsed = (paused_since ?? now) - started_at - paused_secs. */
  started_at: number | null;
  paused_secs: number;
  paused_since: number | null;
}

export interface VoiceModelCatalogEntry {
  id: 'tiny' | 'base' | 'small';
  filename: string;
  label: string;
  description: string;
  bytes: number;
}

export interface WhisperInstalledModel {
  id: string;
  filename: string;
  installed: boolean;
  bytes: number;
}

export interface WhisperDownload {
  model: string;
  received: number;
  total: number;
}

export type WhisperBinarySource = 'Bundled' | 'Path' | 'Homebrew' | 'User';

export interface WhisperBinaryStatus {
  available: boolean;
  source: WhisperBinarySource | null;
}

export interface WhisperStatus {
  binary: string | null;
  binary_status: WhisperBinaryStatus;
  models: WhisperInstalledModel[];
  download: WhisperDownload | null;
}

export const listenStart = () => invoke<ListenStatus>('listen_start');
export const listenStop = () => invoke<void>('listen_stop');
export const listenPause = () => invoke<void>('listen_pause');
export const listenResume = () => invoke<void>('listen_resume');
export const listenStatus = () => invoke<ListenStatus>('listen_status');
export const voiceModelsCatalog = () =>
  invoke<VoiceModelCatalogEntry[]>('voice_models_catalog');
export const whisperStatus = () => invoke<WhisperStatus>('whisper_status');
export const whisperDownload = (model: string) =>
  invoke<void>('whisper_download', { model });
export const whisperCancelDownload = () =>
  invoke<void>('whisper_cancel_download');
export const whisperRemoveModel = (model: string) =>
  invoke<WhisperStatus>('whisper_remove_model', { model });

export interface SherpaInstalledModel {
  id: string;
  label: string;
  description: string;
  bytes: number;
  /** What the model is for — only `stt` entries may be selected as the
   * transcription model; `speaker-embedding` feeds diarization and
   * `punctuation` restores casing/punctuation in sherpa transcripts. */
  kind: 'stt' | 'speaker-embedding' | 'punctuation';
  installed: boolean;
}

export interface SherpaStatus {
  models: SherpaInstalledModel[];
  download: WhisperDownload | null;
}

export const sherpaStatus = () => invoke<SherpaStatus>('sherpa_status');
export const sherpaDownload = (model: string) =>
  invoke<void>('sherpa_download', { model });
export const sherpaCancelDownload = () =>
  invoke<void>('sherpa_cancel_download');
export const sherpaRemoveModel = (model: string) =>
  invoke<SherpaStatus>('sherpa_remove_model', { model });

// ---------------------------------------------------------------------------
// voice enrollment — the stored voiceprint pins mic speaker 0 to "You"
// ---------------------------------------------------------------------------

export interface VoiceprintStatus {
  enrolled: boolean;
  recording: boolean;
}

export interface VoiceEnrollResult {
  seconds: number;
}

export const voiceprintStatus = () =>
  invoke<VoiceprintStatus>('voiceprint_status');
export const voiceEnrollStart = () => invoke<void>('voice_enroll_start');
export const voiceEnrollStop = () =>
  invoke<VoiceEnrollResult>('voice_enroll_stop');
export const voiceEnrollCancel = () => invoke<void>('voice_enroll_cancel');
export const voiceprintRemove = () => invoke<void>('voiceprint_remove');

// ---------------------------------------------------------------------------
// dictation
// ---------------------------------------------------------------------------

export interface DictationErrorPayload {
  message: string;
  needs_setup: boolean;
}

/** `dictation_start` / `dictation_status` return — same wire shape as the
 * `dictation:state` event. */
export interface DictationStatus {
  state: 'idle' | 'listening' | 'error';
  provider: string | null;
  error: DictationErrorPayload | null;
}

/** `dictation_stop` return / `dictation:draft` payload. `final` is
 * serde-renamed from `finality` — only the authoritative stop draft
 * arrives `final: true`. */
export interface DictationDraftPayload {
  text: string;
  final: boolean;
}

/** Mic-only dictation into the Ask input — mutually exclusive with
 * meeting Listen; the backend rejects a conflicting start either way. */
export const dictationStart = () => invoke<DictationStatus>('dictation_start');

/** Idempotent — resolves to the authoritative final draft (empty when
 * nothing was dictated). */
export const dictationStop = () =>
  invoke<DictationDraftPayload>('dictation_stop');

/** Live status for the bar's mount-time resync. */
export const dictationStatus = () =>
  invoke<DictationStatus>('dictation_status');

// ---------------------------------------------------------------------------
// windows
// ---------------------------------------------------------------------------

export const windowToggleAll = () => invoke<void>('window_toggle_all');

// ---------------------------------------------------------------------------
// alert toast
// ---------------------------------------------------------------------------

/** `alert_show` arg / `alert typography` payload — informational only. */
export interface AlertPayload {
  message: string;
}

/** Raise the toast — the bar's only error surface (the pill has no room). */
export const alertShow = (message: string) =>
  invoke<void>('alert_show', { message });

/** Fire-and-forget `alertShow` — every bar error goes to the alert
 *  window, and a failed toast must never become an unhandled rejection. */
export const raise = (message: string) =>
  void alertShow(message).catch(() => {});

/** The live payload, or `null` — read on mount in case the emit raced. */
export const alertCurrent = () => invoke<AlertPayload | null>('alert_current');

export const alertDismiss = () => invoke<void>('alert_dismiss');

/** Same entry point as `Cmd`/`Ctrl+,` and the tray's Settings item —
 * opens the decorated `prefs` window in settings mode (any gate state).
 * `section` deep-links a prefs surface (`'providers.agents'` …); no
 * arg opens the window at its default surface. */
export const windowShowSettings = (section?: string) =>
  invoke<void>('window_show_settings', { section });

/** The prefs window in onboarding mode — the sidebar's "Re-run setup". */
export const windowShowOnboarding = () =>
  invoke<void>('window_show_onboarding');

export const windowHidePrefs = () => invoke<void>('window_hide_prefs');

/** The mode + deep-link section `prefs` was last shown in — read on
 * mount so a `prefs:mode` emit that raced the loading webview still
 * lands. `section` is `''` when the show carried none. */
export const prefsMode = () =>
  invoke<{ mode: string; section: string }>('prefs_mode');

/** Bar edge picker — `'top'|'bottom'|'left'|'right'`; snaps the bar and
 * the resulting position persists via the Moved→debounce write. */
export const windowSnapEdge = (edge: string) =>
  invoke<void>('window_snap_edge', { edge });

/** Restore the default bar position — the middle of the primary work
 * area. Persists via the same Moved→debounce write. */
export const windowRecenter = () => invoke<void>('window_recenter');

/** Nearest work-area edge of the live bar — the picker's current value. */
export const windowBarEdge = () => invoke<string>('window_bar_edge');

/** The bar's idle-state right-click — pops the shared native menu
 * (the same items the tray icon shows) under the cursor. */
export const barContextMenu = () => invoke<void>('bar_context_menu');

/** Dev-only (`import.meta.env.DEV`): open THIS window's web inspector —
 * the right-click path for windows with no shared menu (prefs, alert).
 * The Rust side no-ops in release builds. */
export const openDevTools = () => invoke<void>('open_devtools');

/** Reports the whole card's desired TOTAL window height — expanded
 * mode only; the backend clamps [104, free space]. */
export const windowAdjustHeight = (height: number) =>
  invoke<void>('window_adjust_height', { height });

/** Direct card open/close — the mic button's listen mode and the
 * permission-needed collapse use it (toggle would close an open card
 * when the user only wants to switch modes). */
export const windowSetChatOpen = (open: boolean) =>
  invoke<void>('window_set_chat_open', { open });

/** Bring the bar window to the front and focus it. Used by the global
 * bring-to-front hotkey and by explicit menu-driven conversation reveals. */
export const windowFocusBar = () => invoke<void>('window_focus_bar');

/** Bar-local hotkey for the persisted bar-position lock. */
export const windowToggleLock = () => invoke<void>('window_toggle_lock');

/** The pill⇄input morph resizes the window itself (the capsule IS the
 * window under liquid glass) — report `expanded` so Rust can animate
 * the idle 172 ⇄ expanded 600 width change. */
export const windowSetBarExpanded = (expanded: boolean) =>
  invoke<void>('window_set_bar_expanded', { expanded });

/** `'glass' | 'vibrancy' | 'none'` — whether a native material backs the
 * window; CSS strips its fake frost when one does. */
export const surfaceMaterial = () =>
  invoke<'glass' | 'vibrancy' | 'none'>('surface_material');

// ---------------------------------------------------------------------------
// permissions / capture
// ---------------------------------------------------------------------------

export const permissionsStatus = () =>
  invoke<PermissionsStatus>('permissions_status');

/** May show the system prompt; backend re-evaluates the gate afterwards. */
export const permissionsRequestScreen = () =>
  invoke<boolean>('permissions_request_screen');

export const permissionsRequestMic = () =>
  invoke<boolean>('permissions_request_mic');

/** `section` is the full pane name, e.g. `'Privacy_ScreenCapture'`. */
export const permissionsOpenPrefs = (section: string) =>
  invoke<void>('permissions_open_prefs', { section });

export const captureStart = () => invoke<CaptureStatus>('capture_start');
export const captureStop = () => invoke<CaptureStatus>('capture_stop');
export const captureStatus = () => invoke<CaptureStatus>('capture_status');

/** Bar-local recorder hotkey — the menu action's primary-display
 *  toggle, distinct from the record button's picker flow. */
export const captureToggle = () => invoke<void>('capture_toggle');

/** The record button's start path — the native content-sharing picker
 *  (window / display / application). The Rust command returns `()`, so
 *  the invoke resolves null — the authoritative snapshot (with `target`)
 *  lands as the `capture:state` emit; cancel is a silent no-op. */
export const capturePickAndStart = () => invoke<void>('capture_pick_and_start');

/** One shareable target offered by the picker — meta only; thumbs
 *  arrive over `picker:thumb`. `id` is the opaque `"d:"/"w:"/"a:"`
 *  resolver key `capturePickSelect` echoes back. */
export interface PickCandidate {
  id: string;
  kind: 'display' | 'window' | 'app';
  label: string;
  sub: string | null;
  w: number;
  h: number;
  /** "app" only — the window id whose thumb this card reuses. */
  thumb_of: string | null;
}

/** Idle record button — hides the bar, opens the picker window. */
export const capturePickBegin = () => invoke<void>('capture_pick_begin');
/** Meta list for the picker grid; thumbs follow on `picker:thumb`. */
export const capturePickList = () =>
  invoke<PickCandidate[]>('capture_pick_list');
/** Card click — resolves void; rejects with a string error on
 *  stale ids. */
export const capturePickSelect = (id: string) =>
  invoke<void>('capture_pick_select', { id });
/** Esc / Cancel — drops the picker, restores the bar. */
export const capturePickCancel = () => invoke<void>('capture_pick_cancel');

// ---------------------------------------------------------------------------
// sessions
// ---------------------------------------------------------------------------

export const sessionList = () => invoke<Session[]>('session_list');

export const sessionGet = (id: number) =>
  invoke<Message[]>('session_get', { id });

export const transcriptsFor = (id: number, limit?: number) =>
  invoke<Transcript[]>('transcripts_for', { id, limit });

export const summaryLatest = (id: number) =>
  invoke<ListenSummary | null>('summary_latest', { id });

export const sessionDelete = (id: number) =>
  invoke<void>('session_delete', { id });

/** End the active session of `kind` — ChatSection's "New chat". */
export const sessionEndActive = (kind: string) =>
  invoke<boolean>('session_end_active', { kind });

/** Resume a past chat session — ends the open one, reopens `id`. */
export const sessionResume = (id: number) =>
  invoke<boolean>('session_resume', { id });

/** Document export: native save dialog + write, `null` on cancel. The
 *  name is only a suggestion — the picker owns the final path. */
export const saveTextFile = (suggestedName: string, contents: string) =>
  invoke<string | null>('save_text_file', { suggestedName, contents });

/** Session WAV export: native save dialog + byte-for-byte copy. */
export const saveAudioFile = (sessionId: number, suggestedName: string) =>
  invoke<string | null>('save_audio_file', { sessionId, suggestedName });

// ---------------------------------------------------------------------------
// memory — the consent-gated local profile rows; every successful
// mutation also lands as a `memory:changed` broadcast
// ---------------------------------------------------------------------------

export const memoryList = () => invoke<Memory[]>('memory_list');

/** Manual edit — marks the row `source = 'manual'` so extraction can't
 * overwrite it. Resolves to the updated row; rejects `'Memory not
 * found'` on a stale id. */
export const memoryUpdate = (id: number, value: string) =>
  invoke<Memory>('memory_update', { id, value });

export const memoryDelete = (id: number) =>
  invoke<void>('memory_delete', { id });

/** `memory_history` row (storage.rs `MemoryHistory`) — one audit entry
 *  per add/edit/delete of a fact; survives the fact's own deletion. */
export interface MemoryHistory {
  id: number;
  memory_id: number;
  category: string;
  attribute: string;
  event: 'add' | 'update' | 'delete';
  old_value: string | null;
  new_value: string | null;
  source: 'automatic' | 'manual';
  created_at: number;
}

/** One fact's audit trail, oldest first. */
export const memoryHistory = (id: number) =>
  invoke<MemoryHistory[]>('memory_history', { id });

// ---------------------------------------------------------------------------
// config / app
// ---------------------------------------------------------------------------

export const configGet = () => invoke<Config>('config_get');

/**
 * Writable keys only: `hotkeys.<action>`, `window.bar_x`, `window.bar_y`
 * (number sets, null clears), `app.onboarding_done` (bool),
 * `app.appearance` (`'auto'|'light'|'dark'`), `app.accent` (`'#rrggbb'`,
 * `''` resets), `app.main_language` (`'en'|'zh'|'ja'|'ko'|'fr'|'es'`),
 * `compat.name`, `compat.base_url` (http(s) URL, `''`
 * clears), `compat.api_mode` (`'auto'|'responses'|'chat'`),
 * `vision.provider` (`''` or a vision-capable provider id),
 * `vision.models.<id>` (string; `''` removes),
 * `recording.auto_screenshots` (bool), `recording.fps` (`8|4|2`),
 * `recording.summary_prompt` (string),
 * `prompts.custom` (array of `{id, name, text}` presets —
 * replaces the whole list),
 * `mcp.servers` (array of `{name, command, args, env}` rows —
 * replaces the whole list). Provider
 * order/switches/models go through `providersReorder`/
 * `providerSetEnabled`/`modelSetSelected`. Every successful write
 * broadcasts `config:changed` and resolves to the full updated config.
 */
export const configSet = (key: string, value: unknown) =>
  invoke<Config>('config_set', { key, value });

export const quitApplication = () => invoke<void>('quit_application');

/** Webview diagnostics → the app's own log (`[webview]` prefix) —
 *  runtime visibility for component paths `console.log` can't reach
 *  without devtools. Fire-and-forget; a dead bridge must never throw
 *  inside a component. */
export const logJs = (msg: string) => {
  try {
    void invoke<void>('log_js', { msg }).catch(() => {});
  } catch {
    /* diagnostics must never throw inside a component */
  }
};
