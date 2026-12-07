use super::*;

/// App-level state that isn't a provider or a window rect: first-run
/// progress, the appearance override, and the accent hue.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AppPrefs {
    /// `true` once the onboarding wizard has run through (or was finished
    /// early). `false` is also the correct read for a config file
    /// written before this field existed — those installs never saw the
    /// wizard, so onboarding re-runs once.
    pub onboarding_done: bool,
    /// `auto` | `light` | `dark`; validated by `config_set`.
    pub appearance: String,
    /// `en | zh | ja | ko | fr | es` — the user's main language: the
    /// chatbox/summary output language. STT always auto-detects the
    /// spoken language instead. Validated by `config_set`.
    pub main_language: String,
    /// `#rrggbb` accent — the single hue the whole UI derives from
    /// (`--accent` in index.css; `--primary`, the soft tint, the text
    /// variant, and the focus ring all `color-mix` off it). Validated by
    /// `config_set`; `""` in a file reads as the default.
    pub accent: String,
}

/// The spec's slate accent — `#3a7294` (DESIGN.md §2).
pub const DEFAULT_ACCENT: &str = "#3a7294";

pub(crate) fn validate_stt_provider(value: &str) -> Result<String, String> {
    let value = value.trim();
    if matches!(value, "deepgram" | "whisper" | "sherpa") {
        Ok(value.to_string())
    } else {
        Err(format!("unknown STT provider {value:?}"))
    }
}

pub(crate) fn validate_stt_model(value: &str) -> Result<String, String> {
    let value = value.trim();
    if value.is_empty() {
        Err("STT model must not be empty".to_string())
    } else {
        Ok(value.to_string())
    }
}

pub(crate) fn validate_whisper_model(value: &str) -> Result<String, String> {
    let value = value.trim();
    if value.is_empty() {
        return Err("STT model must not be empty".to_string());
    }
    entry_for_value(value)
        .map(|entry| entry.id.as_str().to_string())
        .ok_or_else(|| format!("unknown Whisper model {value:?}"))
}

pub(crate) fn validate_sherpa_model(value: &str) -> Result<String, String> {
    crate::sherpa_models::stt_entry_for_value(value.trim())
        .map(|entry| entry.id.as_str().to_string())
        .ok_or_else(|| format!("unknown Sherpa model {value:?}"))
}

pub(crate) fn validate_stt_model_for_provider(
    provider: &str,
    value: &str,
) -> Result<String, String> {
    if provider == "whisper" {
        validate_whisper_model(value)
    } else if provider == "sherpa" {
        validate_sherpa_model(value)
    } else {
        validate_stt_model(value)
    }
}

/// Apply the two STT config command keys. Returns `true` when `key` is an STT
/// key, allowing the command layer to keep its other writable keys separate.
pub(crate) fn apply_stt_config(
    models: &mut ModelPrefs,
    key: &str,
    value: &serde_json::Value,
) -> Result<bool, String> {
    match key {
        "models.stt_provider" => {
            let value = value
                .as_str()
                .ok_or("models.stt_provider must be a string")?;
            let provider = validate_stt_provider(value)?;
            // Provider and model are one transactional preference: never leave
            // a Whisper or Sherpa catalog name paired with another provider.
            if provider == "whisper" && entry_for_value(&models.stt_model).is_none() {
                models.stt_model = "tiny".to_string();
            } else if provider == "deepgram"
                && (entry_for_value(&models.stt_model).is_some()
                    || crate::sherpa_models::stt_entry_for_value(&models.stt_model).is_some())
            {
                models.stt_model = "nova-2".to_string();
            }
            if provider == "sherpa"
                && crate::sherpa_models::stt_entry_for_value(&models.stt_model).is_none()
            {
                models.stt_model = "sense-voice".to_string();
            }
            models.stt_provider = provider;
            Ok(true)
        }
        "models.stt_model" => {
            let value = value.as_str().ok_or("models.stt_model must be a string")?;
            models.stt_model = validate_stt_model_for_provider(&models.stt_provider, value)?;
            Ok(true)
        }
        _ => Ok(false),
    }
}

/// The six `app.main_language` codes (Settings → General).
pub(crate) fn validate_main_language(value: &str) -> Result<String, String> {
    let value = value.trim();
    if matches!(value, "en" | "zh" | "ja" | "ko" | "fr" | "es") {
        Ok(value.to_string())
    } else {
        Err(format!("unknown language {value:?}"))
    }
}

