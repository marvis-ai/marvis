# OpenAI Responses API Migration Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Migrate OpenAI-style generation requests to the Responses API while adding a compatible-endpoint `auto | responses | chat` mode that preserves Chat Completions only as an explicit or automatic compatibility path.

**Architecture:** Rework `llm::openai` into a dual wire-format module: Responses is the primary serializer/parser and Chat Completions remains a small legacy path for compatible endpoints. `llm::compat` carries the configured API mode, uses Responses-first routing, and falls back only at the initial HTTP boundary. Persist and expose `compat.api_mode` through Rust config, provider construction, and the Preferences webview.

**Tech Stack:** Tauri 2, Rust 2021, reqwest SSE streams, serde_json, React/TypeScript, Bun tests, cargo tests.

## Global Constraints

- Do not use `previous_response_id`, Conversations, or Responses built-in tools.
- Omit `store` from every Responses request.
- Keep `/models` validation unchanged; validation must not spend generation tokens.
- Do not alter Anthropic, Gemini, Ollama, or coding-agent adapters.
- API keys stay redacted from `Debug` output and user-visible errors.
- Never fall back after a Responses stream has started or after any token has been emitted.
- Use the existing typed `configSet` command wrapper in the webview; no direct component `invoke`/`listen` calls.
- Keep unrelated dirty files untouched: `windows/layout.rs`, `windows/pool.rs`, `ChatSection.tsx`, `HistorySection.tsx`, `ListenSection.tsx`, and `Bar.tsx` are user changes.

---

### Task 1: Responses wire format in the hosted OpenAI adapter

**Files:**
- Modify: `apps/native/src-tauri/src/llm/openai.rs`
- Modify: `apps/native/src-tauri/src/llm/mod.rs` (shared-stream tests only)

**Interfaces:**
- Consumes: existing `ChatMessage`, `ContentPart`, `ParsedLine`, `TokenUsage`, `stream_sse`.
- Produces for later tasks:
  - `pub(crate) fn responses_request_body(model: &str, msgs: &[ChatMessage]) -> serde_json::Value`
  - `pub(crate) fn chat_request_body(model: &str, msgs: &[ChatMessage]) -> serde_json::Value`
  - `pub(crate) fn parse_responses_event(line: &str) -> Result<ParsedLine, LlmError>`
  - `pub(crate) fn parse_chat_event(line: &str) -> Result<ParsedLine, LlmError>`

- [ ] **Step 1: Replace the OpenAI adapter tests with failing Responses tests**

In `apps/native/src-tauri/src/llm/openai.rs`, replace the Chat Completions expectations with these exact behaviors:

```rust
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
fn openai_skips_non_token_events() {
    assert_eq!(
        OpenAiProvider::parse_stream_line(
            r#"data: {"type":"response.created","response":{"usage":null}}"#
        ),
        None
    );
    assert_eq!(OpenAiProvider::parse_stream_line(": keepalive"), None);
    assert_eq!(OpenAiProvider::parse_stream_line("event: response.created"), None);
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
fn openai_body_uses_responses_input() {
    let p = OpenAiProvider::new(None, "gpt-4o".into());
    let body = p.request_body(&[
        ChatMessage::text(Role::System, "be brief"),
        ChatMessage::text(Role::User, "hi"),
        ChatMessage::text(Role::Assistant, "hello"),
    ]);
    assert_eq!(body["model"], "gpt-4o");
    assert_eq!(body["stream"], true);
    assert_eq!(body["max_output_tokens"], 2048);
    assert!(body.get("max_tokens").is_none());
    assert!(body.get("messages").is_none());
    assert_eq!(body["input"][0]["role"], "system");
    assert_eq!(body["input"][0]["content"], "be brief");
    assert_eq!(body["input"][2]["role"], "assistant");
    assert_eq!(body["input"][2]["content"], "hello");
}

#[test]
fn openai_body_encodes_images_as_responses_input_parts() {
    let p = OpenAiProvider::new(None, "gpt-4o".into());
    let body = p.request_body(&[ChatMessage::user_with_image("see", vec![1, 2, 3])]);
    assert_eq!(body["input"][0]["content"][0]["type"], "input_text");
    assert_eq!(body["input"][0]["content"][1]["type"], "input_image");
    assert_eq!(
        body["input"][0]["content"][1]["image_url"],
        "data:image/jpeg;base64,AQID"
    );
}
```

