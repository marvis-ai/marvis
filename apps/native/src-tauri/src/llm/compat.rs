//! OpenAI-compatible adapter — any endpoint that speaks the OpenAI
//! Responses or Chat Completions API (Groq, Together, vLLM, LM Studio, …).
//! OpenRouter was once in this list; it is now a first-class provider built
//! on this same client — [`CompatProvider::openrouter`] pins the base URL,
//! pins Responses mode, makes the key required, and sends the `X-Title`
//! attribution header.
//!
//! It differs from the hosted OpenAI adapter in exactly three ways, which
//! is why it is a separate provider rather than a flag on that one:
//!
//! 1. **URLs come from config.** `{base}/responses` or
//!    `{base}/chat/completions` (chosen by `compat.api_mode`) plus
//!    `{base}/models`, where `base` is `config.compat.base_url`.
//! 2. **The key is optional.** A local endpoint (vLLM, LM Studio, Ollama's
//!    OpenAI shim) usually has no auth, so a missing key sends an
//!    unauthenticated request instead of failing with `Auth`.
//! 3. **`/models` is advisory.** Plenty of compatible servers don't
//!    implement it; a 404/405 there proves the endpoint is reachable and
//!    counts as a successful `validate`, so a working server can't be
//!    rejected over a listing route it never claimed to serve.
//!
//! The request bodies and SSE token parsers are reused verbatim from
//! `llm::openai` — the wire formats are the whole point of "compatible".

use std::future::Future;
use std::pin::Pin;

use super::openai::{
    chat_request_body, parse_chat_event, parse_responses_event, responses_request_body,
};
use super::{
    ChatMessage, LlmError, Provider, StreamReply, ToolSpec, CONNECT_TIMEOUT, VALIDATE_TIMEOUT,
};

/// Statuses on `{base}/models` that mean "reachable, but no listing here".
const MODELS_OPTIONAL_STATUSES: [u16; 2] = [404, 405];

/// OpenRouter's OpenAI-compatible API root — fixed for the first-class
/// `ProviderKind::OpenRouter`, never user-configurable.
pub const OPENROUTER_BASE_URL: &str = "https://openrouter.ai/api/v1";

/// Which OpenAI wire API a compatible endpoint uses. `Auto` prefers the
/// Responses API and may fall back to Chat Completions only when the
/// initial Responses HTTP response says the route/API is unsupported.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CompatApiMode {
    Auto,
    Responses,
    Chat,
}

impl CompatApiMode {
    /// Config-file normalization: unknown or empty values mean `auto` so a
    /// hand-edited typo can't strand a working endpoint.
    pub fn from_config(raw: &str) -> Self {
        match raw.trim() {
            "responses" => Self::Responses,
            "chat" => Self::Chat,
            _ => Self::Auto,
        }
    }

    /// The canonical config-file spelling.
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Responses => "responses",
            Self::Chat => "chat",
        }
    }
}

pub struct CompatProvider {
    api_key: Option<String>,
    model: String,
    /// `config.compat.base_url`, trailing slashes trimmed. Empty means the
    /// user hasn't configured an endpoint yet → [`LlmError::NoEndpoint`].
    base_url: String,
    /// Responses/Chat routing for this endpoint. OpenRouter pins this to
    /// Responses; generic endpoints take `config.compat.api_mode`.
    api_mode: CompatApiMode,
    /// When set, a missing/empty key fails preflight with
    /// [`LlmError::Auth`] — hosted compatible endpoints (OpenRouter) want
    /// this instead of the generic adapter's open-endpoint leniency.
    require_key: bool,
    /// Sent as `X-Title` on every request — OpenRouter's app-attribution
    /// header. `None` for generic endpoints.
    app_title: Option<&'static str>,
    client: reqwest::Client,
}

impl CompatProvider {
    pub fn new(
        api_key: Option<String>,
        model: String,
        base_url: Option<String>,
        api_mode: CompatApiMode,
    ) -> Self {
        Self {
            api_key,
            model,
            base_url: normalize_base_url(base_url.as_deref().unwrap_or_default()),
            api_mode,
            require_key: false,
            app_title: None,
            client: reqwest::Client::builder()
                .connect_timeout(CONNECT_TIMEOUT)
                .build()
                .expect("reqwest client builder failed"),
        }
    }

