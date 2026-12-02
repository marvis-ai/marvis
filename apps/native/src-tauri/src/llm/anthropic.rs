//! Anthropic adapter — `POST /v1/messages` SSE streaming.

use std::future::Future;
use std::pin::Pin;

use base64::{engine::general_purpose::STANDARD as B64, Engine as _};
use serde_json::{json, Value};

use super::{
    check_status, stream_sse, ChatMessage, ContentPart, LlmError, ParsedLine, Provider, Role,
    StreamReply, TokenUsage, ToolCall, ToolResult, ToolSpec, ToolStreamEvent, CONNECT_TIMEOUT,
    VALIDATE_TIMEOUT,
};

const MESSAGES_URL: &str = "https://api.anthropic.com/v1/messages";
const MODELS_URL: &str = "https://api.anthropic.com/v1/models";
const ANTHROPIC_VERSION: &str = "2023-06-01";

/// Largest content-block `index` accepted for tool events — see
/// [`bounded_block_index`]. The agentic loop caps a turn at ~8 tool
/// calls; 16 leaves headroom for interleaved text blocks while keeping
/// the accumulator's worst-case slot vector tiny.
const MAX_TOOL_BLOCK_INDEX: usize = 16;

/// `api_key` is `None` when the keystore has no entry for this provider;
/// `client` carries only a connect timeout — streamed bodies run unbounded.
pub struct AnthropicProvider {
    api_key: Option<String>,
    model: String,
    client: reqwest::Client,
}

impl AnthropicProvider {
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

    /// One SSE line → a token, a usage report, and/or tool-call events.
    /// Text arrives as `content_block_delta`/`text_delta`; a tool call
    /// streams as `content_block_start`(tool_use) → `input_json_delta`
    /// argument fragments → `content_block_stop`, emitted as the
    /// index-keyed [`ToolStreamEvent`]s the shared accumulator folds.
    /// `message_start` reports input spend and `message_delta` the
    /// cumulative output count; `{"type":"error",…}` events (and
    /// malformed `data:` JSON) abort via `Err`; every other event type
    /// is `ParsedLine::NONE`.
    pub(crate) fn parse_event(line: &str) -> Result<ParsedLine, LlmError> {
        let Some(data) = line.strip_prefix("data:") else {
            return Ok(ParsedLine::NONE);
        };
        let data = data.trim_start();
        if data.is_empty() {
            return Ok(ParsedLine::NONE);
        }
        let v: Value =
            serde_json::from_str(data).map_err(|e| super::malformed_stream("anthropic", e))?;
        match v["type"].as_str() {
            Some("content_block_start") => {
                let block = &v["content_block"];
                // Only tool_use blocks open an accumulator slot — text
                // and thinking blocks carry no tool state. The block's
                // `input` is always `{}` here; args arrive via deltas.
                if block["type"].as_str() != Some("tool_use") {
                    return Ok(ParsedLine::NONE);
                }
                Ok(match bounded_block_index(&v) {
                    Some(index) => ParsedLine {
                        token: None,
                        usage: None,
                        tool: vec![ToolStreamEvent::Start {
                            index,
                            id: block["id"].as_str().unwrap_or_default().to_string(),
                            name: block["name"].as_str().unwrap_or_default().to_string(),
                        }],
                    },
                    None => ParsedLine::NONE,
                })
            }
            Some("content_block_delta") => {
                let delta = &v["delta"];
                if delta["type"].as_str() == Some("input_json_delta") {
                    // Argument fragments keyed by the same block index
                    // — bounded before they can size the accumulator's
                    // slot vector. A missing/empty fragment appends
                    // nothing downstream, so emit it verbatim.
                    return Ok(match bounded_block_index(&v) {
                        Some(index) => ParsedLine {
                            token: None,
                            usage: None,
                            tool: vec![ToolStreamEvent::ArgsDelta {
                                index,
                                json: delta["partial_json"]
                                    .as_str()
                                    .unwrap_or_default()
                                    .to_string(),
                            }],
                        },
                        None => ParsedLine::NONE,
                    });
                }
                Ok(ParsedLine {
                    token: delta["text"]
                        .as_str()
                        .filter(|s| !s.is_empty())
                        .map(String::from),
                    usage: None,
                    tool: vec![],
                })
            }
            // Every content block — text included — ends with
            // content_block_stop, and the index space is shared. A Stop
            // on a text block's index is a no-op in the accumulator:
            // block indices are unique per block, so that index never
            // names an open tool slot (`get_mut` → `None`, or an
            // untaken `None`). Emitting it unconditionally is correct
            // by construction.
            Some("content_block_stop") => Ok(match bounded_block_index(&v) {
                Some(index) => ParsedLine {
                    token: None,
                    usage: None,
                    tool: vec![ToolStreamEvent::Stop { index }],
                },
                None => ParsedLine::NONE,
            }),
            Some("message_start") => Ok(ParsedLine::usage(TokenUsage {
                input: v["message"]["usage"]["input_tokens"].as_u64(),
                output: v["message"]["usage"]["output_tokens"].as_u64(),
            })),
            Some("message_delta") => Ok(ParsedLine::usage(TokenUsage {
                input: None,
                output: v["usage"]["output_tokens"].as_u64(),
            })),
            Some("error") => Err(super::stream_error(&v["error"])),
            _ => Ok(ParsedLine::NONE),
        }
    }

