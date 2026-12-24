//! LLM providers — the [`Provider`] trait every backend implements, the
//! message types they consume, [`ProviderKind`] for picking one, and
//! [`make_provider`], the factory that builds it.
//!
//! `Provider` returns boxed futures instead of using `async fn` so that
//! `Box<dyn Provider>` is object-safe — callers hold whichever provider the
//! config names. Implementations wrap an inner `async fn`:
//!
//! ```ignore
//! fn stream_chat<'a>(&'a self, msgs: &'a [ChatMessage],
//!                    tools: &'a [ToolSpec],
//!                    on_token: &'a mut (dyn FnMut(&str) + Send))
//!     -> Pin<Box<dyn Future<Output = Result<StreamReply, LlmError>> + Send + 'a>>
//! {
//!     Box::pin(async move { self.stream_chat_inner(msgs, tools, on_token).await })
//! }
//! ```
//!
//! The adapters share the private [`stream_sse`] / [`stream_ndjson`]
//! helpers below: they send one request, verify the status, then drain the
//! byte stream into complete events — UTF-8 decoding only ever runs on a
//! complete event, so multibyte chars split across TCP chunks survive.

pub(crate) mod agents;
mod anthropic;
pub mod compat;
mod gemini;
mod ollama;
mod openai;

use std::future::Future;
use std::pin::Pin;
use std::time::Duration;

use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Connect timeout shared by every adapter's client. No total-request
/// timeout is set: a streamed generation may legitimately run long (slow
/// local Ollama inference), so stream lifetime is governed by caller abort.
pub(crate) const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);

/// Per-request timeout applied only to `validate()` calls, which must
/// return promptly for UI key-checks.
pub(crate) const VALIDATE_TIMEOUT: Duration = Duration::from_secs(30);

/// The supported LLM backends; string form is the id `config.toml`'s
/// `providers.order` / `providers.disabled` / `providers.models` use and
/// what the keystore indexes keys by.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProviderKind {
    OpenAi,
    Anthropic,
    Gemini,
    /// OpenRouter — the hosted OpenAI-compatible gateway. First-class
    /// (not `Compatible`): fixed `openrouter.ai` endpoint, `sk-or-…`
    /// key required.
    OpenRouter,
    Ollama,
    /// Any endpoint speaking the OpenAI chat API — URL and display name
    /// come from `config.compat` (DESIGN.md §6 BYOK).
    Compatible,
    /// Local coding-agent CLIs — spawned headless per ask; auth is each
    /// CLI's own login, not a stored key.
    ClaudeCode,
    Codex,
    Opencode,
    GeminiCli,
    Devin,
    Pi,
}

impl ProviderKind {
    /// Every provider in catalog order — the default `providers.order`
    /// and the normalization source for missing/unknown entries.
    pub const ALL: [ProviderKind; 12] = [
        ProviderKind::OpenAi,
        ProviderKind::Anthropic,
        ProviderKind::Gemini,
        ProviderKind::OpenRouter,
        ProviderKind::Ollama,
        ProviderKind::Compatible,
        ProviderKind::ClaudeCode,
        ProviderKind::Codex,
        ProviderKind::Opencode,
        ProviderKind::GeminiCli,
        ProviderKind::Devin,
        ProviderKind::Pi,
    ];

    /// Parse a provider id — exactly `"openai"`, `"anthropic"`, `"gemini"`,
    /// `"openrouter"`, `"ollama"`, `"compatible"`, or a cli agent id
    /// (`"claude-code"`, `"codex"`, `"opencode"`, `"gemini-cli"`, `"devin"`,
    /// `"pi"`) (case-insensitive). Dropped providers (`"openai-glass"`,
    /// `"portkey"`) and anything else are rejected.
    pub fn from_str(s: &str) -> Option<Self> {
        match s.to_ascii_lowercase().as_str() {
            "openai" => Some(Self::OpenAi),
            "anthropic" => Some(Self::Anthropic),
            "gemini" => Some(Self::Gemini),
            "openrouter" => Some(Self::OpenRouter),
            "ollama" => Some(Self::Ollama),
            "compatible" => Some(Self::Compatible),
            "claude-code" => Some(Self::ClaudeCode),
            "codex" => Some(Self::Codex),
            "opencode" => Some(Self::Opencode),
            "gemini-cli" => Some(Self::GeminiCli),
            "devin" => Some(Self::Devin),
            "pi" => Some(Self::Pi),
            _ => None,
        }
    }

    /// The canonical lowercase id; `from_str(k.as_str()) == Some(k)`.
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::OpenAi => "openai",
            Self::Anthropic => "anthropic",
            Self::Gemini => "gemini",
            Self::OpenRouter => "openrouter",
            Self::Ollama => "ollama",
            Self::Compatible => "compatible",
            Self::ClaudeCode => "claude-code",
            Self::Codex => "codex",
            Self::Opencode => "opencode",
            Self::GeminiCli => "gemini-cli",
            Self::Devin => "devin",
            Self::Pi => "pi",
        }
    }

    /// Providers that work without a stored key: Ollama (local daemon), a
    /// compatible endpoint with no auth, and the cli agents (each signs in
    /// through its own login). Callers use this instead of comparing
    /// against `Ollama` so an open endpoint isn't blocked on a key it
    /// never needs.
    pub fn key_optional(&self) -> bool {
        matches!(self, Self::Ollama | Self::Compatible) || self.is_cli()
    }

    /// Coding-agent CLIs — `llm::agents` adapters spawning local binaries
    /// under the user's own agent login.
    pub fn is_cli(&self) -> bool {
        matches!(
            self,
            Self::ClaudeCode
                | Self::Codex
                | Self::Opencode
                | Self::GeminiCli
                | Self::Devin
                | Self::Pi
        )
    }

    /// Providers that may answer with no model configured — agent CLIs
    /// use the account's default model when `providers.models.<id>` is empty.
    pub fn model_optional(&self) -> bool {
        self.is_cli()
    }

    /// Selectable as the fallback image describer (Settings → Providers →
    /// Vision): the hosted vision APIs plus a compatible endpoint.
    /// Anthropic and Ollama can read images too, but aren't in the pick
    /// list — the chain passes images to them directly.
    pub fn is_vision(&self) -> bool {
        matches!(
            self,
            Self::OpenAi | Self::Gemini | Self::OpenRouter | Self::Compatible
        )
    }
}

/// Message author; serializes to the lowercase wire name every API uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    System,
    User,
    Assistant,
    /// Tool-result carrier — adapters map it to their native shape.
    Tool,
}

impl Role {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::System => "system",
            Self::User => "user",
            Self::Assistant => "assistant",
            Self::Tool => "tool",
        }
    }
}

/// A tool the model may invoke — the wire-agnostic description every
/// adapter serializes into its native `tools` request field. `parameters`
/// is a JSON Schema object; adapters pass it through verbatim.
#[derive(Debug, Clone, PartialEq)]
pub struct ToolSpec {
    pub name: String,
    pub description: String,
    pub parameters: serde_json::Value,
}

