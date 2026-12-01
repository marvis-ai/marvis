//! OpenAI adapter — `POST /v1/responses` SSE streaming.

use std::future::Future;
use std::pin::Pin;

use base64::{engine::general_purpose::STANDARD as B64, Engine as _};
use serde_json::{json, Value};

use super::{
    check_status, stream_sse, ChatMessage, ContentPart, LlmError, ParsedLine, Provider, Role,
    StreamReply, TokenUsage, ToolCall, ToolSpec, ToolStreamEvent, CONNECT_TIMEOUT,
    VALIDATE_TIMEOUT,
};

const RESPONSES_URL: &str = "https://api.openai.com/v1/responses";
const MODELS_URL: &str = "https://api.openai.com/v1/models";

/// Largest `tool_calls[].index` accepted for delta events — see
/// [`bounded_call_index`]. Mirrors Anthropic's block bound: the agentic
/// loop caps a turn at ~8 tool calls, 16 leaves headroom for parallel
/// calls, and the accumulator's worst-case slot vector stays tiny.
const MAX_TOOL_CALL_INDEX: usize = 16;

/// Chat Completions wire body: `{model, stream, temperature, max_tokens,
/// messages, tools?}` with system kept as a message and images as
/// `data:` URLs. `tools` serializes as
/// `[{type:"function", function:{name,description,parameters}}]` — the
/// Chat Completions nesting, NOT the Responses body's flat shape — and
/// the key stays absent entirely when the caller advertises none.
///
/// Shared with `llm::compat` — an OpenAI-compatible endpoint speaks this
/// exact body, so the two adapters differ only in URL and auth rules.
/// The `messages` array comes from [`chat_messages`], which flat-maps
/// the tool-carrying roles.
pub(crate) fn chat_request_body(model: &str, msgs: &[ChatMessage], tools: &[ToolSpec]) -> Value {
    let mut body = json!({
        "model": model,
        "stream": true,
        // The terminal `choices: []` chunk then carries `usage` —
        // endpoints that ignore the option simply never send one.
        "stream_options": {"include_usage": true},
        "temperature": 0.7,
        "max_tokens": 2048,
        "messages": chat_messages(msgs),
    });
    if !tools.is_empty() {
        body["tools"] = json!(tools
            .iter()
            .map(|t| json!({
                "type": "function",
                "function": {
                    "name": t.name,
                    "description": t.description,
                    "parameters": t.parameters,
                },
            }))
            .collect::<Vec<_>>());
    }
    body
}

/// ChatMessages → the Chat Completions `messages` array. Most turns map
/// 1:1 to `{role, content:[parts…]}` via [`chat_message`]; the
/// tool-carrying roles flat-map instead:
///
/// - `Role::Assistant` with `ToolCall` parts → ONE
///   `{role:"assistant", content, tool_calls:[…]}` message. Each call
///   serializes `{id, type:"function", function:{name, arguments}}`
///   with `arguments` as a STRING-encoded JSON object — the API
///   re-parses it, an object would be rejected — and `content` is the
///   joined text parts or `null` for a calls-only turn (the key must
///   be present alongside `tool_calls`).
/// - `Role::Tool` → ONE `{role:"tool", tool_call_id, content}` message
///   per `ToolResult` (Chat Completions has no batch tool message and
///   no error flag — `is_error` rides in `content` like the Responses
///   body's `function_call_output`). Each image-bearing result spills
///   a `{role:"user"}` message pairing a `[tool <name> image follows]`
///   marker with an `image_url` `data:` part — tool messages are
///   text-only — but spills BUFFER until the run of consecutive
///   `Role::Tool` messages ends: Chat Completions requires every
///   `role:"tool"` response to immediately follow the assistant
///   `tool_calls` turn, so a `user` message inside the run splits the
///   tool block and strict endpoints reject the request.
fn chat_messages(msgs: &[ChatMessage]) -> Vec<Value> {
    let mut messages = Vec::new();
    // `role:"user"` spill/sibling messages produced inside a tool run —
    // flushed when the run ends (next non-Tool message or end of
    // input), still ahead of that message's own wire entries.
    let mut spills: Vec<Value> = Vec::new();
    for m in msgs {
        if m.role != Role::Tool {
            messages.append(&mut spills);
        }
        match m.role {
            Role::Assistant => {
                let calls: Vec<Value> = m
                    .content
                    .iter()
                    .filter_map(|p| match p {
                        ContentPart::ToolCall(c) => Some(json!({
                            "id": c.id,
                            "type": "function",
                            "function": {
                                "name": c.name,
                                "arguments": serde_json::to_string(&c.arguments)
                                    .unwrap_or_else(|_| "{}".into()),
                            },
                        })),
                        _ => None,
                    })
                    .collect();
                if calls.is_empty() {
                    messages.push(chat_message(m));
                    continue;
                }
                // Calls turn: `content` degrades to a plain string (or
                // null) — the parts array can't coexist with
                // `tool_calls`, and non-text parts have no wire shape
                // here (the loop emits only Text+ToolCall in assistant
                // position; a stray ImageJpeg drops rather than
                // inventing a second message).
                let text: String = m
                    .content
                    .iter()
                    .filter_map(|p| match p {
                        ContentPart::Text(t) => Some(t.as_str()),
                        _ => None,
                    })
                    .collect();
                let content = if text.is_empty() {
                    Value::Null
                } else {
                    Value::String(text)
                };
                messages.push(json!({
                    "role": "assistant",
                    "content": content,
                    "tool_calls": calls,
                }));
            }
            Role::Tool => {
                for p in &m.content {
                    if let ContentPart::ToolResult(r) = p {
                        messages.push(json!({
                            "role": "tool",
                            "tool_call_id": r.call_id,
                            "content": r.content,
                        }));
                        if let Some(jpeg) = &r.image_jpeg {
                            spills.push(json!({
                                "role": "user",
                                "content": [
                                    {"type": "text",
                                     "text": format!("[tool {} image follows]", r.name)},
                                    {"type": "image_url",
                                     "image_url": {"url": format!(
                                         "data:image/jpeg;base64,{}",
                                         B64.encode(jpeg)
                                     )}},
                                ],
                            }));
                        }
                    }
                }
                // Sibling non-ToolResult parts (defensive — the loop
                // never emits them in tool position) ride ONE user
                // message buffered with the spills — a `role:"user"`
                // here would split the tool run just the same.
                let siblings: Vec<Value> = m
                    .content
                    .iter()
                    .filter_map(|p| match p {
                        ContentPart::Text(t) => {
                            Some(json!({"type": "text", "text": t}))
                        }
                        ContentPart::ImageJpeg(b) => Some(json!({
                            "type": "image_url",
                            "image_url": {"url": format!(
                                "data:image/jpeg;base64,{}",
                                B64.encode(b)
                            )},
                        })),
                        _ => None,
                    })
                    .collect();
                if !siblings.is_empty() {
                    spills.push(json!({"role": "user", "content": siblings}));
                }
            }
            _ => messages.push(chat_message(m)),
        }
    }
    messages.append(&mut spills);
    messages
}