Also update the shared-stream tests in `apps/native/src-tauri/src/llm/mod.rs` so their sample SSE chunks use Responses events instead of `choices[].delta`:

```rust
"data: {\"type\":\"response.output_text.delta\",\"delta\":\"He\"}\n\n"
```

- [ ] **Step 2: Run the Rust OpenAI tests and verify they fail**

Run:

```sh
cd apps/native/src-tauri && cargo test llm::openai -- --nocapture
```

Expected: FAIL, because the adapter still parses `choices[0].delta.content` and serializes `messages`/`max_tokens`.

- [ ] **Step 3: Implement dual Responses/Chat wire support in `openai.rs`**

Change the endpoint constant and public surface:

```rust
const RESPONSES_URL: &str = "https://api.openai.com/v1/responses";
const MODELS_URL: &str = "https://api.openai.com/v1/models";
```

Keep the existing Chat Completions serializer as `chat_request_body` (same body currently produced by `request_body`). Add the Responses serializer:

```rust
pub(crate) fn responses_request_body(model: &str, msgs: &[ChatMessage]) -> Value {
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
                    })
                    .collect::<Vec<_>>())
            } else {
                json!(m
                    .content
                    .iter()
                    .filter_map(|p| match p {
                        ContentPart::Text(t) => Some(t.as_str()),
                        ContentPart::ImageJpeg(_) => None,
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
```

Rename the current parser to `parse_chat_event`. Add `parse_responses_event`:

```rust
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
        return Err(super::stream_error(&v));
    }
    if v["type"].as_str() == Some("response.failed") {
        let err = &v["response"]["error"];
        return Err(if err.is_null() {
            super::map_http_error(0, "response failed")
        } else {
            super::stream_error(err)
        });
    }
    if let Some(err) = v.get("error").filter(|e| !e.is_null()) {
        return Err(super::stream_error(err));
    }

    let usage = v["response"]
        .get("usage")
        .filter(|u| !u.is_null())
        .map(|u| TokenUsage {
            input: u["input_tokens"].as_u64(),
            output: u["output_tokens"].as_u64(),
        });
    let token = (v["type"].as_str() == Some("response.output_text.delta"))
        .then(|| v["delta"].as_str())
        .flatten()
        .filter(|s| !s.is_empty())
        .map(String::from);
    Ok(ParsedLine { token, usage })
}
```

Make `OpenAiProvider::parse_event` delegate to `parse_responses_event`, make `request_body` delegate to `responses_request_body`, and post to `RESPONSES_URL`.

- [ ] **Step 4: Run focused tests and then all Rust LLM tests**

Run:

```sh
cd apps/native/src-tauri && cargo test llm::openai -- --nocapture
cd apps/native/src-tauri && cargo test llm:: -- --nocapture
```

Expected: PASS. Tests that still mention Chat Completions sample events in shared SSE helpers may fail until their fixtures are updated; update only those fixture strings.

- [ ] **Step 5: Commit**

```sh
git add apps/native/src-tauri/src/llm/openai.rs apps/native/src-tauri/src/llm/mod.rs
git commit -m "Migrate hosted OpenAI requests to Responses API"
```

---

### Task 2: Compatible API mode, fallback routing, and Rust config plumbing

