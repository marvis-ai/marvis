# Coding-agent CLIs as Ask providers — design

Status: draft · Date: 2026-11-27 · Branch: `feature/add_code_agents_to_marvis`

## Goal

Five local coding-agent CLIs — Claude Code, Codex, OpenCode, Gemini CLI, Devin —
join `providers.order` as ordinary Ask providers. Selecting one sends the chat
prompt to the CLI's headless mode and streams its text reply through the
existing `ask:*` event contract, with the same failover, history, and
Settings → Providers treatment every provider gets.

This is the scoped first slice of the larger agent-delegation design. Explicit
trade-off accepted here: agent runs are **text-only in the chat card** — the
CLI may edit files and run commands inside its working directory, but only its
text reply reaches the webview. Tool-call cards, the ACP permission bridge,
and per-session folder pickers belong to the later agent phase.

## Non-goals (this slice)

- ACP sessions or any interactive permission request flow
- Tool-call / plan / diff rendering (the richer `agent:*` surface)
- Per-session working-directory pickers
- Native agent session resume (`--resume`, `codex exec resume`, `--continue`,
  `ses_…` ids) — each send is a fresh invocation carrying the history tail,
  exactly like every other provider
- MCP passthrough, `devin --cloud`, remote agents
- Onboarding flow changes

## Provider catalog changes (`llm/mod.rs`)

| ProviderKind | id | binary | notes |
| --- | --- | --- | --- |
| `ClaudeCode` | `claude-code` | `claude` | stream-json NDJSON events |
| `Codex` | `codex` | `codex` | `exec --json` JSONL events |
| `Opencode` | `opencode` | `opencode` | `run --format json` JSONL events |
| `GeminiCli` | `gemini-cli` | `gemini` | `-p --output-format stream-json` NDJSON |
| `Devin` | `devin` | `devin` | `-p` plain text on stdout |

- `key_optional()` returns `true` for all five — auth is each CLI's own login;
  nothing enters `Keystore`.
- New `model_optional()` returns `true` for all five: an empty
  `providers.models.<id>` means "let the CLI use the account's default model"
  (no `--model` flag is passed). `provider_candidates` skips its
  empty-model drop for model-optional kinds.
- `is_vision()` → `false`; `static_models` → `&[]` for all five (model lists
  are account/version-dependent).
- `ProviderKind::ALL` grows to 11, agents appended **after** `compatible` —
  default `providers.order` keeps API providers ahead of every agent.
  `providers_reorder`'s permutation check follows automatically;
  `Config::normalize` appends the new ids to existing orders in catalog
  position.
- `is_key_management_provider` / `keystore_*` / `model_validate_key` reject
  agent ids — agents authenticate via their own login; a stored key would be
  dead state.
- `model_list_available`: `devin` shells out to
  `devin models list --format json` (parse id/name fields); the other four
  return `[]` — the Settings field stays free-text.

## `[agents]` config section (`config.toml`)

```toml
[agents]
workdir = ""                    # spawn cwd; empty → the user's home dir

[agents.claude-code]
command = ""                    # binary path override; empty → PATH lookup
workdir = ""                    # per-agent override; empty → [agents].workdir
extra_args = []                 # appended verbatim to every invocation

[agents.codex]
# … same three fields for codex, opencode, gemini-cli, devin
```

- `AgentPrefs { workdir, agents: BTreeMap<String, AgentEntry> }`,
  `AgentEntry { command, workdir, extra_args }` — all `#[serde(default)]`;
  unknown ids are dropped by `normalize`.
- Workdir resolution: `entry.workdir` → `agents.workdir` → `$HOME`.
- `extra_args` is the sanctioned permission escape hatch, e.g.
  `["--sandbox", "workspace-write"]` (codex),
  `["--permission-mode", "accept-edits"]` (devin), a `--model` override, or
  Devin's `["--respect-workspace-trust", "false"]`.

## Invocation table (`llm/agents.rs`)

Prompt is never passed via argv — serialized messages are large. Each agent
gets stdin or a temp file.

| id | argv (prompt delivery) | stdout contract |
| --- | --- | --- |
| `claude-code` | `claude -p --output-format stream-json --verbose --include-partial-messages` + `--model <m>`? (stdin) | `stream_event` → `text_delta` tokens; `result` → `usage{input_tokens,output_tokens}`, `is_error` |
| `codex` | `codex exec --json --skip-git-repo-check` + `-m <m>`? (stdin — verify; else positional arg) | `item.completed` `agent_message` → `item.text`; `turn.completed` → `usage`; `turn.failed`/`error` → failure |
| `opencode` | `opencode run --format json` (stdin — verify; else positional arg) | `type=="text"` `.part.text` cumulative per `part.id` → emit suffix delta; `type=="error"` → failure |
| `gemini-cli` | `gemini -p --output-format stream-json` + `-m <m>`? (stdin) | NDJSON delta/result events — **verify event names against the installed binary at impl** |
| `devin` | `devin -p --prompt-file <tmp>` + `--model <m>`? (temp file, deleted after) | plain text → each line re-emitted with its `\n` as a token; `usage: null` |

Parsers emit the existing `ParsedLine { token, usage }` so `TokenUsage`
merging is untouched.

## Adapter mechanics

- One `AgentProvider` built from an `AgentSpec` (bin name, argv builder, line
  parser, probe args) + remembered model + resolved `AgentEntry`.
