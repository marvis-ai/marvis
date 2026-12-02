mod prefs;

pub(crate) use prefs::*;

#[cfg(test)]
mod tests;

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::Path;

use crate::llm::ProviderKind;
use crate::paths;
use crate::voice_models::entry_for_value;

/// Non-secret preferences, persisted as `~/.marvis/config.toml` (0644).
///
/// Every section and field is `#[serde(default)]`: a partial or missing
/// section deserializes to defaults instead of erroring or resetting.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub app: AppPrefs,
    pub models: ModelPrefs,
    /// Provider enable/order/model memory — see [`ProviderPrefs`].
    pub providers: ProviderPrefs,
    /// Ambient screen capture + voice-summary prefs — see [`RecordingPrefs`].
    pub recording: RecordingPrefs,
    #[serde(
        default = "default_hotkeys",
        deserialize_with = "merge_default_hotkeys"
    )]
    pub hotkeys: BTreeMap<String, String>,
    pub window: WindowPrefs,
    pub compat: CompatPrefs,
    /// The fallback image describer — see [`VisionPrefs`].
    pub vision: VisionPrefs,
    /// User-defined prompt presets — see [`PromptPrefs`].
    pub prompts: PromptPrefs,
    /// Consent-gated identity memory — see [`MemoryPrefs`].
    pub memory: MemoryPrefs,
    /// Local coding-agent CLIs — see [`AgentPrefs`].
    pub agents: AgentPrefs,
    /// Ask tool grants/disables — see [`ToolPrefs`].
    pub tools: ToolPrefs,
    /// stdio MCP server rows — see [`McpPrefs`].
    pub mcp: McpPrefs,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            app: AppPrefs::default(),
            models: ModelPrefs::default(),
            providers: ProviderPrefs::default(),
            recording: RecordingPrefs::default(),
            hotkeys: default_hotkeys(),
            window: WindowPrefs::default(),
            compat: CompatPrefs::default(),
            vision: VisionPrefs::default(),
            prompts: PromptPrefs::default(),
            memory: MemoryPrefs::default(),
            agents: AgentPrefs::default(),
            tools: ToolPrefs::default(),
            mcp: McpPrefs::default(),
        }
    }
}

impl Config {
    /// Load from an explicit path. Missing file → defaults.
    pub fn load_from(path: impl AsRef<Path>) -> anyhow::Result<Self> {
        let path = path.as_ref();
        if !path.exists() {
            return Ok(Self::default());
        }
        let text = std::fs::read_to_string(path)?;
        let mut cfg: Self = toml::from_str(&text)?;
        cfg.normalize();
        Ok(cfg)
    }

