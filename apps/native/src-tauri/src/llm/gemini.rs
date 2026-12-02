//! Gemini adapter — `POST :streamGenerateContent?alt=sse` SSE streaming.
//!
//! The API key travels in the `x-goog-api-key` header — never as a `?key=`
//! query param, because `reqwest::Error`'s Display embeds the request URL
//! and would leak the key into `LlmError::Network` (and from there, logs).

use std::future::Future;
use std::pin::Pin;

use base64::{engine::general_purpose::STANDARD as B64, Engine as _};
use serde_json::{json, Value};

use super::{
    check_status, stream_sse, ChatMessage, ContentPart, LlmError, ParsedLine, Provider, Role,
    StreamReply, TokenUsage, ToolCall, ToolResult, ToolSpec, ToolStreamEvent, CONNECT_TIMEOUT,
    VALIDATE_TIMEOUT,
};

const MODELS_URL: &str = "https://generativelanguage.googleapis.com/v1beta/models";

/// `api_key` is `None` when the keystore has no entry for this provider;
/// `client` carries only a connect timeout — streamed bodies run unbounded.
pub struct GeminiProvider {
    api_key: Option<String>,
    model: String,
    client: reqwest::Client,
}

impl GeminiProvider {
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
    /// A chunk can carry several parts — their text concatenates and
    /// each `functionCall` part yields a `Complete` event (the whole
    /// call arrives at once: name + args object, no argument deltas).
    /// `data:` payloads carrying an `error` field (and malformed `data:`
    /// JSON) abort via `Err`.
    pub(crate) fn parse_event(line: &str) -> Result<ParsedLine, LlmError> {
        let Some(data) = line.strip_prefix("data:") else {
            return Ok(ParsedLine::NONE);
        };
        let data = data.trim_start();
        if data.is_empty() {
            return Ok(ParsedLine::NONE);
        }
        let v: Value =
            serde_json::from_str(data).map_err(|e| super::malformed_stream("gemini", e))?;
        if let Some(err) = v.get("error") {
            return Err(super::stream_error(err));
        }
        let mut text = String::new();
        let mut tool = Vec::new();
        if let Some(parts) = v["candidates"][0]["content"]["parts"].as_array() {
            for p in parts {
                if let Some(t) = p["text"].as_str() {
                    text.push_str(t);
                }
                if let Some(call) = p.get("functionCall").filter(|c| c.is_object()) {
                    let name = call["name"].as_str().unwrap_or_default();
                    tool.push(ToolStreamEvent::Complete(ToolCall {
                        // Gemini sends no call ids — the synthesized id
                        // only needs to round-trip through our
                        // ToolResult bookkeeping; functionResponse
                        // matches on `name`.
                        id: format!("gemini-{name}"),
                        name: name.to_string(),
                        // args is a Struct per the API — a missing or
                        // non-object value degrades to `{}` like the
                        // other adapters' malformed-args path.
                        arguments: call
                            .get("args")
                            .filter(|a| a.is_object())
                            .cloned()
                            .unwrap_or_else(|| json!({})),
                    }));
                }
            }
        }
        Ok(ParsedLine {
            token: (!text.is_empty()).then_some(text),
            usage: v.get("usageMetadata").map(|u| TokenUsage {
                input: u["promptTokenCount"].as_u64(),
                output: u["candidatesTokenCount"].as_u64(),
            }),
            tool,
        })
    }

    /// Test seam per the task brief — same decode as [`Self::parse_event`]
    /// but errors collapse to `None`.
    #[allow(dead_code)] // test-only seam
    pub fn parse_stream_line(line: &str) -> Option<String> {
        Self::parse_event(line).ok().and_then(|p| p.token)
    }

    /// The model lives in the URL path; the key NEVER does — see module
    /// docs. `?alt=sse` is the only query param.
    fn stream_url(&self) -> String {
        format!("{MODELS_URL}/{}:streamGenerateContent?alt=sse", self.model)
    }

