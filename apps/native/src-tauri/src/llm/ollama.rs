//! Ollama adapter — `POST /api/chat` NDJSON streaming (no SSE framing, no
//! auth — it talks to a local daemon on localhost:11434).

use std::future::Future;
use std::pin::Pin;

use base64::{engine::general_purpose::STANDARD as B64, Engine as _};
use serde_json::{json, Value};

use super::{
    check_status, stream_ndjson, ChatMessage, ContentPart, LlmError, ParsedLine, Provider, Role,
    StreamReply, TokenUsage, ToolCall, ToolResult, ToolSpec, ToolStreamEvent, CONNECT_TIMEOUT,
    VALIDATE_TIMEOUT,
};

const CHAT_URL: &str = "http://localhost:11434/api/chat";
const TAGS_URL: &str = "http://localhost:11434/api/tags";

/// Local Ollama needs no key, but the field stays for a uniform
/// `make_provider` signature; `client` carries only a connect timeout —
/// streamed bodies run unbounded.
pub struct OllamaProvider {
    api_key: Option<String>,
    model: String,
    client: reqwest::Client,
}

impl OllamaProvider {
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

    /// One NDJSON line → a token, a usage report, and/or tool calls.
    /// `message.tool_calls[]` entries arrive COMPLETE — Ollama's server
    /// parses the model's raw tool-call output itself (the template
    /// parser waits for a full arguments object; the builtin parsers
    /// buffer to the close tag) and only then emits the call, so each
    /// entry maps to one `Complete` event with no argument deltas and
    /// no index to bound. `arguments` is a JSON object on the wire;
    /// a string-encoded variant (other runners) is parsed defensively.
    /// `{"error":"…"}` lines (and malformed JSON) abort via `Err` —
    /// Ollama closes the body after the done line.
    pub(crate) fn parse_event(line: &str) -> Result<ParsedLine, LlmError> {
        let line = line.trim();
        if line.is_empty() {
            return Ok(ParsedLine::NONE);
        }
        let v: Value =
            serde_json::from_str(line).map_err(|e| super::malformed_stream("ollama", e))?;
        if let Some(err) = v.get("error") {
            return Err(super::stream_error(err));
        }
        Ok(ParsedLine {
            token: v["message"]["content"]
                .as_str()
                .filter(|s| !s.is_empty())
                .map(String::from),
            usage: (v.get("prompt_eval_count").is_some() || v.get("eval_count").is_some()).then(
                || TokenUsage {
                    input: v["prompt_eval_count"].as_u64(),
                    output: v["eval_count"].as_u64(),
                },
            ),
            tool: parse_tool_calls(&v["message"]["tool_calls"]),
        })
    }

    /// Test seam per the task brief — same decode as [`Self::parse_event`]
    /// but errors collapse to `None`.
    #[allow(dead_code)] // test-only seam
    pub fn parse_stream_line(line: &str) -> Option<String> {
        Self::parse_event(line).ok().and_then(|p| p.token)
    }