**Files:**
- Modify: `apps/native/src-tauri/src/llm/mod.rs`
- Modify: `apps/native/src-tauri/src/llm/compat.rs`
- Modify: `apps/native/src-tauri/src/config/prefs.rs`
- Modify: `apps/native/src-tauri/src/config/mod.rs`
- Modify: `apps/native/src-tauri/src/commands/config.rs`
- Modify: `apps/native/src-tauri/src/commands/providers.rs`
- Modify: `apps/native/src-tauri/src/memory/mod.rs`
- Modify: `apps/native/src-tauri/src/config/tests.rs`
- Modify: `apps/native/src-tauri/src/tests.rs` only if factory signature assertions require it

**Interfaces:**
- Consumes Task 1's `responses_request_body`, `chat_request_body`, `parse_responses_event`, and `parse_chat_event`.
- Produces:
  - `pub enum CompatApiMode { Auto, Responses, Chat }`
  - `CompatApiMode::from_config(raw: &str) -> CompatApiMode`
  - `CompatApiMode::as_str(&self) -> &'static str`
  - `pub(crate) async fn stream_sse_response(resp: reqwest::Response, parse: LineParser, on_token: ...) -> Result<StreamReply, LlmError>`
  - `CompatProvider::new(api_key, model, base_url, api_mode)`
  - `make_provider(kind, api_key, model, base_url, compat_api_mode)`

- [ ] **Step 1: Write failing Rust tests for config mode and fallback classification**

Add to `apps/native/src-tauri/src/config/tests.rs`:

```rust
#[test]
fn compat_api_mode_defaults_and_normalizes_invalid_values() {
    let cfg = Config::default();
    assert_eq!(cfg.compat.api_mode, "auto");

    let dir = tempfile_dir();
    let path = dir.join("config.toml");
    std::fs::write(&path, "[compat]\napi_mode = \"bogus\"\n").unwrap();
    let cfg = Config::load_from(&path).unwrap();
    assert_eq!(cfg.compat.api_mode, "auto");

    std::fs::write(&path, "[compat]\napi_mode = \"responses\"\n").unwrap();
    let cfg = Config::load_from(&path).unwrap();
    assert_eq!(cfg.compat.api_mode, "responses");
}
```

Add to `apps/native/src-tauri/src/llm/compat.rs` tests:

```rust
#[test]
fn api_mode_parses_only_the_three_supported_values() {
    assert_eq!(CompatApiMode::from_config("auto"), CompatApiMode::Auto);
    assert_eq!(CompatApiMode::from_config("responses"), CompatApiMode::Responses);
    assert_eq!(CompatApiMode::from_config("chat"), CompatApiMode::Chat);
    assert_eq!(CompatApiMode::from_config("bogus"), CompatApiMode::Auto);
}

#[test]
fn responses_unsupported_only_matches_initial_route_failures() {
    assert!(responses_unsupported(&LlmError::Http { status: 404, message: "not found".into() }));
    assert!(responses_unsupported(&LlmError::Http { status: 405, message: "method".into() }));
    assert!(responses_unsupported(&LlmError::Http { status: 501, message: "unimplemented".into() }));
    assert!(responses_unsupported(&LlmError::Http { status: 400, message: "unknown endpoint /responses".into() }));
    assert!(!responses_unsupported(&LlmError::Http { status: 400, message: "unsupported model".into() }));
    assert!(!responses_unsupported(&LlmError::Http { status: 401, message: "unauthorized".into() }));
}

#[test]
fn openrouter_is_pinned_to_responses() {
    let p = CompatProvider::openrouter(Some("sk-or-x".into()), "m".into());
    assert_eq!(p.api_mode, CompatApiMode::Responses);
    assert_eq!(p.url("responses").unwrap(), "https://openrouter.ai/api/v1/responses");
}
```

- [ ] **Step 2: Run focused tests and verify they fail**

Run:

```sh
cd apps/native/src-tauri && cargo test compat_api_mode -- --nocapture
cd apps/native/src-tauri && cargo test api_mode_parses -- --nocapture
```

Expected: FAIL with missing `api_mode`, `CompatApiMode`, or `responses_unsupported`.

- [ ] **Step 3: Factor a response-boundary streaming helper**

