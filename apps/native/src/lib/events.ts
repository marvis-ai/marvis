/**
 * Tauri event contract — names mirror the `EV_*` constants in
 * `src-tauri/src/` (lib, ask, voice_models, sherpa_models); change both
 * sides together.
 */
import { useEffect, useRef } from 'react';
import { listen } from '@tauri-apps/api/event';

/** Broadcast to every window: `{ gate: Gate }` (lib.rs `transition_gate`). */
export const EV_APP_STATE = 'app:state';
/** Broadcast after every keystore mutation; payload = `KeystoreStatus`. */
export const EV_KEYSTORE_CHANGED = 'keystore:changed';
/** Ask stream protocol (ask.rs), emitted to the `bar` window only.
 *  Runs are per-session and concurrent — every `ask:*` packet carries
 *  `run` (the run's generation, retired on the terminal `idle`: a
 *  finished or `ask_stop`-killed run's in-flight deliveries drop)
 *  and, past session resolution, `session_id` — the conversation the
 *  run writes into: New Chat / resume never kill it, so a detached
 *  run's packets drop on a view showing a different session, and the
 *  composer busies only on ITS conversation's run. */
// `loading` also carries `question` — the run's submitted text — plus
// `attachments` (MessageAttachment[]) when the user turn has images,
// and the run-boundary fields the chat folds on: `attempt` (0-based
// failover index — >0 is a retry of the same run, never a new turn)
// and `regenerate` (ask_retry's re-ask — resets the tail pair in
// place). A same-text re-send is attempt 0 of a fresh run, so it
// appends like the persisted history shows.
export const EV_ASK_STATE = 'ask:state'; // { state: 'loading'|'streaming'|'idle', question?: string, preset?, attachments?: MessageAttachment[], run?: number, session_id?: number, attempt?: number, regenerate?: boolean }
export const EV_ASK_CHUNK = 'ask:chunk'; // { text: string, run?: number, session_id?: number }
export const EV_ASK_DONE = 'ask:done'; // { full, provider, model, usage, run?: number, session_id?: number } — who answered
export const EV_ASK_ERROR = 'ask:error'; // { message: string, needs_setup?: bool, run?: number, session_id?: number }
/** Emitted to the `bar` window when the agentic loop needs a tool
 *  decision — the approval card answers via `askToolRespond`.
 *  Payload `{ call_id, tool, summary }` plus the usual run/session tags. */
export const EV_ASK_TOOL = 'ask:tool';
/** `ask:tool` payload — one tool call waiting on the approval card.
 *  `summary` is the server-rendered, ~280-char arg preview; `run` +
 *  `session_id` ride the shared emit fold like every `ask:*` packet. */
export interface AskToolPayload {
  call_id: string;
  tool: string;
  summary: string;
  run?: number;
  session_id?: number | null;
}
/** Emitted to the `bar` window when a session's generated title lands
 *  (ask.rs title sidecar) — the history list re-reads to swap
 *  its first-question fallback. */
export const EV_SESSIONS_CHANGED = 'sessions:changed'; // { id: number }
/** Listen lifecycle, transcript, summary, and terminal error events. */
export const EV_LISTEN_STATE = 'listen:state';
export const EV_LISTEN_TURN = 'listen:turn';
export const EV_LISTEN_SUMMARY = 'listen:summary';
export const EV_LISTEN_ERROR = 'listen:error';
/** Dictation lifecycle, live draft, and terminal error events — emitted to
 * the `bar` window only (lib.rs `emit_dictation_*`). */
export const EV_DICTATION_STATE = 'dictation:state';
export const EV_DICTATION_DRAFT = 'dictation:draft';
export const EV_DICTATION_ERROR = 'dictation:error';
/** Whisper model download byte progress; contains no URL or local path. */
export const EV_WHISPER_DOWNLOAD_PROGRESS = 'whisper:download-progress';
/** Whisper model download failure; contains only the model and safe error text. */
export const EV_WHISPER_DOWNLOAD_ERROR = 'whisper:download-error';
/** The `*:download-*` payload shapes — whisper and sherpa downloads carry
 * identical fields over their own event names. */