    /// Wire body: `{model, stream, messages, tools?}` — plain string
    /// content, system stays a message, images go in a separate `images`
    /// array (included only when present). `tools` serializes OpenAI-style
    /// `[{type:"function", function:{name,description,parameters}}]`, the
    /// key absent entirely when the caller advertises none. Tool turns
    /// get their own message shapes — see [`request_messages`].
    fn request_body(&self, msgs: &[ChatMessage], tools: &[ToolSpec]) -> Value {
        let mut body = json!({
            "model": self.model,
            "stream": true,
            "messages": request_messages(msgs),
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

    async fn stream_chat_inner(
        &self,
        msgs: &[ChatMessage],
        tools: &[ToolSpec],
        on_token: &mut (dyn FnMut(&str) + Send),
    ) -> Result<StreamReply, LlmError> {
        // No api_key — Ollama is a local daemon with no auth header.
        let req = self
            .client
            .post(CHAT_URL)
            .json(&self.request_body(msgs, tools));
        stream_ndjson(req, Self::parse_event, on_token).await
    }

    async fn validate_inner(&self) -> Result<(), LlmError> {
        let req = self.client.get(TAGS_URL).timeout(VALIDATE_TIMEOUT);
        check_status(req.send().await?).await?;
        Ok(())
    }
}

/// `message.tool_calls` → one `Complete` event per entry. Entries
/// without a `function.name` aren't calls and are skipped; the `id`
/// falls back to a synthesized `ollama-<name>-<idx>` when the wire
/// omits it (the server normally assigns `call_*` ids itself).
fn parse_tool_calls(v: &Value) -> Vec<ToolStreamEvent> {
    v.as_array()
        .map(|calls| {
            calls
                .iter()
                .enumerate()
                .filter_map(|(idx, c)| {
                    let f = &c["function"];
                    let name = f["name"].as_str()?;
                    Some(ToolStreamEvent::Complete(ToolCall {
                        id: c["id"]
                            .as_str()
                            .map(str::to_string)
                            .unwrap_or_else(|| format!("ollama-{name}-{idx}")),
                        name: name.to_string(),
                        // `arguments` is a JSON object per Ollama's
                        // schema; a string-encoded variant parses
                        // defensively, anything else degrades to `{}`.
                        arguments: match f.get("arguments") {
                            Some(Value::String(s)) => {
                                serde_json::from_str(s).unwrap_or_else(|_| json!({}))
                            }
                            Some(a) if a.is_object() => a.clone(),
                            _ => json!({}),
                        },
                    }))
                })
                .collect()
        })
        .unwrap_or_default()
}

/// ChatMessages → Ollama `messages`. Most roles map to ONE
/// `{role, content, images?}` object via [`base_message`]; the tool
/// turns fan out instead:
///
/// - `Role::Assistant` gains a `tool_calls` array —
///   `[{id, function:{name, arguments}}]` with `arguments` as a JSON
///   OBJECT (Ollama's `ToolCallFunctionArguments` unmarshals an
///   ordered map; OpenAI's string-encoded form would fail it). `id`
///   echoes what the stream reported so `tool_call_id` correlation on
///   the result side stays intact.
/// - `Role::Tool` flat-maps to ONE `{"role":"tool"}` message per
///   `ToolResult` (Ollama has no batching), then — because tool
///   messages are text-only — spills every `image_jpeg` result into a
///   FOLLOWING user message's `images` array (the same b64 field user
///   images already use), preceded by `[tool <name> image follows]`
///   markers so the model can attribute each image.
fn request_messages(msgs: &[ChatMessage]) -> Vec<Value> {
    let mut messages = Vec::new();
    for m in msgs {
        match m.role {
            Role::Assistant => {
                let mut msg = base_message(m);
                let calls: Vec<Value> = m
                    .content
                    .iter()
                    .filter_map(|p| match p {
                        ContentPart::ToolCall(c) => Some(json!({
                            "id": c.id,
                            "function": {"name": c.name, "arguments": c.arguments},
                        })),
                        _ => None,
                    })
                    .collect();
                if !calls.is_empty() {
                    msg["tool_calls"] = json!(calls);
                }
                messages.push(msg);
            }
            Role::Tool => {
                for p in &m.content {
                    if let ContentPart::ToolResult(r) = p {
                        messages.push(tool_message(r));
                    }
                }
                // Spill pass — markers first (one per image-bearing
                // result, in content order), then the parallel arrays.
                // Sibling non-ToolResult parts are defensive: the
                // agentic loop emits only ToolResult parts here today.
                let mut spill_text: Vec<String> = Vec::new();
                let mut spill_images: Vec<String> = Vec::new();
                for p in &m.content {
                    if let ContentPart::ToolResult(r) = p {
                        if r.image_jpeg.is_some() {
                            spill_text.push(format!("[tool {} image follows]", r.name));
                        }
                    }
                }
                for p in &m.content {
                    match p {
                        ContentPart::ToolResult(r) => {
                            if let Some(jpeg) = &r.image_jpeg {
                                spill_images.push(B64.encode(jpeg));
                            }
                        }
                        ContentPart::Text(t) => spill_text.push(t.clone()),
                        ContentPart::ImageJpeg(b) => spill_images.push(B64.encode(b)),
                        _ => {}
                    }
                }
                if !spill_text.is_empty() || !spill_images.is_empty() {
                    let mut spill = json!({"role": "user", "content": spill_text.join("\n")});
                    if !spill_images.is_empty() {
                        spill["images"] = json!(spill_images);
                    }
                    messages.push(spill);
                }
            }
            _ => messages.push(base_message(m)),
        }
    }
    messages
}

/// The plain `{role, content, images?}` shape every non-tool turn
/// uses — `content` is the joined text parts (empty string when a
/// message carries only tool calls), `images` the b64 array, present
/// only when the message carries JPEGs.
fn base_message(m: &ChatMessage) -> Value {
    let text: String = m
        .content
        .iter()
        .filter_map(|p| match p {
            ContentPart::Text(t) => Some(t.as_str()),
            _ => None,
        })
        .collect();
    let images: Vec<String> = m
        .content
        .iter()
        .filter_map(|p| match p {
            ContentPart::ImageJpeg(b) => Some(B64.encode(b)),
            _ => None,
        })
        .collect();
    let mut msg = json!({"role": m.role.as_str(), "content": text});
    if !images.is_empty() {
        msg["images"] = json!(images);
    }
    msg
}

/// One `ToolResult` → its `{"role":"tool"}` message. `tool_name` is
/// the field Ollama's docs and model templates correlate on — `name`
/// is NOT a `Message` field; `tool_call_id` rides along for templates
/// that correlate by call id (both are `omitempty` server-side). There
/// is no error channel, so `is_error` degrades to an `"ERROR: "`
/// content prefix (the same rule Gemini's `functionResponse` uses),
/// and an image-bearing result leaves a note that its JPEG spilled
/// into the following user message.
fn tool_message(r: &ToolResult) -> Value {
    let mut content = if r.is_error {
        format!("ERROR: {}", r.content)
    } else {
        r.content.clone()
    };
    if r.image_jpeg.is_some() {
        let note = "[image attached in the following message]";
        content = if content.is_empty() {
            note.to_string()
        } else {
            format!("{content}\n{note}")
        };
    }
    json!({
        "role": "tool",
        "tool_name": r.name,
        "tool_call_id": r.call_id,
        "content": content,
    })
}

impl std::fmt::Debug for OllamaProvider {
    /// `api_key` is redacted — secrets never reach logs (same rule as
    /// `keystore::Keyring`).
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OllamaProvider")
            .field("api_key", &self.api_key.as_ref().map(|_| "…"))
            .field("model", &self.model)
            .field("client", &self.client)
            .finish()
    }
}

impl Provider for OllamaProvider {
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
    use crate::llm::{Role, ToolCall, ToolResult, ToolStreamEvent};

    #[test]
    fn ollama_parses_message_content() {
        assert_eq!(
            OllamaProvider::parse_stream_line(
                r#"{"message":{"role":"assistant","content":"Hey"},"done":false}"#
            ),
            Some("Hey".into())
        );
    }

    #[test]
    fn ollama_done_line_reports_eval_counts() {
        let parsed = OllamaProvider::parse_event(
            r#"{"message":{"role":"assistant","content":""},"done":true,"prompt_eval_count":26,"eval_count":8}"#,
        )
        .unwrap();
        assert_eq!(parsed.token, None);
        assert_eq!(parsed.usage.unwrap().input, Some(26));
        assert_eq!(parsed.usage.unwrap().output, Some(8));
    }

    #[test]
    fn ollama_done_line_yields_no_token() {
        // The terminating line may carry an empty content string.
        assert_eq!(
            OllamaProvider::parse_stream_line(
                r#"{"message":{"role":"assistant","content":""},"done":true}"#
            ),
            None
        );
        assert_eq!(OllamaProvider::parse_stream_line(""), None);
    }

    #[test]
    fn ollama_error_line_aborts_via_parse_event() {
        // Ollama reports errors as a bare string field.
        let err = OllamaProvider::parse_event(r#"{"error":"model not found"}"#).unwrap_err();
        assert!(
            matches!(err, LlmError::Http { ref message, .. } if message.contains("model not found")),
            "{err:?}"
        );
    }

    #[test]
    fn ollama_body_collects_text_and_images() {
        // Ollama takes plain string content (system stays a message) plus a
        // separate `images` array — included only when images exist.
        let p = OllamaProvider::new(None, "llama3.2".into());
        let body = p.request_body(
            &[
                ChatMessage::text(Role::System, "be brief"),
                ChatMessage::user_with_image("see", vec![1, 2, 3]),
            ],
            &[],
        );
        assert_eq!(body["messages"][0]["role"], "system");
        assert_eq!(body["messages"][0]["content"], "be brief");
        assert!(body["messages"][0].get("images").is_none());
        assert_eq!(body["messages"][1]["content"], "see");
        assert_eq!(body["messages"][1]["images"][0], "AQID");
        assert_eq!(body["model"], "llama3.2");
        assert_eq!(body["stream"], true);
    }

    fn tool_spec() -> ToolSpec {
        ToolSpec {
            name: "clipboard_write".into(),
            description: "Write text to the clipboard".into(),
            parameters: json!({"type":"object","properties":{"text":{"type":"string"}}}),
        }
    }

    #[test]
    fn ollama_body_advertises_tools_openai_style() {
        let p = OllamaProvider::new(None, "llama3.1".into());
        // Empty tools → the key stays absent entirely.
        let body = p.request_body(&[ChatMessage::text(Role::User, "hi")], &[]);
        assert!(body.get("tools").is_none());

        // Ollama speaks OpenAI-style tool defs: type "function" wraps
        // name/description/parameters — NOT a flat shape.
        let body = p.request_body(&[ChatMessage::text(Role::User, "hi")], &[tool_spec()]);
        let tools = body["tools"].as_array().unwrap();
        assert_eq!(tools.len(), 1);
        assert_eq!(tools[0]["type"], "function");
        assert_eq!(tools[0]["function"]["name"], "clipboard_write");
        assert_eq!(
            tools[0]["function"]["description"],
            "Write text to the clipboard"
        );
        assert_eq!(tools[0]["function"]["parameters"]["type"], "object");
    }

    #[test]
    fn ollama_body_serializes_tool_turns() {
        let p = OllamaProvider::new(None, "llama3.1".into());
        let msgs = vec![
            ChatMessage::text(Role::User, "copy this"),
            ChatMessage {
                role: Role::Assistant,
                content: vec![
                    ContentPart::Text("On it.".into()),
                    ContentPart::ToolCall(ToolCall {
                        id: "call_abc123".into(),
                        name: "clipboard_write".into(),
                        arguments: json!({"text": "x"}),
                    }),
                ],
            },
            ChatMessage::tool_results(vec![
                ToolResult {
                    call_id: "call_abc123".into(),
                    name: "clipboard_write".into(),
                    content: "ok".into(),
                    is_error: false,
                    image_jpeg: None,
                },
                ToolResult {
                    call_id: "call_def456".into(),
                    name: "screen_capture".into(),
                    content: "shot".into(),
                    is_error: false,
                    image_jpeg: None,
                },
            ]),
        ];
        let body = p.request_body(&msgs, &[]);
        let messages = body["messages"].as_array().unwrap();
        // Assistant: preamble text stays `content`; the call rides
        // `tool_calls` with arguments as a JSON OBJECT (not a string)
        // and the wire id echoed for tool_call_id correlation.
        assert_eq!(messages.len(), 4);
        assert_eq!(messages[1]["role"], "assistant");
        assert_eq!(messages[1]["content"], "On it.");
        assert_eq!(
            messages[1]["tool_calls"],
            json!([{"id": "call_abc123",
                    "function": {"name": "clipboard_write",
                                 "arguments": {"text": "x"}}}])
        );
        // Role::Tool flat-maps to ONE {"role":"tool"} message per
        // result — tool_name is the documented correlation field.
        assert_eq!(messages[2]["role"], "tool");
        assert_eq!(messages[2]["tool_name"], "clipboard_write");
        assert_eq!(messages[2]["tool_call_id"], "call_abc123");
        assert_eq!(messages[2]["content"], "ok");
        assert_eq!(messages[3]["role"], "tool");
        assert_eq!(messages[3]["tool_name"], "screen_capture");
        assert_eq!(messages[3]["content"], "shot");
    }

    #[test]
    fn ollama_body_marks_errors_and_spills_tool_result_images() {
        let p = OllamaProvider::new(None, "llama3.1".into());
        // A failed screen_capture: no error channel exists, so is_error
        // degrades to an "ERROR: " prefix plus a spill note; the JPEG
        // itself can't ride the text-only tool message, so it lands in
        // a FOLLOWING user message's `images` array.
        let msgs = vec![ChatMessage::tool_results(vec![ToolResult {
            call_id: "call_img".into(),
            name: "screen_capture".into(),
            content: "no screen".into(),
            is_error: true,
            image_jpeg: Some(vec![1, 2, 3]),
        }])];
        let body = p.request_body(&msgs, &[]);
        let messages = body["messages"].as_array().unwrap();
        assert_eq!(messages.len(), 2);
        assert_eq!(messages[0]["role"], "tool");
        assert_eq!(
            messages[0]["content"],
            "ERROR: no screen\n[image attached in the following message]"
        );
        assert!(messages[0].get("images").is_none());
        // The spill is ONE user message: marker text names the tool,
        // `images` carries the b64 jpeg (same field user images use).
        assert_eq!(messages[1]["role"], "user");
        assert_eq!(messages[1]["content"], "[tool screen_capture image follows]");
        assert_eq!(messages[1]["images"][0], "AQID");
    }

    #[test]
    fn ollama_parse_emits_complete_tool_calls() {
        // Streamed tool_calls arrive whole — id, name, arguments object.
        let parsed = OllamaProvider::parse_event(
            r#"{"message":{"role":"assistant","content":"","tool_calls":[{"id":"call_abc","function":{"index":0,"name":"clipboard_write","arguments":{"text":"hi"}}}]},"done":false}"#,
        )
        .unwrap();
        assert!(parsed.token.is_none());
        assert!(parsed.usage.is_none());
        assert_eq!(parsed.tool.len(), 1);
        match &parsed.tool[0] {
            ToolStreamEvent::Complete(call) => {
                assert_eq!(call.id, "call_abc");
                assert_eq!(call.name, "clipboard_write");
                assert_eq!(call.arguments["text"], "hi");
            }
            other => panic!("expected ToolStreamEvent::Complete, got {other:?}"),
        }

        // A chunk can carry text AND calls; several calls can share one
        // chunk — each still completes on its own.
        let parsed = OllamaProvider::parse_event(
            r#"{"message":{"content":"On it.","tool_calls":[{"function":{"name":"a","arguments":{}}},{"function":{"name":"b","arguments":{"n":1}}}]},"done":false}"#,
        )
        .unwrap();
        assert_eq!(parsed.token.as_deref(), Some("On it."));
        assert_eq!(parsed.tool.len(), 2);
        // No wire id → synthesized ollama-<name>-<idx> fallback.
        match &parsed.tool[0] {
            ToolStreamEvent::Complete(call) => assert_eq!(call.id, "ollama-a-0"),
            other => panic!("expected ToolStreamEvent::Complete, got {other:?}"),
        }
        match &parsed.tool[1] {
            ToolStreamEvent::Complete(call) => {
                assert_eq!(call.id, "ollama-b-1");
                assert_eq!(call.arguments["n"], 1);
            }
            other => panic!("expected ToolStreamEvent::Complete, got {other:?}"),
        }
    }

    #[test]
    fn ollama_parse_tolerates_string_args_and_skips_nameless_calls() {
        // String-encoded arguments (a runner variant) parse into the
        // arguments object; malformed ones degrade to {}.
        let parsed = OllamaProvider::parse_event(
            r#"{"message":{"tool_calls":[{"function":{"name":"a","arguments":"{\"x\":1}"}},{"function":{"name":"b","arguments":"not json"}},{"function":{"arguments":{}}}]},"done":true}"#,
        )
        .unwrap();
        assert_eq!(parsed.tool.len(), 2);
        match &parsed.tool[0] {
            ToolStreamEvent::Complete(call) => assert_eq!(call.arguments["x"], 1),
            other => panic!("expected ToolStreamEvent::Complete, got {other:?}"),
        }
        match &parsed.tool[1] {
            ToolStreamEvent::Complete(call) => assert_eq!(call.arguments, json!({})),
            other => panic!("expected ToolStreamEvent::Complete, got {other:?}"),
        }
    }

    #[test]
    fn ollama_debug_never_leaks_api_key() {
        let p = OllamaProvider::new(Some("sk-SENTINEL".into()), "llama".into());
        assert!(!format!("{p:?}").contains("sk-SENTINEL"));
    }
}
