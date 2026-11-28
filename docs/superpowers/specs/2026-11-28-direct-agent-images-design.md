# Direct agent images with lazy vision fallback — design

Status: approved-in-conversation · Date: 2026-11-28 · Branch: `feature/add_code_agents_to_marvis`

## Goal

Image-bearing asks go directly to the answering provider or coding-agent CLI.
The dedicated `[vision]` provider is no longer a pre-processing step: it runs
only after the answering candidate explicitly rejects image input, and its
description is reused for that run's text-only retry.

This removes the current agent detour where every CLI agent rejects
`ImageJpeg` as `MultimodalUnsupported`, causing Marvis to describe the image
through the vision provider even when the agent's own model can read it.

## Non-goals

- No ACP/session/tool-call UI work; agents remain ordinary Ask providers.
- No native agent session resume; each send remains a fresh headless invocation
  carrying serialized history.
- No removal of the `[vision]` setting. It becomes the fallback image
  describer, not the primary screen reader.
- No attempt to detect agent CLIs that silently convert an image into a
  text-only error while exiting successfully. Reactive fallback depends on an
  explicit `MultimodalUnsupported`/image-input failure.

## Current problems

1. `AgentProvider::stream_chat_inner` rejects any message containing
   `ContentPart::ImageJpeg` before spawning the CLI.
2. That rejection triggers the attachment fallback: `[vision]` describes the
   image and the agent retries over `<attached_images>` text.
3. When recording is on and `[vision]` is configured, the background
   `ScreenReader` continuously sends frames to the vision model and asks may
   answer over cached `<screen_context>` instead of the raw frame.
4. The fallback does not currently describe an ambient ring frame when a
   text-only model rejects it; the frame is dropped on the retry.

## Ask flow

```text
ASK
  composer images + explicit screenshot  → user image parts, persisted as today
  recording ON                           → newest ring frame, regardless of [vision]
  recording OFF + explicit screen intent → one-shot frame, persisted as today
  recording OFF + no screen intent       → no image
    → candidate receives image bytes directly
    → success: no vision call
    → explicit image rejection:
        collect current-turn image bytes (attachments/screenshot + ambient frame)
        → [vision].describe_images once, when configured
        → same candidate retries text-only with <attached_images>
        → history image parts become explicit [image attachment] markers
        → no reader / failed or empty read: failover to next candidate with bytes intact
```

The cache is not a fallback source. If a model cannot read an ambient frame,
the fallback read happens lazily at rejection time. This trades one possible
extra wait in a rare failure path for no continuous vision cost or privacy
exposure in the normal path.

## ScreenReader removal

Direct-first makes the background reader dead production code:

- remove the capture → `ScreenReader` feed and the periodic vision describer;
- remove cached `ScreenContext` use from `resolve_screen`;
- keep the ring buffer as the only ambient frame store;
- keep `looks_like_screen_intent` and `describe_images` (the lazy fallback);
- remove the now-unused `recording.read_interval_secs` preference and its
  config-write surface. Existing config files containing the stale key are
  tolerated by serde's unknown-field behavior, but the key no longer has an
  effect.

`screen_read` may keep its module name in this slice to avoid a broad rename;
its remaining responsibilities are screen-intent detection and fallback image
description.

## Agent image transport

Agents accept `ImageJpeg` at the adapter boundary. Images keep their logical
position in the serialized conversation through numbered `[image N]` markers.
Because each headless invocation is a single fresh prompt, native attachments
are attached to that prompt in the same numeric order; the markers preserve
which transcript turn each image belongs to.

| Agent | Direct transport |
| --- | --- |
| Claude Code | For image-bearing runs, add `--input-format stream-json` and write one stream-json user event whose content interleaves text blocks and Anthropic base64 JPEG image blocks in transcript order. No image temp file. |
| Codex | Write private temp JPEGs and pass them to `codex exec` through `--image`. |
| OpenCode | Write private temp JPEGs and pass them through repeated `--file` arguments. |
| Gemini CLI | Write private temp JPEGs, include their temp directory with `--include-directories`, and place `@/absolute/path` references in the prompt's ordered image manifest. Gemini's `@` processor turns them into multimodal input. |
| Pi | Write private temp JPEGs and pass positional `@/absolute/path` arguments, which Pi documents as image/file inputs for the first prompt. |
| Devin | No documented headless image flag. Write private temp JPEGs and include an explicit ordered manifest of absolute paths with instructions to inspect them using the agent's image-capable file-reading capability. |

Shared file rules:

- one unique temp directory per run, mode `0700`; files mode `0600`;
- deterministic names inside the directory (`image-1.jpg`, `image-2.jpg`, …);
- a drop guard deletes the directory on success, error, cancellation, or early
  spawn failure;
- paths never contain user-controlled text; image bytes are the only content;
- markers/manifest order is the transcript image order, so multi-image and
  history-image ordering remains explicit.

Claude's inline block shape follows the stream-json user-event contract:

```json
{"type":"user","message":{"role":"user","content":[{"type":"text","text":"..."},{"type":"image","source":{"type":"base64","media_type":"image/jpeg","data":"..."}}]}}
```

Image-free agent runs keep the existing plain-text/stdin behavior unchanged.

## API providers

OpenAI/Anthropic/Gemini/OpenRouter/Ollama/compatible adapters already encode
`ImageJpeg` directly at their wire boundaries. They need no transport change.
The behavior change for them is that screen frames are always tried directly
first instead of preferring a cached vision description when `[vision]` is
configured.

## Settings and documentation copy

The Vision tab currently says the separate model describes every screenshot
first. Update it to describe the new contract: vision is an optional fallback
used only when the answering provider cannot accept images. Update Rust/TS
comments and README copy that describe the old “vision first” flow.

## Errors and edge cases

- Explicit screen asks still error rather than answer blind when capture
  fails or no frame exists.
- A failed lazy vision describe never strips images for the next failover
  candidate.
- Cancelling during the describe stops the run; no retry or failover opens a
  new request.
- Only current-turn image bytes are described; history images degrade to the
  existing `[image attachment]` markers on the retry, exactly as today. If a
  rejection is caused solely by history images (no current-turn bytes), no
  vision describe runs — the retry is markers-only, preserving current
  behavior.
- The describe usage continues to fold into `ask:done` usage.
- Agent CLI transport failures map to the existing `LlmError::Cli` path and
  therefore participate in normal failover.
- Underlying agent models may still reject images. If the CLI surfaces that as
  an image-input failure, the normal lazy fallback applies; if the CLI hides
  the rejection behind a successful text response, Marvis cannot reliably
  detect it in this slice.

## Testing

Red-first coverage:

1. Agent adapter unit tests prove image-bearing messages no longer return
   upfront `MultimodalUnsupported`.
2. Serialization tests prove `[image N]` markers preserve transcript order.
3. Claude tests inspect fake-CLI argv/stdin and verify stream-json image
   blocks, base64 data, and no image temp files.
4. File-agent tests inspect fake-CLI argv/prompts for Codex, OpenCode, Gemini,
   Pi, and Devin; verify private modes and temp cleanup.
5. Ask pipeline tests prove a successful direct image answer performs zero
   vision calls, while an explicit rejection performs exactly one lazy
   describe including the ambient frame.
6. Resolve-screen tests prove recording-on uses the ring frame whether or not
   `[vision]` is configured.
7. Existing history-image marker, cancellation, usage, and failover semantics
   remain covered.

Verification: `cargo test` in `apps/native/src-tauri`; webview tests with
`bun test` if settings copy/types tests are touched.