export interface DownloadProgressPayload {
  model: string;
  received: number;
  total: number;
}
export interface DownloadErrorPayload {
  model: string;
  message: string;
}
export type WhisperDownloadProgressPayload = DownloadProgressPayload;
export type WhisperDownloadErrorPayload = DownloadErrorPayload;
export const EV_SHERPA_DOWNLOAD_PROGRESS = 'sherpa:download-progress';
export const EV_SHERPA_DOWNLOAD_ERROR = 'sherpa:download-error';
export type SherpaDownloadProgressPayload = DownloadProgressPayload;
export type SherpaDownloadErrorPayload = DownloadErrorPayload;
export interface ListenStatePayload {
  state: 'idle' | 'listening' | 'paused' | 'error';
  provider: string | null;
  session_id: number | null;
  audio_file: string | null;
  mic: boolean;
  error: ListenErrorPayload | null;
  started_at: number | null;
  paused_secs: number;
  paused_since: number | null;
}
export interface ListenTurnPayload {
  /** Start in the retained recording; null for older turns. */
  audio_start_ms: number | null;
  speaker: 'me' | 'them';
  /** Diarized voice cluster within `speaker`'s channel — null when
   * diarization is off or the turn was unlabelable. */
  speaker_idx: number | null;
  text: string;
  ts: number;
  session_id: number;
  final: boolean;
}
export interface ListenSummaryPayload {
  tldr: string;
  bullets: string[];
  follow_ups: string[];
  topic: string | null;
}
/** Summary event metadata lets a late background result target its session. */
export interface ListenSummaryEventPayload extends ListenSummaryPayload {
  session_id: number;
}
export interface ListenErrorPayload {
  message: string;
  needs_setup: boolean;
}
/** `dictation:state` payload — the whole durable `DictationStatus`. */
export interface DictationStatePayload {
  state: 'idle' | 'listening' | 'error';
  provider: string | null;
  error: DictationErrorPayload | null;
}
/** `dictation:draft` payload — `final` only on the authoritative stop
 * draft; live snapshots are `final: false`. */
export interface DictationDraftPayload {
  text: string;
  final: boolean;
}
export interface DictationErrorPayload {
  message: string;
  needs_setup: boolean;
}
/** Emitted to the `alert` window only — the toast payload (lib.rs
 * `show_alert`); `{ message }`. */
export const EV_ALERT_SHOW = 'alert:show';
/** Emitted to the `bar` window only — the shared menu's Start Conversation
 * item. The webview morphs capsule ⇄ input pill; an open card counts as
 * "shown" and collapses. */
export const EV_BAR_TOGGLE_INPUT = 'bar:toggle-input';
/** Emitted to the `bar` window only — the `start_listen` hotkey and the
 * shared menu's Start Listening item. The webview starts a Listen
 * session (a no-op while one is live). */
export const EV_BAR_START_LISTEN = 'bar:start-listen';
/** Emitted to the `bar` window only — the shared menu's History item.
 * The bar-local `show_history` hotkey opens the same surface directly.
 * The webview pins the history section and opens the card. */
export const EV_BAR_SHOW_HISTORY = 'bar:show-history';
/** Emitted to the `bar` window only — a preset palette pick
 * (lib.rs `presets_palette_select`); payload is the full `Preset`. */
export const EV_PRESET_PICK = 'bar:preset-pick';
/** Emitted to the `palette` window on every open (windows/mod.rs
 * `show_palette`) — payload `{ query: string | null }` seeds the
 * view's filter (`/token`-triggered opens pass the token's name part);
 * the view refetches `presets_list` and resets its selection, and the
 * mount-time fetch covers the first-build race. */
export const EV_PALETTE_OPEN = 'palette:open';
/** Emitted to the `palette` window while a `/`-session is live —
 * payload `{ query: string }` is the composer's current `/token`,
 * pushed on every edit so the unfocused palette filters live. */
