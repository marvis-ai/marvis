use crate::*;

/// Local Ollama daemon's model list (same host the adapter streams from).
const OLLAMA_TAGS_URL: &str = "http://localhost:11434/api/tags";

/// `keystore_status` return value and `keystore:changed` payload:
/// `{"keys": [[provider, "…last4"], …]}`. Masked only — plaintext keys
/// never leave `Keystore`. (There is no lock state: `keys.json` is
/// plaintext-on-disk inside the 0700 `~/.marvis` root.)
pub(crate) fn keystore_status_payload(keystore: &Keystore) -> serde_json::Value {
    json!({ "keys": keystore.masked_status() })
}

/// Deepgram is an STT-only key and must never enter the LLM provider
/// catalog. Key commands accept it alongside the LLM provider ids.
/// Agent CLIs are excluded — they authenticate via their own login, so
/// there is no key to store.
pub(crate) fn is_key_management_provider(provider: &str) -> bool {
    if provider == "deepgram" {
        return true;
    }
    match ProviderKind::from_str(provider) {
        Some(kind) => !kind.is_cli(), // agents authenticate via their own login
        None => false,
    }
}

pub(crate) const DEEPGRAM_UNVERIFIED_MESSAGE: &str =
    "Deepgram key accepted after non-empty shape validation; no live provider probe was performed";

pub(crate) fn normalize_deepgram_key(key: &str) -> Result<String, String> {
    let trimmed = key.trim();
    if trimmed.is_empty() {
        Err("Deepgram API key must not be empty after trimming".to_string())
    } else {
        Ok(trimmed.to_string())
    }
}

pub(crate) fn deepgram_validation_payload(key: &str) -> serde_json::Value {
    match normalize_deepgram_key(key) {
        Ok(_) => json!({ "ok": true, "message": DEEPGRAM_UNVERIFIED_MESSAGE }),
        Err(error) => json!({ "ok": false, "error": error }),
    }
}

/// Raise the alert toast with `message`.
///
/// The toast is a window of its own because the bar is a fixed-height
/// capsule (172⇄600 wide) — the old inline error row squeezed the
/// pill's content. It is purely informational and auto-dismisses.
pub(crate) fn show_alert(app: &AppHandle, message: &str) {
    let state = app.state::<AppState>();
    let payload = json!({ "message": message });
    *state.alert.lock() = Some(payload.clone());
    let _ = app.emit_to(windows::ALERT_LABEL, "alert:show", payload);
    state.pool.lock().show_alert();
}

/// Surface the prefs window in settings mode. Works at ANY gate —
/// the tray item must respond even mid-onboarding (the bar's `Cmd+,`
/// is a webview key, so it can't fire while the bar is hidden).
pub(crate) fn show_settings(app: &AppHandle) {
    app.state::<AppState>()
        .pool
        .lock()
        .show_prefs(app, "settings", None);
}

/// Broadcast the (masked) keystore status after any mutation.
pub(crate) fn emit_keystore_changed(app: &AppHandle, keystore: &Keystore) {
    let _ = app.emit("keystore:changed", keystore_status_payload(keystore));
}

/// `(model, base_url, api_mode)` args for building a provider. `model` is the
/// provider's remembered pick (`providers.models.<id>`), else its first
/// static model (`""` for Ollama — its `validate` hits `/api/tags` and
/// never names a model — and for a compatible endpoint, whose validation
/// hits `/models`). `base_url` is the configured `compat.base_url`
/// (only `Compatible` reads it; `None` when unset); `api_mode` is the
/// normalized compatible wire mode (only `Compatible` reads it).
pub(crate) fn provider_args(
    state: &AppState,
    kind: ProviderKind,
) -> (String, Option<String>, llm::compat::CompatApiMode) {
    let cfg = state.config.lock();
    let model = cfg.providers.model_for(kind.as_str());
    let base_url = Some(cfg.compat.base_url.clone()).filter(|u| !u.is_empty());
    let api_mode = llm::compat::CompatApiMode::from_config(&cfg.compat.api_mode);
    (model, base_url, api_mode)
}

