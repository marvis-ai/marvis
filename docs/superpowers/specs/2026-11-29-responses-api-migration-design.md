# OpenAI Responses API Migration — Design

Date: 2026-11-29  
Branch: `feature/add_code_agents_to_marvis`  
Scope: `apps/native` — Rust LLM adapters, provider construction, persisted compatible-endpoint preferences, and the Preferences webview.

## Context

Marvis currently sends OpenAI-style generation requests through the Chat
Completions SSE API:

- hosted OpenAI posts to `https://api.openai.com/v1/chat/completions`;
- OpenRouter and the arbitrary OpenAI-compatible endpoint share
  `llm::compat`, which posts to `{base}/chat/completions`.

OpenAI now recommends the Responses API for new integrations. Its request
shape, streaming events, and token-usage fields differ from Chat Completions.
OpenRouter also exposes an OpenAI-compatible Responses endpoint, but many
arbitrary compatible servers (local vLLM, LM Studio, and older OpenAI shims)
still implement only Chat Completions.

The migration must therefore make Responses the primary OpenAI-style wire
format without making existing compatible endpoints unexpectedly unusable.

## Decisions already made

- Migrate every OpenAI-style generation path to Responses first.
- Omit the Responses `store` field rather than setting it explicitly.
- Add a configurable API mode for the arbitrary compatible endpoint.
- Hosted OpenAI and OpenRouter do not expose that mode: they always use
  Responses.
- Generic compatible endpoints support `auto`, `responses`, and `chat` modes.
- The default is `auto`: Responses first, with a bounded compatibility retry
  through Chat Completions when the endpoint appears not to implement
  Responses.

## Goals

- Use `POST /v1/responses` for hosted OpenAI generation requests.
- Use `POST /api/v1/responses` for OpenRouter generation requests.
- Add `compat.api_mode = "auto" | "responses" | "chat"` for the arbitrary
  OpenAI-compatible endpoint.
- Preserve streaming token delivery, full-reply accumulation, image input, and
  token-usage reporting.
- Preserve existing multi-turn conversation behavior without relying on
  server-side response state.
- Surface provider and stream errors loudly; never hide a generation failure
  behind fallback logic.
- Keep Chat Completions only as the explicit compatible-endpoint `chat` mode
  and as the bounded `auto` compatibility fallback.

## Non-goals

- No use of `previous_response_id`, OpenAI Conversations, or server-side
  conversation state.
- No built-in Responses tools (web search, file search, code interpreter,
  computer use, MCP, or image generation).
- No change to Anthropic, Gemini, Ollama, or local coding-agent adapters.
- No change to `/models` validation. Validation remains a cheap reachability
  and auth probe and must not spend generation tokens.
- No response storage or retrieval UI.
- No automatic migration of arbitrary compatible endpoints away from a user
  explicitly selected `chat` mode.

## API mode behavior

`[compat]` gains `api_mode`:

```toml
[compat]
name = "Groq"
base_url = "https://api.groq.com/openai/v1"
api_mode = "auto"
```

The persisted values are:

| Value | Behavior |
| --- | --- |
| `auto` | Try `{base}/responses` first. If the initial HTTP failure indicates that Responses is unsupported, retry the same generation once through `{base}/chat/completions`. |
| `responses` | Use `{base}/responses` only. Errors surface directly. |
| `chat` | Use the existing `{base}/chat/completions` request path only. |

A missing, empty, or invalid hand-edited value normalizes to `auto`.
OpenRouter's first-class provider is pinned to Responses behavior regardless
of this setting because the setting belongs to the arbitrary compatible
endpoint.

## Request conversion

The shared OpenAI-style request builder gains separate Responses and legacy
Chat Completions serializers.

Responses generation bodies use:

```json
{
  "model": "gpt-4o",
  "stream": true,
  "temperature": 0.7,
  "max_output_tokens": 2048,
  "input": []
}
```

`store` is omitted entirely.

Chat history maps to Responses `input` in order. Text-only messages use the
official simple string content form:

```json
{ "type": "message", "role": "assistant", "content": "previous answer" }
```

This is deliberate: OpenAI's manual conversation-state examples use string
content for assistant turns, while typed assistant output parts have a
different schema and semantics. Multiple adjacent text parts in Marvis's
internal `ChatMessage` concatenate into the string without adding separators.

Image-bearing user messages use typed input parts:

```json
{
  "type": "message",
  "role": "user",
  "content": [
    { "type": "input_text", "text": "what is shown?" },
    {
      "type": "input_image",
      "image_url": "data:image/jpeg;base64,…"
    }
  ]
}
```

`system` roles remain `system` rather than being rewritten to `developer`.
The migration should not change prompt hierarchy semantics, and the Responses
schema accepts `system` input messages.

## Streaming conversion

The Responses parser consumes semantic SSE events rather than Chat
Completions chunks:

| Event | Handling |
| --- | --- |
| `response.output_text.delta` | Emit `delta` as one token and append it to the full reply. |
| `response.completed` | Read `response.usage.input_tokens` and `response.usage.output_tokens`. |
| `response.incomplete` | Read usage the same way; the partial reply remains valid, matching the existing no-finish-reason behavior. |
| `response.failed` | Abort with the response error message/code. |
| `error` | Abort with the event message/code. |
| All other events | Ignore. |

Malformed `data:` JSON remains a stream corruption error. Empty `data:`,
`[DONE]`, comments, keepalives, and `event:` lines remain ignored by the
shared SSE machinery.

## Auto fallback boundary

Fallback is allowed only in the compatible endpoint's `auto` mode and only
before any token has streamed.

The initial HTTP status triggers fallback as follows:

- 404, 405, and 501 always indicate a missing or unimplemented route.
- 400 and 422 trigger fallback only when the error text contains explicit
  route/support language such as `unknown endpoint`, `unsupported`,
  `not implemented`, `no route`, `cannot post`, or `/responses`.
- Other statuses do not trigger fallback.
- A Responses stream error after a successful HTTP response never triggers
  fallback.
- If any token has already been emitted, no retry may occur.

This distinction matters because a partially emitted answer must never be
followed by a duplicate or contradictory answer from the legacy endpoint.

## Provider construction

`llm::compat::CompatProvider` carries the API mode alongside its base URL.
The constructors behave as follows:

- `CompatProvider::new` accepts the configured mode for the arbitrary
  endpoint.
- `CompatProvider::openrouter` pins Responses mode.
- `OpenAiProvider` uses Responses mode unconditionally.

The mode is threaded through every construction path that can use the
compatible endpoint:

- Ask failover candidates;
- the fallback vision describer;
- Memory extraction;
- key validation;
- provider construction tests.

`/models` listing and validation remain unchanged for every mode.

## Preferences UI

Settings → Providers → the compatible endpoint gains a compact segmented
control using the existing `Seg` component:

- `Auto`
- `Responses`
- `Chat`

The control writes `compat.api_mode` through the typed `configSet` wrapper.
No component calls Tauri `invoke` directly.

The endpoint explanation in the provider card reflects the selected mode:

- `auto`: posts to `{base}/responses`, with Chat Completions compatibility
  retry when needed;
- `responses`: posts to `{base}/responses`;
- `chat`: posts to `{base}/chat/completions`.

The Vision tab's compatible-endpoint note uses the same mode-aware endpoint
text. Onboarding does not need a mode control because `auto` is the correct
first-run default; users can change the mode later in Settings.

## Error handling and privacy

- Missing keys, missing endpoints, HTTP failures, malformed streams, and
  multimodal rejection mapping keep their existing `LlmError` behavior.
- Responses error codes are often strings rather than numeric HTTP-like
  codes; stream errors preserve the message and use status `0` when no numeric
  code exists, matching the existing stream-error convention.
- API keys remain redacted from `Debug` output and never appear in error
  messages.
- Because `store` is omitted, this design does not change OpenAI data-retention
  behavior beyond the API migration itself. Requests remain stateless from
  Marvis's perspective: full conversation history is sent on each generation.

## Testing

Rust tests cover:

- hosted OpenAI posts to `/v1/responses` and builds the Responses body;
- system/user/assistant history conversion, including assistant string content;
- image conversion to `input_image` data URLs;
- Responses delta parsing and UTF-8 split handling through the shared SSE
  machinery;
- usage extraction from `response.completed` and `response.incomplete`;
- `response.failed` and top-level `error` abort behavior;
- OpenRouter's fixed `/api/v1/responses` endpoint;
- generic compatible `responses` and `chat` mode routing;
- `auto` fallback on missing/unimplemented Responses routes;
- no fallback after stream start or emitted tokens;
- config defaulting, validation, persistence, and invalid-value normalization;
- provider construction propagation for Ask, Vision, Memory, and validation.

Webview tests cover:

- the compatible provider card renders and writes the API mode control;
- endpoint copy changes for `auto`, `responses`, and `chat`;
- the Vision tab's compatible endpoint note follows the configured mode;
- existing dirty-tree-independent behavior remains unchanged.

Verification commands:

```sh
cd apps/native/src-tauri && cargo test
cd apps/native && bun test
```

## Risks and mitigations

- **Compatible servers implement Responses imperfectly.** `auto` falls back
  only at the initial HTTP boundary, while explicit `responses` mode remains
  available for standards-compliant endpoints.
- **Assistant typed-part ambiguity is avoided.** Text-only assistant turns use
  the documented string form instead of guessing whether `input_text` or
  `output_text` is accepted for replayed history.
- **Fallback can hide the original Responses error.** It is limited to
  route/support failures; other request or model errors surface directly.
- **Responses usage fields differ.** The parser maps `input_tokens` and
  `output_tokens` into Marvis's existing provider-neutral `TokenUsage` shape.
