//! tools — the Ask agentic loop's execution layer. The registry merges
//! built-in tools (builtins::CATALOG) with MCP-provided tools (later
//! plan); every call passes the same approval gate in `ask/tools.rs`.

pub(crate) mod builtins;

use std::collections::HashMap;

use serde_json::Value;
use tauri::AppHandle;

use crate::capture::Frame;
use crate::llm::ToolSpec;

/// One tool's execution output — `content` is what the model reads;
/// `image_jpeg` rides `screen_capture` results into the tool message.
#[derive(Debug)]
pub(crate) struct ToolOutput {
    /// Written by the runners (Tasks 8–9); `execute` bounds it and the
    /// tool-result message (Task 10) carries it back to the model.
    #[allow(dead_code)]
    pub content: String,
    /// Set only by `screen_capture`; adapters serialize it natively.
    #[allow(dead_code)]
    pub image_jpeg: Option<Vec<u8>>,
}

/// What a built-in needs at execution time — `app` covers plugin calls
/// (notifications); `shot` is the one-shot screenshot seam
/// (`crate::capture::shot_fullscreen` in prod, stubbed in tests — same
/// pattern as `ScreenInput::shot`). `app` is `Option` because `AppHandle`
/// has no test constructor — prod always `Some`, tests `None` (notify
/// errors honestly on `None`).
#[derive(Clone)]
pub(crate) struct ToolContext {
    /// `None` in tests (`AppHandle` has no test ctor); prod `Some`.
    #[allow(dead_code)] // read by the OS/plugin runners (Tasks 8–9)
    pub app: Option<AppHandle>,
    /// `crate::capture::shot_fullscreen` in prod; stubbed in tests.
    #[allow(dead_code)] // read by `screen_capture` (Task 9)
    pub shot: fn() -> anyhow::Result<Option<Frame>>,
}

/// Sync runner — every built-in shells out or hits a sync OS API;
/// `execute` wraps it in `spawn_blocking`. Pure `fn` (not closure) so
/// CATALOG stays a static table and arg-validation cores stay testable
/// without an AppHandle.
pub(crate) type ToolRun = fn(&Value, &ToolContext) -> Result<ToolOutput, String>;

struct BuiltInTool {
    spec: ToolSpec,
    /// Read only by `execute` — dead until the agentic loop calls it.
    #[allow(dead_code)]
    run: ToolRun,
}

/// The built-in catalog — CATALOG order is the Settings list order and
/// the order specs are advertised to the model.
pub(crate) struct ToolRegistry {
    tools: Vec<BuiltInTool>,
    by_name: HashMap<String, usize>,
}

/// Tool-result text bound — a clipboard/screen dump must not blow the
/// context window; the model sees the head plus a marker.
#[allow(dead_code)] // used by `execute`, dead until the loop calls it
const TOOL_CONTENT_CAP: usize = 8000;

impl ToolRegistry {
    pub(crate) fn new() -> Self {
        let tools: Vec<BuiltInTool> = builtins::CATALOG
            .iter()
            .map(|(spec, run)| BuiltInTool {
                spec: spec(),
                run: *run,
            })
            .collect();
        let by_name = tools
            .iter()
            .enumerate()
            .map(|(i, t)| (t.spec.name.clone(), i))
            .collect();
        Self { tools, by_name }
    }

    /// Advertised specs minus `disabled` names. MCP tools merge in a
    /// later plan — `specs` is the seam preset narrowing also uses.
    pub(crate) fn specs(&self, disabled: &[String]) -> Vec<ToolSpec> {
        self.tools
            .iter()
            .filter(|t| !disabled.iter().any(|d| d == &t.spec.name))
            .map(|t| t.spec.clone())
            .collect()
    }

    pub(crate) fn is_known(&self, name: &str) -> bool {
        self.by_name.contains_key(name)
    }

    /// Unknown names error — the loop maps that to an `is_error` tool
    /// result, never a run failure. Everything runs on the blocking
    /// pool (OS calls); the context is cloned in because the closure
    /// must be `'static`.
    #[allow(dead_code)] // reserved — the agentic loop calls it (Task 10)
    pub(crate) async fn execute(
        &self,
        name: &str,
        args: Value,
        ctx: &ToolContext,
    ) -> Result<ToolOutput, String> {
        let Some(&i) = self.by_name.get(name) else {
            return Err(format!("unknown tool {name:?}"));
        };
        let run = self.tools[i].run;
        let ctx = ctx.clone();
        let mut out = tokio::task::spawn_blocking(move || run(&args, &ctx))
            .await
            .map_err(|e| format!("tool task failed: {e}"))??;
        if out.content.chars().count() > TOOL_CONTENT_CAP {
            let mut head: String = out.content.chars().take(TOOL_CONTENT_CAP).collect();
            head.push_str("\n[truncated]");
            out.content = head;
        }
        Ok(out)
    }
}

impl Default for ToolRegistry {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn specs_filter_disabled() {
        let r = ToolRegistry::new();
        assert_eq!(r.specs(&[]).len(), 8);
        let specs = r.specs(&["notify".to_string()]);
        assert_eq!(specs.len(), 7);
        assert!(!specs.iter().any(|s| s.name == "notify"));
    }

    #[test]
    fn is_known_covers_catalog() {
        let r = ToolRegistry::new();
        assert!(r.is_known("clipboard_write"));
        assert!(!r.is_known("nope"));
        assert!(!r.is_known("mcp:x:y")); // MCP lands later
    }
}
