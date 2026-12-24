//! tools — the agentic loop's per-run machinery. [`stream_with_tools`]
//! drives `stream → collect calls → approve → execute → append →
//! recall` until the model answers in text, the call budget ends, or
//! the stream fails/cancels. Every tool call passes [`resolve_call`]'s
//! gate — known/enabled check → `[tools].allowed` grant → approval
//! card (`ask:tool` + a [`PendingApproval`] oneshot) → execute — and NO
//! failure mode fails the run: each becomes an `is_error` [`ToolResult`]
//! the model reads and can react to.
//!
//! Approval state lives in the `pending` map keyed by [`pending_key`] —
//! `ask_tool_respond` resolves the card through the oneshot, `ask_runs`
//! resyncs the card metadata (never the sender). `run`/`session_id`
//! ride the shared emit wrapper, so a stopped run's card drops at the
//! same fold gate as every other `ask:*` packet.
//!
//! Lock discipline (rule 14): `config`/`pending` are `parking_lot`
//! mutexes taken only for synchronous reads/writes — every guard drops
//! before an `.await`. `pending` is a LEAF lock: nothing holding it
//! ever takes `runs`, so `runs_payload` reads it after dropping the
//! `runs` guard rather than nesting.

use std::collections::HashMap;
use std::sync::Arc;

use parking_lot::Mutex;
use serde_json::Value;
use tauri::AppHandle;
use tokio::sync::oneshot;

use super::stream::{stream_once, StreamOutcome};
use super::*;
use crate::llm::{ToolCall, ToolResult};
use crate::tools::{ToolContext, ToolOutput, ToolRegistry};

/// Upper bound on tool calls ONE run may resolve — past it the loop
/// advertises no tools, forcing a final text answer. Sequential
/// approval means the budget is also the worst-case card count.
pub(crate) const MAX_TOOL_CALLS: usize = 8;

/// The approval card's answer — `ask_tool_respond` maps its wire
/// strings onto these. A dropped sender (cancelled/ended run) reads
/// as `Deny`, never a hang.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ToolDecision {
    AllowOnce,
    Always,
    Deny,
}

/// One pending approval — inserted by `resolve_call` before the
/// `ask:tool` emit, removed when the decision lands (or the run's
/// cancel wins the select). `tx` is the only channel back to the
/// loop; the rest is the metadata `ask_runs` resyncs for the card.
pub(crate) struct PendingApproval {
    pub session_id: Option<i64>,
    pub run: u64,
    pub call_id: String,
    pub tool: String,
    /// Pretty-JSON arg preview for the card — bounded, display only.
    pub summary: String,
    pub tx: oneshot::Sender<ToolDecision>,
}

/// Everything one run's tool loop needs — built once in `kick`, moved
/// into the spawned task (all fields 'static: Arcs, AppHandle/fn ptr).
pub(crate) struct ToolRunConfig {
    /// The advertised set — enabled built-ins minus `[tools].disabled`.
    pub specs: Vec<ToolSpec>,
    pub registry: Arc<ToolRegistry>,
    pub ctx: ToolContext,
    /// Shared with `AskService::pending_tools` — `ask_tool_respond`
    /// resolves through it; `ask_runs` reads the card metadata.
    pub pending: Arc<Mutex<HashMap<String, PendingApproval>>>,
    /// The run's generation — keys `pending` entries.
    pub run: u64,
    pub session_id: Option<i64>,
    /// Live config share — the grant check re-reads `[tools].allowed`/
    /// `disabled` per call (a Settings toggle mid-run applies) and
    /// `Always` writes the grant back.
    pub config: Arc<Mutex<Config>>,
    /// `config:changed` emit on an `Always` grant — `None` in tests
    /// (`AppHandle` has no test constructor; prod always `Some`, same
    /// contract as `ToolContext::app`).
    pub app: Option<AppHandle>,
    pub max_calls: usize,
}

/// The `pending` map key — call ids are unique within a run, so
/// `run:call_id` can't collide across concurrent sessions.
pub(crate) fn pending_key(run: u64, call_id: &str) -> String {
    format!("{run}:{call_id}")
}

fn err_result(call: &ToolCall, msg: String) -> ToolResult {
    ToolResult {
        call_id: call.id.clone(),
        name: call.name.clone(),
        content: msg,
        is_error: true,
        image_jpeg: None,
    }
}

