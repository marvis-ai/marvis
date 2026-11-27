use crate::*;

/// One row of the `agents_status` payload — detection for the
/// Settings → Providers cli rows and `model_list_available`'s live
/// agent lists. `installed`/`resolved_path`/`version` describe the
/// binary; `auth_hint` is the static per-agent login guidance shown
/// when a send fails auth; `workdir` is the resolved spawn cwd.
#[derive(serde::Serialize)]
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
/// The `Result` shell is Tauri's requirement for async commands taking
/// `State` — the probe itself never fails (missing binaries are data).
#[tauri::command]
pub(crate) async fn agents_status(
    state: State<'_, AppState>,
) -> Result<Vec<AgentStatus>, String> {
    let cfg = state.config.lock().clone();
    let mut out = Vec::new();
    for kind in ProviderKind::ALL.iter().filter(|k| k.is_cli()) {
        let spec = llm::agents::spec_for(*kind).expect("cli kinds have specs");
        let entry = cfg.agents.entry_for(kind.as_str());
        let workdir = cfg.agents.workdir_for(kind.as_str());
        let bin = llm::agents::resolve_binary(&entry, spec);
        let version = match &bin {
            Some(bin) => probe_version(bin, spec.probe_args).await,
            None => String::new(),
        };
        out.push(AgentStatus {
            id: kind.as_str().to_string(),
            installed: bin.is_some(),
            resolved_path: bin
                .map(|b| b.to_string_lossy().into_owned())
                .unwrap_or_default(),
            version,
            auth_hint: spec.auth_hint.to_string(),
            workdir,
        });
    }
    Ok(out)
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