In `apps/native/src-tauri/src/llm/mod.rs`, split the current send/check logic from the drain loop:

```rust
pub(crate) async fn stream_sse(
    req: reqwest::RequestBuilder,
    parse: LineParser,
    on_token: &mut (dyn FnMut(&str) + Send),
) -> Result<StreamReply, LlmError> {
    let resp = check_status(req.send().await?).await?;
    stream_sse_response(resp, parse, on_token).await
}

pub(crate) async fn stream_sse_response(
    resp: reqwest::Response,
    parse: LineParser,
    on_token: &mut (dyn FnMut(&str) + Send),
) -> Result<StreamReply, LlmError> {
    stream_lines_response(resp, drain_sse_lines, parse, on_token).await
}
```

Refactor the existing `stream_lines` body into `stream_lines_response(resp, drain, parse, on_token)` without changing token/usage semantics. `stream_ndjson` can continue using the existing request-level helper or be refactored the same way; do not alter Ollama behavior.

- [ ] **Step 4: Implement `CompatApiMode` and mode-aware routing**

In `apps/native/src-tauri/src/llm/compat.rs` add:

```rust
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CompatApiMode {
    Auto,
    Responses,
    Chat,
}

impl CompatApiMode {
    pub fn from_config(raw: &str) -> Self {
        match raw.trim() {
            "responses" => Self::Responses,
            "chat" => Self::Chat,
            _ => Self::Auto,
        }
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Responses => "responses",
            Self::Chat => "chat",
        }
    }
}
```

Add `api_mode: CompatApiMode` to `CompatProvider`; `new` takes it as a fourth argument. `openrouter` constructs with `CompatApiMode::Responses`.

Routing implementation shape:

```rust
async fn stream_responses(&self, msgs, on_token, allow_fallback) -> Result<StreamReply, LlmError> {
    self.preflight()?;
    let req = self
        .authed(self.client.post(self.url("responses")?))
        .json(&responses_request_body(&self.model, msgs));
    if !allow_fallback {
        return super::stream_sse(req, parse_responses_event, on_token).await;
    }

    let resp = req.send().await?;
    let resp = match super::check_status(resp).await {
        Ok(resp) => resp,
        Err(err) if responses_unsupported(&err) => {
            return self.stream_legacy_chat(msgs, on_token).await;
        }
        Err(err) => return Err(err),
    };
    super::stream_sse_response(resp, parse_responses_event, on_token).await
}

async fn stream_legacy_chat(&self, msgs, on_token) -> Result<StreamReply, LlmError> {
    self.preflight()?;
    let req = self
        .authed(self.client.post(self.url("chat/completions")?))
        .json(&chat_request_body(&self.model, msgs));
    super::stream_sse(req, parse_chat_event, on_token).await
}
```

`stream_chat_inner` dispatches:

```rust
match self.api_mode {
    CompatApiMode::Chat => self.stream_legacy_chat(msgs, on_token).await,
    CompatApiMode::Responses => self.stream_responses(msgs, on_token, false).await,
    CompatApiMode::Auto => self.stream_responses(msgs, on_token, true).await,
}
```

Implement `responses_unsupported` exactly as tested: 404/405/501 always; 400/422 only when the lowercase message contains one of `unknown endpoint`, `not implemented`, `no route`, `cannot post`, `/responses`, `responses api`, or `route not found`.

- [ ] **Step 5: Persist and validate `compat.api_mode`**

In `apps/native/src-tauri/src/config/prefs.rs`:

```rust
pub struct CompatPrefs {
    #[serde(skip_serializing_if = "String::is_empty")]
    pub name: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub base_url: String,
    #[serde(default = "default_compat_api_mode")]
    pub api_mode: String,
}

pub fn default_compat_api_mode() -> String {
    "auto".into()
}

impl Default for CompatPrefs {
    fn default() -> Self {
        Self {
            name: String::new(),
            base_url: String::new(),
            api_mode: default_compat_api_mode(),
        }
    }
}

pub(crate) fn valid_compat_api_mode(value: &str) -> bool {
    matches!(value.trim(), "auto" | "responses" | "chat")
}
```

