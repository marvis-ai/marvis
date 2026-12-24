# Marvis Roadmap

Marvis is becoming a **screen-aware copilot with a meeting assistant built
in** — one that keeps its own memory on your machine, uses tools and
skills, and runs simple agentic loops under your approval. Local-first
stays the default; hosted services arrive only as opt-ins.

This document is the launch plan, the strategy, and the public
contribution map in one. Product phases are ordered by **dependency, not
date** — Phase X is the final release gate and is listed last. We don't
promise timelines.

Status markers: **shipped** · **in progress** · **planned** ·
**exploring** · **won't**

## Where we are (v0.1.x)

Already shipped, verified in the codebase:

- Overlay bar: capsule→input→card morph, edge docking, liquid glass
- Ask: streaming chat with screen frames, image attachments, vision-provider
  screen descriptions, per-meeting chat context, auto-titles, provider failover
- Listen: dual-channel STT → diarized transcript → rolling summaries,
  voiceprint enrollment, retained WAV recordings, inline playback + WAV export,
  session-local speaker names
- Session history: resumable chats, live listen rows, generated titles, and
  session deletion
- Dictation into the Ask input; `marvis://` deep links; five rebindable
  global hotkeys; onboarding + per-OS consent gates
- BYOK providers (OpenAI · Anthropic · Gemini · OpenRouter · Ollama ·
  OpenAI-compatible) and STT engines (Deepgram · bundled whisper.cpp ·
  sherpa-onnx SenseVoice)
- Cross-platform ports (macOS / Windows / Linux) with CI-built bundles
  and a local SQLite store under `~/.marvis`

## Phase 1 — Deepen the loop

Finish what's already promised, then close the real gaps in Ask and
Listen.

**Phase 1 completion marker:** `v0.1.3` · `2026-10-09T12:12:26Z`

Implementation status: shipped except for Ollama model management and Gemini
search grounding; both remain planned provider-specific follow-ups.

| Item | Status | Notes |
| --- | --- | --- |
| Session history polish | shipped | Unified history with resumable chats, live listen rows, generated titles, delete confirmation, and refresh on session activity |
| Prompt presets | shipped | Built-in catalog + custom presets in `config.toml`, glass palette picker + `/name` shorthand, per-send `{input}`/`{lang}` badges — spec: `docs/superpowers/specs/2026-10-07-prompt-presets-design.md`; becomes the seed of skill bundles (Phase 3) |
| Ollama model management | planned | Ollama is already supported as a local provider; Settings can check `GET /api/tags` and select an installed model, but pulling/removing models from the app is not implemented |
| Gemini search-grounding toggle | planned | Gemini is already supported for normal chat and vision; Google Search grounding is not wired into requests or Settings |
| Summary + transcript export (markdown / clipboard) | shipped | Markdown summary/transcript copy + `.md` save via `save_text_file`; the native save dialog still needs manual QA |
| Session audio: inline playback + WAV export | shipped | Ended-session inline playback with transcript sync and byte-for-byte WAV export via the native save dialog |
| Rename diarized speakers | shipped | Session-local inline labels; "You" remains pinned by voiceprint and empty labels restore the default |
| File & image attachments in Ask | shipped | Picker/drop input, validation, persisted history/retry, and provider image payloads with a text fallback |

## Phase 2 — Memory

Phase 2 starts with a compact personal profile: Marvis can remember the user's
identity and preferences across Ask sessions. Profile facts and their index stay
local in `~/.marvis/marvis.db`; automatic extraction uses a separate,
user-configured Memory LLM and only starts after explicit confirmation. The
broader corpus-recall and screen-memory work remains exploratory.

| Item | Status | Notes |
| --- | --- | --- |
| Basic identity/preferences memory | in progress | Mem0-style fact extraction informed by Supermemory's user-profile model; new Ask messages only; dedicated Memory LLM config; editable/deletable facts in Preferences; no backfill, vectors, transcripts, or OCR. Session-local Ask compaction now preserves a rolling digest of dropped conversation rows; it is separate from durable profile facts and semantic recall. |
| Embedding index over sessions, messages, transcripts, summaries | exploring | Future semantic layer; sqlite-vec or a bundled model can index the existing SQLite corpus after the profile slice |
| Recall in Ask — "what did we decide last week?" | exploring | Future corpus retrieval beside `screen_context`; distinct from the initial always-injected user profile |
| Memory browser in the history UI | exploring | Future search + browse across meetings and chats; profile management starts in Preferences |
| Optional OCR screen-memory index | exploring | Rewind-style recall; needs per-app exclusion rules before it's safe to build — biggest privacy surface in the roadmap |