    /// OpenRouter — the hosted compatible provider. It speaks the Responses
    /// API only; the endpoint is fixed, `sk-or-…` is required, and requests
    /// identify as Marvis via `X-Title` (OpenRouter's app-attribution header).
    pub fn openrouter(api_key: Option<String>, model: String) -> Self {
        Self {
            require_key: true,
            app_title: Some("Marvis"),
            ..Self::new(
                api_key,
                model,
                Some(OPENROUTER_BASE_URL.to_string()),
                CompatApiMode::Responses,
            )
        }
    }

    /// `{base}/path`, or [`LlmError::NoEndpoint`] when no base is set.
    fn url(&self, path: &str) -> Result<String, LlmError> {
        if self.base_url.is_empty() {
            return Err(LlmError::NoEndpoint);
        }
        Ok(format!("{}/{path}", self.base_url))
    }

    /// Fail-fast gate before any request is built: a missing endpoint is
    /// a config error, a missing key on a `require_key` provider is auth.
    fn preflight(&self) -> Result<(), LlmError> {
        if self.base_url.is_empty() {
            return Err(LlmError::NoEndpoint);
        }
        if self.require_key && self.api_key.as_deref().is_none_or(str::is_empty) {
            return Err(LlmError::Auth);
        }
        Ok(())
    }

    /// Bearer auth only when a key exists — an open endpoint is valid —
    /// plus `X-Title` when this is a named hosted provider.
    fn authed(&self, req: reqwest::RequestBuilder) -> reqwest::RequestBuilder {
        let req = match self.app_title {
            Some(title) => req.header("X-Title", title),
            None => req,
        };
        match self.api_key.as_deref() {
            Some(key) if !key.is_empty() => req.bearer_auth(key),
            _ => req,
        }
    }

    async fn stream_responses(
        &self,
        msgs: &[ChatMessage],
        tools: &[ToolSpec],
        on_token: &mut (dyn FnMut(&str) + Send),
        allow_fallback: bool,
    ) -> Result<StreamReply, LlmError> {
        self.preflight()?;
        let req = self
            .authed(self.client.post(self.url("responses")?))
            .json(&responses_request_body(&self.model, msgs, tools));
        if !allow_fallback {
            return super::stream_sse(req, parse_responses_event, on_token).await;
        }

        let resp = req.send().await?;
        let resp = match super::check_status(resp).await {
            Ok(resp) => resp,
            Err(err) if responses_unsupported(&err) => {
                return self.stream_legacy_chat(msgs, tools, on_token).await;
            }
            Err(err) => return Err(err),
        };
        super::stream_sse_response(resp, parse_responses_event, on_token).await
    }

    async fn stream_legacy_chat(
        &self,
        msgs: &[ChatMessage],
        tools: &[ToolSpec],
        on_token: &mut (dyn FnMut(&str) + Send),
    ) -> Result<StreamReply, LlmError> {
        self.preflight()?;
        let req = self
            .authed(self.client.post(self.url("chat/completions")?))
            .json(&chat_request_body(&self.model, msgs, tools));
        super::stream_sse(req, parse_chat_event, on_token).await
    }

    async fn stream_chat_inner(
        &self,
        msgs: &[ChatMessage],
        tools: &[ToolSpec],
        on_token: &mut (dyn FnMut(&str) + Send),
    ) -> Result<StreamReply, LlmError> {
        match self.api_mode {
            CompatApiMode::Chat => self.stream_legacy_chat(msgs, tools, on_token).await,
            CompatApiMode::Responses => self.stream_responses(msgs, tools, on_token, false).await,
            CompatApiMode::Auto => self.stream_responses(msgs, tools, on_token, true).await,
        }
    }

    async fn validate_inner(&self) -> Result<(), LlmError> {
        self.preflight()?;
        let req = self
            .authed(self.client.get(self.url("models")?))
            .timeout(VALIDATE_TIMEOUT);
        match super::check_status(req.send().await?).await {
            Ok(_) => Ok(()),
            // Reachable but no model listing — see the module note.
            Err(LlmError::Http { status, .. }) if MODELS_OPTIONAL_STATUSES.contains(&status) => {
                Ok(())
            }
            Err(e) => Err(e),
        }
    }
}