    /// Test seam per the task brief — same decode as [`Self::parse_event`]
    /// but errors collapse to `None`.
    #[allow(dead_code)] // test-only seam
    pub fn parse_stream_line(line: &str) -> Option<String> {
        Self::parse_event(line).ok().and_then(|p| p.token)
    }

    /// Wire body: `{model, max_tokens, stream, system?, messages,
    /// tools?}` — system messages are hoisted into the top-level `system`
    /// string (Anthropic rejects `role:"system"` inside `messages`) and
    /// `tools` serializes as `[{name, description, input_schema}]`, the
    /// key absent entirely when the caller advertises none. Non-system
    /// message content blocks are built per role by [`content_blocks`];
    /// `Role::Tool` maps to a `"user"` message since Anthropic answers
    /// `tool_use` turns with `tool_result` blocks in user position.
    fn request_body(&self, msgs: &[ChatMessage], tools: &[ToolSpec]) -> Value {
        let system: Vec<String> = msgs
            .iter()
            .filter(|m| m.role == Role::System)
            .flat_map(|m| {
                m.content.iter().filter_map(|p| match p {
                    ContentPart::Text(t) => Some(t.clone()),
                    _ => None,
                })
            })
            .collect();
        let messages: Vec<Value> = msgs
            .iter()
            .filter(|m| m.role != Role::System)
            .map(|m| {
                let role = if m.role == Role::Tool {
                    "user"
                } else {
                    m.role.as_str()
                };
                json!({"role": role, "content": content_blocks(m)})
            })
            .collect();
        let mut body = json!({
            "model": self.model,
            "max_tokens": 2048,
            "stream": true,
            "messages": messages,
        });
        if !system.is_empty() {
            body["system"] = json!(system.join("\n"));
        }
        if !tools.is_empty() {
            body["tools"] = json!(tools
                .iter()
                .map(|t| json!({
                    "name": t.name,
                    "description": t.description,
                    "input_schema": t.parameters,
                }))
                .collect::<Vec<_>>());
        }
        body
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
            .post(MESSAGES_URL)
            .header("x-api-key", key)
            .header("anthropic-version", ANTHROPIC_VERSION)
            .json(&self.request_body(msgs, tools));
        stream_sse(req, Self::parse_event, on_token).await
    }

    async fn validate_inner(&self) -> Result<(), LlmError> {
        let key = self.api_key.as_deref().ok_or(LlmError::Auth)?;
        let req = self
            .client
            .get(MODELS_URL)
            .header("x-api-key", key)
            .header("anthropic-version", ANTHROPIC_VERSION)
            .timeout(VALIDATE_TIMEOUT);
        check_status(req.send().await?).await?;
        Ok(())
    }
}

