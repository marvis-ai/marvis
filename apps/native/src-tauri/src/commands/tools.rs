use crate::*;

/// Settings → Tools read model: every built-in spec merged with its
/// enabled/granted state. `specs(&[])` is unfiltered — the UI needs
/// disabled tools listed too (that's where they're re-enabled).
#[tauri::command]
pub(crate) fn tools_status(state: State<'_, AppState>) -> serde_json::Value {
    let cfg = state.config.lock();
    let tools: Vec<serde_json::Value> = state
        .tools
        .specs(&[])
        .iter()
        .map(|s| {
            json!({
                "name": s.name,
                "description": s.description,
                "parameters": s.parameters,
                "enabled": !cfg.tools.disabled.contains(&s.name),
                "granted": cfg.tools.allowed.contains(&s.name),
            })
        })
        .collect();
    json!({ "tools": tools })
}

/// Toggle a built-in tool — writes `[tools].disabled`.
#[tauri::command]
pub(crate) fn tool_set_disabled(
    app: AppHandle,
    name: String,
    disabled: bool,
) -> Result<Config, String> {
    let state = app.state::<AppState>();
    // MCP names are grantable but never disablable (`[tools].disabled`
    // strips `mcp:` rows in `normalize`, so a write would silently
    // no-op) — removing an MCP tool means removing its server row.
    // The registry's `is_known` accepts cached MCP names, so this must
    // reject before that gate.
    if name.starts_with("mcp:") {
        return Err(format!(
            "mcp tool {name:?} cannot be disabled — remove its server row instead"
        ));
    }
    if !state.tools.is_known(&name) {
        return Err(format!("unknown tool {name:?}"));
    }
    let updated = {
        let mut cfg = state.config.lock();
        if disabled {
            if !cfg.tools.disabled.contains(&name) {
                cfg.tools.disabled.push(name.clone());
            }
        } else {
            cfg.tools.disabled.retain(|d| d != &name);
        }
        config::save(&cfg).map_err(|e| e.to_string())?;
        cfg.clone()
    };
    let _ = app.emit("config:changed", &updated);
    Ok(updated)
}

/// Grant/revoke "always allow" — writes `[tools].allowed`. Accepts any
/// well-formed tool name so MCP names work when they land.
#[tauri::command]
pub(crate) fn tool_set_grant(
    app: AppHandle,
    name: String,
    granted: bool,
) -> Result<Config, String> {
    let well_formed = !name.is_empty()
        && name.len() <= 64
        && (name.starts_with("mcp:")
            || name
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_'));
    if !well_formed {
        return Err(format!("invalid tool name {name:?}"));
    }
    let state = app.state::<AppState>();
    let updated = {
        let mut cfg = state.config.lock();
        if granted {
            if !cfg.tools.allowed.contains(&name) {
                cfg.tools.allowed.push(name.clone());
            }
        } else {
            cfg.tools.allowed.retain(|a| a != &name);
        }
        config::save(&cfg).map_err(|e| e.to_string())?;
        cfg.clone()
    };
    let _ = app.emit("config:changed", &updated);
    Ok(updated)
}

/// The shared payload builder — `mcp_status` reads it, `mcp_reload`
/// returns it after the respawn so the Settings section swaps state in
/// one render. `env` deliberately does NOT ride along: the values are
/// the user's spawn secrets-adjacent config, and the status channel
/// doesn't need them (the editor round-trips `env` through config).
fn mcp_status_payload(
    mcp: &crate::tools::mcp::McpService,
    rows: &[crate::config::McpServerPref],
    allowed: &[String],
) -> serde_json::Value {
    let servers: Vec<serde_json::Value> = mcp
        .status(rows)
        .into_iter()
        .map(|s| {
            json!({
                "name": s.name,
                "command": s.command,
                "args": s.args,
                "state": s.state,
                "error": s.error,
                "tools": s.tools.iter().map(|t| json!({
                    "name": t.name,
                    "description": t.description,
                    "granted": allowed.contains(&t.name),
                })).collect::<Vec<_>>(),
            })
        })
        .collect();
    json!({ "servers": servers })
}

/// Settings → Tools MCP section read model: one row per configured
/// server with its runtime state and cached tools. Read-only — never
/// spawns. `granted` merges `[tools].allowed` so the section renders
/// grant badges without a second config round-trip.
#[tauri::command]
pub(crate) fn mcp_status(state: State<'_, AppState>) -> serde_json::Value {
    let (rows, allowed) = {
        let cfg = state.config.lock();
        (cfg.mcp.servers.clone(), cfg.tools.allowed.clone())
    };
    mcp_status_payload(&state.mcp, &rows, &allowed)
}

/// Kill + respawn every configured server and refresh its tool list —
/// the Settings section's recovery path for wedged/dead servers and
/// the convergence point after editing rows. Awaits the login-shell
/// PATH capture so respawns resolve `npx` exactly like a send would.
/// Returns the same payload `mcp_status` reads.
#[tauri::command]
pub(crate) async fn mcp_reload(app: AppHandle) -> Result<serde_json::Value, String> {
    let state = app.state::<AppState>();
    let rows = state.config.lock().mcp.servers.clone();
    let env_path = state.user_path().await.to_string();
    state.mcp.reload(&rows, Some(&env_path)).await;
    let allowed = state.config.lock().tools.allowed.clone();
    Ok(mcp_status_payload(&state.mcp, &rows, &allowed))
}