/// One tool invocation the model asked for — `id` correlates the call
/// with its [`ToolResult`] (`call_id`); `arguments` is the decoded
/// arguments object (malformed JSON degrades to `{}` upstream).
#[derive(Debug, Clone, PartialEq)]
pub struct ToolCall {
    pub id: String,
    pub name: String,
    pub arguments: serde_json::Value,
}

/// Execution output for one [`ToolCall`] — rides back to the provider
/// as a `Role::Tool` message. `content` is untrusted tool output: it is
/// rendered as text, never executed or persisted as a chat row.
/// `image_jpeg` is set only by `screen_capture`; each adapter serializes
/// it natively where the wire format allows, else spills it into an
/// adjacent user message.
#[derive(Debug, Clone, PartialEq)]
pub struct ToolResult {
    pub call_id: String,
    pub name: String,
    pub content: String,
    pub is_error: bool,
    pub image_jpeg: Option<Vec<u8>>,
}

/// One piece of message content. Images stay as raw JPEG bytes — base64
/// encoding happens at each adapter's wire boundary.
#[derive(Debug, Clone, PartialEq)]
pub enum ContentPart {
    Text(String),
    ImageJpeg(Vec<u8>),
    /// Assistant message: the model wants to invoke `call`.
    ToolCall(ToolCall),
    /// Tool-role message: execution output for `call_id`.
    ToolResult(ToolResult),
}

/// A chat message: a role plus ordered text/image parts.
#[derive(Debug, Clone, PartialEq)]
pub struct ChatMessage {
    pub role: Role,
    pub content: Vec<ContentPart>,
}

impl ChatMessage {
    /// Single-part text message.
    pub fn text(role: Role, s: impl Into<String>) -> Self {
        Self {
            role,
            content: vec![ContentPart::Text(s.into())],
        }
    }

    /// User message pairing a caption with one JPEG frame.
    #[cfg(test)]
    pub fn user_with_image(text: impl Into<String>, jpeg_bytes: Vec<u8>) -> Self {
        Self::user_with_images(text, vec![jpeg_bytes])
    }

    /// User message pairing a prompt with its attached JPEGs — the
    /// text part first, then one `ImageJpeg` per image in pick order.
    /// An empty `images` yields the single-text-part shape the
    /// text-only path already emits.
    pub fn user_with_images(text: impl Into<String>, images: Vec<Vec<u8>>) -> Self {
        let mut content = Vec::with_capacity(images.len() + 1);
        content.push(ContentPart::Text(text.into()));
        content.extend(images.into_iter().map(ContentPart::ImageJpeg));
        Self {
            role: Role::User,
            content,
        }
    }

    /// Assistant message carrying tool invocations — preamble text, when
    /// present, goes in as a `Text` part BEFORE the calls (the loop
    /// builds that shape itself; this helper is for tests/tools).
    #[allow(dead_code)] // reserved — used by the agentic loop (Tasks 2+)
    pub fn assistant_tool_calls(calls: Vec<ToolCall>) -> Self {
        Self {
            role: Role::Assistant,
            content: calls.into_iter().map(ContentPart::ToolCall).collect(),
        }
    }

    /// Tool-role message carrying one round's results — adapters map it
    /// to their native tool-result shape (one ChatMessage per ROUND,
    /// possibly several ToolResult parts).
    pub fn tool_results(results: Vec<ToolResult>) -> Self {
        Self {
            role: Role::Tool,
            content: results.into_iter().map(ContentPart::ToolResult).collect(),
        }
    }
}

/// Token spend reported by a provider stream — either side may be
/// absent (a backend may report only one direction, or nothing).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct TokenUsage {
    pub input: Option<u64>,
    pub output: Option<u64>,
}

impl TokenUsage {
    /// Fold one event's report into the stream's tally: the newest
    /// non-null value per field wins (Anthropic/Gemini emit cumulative
    /// counters per event, so overwriting — not summing — is correct).
    fn merge(&mut self, other: &TokenUsage) {
        if other.input.is_some() {
            self.input = other.input;
        }
        if other.output.is_some() {
            self.output = other.output;
        }
    }

    /// Add another call's spend — separate requests (the vision read, a
    /// regenerated answer) each cost their own tokens.
    pub(crate) fn add(&mut self, other: &TokenUsage) {
        let sum = |a: Option<u64>, b: Option<u64>| match (a, b) {
            (None, None) => None,
            (a, b) => Some(a.unwrap_or(0) + b.unwrap_or(0)),
        };
        self.input = sum(self.input, other.input);
        self.output = sum(self.output, other.output);
    }

    /// Nothing was reported — emitted/persisted as `null` upstream.
    pub(crate) fn is_empty(&self) -> bool {
        self.input.is_none() && self.output.is_none()
    }
}

/// A finished `stream_chat`: the full reply plus provider-reported
/// token spend (`None` when the backend never reported it).
#[derive(Debug, Clone, PartialEq)]
pub struct StreamReply {
    pub full: String,
    pub usage: Option<TokenUsage>,
    /// Tool calls the model requested this turn — empty on a plain reply.
    pub tool_calls: Vec<ToolCall>,
}

/// One tool-call stream event. `Complete` for providers delivering whole
/// calls (Responses output_item.done, Gemini functionCall, Ollama
/// tool_calls); `Start`/`ArgsDelta`/`Stop` index-keyed for delta streams
/// (chat-completions delta.tool_calls, Anthropic tool_use blocks).
#[derive(Debug)]
#[allow(dead_code)] // variants are produced by adapter parsers (Tasks 2-6)
pub(crate) enum ToolStreamEvent {
    Start { index: usize, id: String, name: String },
    ArgsDelta { index: usize, json: String },
    Complete(ToolCall),
    Stop { index: usize },
}

/// One drained line's yield — a text token and/or a usage report (a
/// Gemini chunk can carry BOTH `candidates` text and `usageMetadata`).
#[derive(Debug)]
pub(crate) struct ParsedLine {
    pub token: Option<String>,
    pub usage: Option<TokenUsage>,
    /// Vec — one SSE chunk can carry several tool_calls deltas.
    pub tool: Vec<ToolStreamEvent>,
}

impl ParsedLine {
    pub(crate) const NONE: Self = Self {
        token: None,
        usage: None,
        tool: Vec::new(),
    };

    pub(crate) fn usage(usage: TokenUsage) -> Self {
        Self {
            token: None,
            usage: Some(usage),
            tool: Vec::new(),
        }
    }
}

