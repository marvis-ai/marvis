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