/// The event's block `index` when it names a usable tool-slot position —
/// `None` (drop the event) when `index` is missing, non-integer, or past
/// [`MAX_TOOL_BLOCK_INDEX`]. The bound exists because
/// `ToolAccumulator::push` trusts `Start.index` to size its slot vector
/// (`resize_with(index + 1)`): the raw index counts EVERY content block
/// (text and thinking included), so an unclamped `index: 4_000_000_000`
/// would force a giant allocation for slots the stream never fills.
fn bounded_block_index(v: &Value) -> Option<usize> {
    let index = usize::try_from(v["index"].as_u64()?).ok()?;
    (index <= MAX_TOOL_BLOCK_INDEX).then_some(index)
}

/// One ChatMessage → its Anthropic `content` block array. Anthropic has
/// no tool role — [`Role::Tool`] messages serialize as user messages
/// (the role override lives in `request_body`) whose `tool_result`
/// blocks answer the preceding assistant `tool_use` turn.
fn content_blocks(m: &ChatMessage) -> Vec<Value> {
    match m.role {
        Role::Assistant => m
            .content
            .iter()
            .filter_map(|p| match p {
                ContentPart::Text(t) => Some(text_block(t)),
                ContentPart::ToolCall(c) => Some(tool_use_block(c)),
                // Assistant content is text/tool_use/thinking only —
                // images and tool results have no valid block here.
                _ => None,
            })
            .collect(),
        Role::Tool => {
            // `tool_result` blocks must answer the assistant's tool_use
            // turn, so they lead the message; spilled result images and
            // any sibling parts follow as ordinary blocks (Anthropic
            // allows mixed sibling content in the same user message).
            let mut blocks: Vec<Value> = m
                .content
                .iter()
                .filter_map(|p| match p {
                    ContentPart::ToolResult(r) => Some(tool_result_block(r)),
                    _ => None,
                })
                .collect();
            blocks.extend(m.content.iter().filter_map(|p| match p {
                ContentPart::ToolResult(r) => r.image_jpeg.as_deref().map(image_block),
                _ => None,
            }));
            blocks.extend(m.content.iter().filter_map(|p| match p {
                ContentPart::Text(t) => Some(text_block(t)),
                ContentPart::ImageJpeg(b) => Some(image_block(b)),
                _ => None,
            }));
            blocks
        }
        // User position (system messages are hoisted/filtered before
        // this): the pre-tools shape plus native arms for stray tool
        // parts — `tool_result` IS a valid user block, and a misplaced
        // `tool_use` fails loudly at the API rather than silently
        // dropping. The agentic loop never builds these today.
        _ => m.content.iter().flat_map(part_blocks).collect(),
    }
}

/// Fallback per-part mapping for user-position messages — every part
/// keeps its native block shape (see [`content_blocks`]). A result's
/// spilled JPEG emits its `image` block immediately after its own
/// `tool_result` — same-message siblings, the rule the [`Role::Tool`]
/// arm applies with all results grouped before all spilled images.
fn part_blocks(p: &ContentPart) -> Vec<Value> {
    match p {
        ContentPart::Text(t) => vec![text_block(t)],
        ContentPart::ImageJpeg(b) => vec![image_block(b)],
        ContentPart::ToolCall(c) => vec![tool_use_block(c)],
        ContentPart::ToolResult(r) => {
            let mut blocks = vec![tool_result_block(r)];
            if let Some(jpeg) = &r.image_jpeg {
                blocks.push(image_block(jpeg));
            }
            blocks
        }
    }
}

fn text_block(text: &str) -> Value {
    json!({"type": "text", "text": text})
}

/// JPEG bytes → Anthropic's base64 `image` source block.
fn image_block(jpeg: &[u8]) -> Value {
    json!({
        "type": "image",
        "source": {
            "type": "base64",
            "media_type": "image/jpeg",
            "data": B64.encode(jpeg),
        },
    })
}

/// Assistant-position `tool_use` block — `input` is the arguments
/// object verbatim (the API streams it back as `input_json_delta`).
fn tool_use_block(call: &ToolCall) -> Value {
    json!({
        "type": "tool_use",
        "id": call.id,
        "name": call.name,
        "input": call.arguments,
    })
}