/// Everything that can go wrong on a provider call.
#[derive(Debug, Error)]
pub enum LlmError {
    /// HTTP failure: status code plus the provider's error message body.
    #[error("http {status}: {message}")]
    Http { status: u16, message: String },
    /// 401/403 or a missing key (adapters map HTTP auth failures to this).
    #[error("authentication failed")]
    Auth,
    /// No model selected/configured.
    #[error("no model configured")]
    #[allow(dead_code)] // reserved variant — no adapter produces this yet
    NoModel,
    /// An OpenAI-compatible provider is selected but `compat.base_url` is
    /// empty — a configuration problem, not a network one.
    #[error("no base URL configured — add one in Settings → Providers")]
    NoEndpoint,
    /// The provider explicitly refused image input.
    #[error("model does not support image input")]
    MultimodalUnsupported,
    /// A spawned agent CLI failed — missing binary, non-zero exit, or an
    /// error event on its stream. Message is user-surfaceable.
    #[error("agent CLI error: {0}")]
    Cli(String),
    /// Transport-level failure (connect, timeout, body stream).
    #[error("network error: {0}")]
    Network(#[from] reqwest::Error),
}

/// Lowercase substrings providers put in 4xx bodies when a text-only model
/// receives image input — adapters surface these so callers can retry
/// without images instead of hard-failing.
const MULTIMODAL_ERROR_PATTERNS: &[&str] = &[
    "image_url",
    "input_image",
    "does not support image",
    "no endpoints found that support image",
    "vision",
    "invalid image",
    "unexpected image",
];

impl LlmError {
    /// True when the failure means "this model can't take images" — either
    /// the explicit variant or an `Http` body matching a known provider
    /// rejection phrasing (case-insensitive substring match).
    pub fn is_multimodal(&self) -> bool {
        match self {
            Self::MultimodalUnsupported => true,
            Self::Http { message, .. } => {
                let msg = message.to_lowercase();
                MULTIMODAL_ERROR_PATTERNS
                    .iter()
                    .any(|pat| msg.contains(pat))
            }
            _ => false,
        }
    }

    /// True for the `Auth` variant — 401/403s are mapped to it, so `Http`
    /// never needs checking here.
    #[allow(dead_code)] // reserved for auth-flow consumers (key-repair UX)
    pub fn is_auth(&self) -> bool {
        matches!(self, Self::Auth)
    }
}

/// A streaming LLM backend.
///
/// `stream_chat` invokes `on_token` with each decoded text delta as it
/// arrives and resolves to the full reply plus its reported token
/// spend; `validate` performs a cheap authenticated call so settings
/// can verify key + model.
pub trait Provider: Send + Sync {
    /// Replace an adapter that carries run-scoped state before sharing it
    /// with detached work. Stateless adapters can reuse the original Arc.
    fn detached_adapter(&self) -> Option<std::sync::Arc<dyn Provider>> {
        None
    }

    fn stream_chat<'a>(
        &'a self,
        msgs: &'a [ChatMessage],
        tools: &'a [ToolSpec],
        on_token: &'a mut (dyn FnMut(&str) + Send),
    ) -> Pin<Box<dyn Future<Output = Result<StreamReply, LlmError>> + Send + 'a>>;

    fn validate<'a>(&'a self) -> Pin<Box<dyn Future<Output = Result<(), LlmError>> + Send + 'a>>;
}

/// Stand-in for cli [`ProviderKind`]s in [`make_provider`]: agent CLIs
/// are spawned by `llm::agents` adapters, not this HTTP factory — a kind
/// still routed here (a hand-edited config can name one for the chain or
/// memory) gets a provider whose calls fail as [`LlmError::Cli`] rather
/// than a panic.
struct CliStub;

impl Provider for CliStub {
    fn stream_chat<'a>(
        &'a self,
        _msgs: &'a [ChatMessage],
        _tools: &'a [ToolSpec],
        _on_token: &'a mut (dyn FnMut(&str) + Send),
    ) -> Pin<Box<dyn Future<Output = Result<StreamReply, LlmError>> + Send + 'a>> {
        Box::pin(async move {
            Err(LlmError::Cli(
                "agent CLIs are spawned by their own harness, not the HTTP provider factory".into(),
            ))
        })
    }

    fn validate<'a>(&'a self) -> Pin<Box<dyn Future<Output = Result<(), LlmError>> + Send + 'a>> {
        Box::pin(async move {
            Err(LlmError::Cli(
                "agent CLIs are spawned by their own harness, not the HTTP provider factory".into(),
            ))
        })
    }
}

/// Build the adapter for `kind`. Pure dispatch — no validation beyond
/// construction; a missing or bad `api_key` surfaces as `LlmError::Auth`
/// when the provider is actually called.
///
/// `base_url` and `compat_api_mode` are read only by
/// [`ProviderKind::Compatible`] (the hosted providers have fixed endpoints,
/// and OpenRouter pins Responses); `None`/empty `base_url` there yields
/// [`LlmError::NoEndpoint`] on the first call. Cli kinds dispatch to a
/// [`CliStub`] — their real adapters come from `llm::agents`.
pub fn make_provider(
    kind: ProviderKind,
    api_key: Option<String>,
    model: String,
    base_url: Option<String>,
    compat_api_mode: compat::CompatApiMode,
) -> Box<dyn Provider> {
    match kind {
        ProviderKind::OpenAi => Box::new(openai::OpenAiProvider::new(api_key, model)),
        ProviderKind::Anthropic => Box::new(anthropic::AnthropicProvider::new(api_key, model)),
        ProviderKind::Gemini => Box::new(gemini::GeminiProvider::new(api_key, model)),
        // OpenRouter is a CompatProvider with its endpoint and Responses
        // mode pinned — `base_url`/`compat_api_mode` are ignored; the key
        // is required by the adapter.
        ProviderKind::OpenRouter => Box::new(compat::CompatProvider::openrouter(api_key, model)),
        ProviderKind::Ollama => Box::new(ollama::OllamaProvider::new(api_key, model)),
        ProviderKind::Compatible => Box::new(compat::CompatProvider::new(
            api_key,
            model,
            base_url,
            compat_api_mode,
        )),
        ProviderKind::ClaudeCode
        | ProviderKind::Codex
        | ProviderKind::Opencode
        | ProviderKind::GeminiCli
        | ProviderKind::Devin
        | ProviderKind::Pi => Box::new(CliStub),
    }
}

/// Static per-provider model lists (spec); Ollama's comes from the daemon
/// and a compatible endpoint's from its `/models` route — both resolve
/// live, so their static list is empty. Cli agents have no static list
/// either: their models live behind each CLI's own login. OpenRouter's
/// list is a curated fallback: the live `/models` catalog replaces it
/// when reachable, but the first entry still seeds
/// `providers.model_for`'s default.
pub(crate) fn static_models(kind: ProviderKind) -> &'static [&'static str] {
    match kind {
        ProviderKind::OpenAi => &["gpt-4o", "gpt-4o-mini", "o4-mini"],
        ProviderKind::Anthropic => &["claude-sonnet-4-5", "claude-opus-4-1"],
        ProviderKind::Gemini => &["gemini-2.5-pro", "gemini-2.5-flash"],
        ProviderKind::OpenRouter => &[
            "openai/gpt-4o-mini",
            "anthropic/claude-3.5-sonnet",
            "meta-llama/llama-3.3-70b-instruct",
            "google/gemini-2.0-flash-001",
        ],
        ProviderKind::Ollama
        | ProviderKind::Compatible
        | ProviderKind::ClaudeCode
        | ProviderKind::Codex
        | ProviderKind::Opencode
        | ProviderKind::GeminiCli
        | ProviderKind::Devin
        | ProviderKind::Pi => &[],
    }
}