/// One usable entry in the failover chain — the ask pipeline tries
/// candidates front-to-back until one answers.
pub(crate) struct ProviderCandidate {
    /// Provider id (`ProviderKind::as_str`) — reported on `ask:done`.
    pub id: String,
    /// The model the adapter was built with — reported on `ask:done`.
    pub model: String,
    /// Arc'd so the answering candidate can share it with the detached
    /// title sidecar — that task outlives the borrow of `candidates`.
    pub provider: Arc<dyn llm::Provider>,
}

/// The failover chain in priority order: `providers.order`, minus the
/// disabled, minus the unusable — no key where one is required, no
/// `compat.base_url` for `compatible`, no resolvable model. The first
/// entry is what `model_get_selected` reports; the ask pipeline walks the
/// rest on failure.
/// `user_path` is the login-shell PATH capture when available — cli
/// resolution searches it and the built providers carry it into their
/// spawns; `None` (startup race, tests) degrades to the process PATH.
/// `mcp_token` is the ask run's bridge session token — `Some` only from
/// the kick pre-flight, which mints it before this call, so the argv
/// injection into every cli candidate carries the exact key the run's
/// sessions-map registration uses. `None` (display resolutions, listen
/// summaries) builds unbridged providers: their clis must not pick up
/// Marvis's tools — a summary run has no approval context to route to,
/// and a tokenless call could otherwise hijack an unrelated live ask's
/// single-entry fallback.
pub(crate) fn provider_candidates(
    cfg: &Config,
    ks: &Keystore,
    user_path: Option<&str>,
    mcp_token: Option<&str>,
) -> Vec<ProviderCandidate> {
    // The bridge resolves lazily on the FIRST cli candidate — never for
    // cli-free chains, and at most once per call (the shim-exists probe
    // and its warn would otherwise repeat per candidate).
    let mut bridge: Option<Option<llm::agents::McpBridge>> = None;
    cfg.providers
        .order
        .iter()
        .filter(|id| cfg.providers.is_enabled(id))
        .filter_map(|id| {
            let kind = ProviderKind::from_str(id)?;
            let model = cfg.providers.model_for(id);
            if model.is_empty() && !kind.model_optional() {
                return None; // live-list provider with nothing selected
            }
            if kind.is_cli() {
                // Agents: no key, no required model — but the binary
                // must resolve or the candidate can't answer.
                let entry = cfg.agents.entry_for(id);
                let spec = llm::agents::spec_for(kind)?;
                // CLI not installed — never head the chain.
                llm::agents::resolve_binary(&entry, spec, user_path)?;
                let workdir = cfg.agents.workdir_for(id);
                let effort = cfg.providers.effort_for(id);
                let bridge = bridge
                    .get_or_insert_with(|| llm::agents::mcp_bridge(mcp_token))
                    .clone();
                return llm::agents::make_agent_provider(
                    kind,
                    model.clone(),
                    effort,
                    entry,
                    workdir,
                    user_path,
                    bridge,
                )
                .map(|provider| ProviderCandidate {
                    id: id.clone(),
                    provider: std::sync::Arc::from(provider),
                    model,
                });
            }
            let api_key = ks.key(id);
            if api_key.is_none() && !kind.key_optional() {
                return None; // no key — can't answer
            }
            let base_url = Some(cfg.compat.base_url.clone()).filter(|u| !u.is_empty());
            if kind == ProviderKind::Compatible && base_url.is_none() {
                return None; // endpoint never configured
            }
            let api_mode = llm::compat::CompatApiMode::from_config(&cfg.compat.api_mode);
            Some(ProviderCandidate {
                id: id.clone(),
                provider: Arc::from(make_provider(
                    kind,
                    api_key,
                    model.clone(),
                    base_url,
                    api_mode,
                )),
                model,
            })
        })
        .collect()
}