In `config/mod.rs` normalization:

```rust
self.compat.api_mode = self.compat.api_mode.trim().to_string();
if !valid_compat_api_mode(&self.compat.api_mode) {
    self.compat.api_mode = default_compat_api_mode();
}
```

In `commands/config.rs` add a write arm before the fallthrough:

```rust
"compat.api_mode" => {
    let v = value
        .as_str()
        .ok_or("compat.api_mode must be a string")?
        .trim();
    if !config::valid_compat_api_mode(v) {
        return Err(format!("unknown compatible API mode {v:?}"));
    }
    cfg.compat.api_mode = v.to_string();
}
```

Update the command documentation in `commands/config.rs` and `apps/native/src/lib/commands.ts` in Task 3.

- [ ] **Step 6: Thread the mode through provider construction**

Change `make_provider` in `llm/mod.rs` to accept `compat_api_mode: CompatApiMode` as a fifth argument and pass it to `CompatProvider::new`. Update every call site:

- `commands/providers.rs`: `provider_args` returns `(String, Option<String>, CompatApiMode)`; chain, vision, keystore validation use `CompatApiMode::from_config(&cfg.compat.api_mode)`.
- `memory/mod.rs`: same conversion when building the Memory provider.
- Rust tests: pass `CompatApiMode::Auto` unless testing another mode.

Example conversion helper in `commands/providers.rs`:

```rust
pub(crate) fn provider_args(
    state: &AppState,
    kind: ProviderKind,
) -> (String, Option<String>, llm::compat::CompatApiMode) {
    let cfg = state.config.lock();
    let model = cfg.providers.model_for(kind.as_str());
    let base_url = Some(cfg.compat.base_url.clone()).filter(|u| !u.is_empty());
    let api_mode = llm::compat::CompatApiMode::from_config(&cfg.compat.api_mode);
    (model, base_url, api_mode)
}
```

- [ ] **Step 7: Add end-to-end fallback tests**

In `llm/mod.rs` or `llm/compat.rs` tests, use the existing `serve_once`-style local server pattern where practical, or add a small two-response server helper inside `compat.rs` tests:

1. First request to `/responses` returns `404`.
2. Second request to `/chat/completions` returns Chat Completions SSE deltas `He` + `y`.
3. `CompatApiMode::Auto` returns full reply `Hey`.
4. `CompatApiMode::Responses` returns the 404 error and does not issue a second request.
5. `CompatApiMode::Chat` posts directly to `/chat/completions`.

The helper must read the request path and body before responding so the test can assert the paths. Do not use real network access.

- [ ] **Step 8: Run Rust verification**

Run:

```sh
cd apps/native/src-tauri && cargo test llm::compat -- --nocapture
cd apps/native/src-tauri && cargo test config:: -- --nocapture
cd apps/native/src-tauri && cargo test
```

Expected: PASS with no warnings introduced by this task.

- [ ] **Step 9: Commit**

```sh
git add apps/native/src-tauri/src/llm/mod.rs apps/native/src-tauri/src/llm/compat.rs apps/native/src-tauri/src/config/prefs.rs apps/native/src-tauri/src/config/mod.rs apps/native/src-tauri/src/commands/config.rs apps/native/src-tauri/src/commands/providers.rs apps/native/src-tauri/src/memory/mod.rs apps/native/src-tauri/src/config/tests.rs apps/native/src-tauri/src/tests.rs
git commit -m "Add compatible endpoint API modes and Responses fallback"
```

---

### Task 3: Preferences webview types, control, and mode-aware endpoint copy

