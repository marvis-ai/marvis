use crate::*;

/// One row of the `agents_status` payload — detection for the
/// Settings → Providers cli rows and `model_list_available`'s live
/// agent lists. `installed`/`resolved_path`/`version` describe the
/// binary; `auth_hint` is the static per-agent login guidance shown
/// when a send fails auth; `workdir` is the resolved spawn cwd.
#[derive(Clone, serde::Serialize)]
pub(crate) struct AgentStatus {
    id: String,
    installed: bool,
    resolved_path: String,
    version: String,
    auth_hint: String,
    workdir: String,
}

/// Probe every cli agent's binary — installed?, where, which version.
/// Read-only and safe at any gate; each probe is a `--version`-style
/// spawn bounded by a short timeout so a hung binary can't stall prefs.
/// Probes run in parallel — the round costs the slowest binary, not
/// their sum. No caching: every call re-probes all binaries (the Rescan
/// button's contract), so the rows returned here are always live.
#[tauri::command]
pub(crate) async fn agents_status(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<Vec<AgentStatus>, String> {
    let cfg = state.config.lock().clone();
    let user_path = state.user_path().await.to_string();
    let rows = probe_all(&cfg, &user_path).await;
    refresh_model_lists(&app, &rows);
    Ok(rows)
}

/// A fresh probe round re-lists the cli model pickers too (devin's list
/// is ~750 rows) — fire-and-forget into the spec-approved model-list
/// cache, a dead webview must never stall it.
fn refresh_model_lists(app: &AppHandle, rows: &[AgentStatus]) {
    for row in rows {
        if row.installed {
            spawn_model_list_refresh(app, &row.id);
        }
    }
}

/// Startup warm-up: probe in the background so the first prefs open can
/// paint quickly, broadcast `agents:status` to any open view, and warm
/// the cli model-list cache. Fire-and-forget — a dead webview must never
/// stall it. The command itself never reads this round: every
/// `agents_status` call probes live.
pub(crate) fn spawn_agents_refresh(app: &AppHandle) {
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let state = app.state::<AppState>();
        let cfg = state.config.lock().clone();
        // Awaiting the capture here is what starts it at boot — the
        // `OnceCell` init overlaps window setup, so the PATH is almost
        // always ready long before the first ask or prefs open.
        let user_path = state.user_path().await.to_string();
        let rows = probe_all(&cfg, &user_path).await;
        let _ = app.emit("agents:status", &rows);
        refresh_model_lists(&app, &rows);
    });
}

/// `<bin> --version`-ish probe for every cli spec, in parallel —
/// `join_all` keeps the spec order. `config` is cloned out by the caller
/// so no state lock crosses the spawns.
async fn probe_all(cfg: &Config, user_path: &str) -> Vec<AgentStatus> {
    let futs = ProviderKind::ALL.iter().filter(|k| k.is_cli()).map(|kind| {
        let spec = llm::agents::spec_for(*kind).expect("cli kinds have specs");
        let entry = cfg.agents.entry_for(kind.as_str());
        let workdir = cfg.agents.workdir_for(kind.as_str());
        async move {
            let bin = llm::agents::resolve_binary(&entry, spec, Some(user_path));
            let version = match &bin {
                Some(bin) => probe_version(bin, spec.probe_args, user_path).await,
                None => String::new(),
            };
            AgentStatus {
                id: kind.as_str().to_string(),
                installed: bin.is_some(),
                resolved_path: bin
                    .map(|b| b.to_string_lossy().into_owned())
                    .unwrap_or_default(),
                version,
                auth_hint: spec.auth_hint.to_string(),
                workdir,
            }
        }
    });
    futures_util::future::join_all(futs).await
}

/// `<bin> --version`-ish probe → first non-empty stdout line, bounded.
/// Carries the captured PATH for the same reason the ask-time spawn
/// does — a shimmed binary (codex/pi) execs `node` by name.
async fn probe_version(bin: &std::path::Path, args: &[&str], user_path: &str) -> String {
    let fut = tokio::process::Command::new(bin)
        .args(args)
        .env("PATH", user_path)
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true)
        .output();
    match tokio::time::timeout(std::time::Duration::from_secs(5), fut).await {
        Ok(Ok(o)) if o.status.success() => String::from_utf8_lossy(&o.stdout)
            .lines()
            .find(|l| !l.trim().is_empty())
            .unwrap_or_default()
            .trim()
            .chars()
            .take(80)
            .collect(),
        _ => String::new(),
    }
}