/// The configured fallback image describer (`[vision]`), used only after
/// an answering candidate rejects image input: `vision.provider` resolved
/// the same way as a chain candidate — key where one is required,
/// `compat.base_url` for a compatible endpoint, a resolvable model from
/// `vision.models.<id>` or the provider's vision default — but
/// INDEPENDENT of `providers.order`/`disabled` (a chat-disabled provider
/// may still describe images). `None` = off or unusable; a multimodal
/// rejection then hands off to the next candidate without a text-only retry.
pub(crate) fn vision_candidate(cfg: &Config, ks: &Keystore) -> Option<ProviderCandidate> {
    let kind = ProviderKind::from_str(&cfg.vision.provider).filter(|k| k.is_vision())?;
    let api_key = ks.key(kind.as_str());
    if api_key.is_none() && !kind.key_optional() {
        return None; // no key — can't read
    }
    let base_url = Some(cfg.compat.base_url.clone()).filter(|u| !u.is_empty());
    if kind == ProviderKind::Compatible && base_url.is_none() {
        return None; // endpoint never configured
    }
    let model = cfg.vision.model_for(kind.as_str());
    if model.is_empty() {
        return None; // compatible with no model id typed yet
    }
    let api_mode = llm::compat::CompatApiMode::from_config(&cfg.compat.api_mode);
    Some(ProviderCandidate {
        id: kind.as_str().to_string(),
        provider: Arc::from(make_provider(
            kind,
            api_key,
            model.clone(),
            base_url,
            api_mode,
        )),
        model,
    })
}

/// `GET /api/tags` → model names; any error (daemon down, bad body) maps
/// to an empty list — the dropdown just shows nothing.
pub(crate) async fn ollama_models() -> Vec<String> {
    let Ok(client) = reqwest::Client::builder()
        .connect_timeout(llm::CONNECT_TIMEOUT)
        .timeout(llm::VALIDATE_TIMEOUT)
        .build()
    else {
        return Vec::new();
    };
    let Ok(resp) = client.get(OLLAMA_TAGS_URL).send().await else {
        return Vec::new();
    };
    let Ok(body) = resp.json::<serde_json::Value>().await else {
        return Vec::new();
    };
    body["models"]
        .as_array()
        .map(|models| {
            models
                .iter()
                .filter_map(|m| m["name"].as_str().map(String::from))
                .collect()
        })
        .unwrap_or_default()
}

/// `window.bar_*` accepts a JSON number (set) or null (forget the pref).
pub(crate) fn window_pref_value(value: &serde_json::Value) -> Result<Option<f64>, String> {
    if value.is_null() {
        Ok(None)
    } else {
        value
            .as_f64()
            .map(Some)
            .ok_or_else(|| "window position must be a number or null".to_string())
    }
}

/// `{"keys": masked_status()}` — the shape the Providers tab renders;
/// never carries plaintext. No init/unlock/lock commands exist: the
/// store is plaintext `keys.json` and is always ready.
#[tauri::command]
pub(crate) fn keystore_status(state: State<'_, AppState>) -> serde_json::Value {
    keystore_status_payload(&state.keystore.lock())
}

/// Store a key and broadcast `keystore:changed`. Normal LLM provider keys
/// are live-validated before storage; Deepgram keys are trimmed and stored
/// after non-empty shape validation only, without a live provider probe.
#[tauri::command]
pub(crate) async fn keystore_set_key(
    app: AppHandle,
    provider: String,
    key: String,
) -> Result<serde_json::Value, String> {
    if !is_key_management_provider(&provider) {
        return Err(format!("unknown provider {provider:?}"));
    }
    let key = if provider == "deepgram" {
        normalize_deepgram_key(&key)?
    } else {
        let kind = ProviderKind::from_str(&provider).expect("validated provider id");
        let (model, base_url, api_mode) = {
            let state = app.state::<AppState>();
            provider_args(&state, kind)
        };
        make_provider(kind, Some(key.clone()), model, base_url, api_mode)
            .validate()
            .await
            .map_err(|e| e.to_string())?;
        key
    };
    let state = app.state::<AppState>();
    let payload = {
        let mut ks = state.keystore.lock();
        ks.set_key(&provider, &key).map_err(|e| e.to_string())?;
        emit_keystore_changed(&app, &ks);
        keystore_status_payload(&ks)
    };
    if provider == "deepgram" {
        refresh_speech_setup(&app);
    }
    Ok(payload)
}