/// The pre-tools 1:1 shape — `{role, content:[parts…]}` with `text` and
/// `image_url` parts. Reached for System/User turns and for Assistant
/// turns carrying no tool calls; stray tool parts in those positions
/// degrade to an empty text part (unreachable in practice — the
/// tool-carrying roles flat-map in [`chat_messages`] first).
fn chat_message(m: &ChatMessage) -> Value {
    let content: Vec<Value> = m
        .content
        .iter()
        .map(|p| match p {
            ContentPart::Text(t) => json!({"type": "text", "text": t}),
            ContentPart::ImageJpeg(bytes) => json!({
                "type": "image_url",
                "image_url": {
                    "url": format!("data:image/jpeg;base64,{}", B64.encode(bytes))
                },
            }),
            ContentPart::ToolCall(_) | ContentPart::ToolResult(_) => {
                json!({"type": "text", "text": ""})
            }
        })
        .collect();
    json!({"role": m.role.as_str(), "content": content})
}

/// Responses wire body: `{model, stream, temperature, max_output_tokens,
/// input}` plus `tools` when the caller advertises any. One ChatMessage
/// can yield several `input` items — assistant tool calls become top-level
/// `function_call` items and tool results `function_call_output` items
/// (the Responses contract keeps them out of `message` items), while
/// plain turns keep the single `message` shape via
/// [`responses_message_item`]. `function_call_output.output` is
/// text-only, so an image-bearing result (screen_capture) spills its JPEG
/// into a sibling user `message` item as `input_image` parts — buffered
/// until the run of consecutive `Role::Tool` messages ends so the
/// `function_call_output` items of the whole run stay contiguous (the
/// same ordering rule [`chat_messages`] applies to `role:"tool"`
/// messages; strict Responses-compatible proxies enforce it after
/// translating to chat completions).
///
/// Shared with `llm::compat` — a compatible endpoint in Responses mode
/// speaks this exact body.
pub(crate) fn responses_request_body(
    model: &str,
    msgs: &[ChatMessage],
    tools: &[ToolSpec],
) -> Value {
    let mut input: Vec<Value> = Vec::new();
    // Spill user `message` items produced inside a tool run — flushed
    // when the run ends (next non-Tool message or end of input), still
    // ahead of that message's own items.
    let mut spills: Vec<Value> = Vec::new();
    for m in msgs {
        if m.role != Role::Tool {
            input.append(&mut spills);
        }
        match m.role {
            Role::Assistant => {
                // Text parts → one assistant message item; each ToolCall
                // part → its own function_call item (Responses contract).
                let text: String = m
                    .content
                    .iter()
                    .filter_map(|p| match p {
                        ContentPart::Text(t) => Some(t.as_str()),
                        _ => None,
                    })
                    .collect();
                if !text.is_empty() {
                    input.push(json!({"type":"message","role":"assistant","content":text}));
                }
                for p in &m.content {
                    if let ContentPart::ToolCall(c) = p {
                        input.push(json!({
                            "type": "function_call",
                            "call_id": c.id,
                            "name": c.name,
                            "arguments": serde_json::to_string(&c.arguments)
                                .unwrap_or_else(|_| "{}".into()),
                        }));
                    }
                }
            }
            Role::Tool => {
                for p in &m.content {
                    if let ContentPart::ToolResult(r) = p {
                        input.push(json!({
                            "type": "function_call_output",
                            "call_id": r.call_id,
                            // function_call_output.output is text-only —
                            // an image_jpeg result spills into the user
                            // message pushed below.
                            "output": r.content,
                        }));
                    }
                }
                // Spill: image-bearing results (screen_capture) can't
                // ride function_call_output — emit ONE user message
                // item carrying input_text markers + input_image parts
                // for each spilled jpeg. It buffers with the run's
                // other spills so no user item splits the outputs.
                let mut spill_parts: Vec<Value> = Vec::new();
                for p in &m.content {
                    if let ContentPart::ToolResult(r) = p {
                        if r.image_jpeg.is_some() {
                            spill_parts.push(json!({
                                "type": "input_text",
                                "text": format!("[tool {:?} image follows]", r.name),
                            }));
                        }
                    }
                }
                for p in &m.content {
                    if let ContentPart::ToolResult(r) = p {
                        if let Some(jpeg) = &r.image_jpeg {
                            spill_parts.push(json!({
                                "type": "input_image",
                                "image_url": format!("data:image/jpeg;base64,{}", B64.encode(jpeg)),
                            }));
                        }
                    }
                }
                // Sibling non-ToolResult parts (defensive — the loop
                // never emits them today).
                for p in &m.content {
                    match p {
                        ContentPart::Text(t) => spill_parts.push(json!({"type":"input_text","text":t})),
                        ContentPart::ImageJpeg(b) => spill_parts.push(json!({
                            "type": "input_image",
                            "image_url": format!("data:image/jpeg;base64,{}", B64.encode(b)),
                        })),
                        _ => {}
                    }
                }
                if !spill_parts.is_empty() {
                    spills.push(json!({"type":"message","role":"user","content":spill_parts}));
                }
            }
            _ => input.push(responses_message_item(m.role.as_str(), &m.content)),
        }
    }
    input.append(&mut spills);
    let mut body = json!({
        "model": model, "stream": true, "temperature": 0.7,
        "max_output_tokens": 2048, "input": input,
    });
    if !tools.is_empty() {
        body["tools"] = json!(tools
            .iter()
            .map(|t| json!({
                "type": "function", "name": t.name,
                "description": t.description, "parameters": t.parameters,
            }))
            .collect::<Vec<_>>());
    }
    body
}