/// True only when an initial Responses HTTP response means the endpoint
/// doesn't expose that route/API. Model, auth, validation, and streaming
/// failures are not fallback signals.
fn responses_unsupported(err: &LlmError) -> bool {
    let LlmError::Http { status, message } = err else {
        return false;
    };
    if matches!(*status, 404 | 405 | 501) {
        return true;
    }
    if !matches!(*status, 400 | 422) {
        return false;
    }
    let message = message.to_lowercase();
    [
        "unknown endpoint",
        "not implemented",
        "no route",
        "cannot post",
        "/responses",
        "responses api",
        "route not found",
    ]
    .iter()
    .any(|needle| message.contains(needle))
}

impl std::fmt::Debug for CompatProvider {
    /// `api_key` is redacted — secrets never reach logs.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CompatProvider")
            .field("api_key", &self.api_key.as_ref().map(|_| "…"))
            .field("model", &self.model)
            .field("base_url", &self.base_url)
            .field("api_mode", &self.api_mode.as_str())
            .field("app_title", &self.app_title)
            .finish()
    }
}

impl Provider for CompatProvider {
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

/// Trim whitespace and trailing slashes so `url()` can always join with a
/// single separator. Validation of the scheme happens in `config_set`.
pub fn normalize_base_url(raw: &str) -> String {
    raw.trim().trim_end_matches('/').to_string()
}

/// `true` when `raw` is an absolute `http(s)://` URL with a host — the
/// only shape `config.compat.base_url` accepts (DESIGN.md §6).
pub fn is_valid_base_url(raw: &str) -> bool {
    let trimmed = raw.trim();
    // Schemes are case-insensitive; the rest of the URL is not, so only
    // the prefix is folded.
    let scheme_len = ["https://", "http://"]
        .into_iter()
        .find(|s| trimmed.len() >= s.len() && trimmed[..s.len()].eq_ignore_ascii_case(s))
        .map(str::len);
    let Some(scheme_len) = scheme_len else {
        return false;
    };
    // A host must exist before the first `/`, `?` or `#`.
    !trimmed[scheme_len..]
        .split(['/', '?', '#'])
        .next()
        .unwrap_or_default()
        .is_empty()
}

/// `GET {base}/models` → `data[].id`. Any failure (unreachable, no
/// listing route, unexpected body) maps to an empty list — the model
/// field is free text for compatible endpoints, so an empty dropdown is a
/// valid outcome rather than an error.
pub async fn list_models(base_url: &str, api_key: Option<String>) -> Vec<String> {
    let base = normalize_base_url(base_url);
    if base.is_empty() {
        return Vec::new();
    }
    let Ok(client) = reqwest::Client::builder()
        .connect_timeout(CONNECT_TIMEOUT)
        .timeout(VALIDATE_TIMEOUT)
        .build()
    else {
        return Vec::new();
    };
    let mut req = client.get(format!("{base}/models"));
    if let Some(key) = api_key.filter(|k| !k.is_empty()) {
        req = req.bearer_auth(key);
    }
    let Ok(resp) = req.send().await else {
        return Vec::new();
    };
    if !resp.status().is_success() {
        return Vec::new();
    }
    let Ok(body) = resp.json::<serde_json::Value>().await else {
        return Vec::new();
    };
    body["data"]
        .as_array()
        .map(|models| {
            models
                .iter()
                .filter_map(|m| m["id"].as_str().map(String::from))
                .collect()
        })
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::llm::Role;
    use std::time::Duration;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    #[derive(Debug)]
    struct RecordedRequest {
        path: String,
        body: String,
    }

    #[derive(Clone, Copy)]
    enum ResponsesFixture {
        NotFound,
        StreamError,
        Success,
    }

    /// Read one HTTP request head and fixed-length body before the server
    /// answers. Besides avoiding unread-body reset behavior, recording both
    /// halves lets the mode tests prove which wire API each request used.
    async fn read_request(sock: &mut tokio::net::TcpStream) -> Option<(String, String)> {
        let mut head = Vec::new();
        let mut byte = [0u8; 1];
        while !head.ends_with(b"\r\n\r\n") {
            if sock.read(&mut byte).await.ok()? == 0 {
                return None;
            }
            head.push(byte[0]);
        }
        let head = String::from_utf8_lossy(&head).into_owned();
        let path = head.split_whitespace().nth(1)?.to_string();
        let content_length = head
            .to_lowercase()
            .split("\r\n")
            .find_map(|line| line.strip_prefix("content-length:"))
            .and_then(|value| value.trim().parse::<usize>().ok())
            .unwrap_or(0);
        let mut body = vec![0u8; content_length];
        sock.read_exact(&mut body).await.ok()?;
        Some((path, String::from_utf8_lossy(&body).into_owned()))
    }

    fn http_response(status: &str, content_type: &str, body: &str) -> String {
        format!(
            "HTTP/1.1 {status}\r\ncontent-type: {content_type}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{}",
            body.len(),
            body
        )
    }

    fn response_for_path(path: &str, responses_fixture: ResponsesFixture) -> String {
        match (path, responses_fixture) {
            ("/responses", ResponsesFixture::NotFound) => {
                http_response("404 Not Found", "text/plain", "not found")
            }
            ("/responses", ResponsesFixture::StreamError) => {
                let body = concat!(
                    "data: {\"type\":\"response.output_text.delta\",\"delta\":\"Hi\"}\n\n",
                    "data: {\"type\":\"error\",\"message\":\"boom\",\"code\":\"server_error\"}\n\n"
                );
                http_response("200 OK", "text/event-stream", body)
            }
            ("/responses", ResponsesFixture::Success) => {
                // `response.content_part.delta` is OpenRouter's documented
                // alternative dialect of the canonical output-text event.
                let body = concat!(
                    "data: {\"type\":\"response.content_part.delta\",\"delta\":\"He\"}\n\n",
                    "data: {\"type\":\"response.content_part.delta\",\"delta\":\"y\"}\n\n",
                    "data: {\"type\":\"response.completed\",\"response\":{\"usage\":{\"input_tokens\":11,\"output_tokens\":2}}}\n\n",
                    "data: [DONE]\n\n"
                );
                http_response("200 OK", "text/event-stream", body)
            }
            ("/chat/completions", _) => {
                let body = concat!(
                    "data: {\"choices\":[{\"delta\":{\"content\":\"He\"}}]}\n\n",
                    "data: {\"choices\":[{\"delta\":{\"content\":\"y\"}}]}\n\n",
                    "data: [DONE]\n\n"
                );
                http_response("200 OK", "text/event-stream", body)
            }
            _ => http_response("500 Internal Server Error", "text/plain", "unexpected path"),
        }
    }

    /// Local mode-routing server: every request is recorded before the
    /// response is written, `/responses` uses the selected fixture, and
    /// `/chat/completions` answers the legacy `He` + `y` stream.
    async fn serve_mode_aware_endpoints(
        responses_fixture: ResponsesFixture,
    ) -> (
        String,
        tokio::sync::mpsc::UnboundedReceiver<RecordedRequest>,
    ) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
        tokio::spawn(async move {
            loop {
                let Ok((mut sock, _)) = listener.accept().await else {
                    break;
                };
                let tx = tx.clone();
                tokio::spawn(async move {
                    let Some((path, body)) = read_request(&mut sock).await else {
                        return;
                    };
                    let response = response_for_path(&path, responses_fixture);
                    let _ = tx.send(RecordedRequest { path, body });
                    if sock.write_all(response.as_bytes()).await.is_err() {
                        return;
                    }
                    let _ = sock.shutdown().await;
                });
            }
        });
        (format!("http://{addr}"), rx)
    }

