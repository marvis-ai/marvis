//! `AppState` + [`Gate`] — the shared state commands, hotkey dispatch,
//! and deep links touch; managed via `app.manage(...)` in `crate::run`'s
//! `setup` and reached through `State<'_, AppState>` / `AppHandle`.

use crate::*;

/// Frame ring caps from the spec: 120 frames / 64 MB (~60 s horizon).
pub(crate) const RING_MAX_FRAMES: usize = 120;
pub(crate) const RING_MAX_BYTES: usize = 64 * 1024 * 1024;

// ---------------------------------------------------------------------------
// MCP bridge session routing — the types the ask pipeline (writer) and
// the MCP socket server (reader) share. They live here rather than in
// `tools/mcpserver.rs` because that module is `#[cfg(unix)]` while the
// pipeline's registration path compiles on every platform, and because
// `AppState` owns the map like every other cross-cutting share.
// ---------------------------------------------------------------------------

/// The owned share of one ask run's emit closure. The pipeline passes
/// the borrowed form (`&(dyn Fn…)`) around internally; the sessions
/// map needs the `'static` share because the bridge server may emit a
/// card long after any synchronous borrow would end — the same closure,
/// so a routed card is indistinguishable from a native loop's.
pub(crate) type SharedEmit = std::sync::Arc<dyn Fn(&str, serde_json::Value) + Send + Sync>;

/// Everything the bridge server needs to route one cli-originated tool
/// call through the native approval gate as if the cli's model had
/// emitted a native call: the ask run's identity (`run` is the
/// generation — the pending-key/`run`-tag id `ask_tool_respond` echoes
/// back; `session_id` keys the conversation), the emit that lands the
/// card in that exact Ask, and the run's cancel token so a stopped run
/// denies instead of hanging. `registry`/`config`/`pending` are NOT
/// duplicated here — the server holds those shares from startup.
/// Clone is cheap (`Arc` + token + plain ids): the server clones the
/// entry out under one short lock before any `.await` (rule 14).
#[derive(Clone)]
pub(crate) struct McpAskContext {
    pub session_id: Option<i64>,
    pub run: u64,
    pub emit: SharedEmit,
    pub cancel: tokio_util::sync::CancellationToken,
}

/// token → the ask that minted it. Written by the ask pipeline while a
/// cli-candidate run is live (RAII — see [`McpSessionGuard`]), read by
/// the bridge server per ungranted `tools/call`. Leaf lock: inserts/
/// removes/lookups are synchronous and never nest inside another lock,
/// and no guard is ever held across an `.await`.
pub(crate) type McpSessions =
    std::sync::Arc<Mutex<std::collections::HashMap<String, McpAskContext>>>;

/// An empty shared sessions map — the `AppState` field's initializer
/// and the test seam's constructor share the one obvious shape.
pub(crate) fn new_mcp_sessions() -> McpSessions {
    std::sync::Arc::new(Mutex::new(std::collections::HashMap::new()))
}

/// Mint one routing token. Neither `uuid` nor `rand` is vendored
/// (checked `Cargo.toml`), so this is a monotonic counter plus a
/// nanosecond timestamp — collision-free within the process and
/// unguessable enough for its job: the token is a routing key, not a
/// credential (the approval gate is the security boundary, exactly as
/// in the native loop — see the spec's security notes).
pub(crate) fn mint_mcp_session_token() -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let n = COUNTER.fetch_add(1, Ordering::Relaxed);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    format!("mcp-{nanos:x}-{n}")
}

/// RAII registration of one run's [`McpAskContext`] in the sessions
/// map: construction inserts, drop removes — success, error, and
/// cancel paths clean up identically with no removal bookkeeping at
/// any call site.
pub(crate) struct McpSessionGuard {
    sessions: McpSessions,
    token: String,
}

impl McpSessionGuard {
    pub(crate) fn register(sessions: &McpSessions, token: String, context: McpAskContext) -> Self {
        sessions.lock().insert(token.clone(), context);
        Self {
            sessions: std::sync::Arc::clone(sessions),
            token,
        }
    }
}

impl Drop for McpSessionGuard {
    fn drop(&mut self) {
        self.sessions.lock().remove(&self.token);
    }
}

/// Which UI state the bar may show. The card and capture exist only in
/// `Main` — the single global hotkey (show/hide) is chrome-level and
/// registered at startup either way. (Onboarding isn't a gate state —
/// it's a visibility overlay on top: `onboarding_done` is one of `Main`'s
/// two preconditions, so the wizard can never share the screen with the
/// bar's live machinery.)
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Gate {
    /// Onboarding incomplete OR no screen-recording permission — the
    /// permission card covers both (during onboarding the bar is hidden
    /// anyway, so the label never misleads).
    NeedsPermission,
    /// Fully live: card, capture.
    Main,
}