/// What the fallback image describer resolves to when `vision.models.<id>`
/// is empty — cheap/fast vision models, not the chat flagships. A
/// compatible endpoint gets no default: its model id is free text in
/// Settings (there's no static catalog to guess from).
pub(crate) fn vision_default_model(kind: ProviderKind) -> Option<&'static str> {
    match kind {
        ProviderKind::OpenAi => Some("gpt-4o-mini"),
        ProviderKind::Gemini => Some("gemini-2.5-flash"),
        ProviderKind::OpenRouter => Some("google/gemini-2.0-flash-001"),
        _ => None,
    }
}

// ---------------------------------------------------------------------------
// Shared streaming machinery
//
// All four adapters stream tokens the same way: POST → status check → read
// `bytes_stream()` into a byte buffer → split at protocol boundaries →
// decode each COMPLETE piece as UTF-8 → run the adapter's line parser.
// Byte-level buffering is the correctness-critical part: a multibyte char
// split across two chunks must never see a per-chunk lossy decode.
// ---------------------------------------------------------------------------

/// Bytes of an error response body kept for `LlmError::Http::message`.
const ERROR_BODY_CAP: usize = 4096;

/// A line parser: one drained line → a [`ParsedLine`] (token, usage
/// report, both, or neither), or a stream-aborting failure (`Err`) —
/// e.g. a `data:` payload carrying an `error` field, or malformed JSON.
type LineParser = fn(&str) -> Result<ParsedLine, LlmError>;

/// Send `req` as an SSE stream (`\n\n` / `\r\n\r\n` event boundaries) and
/// fold parsed tokens into `on_token` + the returned full reply.
pub(crate) async fn stream_sse(
    req: reqwest::RequestBuilder,
    parse: LineParser,
    on_token: &mut (dyn FnMut(&str) + Send),
) -> Result<StreamReply, LlmError> {
    let resp = check_status(req.send().await?).await?;
    stream_sse_response(resp, parse, on_token).await
}

/// Drain an already-accepted SSE response. Splitting this at the response
/// boundary lets callers inspect the initial HTTP status before committing
/// to a wire protocol — once streaming starts here, errors propagate with
/// no request-level retry.
pub(crate) async fn stream_sse_response(
    resp: reqwest::Response,
    parse: LineParser,
    on_token: &mut (dyn FnMut(&str) + Send),
) -> Result<StreamReply, LlmError> {
    stream_lines_response(resp, drain_sse_lines, parse, on_token).await
}

/// Same as [`stream_sse`] but for NDJSON (Ollama): `\n`-delimited objects.
pub(crate) async fn stream_ndjson(
    req: reqwest::RequestBuilder,
    parse: LineParser,
    on_token: &mut (dyn FnMut(&str) + Send),
) -> Result<StreamReply, LlmError> {
    stream_lines(req, drain_ndjson_lines, parse, on_token).await
}

/// Request-level streaming core behind [`stream_ndjson`].
async fn stream_lines(
    req: reqwest::RequestBuilder,
    drain: fn(&mut Vec<u8>) -> Vec<String>,
    parse: LineParser,
    on_token: &mut (dyn FnMut(&str) + Send),
) -> Result<StreamReply, LlmError> {
    let resp = check_status(req.send().await?).await?;
    stream_lines_response(resp, drain, parse, on_token).await
}

/// Folds `ToolStreamEvent`s into completed `ToolCall`s. Index-keyed
/// events buffer args JSON per slot; `Complete` appends directly;
/// `Stop` finalizes its slot early (Anthropic block boundary). Slots
/// left open at stream end flush in `finish` — providers that never
/// send `Stop` still complete. Malformed args JSON degrades to `{}`
/// with a warn — the call still reaches the approval gate.
#[derive(Default)]
struct ToolAccumulator {
    /// index → (id, name, args_json) — `None` once a slot is taken.
    slots: Vec<Option<(String, String, String)>>,
    done: Vec<ToolCall>,
}

impl ToolAccumulator {
    fn push(&mut self, ev: ToolStreamEvent) {
        match ev {
            ToolStreamEvent::Start { index, id, name } => {
                if self.slots.len() <= index {
                    self.slots.resize_with(index + 1, || None);
                }
                self.slots[index] = Some((id, name, String::new()));
            }
            ToolStreamEvent::ArgsDelta { index, json } => {
                // Providers always `Start` a slot before deltaing it —
                // a delta for an unknown index is dropped, not guessed at.
                if let Some(Some((_, _, buf))) = self.slots.get_mut(index) {
                    buf.push_str(&json);
                }
            }
            ToolStreamEvent::Complete(call) => self.done.push(call),
            ToolStreamEvent::Stop { index } => {
                if let Some((id, name, json)) =
                    self.slots.get_mut(index).and_then(Option::take)
                {
                    self.done.push(build_call(id, name, &json));
                }
            }
        }
    }

    /// Stream end: slots never `Stop`ped still complete, in index order.
    fn finish(mut self) -> Vec<ToolCall> {
        for (id, name, json) in self.slots.iter_mut().filter_map(Option::take) {
            self.done.push(build_call(id, name, &json));
        }
        self.done
    }
}

/// Assemble one buffered call — empty args mean "no arguments", malformed
/// JSON degrades to `{}` (the approval gate still sees the call).
fn build_call(id: String, name: String, json: &str) -> ToolCall {
    let arguments = if json.trim().is_empty() {
        serde_json::json!({})
    } else {
        serde_json::from_str(json).unwrap_or_else(|e| {
            log::warn!("llm: malformed tool args for {name}: {e}");
            serde_json::json!({})
        })
    };
    ToolCall {
        id,
        name,
        arguments,
    }
}

/// Shared response-draining core behind [`stream_sse_response`] and
/// [`stream_lines`].
async fn stream_lines_response(
    resp: reqwest::Response,
    drain: fn(&mut Vec<u8>) -> Vec<String>,
    parse: LineParser,
    on_token: &mut (dyn FnMut(&str) + Send),
) -> Result<StreamReply, LlmError> {
    let mut stream = resp.bytes_stream();
    let mut buf: Vec<u8> = Vec::new();
    let mut full = String::new();
    let mut usage = TokenUsage::default();
    let mut tools_acc = ToolAccumulator::default();
    while let Some(chunk) = stream.next().await {
        let chunk = chunk?;
        buf.extend_from_slice(&chunk);
        for line in drain(&mut buf) {
            let parsed = parse(&line)?;
            if let Some(token) = parsed.token {
                on_token(&token);
                full.push_str(&token);
            }
            if let Some(u) = parsed.usage {
                usage.merge(&u);
            }
            for ev in parsed.tool {
                tools_acc.push(ev);
            }
        }
    }
    // Flush an unterminated tail — a final event/line without a trailing
    // delimiter still gets parsed.
    for line in take_tail_lines(&mut buf) {
        let parsed = parse(&line)?;
        if let Some(token) = parsed.token {
            on_token(&token);
            full.push_str(&token);
        }
        if let Some(u) = parsed.usage {
            usage.merge(&u);
        }
        for ev in parsed.tool {
            tools_acc.push(ev);
        }
    }
    Ok(StreamReply {
        full,
        usage: (!usage.is_empty()).then_some(usage),
        tool_calls: tools_acc.finish(),
    })
}