/// User-position `tool_result` block answering a `tool_use` —
/// `tool_use_id` is the correlation key and `is_error` is sent
/// explicitly (absent would default to false; explicit keeps the wire
/// self-describing).
fn tool_result_block(result: &ToolResult) -> Value {
    json!({
        "type": "tool_result",
        "tool_use_id": result.call_id,
        "content": result.content,
        "is_error": result.is_error,
    })
}

impl std::fmt::Debug for AnthropicProvider {
    /// `api_key` is redacted — secrets never reach logs (same rule as
    /// `keystore::Keyring`).
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AnthropicProvider")
            .field("api_key", &self.api_key.as_ref().map(|_| "…"))
            .field("model", &self.model)
            .field("client", &self.client)
            .finish()
    }
}

impl Provider for AnthropicProvider {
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

    #[test]
    fn anthropic_parses_content_block_delta() {
        assert_eq!(
            AnthropicProvider::parse_stream_line(
                r#"data: {"type":"content_block_delta","delta":{"type":"text_delta","text":"Hi"}}"#
            ),
            Some("Hi".into())
        );
    }

    #[test]
    fn anthropic_reads_usage_off_the_message_events() {
        // input lands on message_start; output accumulates on
        // message_delta (the last one's cumulative count wins).
        let start = AnthropicProvider::parse_event(
            r#"data: {"type":"message_start","message":{"usage":{"input_tokens":25,"output_tokens":1}}}"#,
        )
        .unwrap();
        assert_eq!(start.usage.unwrap().input, Some(25));
        let delta = AnthropicProvider::parse_event(
            r#"data: {"type":"message_delta","delta":{"stop_reason":"end_turn"},"usage":{"output_tokens":9}}"#,
        )
        .unwrap();
        assert_eq!(delta.usage.unwrap().output, Some(9));
    }

    #[test]
    fn anthropic_skips_non_delta_events() {
        for line in [
            r#"data: {"type":"message_start","message":{"role":"assistant"}}"#,
            r#"data: {"type":"content_block_start","content_block":{"type":"text"}}"#,
            r#"data: {"type":"ping"}"#,
            r#"data: {"type":"message_delta","delta":{"stop_reason":"end_turn"}}"#,
            r#"data: {"type":"message_stop"}"#,
            "event: message_start",
        ] {
            assert_eq!(AnthropicProvider::parse_stream_line(line), None, "{line}");
        }
    }

    #[test]
    fn anthropic_error_event_aborts_via_parse_event() {
        let err = AnthropicProvider::parse_event(
            r#"data: {"type":"error","error":{"type":"overloaded_error","message":"Overloaded"}}"#,
        )
        .unwrap_err();
        assert!(
            matches!(err, LlmError::Http { ref message, .. } if message.contains("Overloaded")),
            "{err:?}"
        );
        assert_eq!(
            AnthropicProvider::parse_stream_line(
                r#"data: {"type":"error","error":{"message":"x"}}"#
            ),
            None
        );
    }

    #[test]
    fn anthropic_system_messages_move_to_top_level_field() {
        // Anthropic rejects role:"system" inside `messages` — the system
        // prompt travels in the top-level `system` string instead.
        let p = AnthropicProvider::new(None, "claude-sonnet-4-5".into());
        let body = p.request_body(
            &[
                ChatMessage::text(Role::System, "be brief"),
                ChatMessage::text(Role::User, "hi"),
                ChatMessage::text(Role::Assistant, "hello"),
            ],
            &[],
        );
        assert_eq!(body["system"], "be brief");
        let roles: Vec<&str> = body["messages"]
            .as_array()
            .unwrap()
            .iter()
            .map(|m| m["role"].as_str().unwrap())
            .collect();
        assert_eq!(roles, ["user", "assistant"]);
    }

    #[test]
    fn anthropic_body_encodes_images_as_base64_source() {
        let p = AnthropicProvider::new(None, "claude-sonnet-4-5".into());
        let body = p.request_body(&[ChatMessage::user_with_image("see", vec![1, 2, 3])], &[]);
        assert_eq!(
            body["messages"][0]["content"][1],
            serde_json::json!({
                "type": "image",
                "source": {"type": "base64", "media_type": "image/jpeg", "data": "AQID"}
            })
        );
    }