impl Gate {
    /// The `app:state` payload value.
    pub(crate) fn name(self) -> &'static str {
        match self {
            Gate::NeedsPermission => "needs_permission",
            Gate::Main => "main",
        }
    }
}

/// Everything commands, hotkey dispatch, and deep links touch. Field
/// types follow the consumers: `Deps` borrows `&Mutex<…>` (so `keystore`,
/// `config`, `pool` are plain `Mutex`es) while `db`/`ring`/`ask`/`lifecycle`
/// are `Arc`s shared with spawned tasks and the capture callback.
pub struct AppState {
    pub(crate) keystore: Mutex<Keystore>,
    /// `Arc`d like `db`/`ring`: the scheduled memory extraction
    /// re-reads `[memory].enabled` from inside its spawned task —
    /// the snapshot `prepare_hook` checked can go stale while an ask
    /// streams or the extraction queues on the service gate.
    pub(crate) config: Arc<Mutex<Config>>,
    pub(crate) db: Arc<Db>,
    /// Shared per-session handoff boundary — Ask/compaction leases are
    /// coordinated with the production session deletion command.
    pub(crate) lifecycle: Arc<SessionLifecycle>,
    pub(crate) ring: Arc<Mutex<RingBuffer>>,
    pub(crate) capture: Mutex<Option<PlatformCapture>>,
    /// The picker-selected scope reported by `capture:state` (`None` on
    /// the auto primary-display path). Written under the `capture`
    /// lock — it nests inside it, never the reverse.
    pub(crate) capture_target: Mutex<Option<CaptureTarget>>,
    /// Restart inputs, nested under `capture` just like `capture_target`.
    pub(crate) capture_restart: Mutex<Option<CaptureRestart>>,
    pub(crate) ask: Arc<AskService>,
    /// The tool registry the agentic loop executes through — `Arc`'d
    /// like `ask`/`memory` because the spawned stream task outlives the
    /// command borrow. Immutable after startup: tool enable/grant state
    /// lives in `config`, not here.
    pub(crate) tools: Arc<crate::tools::ToolRegistry>,
    /// The MCP server lifecycle — lazily-spawned stdio children whose
    /// tools merge into the registry above (it holds a clone of this
    /// same `Arc`; the field exists for `ensure_all`/`reload`/`status`,
    /// which the registry API doesn't cover).
    pub(crate) mcp: Arc<crate::tools::mcp::McpService>,
    /// The MCP bridge session registry — token → the in-flight cli ask's
    /// approval context. The pipeline writes it per cli-candidate run
    /// (RAII guard); the socket server reads it per ungranted call.
    /// Leaf lock like `alert`.
    pub(crate) mcp_sessions: McpSessions,
    /// Serialized memory extraction (`[memory]`-gated) — shared with
    /// every ask send's `MemoryHook` schedule. Owned like `ask`/`listen`.
    pub(crate) memory: Arc<memory::MemoryService>,
    /// Serialized session compaction — shared with every ask send's
    /// detached `CompactHook` schedule.
    pub(crate) compact: Arc<ask::CompactService>,
    pub(crate) listen: Arc<ListenService>,
    pub(crate) dictation: Arc<DictationService>,
    /// Whisper CLI staged beside the executable by `externalBin`.
    pub(crate) bundled_whisper: Option<std::path::PathBuf>,
    pub(crate) pool: Mutex<WindowPool>,
    /// Currently live set — delta-swapped in place by [`swap_hotkeys`]
    /// (shared pairs are never re-registered; macOS refuses duplicates).
    pub(crate) hotkeys: Mutex<Option<RegisteredHotkeys>>,
    pub(crate) gate: Mutex<Gate>,
    /// Serializes `transition_gate` — the gate swap, its side-effects
    /// (enter/leave Main), and the `app:state` emit must be one critical
    /// section or two overlapping transitions can interleave (stale
    /// emit landing last, or hotkeys/capture from a dead gate state).
    /// The other holders — `capture_start`, `toggle_capture`, and the
    /// picker's `Picked` callback — keep their gate check + capture
    /// start/stop atomic against a concurrent leave-transition the same
    /// way. All holders take locks in the order
    /// `gate_transition` → `gate` → `capture` → `ring`
    /// (`capture_target` nests inside `capture`), so they cannot
    /// deadlock.
    pub(crate) gate_transition: Mutex<()>,
    /// Serializes `listen_start`/`dictation_start` end-to-end — the peer
    /// status check, the mic-permission await, and the service start
    /// must be one critical section or two concurrent first-starts can
    /// both see the peer idle and double-open the microphone. Async so
    /// the guard can be held across the permission await while the
    /// command futures stay `Send`. Listen stop also takes it; dictation's
    /// start/stop epoch already makes a mid-flight start lose safely.
    pub(crate) speech_lifecycle: tokio::sync::Mutex<()>,
    /// Payload of the alert toast currently on screen (`None` when
    /// dismissed). Kept server-side so the toast can re-read it on mount
    /// via `alert_current` — an `alert:show` emit that races the
    /// webview's listener would otherwise be lost.
    pub(crate) alert: Mutex<Option<serde_json::Value>>,
    pub(crate) voice_models: voice_models::VoiceModelManager,
    pub(crate) sherpa_models: sherpa_models::SherpaModelManager,
    /// Owns the voice-enrollment recording lifecycle (mic capture +
    /// voiceprint persistence). Self-contained — no cross-field locking.
    pub(crate) voice_enroll: voiceprint::VoiceEnroll,
    /// `model_list_available` results per provider — the cli listings
    /// spawn binaries and return hundreds of rows, so the picker reads
    /// the cache and a deduped refresh keeps it fresh.
    pub(crate) model_lists: Mutex<ModelListsCache>,
    /// The login-shell PATH capture (`shellenv`) — resolved once per
    /// app run on first use, then shared by every cli resolution and
    /// agent spawn. `Arc`d because the listen summary worker runs on
    /// its own thread+runtime and resolves it there (a recording start
    /// must never block on a slow shell). Async consumers await it;
    /// sync ones (`Deps`) read `get()` and degrade to the process PATH
    /// in the few-seconds startup window before it completes.
    pub(crate) user_path: std::sync::Arc<tokio::sync::OnceCell<String>>,
}

