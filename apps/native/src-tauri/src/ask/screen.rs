use super::*;

/// Everything `resolve_screen` needs — bundled so `send_chain` keeps
/// one param instead of seven. No `AppHandle`: side-effects are injected
/// seams so the truth table is unit-testable.
pub(crate) struct ScreenInput<'a> {
    pub ring: &'a Mutex<RingBuffer>,
    /// `state.capture` is live — ring frames are fresh.
    pub capture_running: bool,
    /// `with_screen`/`screen_required`/intent — the user asked about
    /// the screen: no material at all errors rather than answering blind.
    pub explicit: bool,
    /// explicit || capture_running — the OFF branch's shot gate.
    pub needs_screen: bool,
    /// `crate::permissions::screen_status` in prod; stubbed in tests.
    pub screen_permission: fn() -> bool,
    /// `crate::capture::shot_fullscreen` in prod; stubbed in tests.
    pub shot: fn() -> anyhow::Result<Option<Frame>>,
}

/// The screen-material truth table, raw-frame-first: recording ON →
/// the newest ring frame for explicit AND ambient asks (the answering
/// model reads images directly; the vision fallback is a lazy
/// post-rejection path, never a pre-read); OFF + intent → one-shot
/// frame; OFF + no intent → None. `Err` = required capture failed →
/// ask:error. `emit` is the ask task's gen-guarded sender — reused
/// for the `capture:permission-needed` broadcast.
pub(crate) async fn resolve_screen(
    input: &ScreenInput<'_>,
    emit: &(dyn Fn(&str, serde_json::Value) + Send + Sync),
) -> Result<Option<Frame>, String> {
    if input.capture_running {
        // Permission revoked mid-session → drop the stale frame and
        // warn the UI.
        let frame = input.ring.lock().latest();
        let material = if frame.is_some() && !(input.screen_permission)() {
            emit(
                "capture:permission-needed",
                json!({ "permission": "screen" }),
            );
            None
        } else {
            frame
        };
        // An explicit screen ask must never answer blind. Ambient asks
        // still get Ok(None) → plain text.
        if material.is_none() && input.explicit {
            return Err("No screen material captured — check screen permission".into());
        }
        return Ok(material);
    }
    if !input.needs_screen {
        return Ok(None);
    }
    // One-shot: SCScreenshotManager is a sync Cocoa call — keep it off
    // the async executor.
    let frame = match tokio::task::spawn_blocking(input.shot).await {
        Ok(Ok(Some(f))) => f,
        Ok(Ok(None)) | Ok(Err(_)) | Err(_) => {
            if !(input.screen_permission)() {
                emit(
                    "capture:permission-needed",
                    json!({ "permission": "screen" }),
                );
            }
            return Err("Screenshot failed — check screen permission".into());
        }
    };
    log::info!(
        "screen_read: one-shot screenshot — {}x{}, {}B jpeg",
        frame.width,
        frame.height,
        frame.jpeg.len()
    );
    Ok(Some(frame))
}