    fn tool_spec() -> ToolSpec {
        ToolSpec {
            name: "clipboard_write".into(),
            description: "Write text to the clipboard".into(),
            parameters: json!({"type":"object","properties":{"text":{"type":"string"}}}),
        }
    }

    #[test]
    fn anthropic_body_advertises_tools_with_input_schema() {
        let p = AnthropicProvider::new(None, "claude-sonnet-4-5".into());
        // Empty tools → the key stays absent entirely.
        let body = p.request_body(&[ChatMessage::text(Role::User, "hi")], &[]);
        assert!(body.get("tools").is_none());

        let body = p.request_body(&[ChatMessage::text(Role::User, "hi")], &[tool_spec()]);
        let tools = body["tools"].as_array().unwrap();
        assert_eq!(tools.len(), 1);
        assert_eq!(tools[0]["name"], "clipboard_write");
        assert_eq!(tools[0]["description"], "Write text to the clipboard");
        // Anthropic names the JSON Schema field `input_schema` — NOT
        // OpenAI's `parameters`.
        assert_eq!(tools[0]["input_schema"]["type"], "object");
        assert!(tools[0].get("parameters").is_none());
    }

    #[test]
    fn anthropic_body_serializes_tool_turns() {
        let p = AnthropicProvider::new(None, "claude-sonnet-4-5".into());
        let msgs = vec![
            ChatMessage::text(Role::User, "copy this"),
            ChatMessage {
                role: Role::Assistant,
                content: vec![
                    ContentPart::Text("On it.".into()),
                    ContentPart::ToolCall(ToolCall {
                        id: "toolu_1".into(),
                        name: "clipboard_write".into(),
                        arguments: json!({"text": "x"}),
                    }),
                ],
            },
            ChatMessage::tool_results(vec![ToolResult {
                call_id: "toolu_1".into(),
                name: "clipboard_write".into(),
                content: "ok".into(),
                is_error: false,
                image_jpeg: None,
            }]),
        ];
        let body = p.request_body(&msgs, &[]);
        let messages = body["messages"].as_array().unwrap();
        assert_eq!(messages.len(), 3);
        // Assistant: preamble text + tool_use block carrying the
        // arguments object inline as `input`.
        assert_eq!(
            messages[1]["content"],
            json!([
                {"type": "text", "text": "On it."},
                {"type": "tool_use", "id": "toolu_1", "name": "clipboard_write",
                 "input": {"text": "x"}},
            ])
        );
        // Role::Tool → a USER message whose tool_result block answers
        // the tool_use (tool_use_id correlation, explicit is_error).
        assert_eq!(messages[2]["role"], "user");
        assert_eq!(
            messages[2]["content"],
            json!([{"type": "tool_result", "tool_use_id": "toolu_1",
                   "content": "ok", "is_error": false}])
        );
    }

    #[test]
    fn anthropic_body_spills_tool_result_images_as_sibling_blocks() {
        let p = AnthropicProvider::new(None, "claude-sonnet-4-5".into());
        // A screen_capture result: the tool_result block leads and its
        // JPEG spills as an image sibling in the SAME user message —
        // Anthropic allows mixed blocks, and sibling parts (defensive;
        // the loop never emits them) append last as ordinary blocks.
        let msgs = vec![ChatMessage {
            role: Role::Tool,
            content: vec![
                ContentPart::ToolResult(ToolResult {
                    call_id: "toolu_2".into(),
                    name: "screen_capture".into(),
                    content: "shot".into(),
                    is_error: false,
                    image_jpeg: Some(vec![1, 2, 3]),
                }),
                ContentPart::Text("caption".into()),
            ],
        }];
        let body = p.request_body(&msgs, &[]);
        assert_eq!(body["messages"][0]["role"], "user");
        let blocks = body["messages"][0]["content"].as_array().unwrap();
        assert_eq!(blocks.len(), 3);
        assert_eq!(blocks[0]["type"], "tool_result");
        assert_eq!(blocks[0]["tool_use_id"], "toolu_2");
        assert_eq!(
            blocks[1],
            json!({
                "type": "image",
                "source": {"type": "base64", "media_type": "image/jpeg", "data": "AQID"}
            })
        );
        assert_eq!(blocks[2], json!({"type": "text", "text": "caption"}));
    }