impl AppState {
    /// The ask pipeline's borrow bundle: `db`/`ring`/`memory`/
    /// `lifecycle`/`config` clone their `Arc`s (the spawned stream outlives the
    /// call), the rest are short-lived `&Mutex` borrows used only in
    /// pre-flight. `capture_running` snapshots the capture slot so
    /// `resolve_screen` knows whether ring frames are fresh.
    pub(crate) fn deps(&self) -> ask::Deps<'_> {
        ask::Deps {
            db: Arc::clone(&self.db),
            lifecycle: Arc::clone(&self.lifecycle),
            ring: Arc::clone(&self.ring),
            memory: Arc::clone(&self.memory),
            compact: Arc::clone(&self.compact),
            tools: Arc::clone(&self.tools),
            mcp: Arc::clone(&self.mcp),
            mcp_sessions: Arc::clone(&self.mcp_sessions),
            config: Arc::clone(&self.config),
            capture_running: self
                .capture
                .lock()
                .as_ref()
                .is_some_and(PlatformCapture::is_running),
            keystore: &self.keystore,
            pool: &self.pool,
            user_path: self.user_path.get().map(String::as_str),
        }
    }

    /// The captured login-shell PATH, initializing it on first use.
    /// Async consumers (probes, model listings) always await it so
    /// detection is exact; the startup agents refresh is what warms it.
    pub(crate) async fn user_path(&self) -> &str {
        self.user_path
            .get_or_init(crate::shellenv::effective_path)
            .await
    }

    /// `app.onboarding_done` — the wizard-completion flag that both the
    /// gate (`app_gate`) and the bar's visibility rule read.
    pub(crate) fn onboarding_done(&self) -> bool {
        self.config.lock().app.onboarding_done
    }

    /// The gate read `WindowPool::set_chat_open` needs — opening the
    /// card is `Main`-only.
    pub(crate) fn gate_is_main(&self) -> bool {
        *self.gate.lock() == Gate::Main
    }

    /// The configured `#rrggbb` accent — the bar's liquid-glass tint
    /// derives from it, so `config_set` re-applies the effect on
    /// `app.accent` writes.
    pub(crate) fn accent(&self) -> String {
        self.config.lock().app.accent.clone()
    }

    /// The single source of truth for bar visibility. Re-reads
    /// `onboarding_done` and asks the pool to reconcile — the bar floats
    /// only when onboarding is done AND the wizard isn't on screen
    /// (a re-run hides it again until the prefs window closes). Called by
    /// every prefs show/hide path and by `config_set` writes to
    /// `app.onboarding_done`.
    pub(crate) fn sync_bar_visibility(&self) {
        let done = self.onboarding_done();
        self.pool.lock().set_bar_shown(done);
    }

    /// Headless constructor for tests: filesystem-bound fields bind under
    /// `root` so tests never touch `~/.marvis`; windows/capture/hotkeys
    /// need a runtime, so the pool is empty and those slots stay `None`.
    /// The keystore is a plain plaintext file — no crypto in tests.
    #[cfg(test)]
    pub(crate) fn for_test(root: &std::path::Path) -> Self {
        // One shared service, same as prod: the registry delegates to
        // it and the field serves ensure/reload/status — a test that
        // ever populates one must see it in the other.
        let mcp = Arc::new(crate::tools::mcp::McpService::new());
        Self {
            keystore: Mutex::new(Keystore::at(root.join("keys.json"))),
            config: Arc::new(Mutex::new(
                Config::load_from(root.join("config.toml")).unwrap_or_default(),
            )),
            db: Arc::new(Db::at(root.join("marvis.db")).expect("test db")),
            lifecycle: SessionLifecycle::new(),
            ring: Arc::new(Mutex::new(RingBuffer::new(RING_MAX_FRAMES, RING_MAX_BYTES))),
            capture: Mutex::new(None),
            capture_target: Mutex::new(None),
            capture_restart: Mutex::new(None),
            ask: Arc::new(AskService::new()),
            tools: Arc::new(crate::tools::ToolRegistry::new(Arc::clone(&mcp))),
            mcp,
            mcp_sessions: new_mcp_sessions(),
            memory: memory::MemoryService::new(),
            compact: ask::CompactService::new(),
            listen: Arc::new(ListenService::new()),
            dictation: Arc::new(DictationService::new()),
            bundled_whisper: None,
            pool: Mutex::new(WindowPool::new_empty()),
            hotkeys: Mutex::new(None),
            gate: Mutex::new(Gate::NeedsPermission),
            gate_transition: Mutex::new(()),
            speech_lifecycle: tokio::sync::Mutex::new(()),
            alert: Mutex::new(None),
            voice_models: voice_models::VoiceModelManager::at(
                root.join("models").join("whisper").join("models"),
            ),
            sherpa_models: sherpa_models::SherpaModelManager::at(
                root.join("models").join("sherpa").join("models"),
            ),
            voice_enroll: voiceprint::VoiceEnroll::new(),
            model_lists: Mutex::new(Default::default()),
            user_path: std::sync::Arc::new(tokio::sync::OnceCell::new()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_context() -> McpAskContext {
        McpAskContext {
            session_id: Some(1),
            run: 7,
            emit: std::sync::Arc::new(|_, _| {}),
            cancel: tokio_util::sync::CancellationToken::new(),
        }
    }

    #[test]
    fn minted_tokens_are_unique_and_shaped() {
        let a = mint_mcp_session_token();
        let b = mint_mcp_session_token();
        assert_ne!(
            a, b,
            "two mints must never collide — the token keys routing"
        );
        assert!(
            a.starts_with("mcp-"),
            "the shape the shim passes through: {a}"
        );
    }

    #[test]
    fn guard_register_inserts_and_drop_removes() {
        let sessions = new_mcp_sessions();
        let token = mint_mcp_session_token();
        {
            let _guard = McpSessionGuard::register(&sessions, token.clone(), test_context());
            assert!(
                sessions.lock().contains_key(&token),
                "registration must be visible the moment the guard exists"
            );
        }
        assert!(
            !sessions.lock().contains_key(&token),
            "the guard's drop must remove the entry — a dead run can't receive cards"
        );
    }

    #[test]
    fn guards_for_two_runs_are_independent() {
        let sessions = new_mcp_sessions();
        let token_a = mint_mcp_session_token();
        let token_b = mint_mcp_session_token();
        let guard_a = McpSessionGuard::register(&sessions, token_a.clone(), test_context());
        let _guard_b = McpSessionGuard::register(&sessions, token_b.clone(), test_context());
        assert_eq!(sessions.lock().len(), 2);
        drop(guard_a);
        let map = sessions.lock();
        assert!(!map.contains_key(&token_a), "a's removal is exact");
        assert!(map.contains_key(&token_b), "b's entry survives a's drop");
    }

    #[test]
    fn cloned_context_shares_the_emit_and_cancel() {
        // The server clones the entry out under one short lock before
        // any await — the clone must carry the SAME cancel token (a
        // stop on the run denies the routed call) and the same emit.
        let cancel = tokio_util::sync::CancellationToken::new();
        let context = McpAskContext {
            session_id: Some(3),
            run: 9,
            emit: std::sync::Arc::new(|_, _| {}),
            cancel: cancel.clone(),
        };
        let cloned = context.clone();
        assert_eq!(cloned.run, 9);
        assert_eq!(cloned.session_id, Some(3));
        assert!(!cloned.cancel.is_cancelled());
        cancel.cancel();
        assert!(
            cloned.cancel.is_cancelled(),
            "the clone shares the run's cancel — a stopped run denies instead of hanging"
        );
    }
}