/// Apply the `recording.*` config command keys — same handled-shape as
/// [`apply_stt_config`].
pub(crate) fn apply_recording_config(
    recording: &mut RecordingPrefs,
    key: &str,
    value: &serde_json::Value,
) -> Result<bool, String> {
    match key {
        "recording.auto_screenshots" => {
            recording.auto_screenshots = value
                .as_bool()
                .ok_or("recording.auto_screenshots must be a bool")?;
            Ok(true)
        }
        "recording.fps" => {
            let fps = value.as_u64().ok_or("recording.fps must be a number")?;
            if !matches!(fps, 2 | 4 | 8) {
                return Err(format!("unknown fps {fps}"));
            }
            recording.fps = fps as u32;
            Ok(true)
        }
        "recording.summary_prompt" => {
            recording.summary_prompt = value
                .as_str()
                .ok_or("recording.summary_prompt must be a string")?
                .trim()
                .to_string();
            Ok(true)
        }
        _ => Ok(false),
    }
}

impl Default for AppPrefs {
    fn default() -> Self {
        Self {
            onboarding_done: false,
            appearance: "auto".into(),
            accent: DEFAULT_ACCENT.into(),
            main_language: "en".into(),
        }
    }
}

/// `[recording]` — ambient screen capture + voice-summary prefs.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RecordingPrefs {
    /// `enter_main` auto-starts the ambient screen recorder while the
    /// gate is `Main`; `false` leaves capture manual-only — the bar's
    /// record toggle still starts a session.
    pub auto_screenshots: bool,
    /// Screen frame-rate cap: 8 | 4 | 2 fps.
    pub fps: u32,
    /// The summary focus instruction appended to the summary system
    /// prompt (template text or custom); `""` reads as Meeting.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub summary_prompt: String,
}

impl Default for RecordingPrefs {
    fn default() -> Self {
        Self {
            auto_screenshots: true,
            fps: 4,
            summary_prompt: String::new(),
        }
    }
}

/// The OpenAI-compatible endpoint (DESIGN.md §6 BYOK): a display name
/// plus the `https://…/v1` base the `compatible` adapter posts to. The
/// key, if the endpoint needs one, lives in `keys.json` under
/// `"compatible"` — never in this file.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CompatPrefs {
    #[serde(skip_serializing_if = "String::is_empty")]
    pub name: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub base_url: String,
    /// `auto` | `responses` | `chat` — the wire API the compatible
    /// provider uses. Hand-edited invalid values normalize to `auto` on
    /// load; writes through `config_set` are rejected instead.
    #[serde(default = "default_compat_api_mode")]
    pub api_mode: String,
}

pub fn default_compat_api_mode() -> String {
    "auto".into()
}

impl Default for CompatPrefs {
    fn default() -> Self {
        Self {
            name: String::new(),
            base_url: String::new(),
            api_mode: default_compat_api_mode(),
        }
    }
}

pub(crate) fn valid_compat_api_mode(value: &str) -> bool {
    matches!(value.trim(), "auto" | "responses" | "chat")
}

/// The fallback image describer (`[vision]`): when `provider` names one
/// of the vision-capable providers (`ProviderKind::is_vision`) and an
/// answering provider rejects image input, the run's images go to this
/// model ONCE — the reply is a text description the chat candidate's
/// text-only retry answers over. It never pre-reads the screen. Keys
/// and `compat.base_url` are shared with the matching provider row;
/// `providers.order`/`disabled` don't apply here — this pick is
/// independent of the chain. `""` = off: a multimodal rejection fails
/// over to the next candidate instead.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct VisionPrefs {
    /// `"openai"` | `"gemini"` | `"openrouter"` | `"compatible"` | `""`.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub provider: String,
    /// Per-provider vision model memory (`vision.models.<id>`) — the
    /// same shape as `providers.models`, so switching the reader away
    /// and back restores its pick. Empty falls back to
    /// `llm::vision_default_model`.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub models: BTreeMap<String, String>,
}