/// One `message` input item — text-only joins into a plain string;
/// image-bearing becomes `input_text`/`input_image` parts (unchanged
/// from the pre-tools inline map).
fn responses_message_item(role: &str, parts: &[ContentPart]) -> Value {
    let has_images = parts
        .iter()
        .any(|p| matches!(p, ContentPart::ImageJpeg(_)));
    let content = if has_images {
        json!(parts
            .iter()
            .map(|p| match p {
                ContentPart::Text(t) => json!({"type":"input_text","text":t}),
                ContentPart::ImageJpeg(bytes) => json!({
                    "type":"input_image",
                    "image_url": format!("data:image/jpeg;base64,{}", B64.encode(bytes))
                }),
                // Unreachable until tool parts exist in user/assistant
                // positions — Tasks 2-6 own real serialization.
                _ => json!({"type":"input_text","text":""}),
            })
            .collect::<Vec<_>>())
    } else {
        json!(parts
            .iter()
            .filter_map(|p| match p {
                ContentPart::Text(t) => Some(t.as_str()),
                _ => None,
            })
            .collect::<String>())
    };
    json!({"type":"message","role":role,"content":content})
}

/// One Chat Completions SSE line → a token, a usage report, and/or
/// tool-call delta events (`include_usage` sends a terminal
/// `choices: []` chunk carrying `usage`). Kept for compatible endpoints
/// that only implement the legacy wire format.
pub(crate) fn parse_chat_event(line: &str) -> Result<ParsedLine, LlmError> {
    let Some(data) = line.strip_prefix("data:") else {
        return Ok(ParsedLine::NONE);
    };
    let data = data.trim_start();
    if data.is_empty() || data == "[DONE]" {
        return Ok(ParsedLine::NONE);
    }
    let v: Value = serde_json::from_str(data).map_err(|e| super::malformed_stream("openai", e))?;
    // `error` must be a real object — compatible endpoints that pad
    // every chunk with `"error": null` would otherwise abort the stream
    // (same guard parse_responses_event applies).
    if let Some(err) = v.get("error").filter(|e| !e.is_null()) {
        return Err(super::stream_error(err));
    }
    Ok(ParsedLine {
        token: v["choices"][0]["delta"]["content"]
            .as_str()
            .filter(|s| !s.is_empty())
            .map(String::from),
        usage: v.get("usage").map(|u| TokenUsage {
            input: u["prompt_tokens"].as_u64(),
            output: u["completion_tokens"].as_u64(),
        }),
        tool: chat_tool_deltas(&v),
    })
}

/// `choices[0].delta.tool_calls[]` → index-keyed events, one group per
/// wire entry (a chunk can carry several parallel calls — the
/// Vec-shaped [`ParsedLine::tool`] holds them all). An entry carrying
/// `id` or `function.name` opens its slot (`Start` — the first delta of
/// a call); a string `function.arguments` fragment appends
/// (`ArgsDelta` — subsequent deltas; a first delta may carry both, so
/// `Start` is emitted before its fragment and nothing is lost).
/// `finish_reason:"tool_calls"` needs no explicit `Stop`: the shared
/// accumulator flushes open slots at stream end. Entries whose `index`
/// is missing, non-integer, or past [`MAX_TOOL_CALL_INDEX`] are
/// dropped — see [`bounded_call_index`]. Non-string `arguments` (some
/// compatible endpoints send the whole object at once) are ignored;
/// the accumulator degrades malformed fragments to `{}` regardless.
fn chat_tool_deltas(v: &Value) -> Vec<ToolStreamEvent> {
    let mut events = Vec::new();
    let Some(calls) = v["choices"][0]["delta"]["tool_calls"].as_array() else {
        return events;
    };
    for c in calls {
        let Some(index) = bounded_call_index(c) else {
            continue;
        };
        let id = c["id"].as_str().unwrap_or_default();
        let name = c["function"]["name"].as_str().unwrap_or_default();
        if !id.is_empty() || !name.is_empty() {
            events.push(ToolStreamEvent::Start {
                index,
                id: id.to_string(),
                name: name.to_string(),
            });
        }
        if let Some(args) = c["function"]["arguments"].as_str() {
            events.push(ToolStreamEvent::ArgsDelta {
                index,
                json: args.to_string(),
            });
        }
    }
    events
}

/// The tool_call entry's `index` when it names a usable accumulator
/// slot — `None` (skip the entry) when `index` is missing, non-integer,
/// or past [`MAX_TOOL_CALL_INDEX`]. Same wire-trust rule as Anthropic's
/// `bounded_block_index`: `ToolAccumulator::push` resizes its slot
/// vector to `index + 1` on `Start`, so an unclamped
/// `index: 4_000_000_000` from a hostile or buggy compatible endpoint
/// would force a giant allocation for slots the stream never fills.
fn bounded_call_index(entry: &Value) -> Option<usize> {
    let index = usize::try_from(entry["index"].as_u64()?).ok()?;
    (index <= MAX_TOOL_CALL_INDEX).then_some(index)
}

/// Map a Responses error object, treating the string code `invalid_image`
/// as the same image-input rejection the HTTP error mapper already detects
/// from provider message text (Responses codes are strings, so the shared
/// numeric-status mapper cannot classify this one by itself).
fn responses_stream_error(err: &Value) -> LlmError {
    if err.get("code").and_then(Value::as_str) == Some("invalid_image") {
        return LlmError::MultimodalUnsupported;
    }
    super::stream_error(err)
}