**Files:**
- Modify: `apps/native/src/lib/commands.ts`
- Modify: `apps/native/src/lib/providers.ts`
- Modify: `apps/native/src/components/prefs/ProviderCard.tsx`
- Modify: `apps/native/src/components/prefs/VisionSection.tsx`
- Modify: `apps/native/src/__tests__/components/prefs/ProviderCard.test.tsx`
- Create only if needed: `apps/native/src/__tests__/components/prefs/VisionSection.test.tsx` (prefer extending existing coverage patterns; do not create a large duplicate harness if ProviderCard coverage is sufficient)

**Interfaces:**
- Consumes Rust `compat.api_mode` serialized on `Config`.
- Produces:
  - `export type CompatApiMode = 'auto' | 'responses' | 'chat'`
  - `compatApiMode(raw: string | undefined) -> CompatApiMode`
  - `compatGenerationPath(mode: CompatApiMode) -> 'responses' | 'chat/completions'`

- [ ] **Step 1: Write failing webview tests**

Extend `ProviderCard.test.tsx` with a compatible-provider render:

```tsx
test('compatible provider writes api mode and shows the mode-aware endpoint', async () => {
  const c = {
    ...config(),
    compat: {
      name: 'Groq',
      base_url: 'https://api.groq.com/openai/v1',
      api_mode: 'auto',
    },
  } as unknown as Config;
  await render([], c, false, 'compatible');
  await act(async () => expander().click());

  expect(host.textContent).toContain('https://api.groq.com/openai/v1/responses');
  const responses = [...host.querySelectorAll('button')].find(
    (b) => b.textContent === 'Responses',
  ) as HTMLButtonElement;
  await act(async () => responses.click());
  expect(calls).toContainEqual(['config_set', 'compat.api_mode', 'responses']);
});
```

Update the existing Tauri mock so `config_set` records:

```ts
if (command === 'config_set') {
  calls.push(['config_set', args!.key as string, args!.value as string]);
  return Promise.resolve(config());
}
```

Add a VisionSection test only if the existing test harness can be reused without copying large setup; otherwise manually verify the text through the shared helper unit test in `providers.ts` if one exists. Do not create redundant harness complexity.

- [ ] **Step 2: Run the focused webview test and verify it fails**

Run:

```sh
cd apps/native && bun test src/__tests__/components/prefs/ProviderCard.test.tsx
```

Expected: FAIL because `api_mode`, the segmented control, and mode-aware endpoint copy do not exist.

- [ ] **Step 3: Add TypeScript config types and helpers**

In `apps/native/src/lib/commands.ts`:

```ts
export type CompatApiMode = 'auto' | 'responses' | 'chat';

export interface CompatPrefs {
  name: string;
  base_url: string;
  api_mode: CompatApiMode;
}
```

Update the `configSet` comment to include ``compat.api_mode`` (`'auto'|'responses'|'chat'`).

In `apps/native/src/lib/providers.ts`:

```ts
import type { CompatApiMode } from './commands';

export const compatApiMode = (raw: string | undefined): CompatApiMode =>
  raw === 'responses' || raw === 'chat' ? raw : 'auto';

export const compatGenerationPath = (mode: CompatApiMode) =>
  mode === 'chat' ? 'chat/completions' : 'responses';
```

- [ ] **Step 4: Add the segmented control and endpoint copy in `ProviderCard.tsx`**

Import `Seg` beside `Switch`:

```ts
import { Seg, Switch } from './bits';
```

Inside the component:

```ts
const apiMode = compatApiMode(config?.compat.api_mode);
const setApiMode = (mode: CompatApiMode) => {
  void configSet('compat.api_mode', mode)
    .then(data.setConfig)
    .catch(() => setError('Could not save API mode'));
};
```

Render inside the `def.compat` section after the endpoint input rows:

```tsx
<div className='mb-2 flex items-center gap-2'>
  <span className={LBL}>API</span>
  <Seg
    options={[
      { id: 'auto', label: 'Auto' },
      { id: 'responses', label: 'Responses' },
      { id: 'chat', label: 'Chat' },
    ]}
    value={apiMode}
    onChange={setApiMode}
    ariaLabel='Compatible endpoint API mode'
  />
</div>
```