/// Remove a provider key and broadcast `keystore:changed`.
#[tauri::command]
pub(crate) fn keystore_remove_key(
    app: AppHandle,
    provider: String,
) -> Result<serde_json::Value, String> {
    if !is_key_management_provider(&provider) {
        return Err(format!("unknown provider {provider:?}"));
    }
    let state = app.state::<AppState>();
    let payload = {
        let mut ks = state.keystore.lock();
        ks.remove_key(&provider).map_err(|e| e.to_string())?;
        emit_keystore_changed(&app, &ks);
        keystore_status_payload(&ks)
    };
    if provider == "deepgram" {
        refresh_speech_setup(&app);
    }
    Ok(payload)
}

// ---------------------------------------------------------------------------
// Commands — models
// ---------------------------------------------------------------------------

/// Test a candidate key WITHOUT storing it: `{"ok": true}` or
/// `{"ok": false, "error": "..."}` — validation failures are data, not
/// command errors, so the UI can render them inline. Normal LLM keys are
/// live-probed; Deepgram only gets non-empty shape validation and reports
/// that no live provider probe was performed.
#[tauri::command]
pub(crate) async fn model_validate_key(
    app: AppHandle,
    provider: String,
    key: String,
) -> serde_json::Value {
    if provider == "deepgram" {
        return deepgram_validation_payload(&key);
    }
    let Some(kind) = ProviderKind::from_str(&provider) else {
        return json!({ "ok": false, "error": format!("unknown provider {provider:?}") });
    };
    if kind.is_cli() {
        return json!({ "ok": false, "error": "agent providers sign in through their own CLI — no key needed" });
    }
    let (model, base_url, api_mode) = {
        let state = app.state::<AppState>();
        provider_args(&state, kind)
    };
    // `Some(key)` is also right for a keyless compatible endpoint: the
    // adapter treats an empty key as "no auth header", and the frontend
    // passes "" when the endpoint is open.
    match make_provider(kind, Some(key), model, base_url, api_mode)
        .validate()
        .await
    {
        Ok(()) => json!({ "ok": true }),
        Err(e) => json!({ "ok": false, "error": e.to_string() }),
    }
}

/// `{"provider": ..., "model": ...}` — the provider that would answer an
/// ask right now (the first usable entry in `providers.order`), or `null`
/// when no provider is usable. Replaces the old `[models] llm_*` pair:
/// selection is now per-provider memory (`providers.models`) plus the
/// priority order — whichever enabled provider sorts first answers.
#[tauri::command]
pub(crate) fn model_get_selected(state: State<'_, AppState>) -> serde_json::Value {
    let cfg = state.config.lock();
    let ks = state.keystore.lock();
    let user_path = state.user_path.get().map(String::as_str);
    match provider_candidates(&cfg, &ks, user_path, None)
        .into_iter()
        .next()
    {
        Some(c) => json!({ "provider": c.id, "model": c.model }),
        None => serde_json::Value::Null,
    }
}

/// Persist `provider`'s model pick to `providers.models.<id>`; returns
/// the EFFECTIVE selection — the first usable provider in
/// `providers.order` — or `null` when none is usable. A write for a
/// non-primary provider must not relabel who's answering, so the return
/// resolves the chain rather than echoing the write. Broadcasts
/// `config:changed` like every config write.
#[tauri::command]
pub(crate) fn model_set_selected(
    app: AppHandle,
    provider: String,
    model: String,
) -> Result<serde_json::Value, String> {
    if ProviderKind::from_str(&provider).is_none() {
        return Err(format!("unknown provider {provider:?}"));
    }
    log::info!("model_set_selected <- provider={provider} model={model:?}");
    let state = app.state::<AppState>();
    let (updated, resolved) = {
        let mut cfg = state.config.lock();
        cfg.providers.models.insert(provider.clone(), model);
        if let Err(e) = config::save(&cfg) {
            log::warn!("model_set_selected: save failed: {e}");
            return Err(e.to_string());
        }
        let ks = state.keystore.lock();
        let user_path = state.user_path.get().map(String::as_str);
        let resolved = provider_candidates(&cfg, &ks, user_path, None)
            .into_iter()
            .next();
        (cfg.clone(), resolved)
    };
    let _ = app.emit("config:changed", &updated);
    log::info!(
        "model_set_selected -> resolved head: {:?}",
        resolved
            .as_ref()
            .map(|c| format!("{} model={:?}", c.id, c.model))
    );
    Ok(match resolved {
        Some(c) => json!({ "provider": c.id, "model": c.model }),
        None => serde_json::Value::Null,
    })
}