/// One Responses SSE line → a token and/or a usage report. Terminal usage
/// rides on `response.completed`/`response.incomplete`; non-token events,
/// `[DONE]`, keepalives, and non-`data:` lines yield [`ParsedLine::NONE`].
pub(crate) fn parse_responses_event(line: &str) -> Result<ParsedLine, LlmError> {
    let Some(data) = line.strip_prefix("data:") else {
        return Ok(ParsedLine::NONE);
    };
    let data = data.trim_start();
    if data.is_empty() || data == "[DONE]" {
        return Ok(ParsedLine::NONE);
    }
    let v: Value = serde_json::from_str(data).map_err(|e| super::malformed_stream("openai", e))?;

    if v["type"].as_str() == Some("error") {
        let err = v.get("error").filter(|e| e.is_object()).unwrap_or(&v);
        return Err(responses_stream_error(err));
    }
    if v["type"].as_str() == Some("response.failed") {
        let err = &v["response"]["error"];
        return Err(if err.is_null() {
            super::map_http_error(0, "response failed")
        } else {
            responses_stream_error(err)
        });
    }
    if let Some(err) = v.get("error").filter(|e| !e.is_null()) {
        return Err(responses_stream_error(err));
    }

    // A finished `function_call` output item carries the WHOLE call —
    // id, name, and the arguments JSON string — so it maps to a single
    // `Complete` event (no index-keyed Start/Delta/Stop dance; the
    // accumulator appends it directly). Argument deltas streamed via
    // `response.function_call_arguments.delta` are ignored: the done
    // item is authoritative. Other item kinds (message, reasoning, …)
    // complete routinely and yield nothing — text already streamed via
    // the delta events, usage rides on `response.completed`.
    if v["type"].as_str() == Some("response.output_item.done") {
        let item = &v["item"];
        if item["type"].as_str() == Some("function_call") {
            let arguments = item["arguments"]
                .as_str()
                .and_then(|s| serde_json::from_str(s).ok())
                .unwrap_or_else(|| serde_json::json!({}));
            return Ok(ParsedLine {
                token: None,
                usage: None,
                tool: vec![ToolStreamEvent::Complete(ToolCall {
                    id: item["call_id"].as_str().unwrap_or("").to_string(),
                    name: item["name"].as_str().unwrap_or("").to_string(),
                    arguments,
                })],
            });
        }
        return Ok(ParsedLine::NONE);
    }

    let usage = v["response"]
        .get("usage")
        .filter(|u| !u.is_null())
        .map(|u| TokenUsage {
            input: u["input_tokens"].as_u64(),
            output: u["output_tokens"].as_u64(),
        });
    let is_text_delta = matches!(
        v["type"].as_str(),
        Some("response.output_text.delta") | Some("response.content_part.delta")
    );
    let token = is_text_delta
        .then(|| v["delta"].as_str())
        .flatten()
        .filter(|s| !s.is_empty())
        .map(String::from);
    Ok(ParsedLine {
        token,
        usage,
        tool: vec![],
    })
}

/// `api_key` is `None` when the keystore has no entry for this provider;
/// `client` carries only a connect timeout — streamed bodies run unbounded.
pub struct OpenAiProvider {
    api_key: Option<String>,
    model: String,
    client: reqwest::Client,
}

impl OpenAiProvider {
    pub fn new(api_key: Option<String>, model: String) -> Self {
        Self {
            api_key,
            model,
            client: reqwest::Client::builder()
                .connect_timeout(CONNECT_TIMEOUT)
                .build()
                .expect("reqwest client builder failed"),
        }
    }

    /// One Responses SSE line → a token and/or a usage report. `data:`
    /// payloads carrying an error (and malformed `data:` JSON) abort via
    /// `Err`; `[DONE]`, keepalives and non-`data:` lines are
    /// `ParsedLine::NONE`. `pub(crate)` so the shared stream tests can
    /// drive it.
    pub(crate) fn parse_event(line: &str) -> Result<ParsedLine, LlmError> {
        parse_responses_event(line)
    }

    /// Test seam per the task brief — same decode as [`Self::parse_event`]
    /// but errors collapse to `None`.
    #[allow(dead_code)] // test-only seam
    pub fn parse_stream_line(line: &str) -> Option<String> {
        Self::parse_event(line).ok().and_then(|p| p.token)
    }

    fn request_body(&self, msgs: &[ChatMessage], tools: &[ToolSpec]) -> Value {
        responses_request_body(&self.model, msgs, tools)
    }

    async fn stream_chat_inner(
        &self,
        msgs: &[ChatMessage],
        tools: &[ToolSpec],
        on_token: &mut (dyn FnMut(&str) + Send),
    ) -> Result<StreamReply, LlmError> {
        let key = self.api_key.as_deref().ok_or(LlmError::Auth)?;
        let req = self
            .client
            .post(RESPONSES_URL)
            .bearer_auth(key)
            .json(&self.request_body(msgs, tools));
        stream_sse(req, Self::parse_event, on_token).await
    }

    async fn validate_inner(&self) -> Result<(), LlmError> {
        let key = self.api_key.as_deref().ok_or(LlmError::Auth)?;
        let req = self
            .client
            .get(MODELS_URL)
            .bearer_auth(key)
            .timeout(VALIDATE_TIMEOUT);
        check_status(req.send().await?).await?;
        Ok(())
    }
}

impl std::fmt::Debug for OpenAiProvider {
    /// `api_key` is redacted — secrets never reach logs (same rule as
    /// `keystore::Keyring`).
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OpenAiProvider")
            .field("api_key", &self.api_key.as_ref().map(|_| "…"))
            .field("model", &self.model)
            .field("client", &self.client)
            .finish()
    }
}