export const EV_PALETTE_QUERY = 'palette:query';
/** Emitted to the `palette` window while a `/`-session is live —
 * payload `{ key: string }` is a forwarded composer key (`ArrowUp`,
 * `ArrowDown`, `Enter`, `Tab`, `Escape`, `Home`, `End`) — the
 * unfocused palette's whole keyboard contract. */
export const EV_PALETTE_KEY = 'palette:key';
/** Emitted to the `bar` window on every palette hide — pick, Esc,
 * click-away blur, or the bar itself losing focus (windows/mod.rs
 * `hide_palette`); payload `()`. The bar clears its key-forwarding
 * gate on it. */
export const EV_PALETTE_CLOSED = 'bar:palette-closed';
/** Emitted to the bar when a frame exists but screen permission was
 * revoked mid-session (ask.rs) — it flips back to its permission card. */
export const EV_CAPTURE_PERMISSION_NEEDED = 'capture:permission-needed'; // { permission: 'screen' }
/** Broadcast to every window after each capture start/stop transition
 * (lib.rs `emit_capture_state` — fired by the `capture_start`/
 * `capture_stop`/`capture_pick_and_start` commands, gate
 * `enter_main`/`leave_main`, and app teardown); payload =
 * `CaptureStatePayload` `{ running, frames, target }`. */
export const EV_CAPTURE_STATE = 'capture:state';
export interface CaptureStatePayload {
  running: boolean;
  frames: number;
  /** The picker-selected capture scope — `null` on the auto
   *  primary-display path and after a stop. */
  target: { kind: 'display' | 'window' | 'app'; label: string } | null;
}
/** Emitted to the picker window by `show_picker` — the view refetches
 * `capture_pick_list` on it. The view ALSO fetches on mount: first
 * open can emit before this webview's listener exists. */
export const EV_PICKER_OPEN = 'picker:open';
/** Per-candidate thumbnail, emitted to the picker as each renders —
 * `{ id, jpeg }` where jpeg is base64 (pick-list background task). */
export const EV_PICKER_THUMB = 'picker:thumb';
export interface PickerThumbPayload {
  id: string;
  jpeg: string;
}
/** Broadcast after every successful `config_set` — payload is the full
 * `Config`, so windows re-render without a second `config_get`. */
export const EV_CONFIG_CHANGED = 'config:changed';
/** Refresh hint after a memory insert, manual edit, or delete. */
export const EV_MEMORY_CHANGED = 'memory:changed';
/** Emitted to the `prefs` window only — `{mode: "settings"|"onboarding",
 * section: string}`; `section` deep-links a settings surface
 * (`'providers.agents'`, `''` when none). `prefs_mode` is the mount-time
 * read for shows that raced the load. */
export const EV_PREFS_MODE = 'prefs:mode';
/** Broadcast after a background `agents_status` re-probe lands — payload
 * is the fresh `AgentStatus[]`; prefs swaps it in without re-invoking. */
export const EV_AGENTS_STATUS = 'agents:status';

/**
 * `listen<T>(name)` with cleanup. Subscribes once per `name`; the callback
 * is held in a ref so a new `cb` identity each render never triggers a
 * re-subscribe (and the ref always points at the latest render's closure).
 *
 * `active` neutralizes a Tauri race (tauri-apps/tauri#15799): `unlisten`
 * throws when called before the registration eval lands, so the backend
 * listener LEAKS and keeps delivering — under StrictMode's
 * mount→cleanup→mount every event then fires twice (`ask:chunk` doubling
 * streamed text). The flag drops the zombie's deliveries; the catch
 * swallows the racy throw.
 */
export const useTauriEvent = <T>(name: string, cb: (payload: T) => void) => {
  const cbRef = useRef(cb);
  useEffect(() => {
    cbRef.current = cb;
  });

  useEffect(() => {
    let active = true;
    const unlisten = listen<T>(name, (event) => {
      if (active) cbRef.current(event.payload);
    });
    return () => {
      active = false;
      void unlisten.then((u) => u()).catch(() => {});
    };
  }, [name]);
};