Replace the hard-coded `/chat/completions` copy with:

```tsx
<span className={NUM}>
  {config!.compat.base_url}/{compatGenerationPath(apiMode)}
</span>
{apiMode === 'auto' ? ' · falls back to chat/completions when unsupported' : ''}
```

Keep the text concise; do not add a new settings section.

- [ ] **Step 5: Make the Vision tab mode-aware**

In `VisionSection.tsx`, import `compatApiMode` and `compatGenerationPath`, compute:

```ts
const apiMode = compatApiMode(config?.compat.api_mode);
```

Replace the hard-coded copy with the same `compatGenerationPath(apiMode)` path and append the auto fallback note only when `apiMode === 'auto'`.

- [ ] **Step 6: Run webview verification**

Run:

```sh
cd apps/native && bun test src/__tests__/components/prefs/ProviderCard.test.tsx
cd apps/native && bun test
```

Expected: PASS.

- [ ] **Step 7: Commit**

```sh
git add apps/native/src/lib/commands.ts apps/native/src/lib/providers.ts apps/native/src/components/prefs/ProviderCard.tsx apps/native/src/components/prefs/VisionSection.tsx apps/native/src/__tests__/components/prefs/ProviderCard.test.tsx
git commit -m "Expose compatible endpoint API mode in settings"
```

---

### Task 4: End-to-end audit and final verification

**Files:**
- Review only: all files changed in Tasks 1-3
- Possibly modify: tests or comments only when verification exposes a mismatch

**Interfaces:**
- Consumes all previous interfaces.
- Produces no new API surface.

- [ ] **Step 1: Audit endpoint references**

Run:

```sh
rg -n "chat/completions|v1/responses|api_mode|max_output_tokens|max_tokens" apps/native/src-tauri/src apps/native/src
```

Expected remaining `chat/completions` references are limited to:
- the legacy compatible serializer/path;
- auto fallback copy/tests;
- explicit chat mode copy/tests;
- historical docs/specs/plans.

No hosted OpenAI constant may point to `/v1/chat/completions`.

- [ ] **Step 2: Audit construction propagation**

Run:

```sh
rg -n "make_provider\(|CompatProvider::new\(|provider_args\(" apps/native/src-tauri/src
```

Expected: every production call passes the configured compatible API mode. Test-only calls pass explicit modes.

- [ ] **Step 3: Run complete verification**

Run:

```sh
cd apps/native/src-tauri && cargo test
cd apps/native && bun test
```

Expected: all tests pass. If either command fails, fix the root cause and rerun the same command before continuing.

- [ ] **Step 4: Review the diff for scope and secrets**

Run:

```sh
git status --short
git diff --stat main...HEAD 2>/dev/null || git diff --stat
git diff -- apps/native/src-tauri/src/llm/openai.rs apps/native/src-tauri/src/llm/compat.rs apps/native/src/components/prefs/ProviderCard.tsx
```

Expected: no API keys, no unrelated user dirty-file edits, no formatting-only churn in untouched files.

- [ ] **Step 5: Final commit if verification required fixes**

```sh
git add <only-files-touched-by-verification-fixes>
git commit -m "Verify OpenAI Responses migration"
```

Do not use directory-wide staging here. Do not stage or commit unrelated user-modified files listed in Global Constraints.

## Self-review notes

- Spec coverage: Tasks 1-4 cover hosted OpenAI Responses migration, OpenRouter Responses routing, compatible `auto|responses|chat` modes, bounded fallback, request/ streaming conversion, usage parsing, config persistence, provider construction propagation, UI control/copy, and Rust/webview verification.
- Placeholder scan: no TBD/TODO or unwritten implementation step is intentional.
- Type consistency: later tasks consume exactly `responses_request_body`, `chat_request_body`, `parse_responses_event`, `parse_chat_event`, `CompatApiMode`, `stream_sse_response`, `compatApiMode`, and `compatGenerationPath` as defined above.