impl VisionPrefs {
    /// The model the reader answers with: its remembered pick, else the
    /// provider's vision default (`""` for compatible — free-text only).
    pub fn model_for(&self, id: &str) -> String {
        if let Some(m) = self.models.get(id).filter(|m| !m.is_empty()) {
            return m.clone();
        }
        ProviderKind::from_str(id)
            .and_then(crate::llm::vision_default_model)
            .unwrap_or_default()
            .to_string()
    }
}

/// `[prompts]` — user-defined prompt presets; built-ins ship in
/// `presets.rs`, never in this file. Custom `id`s are webview-minted
/// `u:` strings; `prompts.custom` writes replace the whole list.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PromptPrefs {
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub custom: Vec<crate::presets::Preset>,
}

/// Apply the `prompts.*` config command keys — same handled-shape as
/// [`apply_stt_config`].
pub(crate) fn apply_prompts_config(
    prompts: &mut PromptPrefs,
    key: &str,
    value: &serde_json::Value,
) -> Result<bool, String> {
    match key {
        "prompts.custom" => {
            let raw: Vec<crate::presets::Preset> = serde_json::from_value(value.clone())
                .map_err(|e| format!("prompts.custom must be an array of presets: {e}"))?;
            *prompts = PromptPrefs {
                custom: crate::presets::validate_custom(raw)?,
            };
            Ok(true)
        }
        _ => Ok(false),
    }
}

/// Identity/preference memory (`[memory]`) — off by default, and the
/// toggle is the consent boundary: until `enabled` the app never sends
/// new ask text anywhere for fact extraction. The provider/model are a
/// dedicated pick — NOT part of the ask failover chain (`providers.order`
/// doesn't apply) — so a chain provider going away never silently
/// changes where memory reads go.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MemoryPrefs {
    /// Master consent gate. `false` → no extraction runs; the stored
    /// profile still injects into asks.
    #[serde(default, skip_serializing_if = "is_false")]
    pub enabled: bool,
    /// `llm::ProviderKind` id (`"openai"`, `"ollama"`, ...). `""` = unset.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub provider: String,
    /// Model id on that provider. `""` = unset.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub model: String,
}

/// Apply the `memory.*` config keys. `enabled` validates the FULL write
/// (provider + model already stored) because enabling is the consent
/// boundary — a half-configured extraction would either silently do
/// nothing or surprise the user.
pub(crate) fn apply_memory_config(
    memory: &mut MemoryPrefs,
    key: &str,
    value: &serde_json::Value,
) -> Result<bool, String> {
    match key {
        "memory.enabled" => {
            let enabled = value.as_bool().ok_or("memory.enabled expects a boolean")?;
            if enabled && (memory.provider.is_empty() || memory.model.is_empty()) {
                return Err(
                    "memory.provider and memory.model must be set before enabling memory".into(),
                );
            }
            memory.enabled = enabled;
            Ok(true)
        }
        "memory.provider" => {
            let provider = value
                .as_str()
                .ok_or("memory.provider expects a string")?
                .trim();
            if memory.enabled && provider.is_empty() {
                return Err("memory.provider must be set while memory is enabled".into());
            }
            if !provider.is_empty() {
                let Some(kind) = ProviderKind::from_str(provider) else {
                    return Err(format!("unknown memory provider {provider:?}"));
                };
                // Agent CLIs spawn through their own harness — a memory
                // pick here would silently fail via the HTTP factory's
                // CliStub on every extraction.
                if kind.is_cli() {
                    return Err(format!(
                        "memory provider {provider:?} is an agent CLI — agent CLIs can't serve memory hooks"
                    ));
                }
            }
            memory.provider = provider.to_string();
            Ok(true)
        }
        "memory.model" => {
            let model = value
                .as_str()
                .ok_or("memory.model expects a string")?
                .trim();
            if memory.enabled && model.is_empty() {
                return Err("memory.model must be set while memory is enabled".into());
            }
            if model.chars().count() > 128 {
                return Err("memory.model must be 128 characters or fewer".into());
            }
            memory.model = model.to_string();
            Ok(true)
        }
        _ => Ok(false),
    }
}

