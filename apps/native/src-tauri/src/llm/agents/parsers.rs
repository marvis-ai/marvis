//! CLI wire-protocol parsers — one stdout line → zero+ yields. Each
//! agent's NDJSON/JSONL/plain-text dialect is independent; only the
//! [`AgentParser`] trait and the spec→constructor factory are shared.

use std::collections::HashMap;

use serde_json::Value;

use super::{map_exit_error, AgentSpec, CLAUDE_SPEC};
use crate::llm::{LlmError, ParsedLine, TokenUsage};

/// A CLI event parser: one stdout line → zero+ yields. Stateful where a
/// protocol needs it (opencode's cumulative parts, claude's no-delta
/// result fallback). `Send` because the boxed parser lives across
/// `await`s in `stream_chat_inner`'s `Send` future.
pub(crate) trait AgentParser: Send {
    fn line(&mut self, line: &str) -> Result<Vec<ParsedLine>, LlmError>;
}

/// Spec → its parser constructor.
pub(crate) fn parser_for_spec(spec: &AgentSpec) -> Box<dyn AgentParser> {
    match spec.bin {
        "claude" => Box::new(ClaudeParser::default()),
        "codex" => Box::new(CodexParser),
        "opencode" => Box::new(OpencodeParser::default()),
        "gemini" => Box::new(GeminiParser::default()),
        "pi" => Box::new(PiParser::default()),
        _ => Box::new(DevinParser), // devin + test fakes: plain text
    }
}

/// Plain-text passthrough: `devin -p` writes the reply to stdout.
/// Each line re-emits with its newline so formatting survives.
pub(crate) struct DevinParser;

impl AgentParser for DevinParser {
    fn line(&mut self, line: &str) -> Result<Vec<ParsedLine>, LlmError> {
        Ok(vec![ParsedLine {
            token: Some(format!("{line}\n")),
            usage: None,
            tool: vec![],
        }])
    }
}

/// `claude -p --output-format stream-json --include-partial-messages`:
/// `stream_event` carries `content_block_delta` text deltas; the final
/// `result` line carries usage and the full text — emitted only when no
/// deltas streamed (older builds without partial messages).
#[derive(Default)]
pub(crate) struct ClaudeParser {
    emitted: bool,
}

impl AgentParser for ClaudeParser {
    fn line(&mut self, line: &str) -> Result<Vec<ParsedLine>, LlmError> {
        let Ok(v) = serde_json::from_str::<Value>(line) else {
            return Ok(vec![]); // noise lines are not protocol
        };
        match v["type"].as_str() {
            Some("stream_event") => {
                let text = v["event"]["delta"]["text"].as_str().unwrap_or_default();
                if text.is_empty() {
                    return Ok(vec![]);
                }
                self.emitted = true;
                Ok(vec![ParsedLine {
                    token: Some(text.to_string()),
                    usage: None,
                    tool: vec![],
                }])
            }
            Some("result") => {
                if v["is_error"].as_bool().unwrap_or(false) {
                    let msg = v["result"].as_str().unwrap_or("agent error").to_string();
                    return Err(map_exit_error(None, &msg, "", &CLAUDE_SPEC));
                }
                let usage = TokenUsage {
                    input: v["usage"]["input_tokens"].as_u64(),
                    output: v["usage"]["output_tokens"].as_u64(),
                };
                let mut out = Vec::new();
                if !self.emitted {
                    if let Some(t) = v["result"].as_str().filter(|s| !s.is_empty()) {
                        out.push(ParsedLine {
                            token: Some(t.to_string()),
                            usage: None,
                            tool: vec![],
                        });
                    }
                }
                if !usage.is_empty() {
                    out.push(ParsedLine::usage(usage));
                }
                Ok(out)
            }
            _ => Ok(vec![]),
        }
    }
}

/// `codex exec --json`: `item.completed` agent_message items carry the
/// reply text; `turn.completed` reports usage; `error`/`turn.failed`
/// abort.
pub(crate) struct CodexParser;

impl AgentParser for CodexParser {
    fn line(&mut self, line: &str) -> Result<Vec<ParsedLine>, LlmError> {
        let Ok(v) = serde_json::from_str::<Value>(line) else {
            return Ok(vec![]);
        };
        match v["type"].as_str() {
            Some("item.completed") if v["item"]["type"].as_str() == Some("agent_message") => {
                Ok(vec![ParsedLine {
                    token: v["item"]["text"].as_str().map(String::from),
                    usage: None,
                    tool: vec![],
                }])
            }
            Some("turn.completed") => Ok(vec![ParsedLine::usage(TokenUsage {
                input: v["usage"]["input_tokens"].as_u64(),
                output: v["usage"]["output_tokens"].as_u64(),
            })]),
            Some("error") | Some("turn.failed") => Err(LlmError::Cli(
                v["error"]["message"]
                    .as_str()
                    .or_else(|| v["message"].as_str())
                    .unwrap_or("codex turn failed")
                    .to_string(),
            )),
            _ => Ok(vec![]),
        }
    }
}

/// `opencode run --format json`: `text` events carry CUMULATIVE
/// `part.text` per `part.id` — the stream emits only the new suffix.
/// `error` events abort; tool/step events are ignored (text-only view).
#[derive(Default)]
pub(crate) struct OpencodeParser {
    parts: HashMap<String, String>,
}