/// Compact arg rendering for the approval card — pretty JSON bounded
/// to ~280 chars so a giant payload can't blow up the card or the
/// `ask_runs` resync it rides.
fn arg_summary(args: &Value) -> String {
    let pretty = serde_json::to_string_pretty(args).unwrap_or_else(|_| args.to_string());
    const CAP: usize = 280;
    if pretty.chars().count() <= CAP {
        pretty
    } else {
        let mut head: String = pretty.chars().take(CAP).collect();
        head.push('…');
        head
    }
}

/// Run one approved call. The registry bounds the output; every
/// failure (spawn panic, OS error, tool-side `Err`) becomes an
/// `is_error` result the model can read — never a run failure.
/// `pub(crate)`: the MCP bridge server shares the gate — a cli-origin
/// call's execution path is identical to the native loop's.
pub(crate) async fn execute_call(tc: &ToolRunConfig, call: &ToolCall) -> ToolResult {
    if tc
        .config
        .lock()
        .tools
        .disabled
        .iter()
        .any(|d| d == &call.name)
    {
        return err_result(call, format!("tool {:?} is disabled", call.name));
    }
    match tc
        .registry
        .execute(&call.name, call.arguments.clone(), &tc.ctx)
        .await
    {
        Ok(ToolOutput {
            content,
            image_jpeg,
        }) => ToolResult {
            call_id: call.id.clone(),
            name: call.name.clone(),
            content,
            is_error: false,
            image_jpeg,
        },
        Err(e) => err_result(call, format!("tool {:?} failed: {e}", call.name)),
    }
}

/// Per-call pipeline: known/enabled check → grant check → card →
/// decision → execute. NEVER fails the run — every failure mode is an
/// `is_error` ToolResult the model can read.
/// `pub(crate)`: the MCP bridge server shares the gate — a cli-origin
/// call resolves through the exact same card path, with the emitting
/// ask's run/session/emit/cancel transplanted from its session entry.
pub(crate) async fn resolve_call(
    tc: &ToolRunConfig,
    call: &ToolCall,
    emit: &(dyn Fn(&str, serde_json::Value) + Send + Sync),
    cancel: &CancellationToken,
) -> ToolResult {
    if !tc.registry.is_known(&call.name) {
        return err_result(
            call,
            format!("unknown tool {:?} — not available", call.name),
        );
    }
    // The config guard lives and dies inside this block — it must be
    // FULLY out of scope before the awaits below (rule 14: a
    // `parking_lot` guard is `!Send`, so even a conditional `drop()`
    // leaves the future non-`Send`).
    let granted = {
        let cfg = tc.config.lock();
        if cfg.tools.disabled.iter().any(|d| d == &call.name) {
            return err_result(call, format!("tool {:?} is disabled", call.name));
        }
        cfg.tools.allowed.iter().any(|a| a == &call.name)
    };
    if granted {
        return execute_call(tc, call).await;
    }
    let (tx, rx) = oneshot::channel::<ToolDecision>();
    let key = pending_key(tc.run, &call.id);
    let summary = arg_summary(&call.arguments);
    tc.pending.lock().insert(
        key.clone(),
        PendingApproval {
            session_id: tc.session_id,
            run: tc.run,
            call_id: call.id.clone(),
            tool: call.name.clone(),
            summary: summary.clone(),
            tx,
        },
    );
    emit(
        EV_ASK_TOOL,
        json!({
            "call_id": call.id,
            "tool": call.name,
            "summary": summary,
        }),
    );
    // The card's answer races the run's cancel — a stopped run must
    // not hang a tool call waiting on a click that can't come. A
    // dropped sender (the map entry outlived its run) denies too.
    let decision = tokio::select! {
        _ = cancel.cancelled() => ToolDecision::Deny,
        r = rx => r.unwrap_or(ToolDecision::Deny),
    };
    tc.pending.lock().remove(&key);
    match decision {
        ToolDecision::Deny => err_result(
            call,
            format!("The user declined to run the {:?} tool.", call.name),
        ),
        ToolDecision::AllowOnce => execute_call(tc, call).await,
        ToolDecision::Always => {
            // Persist the grant — a save failure downgrades to
            // this-run-only; the call still executes either way.
            let snapshot = {
                let mut cfg = tc.config.lock();
                if cfg.tools.disabled.iter().any(|d| d == &call.name) {
                    return err_result(call, format!("tool {:?} is disabled", call.name));
                }
                if !cfg.tools.allowed.iter().any(|a| a == &call.name) {
                    cfg.tools.allowed.push(call.name.clone());
                }
                match crate::config::save(&cfg) {
                    Ok(()) => Some(cfg.clone()),
                    Err(e) => {
                        log::warn!("ask/tools: grant save failed: {e}");
                        None
                    }
                }
            };
            if let Some(cfg) = snapshot {
                if let Some(app) = tc.app.as_ref() {
                    let _ = app.emit("config:changed", &cfg);
                }
            }
            execute_call(tc, call).await
        }
    }
}