/// `[agents]` — local coding-agent CLIs. The shared `workdir` is the
/// spawn cwd for every agent that doesn't override it; `agents.<id>`
/// entries carry a binary path override, a per-agent workdir, and raw
/// extra args appended to every invocation (the permission escape
/// hatch — e.g. `["--sandbox","workspace-write"]` for codex).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AgentPrefs {
    /// Shared spawn cwd; empty resolves to the user's home dir.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub workdir: String,
    /// Per-agent entries keyed by `ProviderKind::as_str` id — `flatten`
    /// puts `[agents.<id>]` tables here.
    #[serde(skip_serializing_if = "BTreeMap::is_empty", flatten)]
    pub entries: BTreeMap<String, AgentEntry>,
}

/// One `[agents.<id>]` entry — every field optional.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AgentEntry {
    /// Binary path override; empty → PATH lookup of the canonical name.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub command: String,
    /// Per-agent spawn cwd; empty → `[agents].workdir`.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub workdir: String,
    /// Extra argv appended to every headless invocation.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub extra_args: Vec<String>,
}

impl AgentPrefs {
    /// The configured entry for `id` — defaults when absent.
    pub fn entry_for(&self, id: &str) -> AgentEntry {
        self.entries.get(id).cloned().unwrap_or_default()
    }

    /// Spawn cwd resolution: per-agent override → shared → home dir.
    pub fn workdir_for(&self, id: &str) -> String {
        if let Some(w) = self
            .entries
            .get(id)
            .map(|e| e.workdir.trim())
            .filter(|w| !w.is_empty())
        {
            return w.to_string();
        }
        if !self.workdir.trim().is_empty() {
            return self.workdir.trim().to_string();
        }
        std::env::var("HOME")
            .or_else(|_| std::env::var("USERPROFILE"))
            .unwrap_or_else(|_| "/".to_string())
    }
}

/// Apply the `agents.*` config keys: `agents.workdir` (shared cwd) and
/// `agents.<id>.{command,workdir,extra_args}`. The `<id>` must name a
/// cli agent kind — writes for API providers or unknown ids are
/// rejected so a typo can't mint a dead entry.
pub(crate) fn apply_agents_config(
    agents: &mut AgentPrefs,
    key: &str,
    value: &serde_json::Value,
) -> Result<bool, String> {
    if key == "agents.workdir" {
        agents.workdir = value
            .as_str()
            .ok_or("agents.workdir must be a string")?
            .trim()
            .to_string();
        return Ok(true);
    }
    let Some(rest) = key.strip_prefix("agents.") else {
        return Ok(false);
    };
    let Some((id, field)) = rest.split_once('.') else {
        return Ok(false);
    };
    let known = ProviderKind::from_str(id).is_some_and(|k| k.is_cli());
    if !known {
        return Err(format!("unknown agent id {id:?}"));
    }
    let entry = agents.entries.entry(id.to_string()).or_default();
    match field {
        "command" | "workdir" => {
            let v = value
                .as_str()
                .ok_or_else(|| format!("{key} must be a string"))?
                .trim()
                .to_string();
            if field == "command" {
                entry.command = v;
            } else {
                entry.workdir = v;
            }
        }
        "extra_args" => {
            let arr = value
                .as_array()
                .ok_or_else(|| format!("{key} must be an array of strings"))?;
            entry.extra_args = arr
                .iter()
                .map(|v| {
                    v.as_str()
                        .map(str::to_string)
                        .ok_or_else(|| format!("{key} entries must be strings"))
                })
                .collect::<Result<_, _>>()?;
        }
        _ => return Ok(false),
    }
    Ok(true)
}

/// `[tools]` — `allowed` holds "Always allow" grants (written by
/// approvals and the Settings revoke list); `disabled` hides built-ins.
/// MCP names (`mcp:*`) are grantable but never disablable — removing
/// an MCP tool means removing its server.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ToolPrefs {
    pub allowed: Vec<String>,
    pub disabled: Vec<String>,
}

/// `[mcp]` — stdio MCP servers, one `[[mcp.servers]]` row each. Servers
/// spawn lazily on first use (never at startup), so a broken row can't
/// slow the app down; the runtime lifecycle lives in `tools::mcp`.
/// `env` is plaintext in `config.toml` (0644) like every non-secret
/// pref — document it honestly, never log or echo the values.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct McpPrefs {
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub servers: Vec<McpServerPref>,
}