impl Provider for OpenAiProvider {
    fn stream_chat<'a>(
        &'a self,
        msgs: &'a [ChatMessage],
        tools: &'a [ToolSpec],
        on_token: &'a mut (dyn FnMut(&str) + Send),
    ) -> Pin<Box<dyn Future<Output = Result<StreamReply, LlmError>> + Send + 'a>> {
        Box::pin(async move { self.stream_chat_inner(msgs, tools, on_token).await })
    }

    fn validate<'a>(&'a self) -> Pin<Box<dyn Future<Output = Result<(), LlmError>> + Send + 'a>> {
        Box::pin(async move { self.validate_inner().await })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::llm::{Role, ToolResult};

    #[test]
    fn openai_parses_usage_chunk() {
        let parsed = OpenAiProvider::parse_event(
            r#"data: {"type":"response.completed","response":{"usage":{"input_tokens":12,"output_tokens":7}}}"#,
        )
        .unwrap();
        assert_eq!(parsed.token, None);
        assert_eq!(parsed.usage.unwrap().input, Some(12));
        assert_eq!(parsed.usage.unwrap().output, Some(7));

        let parsed = OpenAiProvider::parse_event(
            r#"data: {"type":"response.output_text.delta","delta":"Hi"}"#,
        )
        .unwrap();
        assert_eq!(parsed.token.as_deref(), Some("Hi"));
        assert!(parsed.usage.is_none());
    }

    #[test]
    fn openai_parses_delta() {
        assert_eq!(
            OpenAiProvider::parse_stream_line(
                r#"data: {"type":"response.output_text.delta","delta":"Hel"}"#
            ),
            Some("Hel".into())
        );
        assert_eq!(OpenAiProvider::parse_stream_line("data: [DONE]"), None);
    }

    #[test]
    fn openai_parses_documented_alternative_content_part_delta() {
        // OpenRouter documents this as the alternative dialect of
        // `response.output_text.delta` — either/or, not duplicate events.
        let parsed = OpenAiProvider::parse_event(
            r#"data: {"type":"response.content_part.delta","delta":"Hel"}"#,
        )
        .unwrap();
        assert_eq!(parsed.token.as_deref(), Some("Hel"));
        assert!(parsed.usage.is_none());
    }

    #[test]
    fn openai_skips_non_token_events() {
        assert_eq!(
            OpenAiProvider::parse_stream_line(
                r#"data: {"type":"response.created","response":{"usage":null}}"#
            ),
            None
        );
        assert_eq!(OpenAiProvider::parse_stream_line(": keepalive"), None);
        assert_eq!(
            OpenAiProvider::parse_stream_line("event: response.created"),
            None
        );
    }

    #[test]
    fn openai_error_event_aborts_via_parse_event() {
        let err = OpenAiProvider::parse_event(
            r#"data: {"type":"error","message":"boom","code":"server_error"}"#,
        )
        .unwrap_err();
        assert!(matches!(err, LlmError::Http { status: 0, .. }), "{err:?}");

        let err = OpenAiProvider::parse_event(
            r#"data: {"type":"response.failed","response":{"error":{"message":"image input unsupported","code":"invalid_image"}}}"#,
        )
        .unwrap_err();
        assert!(matches!(err, LlmError::MultimodalUnsupported), "{err:?}");
    }

    #[test]
    fn openai_nested_error_event_preserves_message_and_code() {
        let err = OpenAiProvider::parse_event(
            r#"data: {"type":"error","error":{"message":"upstream boom","code":503}}"#,
        )
        .unwrap_err();
        match err {
            LlmError::Http { status, message } => {
                assert_eq!(status, 503);
                assert_eq!(message, "upstream boom");
            }
            other => panic!("expected nested error details, got {other:?}"),
        }
    }

    #[test]
    fn openai_error_event_recognizes_responses_multimodal_rejections() {
        for message in [
            "No endpoints found that support image input",
            "input_image is not supported for this model",
        ] {
            let line =
                format!(r#"data: {{"type":"error","message":"{message}","code":"server_error"}}"#);
            let err = OpenAiProvider::parse_event(&line).unwrap_err();
            assert!(
                matches!(err, LlmError::MultimodalUnsupported),
                "{message:?}: {err:?}"
            );
        }
    }

    #[test]
    fn openai_malformed_data_json_aborts_via_parse_event() {
        assert!(OpenAiProvider::parse_event("data: {not json").is_err());
    }

    #[test]
    fn openai_body_uses_responses_input() {
        let p = OpenAiProvider::new(None, "gpt-4o".into());
        let body = p.request_body(
            &[
                ChatMessage::text(Role::System, "be brief"),
                ChatMessage::text(Role::User, "hi"),
                ChatMessage::text(Role::Assistant, "hello"),
            ],
            &[],
        );
        assert_eq!(body["model"], "gpt-4o");
        assert_eq!(body["stream"], true);
        assert_eq!(body["max_output_tokens"], 2048);
        assert!(body.get("max_tokens").is_none());
        assert!(body.get("messages").is_none());
        assert!(body.get("store").is_none());
        assert!(body.get("previous_response_id").is_none());
        assert!(body.get("tools").is_none());
        assert_eq!(body["input"][0]["role"], "system");
        assert_eq!(body["input"][0]["content"], "be brief");
        assert_eq!(body["input"][2]["role"], "assistant");
        assert_eq!(body["input"][2]["content"], "hello");
    }

    #[test]
    fn openai_body_encodes_images_as_responses_input_parts() {
        let p = OpenAiProvider::new(None, "gpt-4o".into());
        let body = p.request_body(&[ChatMessage::user_with_image("see", vec![1, 2, 3])], &[]);
        assert_eq!(body["input"][0]["content"][0]["type"], "input_text");
        assert_eq!(body["input"][0]["content"][1]["type"], "input_image");
        assert_eq!(
            body["input"][0]["content"][1]["image_url"],
            "data:image/jpeg;base64,AQID"
        );
    }

    fn tool_spec() -> ToolSpec {
        ToolSpec {
            name: "clipboard_write".into(),
            description: "Write text".into(),
            parameters: json!({"type":"object","properties":{"text":{"type":"string"}}}),
        }
    }

    #[test]
    fn responses_body_includes_function_tools() {
        let p = OpenAiProvider::new(None, "gpt-4o".into());
        let body = p.request_body(&[ChatMessage::text(Role::User, "hi")], &[tool_spec()]);
        let tools = body["tools"].as_array().unwrap();
        assert_eq!(tools.len(), 1);
        assert_eq!(tools[0]["type"], "function");
        assert_eq!(tools[0]["name"], "clipboard_write");
        assert_eq!(tools[0]["description"], "Write text");
        assert_eq!(tools[0]["parameters"]["type"], "object");
        // The empty-tools case keeps the key absent entirely — covered by
        // openai_body_uses_responses_input's `tools` assertion.
    }

    #[test]
    fn responses_body_serializes_tool_turns() {
        let msgs = vec![
            ChatMessage::text(Role::User, "copy this"),
            ChatMessage {
                role: Role::Assistant,
                content: vec![
                    ContentPart::Text("On it.".into()),
                    ContentPart::ToolCall(ToolCall {
                        id: "c1".into(),
                        name: "clipboard_write".into(),
                        arguments: json!({"text": "x"}),
                    }),
                ],
            },
            ChatMessage::tool_results(vec![ToolResult {
                call_id: "c1".into(),
                name: "clipboard_write".into(),
                content: "ok".into(),
                is_error: false,
                image_jpeg: None,
            }]),
        ];
        let body = responses_request_body("m", &msgs, &[]);
        let input = body["input"].as_array().unwrap();
        // Assistant preamble stays a message item; the call is its own
        // function_call item with STRING-encoded arguments (Responses
        // contract — arguments is a JSON string, not an object).
        assert!(input.iter().any(|i| i["type"] == "message"
            && i["role"] == "assistant"
            && i["content"] == "On it."));
        let call = input
            .iter()
            .find(|i| i["type"] == "function_call" && i["call_id"] == "c1")
            .expect("function_call item for c1");
        let args: Value = serde_json::from_str(call["arguments"].as_str().unwrap()).unwrap();
        assert_eq!(args["text"], "x");
        assert!(input
            .iter()
            .any(|i| i["type"] == "function_call_output" && i["output"] == "ok"));
    }

    #[test]
    fn responses_body_spills_tool_result_images() {
        // screen_capture result → function_call_output (text) + user
        // message item carrying input_image
        let msgs = vec![ChatMessage::tool_results(vec![ToolResult {
            call_id: "c2".into(),
            name: "screen_capture".into(),
            content: "shot".into(),
            is_error: false,
            image_jpeg: Some(vec![1, 2, 3]),
        }])];
        let body = responses_request_body("m", &msgs, &[]);
        let input = body["input"].as_array().unwrap();
        assert!(input.iter().any(|i| i["type"] == "function_call_output"));
        assert!(input.iter().any(|i| i["type"] == "message"
            && i["role"] == "user"
            && i["content"]
                .as_array()
                .unwrap()
                .iter()
                .any(|p| p["type"] == "input_image")));
    }

    #[test]
    fn responses_body_buffers_spills_past_the_tool_output_run() {
        // Two consecutive tool rounds: the first round's image spill
        // must not split the second round's function_call_output items
        // — the outputs of the whole run stay contiguous, then the
        // spill user message, then the next turn (same ordering rule
        // chat_messages applies to role:"tool" messages).
        let msgs = vec![
            ChatMessage::tool_results(vec![ToolResult {
                call_id: "c1".into(),
                name: "screen_capture".into(),
                content: "shot".into(),
                is_error: false,
                image_jpeg: Some(vec![1, 2, 3]),
            }]),
            ChatMessage::tool_results(vec![ToolResult {
                call_id: "c2".into(),
                name: "clipboard_write".into(),
                content: "ok".into(),
                is_error: false,
                image_jpeg: None,
            }]),
            ChatMessage::text(Role::User, "next"),
        ];
        let body = responses_request_body("m", &msgs, &[]);
        let input = body["input"].as_array().unwrap();
        assert_eq!(input.len(), 4);
        assert_eq!(input[0]["type"], "function_call_output");
        assert_eq!(input[0]["call_id"], "c1");
        assert_eq!(input[1]["type"], "function_call_output");
        assert_eq!(input[1]["call_id"], "c2");
        // The spill user message lands after BOTH outputs, ahead of
        // the follow-up user turn.
        assert_eq!(input[2]["type"], "message");
        assert_eq!(input[2]["role"], "user");
        assert!(input[2]["content"]
            .as_array()
            .unwrap()
            .iter()
            .any(|p| p["type"] == "input_image"));
        assert_eq!(input[3]["type"], "message");
        assert_eq!(input[3]["content"], "next");
    }

    #[test]
    fn responses_parse_emits_complete_tool_call() {
        let parsed = OpenAiProvider::parse_event(
            r#"data: {"type":"response.output_item.done","item":{"type":"function_call","call_id":"c1","name":"clipboard_write","arguments":"{\"text\":\"hi\"}"}}"#,
        )
        .unwrap();
        assert!(parsed.token.is_none());
        assert!(parsed.usage.is_none());
        assert_eq!(parsed.tool.len(), 1);
        match &parsed.tool[0] {
            ToolStreamEvent::Complete(call) => {
                assert_eq!(call.id, "c1");
                assert_eq!(call.name, "clipboard_write");
                assert_eq!(call.arguments["text"], "hi");
            }
            other => panic!("expected ToolStreamEvent::Complete, got {other:?}"),
        }

        // Other item kinds complete routinely — no tool event, and the
        // early return must not swallow anything either.
        let parsed = OpenAiProvider::parse_event(
            r#"data: {"type":"response.output_item.done","item":{"type":"message","role":"assistant"}}"#,
        )
        .unwrap();
        assert!(parsed.token.is_none());
        assert!(parsed.tool.is_empty());
    }

    #[test]
    fn chat_body_advertises_tools_openai_style() {
        // Empty tools → the key stays absent entirely (same rule as the
        // Responses body).
        let body = chat_request_body("m", &[ChatMessage::text(Role::User, "hi")], &[]);
        assert!(body.get("tools").is_none());

        let body = chat_request_body("m", &[ChatMessage::text(Role::User, "hi")], &[tool_spec()]);
        let tools = body["tools"].as_array().unwrap();
        assert_eq!(tools.len(), 1);
        assert_eq!(tools[0]["type"], "function");
        // Chat Completions nests the spec under `function` — NOT the
        // Responses body's flat {type,name,description,parameters}.
        assert_eq!(tools[0]["function"]["name"], "clipboard_write");
        assert_eq!(tools[0]["function"]["description"], "Write text");
        assert_eq!(tools[0]["function"]["parameters"]["type"], "object");
        assert!(tools[0].get("name").is_none());
    }

    #[test]
    fn chat_body_serializes_tool_turns() {
        let msgs = vec![
            ChatMessage::text(Role::User, "copy this"),
            ChatMessage {
                role: Role::Assistant,
                content: vec![
                    ContentPart::Text("On it.".into()),
                    ContentPart::ToolCall(ToolCall {
                        id: "c1".into(),
                        name: "clipboard_write".into(),
                        arguments: json!({"text": "x"}),
                    }),
                ],
            },
            // A calls-only assistant turn — no Text part at all.
            ChatMessage {
                role: Role::Assistant,
                content: vec![ContentPart::ToolCall(ToolCall {
                    id: "c2".into(),
                    name: "screen_capture".into(),
                    arguments: json!({}),
                })],
            },
            ChatMessage::tool_results(vec![ToolResult {
                call_id: "c1".into(),
                name: "clipboard_write".into(),
                content: "ok".into(),
                is_error: false,
                image_jpeg: None,
            }]),
        ];
        let body = chat_request_body("m", &msgs, &[]);
        let messages = body["messages"].as_array().unwrap();
        assert_eq!(messages.len(), 4);
        // Assistant preamble + call → ONE message: joined text content
        // and tool_calls with STRING-encoded arguments (the API
        // re-parses them — an object would be rejected).
        assert_eq!(messages[1]["role"], "assistant");
        assert_eq!(messages[1]["content"], "On it.");
        let calls = messages[1]["tool_calls"].as_array().unwrap();
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0]["id"], "c1");
        assert_eq!(calls[0]["type"], "function");
        assert_eq!(calls[0]["function"]["name"], "clipboard_write");
        let args: Value =
            serde_json::from_str(calls[0]["function"]["arguments"].as_str().unwrap()).unwrap();
        assert_eq!(args["text"], "x");
        // Calls-only turn → content is null, not "" or a parts array.
        assert!(messages[2]["content"].is_null());
        assert_eq!(messages[2]["tool_calls"][0]["id"], "c2");
        // Role::Tool flat-maps to one role:"tool" message per result,
        // correlated by tool_call_id.
        assert_eq!(messages[3]["role"], "tool");
        assert_eq!(messages[3]["tool_call_id"], "c1");
        assert_eq!(messages[3]["content"], "ok");
    }

    #[test]
    fn chat_body_spills_tool_result_images() {
        // screen_capture result → a role:"tool" message (text-only) plus
        // a FOLLOWING user message carrying the marker + image_url part.
        let msgs = vec![ChatMessage::tool_results(vec![ToolResult {
            call_id: "c2".into(),
            name: "screen_capture".into(),
            content: "shot".into(),
            is_error: false,
            image_jpeg: Some(vec![1, 2, 3]),
        }])];
        let body = chat_request_body("m", &msgs, &[]);
        let messages = body["messages"].as_array().unwrap();
        assert_eq!(messages.len(), 2);
        assert_eq!(messages[0]["role"], "tool");
        assert_eq!(messages[0]["tool_call_id"], "c2");
        assert_eq!(messages[1]["role"], "user");
        let parts = messages[1]["content"].as_array().unwrap();
        assert_eq!(parts.len(), 2);
        assert_eq!(parts[0]["type"], "text");
        assert_eq!(parts[0]["text"], "[tool screen_capture image follows]");
        assert_eq!(parts[1]["type"], "image_url");
        assert_eq!(
            parts[1]["image_url"]["url"],
            "data:image/jpeg;base64,AQID"
        );
    }

    #[test]
    fn chat_body_buffers_image_spills_past_the_whole_tool_run() {
        // Parallel results where the FIRST carries an image, plus a
        // second consecutive Role::Tool message extending the run: the
        // spill user message must not split the tool block — every
        // role:"tool" response immediately follows the assistant
        // tool_calls turn (strict endpoints reject a user message
        // inside the run).
        let msgs = vec![
            ChatMessage {
                role: Role::Assistant,
                content: vec![
                    ContentPart::ToolCall(ToolCall {
                        id: "c1".into(),
                        name: "screen_capture".into(),
                        arguments: json!({}),
                    }),
                    ContentPart::ToolCall(ToolCall {
                        id: "c2".into(),
                        name: "clipboard_write".into(),
                        arguments: json!({"text": "x"}),
                    }),
                ],
            },
            ChatMessage::tool_results(vec![
                ToolResult {
                    call_id: "c1".into(),
                    name: "screen_capture".into(),
                    content: "shot".into(),
                    is_error: false,
                    image_jpeg: Some(vec![1, 2, 3]),
                },
                ToolResult {
                    call_id: "c2".into(),
                    name: "clipboard_write".into(),
                    content: "ok".into(),
                    is_error: false,
                    image_jpeg: None,
                },
            ]),
            // A second consecutive tool message extends the run — the
            // first run's spill must outlive it too.
            ChatMessage::tool_results(vec![ToolResult {
                call_id: "c3".into(),
                name: "notify".into(),
                content: "done".into(),
                is_error: false,
                image_jpeg: None,
            }]),
            ChatMessage::text(Role::User, "what next?"),
        ];
        let body = chat_request_body("m", &msgs, &[]);
        let messages = body["messages"].as_array().unwrap();
        let roles: Vec<&str> = messages
            .iter()
            .map(|m| m["role"].as_str().unwrap())
            .collect();
        assert_eq!(roles, ["assistant", "tool", "tool", "tool", "user", "user"]);
        assert_eq!(messages[1]["tool_call_id"], "c1");
        assert_eq!(messages[2]["tool_call_id"], "c2");
        assert_eq!(messages[3]["tool_call_id"], "c3");
        // The spill lands after the LAST tool message, before the
        // follow-up user turn.
        assert_eq!(
            messages[4]["content"][0]["text"],
            "[tool screen_capture image follows]"
        );
        assert_eq!(messages[4]["content"][1]["type"], "image_url");
        assert_eq!(messages[5]["content"][0]["text"], "what next?");

        // Reverse order — image result LAST — holds the same invariant.
        let msgs = vec![
            ChatMessage {
                role: Role::Assistant,
                content: vec![ContentPart::ToolCall(ToolCall {
                    id: "c1".into(),
                    name: "clipboard_write".into(),
                    arguments: json!({"text": "x"}),
                })],
            },
            ChatMessage::tool_results(vec![
                ToolResult {
                    call_id: "c1".into(),
                    name: "clipboard_write".into(),
                    content: "ok".into(),
                    is_error: false,
                    image_jpeg: None,
                },
                ToolResult {
                    call_id: "c2".into(),
                    name: "screen_capture".into(),
                    content: "shot".into(),
                    is_error: false,
                    image_jpeg: Some(vec![4, 5, 6]),
                },
            ]),
        ];
        let body = chat_request_body("m", &msgs, &[]);
        let messages = body["messages"].as_array().unwrap();
        let roles: Vec<&str> = messages
            .iter()
            .map(|m| m["role"].as_str().unwrap())
            .collect();
        assert_eq!(roles, ["assistant", "tool", "tool", "user"]);
        assert_eq!(
            messages[3]["content"][0]["text"],
            "[tool screen_capture image follows]"
        );
    }

    #[test]
    fn chat_parse_emits_index_keyed_tool_deltas() {
        // First delta per index carries id + function.name → Start;
        // its (empty) arguments string rides along as a no-op
        // ArgsDelta — Start must come first so the slot exists.
        let first = parse_chat_event(
            r#"data: {"choices":[{"delta":{"tool_calls":[{"index":0,"id":"call_1","type":"function","function":{"name":"clipboard_write","arguments":""}}]}}]}"#,
        )
        .unwrap();
        assert!(first.token.is_none() && first.usage.is_none());
        assert_eq!(first.tool.len(), 2);
        match &first.tool[0] {
            ToolStreamEvent::Start { index, id, name } => {
                assert_eq!(*index, 0);
                assert_eq!(id, "call_1");
                assert_eq!(name, "clipboard_write");
            }
            other => panic!("expected ToolStreamEvent::Start, got {other:?}"),
        }
        match &first.tool[1] {
            ToolStreamEvent::ArgsDelta { index, json } => {
                assert_eq!(*index, 0);
                assert_eq!(json, "");
            }
            other => panic!("expected ToolStreamEvent::ArgsDelta, got {other:?}"),
        }

        // Subsequent deltas carry only function.arguments fragments →
        // ArgsDelta; the accumulator appends them to the open slot.
        let next = parse_chat_event(
            r#"data: {"choices":[{"delta":{"tool_calls":[{"index":0,"function":{"arguments":"{\"text\":"}}]}}]}"#,
        )
        .unwrap();
        assert!(next.token.is_none());
        assert_eq!(next.tool.len(), 1);
        match &next.tool[0] {
            ToolStreamEvent::ArgsDelta { index, json } => {
                assert_eq!(*index, 0);
                assert_eq!(json, "{\"text\":");
            }
            other => panic!("expected ToolStreamEvent::ArgsDelta, got {other:?}"),
        }

        // A chunk can carry MULTIPLE tool_calls entries (parallel
        // calls) — ParsedLine.tool holds every event in wire order.
        let multi = parse_chat_event(
            r#"data: {"choices":[{"delta":{"tool_calls":[
                {"index":0,"function":{"arguments":"\"x\"}"}},
                {"index":1,"id":"call_2","type":"function","function":{"name":"screen_capture","arguments":"{\"w\":"}}
            ]}}]}"#,
        )
        .unwrap();
        assert_eq!(multi.tool.len(), 3);
        match &multi.tool[0] {
            ToolStreamEvent::ArgsDelta { index, json } => {
                assert_eq!(*index, 0);
                assert_eq!(json, "\"x\"}");
            }
            other => panic!("expected ArgsDelta, got {other:?}"),
        }
        match &multi.tool[1] {
            ToolStreamEvent::Start { index, id, name } => {
                assert_eq!(*index, 1);
                assert_eq!(id, "call_2");
                assert_eq!(name, "screen_capture");
            }
            other => panic!("expected Start, got {other:?}"),
        }
        match &multi.tool[2] {
            ToolStreamEvent::ArgsDelta { index, json } => {
                assert_eq!(*index, 1);
                assert_eq!(json, "{\"w\":");
            }
            other => panic!("expected ArgsDelta, got {other:?}"),
        }

        // Text and tool deltas can share a chunk — both surfaces yield.
        let mixed = parse_chat_event(
            r#"data: {"choices":[{"delta":{"content":"On it.","tool_calls":[{"index":0,"id":"c","function":{"name":"n"}}]}}]}"#,
        )
        .unwrap();
        assert_eq!(mixed.token.as_deref(), Some("On it."));
        assert_eq!(mixed.tool.len(), 1);
    }

    #[test]
    fn chat_parse_tolerates_null_error_padding() {
        // Some compatible endpoints pad every chunk with "error": null —
        // only a real error object may abort the stream.
        let parsed = parse_chat_event(
            r#"data: {"choices":[{"delta":{"content":"Hi"}}],"error":null}"#,
        )
        .unwrap();
        assert_eq!(parsed.token.as_deref(), Some("Hi"));
    }

    #[test]
    fn chat_parse_drops_tool_deltas_with_unusable_index() {
        // tool_calls[].index is wire-controlled and the accumulator
        // trusts Start.index to size its slot vector — an absurd index
        // must be dropped at parse time, not allocated downstream.
        let over = MAX_TOOL_CALL_INDEX + 1;
        let parsed = parse_chat_event(&format!(
            r#"data: {{"choices":[{{"delta":{{"tool_calls":[{{"index":{over},"id":"x","function":{{"name":"y"}}}}]}}}}]}}"#
        ))
        .unwrap();
        assert!(parsed.tool.is_empty());

        // Missing index → no slot to correlate to → dropped.
        let parsed = parse_chat_event(
            r#"data: {"choices":[{"delta":{"tool_calls":[{"id":"x","function":{"name":"y"}}]}}]}"#,
        )
        .unwrap();
        assert!(parsed.tool.is_empty());

        // A non-integer index is equally unusable.
        let parsed = parse_chat_event(
            r#"data: {"choices":[{"delta":{"tool_calls":[{"index":"0","id":"x","function":{"name":"y"}}]}}]}"#,
        )
        .unwrap();
        assert!(parsed.tool.is_empty());

        // The boundary index itself still parses.
        let parsed = parse_chat_event(&format!(
            r#"data: {{"choices":[{{"delta":{{"tool_calls":[{{"index":{MAX_TOOL_CALL_INDEX},"id":"x","function":{{"name":"y"}}}}]}}}}]}}"#
        ))
        .unwrap();
        assert_eq!(parsed.tool.len(), 1);
        match &parsed.tool[0] {
            ToolStreamEvent::Start { index, .. } => assert_eq!(*index, MAX_TOOL_CALL_INDEX),
            other => panic!("expected ToolStreamEvent::Start, got {other:?}"),
        }
    }

    #[test]
    fn openai_debug_never_leaks_api_key() {
        let p = OpenAiProvider::new(Some("sk-SENTINEL".into()), "gpt-4o".into());
        assert!(!format!("{p:?}").contains("sk-SENTINEL"));
    }
}