    async fn recv_request(
        rx: &mut tokio::sync::mpsc::UnboundedReceiver<RecordedRequest>,
    ) -> RecordedRequest {
        tokio::time::timeout(Duration::from_secs(2), rx.recv())
            .await
            .expect("timed out waiting for provider request")
            .expect("request channel closed")
    }

    async fn assert_no_more_requests(
        rx: &mut tokio::sync::mpsc::UnboundedReceiver<RecordedRequest>,
    ) {
        assert!(
            tokio::time::timeout(Duration::from_millis(100), rx.recv())
                .await
                .is_err(),
            "provider issued an unexpected additional request"
        );
    }

    fn assert_responses_body(body: &str) {
        let json: serde_json::Value = serde_json::from_str(body).unwrap();
        assert!(json.get("input").is_some());
        assert!(json.get("messages").is_none());
        assert!(json.get("store").is_none());
        assert!(json.get("previous_response_id").is_none());
        assert!(json.get("tools").is_none());
    }

    fn assert_chat_body(body: &str) {
        let json: serde_json::Value = serde_json::from_str(body).unwrap();
        assert!(json.get("messages").is_some());
        assert!(json.get("input").is_none());
    }

    #[test]
    fn api_mode_parses_only_the_three_supported_values() {
        assert_eq!(CompatApiMode::from_config("auto"), CompatApiMode::Auto);
        assert_eq!(
            CompatApiMode::from_config("responses"),
            CompatApiMode::Responses
        );
        assert_eq!(CompatApiMode::from_config("chat"), CompatApiMode::Chat);
        assert_eq!(CompatApiMode::from_config("bogus"), CompatApiMode::Auto);
    }