/// Drag-order write from Settings → Providers: `order` must be a
/// permutation of the known provider ids — anything else is rejected so
/// a stale frontend can't silently drop or invent a provider.
#[tauri::command]
pub(crate) fn providers_reorder(app: AppHandle, order: Vec<String>) -> Result<Config, String> {
    let state = app.state::<AppState>();
    let mut sorted = order.clone();
    sorted.sort();
    let mut known: Vec<String> = ProviderKind::ALL
        .iter()
        .map(|k| k.as_str().to_string())
        .collect();
    known.sort();
    if sorted != known {
        return Err("order must be a permutation of the provider catalog".to_string());
    }
    let updated = {
        let mut cfg = state.config.lock();
        cfg.providers.order = order;
        config::save(&cfg).map_err(|e| e.to_string())?;
        cfg.clone()
    };
    let _ = app.emit("config:changed", &updated);
    Ok(updated)
}

/// Flip one provider's enabled switch. Disabled providers keep their
/// slot in `order` and their stored key — they're skipped at ask time
/// but stay visible (and draggable) in settings.
#[tauri::command]
pub(crate) fn provider_set_enabled(
    app: AppHandle,
    provider: String,
    enabled: bool,
) -> Result<Config, String> {
    if ProviderKind::from_str(&provider).is_none() {
        return Err(format!("unknown provider {provider:?}"));
    }
    let state = app.state::<AppState>();
    let updated = {
        let mut cfg = state.config.lock();
        if enabled {
            cfg.providers.disabled.retain(|d| d != &provider);
        } else if !cfg.providers.disabled.contains(&provider) {
            cfg.providers.disabled.push(provider);
        }
        config::save(&cfg).map_err(|e| e.to_string())?;
        cfg.clone()
    };
    let _ = app.emit("config:changed", &updated);
    Ok(updated)
}

/// Persist `provider`'s effort pick to `providers.efforts.<id>` — the
/// agent CLI's effort/thinking level (`""` clears to provider default).
/// Options-kind specs reject out-of-set values. Returns the Config.
#[tauri::command]
pub(crate) fn provider_set_effort(
    app: AppHandle,
    provider: String,
    effort: String,
) -> Result<Config, String> {
    let Some(kind) = ProviderKind::from_str(&provider) else {
        return Err(format!("unknown provider {provider:?}"));
    };
    let effort = effort.trim().to_string();
    llm::agents::effort_check(kind, &effort)?;
    let state = app.state::<AppState>();
    let updated = {
        let mut cfg = state.config.lock();
        if effort.is_empty() {
            cfg.providers.efforts.remove(&provider);
        } else {
            cfg.providers.efforts.insert(provider, effort);
        }
        config::save(&cfg).map_err(|e| e.to_string())?;
        cfg.clone()
    };
    let _ = app.emit("config:changed", &updated);
    Ok(updated)
}

/// Static per-provider lists (spec); Ollama resolves `GET /api/tags`,
/// `model_list_available` results keyed by provider. The cli fetches
/// (`devin models list`, `opencode models`) spawn binaries and return
/// hundreds of rows — seconds the picker shouldn't pay on every open.
/// `in_flight` dedupes the background refresh.
#[derive(Default)]
pub(crate) struct ModelListsCache {
    pub(crate) lists: std::collections::HashMap<String, Vec<llm::agents::ModelGroup>>,
    pub(crate) in_flight: std::collections::HashSet<String>,
}