/// Drain every complete SSE event in `buf` into its constituent lines.
/// Events end at `\n\n` or `\r\n\r\n`; an incomplete tail stays buffered.
pub(crate) fn drain_sse_lines(buf: &mut Vec<u8>) -> Vec<String> {
    let mut lines = Vec::new();
    while let Some((end, sep_len)) = find_event_boundary(buf) {
        let event: Vec<u8> = buf.drain(..end + sep_len).collect();
        for line in decode_complete(&event[..end]).lines() {
            lines.push(line.strip_suffix('\r').unwrap_or(line).to_string());
        }
    }
    lines
}

/// Drain every complete `\n`-terminated line in `buf`; tail stays buffered.
pub(crate) fn drain_ndjson_lines(buf: &mut Vec<u8>) -> Vec<String> {
    let mut lines = Vec::new();
    while let Some(end) = buf.iter().position(|b| *b == b'\n') {
        let line: Vec<u8> = buf.drain(..=end).collect();
        let s = decode_complete(&line[..line.len() - 1]);
        lines.push(s.strip_suffix('\r').unwrap_or(&s).to_string());
    }
    lines
}

/// Earliest `\n\n` or `\r\n\r\n` in `buf` → (event_end, separator_len).
fn find_event_boundary(buf: &[u8]) -> Option<(usize, usize)> {
    let lf = find_subslice(buf, b"\n\n").map(|i| (i, 2));
    let crlf = find_subslice(buf, b"\r\n\r\n").map(|i| (i, 4));
    match (lf, crlf) {
        (Some(a), Some(b)) => Some(if a.0 <= b.0 { a } else { b }),
        (Some(a), None) => Some(a),
        (None, Some(b)) => Some(b),
        (None, None) => None,
    }
}

fn find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).position(|w| w == needle)
}

/// Decode bytes that form ONE complete event/line. Boundaries are found at
/// byte level, so a multibyte char can only straddle two events — never sit
/// half-decoded inside this slice.
fn decode_complete(bytes: &[u8]) -> String {
    match String::from_utf8(bytes.to_vec()) {
        Ok(s) => s,
        Err(e) => String::from_utf8_lossy(e.as_bytes()).into_owned(),
    }
}

/// Decode whatever `buf` still holds at end-of-stream into lines.
fn take_tail_lines(buf: &mut Vec<u8>) -> Vec<String> {
    if buf.is_empty() {
        return Vec::new();
    }
    let s = decode_complete(buf);
    buf.clear();
    s.lines()
        .map(|l| l.strip_suffix('\r').unwrap_or(l).to_string())
        .collect()
}

/// Pass a 2xx response through; otherwise read the body (capped) and map
/// the status to an [`LlmError`].
pub(crate) async fn check_status(resp: reqwest::Response) -> Result<reqwest::Response, LlmError> {
    if resp.status().is_success() {
        return Ok(resp);
    }
    let status = resp.status().as_u16();
    let body = resp.text().await.unwrap_or_default();
    let body: String = body.chars().take(ERROR_BODY_CAP).collect();
    Err(map_http_error(status, &body))
}

/// 401/403 → [`LlmError::Auth`]; bodies matching a provider's "no image
/// support" phrasing → [`LlmError::MultimodalUnsupported`] (via
/// [`LlmError::is_multimodal`]); anything else → [`LlmError::Http`] with
/// the body text, or the status's reason phrase when the body is empty.
pub(crate) fn map_http_error(status: u16, body: &str) -> LlmError {
    if status == 401 || status == 403 {
        return LlmError::Auth;
    }
    let probe = LlmError::Http {
        status,
        message: body.to_string(),
    };
    if probe.is_multimodal() {
        return LlmError::MultimodalUnsupported;
    }
    let message = if body.trim().is_empty() {
        reqwest::StatusCode::from_u16(status)
            .ok()
            .and_then(|s| s.canonical_reason())
            .unwrap_or("unknown error")
            .to_string()
    } else {
        body.trim().to_string()
    };
    LlmError::Http { status, message }
}

/// Build the abort error for an `error` value inside a `data:` payload.
/// Handles both object shapes (`{"error":{"code":n,"message":…}}` — OpenAI,
/// Anthropic, Gemini) and Ollama's bare `{"error":"…"}` string. A missing
/// numeric code maps to status 0 — the error came from the stream body,
/// not an HTTP status line.
pub(crate) fn stream_error(err: &serde_json::Value) -> LlmError {
    if let Some(msg) = err.as_str() {
        return map_http_error(0, msg);
    }
    let message = err
        .get("message")
        .and_then(|m| m.as_str())
        .unwrap_or("provider stream error")
        .to_string();
    let status = err
        .get("code")
        .and_then(|c| c.as_u64())
        .or_else(|| err.get("status").and_then(|s| s.as_u64()))
        .unwrap_or(0)
        .min(u16::MAX as u64) as u16;
    map_http_error(status, &message)
}

