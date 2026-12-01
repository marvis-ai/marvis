//! OpenAI adapter — `POST /v1/responses` SSE streaming.

use std::future::Future;
use std::pin::Pin;

use base64::{engine::general_purpose::STANDARD as B64, Engine as _};
use serde_json::{json, Value};

use super::{
    check_status, stream_sse, ChatMessage, ContentPart, LlmError, ParsedLine, Provider,
    StreamReply, TokenUsage, ToolSpec, CONNECT_TIMEOUT, VALIDATE_TIMEOUT,
};

const RESPONSES_URL: &str = "https://api.openai.com/v1/responses";
const MODELS_URL: &str = "https://api.openai.com/v1/models";

/// Chat Completions wire body: `{model, stream, temperature, max_tokens,
/// messages}` with system kept as a message and images as `data:` URLs.
///
/// Shared with `llm::compat` — an OpenAI-compatible endpoint speaks this
/// exact body, so the two adapters differ only in URL and auth rules.
/// `tools` is accepted now but serialized in a later task.
pub(crate) fn chat_request_body(model: &str, msgs: &[ChatMessage], _tools: &[ToolSpec]) -> Value {
    let messages: Vec<Value> = msgs
        .iter()
        .map(|m| {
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
                    // Tool parts serialize in Tasks 2-6 — unreachable
                    // until the agentic loop produces them.
                    ContentPart::ToolCall(_) | ContentPart::ToolResult(_) => {
                        json!({"type": "text", "text": ""})
                    }
                })
                .collect();
            json!({"role": m.role.as_str(), "content": content})
        })
        .collect();
    json!({
        "model": model,
        "stream": true,
        // The terminal `choices: []` chunk then carries `usage` —
        // endpoints that ignore the option simply never send one.
        "stream_options": {"include_usage": true},
        "temperature": 0.7,
        "max_tokens": 2048,
        "messages": messages,
    })
}

/// Responses wire body: `{model, stream, temperature, max_output_tokens,
/// input}`. Text-only messages use a plain string; image-bearing messages
/// use `input_text`/`input_image` parts with JPEGs as `data:` URLs.
/// `tools` is accepted now but serialized in a later task.
pub(crate) fn responses_request_body(
    model: &str,
    msgs: &[ChatMessage],
    _tools: &[ToolSpec],
) -> Value {
    let input: Vec<Value> = msgs
        .iter()
        .map(|m| {
            let has_images = m
                .content
                .iter()
                .any(|p| matches!(p, ContentPart::ImageJpeg(_)));
            let content = if has_images {
                json!(m
                    .content
                    .iter()
                    .map(|p| match p {
                        ContentPart::Text(t) => json!({"type": "input_text", "text": t}),
                        ContentPart::ImageJpeg(bytes) => json!({
                            "type": "input_image",
                            "image_url": format!("data:image/jpeg;base64,{}", B64.encode(bytes))
                        }),
                        // Tool parts serialize in Tasks 2-6 — unreachable
                        // until the agentic loop produces them.
                        ContentPart::ToolCall(_) | ContentPart::ToolResult(_) => {
                            json!({"type": "input_text", "text": ""})
                        }
                    })
                    .collect::<Vec<_>>())
            } else {
                json!(m
                    .content
                    .iter()
                    .filter_map(|p| match p {
                        ContentPart::Text(t) => Some(t.as_str()),
                        ContentPart::ImageJpeg(_) => None,
                        // Tool parts serialize in Tasks 2-6.
                        ContentPart::ToolCall(_) | ContentPart::ToolResult(_) => None,
                    })
                    .collect::<String>())
            };
            json!({"type": "message", "role": m.role.as_str(), "content": content})
        })
        .collect();
    json!({
        "model": model,
        "stream": true,
        "temperature": 0.7,
        "max_output_tokens": 2048,
        "input": input,
    })
}

/// One Chat Completions SSE line → a token and/or a usage report
/// (`include_usage` sends a terminal `choices: []` chunk carrying `usage`).
/// Kept for compatible endpoints that only implement the legacy wire format.
pub(crate) fn parse_chat_event(line: &str) -> Result<ParsedLine, LlmError> {
    let Some(data) = line.strip_prefix("data:") else {
        return Ok(ParsedLine::NONE);
    };
    let data = data.trim_start();
    if data.is_empty() || data == "[DONE]" {
        return Ok(ParsedLine::NONE);
    }
    let v: Value = serde_json::from_str(data).map_err(|e| super::malformed_stream("openai", e))?;
    if let Some(err) = v.get("error") {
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
        tool: vec![],
    })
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
    use crate::llm::Role;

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

    #[test]
    fn openai_debug_never_leaks_api_key() {
        let p = OpenAiProvider::new(Some("sk-SENTINEL".into()), "gpt-4o".into());
        assert!(!format!("{p:?}").contains("sk-SENTINEL"));
    }
}
