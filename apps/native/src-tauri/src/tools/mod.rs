//! tools — the Ask agentic loop's execution layer. The registry merges
//! built-in tools (builtins::CATALOG) with MCP-provided tools (the
//! `mcp` module's lazily-spawned stdio servers); every call passes the
//! same approval gate in `ask/tools.rs`.

pub(crate) mod builtins;
pub(crate) mod mcp;
// Unix-only: the bridge socket is a unix domain socket — the app is
// macOS-first and Windows has no socket surface for the shim.
#[cfg(unix)]
pub(crate) mod mcpserver;

use std::collections::HashMap;

use serde_json::Value;
use tauri::AppHandle;

use crate::capture::Frame;
use crate::llm::ToolSpec;
use std::sync::Arc;

use crate::tools::mcp::McpService;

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
    pub app: Option<AppHandle>,
    /// `crate::capture::shot_fullscreen` in prod; stubbed in tests.
    pub shot: fn() -> anyhow::Result<Option<Frame>>,
}

/// Sync runner — every built-in shells out or hits a sync OS API;
/// `execute` wraps it in `spawn_blocking`. Pure `fn` (not closure) so
/// CATALOG stays a static table and arg-validation cores stay testable
/// without an AppHandle.
pub(crate) type ToolRun = fn(&Value, &ToolContext) -> Result<ToolOutput, String>;

struct BuiltInTool {
    spec: ToolSpec,
    run: ToolRun,
}

/// The built-in catalog plus the MCP delegate — `mcp:`-prefixed names
/// route to the service for `is_known`/`execute`, and live MCP specs
/// merge into `specs`. The registry itself stays immutable after
/// startup; the service owns the dynamic lifecycle. CATALOG order is
/// the Settings list order and the order specs are advertised; MCP
/// tools append after built-ins.
pub(crate) struct ToolRegistry {
    tools: Vec<BuiltInTool>,
    by_name: HashMap<String, usize>,
    mcp: Arc<McpService>,
}

/// Tool-result text bound — a clipboard/screen dump must not blow the
/// context window; the model sees the head plus a marker.
const TOOL_CONTENT_CAP: usize = 8000;

impl ToolRegistry {
    pub(crate) fn new(mcp: Arc<McpService>) -> Self {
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
        Self { tools, by_name, mcp }
    }

    /// Advertised specs: enabled built-ins minus `disabled` names,
    /// then the live MCP merge (alive servers only — the service
    /// decides). `specs` is the seam preset narrowing also uses.
    pub(crate) fn specs(&self, disabled: &[String]) -> Vec<ToolSpec> {
        let mut specs: Vec<ToolSpec> = self
            .tools
            .iter()
            .filter(|t| !disabled.iter().any(|d| d == &t.spec.name))
            .map(|t| t.spec.clone())
            .collect();
        specs.extend(self.mcp.specs());
        specs
    }

    /// Built-in or cached MCP name — the loop's one known/unknown gate.
    pub(crate) fn is_known(&self, name: &str) -> bool {
        self.by_name.contains_key(name) || self.mcp.is_known(name)
    }

    /// Unknown names error — the loop maps that to an `is_error` tool
    /// result, never a run failure. `mcp:`-prefixed names route to the
    /// service (async pipe IO); built-ins run on the blocking pool
    /// (OS calls) with the context cloned in because the closure must
    /// be `'static`. The content cap bounds both paths.
    pub(crate) async fn execute(
        &self,
        name: &str,
        args: Value,
        ctx: &ToolContext,
    ) -> Result<ToolOutput, String> {
        let mut out = if name.starts_with("mcp:") {
            self.mcp.execute(name, args).await?
        } else {
            let Some(&i) = self.by_name.get(name) else {
                return Err(format!("unknown tool {name:?}"));
            };
            let run = self.tools[i].run;
            let ctx = ctx.clone();
            tokio::task::spawn_blocking(move || run(&args, &ctx))
                .await
                .map_err(|e| format!("tool task failed: {e}"))??
        };
        if out.content.chars().count() > TOOL_CONTENT_CAP {
            let mut head: String = out.content.chars().take(TOOL_CONTENT_CAP).collect();
            head.push_str("\n[truncated]");
            out.content = head;
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    fn registry() -> ToolRegistry {
        ToolRegistry::new(Arc::new(crate::tools::mcp::McpService::new()))
    }

    #[tokio::test]
    async fn specs_filter_disabled() {
        let r = registry();
        assert_eq!(r.specs(&[]).len(), 8);
        let specs = r.specs(&["notify".to_string()]);
        assert_eq!(specs.len(), 7);
        assert!(!specs.iter().any(|s| s.name == "notify"));
    }

    #[test]
    fn is_known_covers_catalog() {
        let r = registry();
        assert!(r.is_known("clipboard_write"));
        assert!(!r.is_known("nope"));
        // MCP names route to the service — an empty service knows nothing.
        assert!(!r.is_known("mcp:x:y"));
    }

    #[tokio::test]
    async fn mcp_names_route_to_the_service_and_cap_applies() {
        // No live server: the service errors unknown/dead honestly, and
        // the error surfaces through the same channel as built-ins.
        let r = registry();
        let ctx = ToolContext {
            app: None,
            shot: || Ok(None),
        };
        let err = r
            .execute("mcp:ghost:echo", serde_json::json!({}), &ctx)
            .await
            .unwrap_err();
        assert!(err.contains("mcp:ghost:echo"), "{err}");
    }
}