/// a compatible endpoint resolves `GET {base}/models` with its stored key
/// (if any), and OpenRouter resolves `GET {OPENROUTER_BASE_URL}/models`
/// the same way — falling back to the curated static list when the fetch
/// comes back empty (offline, or a keyed listing with no key stored yet).
/// Unknown providers and fetch errors → empty list.
/// A cached list answers instantly; a deduped background refresh keeps
/// it fresh for the next open.
#[tauri::command]
pub(crate) async fn model_list_available(
    app: AppHandle,
    provider: String,
) -> Vec<llm::agents::ModelGroup> {
    let cached = {
        let st = app.state::<AppState>();
        let guard = st.model_lists.lock();
        guard.lists.get(&provider).cloned()
    };
    if let Some(list) = cached {
        log::info!(
            "model_list_available {provider}: cache hit, {} groups",
            list.len()
        );
        spawn_model_list_refresh(&app, &provider);
        return list;
    }
    let list = fetch_model_list(&app, &provider).await;
    log::info!(
        "model_list_available {provider}: fresh fetch -> {} groups",
        list.len()
    );
    if !list.is_empty() {
        app.state::<AppState>()
            .model_lists
            .lock()
            .lists
            .insert(provider, list.clone());
    }
    list
}

/// Deduped background refresh — re-fetches `provider`'s list into the
/// cache. Fire-and-forget; a dead webview must never stall it. Called
/// after cached answers and by the agents rescan so a reopened picker
/// sees fresh rows.
pub(crate) fn spawn_model_list_refresh(app: &AppHandle, provider: &str) {
    {
        let st = app.state::<AppState>();
        let mut c = st.model_lists.lock();
        if !c.in_flight.insert(provider.to_string()) {
            return;
        }
    }
    let app = app.clone();
    let provider = provider.to_string();
    tauri::async_runtime::spawn(async move {
        let list = fetch_model_list(&app, &provider).await;
        let st = app.state::<AppState>();
        let mut c = st.model_lists.lock();
        if !list.is_empty() {
            c.lists.insert(provider.clone(), list);
        }
        c.in_flight.remove(&provider);
    });
}