    /// Wire body: `{system_instruction?, contents, tools?}` — system
    /// text goes to `system_instruction.parts`, the assistant role is
    /// `"model"`, and `Role::Tool` rides a `"user"` turn (Gemini has no
    /// tool role — `functionResponse` parts answer the model's
    /// `functionCall` turn). `tools` serializes as ONE
    /// `function_declarations` wrapper holding every spec — Gemini's
    /// `tools` is a repeated `Tool` and its declarations a repeated
    /// field, so a single entry keeps declaration order stable. The
    /// `tools` key stays absent entirely when the caller advertises
    /// none.
    fn request_body(&self, msgs: &[ChatMessage], tools: &[ToolSpec]) -> Value {
        let system: Vec<&str> = msgs
            .iter()
            .filter(|m| m.role == Role::System)
            .flat_map(|m| {
                m.content.iter().filter_map(|p| match p {
                    ContentPart::Text(t) => Some(t.as_str()),
                    _ => None,
                })
            })
            .collect();
        let contents: Vec<Value> = msgs
            .iter()
            .filter(|m| m.role != Role::System)
            .map(|m| {
                let role = match m.role {
                    Role::Assistant => "model",
                    // Gemini roles are only "user"/"model" — tool-result
                    // (functionResponse) parts ride a user turn. System
                    // messages are filtered out above.
                    _ => "user",
                };
                json!({"role": role, "parts": content_parts(m)})
            })
            .collect();
        let mut body = json!({"contents": contents});
        if !system.is_empty() {
            body["system_instruction"] = json!({
                "parts": system.iter().map(|t| json!({"text": t})).collect::<Vec<_>>()
            });
        }
        if !tools.is_empty() {
            body["tools"] = json!([{
                "function_declarations": tools
                    .iter()
                    .map(|t| json!({
                        "name": t.name,
                        "description": t.description,
                        "parameters": gemini_schema(&t.parameters),
                    }))
                    .collect::<Vec<_>>()
            }]);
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
            .post(self.stream_url())
            .header("x-goog-api-key", key)
            .json(&self.request_body(msgs, tools));
        stream_sse(req, Self::parse_event, on_token).await
    }

    async fn validate_inner(&self) -> Result<(), LlmError> {
        let key = self.api_key.as_deref().ok_or(LlmError::Auth)?;
        let req = self
            .client
            .get(MODELS_URL)
            .header("x-goog-api-key", key)
            .timeout(VALIDATE_TIMEOUT);
        check_status(req.send().await?).await?;
        Ok(())
    }
}

/// One non-system ChatMessage → its Gemini `parts` array. The model
/// role maps `ToolCall` parts to `functionCall`; every other role
/// (user AND tool — Gemini has no tool role, `functionResponse` parts
/// ride a user turn) shares [`part_parts`].
fn content_parts(m: &ChatMessage) -> Vec<Value> {
    if m.role == Role::Assistant {
        return m
            .content
            .iter()
            .filter_map(|p| match p {
                ContentPart::Text(t) => Some(text_part(t)),
                ContentPart::ToolCall(c) => Some(function_call_part(c)),
                // Assistant content is text/functionCall only — images
                // and tool results have no valid part in a model turn.
                _ => None,
            })
            .collect();
    }
    m.content.iter().flat_map(part_parts).collect()
}

/// Per-part mapping for non-assistant positions — every ContentPart
/// keeps a native Gemini part shape (a misplaced tool part fails loudly
/// at the API rather than silently dropping, same rule as the other
/// adapters). A `ToolResult` emits its `functionResponse` part and, when
/// the result carries a spilled JPEG (screen_capture), an `inline_data`
/// sibling right after it — `functionResponse.response` is a JSON
/// Struct and can't carry binary, so the image rides beside it in the
/// same user turn.
fn part_parts(p: &ContentPart) -> Vec<Value> {
    match p {
        ContentPart::Text(t) => vec![text_part(t)],
        ContentPart::ImageJpeg(b) => vec![inline_data_part(b)],
        ContentPart::ToolCall(c) => vec![function_call_part(c)],
        ContentPart::ToolResult(r) => {
            let mut parts = vec![function_response_part(r)];
            if let Some(jpeg) = &r.image_jpeg {
                parts.push(inline_data_part(jpeg));
            }
            parts
        }
    }
}

fn text_part(text: &str) -> Value {
    json!({"text": text})
}

/// JPEG bytes → Gemini's base64 `inline_data` part — the single
/// encoding path for user images AND spilled tool-result images.
fn inline_data_part(jpeg: &[u8]) -> Value {
    json!({
        "inline_data": {
            "mime_type": "image/jpeg",
            "data": B64.encode(jpeg),
        },
    })
}

/// Model-position `functionCall` part — `args` is the arguments object
/// verbatim (Gemini's `FunctionCall.args` is a Struct).
fn function_call_part(call: &ToolCall) -> Value {
    json!({
        "functionCall": {
            "name": call.name,
            "args": call.arguments,
        },
    })
}

/// User-position `functionResponse` part answering a `functionCall` —
/// `name` is the correlation key (Gemini sends no call ids, so the
/// synthesized `gemini-<name>` id never reaches the wire). Its
/// `response` is a free-form Struct with NO error channel, so a failed
/// result degrades to an `"ERROR: …"` result string — the simplest
/// honest mapping; the model reads it as a failed call.
fn function_response_part(result: &ToolResult) -> Value {
    let result_text = if result.is_error {
        format!("ERROR: {}", result.content)
    } else {
        result.content.clone()
    };
    json!({
        "functionResponse": {
            "name": result.name,
            "response": {"result": result_text},
        },
    })
}

/// JSON Schema → Gemini's Schema subset: UPPERCASE type names, the
/// kept keys (`description`/`nullable`/`required` verbatim,
/// `properties`/`items` recursed), and every other key dropped — an
/// unknown key fails the whole request with a 400, while a dropped
/// constraint (`enum`, `format`, `additionalProperties`, …) just
/// loosens validation.
fn gemini_schema(schema: &Value) -> Value {
    let mut out = serde_json::Map::new();
    let Some(obj) = schema.as_object() else {
        return Value::Object(out);
    };
    if let Some(t) = obj
        .get("type")
        .and_then(Value::as_str)
        .and_then(gemini_type_name)
    {
        out.insert("type".into(), json!(t));
    }
    for key in ["description", "nullable", "required"] {
        if let Some(v) = obj.get(key) {
            out.insert(key.to_string(), v.clone());
        }
    }
    if let Some(props) = obj.get("properties").and_then(Value::as_object) {
        out.insert(
            "properties".into(),
            Value::Object(
                props
                    .iter()
                    .map(|(k, v)| (k.clone(), gemini_schema(v)))
                    .collect(),
            ),
        );
    }
    if let Some(items) = obj.get("items") {
        out.insert("items".into(), gemini_schema(items));
    }
    Value::Object(out)
}

/// JSON Schema type → Gemini's uppercase enum; anything outside the six
/// known types drops the `type` key entirely (see [`gemini_schema`]).
fn gemini_type_name(t: &str) -> Option<&'static str> {
    Some(match t {
        "object" => "OBJECT",
        "string" => "STRING",
        "number" => "NUMBER",
        "integer" => "INTEGER",
        "boolean" => "BOOLEAN",
        "array" => "ARRAY",
        _ => return None,
    })
}