    #[test]
    fn responses_unsupported_only_matches_initial_route_failures() {
        assert!(responses_unsupported(&LlmError::Http {
            status: 404,
            message: "not found".into()
        }));
        assert!(responses_unsupported(&LlmError::Http {
            status: 405,
            message: "method".into()
        }));
        assert!(responses_unsupported(&LlmError::Http {
            status: 501,
            message: "unimplemented".into()
        }));
        assert!(responses_unsupported(&LlmError::Http {
            status: 400,
            message: "unknown endpoint /responses".into()
        }));
        assert!(!responses_unsupported(&LlmError::Http {
            status: 400,
            message: "unsupported model".into()
        }));
        assert!(!responses_unsupported(&LlmError::Http {
            status: 401,
            message: "unauthorized".into()
        }));
    }

    #[test]
    fn openrouter_is_pinned_to_responses() {
        let p = CompatProvider::openrouter(Some("sk-or-x".into()), "m".into());
        assert_eq!(p.api_mode, CompatApiMode::Responses);
        assert_eq!(
            p.url("responses").unwrap(),
            "https://openrouter.ai/api/v1/responses"
        );
    }

    #[tokio::test]
    async fn auto_mode_falls_back_to_chat_after_a_responses_route_failure() {
        let (base, mut rx) = serve_mode_aware_endpoints(ResponsesFixture::NotFound).await;
        let p = CompatProvider::new(None, "m".into(), Some(base), CompatApiMode::Auto);
        let mut tokens: Vec<String> = Vec::new();
        let mut on_token = |t: &str| tokens.push(t.to_string());
        let reply = p
            .stream_chat(&[ChatMessage::text(Role::User, "hi")], &[], &mut on_token)
            .await
            .unwrap();
        assert_eq!(reply.full, "Hey");
        assert_eq!(tokens, vec!["He", "y"]);

        let first = recv_request(&mut rx).await;
        let second = recv_request(&mut rx).await;
        assert_eq!(first.path, "/responses");
        assert_responses_body(&first.body);
        assert_eq!(second.path, "/chat/completions");
        assert_chat_body(&second.body);
    }

    #[tokio::test]
    async fn responses_mode_returns_the_404_without_fallback() {
        let (base, mut rx) = serve_mode_aware_endpoints(ResponsesFixture::NotFound).await;
        let p = CompatProvider::new(None, "m".into(), Some(base), CompatApiMode::Responses);
        let mut on_token = |t: &str| panic!("emitted {t:?} from a missing route");
        let err = p
            .stream_chat(&[ChatMessage::text(Role::User, "hi")], &[], &mut on_token)
            .await
            .unwrap_err();
        assert!(matches!(err, LlmError::Http { status: 404, .. }), "{err:?}");

        let first = recv_request(&mut rx).await;
        assert_eq!(first.path, "/responses");
        assert_responses_body(&first.body);
        assert_no_more_requests(&mut rx).await;
    }

    #[tokio::test]
    async fn responses_mode_streams_tokens_and_usage_end_to_end() {
        let (base, mut rx) = serve_mode_aware_endpoints(ResponsesFixture::Success).await;
        let p = CompatProvider::new(None, "m".into(), Some(base), CompatApiMode::Responses);
        let mut tokens: Vec<String> = Vec::new();
        let mut on_token = |t: &str| tokens.push(t.to_string());
        let reply = p
            .stream_chat(&[ChatMessage::text(Role::User, "hi")], &[], &mut on_token)
            .await
            .unwrap();
        assert_eq!(reply.full, "Hey");
        assert_eq!(tokens, vec!["He", "y"]);
        let usage = reply.usage.expect("fixture carries terminal usage");
        assert_eq!(usage.input, Some(11));
        assert_eq!(usage.output, Some(2));

        let first = recv_request(&mut rx).await;
        assert_eq!(first.path, "/responses");
        assert_responses_body(&first.body);
        assert_no_more_requests(&mut rx).await;
    }