/// `stream_candidate`'s tool-aware variant: stream → collect calls →
/// approve → execute → append → recall until the model answers in
/// text, the budget ends, or the stream fails/cancels. `msgs` is the
/// candidate's message vec — assistant/tool turns append in place.
/// Per-iteration usage folds into the FINAL reply's `usage` so
/// `send_chain` adds it exactly once. `pub(super)`: the only caller is
/// `stream_candidate` in the sibling `stream` module.
pub(super) async fn stream_with_tools(
    provider: &dyn Provider,
    msgs: &mut Vec<ChatMessage>,
    tc: &ToolRunConfig,
    emit: &(dyn Fn(&str, serde_json::Value) + Send + Sync),
    cancel: &CancellationToken,
    streaming: &mut bool,
) -> StreamOutcome {
    let mut calls_used = 0usize;
    let mut total_usage = TokenUsage::default();
    loop {
        // Budget spent → one final request with NO tools so the model
        // must answer in text.
        let advertised: &[ToolSpec] = if calls_used >= tc.max_calls {
            &[]
        } else {
            &tc.specs
        };
        let mut reply = match stream_once(provider, msgs, advertised, emit, cancel, streaming).await
        {
            StreamOutcome::Done(r) => r,
            StreamOutcome::Cancelled => return StreamOutcome::Cancelled,
            StreamOutcome::Failed(e) => return StreamOutcome::Failed(e),
        };
        if let Some(u) = reply.usage.take() {
            total_usage.add(&u);
        }
        if reply.tool_calls.is_empty() {
            reply.usage = (!total_usage.is_empty()).then_some(total_usage);
            return StreamOutcome::Done(reply);
        }
        if calls_used >= tc.max_calls {
            // The model called tools anyway (nothing was advertised —
            // a hallucination). Close the run honestly rather than
            // persisting an empty reply.
            if reply.full.trim().is_empty() {
                reply.full = "I hit the tool-call limit for this reply.".into();
            }
            reply.usage = (!total_usage.is_empty()).then_some(total_usage);
            return StreamOutcome::Done(reply);
        }
        // Persist the model's turn: preamble text first, then calls —
        // the part order every adapter's wire format expects.
        let mut content: Vec<ContentPart> = Vec::new();
        if !reply.full.is_empty() {
            content.push(ContentPart::Text(reply.full.clone()));
        }
        content.extend(reply.tool_calls.iter().cloned().map(ContentPart::ToolCall));
        msgs.push(ChatMessage {
            role: Role::Assistant,
            content,
        });

        // Sequential approval — one card at a time. Calls past the
        // budget get error results without a card.
        let mut results = Vec::with_capacity(reply.tool_calls.len());
        for call in &reply.tool_calls {
            if calls_used >= tc.max_calls {
                results.push(err_result(call, "tool-call budget exhausted".into()));
                continue;
            }
            results.push(resolve_call(tc, call, emit, cancel).await);
            calls_used += 1;
        }
        msgs.push(ChatMessage::tool_results(results));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pending_key_scopes_call_ids_to_their_run() {
        assert_eq!(pending_key(7, "c1"), "7:c1");
        // Same call id in two runs must not collide.
        assert_ne!(pending_key(7, "c1"), pending_key(8, "c1"));
    }

    #[test]
    fn arg_summary_is_pretty_and_bounded() {
        let small = arg_summary(&json!({"text": "hi"}));
        assert!(small.contains("\"text\""));
        assert!(small.contains('\n')); // pretty-printed, not compact

        let big = arg_summary(&json!({"blob": "x".repeat(2000)}));
        assert!(big.chars().count() <= 281); // CAP + the ellipsis
        assert!(big.ends_with('…'));
    }

    #[test]
    fn err_result_marks_the_call_and_carries_the_message() {
        let call = ToolCall {
            id: "c1".into(),
            name: "open_url".into(),
            arguments: json!({}),
        };
        let r = err_result(&call, "nope".into());
        assert_eq!(r.call_id, "c1");
        assert_eq!(r.name, "open_url");
        assert_eq!(r.content, "nope");
        assert!(r.is_error);
        assert!(r.image_jpeg.is_none());
    }
}