impl std::fmt::Debug for GeminiProvider {
    /// `api_key` is redacted — secrets never reach logs (same rule as
    /// `keystore::Keyring`).
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GeminiProvider")
            .field("api_key", &self.api_key.as_ref().map(|_| "…"))
            .field("model", &self.model)
            .field("client", &self.client)
            .finish()
    }
}

impl Provider for GeminiProvider {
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
    fn gemini_parses_candidate_parts() {
        assert_eq!(
            GeminiProvider::parse_stream_line(
                r#"data: {"candidates":[{"content":{"parts":[{"text":"Yo"}]}}]}"#
            ),
            Some("Yo".into())
        );
    }

    #[test]
    fn gemini_reads_usage_metadata() {
        // `usageMetadata` can ride the same chunk as candidate text.
        let parsed = GeminiProvider::parse_event(
            r#"data: {"candidates":[{"content":{"parts":[{"text":"Yo"}]}}],"usageMetadata":{"promptTokenCount":11,"candidatesTokenCount":4}}"#,
        )
        .unwrap();
        assert_eq!(parsed.token.as_deref(), Some("Yo"));
        assert_eq!(parsed.usage.unwrap().input, Some(11));
        assert_eq!(parsed.usage.unwrap().output, Some(4));
    }

    #[test]
    fn gemini_skips_metadata_and_empty_chunks() {
        // usageMetadata-only trailing chunks and promptFeedback carry no
        // candidate text.
        assert_eq!(
            GeminiProvider::parse_stream_line(r#"data: {"usageMetadata":{"totalTokenCount":10}}"#),
            None
        );
        assert_eq!(GeminiProvider::parse_stream_line("data:"), None);
        assert_eq!(GeminiProvider::parse_stream_line(": keepalive"), None);
    }

    #[test]
    fn gemini_error_event_aborts_via_parse_event() {
        let err = GeminiProvider::parse_event(
            r#"data: {"error":{"code":400,"message":"bad request","status":"INVALID_ARGUMENT"}}"#,
        )
        .unwrap_err();
        assert!(matches!(err, LlmError::Http { status: 400, .. }), "{err:?}");
    }

    #[test]
    fn gemini_system_maps_to_system_instruction_and_model_role() {
        // Gemini takes system text in `system_instruction.parts`, and its
        // assistant role is "model" — not "assistant".
        let p = GeminiProvider::new(None, "gemini-2.0-flash".into());
        let body = p.request_body(
            &[
                ChatMessage::text(Role::System, "be brief"),
                ChatMessage::text(Role::User, "hi"),
                ChatMessage::text(Role::Assistant, "hello"),
            ],
            &[],
        );
        assert_eq!(body["system_instruction"]["parts"][0]["text"], "be brief");
        let roles: Vec<&str> = body["contents"]
            .as_array()
            .unwrap()
            .iter()
            .map(|c| c["role"].as_str().unwrap())
            .collect();
        assert_eq!(roles, ["user", "model"]);
    }

    #[test]
    fn gemini_body_encodes_images_as_inline_data() {
        let p = GeminiProvider::new(None, "gemini-2.0-flash".into());
        let body = p.request_body(&[ChatMessage::user_with_image("see", vec![1, 2, 3])], &[]);
        assert_eq!(
            body["contents"][0]["parts"][1]["inline_data"],
            serde_json::json!({"mime_type": "image/jpeg", "data": "AQID"})
        );
    }

    #[test]
    fn gemini_schema_uppercases_types_and_keeps_the_supported_subset() {
        let schema = json!({
            "type": "object",
            "description": "the args",
            "nullable": true,
            "properties": {
                "text": {"type": "string", "description": "what to write"},
                "count": {"type": "integer"},
                "ratio": {"type": "number"},
                "flag": {"type": "boolean"},
                "tags": {"type": "array", "items": {"type": "string"}},
            },
            "required": ["text"],
            // Outside Gemini's subset — dropped, not passed through.
            "enum": ["a", "b"],
            "additionalProperties": false,
        });
        let out = gemini_schema(&schema);
        assert_eq!(out["type"], "OBJECT");
        assert_eq!(out["description"], "the args");
        assert_eq!(out["nullable"], true);
        assert_eq!(out["required"], json!(["text"]));
        assert_eq!(out["properties"]["text"]["type"], "STRING");
        assert_eq!(out["properties"]["count"]["type"], "INTEGER");
        assert_eq!(out["properties"]["ratio"]["type"], "NUMBER");
        assert_eq!(out["properties"]["flag"]["type"], "BOOLEAN");
        assert_eq!(out["properties"]["tags"]["type"], "ARRAY");
        assert_eq!(out["properties"]["tags"]["items"]["type"], "STRING");
        assert!(out.get("enum").is_none());
        assert!(out.get("additionalProperties").is_none());
        // An unmapped type name drops the key rather than emit an
        // invalid enum value; a non-object schema degrades to {}.
        assert!(gemini_schema(&json!({"type": "uuid"}))
            .get("type")
            .is_none());
        assert_eq!(gemini_schema(&json!("not a schema")), json!({}));
    }

    fn tool_spec() -> ToolSpec {
        ToolSpec {
            name: "clipboard_write".into(),
            description: "Write text to the clipboard".into(),
            parameters: json!({"type":"object","properties":{"text":{"type":"string"}}}),
        }
    }

    #[test]
    fn gemini_body_advertises_tools_as_one_function_declarations_entry() {
        let p = GeminiProvider::new(None, "gemini-2.0-flash".into());
        // Empty tools → the key stays absent entirely.
        let body = p.request_body(&[ChatMessage::text(Role::User, "hi")], &[]);
        assert!(body.get("tools").is_none());

        let body = p.request_body(&[ChatMessage::text(Role::User, "hi")], &[tool_spec()]);
        // ONE wrapper entry holds every declaration.
        let tools = body["tools"].as_array().unwrap();
        assert_eq!(tools.len(), 1);
        let decls = tools[0]["function_declarations"].as_array().unwrap();
        assert_eq!(decls.len(), 1);
        assert_eq!(decls[0]["name"], "clipboard_write");
        assert_eq!(decls[0]["description"], "Write text to the clipboard");
        // parameters went through gemini_schema — uppercase types.
        assert_eq!(decls[0]["parameters"]["type"], "OBJECT");
        assert_eq!(
            decls[0]["parameters"]["properties"]["text"]["type"],
            "STRING"
        );
    }

    #[test]
    fn gemini_body_serializes_tool_turns() {
        let p = GeminiProvider::new(None, "gemini-2.0-flash".into());
        let msgs = vec![
            ChatMessage::text(Role::User, "copy this"),
            ChatMessage {
                role: Role::Assistant,
                content: vec![
                    ContentPart::Text("On it.".into()),
                    ContentPart::ToolCall(ToolCall {
                        id: "gemini-clipboard_write".into(),
                        name: "clipboard_write".into(),
                        arguments: json!({"text": "x"}),
                    }),
                ],
            },
            ChatMessage::tool_results(vec![ToolResult {
                call_id: "gemini-clipboard_write".into(),
                name: "clipboard_write".into(),
                content: "ok".into(),
                is_error: false,
                image_jpeg: None,
            }]),
        ];
        let body = p.request_body(&msgs, &[]);
        let contents = body["contents"].as_array().unwrap();
        assert_eq!(contents.len(), 3);
        // Assistant ("model"): preamble text + functionCall part carrying
        // the arguments object inline as `args`.
        assert_eq!(contents[1]["role"], "model");
        assert_eq!(
            contents[1]["parts"],
            json!([
                {"text": "On it."},
                {"functionCall": {"name": "clipboard_write", "args": {"text": "x"}}},
            ])
        );
        // Role::Tool → a USER turn whose functionResponse part answers
        // the functionCall — name is the correlation key (no call ids).
        assert_eq!(contents[2]["role"], "user");
        assert_eq!(
            contents[2]["parts"],
            json!([{"functionResponse": {"name": "clipboard_write",
                   "response": {"result": "ok"}}}])
        );
    }

    #[test]
    fn gemini_body_encodes_tool_errors_and_spills_result_images() {
        let p = GeminiProvider::new(None, "gemini-2.0-flash".into());
        // A failed screen_capture: functionResponse has no error channel,
        // so is_error degrades to an "ERROR: …" result string, and the
        // spilled JPEG rides as an inline_data sibling in the same turn.
        let msgs = vec![ChatMessage {
            role: Role::Tool,
            content: vec![ContentPart::ToolResult(ToolResult {
                call_id: "gemini-screen_capture".into(),
                name: "screen_capture".into(),
                content: "no screen".into(),
                is_error: true,
                image_jpeg: Some(vec![1, 2, 3]),
            })],
        }];
        let body = p.request_body(&msgs, &[]);
        assert_eq!(body["contents"][0]["role"], "user");
        let parts = body["contents"][0]["parts"].as_array().unwrap();
        assert_eq!(parts.len(), 2);
        assert_eq!(
            parts[0]["functionResponse"]["response"]["result"],
            "ERROR: no screen"
        );
        assert_eq!(
            parts[1]["inline_data"],
            json!({"mime_type": "image/jpeg", "data": "AQID"})
        );
    }

    #[test]
    fn gemini_parse_emits_complete_tool_call() {
        let parsed = GeminiProvider::parse_event(
            r#"data: {"candidates":[{"content":{"role":"model","parts":[{"functionCall":{"name":"clipboard_write","args":{"text":"hi"}}}]}}]}"#,
        )
        .unwrap();
        assert!(parsed.token.is_none());
        assert!(parsed.usage.is_none());
        assert_eq!(parsed.tool.len(), 1);
        match &parsed.tool[0] {
            ToolStreamEvent::Complete(call) => {
                // No provider call id — synthesized as gemini-<name>.
                assert_eq!(call.id, "gemini-clipboard_write");
                assert_eq!(call.name, "clipboard_write");
                assert_eq!(call.arguments["text"], "hi");
            }
            other => panic!("expected ToolStreamEvent::Complete, got {other:?}"),
        }

        // Text parts in the same chunk still tokenize alongside the call.
        let parsed = GeminiProvider::parse_event(
            r#"data: {"candidates":[{"content":{"parts":[{"text":"On it."},{"functionCall":{"name":"x","args":{}}}]}}]}"#,
        )
        .unwrap();
        assert_eq!(parsed.token.as_deref(), Some("On it."));
        assert_eq!(parsed.tool.len(), 1);

        // Missing/malformed args degrade to {} — the call still completes.
        let parsed = GeminiProvider::parse_event(
            r#"data: {"candidates":[{"content":{"parts":[{"functionCall":{"name":"x"}}]}}]}"#,
        )
        .unwrap();
        match &parsed.tool[0] {
            ToolStreamEvent::Complete(call) => assert_eq!(call.arguments, json!({})),
            other => panic!("expected ToolStreamEvent::Complete, got {other:?}"),
        }
    }

    #[test]
    fn gemini_debug_never_leaks_api_key() {
        let p = GeminiProvider::new(Some("sk-SENTINEL".into()), "gemini".into());
        assert!(!format!("{p:?}").contains("sk-SENTINEL"));
    }
}