    /// Post-load hygiene: `providers.order`/`disabled`/`models` drop
    /// unknown ids and fill gaps in catalog order, and a legacy
    /// `[models] llm_*` selection migrates into `providers.models`
    /// (only when that provider has no remembered model yet).
    fn normalize(&mut self) {
        let known = |id: &str| ProviderKind::from_str(id).is_some();

        let mut order: Vec<String> = Vec::new();
        for id in &self.providers.order {
            if known(id) && !order.contains(id) {
                order.push(id.clone());
            }
        }
        for kind in ProviderKind::ALL {
            let id = kind.as_str();
            if !order.iter().any(|o| o == id) {
                order.push(id.to_string());
            }
        }
        self.providers.order = order;

        let mut seen = std::collections::HashSet::new();
        self.providers
            .disabled
            .retain(|id| known(id) && seen.insert(id.clone()));
        self.providers
            .models
            .retain(|id, m| known(id) && !m.is_empty());

        // `[agents.<id>]` tables keyed by an unknown or non-cli id are
        // dead entries — drop them like the provider maps above.
        self.agents
            .entries
            .retain(|id, _| ProviderKind::from_str(id).is_some_and(|k| k.is_cli()));

        if known(&self.models.llm_provider) && !self.models.llm_model.is_empty() {
            self.providers
                .models
                .entry(self.models.llm_provider.clone())
                .or_insert_with(|| self.models.llm_model.clone());
        }

        // Hand-edited compatible API modes normalize rather than failing
        // the whole config load; explicit `config_set` writes stay strict.
        self.compat.api_mode = self.compat.api_mode.trim().to_string();
        if !valid_compat_api_mode(&self.compat.api_mode) {
            self.compat.api_mode = default_compat_api_mode();
        }

        // The vision pick is stricter than the chain's: an id outside
        // `is_vision` (or junk) turns the fallback describer off rather
        // than letting a hand-edited file name a provider the UI can't represent.
        let vision = |id: &str| ProviderKind::from_str(id).is_some_and(|k| k.is_vision());
        if !self.vision.provider.is_empty() && !vision(&self.vision.provider) {
            self.vision.provider.clear();
        }
        self.vision
            .models
            .retain(|id, m| vision(id) && !m.is_empty());

        // A hand-edited `[memory]` keeps a known provider id (the
        // settings pick restores) but can't stay enabled without a
        // model — extraction would have nothing to call.
        self.memory.provider = self.memory.provider.trim().to_string();
        self.memory.model = self.memory.model.trim().to_string();
        if !known(&self.memory.provider) {
            self.memory.provider.clear();
        }
        if self.memory.provider.is_empty() || self.memory.model.is_empty() {
            self.memory.enabled = false;
        }

        // A hand-edited `[[prompts.custom]]` keeps its valid rows —
        // malformed rows and duplicate ids drop.
        let mut seen = std::collections::HashSet::new();
        self.prompts.custom.retain_mut(|p| {
            p.id = p.id.trim().to_string();
            p.name = p.name.trim().to_string();
            p.text = p.text.trim().to_string();
            crate::presets::validate(p).is_ok() && seen.insert(p.id.clone())
        });

        if !matches!(
            self.app.main_language.as_str(),
            "en" | "zh" | "ja" | "ko" | "fr" | "es"
        ) {
            self.app.main_language = "en".into();
        }
        if !matches!(self.recording.fps, 2 | 4 | 8) {
            self.recording.fps = 4;
        }
        self.recording.summary_prompt = self.recording.summary_prompt.trim().to_string();

        // `[tools]` lists are plain string sets. Built-in names match
        // `[a-z0-9_]{1,64}`; `allowed` additionally keeps `mcp:`-prefixed
        // grants (bounded like `tool_set_grant`'s 64-char write check).
        // `disabled` never keeps an `mcp:` name — removing an MCP tool
        // means removing its server. Both dedupe like the provider
        // lists above.
        let builtin_name = |n: &str| {
            !n.is_empty()
                && n.len() <= 64
                && n.chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
        };
        let mcp_grant = |n: &str| {
            n.len() <= 64
                && n
                    .strip_prefix("mcp:")
                    .is_some_and(|rest| !rest.is_empty())
        };
        let mut seen = std::collections::HashSet::new();
        self.tools.disabled.retain(|n| {
            builtin_name(n) && !n.starts_with("mcp:") && seen.insert(n.clone())
        });
        let mut seen = std::collections::HashSet::new();
        self.tools
            .allowed
            .retain(|n| (builtin_name(n) || mcp_grant(n)) && seen.insert(n.clone()));

        // `[mcp].servers` — like `[[prompts.custom]]`: malformed rows
        // and duplicate names drop; valid rows keep their full shape
        // (args/env are the spawn contract — opaque here).
        let mut seen = std::collections::HashSet::new();
        self.mcp.servers.retain_mut(|s| {
            s.name = s.name.trim().to_string();
            s.command = s.command.trim().to_string();
            validate_mcp_server(s).is_ok() && seen.insert(s.name.clone())
        });
    }

    /// Atomic write: `config.toml.tmp` then rename — the same pattern
    /// `keys.json` uses.
    pub fn save_to(&self, path: impl AsRef<Path>) -> anyhow::Result<()> {
        let path = path.as_ref();
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let mut tmp = path.as_os_str().to_os_string();
        tmp.push(".tmp");
        std::fs::write(&tmp, toml::to_string_pretty(self)?)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o644))?;
        }
        std::fs::rename(&tmp, path)?;
        Ok(())
    }
}

/// Load `~/.marvis/config.toml`; falls back to defaults on any error.
pub fn load() -> Config {
    load_or_default(&paths::config_file())
}

fn load_or_default(path: &Path) -> Config {
    match Config::load_from(path) {
        Ok(cfg) => cfg,
        Err(err) => {
            log::warn!("failed to load {}: {err}; using defaults", path.display());
            let mut backup = path.as_os_str().to_os_string();
            backup.push(".bak");
            if let Err(error) = std::fs::copy(path, &backup) {
                log::warn!("failed to preserve unreadable config: {error}");
            }
            Config::default()
        }
    }
}

/// Save to `~/.marvis/config.toml` (atomic tmp + rename).
pub fn save(config: &Config) -> anyhow::Result<()> {
    config.save_to(paths::config_file())
}