    #[tokio::test]
    async fn chat_mode_posts_directly_to_chat_completions() {
        let (base, mut rx) = serve_mode_aware_endpoints(ResponsesFixture::NotFound).await;
        let p = CompatProvider::new(None, "m".into(), Some(base), CompatApiMode::Chat);
        let mut tokens: Vec<String> = Vec::new();
        let mut on_token = |t: &str| tokens.push(t.to_string());
        let reply = p
            .stream_chat(&[ChatMessage::text(Role::User, "hi")], &[], &mut on_token)
            .await
            .unwrap();
        assert_eq!(reply.full, "Hey");
        assert_eq!(tokens, vec!["He", "y"]);

        let first = recv_request(&mut rx).await;
        assert_eq!(first.path, "/chat/completions");
        assert_chat_body(&first.body);
        assert_no_more_requests(&mut rx).await;
    }

    #[tokio::test]
    async fn auto_mode_does_not_fallback_once_responses_streaming_starts() {
        let (base, mut rx) = serve_mode_aware_endpoints(ResponsesFixture::StreamError).await;
        let p = CompatProvider::new(None, "m".into(), Some(base), CompatApiMode::Auto);
        let mut tokens: Vec<String> = Vec::new();
        let mut on_token = |t: &str| tokens.push(t.to_string());
        let err = p
            .stream_chat(&[ChatMessage::text(Role::User, "hi")], &[], &mut on_token)
            .await
            .unwrap_err();
        assert!(matches!(err, LlmError::Http { status: 0, .. }), "{err:?}");
        assert_eq!(tokens, vec!["Hi"]);

        let first = recv_request(&mut rx).await;
        assert_eq!(first.path, "/responses");
        assert_responses_body(&first.body);
        assert_no_more_requests(&mut rx).await;
    }

    fn tool_spec() -> ToolSpec {
        ToolSpec {
            name: "clipboard_write".into(),
            description: "Write text".into(),
            parameters: serde_json::json!({"type":"object","properties":{"text":{"type":"string"}}}),
        }
    }

    #[tokio::test]
    async fn responses_mode_body_includes_tools() {
        // Compat delegates the wire body to openai's builders — this
        // proves `tools` thread through stream_chat_inner →
        // stream_responses → responses_request_body end to end (the
        // Responses tools shape is flat {type,name,…}, not the chat
        // body's nested `function` object).
        let (base, mut rx) = serve_mode_aware_endpoints(ResponsesFixture::Success).await;
        let p = CompatProvider::new(None, "m".into(), Some(base), CompatApiMode::Responses);
        let mut on_token = |_: &str| {};
        p.stream_chat(&[ChatMessage::text(Role::User, "hi")], &[tool_spec()], &mut on_token)
            .await
            .unwrap();

        let first = recv_request(&mut rx).await;
        assert_eq!(first.path, "/responses");
        let json: serde_json::Value = serde_json::from_str(&first.body).unwrap();
        let tools = json["tools"].as_array().expect("responses body carries tools");
        assert_eq!(tools.len(), 1);
        assert_eq!(tools[0]["type"], "function");
        assert_eq!(tools[0]["name"], "clipboard_write");
        assert_eq!(tools[0]["description"], "Write text");
        assert_eq!(tools[0]["parameters"]["type"], "object");
        assert_no_more_requests(&mut rx).await;
    }

    #[test]
    fn base_url_validation_requires_scheme_and_host() {
        for ok in [
            "https://api.groq.com/openai/v1",
            "http://localhost:1234/v1",
            "HTTPS://example.com",
            "  https://example.com/v1/  ",
        ] {
            assert!(is_valid_base_url(ok), "{ok:?}");
        }
        for bad in [
            "",
            "api.groq.com/openai/v1",
            "ftp://example.com",
            "https://",
            "http:///v1",
            "localhost:11434",
        ] {
            assert!(!is_valid_base_url(bad), "{bad:?}");
        }
    }

    #[test]
    fn base_url_is_normalized_to_a_single_join_point() {
        let p = CompatProvider::new(
            None,
            "m".into(),
            Some("https://x.dev/v1///".into()),
            CompatApiMode::Auto,
        );
        assert_eq!(p.url("models").unwrap(), "https://x.dev/v1/models");
        assert_eq!(
            p.url("chat/completions").unwrap(),
            "https://x.dev/v1/chat/completions"
        );
    }