/// One `[[mcp.servers]]` row. `name` is the `mcp:<name>:<tool>`
/// namespace segment — uniqueness/charset enforced below because tool
/// names parse on it. `command`/`args`/`env` are the spawn contract:
/// the child inherits the app environment plus the login-shell PATH,
/// with `env` winning over both.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct McpServerPref {
    pub name: String,
    pub command: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub args: Vec<String>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub env: BTreeMap<String, String>,
    /// Toggled off in Settings — never spawned, killed on the next
    /// reconcile, tools stay unadvertised. Absent means live: existing
    /// configs need no migration.
    #[serde(skip_serializing_if = "is_false")]
    pub disabled: bool,
}

/// One server row's shape — `name` is 1–32 chars of `[a-z0-9-]`
/// (lowercase only: it's a machine namespace, not a label), `command`
/// non-empty. The count/length caps are write-time hygiene against
/// crafted invokes, not real budgets.
pub(crate) fn validate_mcp_server(s: &McpServerPref) -> Result<(), String> {
    let name_ok = !s.name.is_empty()
        && s.name.len() <= 32
        && s
            .name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-');
    if !name_ok {
        return Err(format!(
            "invalid mcp server name {:?} — 1–32 chars of a-z, 0-9, '-'",
            s.name
        ));
    }
    if s.command.is_empty() || s.command.len() > 256 {
        return Err(format!(
            "mcp server {:?} needs a non-empty command (≤256 chars)",
            s.name
        ));
    }
    if s.args.len() > 64 || s.args.iter().any(|a| a.len() > 1024) {
        return Err(format!("mcp server {:?} has too many/long args", s.name));
    }
    if s.env.len() > 64
        || s
            .env
            .iter()
            .any(|(k, v)| k.is_empty() || k.len() > 128 || v.len() > 1024)
    {
        return Err(format!("mcp server {:?} has too many/long env vars", s.name));
    }
    Ok(())
}

/// `config_set('mcp.servers')` validation — a whole-list replace like
/// `prompts.custom`: the write REJECTS on the first bad row. Returns
/// the list with `name`/`command` trimmed.
pub(crate) fn validate_mcp_servers(list: Vec<McpServerPref>) -> Result<Vec<McpServerPref>, String> {
    if list.len() > 32 {
        return Err("at most 32 mcp servers".to_string());
    }
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::with_capacity(list.len());
    for mut s in list {
        s.name = s.name.trim().to_string();
        s.command = s.command.trim().to_string();
        validate_mcp_server(&s)?;
        if !seen.insert(s.name.clone()) {
            return Err(format!("duplicate mcp server name {:?}", s.name));
        }
        out.push(s);
    }
    Ok(out)
}

/// Apply the `mcp.*` config command keys — same handled-shape as
/// [`apply_prompts_config`].
pub(crate) fn apply_mcp_config(
    mcp: &mut McpPrefs,
    key: &str,
    value: &serde_json::Value,
) -> Result<bool, String> {
    match key {
        "mcp.servers" => {
            let raw: Vec<McpServerPref> = serde_json::from_value(value.clone())
                .map_err(|e| format!("mcp.servers must be an array of servers: {e}"))?;
            *mcp = McpPrefs {
                servers: validate_mcp_servers(raw)?,
            };
            Ok(true)
        }
        _ => Ok(false),
    }
}

/// Provider enable/order/model memory (`[providers]`). The ordered list
/// IS the failover chain: asks try providers front-to-back, skipping
/// `disabled` entries and any provider that isn't usable (no key where
/// one is required, no `compat.base_url` for `compatible`, no resolvable
/// model). The drag order in Settings → Providers writes `order`
/// verbatim; the switches write `disabled`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ProviderPrefs {
    /// Provider ids in failover-priority order. Load-time normalization
    /// drops unknown ids, dedupes, and appends any provider the file is
    /// missing in catalog order — so a config written before a provider
    /// existed still picks it up at the end of the chain.
    pub order: Vec<String>,
    /// Ids switched off in settings — skipped at ask time but kept in
    /// `order` so re-enabling restores their priority slot.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub disabled: Vec<String>,
    /// Per-provider model memory (`providers.models.<id>`): the model
    /// each provider answers with when its turn comes. Replaces the
    /// single `[models] llm_*` pair, which `load_from` folds in.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub models: BTreeMap<String, String>,
    /// Per-provider effort memory (`providers.efforts.<id>`): the agent
    /// CLI's effort/thinking level. Empty/absent = provider default —
    /// no flag is passed. Only cli agents consume it today.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub efforts: BTreeMap<String, String>,
}