impl AgentParser for OpencodeParser {
    fn line(&mut self, line: &str) -> Result<Vec<ParsedLine>, LlmError> {
        let Ok(v) = serde_json::from_str::<Value>(line) else {
            return Ok(vec![]);
        };
        match v["type"].as_str() {
            Some("text") => {
                let id = v["part"]["id"].as_str().unwrap_or_default().to_string();
                let text = v["part"]["text"].as_str().unwrap_or_default();
                let prev = self.parts.insert(id, text.to_string()).unwrap_or_default();
                let suffix = text.strip_prefix(&prev).unwrap_or(text);
                Ok(if suffix.is_empty() {
                    vec![]
                } else {
                    vec![ParsedLine {
                        token: Some(suffix.to_string()),
                        usage: None,
                        tool: vec![],
                    }]
                })
            }
            Some("error") => Err(LlmError::Cli(
                v["error"]["data"]["message"]
                    .as_str()
                    .or_else(|| v["error"]["name"].as_str())
                    .unwrap_or("opencode error")
                    .to_string(),
            )),
            _ => Ok(vec![]),
        }
    }
}

/// `gemini -p --output-format stream-json`: assistant `message` events
/// carry text — as `"delta":true` chunks in stream mode, or a single
/// non-delta message on builds that don't stream. A delta marks
/// `emitted` so a trailing full message can't double-send (the same
/// fallback `ClaudeParser` keeps for non-streaming builds). `error` /
/// `severity:"error"` events abort; the terminal `result` event carries
/// stats. Event names verified against the installed binary — adjust
/// here, never the caller.
#[derive(Default)]
pub(crate) struct GeminiParser {
    emitted: bool,
}

impl AgentParser for GeminiParser {
    fn line(&mut self, line: &str) -> Result<Vec<ParsedLine>, LlmError> {
        let Ok(v) = serde_json::from_str::<Value>(line) else {
            return Ok(vec![]);
        };
        // Protocol-level failures — surfaced here, before the message
        // arm, so they can't silently end the stream with an empty reply.
        if v["type"].as_str() == Some("error") || v["severity"].as_str() == Some("error") {
            return Err(LlmError::Cli(
                v["error"]["message"]
                    .as_str()
                    .or_else(|| v["message"].as_str())
                    .or_else(|| v["content"].as_str())
                    .unwrap_or("gemini error")
                    .to_string(),
            ));
        }
        match v["type"].as_str() {
            Some("message") if v["role"].as_str() == Some("assistant") => {
                if v["delta"].as_bool().unwrap_or(false) {
                    self.emitted = true;
                } else if self.emitted {
                    // The deltas already streamed this reply — a
                    // non-delta copy would double-emit it.
                    return Ok(vec![]);
                }
                Ok(vec![ParsedLine {
                    token: v["content"].as_str().map(String::from),
                    usage: None,
                    tool: vec![],
                }])
            }
            Some("result") => {
                if v["status"].as_str() == Some("error") {
                    return Err(LlmError::Cli(
                        v["error"]["message"]
                            .as_str()
                            .unwrap_or("gemini error")
                            .to_string(),
                    ));
                }
                Ok(vec![ParsedLine::usage(TokenUsage {
                    input: v["stats"]["input_tokens"].as_u64(),
                    output: v["stats"]["output_tokens"].as_u64(),
                })])
            }
            _ => Ok(vec![]),
        }
    }
}

/// `pi --print --mode json` (pi-mono): `message_update` wraps
/// `assistantMessageEvent` sub-events — `text_delta` streams the reply;
/// `message_end` carries the final assistant message (+ `usage`) and is
/// the text fallback when no deltas streamed (same `emitted` gate as
/// claude/gemini). `error` events abort the stream.
/// Verified against pi 1.6.1: stdin carries the prompt, the envelope is
/// session/agent_start/turn_start/message_*/turn_end/agent_end/
/// agent_settled, usage lands under `usage.input`/`usage.output`.
#[derive(Default)]
pub(crate) struct PiParser {
    emitted: bool,
}

impl AgentParser for PiParser {
    fn line(&mut self, line: &str) -> Result<Vec<ParsedLine>, LlmError> {
        let Ok(v) = serde_json::from_str::<Value>(line) else {
            return Ok(vec![]);
        };
        match v["type"].as_str() {
            Some("message_update") => {
                let ev = &v["assistantMessageEvent"];
                if ev["type"].as_str() != Some("text_delta") {
                    return Ok(vec![]);
                }
                let d = ev["delta"].as_str().unwrap_or_default();
                if d.is_empty() {
                    return Ok(vec![]);
                }
                self.emitted = true;
                Ok(vec![ParsedLine {
                    token: Some(d.to_string()),
                    usage: None,
                    tool: vec![],
                }])
            }
            Some("message_end") => {
                let msg = &v["message"];
                if msg["role"].as_str() != Some("assistant") {
                    return Ok(vec![]);
                }
                let usage = TokenUsage {
                    input: msg["usage"]["input"]
                        .as_u64()
                        .or_else(|| msg["usage"]["input_tokens"].as_u64()),
                    output: msg["usage"]["output"]
                        .as_u64()
                        .or_else(|| msg["usage"]["output_tokens"].as_u64()),
                };
                let mut out = Vec::new();
                if !self.emitted {
                    let text: String = msg["content"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter(|p| p["type"].as_str() == Some("text"))
                        .filter_map(|p| p["text"].as_str())
                        .collect();
                    if !text.is_empty() {
                        self.emitted = true;
                        out.push(ParsedLine {
                            token: Some(text),
                            usage: None,
                            tool: vec![],
                        });
                    }
                }
                if !usage.is_empty() {
                    out.push(ParsedLine::usage(usage));
                }
                Ok(out)
            }
            Some("error") => Err(LlmError::Cli(
                v["error"]["message"]
                    .as_str()
                    .or_else(|| v["message"].as_str())
                    .unwrap_or("pi error")
                    .to_string(),
            )),
            _ => Ok(vec![]),
        }
    }
}