    #[test]
    fn missing_base_url_is_a_no_endpoint_error_not_a_request() {
        let p = CompatProvider::new(Some("k".into()), "m".into(), None, CompatApiMode::Auto);
        assert!(matches!(p.url("models"), Err(LlmError::NoEndpoint)));
    }

    #[tokio::test]
    async fn no_endpoint_fails_before_any_network_io() {
        // A compat provider with no base URL must report the config
        // problem, NOT a network error — the UI shows this verbatim.
        let p = CompatProvider::new(None, "m".into(), Some("   ".into()), CompatApiMode::Auto);
        let err = p.validate().await.unwrap_err();
        assert!(matches!(err, LlmError::NoEndpoint), "{err:?}");
        let mut on_token = |t: &str| panic!("emitted {t:?} without an endpoint");
        let err = p
            .stream_chat(&[ChatMessage::text(Role::User, "hi")], &[], &mut on_token)
            .await
            .unwrap_err();
        assert!(matches!(err, LlmError::NoEndpoint), "{err:?}");
    }

    #[test]
    fn body_reuses_the_openai_wire_format() {
        let body = chat_request_body("llama-3.3-70b", &[ChatMessage::text(Role::User, "hi")], &[]);
        assert_eq!(body["model"], "llama-3.3-70b");
        assert_eq!(body["stream"], true);
        assert_eq!(body["messages"][0]["role"], "user");
    }

    #[test]
    fn debug_never_leaks_api_key() {
        let p = CompatProvider::new(
            Some("sk-SENTINEL".into()),
            "m".into(),
            Some("https://x.dev/v1".into()),
            CompatApiMode::Auto,
        );
        assert!(!format!("{p:?}").contains("sk-SENTINEL"));
    }

    #[test]
    fn openrouter_uses_the_fixed_endpoint_and_requires_a_key() {
        let p = CompatProvider::openrouter(Some("sk-or-x".into()), "m".into());
        assert_eq!(
            p.url("responses").unwrap(),
            "https://openrouter.ai/api/v1/responses"
        );
        assert_eq!(
            p.url("models").unwrap(),
            "https://openrouter.ai/api/v1/models"
        );
        assert!(p.preflight().is_ok());

        // Missing or empty key on a require_key provider is an auth
        // failure, decided before any network I/O.
        for key in [None, Some(String::new()), Some("   ".into())] {
            // "   " still counts as a key (auth header sent verbatim);
            // only absent/empty short-circuit.
            let expect_auth = key.as_deref().is_none_or(str::is_empty);
            let p = CompatProvider::openrouter(key, "m".into());
            assert_eq!(matches!(p.preflight(), Err(LlmError::Auth)), expect_auth);
        }
    }

    #[tokio::test]
    async fn openrouter_fails_auth_before_any_network_io() {
        // No server, no DNS — a keyless OpenRouter provider must report
        // `Auth` immediately from both entry points.
        let p = CompatProvider::openrouter(None, "m".into());
        assert!(matches!(p.validate().await, Err(LlmError::Auth)));
        let mut on_token = |t: &str| panic!("emitted {t:?} without a key");
        assert!(matches!(
            p.stream_chat(&[ChatMessage::text(Role::User, "hi")], &[], &mut on_token)
                .await,
            Err(LlmError::Auth)
        ));
    }

    #[test]
    fn openrouter_requests_carry_x_title_and_bearer() {
        let p = CompatProvider::openrouter(Some("sk-or-x".into()), "m".into());
        let req = p
            .authed(p.client.get(p.url("models").unwrap()))
            .build()
            .unwrap();
        assert_eq!(req.headers()["x-title"], "Marvis");
        assert_eq!(req.headers()["authorization"], "Bearer sk-or-x");

        // The generic compatible adapter sends no attribution header.
        let p = CompatProvider::new(
            None,
            "m".into(),
            Some("https://x.dev/v1".into()),
            CompatApiMode::Auto,
        );
        let req = p
            .authed(p.client.get(p.url("models").unwrap()))
            .build()
            .unwrap();
        assert!(!req.headers().contains_key("x-title"));
        assert!(!req.headers().contains_key("authorization"));
    }
}