impl ProviderPrefs {
    /// The model `id` answers with: its remembered pick, else the
    /// provider's first static model (`""` for live-list providers —
    /// Ollama/compatible have no static catalog).
    pub fn model_for(&self, id: &str) -> String {
        if let Some(m) = self.models.get(id).filter(|m| !m.is_empty()) {
            return m.clone();
        }
        ProviderKind::from_str(id)
            .map(crate::llm::static_models)
            .and_then(|list| list.first().copied())
            .unwrap_or_default()
            .to_string()
    }

    /// The effort `id` runs with (`providers.efforts.<id>`) — `""` unset.
    pub fn effort_for(&self, id: &str) -> String {
        self.efforts.get(id).cloned().unwrap_or_default()
    }

    /// True when `id` is enabled (absent from `disabled` = enabled).
    pub fn is_enabled(&self, id: &str) -> bool {
        !self.disabled.iter().any(|d| d == id)
    }
}

impl Default for ProviderPrefs {
    fn default() -> Self {
        Self {
            order: ProviderKind::ALL
                .iter()
                .map(|k| k.as_str().to_string())
                .collect(),
            disabled: Vec::new(),
            models: BTreeMap::new(),
            efforts: BTreeMap::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ModelPrefs {
    /// Legacy single-provider selection (pre-`[providers]` configs).
    /// Still deserialized so `load_from` can fold it into
    /// `providers.models`; never written back — `skip_serializing`
    /// self-cleans it from `config.toml` on the next save.
    #[serde(skip_serializing)]
    pub llm_provider: String,
    #[serde(skip_serializing)]
    pub llm_model: String,
    pub stt_provider: String,
    pub stt_model: String,
}

impl Default for ModelPrefs {
    fn default() -> Self {
        Self {
            llm_provider: "openai".into(),
            llm_model: "gpt-4o".into(),
            stt_provider: "deepgram".into(),
            stt_model: "nova-2".into(),
        }
    }
}

/// Remembered bar position; `None` until the user moves the window.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct WindowPrefs {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bar_x: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bar_y: Option<f64>,
    /// `true` freezes the bar's position — pointer drags are suppressed
    /// webview-side while programmatic moves (snap/re-center) still work.
    #[serde(skip_serializing_if = "is_false")]
    pub bar_locked: bool,
}

fn is_false(v: &bool) -> bool {
    !*v
}

/// The configurable bindings (Settings → Hotkeys rebinds each).
/// `bring_to_front` and `start_listen` are the two OS-global chords;
/// screen recording, history, and the position lock are bar-local
/// chords matched by the focused bar webview. Every other key is fixed
/// inside the bar webview:
/// `Cmd+,` opens settings while the bar is active, and at the input
/// `Enter` sends / `Shift+Enter` adds a line / `Cmd+Enter` sends with
/// the current screen frame.
/// `CmdOrCtrl` resolves to Cmd on macOS and Ctrl elsewhere — plain
/// `Cmd` would bind the Win key on Windows/Linux.
pub fn default_hotkeys() -> BTreeMap<String, String> {
    BTreeMap::from([
        ("bring_to_front".into(), "CmdOrCtrl+Alt+Space".into()),
        ("toggle_capture".into(), "CmdOrCtrl+Alt+R".into()),
        ("start_listen".into(), "CmdOrCtrl+Alt+T".into()),
        ("show_history".into(), "CmdOrCtrl+Alt+H".into()),
        ("toggle_lock".into(), "CmdOrCtrl+Shift+L".into()),
    ])
}

/// A `[hotkeys]` table may list only user overrides; fill in the spec
/// defaults for every action it doesn't mention, and drop names this
/// build doesn't know (stale `move_up`/`next_step`/`screen_only`/
/// `show_settings` keys from older configs would otherwise sit in the
/// file forever — nothing binds them).
pub(super) fn merge_default_hotkeys<'de, D>(
    deserializer: D,
) -> Result<BTreeMap<String, String>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let mut map = BTreeMap::<String, String>::deserialize(deserializer)?;
    let defaults = default_hotkeys();
    map.retain(|action, _| defaults.contains_key(action));
    for (action, accel) in defaults {
        map.entry(action).or_insert(accel);
    }
    Ok(map)
}