- `stream_chat`: `ImageJpeg` anywhere in `msgs` → immediate
  `Err(MultimodalUnsupported)` — the existing per-candidate retry then
  describes attachments via the vision reader / drops frames / marks history
  images, unchanged.
- Serialize `msgs` to a single prompt: system text verbatim, then
  `User:\n…` / `Assistant:\n…` blocks, final user turn last.
- Spawn: `tokio::process::Command`, stdout + stderr piped,
  `kill_on_drop(true)` — `stream_once`'s `select!` drops the future on
  cancellation, killing the child; no extra cancel wiring.
- Drain stdout lines (bounded byte buffer like `stream_lines` — decode only
  complete lines), each through the agent's `EventParser`. stderr captured to
  a bounded tail (~8 KB) for error reporting.
- Non-zero exit → `LlmError::Cli(stderr tail)`; stderr/output matching
  auth patterns (`not logged in`, `sign in`, `unauthorized`,
  `login required`) → `LlmError::Auth` for failover parity.
- New `LlmError` variant: `#[error("agent CLI error: {0}")] Cli(String)`.
  A missing binary produces `Cli("… not found — install …")` from `validate`.
- `validate()` → spawn the probe with `VALIDATE_TIMEOUT`:
  `--version` for claude/codex/opencode/gemini; `devin auth status` for devin.
- Devin extras honored: `--prompt-file` (argv limits) and the workspace-trust
  failure mode — surfaced as `Cli` text pointing at the `extra_args`
  opt-out. `--permission-mode` stays CLI-default (`normal`) unless
  `extra_args` overrides.

## Candidate filtering

`provider_candidates` adds one check for agent kinds: binary resolvable —
`entry.command` path exists, else PATH search for the canonical name. Missing
binary → candidate skipped (can't head the chain); a mid-chain agent that
dies still hands off like any failed provider.

## `agents_status` command

```
agents_status() → [{ id, installed, resolved_path, version, auth_hint, workdir }]
```

Per agent: resolve the binary, spawn its version probe (short timeout), parse
the version line. `auth_hint` carries a human hint where the CLI can report
login state (`devin auth status`); `"run \`claude login\`"`-style guidance is
hardcoded per agent for the not-installed/needs-auth UI. Registered in
`generate_handler!`, wrapped in `commands.ts`, added to the `lib.rs` contract
test.

## Webview

- `lib/providers.ts`: five `ProviderDef`s — `{ id, label, keyPlaceholder: '',
  cli: true }`. Labels: Claude Code, Codex CLI, OpenCode, Gemini CLI, Devin.
  `orderedProviders` / `providerLabel` need no changes.
- `PrefsData` gains `agents: AgentStatus[]`, loaded once with the prefs bundle.
- `ProviderCard` `def.cli` branch: no key input; body shows the detection
  line (`path · version` or "not found — install `<bin>` and reopen"), a
  free-text Model field (datalist attached when the live list is non-empty —
  Devin), a read-only resolved `workdir` line, and a note that the CLI runs
  its own tools there — chat shows text only. `usable` = installed;
  `enableHint` = "Install the CLI first".
- Onboarding's BYOK step filters `cli` defs out — no flow change.

## Testing

- Rust: per-agent line-parser unit tests on captured fixtures (deltas, usage,
  error events); prompt serializer; binary resolution precedence
  (config override → PATH); a spawn-harness test driving a fake agent script
  (shell script emitting canned lines) including kill-on-drop cancellation.
- `lib.rs` contract test gains `agents_status`.
- `__tests__/lib/providers.test.ts`: `orderedProviders` with the new ids.
- `__tests__/components/prefs/ProviderCard.test.tsx` (new): cli rows — no key
  field, usable iff installed, free-text model write → `model_set_selected`,
  not-found state text.
- `bun test` + `cargo test` green; manual smoke per installed CLI via
  `bun run build:dev`.

## Verify-at-implementation

Resolved by live probes on the dev machine (2026-11-27 sweep):

- `codex exec` stdin-prompt support (positional arg fallback) — **resolved**:
  stdin works (`--help`: "instructions are read from stdin"; a piped prompt
  reached `turn.started`). `item.completed`/`turn.completed` happy-path
  shapes unobserved — the signed-in ChatGPT account had no accessible
  model; `error`/`turn.failed` shapes confirmed as parsed.
- `opencode run` stdin vs positional prompt — **resolved**: stdin works;
  `text` events carry cumulative `part.text` per `part.id` as parsed.
- `gemini` `stream-json` event names — **unverified**: installed `gemini`
  0.46.0 exits 41 "set an Auth method" (expired OAuth); delta/`result`
  event names remain as implemented from docs, recheck after `gemini`
  re-auth. Note: if non-delta assistant `message` lines exist, gate the
  parser on `delta==true`.
- `opencode` `step_finish` token fields — **resolved**: exists as
  `type=="step_finish"` with `part.tokens.{input,output,reasoning,cache}`,
  but fires only for intermediate (tool-call) steps — the final text
  step's `step_finish` is never emitted, so the parser keeps ignoring it
  (no reliable usage from opencode).
- Claude `result` fallback when `--include-partial-messages` is unsupported
  (older builds): emit `result` text if the run produced no deltas —
  **partially resolved**: `result` envelope confirmed on a real run
  (`is_error`, `result` text, `usage.{input_tokens,output_tokens}`; the
  "Not logged in" `is_error` result maps to `LlmError::Auth`). The local
  `claude` is not signed in, so `stream_event` delta lines were not
  observed — recheck after `claude /login`.