## Phase 3 — Skills & tools

Let Ask act, not just answer. Tools are declared to the model, executed
in the Rust core, and gated by an in-bar approval card — consistent with
the consent-first architecture.

| Item | Status | Notes |
| --- | --- | --- |
| Tool framework in the Rust core (typed declarations + approval gate) | shipped | `llm` tool types + per-adapter wire support, `tools` registry, `ask/tools` agentic loop (8-call cap), in-bar approval card with Allow once / Always allow / Deny — spec: `docs/superpowers/specs/2026-12-01-tools-skills-mcp-design.md` |
| Safe starter tools: clipboard read/write, open URL/app, notify, window list, insert text, screen capture | shipped | All six HTTP adapters advertise tools; CLI agents keep native tools; grants persist in `[tools] allowed`, revocable in Settings → Tools |
| MCP client (stdio servers) | shipped | `[[mcp.servers]]` rows spawn lazily on first use — newline-delimited JSON-RPC `initialize`/`tools/list`/`tools/call` (30s handshake / 120s call budgets), tools merge into the registry + approval gate as `mcp:<server>:<tool>`; a death errors in-flight calls and earns exactly one respawn per distinct spawn params — `mcp_reload` or a config/PATH change re-arms; Settings → Tools edits rows, shows state/tools, and reloads — spec: `docs/superpowers/specs/2026-12-01-tools-skills-mcp-design.md` |
| Marvis as a local MCP server | validating | Built-in tools for Codex, Claude Code and Devin on macOS/Linux. Pending live approval and capture checks in the [bridge plan](docs/superpowers/plans/2026-12-07-marvis-mcp-server.md). |
| Skill bundles = preset prompt + tool set | exploring | Prompt presets graduate into shareable skills — preset `tools` allowlist is the seam |

## Phase 4 — Agentic loops

Bounded autonomy: observe → propose → approve. Every action rides the
Phase 3 approval card — nothing acts silently.

| Item | Status | Notes |
| --- | --- | --- |
| Meeting detection → suggest Listen | exploring | Frontmost-app heuristic (Zoom / Meet / Teams) |
| Post-meeting loop: summary → action items → drafted follow-ups | exploring | Builds on Listen summaries + export |
| Proactive observe→suggest cycles | exploring | Screen context + memory propose next actions; the user always confirms |

## Phase X — Ship-ready

Launch gates are listed last because they are release and packaging work,
not product capability work. Complete them before calling the app
release-ready.

| Item | Status | Why it gates |
| --- | --- | --- |
| macOS Developer ID signing + notarization | planned | `release.yml` ships "unsigned test builds — no Gatekeeper pass"; new users can't open the app |
| Windows code signing (Azure Trusted Signing or cert) | planned | SmartScreen warnings kill installs on the platform just ported |
| Auto-update (`tauri-plugin-updater` + signed manifest on GitHub Releases) | planned | Without it every user is stranded on the build they first downloaded |
| Opt-in crash reporting (default off) | planned | Field quality is currently invisible; default-off preserves the privacy model |
| Release notes automation (per-tag notes in the release job) | shipped | `release.yml` generates per-tag release notes in the release job |
| Homebrew cask + winget manifests | planned | Friction-free installs once signed |

## Non-goals

- **Accounts and cloud sync** — revisit only if an opt-in hosted tier
  ships; the default install stays local
- **Mobile companion**
- **Multi-user / team features**
- **Unbounded OS automation** — agentic behavior stays inside the
  approval-card model

## How to help

- **Phase X items** are mostly CI/release work — good first issues for
  contributors with packaging or signing experience
- **Phase 1 items** are scoped, self-contained, and documented in the
  issue tracker — the best place to start contributing
- **Phases 2–4** are `exploring` — jump into the design discussions on
  GitHub issues before writing code; these need their own specs (see
  `docs/superpowers/specs/` for how we write them)

Bug reports and feature requests →
[GitHub issues](https://github.com/MarvisLLC/marvis/issues).