/// A `data:` line that isn't JSON means a corrupt stream — abort loudly
/// rather than silently dropping tokens. Status 0: no HTTP status applies.
pub(crate) fn malformed_stream(provider: &str, e: serde_json::Error) -> LlmError {
    LlmError::Http {
        status: 0,
        message: format!("{provider}: malformed stream json: {e}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn provider_kind_from_str_accepts_exactly_the_six_ids() {
        assert_eq!(ProviderKind::from_str("openai"), Some(ProviderKind::OpenAi));
        assert_eq!(
            ProviderKind::from_str("anthropic"),
            Some(ProviderKind::Anthropic)
        );
        assert_eq!(ProviderKind::from_str("gemini"), Some(ProviderKind::Gemini));
        assert_eq!(
            ProviderKind::from_str("openrouter"),
            Some(ProviderKind::OpenRouter)
        );
        assert_eq!(ProviderKind::from_str("ollama"), Some(ProviderKind::Ollama));
        assert_eq!(
            ProviderKind::from_str("compatible"),
            Some(ProviderKind::Compatible)
        );
        // Case-insensitive is fine.
        assert_eq!(ProviderKind::from_str("OpenAI"), Some(ProviderKind::OpenAi));
        assert_eq!(ProviderKind::from_str("GEMINI"), Some(ProviderKind::Gemini));
    }

    #[test]
    fn provider_kind_from_str_rejects_dropped_and_unknown_ids() {
        // "openai-glass"/"portkey" were dropped providers — they must not
        // silently map to OpenAI, and neither may empty/unknown strings.
        // `"compat"` is the UI's shorthand, never a config id — only the
        // full `"compatible"` parses.
        for bad in [
            "openai-glass",
            "portkey",
            "",
            "gpt4",
            "open_ai",
            " ollama",
            "compat",
        ] {
            assert_eq!(ProviderKind::from_str(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn provider_kind_as_str_roundtrips() {
        for kind in [
            ProviderKind::OpenAi,
            ProviderKind::Anthropic,
            ProviderKind::Gemini,
            ProviderKind::OpenRouter,
            ProviderKind::Ollama,
            ProviderKind::Compatible,
        ] {
            assert_eq!(ProviderKind::from_str(kind.as_str()), Some(kind));
        }
    }

    #[test]
    fn only_ollama_and_compatible_may_run_without_a_key() {
        assert!(ProviderKind::Ollama.key_optional());
        assert!(ProviderKind::Compatible.key_optional());
        for kind in [
            ProviderKind::OpenAi,
            ProviderKind::Anthropic,
            ProviderKind::Gemini,
            ProviderKind::OpenRouter,
        ] {
            assert!(!kind.key_optional(), "{kind:?}");
        }
    }

    #[test]
    fn chat_message_convenience_ctors() {
        let msg = ChatMessage::text(Role::System, "be brief");
        assert_eq!(msg.role, Role::System);
        assert_eq!(msg.content, vec![ContentPart::Text("be brief".to_string())]);

        let msg = ChatMessage::user_with_image("what's here?", vec![0xff, 0xd8]);
        assert_eq!(msg.role, Role::User);
        assert_eq!(
            msg.content,
            vec![
                ContentPart::Text("what's here?".to_string()),
                ContentPart::ImageJpeg(vec![0xff, 0xd8]),
            ]
        );

        // Multi-image turns keep the text part first, then one image
        // part per attachment in pick order.
        let msg = ChatMessage::user_with_images("these?", vec![vec![1], vec![2], vec![3]]);
        assert_eq!(msg.role, Role::User);
        assert_eq!(
            msg.content,
            vec![
                ContentPart::Text("these?".to_string()),
                ContentPart::ImageJpeg(vec![1]),
                ContentPart::ImageJpeg(vec![2]),
                ContentPart::ImageJpeg(vec![3]),
            ]
        );
        // An empty image list is just a text message — same shape the
        // text-only path already emits.
        assert_eq!(
            ChatMessage::user_with_images("plain", Vec::new()).content,
            vec![ContentPart::Text("plain".to_string())]
        );
    }

    #[test]
    fn role_as_str_matches_wire_names() {
        assert_eq!(Role::System.as_str(), "system");
        assert_eq!(Role::User.as_str(), "user");
        assert_eq!(Role::Assistant.as_str(), "assistant");
    }

    #[test]
    fn http_errors_with_provider_image_patterns_are_multimodal() {
        // Each string is a rejection phrasing a real provider returns when a
        // text-only model gets image input; adapters rely on the retry signal.
        for msg in [
            "image_url is not supported for this model",
            "this model does not support image input",
            "gpt-4o-mini-text is not a vision model",
            "Invalid image data",
            "unexpected image part in request",
            "No endpoints found that support image input",
            "input_image is not supported for this model",
        ] {
            let err = LlmError::Http {
                status: 400,
                message: msg.to_string(),
            };
            assert!(err.is_multimodal(), "{msg:?}");
        }
    }

    #[test]
    fn is_multimodal_flags_the_variant_and_rejects_unrelated_errors() {
        assert!(LlmError::MultimodalUnsupported.is_multimodal());

        let plain_http = LlmError::Http {
            status: 500,
            message: "internal server error".to_string(),
        };
        assert!(!plain_http.is_multimodal());
        assert!(!LlmError::Auth.is_multimodal());
        assert!(!LlmError::NoModel.is_multimodal());
    }

    #[test]
    fn is_auth_flags_only_the_auth_variant() {
        assert!(LlmError::Auth.is_auth());
        // 401/403 are mapped to Auth by the adapters, so Http never carries them.
        let http_401 = LlmError::Http {
            status: 401,
            message: "unauthorized".to_string(),
        };
        assert!(!http_401.is_auth());
        assert!(!LlmError::NoModel.is_auth());
    }

    #[tokio::test]
    async fn providers_fail_fast_without_keys_or_server_through_dyn() {
        // Calls go through `Box<dyn Provider>` — proves the trait is
        // object-safe and the factory dispatches every kind. Missing keys
        // map to `Auth` before any network I/O; Ollama has no key gate but
        // a nonsense model must still error (connection refused or a 404
        // from a real local server — both are `Err`).
        for kind in [
            ProviderKind::OpenAi,
            ProviderKind::Anthropic,
            ProviderKind::Gemini,
            ProviderKind::OpenRouter,
        ] {
            let provider: Box<dyn Provider> = make_provider(
                kind,
                None,
                "some-model".into(),
                None,
                compat::CompatApiMode::Auto,
            );
            let mut on_token = |tok: &str| panic!("emitted token {tok:?} without a key");
            let err = provider
                .stream_chat(&[ChatMessage::text(Role::User, "hi")], &[], &mut on_token)
                .await
                .unwrap_err();
            assert!(matches!(err, LlmError::Auth), "{kind:?}: {err:?}");
            let err = provider.validate().await.unwrap_err();
            assert!(matches!(err, LlmError::Auth), "{kind:?}: {err:?}");
        }

        let provider: Box<dyn Provider> = make_provider(
            ProviderKind::Ollama,
            None,
            "definitely-not-a-real-model-xyz".into(),
            None,
            compat::CompatApiMode::Auto,
        );
        let mut on_token = |_: &str| {};
        assert!(provider
            .stream_chat(&[ChatMessage::text(Role::User, "hi")], &[], &mut on_token)
            .await
            .is_err());
        // Ollama's /api/tags is unauthenticated — whether it answers depends
        // on a local server actually running, so no assertion on the result.
        let _ = provider.validate().await;

        // Compatible without a base URL is a config error, not an auth or
        // network one — and unlike the hosted providers, a MISSING key is
        // legal (open endpoints), so `Auth` must not be what surfaces.
        let provider: Box<dyn Provider> = make_provider(
            ProviderKind::Compatible,
            None,
            "m".into(),
            None,
            compat::CompatApiMode::Auto,
        );
        let err = provider.validate().await.unwrap_err();
        assert!(matches!(err, LlmError::NoEndpoint), "{err:?}");
    }

    #[tokio::test]
    async fn compat_validate_accepts_an_endpoint_without_a_models_route() {
        // Many OpenAI-compatible servers (vLLM, LM Studio) don't implement
        // `/models`. A 404 there proves the endpoint is reachable, so
        // validation must PASS — rejecting it would make a working local
        // endpoint unconfigurable.
        let url = serve_once(vec![
            b"HTTP/1.1 404 Not Found\r\ncontent-length: 0\r\n\r\n".to_vec()
        ])
        .await;
        let base = url.trim_end_matches('/').to_string();
        let provider = make_provider(
            ProviderKind::Compatible,
            None,
            "m".into(),
            Some(base),
            compat::CompatApiMode::Auto,
        );
        assert!(provider.validate().await.is_ok());
    }

    #[tokio::test]
    async fn compat_validate_surfaces_a_real_auth_failure() {
        // A 401 from a keyed endpoint is a genuine failure and must NOT be
        // swallowed by the optional-/models allowance.
        let url = serve_once(vec![
            b"HTTP/1.1 401 Unauthorized\r\ncontent-length: 0\r\n\r\n".to_vec(),
        ])
        .await;
        let base = url.trim_end_matches('/').to_string();
        let provider = make_provider(
            ProviderKind::Compatible,
            Some("sk-bad".into()),
            "m".into(),
            Some(base),
            compat::CompatApiMode::Auto,
        );
        let err = provider.validate().await.unwrap_err();
        assert!(matches!(err, LlmError::Auth), "{err:?}");
    }

    #[tokio::test]
    async fn compat_streams_openai_shaped_sse() {
        // End-to-end through `Box<dyn Provider>`: Chat mode reuses the
        // legacy OpenAI body + parser, so a standard delta stream must decode.
        let body = concat!(
            "data: {\"choices\":[{\"delta\":{\"content\":\"He\"}}]}\n\n",
            "data: {\"choices\":[{\"delta\":{\"content\":\"y\"}}]}\n\n",
            "data: [DONE]\n\n"
        );
        let url = serve_once(vec![sse_response(body)]).await;
        let base = url.trim_end_matches('/').to_string();
        let provider = make_provider(
            ProviderKind::Compatible,
            None,
            "local-model".into(),
            Some(base),
            compat::CompatApiMode::Chat,
        );
        let mut tokens: Vec<String> = Vec::new();
        let mut on_token = |t: &str| tokens.push(t.to_string());
        let reply = provider
            .stream_chat(&[ChatMessage::text(Role::User, "hi")], &[], &mut on_token)
            .await
            .unwrap();
        assert_eq!(reply.full, "Hey");
        assert_eq!(tokens, vec!["He", "y"]);
    }

    #[test]
    fn drain_sse_lines_holds_incomplete_events_and_split_chars() {
        // 'é' is 0xC3 0xA9. Splitting mid-char across two pushes must not
        // corrupt it: decoding only ever runs on COMPLETE events, never on
        // raw stream chunks (a lossy per-chunk decode would mangle this).
        let event = "data: {\"type\":\"response.output_text.delta\",\"delta\":\"héllo\"}\n\n";
        let bytes = event.as_bytes();
        let split = bytes.iter().position(|b| *b == 0xC3).unwrap() + 1;

        let mut buf = Vec::new();
        buf.extend_from_slice(&bytes[..split]);
        assert!(drain_sse_lines(&mut buf).is_empty());

        buf.extend_from_slice(&bytes[split..]);
        let lines = drain_sse_lines(&mut buf);
        assert_eq!(lines.len(), 1);
        assert_eq!(
            openai::OpenAiProvider::parse_stream_line(&lines[0]),
            Some("héllo".into())
        );
        assert!(buf.is_empty());
    }

    #[test]
    fn drain_sse_lines_tolerates_crlf_boundaries() {
        let mut buf = b"data: {\"a\":1}\r\n\r\ndata: {\"b\":2}\n\n".to_vec();
        let lines = drain_sse_lines(&mut buf);
        assert_eq!(lines, vec!["data: {\"a\":1}", "data: {\"b\":2}"]);
        assert!(buf.is_empty());
    }

    #[test]
    fn drain_ndjson_lines_splits_on_newlines_holding_tail() {
        let mut buf = b"{\"a\":1}\n{\"b\":2}\n{\"part".to_vec();
        let lines = drain_ndjson_lines(&mut buf);
        assert_eq!(lines, vec!["{\"a\":1}", "{\"b\":2}"]);
        assert_eq!(buf, b"{\"part");
    }

    /// One-shot HTTP server: reads the request head, writes `writes` in
    /// order, returns the URL. Lets tests control exactly how the response
    /// body is fragmented on the wire.
    async fn serve_once(writes: Vec<Vec<u8>>) -> String {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            let (mut sock, _) = listener.accept().await.unwrap();
            let mut head = Vec::new();
            let mut byte = [0u8; 1];
            while !head.ends_with(b"\r\n\r\n") {
                if sock.read(&mut byte).await.unwrap_or(0) == 0 {
                    return;
                }
                head.push(byte[0]);
            }
            // Drain the request body before responding: on Windows,
            // dropping a socket that still holds unread receive data turns
            // the close abortive (RST), and hyper surfaces ConnectionReset
            // even though the response was already written.
            let lowered = String::from_utf8_lossy(&head).to_lowercase();
            if let Some(len) = lowered
                .split("\r\n")
                .find_map(|line| line.strip_prefix("content-length:"))
                .and_then(|value| value.trim().parse::<usize>().ok())
            {
                let mut rest = len;
                let mut buf = [0u8; 8192];
                while rest > 0 {
                    let want = rest.min(buf.len());
                    match sock.read(&mut buf[..want]).await.unwrap_or(0) {
                        0 => return,
                        n => rest -= n,
                    }
                }
            }
            for w in writes {
                if sock.write_all(&w).await.is_err() {
                    return;
                }
            }
            // Nothing inbound is unread, so shutdown lands as a clean FIN
            // instead of the RST a bare drop risks on Windows.
            let _ = sock.shutdown().await;
        });
        format!("http://{addr}/")
    }

    fn sse_response(body: &str) -> Vec<u8> {
        format!(
            "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\ncontent-length: {}\r\n\r\n{}",
            body.len(),
            body
        )
        .into_bytes()
    }

    #[tokio::test]
    async fn stream_sse_aborts_when_an_event_carries_error() {
        // Tokens already emitted are delivered, then the stream dies on the
        // error payload — a silent `None` would swallow a provider failure.
        let body = concat!(
            "data: {\"type\":\"response.output_text.delta\",\"delta\":\"Hi\"}\n\n",
            "data: {\"error\":{\"message\":\"boom\",\"code\":500}}\n\n"
        );
        let url = serve_once(vec![sse_response(body)]).await;
        let req = reqwest::Client::new().get(&url);
        let mut tokens: Vec<String> = Vec::new();
        let mut on_token = |t: &str| tokens.push(t.to_string());
        let err = stream_sse(req, openai::OpenAiProvider::parse_event, &mut on_token)
            .await
            .unwrap_err();
        assert!(matches!(err, LlmError::Http { status: 500, .. }), "{err:?}");
        assert_eq!(tokens, vec!["Hi"]);
    }

    #[tokio::test]
    async fn stream_sse_decodes_chars_split_across_tcp_writes() {
        // Same guarantee as the drain test, but through the real
        // bytes_stream() path with the body fragmented into two writes.
        let body = "data: {\"type\":\"response.output_text.delta\",\"delta\":\"héllo\"}\n\n";
        let head = format!(
            "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\ncontent-length: {}\r\n\r\n",
            body.len()
        );
        let bytes = body.as_bytes();
        let split = bytes.iter().position(|b| *b == 0xC3).unwrap() + 1;
        let url = serve_once(vec![
            head.into_bytes(),
            bytes[..split].to_vec(),
            bytes[split..].to_vec(),
        ])
        .await;
        let req = reqwest::Client::new().get(&url);
        let mut tokens: Vec<String> = Vec::new();
        let mut on_token = |t: &str| tokens.push(t.to_string());
        let reply = stream_sse(req, openai::OpenAiProvider::parse_event, &mut on_token)
            .await
            .unwrap();
        assert_eq!(reply.full, "héllo");
        assert_eq!(tokens, vec!["héllo"]);
    }

    #[tokio::test]
    async fn stream_sse_maps_401_to_auth() {
        let resp = b"HTTP/1.1 401 Unauthorized\r\ncontent-length: 2\r\n\r\nno".to_vec();
        let url = serve_once(vec![resp]).await;
        let req = reqwest::Client::new().get(&url);
        let mut on_token = |_: &str| {};
        let err = stream_sse(req, openai::OpenAiProvider::parse_event, &mut on_token)
            .await
            .unwrap_err();
        assert!(matches!(err, LlmError::Auth), "{err:?}");
    }

    #[tokio::test]
    async fn stream_ndjson_accumulates_lines_until_done() {
        let body = concat!(
            "{\"message\":{\"content\":\"Hel\"},\"done\":false}\n",
            "{\"message\":{\"content\":\"lo\"},\"done\":false}\n",
            "{\"message\":{\"content\":\"\"},\"done\":true}\n"
        );
        let resp = format!(
            "HTTP/1.1 200 OK\r\ncontent-type: application/x-ndjson\r\ncontent-length: {}\r\n\r\n{}",
            body.len(),
            body
        )
        .into_bytes();
        let url = serve_once(vec![resp]).await;
        let req = reqwest::Client::new().get(&url);
        let mut tokens: Vec<String> = Vec::new();
        let mut on_token = |t: &str| tokens.push(t.to_string());
        let reply = stream_ndjson(req, ollama::OllamaProvider::parse_event, &mut on_token)
            .await
            .unwrap();
        assert_eq!(reply.full, "Hello");
        assert_eq!(tokens, vec!["Hel", "lo"]);
    }

    #[test]
    fn agent_ids_roundtrip() {
        for (kind, id) in [
            (ProviderKind::ClaudeCode, "claude-code"),
            (ProviderKind::Codex, "codex"),
            (ProviderKind::Opencode, "opencode"),
            (ProviderKind::GeminiCli, "gemini-cli"),
            (ProviderKind::Devin, "devin"),
            (ProviderKind::Pi, "pi"),
        ] {
            assert_eq!(kind.as_str(), id);
            assert_eq!(ProviderKind::from_str(id), Some(kind));
        }
    }

    #[test]
    fn agents_are_key_optional_model_optional_cli_never_vision() {
        for kind in [
            ProviderKind::ClaudeCode,
            ProviderKind::Codex,
            ProviderKind::Opencode,
            ProviderKind::GeminiCli,
            ProviderKind::Devin,
            ProviderKind::Pi,
        ] {
            assert!(kind.key_optional(), "{kind:?}");
            assert!(kind.model_optional(), "{kind:?}");
            assert!(kind.is_cli(), "{kind:?}");
            assert!(!kind.is_vision(), "{kind:?}");
            assert!(super::static_models(kind).is_empty(), "{kind:?}");
            // Agent ids stay out of key management — auth is the CLI's own login.
            assert!(!crate::commands::is_key_management_provider(kind.as_str()));
        }
        // API providers unchanged.
        assert!(!ProviderKind::OpenAi.is_cli());
        assert!(!ProviderKind::OpenAi.model_optional());
        assert!(!ProviderKind::Ollama.model_optional());
        assert_eq!(ProviderKind::from_str("claude"), None); // bare name rejected
    }

    #[test]
    fn agents_append_after_compatible_in_catalog() {
        let ids: Vec<&str> = ProviderKind::ALL.iter().map(|k| k.as_str()).collect();
        assert_eq!(
            ids,
            [
                "openai",
                "anthropic",
                "gemini",
                "openrouter",
                "ollama",
                "compatible",
                "claude-code",
                "codex",
                "opencode",
                "gemini-cli",
                "devin",
                "pi",
            ]
        );
    }
}

#[cfg(test)]
mod tool_accumulator_tests {
    use super::*;

    #[test]
    fn indexed_events_complete_on_stop() {
        let mut acc = ToolAccumulator::default();
        acc.push(ToolStreamEvent::Start {
            index: 0,
            id: "c1".into(),
            name: "clipboard_write".into(),
        });
        acc.push(ToolStreamEvent::ArgsDelta {
            index: 0,
            json: "{\"text\":".into(),
        });
        acc.push(ToolStreamEvent::ArgsDelta {
            index: 0,
            json: "\"hi\"}".into(),
        });
        acc.push(ToolStreamEvent::Stop { index: 0 });
        let calls = acc.finish();
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].name, "clipboard_write");
        assert_eq!(calls[0].arguments["text"], "hi");
    }

    #[test]
    fn unfinished_slots_flush_at_finish() {
        let mut acc = ToolAccumulator::default();
        acc.push(ToolStreamEvent::Start {
            index: 0,
            id: "c".into(),
            name: "x".into(),
        });
        acc.push(ToolStreamEvent::ArgsDelta {
            index: 0,
            json: "{}".into(),
        });
        // no Stop — finish() must still emit the call
        assert_eq!(acc.finish().len(), 1);
    }

    #[test]
    fn complete_events_append_directly() {
        let mut acc = ToolAccumulator::default();
        acc.push(ToolStreamEvent::Complete(ToolCall {
            id: "g1".into(),
            name: "notify".into(),
            arguments: serde_json::json!({}),
        }));
        assert_eq!(acc.finish()[0].id, "g1");
    }

    #[test]
    fn malformed_args_degrade_to_empty_object() {
        let mut acc = ToolAccumulator::default();
        acc.push(ToolStreamEvent::Start {
            index: 0,
            id: "c".into(),
            name: "x".into(),
        });
        acc.push(ToolStreamEvent::ArgsDelta {
            index: 0,
            json: "not json".into(),
        });
        acc.push(ToolStreamEvent::Stop { index: 0 });
        assert_eq!(acc.finish()[0].arguments, serde_json::json!({}));
    }

    #[test]
    fn stop_without_start_is_a_noop() {
        let mut acc = ToolAccumulator::default();
        acc.push(ToolStreamEvent::Stop { index: 3 });
        assert!(acc.finish().is_empty());
    }
}