    #[test]
    fn anthropic_parse_emits_index_keyed_tool_events() {
        // A tool_use block streams Start → ArgsDelta(partial_json
        // fragments) → Stop, all keyed by the content-block index.
        let start = AnthropicProvider::parse_event(
            r#"data: {"type":"content_block_start","index":1,"content_block":{"type":"tool_use","id":"toolu_1","name":"clipboard_write","input":{}}}"#,
        )
        .unwrap();
        assert!(start.token.is_none() && start.usage.is_none());
        assert_eq!(start.tool.len(), 1);
        match &start.tool[0] {
            ToolStreamEvent::Start { index, id, name } => {
                assert_eq!(*index, 1);
                assert_eq!(id, "toolu_1");
                assert_eq!(name, "clipboard_write");
            }
            other => panic!("expected ToolStreamEvent::Start, got {other:?}"),
        }

        let delta = AnthropicProvider::parse_event(
            r#"data: {"type":"content_block_delta","index":1,"delta":{"type":"input_json_delta","partial_json":"{\"text\":"}}"#,
        )
        .unwrap();
        assert!(delta.token.is_none());
        assert_eq!(delta.tool.len(), 1);
        match &delta.tool[0] {
            ToolStreamEvent::ArgsDelta { index, json } => {
                assert_eq!(*index, 1);
                assert_eq!(json, "{\"text\":");
            }
            other => panic!("expected ToolStreamEvent::ArgsDelta, got {other:?}"),
        }

        let stop =
            AnthropicProvider::parse_event(r#"data: {"type":"content_block_stop","index":1}"#)
                .unwrap();
        assert_eq!(stop.tool.len(), 1);
        match &stop.tool[0] {
            ToolStreamEvent::Stop { index } => assert_eq!(*index, 1),
            other => panic!("expected ToolStreamEvent::Stop, got {other:?}"),
        }

        // A text block's start carries no tool state — its index only
        // matters to the accumulator as a no-op Stop.
        let text_start = AnthropicProvider::parse_event(
            r#"data: {"type":"content_block_start","index":0,"content_block":{"type":"text","text":""}}"#,
        )
        .unwrap();
        assert!(text_start.tool.is_empty());
    }

    #[test]
    fn anthropic_drops_tool_events_past_the_block_index_bound() {
        // The block index counts EVERY content block and the
        // accumulator trusts Start.index to size its slot vector — an
        // absurd index must be dropped at parse time, not allocated
        // downstream.
        let over = MAX_TOOL_BLOCK_INDEX + 1;
        for line in [
            format!(
                r#"data: {{"type":"content_block_start","index":{over},"content_block":{{"type":"tool_use","id":"x","name":"y","input":{{}}}}}}"#
            ),
            format!(
                r#"data: {{"type":"content_block_delta","index":{over},"delta":{{"type":"input_json_delta","partial_json":"{{}}"}}}}"#
            ),
            format!(r#"data: {{"type":"content_block_stop","index":{over}}}"#),
        ] {
            let parsed = AnthropicProvider::parse_event(&line).unwrap();
            assert!(parsed.tool.is_empty(), "{line}");
        }
        // The boundary index itself still parses.
        let at_bound =
            format!(r#"data: {{"type":"content_block_stop","index":{MAX_TOOL_BLOCK_INDEX}}}"#);
        let parsed = AnthropicProvider::parse_event(&at_bound).unwrap();
        assert_eq!(parsed.tool.len(), 1);
    }

    #[test]
    fn anthropic_debug_never_leaks_api_key() {
        let p = AnthropicProvider::new(Some("sk-SENTINEL".into()), "claude".into());
        assert!(!format!("{p:?}").contains("sk-SENTINEL"));
    }
}
