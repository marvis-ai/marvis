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

/// The last full probe, kept on `AppState`. Each `--version` spawn takes
/// real time (a hung or cold binary burns its whole timeout), so
/// `agents_status` answers from this cache instantly and a background
/// re-probe — `probed` marks a completed round, `in_flight` dedupes it —
/// refreshes the rows and broadcasts `agents:status` to open views.
#[derive(Default)]
pub(crate) struct AgentsStatusCache {
    pub(crate) rows: Vec<AgentStatus>,
    pub(crate) probed: bool,
    pub(crate) in_flight: bool,
}

/// Probe every cli agent's binary — installed?, where, which version.
/// Read-only and safe at any gate; each probe is a `--version`-style
/// spawn bounded by a short timeout so a hung binary can't stall prefs.
/// Probes run in parallel — the round costs the slowest binary, not
/// their sum.
#[tauri::command]
pub(crate) async fn agents_status(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<Vec<AgentStatus>, String> {
    let cached = {
        let c = state.agents_status.lock();
        c.probed.then(|| c.rows.clone())
    };
    if let Some(rows) = cached {
        spawn_agents_refresh(&app);
        return Ok(rows);
    }
    // First probe this run — no cache to answer from, so wait for it.
    let cfg = state.config.lock().clone();
    let rows = probe_all(&cfg).await;
    let mut c = state.agents_status.lock();
    c.rows = rows.clone();
    c.probed = true;
    Ok(rows)
}

/// Kick a background re-probe: refreshes the cache, then broadcasts
/// `agents:status` so an open prefs view swaps in fresh rows. Called at
/// startup (the cache is warm before prefs ever opens) and after every
/// cached `agents_status` answer. No-op while a probe is running.
/// Fire-and-forget — a dead webview must never stall it.
pub(crate) fn spawn_agents_refresh(app: &AppHandle) {
    {
        let st = app.state::<AppState>();
        let mut c = st.agents_status.lock();
        if c.in_flight {
            return;
        }
        c.in_flight = true;
    }
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let cfg = app.state::<AppState>().config.lock().clone();
        let rows = probe_all(&cfg).await;
        {
            let st = app.state::<AppState>();
            let mut c = st.agents_status.lock();
            c.rows = rows.clone();
            c.probed = true;
            c.in_flight = false;
        }
        let _ = app.emit("agents:status", &rows);
        // Same round refreshes the cached model lists — a rescan should
        // re-list the cli pickers too (devin's list is ~750 rows).
        for row in &rows {
            if row.installed {
                spawn_model_list_refresh(&app, &row.id);
            }
        }
    });
}

/// `<bin> --version`-ish probe for every cli spec, in parallel —
/// `join_all` keeps the spec order. `config` is cloned out by the caller
/// so no state lock crosses the spawns.
async fn probe_all(cfg: &Config) -> Vec<AgentStatus> {
    let futs = ProviderKind::ALL.iter().filter(|k| k.is_cli()).map(|kind| {
        let spec = llm::agents::spec_for(*kind).expect("cli kinds have specs");
        let entry = cfg.agents.entry_for(kind.as_str());
        let workdir = cfg.agents.workdir_for(kind.as_str());
        async move {
            let bin = llm::agents::resolve_binary(&entry, spec);
            let version = match &bin {
                Some(bin) => probe_version(bin, spec.probe_args).await,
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
async fn probe_version(bin: &std::path::Path, args: &[&str]) -> String {
    let fut = tokio::process::Command::new(bin)
        .args(args)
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
