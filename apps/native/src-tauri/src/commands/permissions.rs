use crate::*;

/// Dev-only inspector for webviews without the shared menu (prefs,
/// alert): opens the CALLING window's devtools — their right-click
/// invokes this under `import.meta.env.DEV`. No-op in release, where
/// the frontend never calls it anyway.
#[tauri::command]
#[allow(unused_variables)]
pub(crate) fn open_devtools(webview: tauri::WebviewWindow) {
    #[cfg(debug_assertions)]
    webview.open_devtools();
}

// ---------------------------------------------------------------------------
// Commands — permissions / capture
// ---------------------------------------------------------------------------

/// Reconcile screen access before returning the bar gate. Screen loss
/// closes the capture UI while allowing an in-flight Ask to finish.
#[tauri::command]
pub(crate) async fn permissions_status(app: AppHandle) -> Result<serde_json::Value, String> {
    // Enumerating ScreenCaptureKit content can itself show a consent dialog.
    // Mount, focus and timer checks must remain passive.
    let screen = tauri::async_runtime::spawn_blocking(permissions::screen_status)
        .await
        .map_err(|_| "Permission check failed".to_string())?;
    let (tx, rx) = tokio::sync::oneshot::channel();
    app.clone()
        .run_on_main_thread(move || {
            let state = app.state::<AppState>();
            let current = *state.gate.lock();
            let expected = screen && state.onboarding_done();
            if expected != (current == Gate::Main) {
                transition_with_screen(&app, Some(screen));
            }
            let gate = *state.gate.lock();
            let _ = tx.send(json!({
                "gate": gate.name(),
                "screen": screen,
                "mic": permissions::mic_status(),
            }));
        })
        .map_err(|_| "Permission check unavailable".to_string())?;
    rx.await
        .map_err(|_| "Permission check interrupted".to_string())
}

/// Ask only on an explicit user gesture. Reconcile on the main thread.
#[tauri::command]
pub(crate) async fn permissions_request_screen(app: AppHandle) -> bool {
    let granted = tauri::async_runtime::spawn_blocking(|| {
        permissions::screen_status() || permissions::screen_request()
    })
    .await
    .unwrap_or(false);
    run_on_main(&app, "permissions_request_screen", move |app| {
        transition_with_screen(app, Some(granted));
    });
    granted
}

/// `AVCaptureDevice.requestAccess` MUST NOT run on the main thread — its
/// completion can dispatch to the main queue and deadlock a blocked main
/// thread — so the call is explicitly `spawn_blocking`'d.
#[tauri::command]
pub(crate) async fn permissions_request_mic(app: AppHandle) -> bool {
    let granted = tauri::async_runtime::spawn_blocking(permissions::mic_request)
        .await
        .unwrap_or(false);
    if granted {
        refresh_speech_setup(&app);
    }
    granted
}

/// `section` is the full privacy pane name (`Privacy_ScreenCapture`,
/// `Privacy_Microphone`, …). Fire-and-forget `open`.
#[tauri::command]
pub(crate) fn permissions_open_prefs(section: String) -> Result<(), String> {
    permissions::open_prefs(&section).map_err(|e| e.to_string())
}