/// The live fetch behind `model_list_available` — uncached. Flat
/// listings wrap as one unlabeled group; devin and pi come back
/// grouped (families / providers), claude-code always emits its
/// aliases-then-models groups.
async fn fetch_model_list(app: &AppHandle, provider: &str) -> Vec<llm::agents::ModelGroup> {
    fn flat(models: Vec<String>) -> Vec<llm::agents::ModelGroup> {
        if models.is_empty() {
            Vec::new()
        } else {
            vec![llm::agents::ModelGroup {
                label: String::new(),
                models,
            }]
        }
    }
    match ProviderKind::from_str(provider) {
        Some(ProviderKind::Ollama) => flat(ollama_models().await),
        Some(ProviderKind::Compatible) => {
            let state = app.state::<AppState>();
            let (base_url, key) = {
                let base = state.config.lock().compat.base_url.clone();
                // No stored key → `None` — the listing still works for
                // open endpoints and simply comes back empty for keyed
                // ones, matching the every-failure-is-[] contract.
                let key = state.keystore.lock().key(ProviderKind::Compatible.as_str());
                (base, key)
            };
            flat(llm::compat::list_models(&base_url, key).await)
        }
        Some(ProviderKind::OpenRouter) => {
            // `key()` returns an owned Option — the lock drops before await.
            let key = app
                .state::<AppState>()
                .keystore
                .lock()
                .key(ProviderKind::OpenRouter.as_str());
            let live = llm::compat::list_models(llm::compat::OPENROUTER_BASE_URL, key).await;
            flat(if live.is_empty() {
                llm::static_models(ProviderKind::OpenRouter)
                    .iter()
                    .map(|s| s.to_string())
                    .collect()
            } else {
                live
            })
        }
        Some(ProviderKind::Devin) => {
            let state = app.state::<AppState>();
            let user_path = state.user_path().await.to_string();
            let (bin, workdir) = {
                let cfg = state.config.lock();
                let entry = cfg.agents.entry_for("devin");
                (
                    llm::agents::spec_for(ProviderKind::Devin)
                        .and_then(|s| llm::agents::resolve_binary(&entry, s, Some(&user_path))),
                    cfg.agents.workdir_for("devin"),
                )
            };
            match bin {
                Some(bin) => llm::agents::devin_models(&bin, &workdir, &user_path).await,
                None => Vec::new(),
            }
        }
        Some(ProviderKind::Opencode) => {
            let state = app.state::<AppState>();
            let user_path = state.user_path().await.to_string();
            let (bin, workdir) = {
                let cfg = state.config.lock();
                let entry = cfg.agents.entry_for("opencode");
                (
                    llm::agents::spec_for(ProviderKind::Opencode)
                        .and_then(|s| llm::agents::resolve_binary(&entry, s, Some(&user_path))),
                    cfg.agents.workdir_for("opencode"),
                )
            };
            match bin {
                Some(bin) => flat(llm::agents::opencode_models(&bin, &workdir, &user_path).await),
                None => Vec::new(),
            }
        }
        Some(ProviderKind::Codex) => {
            let state = app.state::<AppState>();
            let user_path = state.user_path().await.to_string();
            let (bin, workdir) = {
                let cfg = state.config.lock();
                let entry = cfg.agents.entry_for("codex");
                (
                    llm::agents::spec_for(ProviderKind::Codex)
                        .and_then(|s| llm::agents::resolve_binary(&entry, s, Some(&user_path))),
                    cfg.agents.workdir_for("codex"),
                )
            };
            let live = match bin {
                Some(bin) => llm::agents::codex_models(&bin, &workdir, &user_path).await,
                None => Vec::new(),
            };
            flat(llm::agents::or_fallback(
                live,
                llm::agents::CODEX_MODELS_FALLBACK,
            ))
        }
        Some(ProviderKind::Pi) => {
            let state = app.state::<AppState>();
            let user_path = state.user_path().await.to_string();
            let (bin, workdir) = {
                let cfg = state.config.lock();
                let entry = cfg.agents.entry_for("pi");
                (
                    llm::agents::spec_for(ProviderKind::Pi)
                        .and_then(|s| llm::agents::resolve_binary(&entry, s, Some(&user_path))),
                    cfg.agents.workdir_for("pi"),
                )
            };
            let live = match bin {
                Some(bin) => llm::agents::pi_models(&bin, &workdir, &user_path).await,
                None => Vec::new(),
            };
            if live.is_empty() {
                flat(
                    llm::agents::PI_MODELS_FALLBACK
                        .iter()
                        .map(|s| s.to_string())
                        .collect(),
                )
            } else {
                live
            }
        }
        Some(ProviderKind::GeminiCli) => {
            let state = app.state::<AppState>();
            let user_path = state.user_path().await.to_string();
            let (bin, workdir) = {
                let cfg = state.config.lock();
                let entry = cfg.agents.entry_for("gemini-cli");
                (
                    llm::agents::spec_for(ProviderKind::GeminiCli)
                        .and_then(|s| llm::agents::resolve_binary(&entry, s, Some(&user_path))),
                    cfg.agents.workdir_for("gemini-cli"),
                )
            };
            let live = match bin {
                Some(bin) => llm::agents::gemini_models(&bin, &workdir, &user_path).await,
                None => Vec::new(),
            };
            flat(llm::agents::or_fallback(
                live,
                llm::agents::GEMINI_MODELS_FALLBACK,
            ))
        }
        Some(ProviderKind::ClaudeCode) => {
            // Not a binary probe — claude has no machine-readable listing
            // (verified). The keystore's anthropic key unlocks the live
            // API; without it the static aliases+ids carry the picker.
            let key = app
                .state::<AppState>()
                .keystore
                .lock()
                .key(ProviderKind::Anthropic.as_str());
            let live = match key {
                Some(k) if !k.is_empty() => llm::agents::anthropic_models(&k).await,
                _ => Vec::new(),
            };
            let dated = llm::agents::or_fallback(live, llm::agents::CLAUDE_MODELS_FALLBACK);
            vec![
                llm::agents::ModelGroup {
                    label: "aliases".to_string(),
                    models: llm::agents::CLAUDE_ALIASES
                        .iter()
                        .map(|s| s.to_string())
                        .collect(),
                },
                llm::agents::ModelGroup {
                    label: "models".to_string(),
                    models: dated,
                },
            ]
        }
        Some(kind) => flat(
            llm::static_models(kind)
                .iter()
                .map(|s| s.to_string())
                .collect(),
        ),
        None => Vec::new(),
    }
}

// ---------------------------------------------------------------------------
// Commands — ask
// ---------------------------------------------------------------------------
