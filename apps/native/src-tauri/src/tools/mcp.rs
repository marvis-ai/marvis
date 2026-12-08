//! mcp — the MCP client: newline-delimited JSON-RPC 2.0 over a stdio
//! child process, hand-rolled on `tokio::process` (no rmcp dependency).
//! This module is the spec's transport seam: [`Rpc`] knows framing and
//! id-demux over generic async pipes and nothing about stdio — a future
//! HTTP transport replaces the pipe wiring, not the `call`/`notify`
//! surface. The lifecycle owner ([`McpService`]) lands in Task 3.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;

use parking_lot::Mutex;
use serde_json::{json, Value};
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncWrite, AsyncWriteExt};
use tokio::sync::oneshot;

/// Why one rpc failed — the distinction drives the lifecycle:
/// `Transport` means the pipe/child is dead (the server is marked dead
/// and respawned on the next send); `Server` is a JSON-RPC error object
/// from a LIVE child — a tool-level outcome, the server stays up.
#[derive(Debug)]
pub(crate) enum RpcError {
    Transport(String),
    Server(String),
}

impl std::fmt::Display for RpcError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Transport(e) | Self::Server(e) => f.write_str(e),
        }
    }
}

/// One frame = one compact JSON object + `\n`. Newline-delimited
/// JSON-RPC — no Content-Length headers (the stdio framing MCP's
/// newline mode uses).
async fn write_frame(
    writer: &mut (dyn AsyncWrite + Unpin + Send),
    frame: &Value,
) -> Result<(), String> {
    let mut bytes = serde_json::to_vec(frame).map_err(|e| e.to_string())?;
    bytes.push(b'\n');
    writer
        .write_all(&bytes)
        .await
        .map_err(|e| format!("write failed: {e}"))?;
    writer
        .flush()
        .await
        .map_err(|e| format!("flush failed: {e}"))
}

type Pending = Arc<Mutex<HashMap<u64, oneshot::Sender<Result<Value, RpcError>>>>>;

/// The demux loop: one JSON object per line. A message carrying a
/// `method` key is a server request or notification, never a response —
/// drop it even when it also carries an `id` (`capabilities: {}` means
/// server requests are unsupported by design). Only method-less messages
/// with an `id` resolve their pending call (`result` → `Ok`, non-null
/// `error` → `Server`). EOF or a read failure ends the loop and fails
/// every outstanding call with `Transport` — that EOF IS the child-death
/// signal the lifecycle relies on.
async fn read_loop<R>(mut reader: R, pending: Pending, closed: Arc<AtomicBool>)
where
    R: AsyncBufRead + Unpin,
{
    let mut line = String::new();
    loop {
        line.clear();
        // Minor-1 deferral: a malicious peer can grow this line buffer unboundedly.
        match reader.read_line(&mut line).await {
            Ok(0) => break, // EOF — the child closed stdout (dead or exiting)
            Ok(_) => {
                let trimmed = line.trim();
                if trimmed.is_empty() {
                    continue;
                }
                let Ok(msg) = serde_json::from_str::<Value>(trimmed) else {
                    log::debug!("mcp rpc: dropping non-JSON line ({trimmed:.80})");
                    continue;
                };
                if msg.get("method").is_some() {
                    log::debug!("mcp rpc: dropping server request/notification ({trimmed:.80})");
                    continue;
                }
                let Some(id) = msg.get("id").and_then(Value::as_u64) else {
                    log::debug!("mcp rpc: dropping id-less message ({trimmed:.80})");
                    continue;
                };
                let Some(tx) = pending.lock().remove(&id) else {
                    log::debug!("mcp rpc: response for unknown id {id}");
                    continue;
                };
                if let Some(err) = msg.get("error").filter(|e| !e.is_null()) {
                    // Minor-3 accepted residual: server error text is not env-redacted (plaintext-config threat model).
                    let message = err
                        .get("message")
                        .and_then(Value::as_str)
                        .unwrap_or("unknown server error");
                    let _ = tx.send(Err(RpcError::Server(message.to_string())));
                } else {
                    let _ = tx.send(Ok(msg.get("result").cloned().unwrap_or(Value::Null)));
                }
            }
            Err(e) => {
                log::debug!("mcp rpc: read failed: {e}");
                break;
            }
        }
    }
    // The pipe is dead — every outstanding call errors as Transport.
    // `closed` flips inside the pending critical section so `call`'s
    // check-and-insert is atomic against this drain: an insert either
    // lands before the drain (and is failed here) or after it (and sees
    // the pipe as closed before inserting).
    let mut pending_calls = pending.lock();
    closed.store(true, Ordering::Release);
    for (_, tx) in pending_calls.drain() {
        let _ = tx.send(Err(RpcError::Transport(
            "the server closed the pipe".to_string(),
        )));
    }
}

/// One JSON-RPC 2.0 peer over newline-delimited async pipes. The writer
/// half hides behind a tokio mutex so `call`/`notify` take `&self`;
/// responses demux into per-id oneshots on the reader task spawned in
/// [`Rpc::new`]. `pending` is a parking_lot leaf lock — sync critical
/// sections only, never held across an `.await` (rule 14).
pub(crate) struct Rpc {
    writer: tokio::sync::Mutex<Box<dyn AsyncWrite + Unpin + Send>>,
    pending: Pending,
    closed: Arc<AtomicBool>,
    next_id: AtomicU64,
    /// The stdio child, when this pipe is a process. Spawned with
    /// `kill_on_drop(true)`, so dropping the last `Rpc` ref reaps it;
    /// [`Rpc::kill`] is the explicit path reload/reconcile use. `None`
    /// in pipe tests.
    child: Mutex<Option<tokio::process::Child>>,
}

impl Rpc {
    /// Wire one pipe pair — the child's stdin/stdout in prod, a
    /// `tokio::io::duplex` pair in tests. `child` is the process the
    /// pipes belong to, owned here so transport and process share one
    /// lifetime. Must be constructed inside a tokio runtime (the reader
    /// task spawns here).
    pub(crate) fn new<W, R>(
        writer: W,
        reader: R,
        child: Option<tokio::process::Child>,
    ) -> Self
    where
        W: AsyncWrite + Unpin + Send + 'static,
        R: AsyncBufRead + Unpin + Send + 'static,
    {
        let pending: Pending = Arc::new(Mutex::new(HashMap::new()));
        let closed = Arc::new(AtomicBool::new(false));
        tokio::spawn(read_loop(
            reader,
            Arc::clone(&pending),
            Arc::clone(&closed),
        ));
        Self {
            writer: tokio::sync::Mutex::new(Box::new(writer)),
            pending,
            closed,
            next_id: AtomicU64::new(1),
            child: Mutex::new(child),
        }
    }

    /// One request/response round. The id registers BEFORE the write so
    /// a fast reply can't race the map insert; a write failure is
    /// `Transport` (the pipe is dead) and the entry rolls back. `closed`
    /// is checked and the id inserted in one `pending` critical section;
    /// the reader flips `closed` and drains under the same lock, so an
    /// EOF either drains this id or is observed before insert — a
    /// post-EOF write can never park a caller until the outer timeout.
    pub(crate) async fn call(&self, method: &str, params: Value) -> Result<Value, RpcError> {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = oneshot::channel();
        {
            let mut pending = self.pending.lock();
            if self.closed.load(Ordering::Acquire) {
                return Err(RpcError::Transport(
                    "the server closed the pipe".to_string(),
                ));
            }
            pending.insert(id, tx);
        }
        let frame = json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": method,
            "params": params,
        });
        let write_result = {
            let mut writer = self.writer.lock().await;
            write_frame(&mut **writer, &frame).await
        };
        if let Err(e) = write_result {
            self.pending.lock().remove(&id);
            return Err(RpcError::Transport(e));
        }
        // A dropped sender means the reader loop ended — same EOF shape.
        rx.await.unwrap_or_else(|_| {
            Err(RpcError::Transport(
                "the server closed the pipe".to_string(),
            ))
        })
    }

    /// A notification — no `id`, no response. `notifications/initialized`
    /// is the only one the handshake sends.
    pub(crate) async fn notify(&self, method: &str) -> Result<(), RpcError> {
        let frame = json!({ "jsonrpc": "2.0", "method": method });
        let mut writer = self.writer.lock().await;
        write_frame(&mut **writer, &frame)
            .await
            .map_err(RpcError::Transport)
    }

    /// Whether the reader loop has seen EOF or a read failure. The
    /// lifecycle uses this to reconcile servers that die while idle —
    /// without an in-flight call nothing else observes the corpse.
    pub(crate) fn is_closed(&self) -> bool {
        self.closed.load(Ordering::Acquire)
    }

    /// Kill the child process (no-op for pipe transports or an
    /// already-taken child). `start_kill` is synchronous — the reap
    /// finishes in the background, and the stdout EOF it causes is what
    /// errors any in-flight calls as `Transport`.
    pub(crate) fn kill(&self) {
        if let Some(mut child) = self.child.lock().take() {
            let _ = child.start_kill();
        }
    }
}

// ---------------------------------------------------------------------------
// McpService — the per-server lifecycle owner. Servers spawn LAZILY on
// first use (never at startup), one child per configured row, kept alive
// and reused across sends. Death semantics (spec): the in-flight call
// errors, the server marks dead, and the next send's `ensure_all` makes
// exactly ONE respawn attempt per distinct spawn params, consumed when
// attempted — no restart loop; `mcp_reload` (or a config/PATH change)
// re-arms the budget.
//
// Lock discipline: `servers` (the map) is taken for sync lookups only
// and always BEFORE a slot's `state`; a slot's tokio `gate` serializes
// lifecycle transitions (spawn/handshake/reload) across awaits, but never
// a tools/call response wait — the pipe has its own writer serialization
// and id demux, and keeping long third-party I/O outside the lifecycle
// gate is what makes reload independent of wedged calls. `state` and
// `params` are parking_lot leaf locks — sync critical sections, never
// held across `.await`.
// ---------------------------------------------------------------------------

use crate::config::McpServerPref;
use crate::llm::ToolSpec;
use crate::tools::ToolOutput;

/// The whole spawn+initialize+tools/list handshake shares one budget —
/// a cold `npx -y` package download is the slow case; a wedged server
/// must never stall a send past it.
const HANDSHAKE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(30);

/// One `tools/call`'s budget. Built-ins are quick OS calls, but MCP
/// tools are third-party code — a hung server must not wedge a run the
/// user can't stop (execute isn't cancel-aware). Timeout is a transport
/// failure: the server is killed and marked dead.
const CALL_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(120);

/// The inputs one spawn runs with — the config row plus the login-shell
/// PATH snapshot. Compared as a unit: a config edit OR the PATH capture
/// landing late both count as a change (respawn + fresh retry budget).
#[derive(Debug, Clone, PartialEq, Eq)]
struct SpawnParams {
    row: McpServerPref,
    env_path: Option<String>,
}

/// One server's runtime shape. `Dead` keeps the tool cache: `is_known`
/// still resolves the names so a mid-run caller gets an honest
/// "server is dead" error rather than a hallucination-shaped
/// "unknown tool".
enum ServerState {
    /// Never spawned, or reset by `reload` — the next ensure spawns.
    NotSpawned,
    /// Handshake done; `rpc` is the live pipe, `tools` the cached list.
    Alive { rpc: Arc<Rpc>, tools: Vec<ToolSpec> },
    /// Spawn failed or the child died; the retry budget lives with the
    /// params, not here, so a successful retry can't silently re-arm it.
    Dead { error: String, tools: Vec<ToolSpec> },
    /// Terminal tombstone for a slot whose config row was removed. The
    /// state lock makes removal atomic against spawn publication.
    Removed,
}

/// The tool cache preserved across a death transition — alive or dead
/// both carry it; `NotSpawned` and a removal tombstone have none.
fn tool_cache(state: &ServerState) -> Vec<ToolSpec> {
    match state {
        ServerState::Alive { tools, .. } | ServerState::Dead { tools, .. } => tools.clone(),
        ServerState::NotSpawned | ServerState::Removed => Vec::new(),
    }
}

/// The params of the last spawn attempt plus the automatic-respawn
/// budget for exactly those params. Keeping both in one leaf lock makes
/// the budget params-keyed: a params change resets it, `reload` resets
/// it explicitly, and a Retry marks it consumed before the attempt.
struct SpawnBookkeeping {
    current: SpawnParams,
    retry_consumed: bool,
}

/// What one ensure pass does with one server — the spawn/no-spawn
/// decision as pure data so the retry-budget rules stay unit-testable.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum EnsureDecision {
    /// Alive on the desired params, or dead with its retry spent.
    Skip,
    /// Kill the live child first — a config/PATH change respawns.
    Respawn,
    /// Plain spawn — first use, post-reload, or a params change out of `Dead`.
    Spawn,
    /// The one automatic retry a death earns — attempting it consumes the budget.
    Retry,
}

fn ensure_decision(
    state: &ServerState,
    params_changed: bool,
    retry_consumed: bool,
) -> EnsureDecision {
    match (state, params_changed, retry_consumed) {
        (ServerState::Alive { .. }, true, _) => EnsureDecision::Respawn,
        (ServerState::Alive { .. }, false, _) => EnsureDecision::Skip,
        (ServerState::NotSpawned, _, _) => EnsureDecision::Spawn,
        (ServerState::Removed, _, _) => EnsureDecision::Skip,
        (ServerState::Dead { .. }, true, _) => EnsureDecision::Spawn,
        (ServerState::Dead { .. }, false, false) => EnsureDecision::Retry,
        (ServerState::Dead { .. }, false, true) => EnsureDecision::Skip,
    }
}

/// `tools/list`'s result → namespaced specs. Entries missing a string
/// `name` — or carrying a colon, which would break the
/// `mcp:<server>:<tool>` parse — drop; a missing `inputSchema`
/// advertises an empty object schema. A result with no tools array at
/// all is a handshake failure.
fn parse_tools_list(server: &str, result: &Value) -> Result<Vec<ToolSpec>, String> {
    let Some(tools) = result.get("tools").and_then(Value::as_array) else {
        return Err("tools/list returned no tools array".to_string());
    };
    Ok(tools
        .iter()
        .filter_map(|t| {
            let name = t.get("name")?.as_str()?;
            if name.is_empty() || name.contains(':') {
                return None;
            }
            Some(ToolSpec {
                name: format!("mcp:{server}:{name}"),
                description: t
                    .get("description")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string(),
                parameters: t
                    .get("inputSchema")
                    .filter(|s| s.is_object())
                    .cloned()
                    .unwrap_or_else(|| json!({"type": "object", "properties": {}})),
            })
        })
        .collect())
}

/// `tools/call`'s result → execution output. Text content blocks
/// concatenate with blank lines; non-text blocks don't survive the
/// text-only tool channel — they drop with a count note so the model
/// knows something was there. `isError: true` maps to `Err` — the
/// loop's error-result path either way; the server stays alive (a
/// tool-level error is not a death).
fn parse_call_result(result: &Value) -> Result<ToolOutput, String> {
    static EMPTY: Vec<Value> = Vec::new();
    let content = result
        .get("content")
        .and_then(Value::as_array)
        .unwrap_or(&EMPTY);
    let mut texts: Vec<&str> = Vec::new();
    let mut non_text = 0usize;
    for block in content {
        if block.get("type").and_then(Value::as_str) == Some("text") {
            if let Some(text) = block.get("text").and_then(Value::as_str) {
                texts.push(text);
                continue;
            }
        }
        non_text += 1;
    }
    let mut out = texts.join("\n\n");
    if non_text > 0 {
        if !out.is_empty() {
            out.push_str("\n\n");
        }
        out.push_str(&format!("[{non_text} non-text content block(s) omitted]"));
    }
    if result.get("isError").and_then(Value::as_bool) == Some(true) {
        Err(if out.is_empty() {
            "the tool reported an error".to_string()
        } else {
            out
        })
    } else {
        Ok(ToolOutput {
            content: out,
            image_jpeg: None,
        })
    }
}

/// Spawn + `initialize` + `notifications/initialized` + `tools/list` as
/// one bounded budget. Any failure drops the half-built `Rpc` — the
/// child dies via `kill_on_drop`. Error strings carry the server name
/// and command (user-authored config) but NEVER env values.
async fn handshake(params: &SpawnParams) -> Result<(Arc<Rpc>, Vec<ToolSpec>), String> {
    let name = params.row.name.clone();
    match tokio::time::timeout(HANDSHAKE_TIMEOUT, handshake_inner(params)).await {
        Ok(r) => r,
        Err(_) => Err(format!(
            "server {name:?} did not answer within {}s",
            HANDSHAKE_TIMEOUT.as_secs()
        )),
    }
}

async fn handshake_inner(params: &SpawnParams) -> Result<(Arc<Rpc>, Vec<ToolSpec>), String> {
    let row = &params.row;
    let mut cmd = tokio::process::Command::new(&row.command);
    cmd.args(&row.args)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        // Important-3 deferral: kill_on_drop reaps only the direct child, not npx grandchildren.
        .kill_on_drop(true);
    if let Some(path) = &params.env_path {
        // A GUI-launched app inherits the bare system PATH — the
        // login-shell capture is what resolves `npx` and friends
        // (agents spawns do exactly this — llm/agents.rs apply_env_path).
        cmd.env("PATH", path);
    }
    // The row's own env wins over everything, PATH included — explicit
    // config beats inheritance. Values are never logged anywhere.
    cmd.envs(&row.env);
    // A long-lived console child must not pin a console window open on
    // Windows — GUI-subsystem parents spawn console-subsystem children
    // with one unless CREATE_NO_WINDOW.
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000); // CREATE_NO_WINDOW
    }
    let mut child = cmd
        .spawn()
        .map_err(|e| format!("spawn {:?}: {e}", row.command))?;
    let stdin = child
        .stdin
        .take()
        .ok_or_else(|| "server stdin did not pipe".to_string())?;
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| "server stdout did not pipe".to_string())?;
    // stderr is the server's own diagnostic channel — drain it or a
    // chatty server blocks on a full pipe. Debug-level only (it can
    // carry anything the server chooses to print); the drain task dies
    // with the pipe.
    if let Some(stderr) = child.stderr.take() {
        let name = row.name.clone();
        tokio::spawn(async move {
            // Minor-1 deferral: stderr line buffering is likewise unbounded.
            let mut lines = tokio::io::BufReader::new(stderr).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                log::debug!("mcp[{name}] stderr: {line}");
            }
        });
    }
    let rpc = Arc::new(Rpc::new(stdin, tokio::io::BufReader::new(stdout), Some(child)));
    rpc.call(
        "initialize",
        json!({
            "protocolVersion": "2025-03-26",
            "capabilities": {},
            "clientInfo": { "name": "marvis", "version": env!("CARGO_PKG_VERSION") },
        }),
    )
    .await
    .map_err(|e| format!("initialize: {e}"))?;
    rpc.notify("notifications/initialized")
        .await
        .map_err(|e| format!("initialized notification: {e}"))?;
    let listed = rpc
        .call("tools/list", json!({}))
        .await
        .map_err(|e| format!("tools/list: {e}"))?;
    let tools = parse_tools_list(&row.name, &listed)?;
    Ok((rpc, tools))
}

/// One server's slot in the service map. `gate` serializes lifecycle
/// transitions across awaits; `state`/`params` are the sync-readable
/// snapshots `specs`/`is_known`/`status` use without awaiting.
struct ServerSlot {
    gate: tokio::sync::Mutex<()>,
    state: Mutex<ServerState>,
    /// Reload generation, atomic only so an operation can snapshot it
    /// before waiting on `gate`. Reload bumps it while holding `state`;
    /// publication and call authorization re-read it in the same `state`
    /// critical section as their liveness check, so those check-and-act
    /// sections are atomic against the bump.
    epoch: AtomicU64,
    /// The params of the last spawn attempt/success plus the
    /// params-keyed retry budget — compared against each ensure's
    /// desired params (`!=` = config/PATH change).
    params: Mutex<SpawnBookkeeping>,
}

impl ServerSlot {
    fn new(params: SpawnParams) -> Self {
        Self {
            gate: tokio::sync::Mutex::new(()),
            state: Mutex::new(ServerState::NotSpawned),
            epoch: AtomicU64::new(0),
            params: Mutex::new(SpawnBookkeeping {
                current: params,
                retry_consumed: false,
            }),
        }
    }

    /// The generation one lifecycle operation started in.
    fn epoch(&self) -> u64 {
        self.epoch.load(Ordering::Acquire)
    }

    /// Cancel every operation that started before reload's synchronous
    /// pre-pass. Caller must hold `state`; that is what makes the bump
    /// atomic against publication and call-authorization checks.
    fn bump_epoch_locked(&self) {
        self.epoch.fetch_add(1, Ordering::AcqRel);
    }

    /// Compare and store the desired params. A change re-arms the retry
    /// budget in the same synchronous critical section, keeping the
    /// budget keyed to exactly one params value.
    fn sync_params(&self, desired: &SpawnParams) -> (bool, bool) {
        let mut params = self.params.lock();
        let changed = params.current != *desired;
        if changed {
            params.current = desired.clone();
            params.retry_consumed = false;
        }
        (changed, params.retry_consumed)
    }

    /// Mark a dead transport if it is still the live one. Calls finish
    /// outside the lifecycle gate, so reload/respawn may already have
    /// replaced the transport; a stale corpse must not tombstone its
    /// replacement. The cache rides along so `is_known` keeps resolving
    /// names for an honest "server is dead" error.
    fn mark_dead_if_current(&self, rpc: &Arc<Rpc>, error: String) {
        let mut state = self.state.lock();
        let tools = match &*state {
            ServerState::Alive { rpc: current, tools } if Arc::ptr_eq(current, rpc) => {
                Some(tools.clone())
            }
            _ => None,
        };
        if let Some(tools) = tools {
            *state = ServerState::Dead { error, tools };
        }
    }

    /// Terminal removal tombstone. Taking `state` here is what closes
    /// the spawn-publication race: either publication happens first (and
    /// the live rpc returned here is killed) or removal happens first
    /// (and publication sees `Removed` and aborts).
    fn mark_removed(&self) -> Option<Arc<Rpc>> {
        let mut state = self.state.lock();
        let rpc = match &*state {
            ServerState::Alive { rpc, .. } => Some(Arc::clone(rpc)),
            _ => None,
        };
        *state = ServerState::Removed;
        rpc
    }

    /// Convert an enum-Alive corpse into `Dead` before ensure decides.
    /// Idle death flips only `Rpc::closed`; without this reconcile the
    /// state machine would keep skipping the server as if it were live.
    fn reconcile_closed(&self) {
        let mut state = self.state.lock();
        let tools = match &*state {
            ServerState::Alive { rpc, tools } if rpc.is_closed() => Some(tools.clone()),
            _ => None,
        };
        if let Some(tools) = tools {
            *state = ServerState::Dead {
                error: "the server closed the pipe".to_string(),
                tools,
            };
        }
    }

    /// Whether this exact rpc is still the live, non-removed transport
    /// in the caller's generation. `execute` checks it at the
    /// call-issuance linearization point; because reload's bump happens
    /// under the same `state` lock, a handshaking pre-reload operation
    /// cannot publish and authorize into the post-reload generation.
    fn call_authorized(&self, rpc: &Arc<Rpc>, epoch: u64) -> bool {
        let state = self.state.lock();
        if self.epoch() != epoch {
            return false;
        }
        matches!(
            &*state,
            ServerState::Alive { rpc: current, .. } if Arc::ptr_eq(current, rpc)
        )
    }

    /// Spawn per the slot's stored params and swap the state — the one
    /// write side every spawn path (ensure, lazy execute, reload)
    /// shares. Caller must hold `gate`. `consume_retry` is applied BEFORE
    /// the attempt: success or failure, the one automatic respawn for
    /// these params is spent once attempted. `epoch` is the caller's
    /// operation generation; publication re-checks it under `state` so a
    /// reload pre-pass semantically cancels even a child it cannot yet kill.
    async fn spawn_in_slot(
        &self,
        consume_retry: bool,
        epoch: u64,
    ) -> Result<(Arc<Rpc>, Vec<ToolSpec>), String> {
        let params = {
            let mut params = self.params.lock();
            if consume_retry {
                params.retry_consumed = true;
            }
            params.current.clone()
        };
        match handshake(&params).await {
            Ok((rpc, tools)) => {
                let mut state = self.state.lock();
                if self.epoch() != epoch {
                    drop(state);
                    rpc.kill();
                    return Err(format!(
                        "server {:?} was reloaded during spawn",
                        params.row.name
                    ));
                }
                if matches!(&*state, ServerState::Removed) {
                    drop(state);
                    rpc.kill();
                    return Err(format!(
                        "server {:?} was removed during spawn",
                        params.row.name
                    ));
                }
                *state = ServerState::Alive {
                    rpc: Arc::clone(&rpc),
                    tools: tools.clone(),
                };
                Ok((rpc, tools))
            }
            Err(error) => {
                let mut state = self.state.lock();
                if self.epoch() == epoch && !matches!(&*state, ServerState::Removed) {
                    let tools = tool_cache(&state);
                    *state = ServerState::Dead {
                        error: error.clone(),
                        tools,
                    };
                }
                Err(error)
            }
        }
    }

    /// One ensure pass: reconcile the slot with the desired params —
    /// spawn lazily, respawn on change, retry a death exactly once.
    /// Never errors: outcomes live in the state for
    /// `specs`/`execute`/`status` to read.
    async fn ensure_one(self: &Arc<Self>, desired: &SpawnParams) {
        let epoch = self.epoch();
        // Cheap pre-check outside the gate — the under-gate re-check is
        // authoritative (a concurrent ensure may have reconciled first).
        // Each leaf lock is taken and dropped in turn, never nested. A
        // closed pipe is never a Skip: the corpse must be reconciled.
        let (changed, retry_consumed) = {
            let params = self.params.lock();
            (params.current != *desired, params.retry_consumed)
        };
        let skip = {
            let state = self.state.lock();
            match &*state {
                ServerState::Alive { rpc, .. } if rpc.is_closed() => false,
                _ => ensure_decision(&state, changed, retry_consumed) == EnsureDecision::Skip,
            }
        };
        if skip {
            return;
        }
        let _gate = self.gate.lock().await;
        // A reload that started while this ensure waited owns the fresh
        // reconcile; stale pre-reload work must not publish into it.
        if self.epoch() != epoch {
            return;
        }
        // Idle death is reconciled inside the lifecycle gate and BEFORE
        // the decision, so the same ensure can spend the one retry.
        self.reconcile_closed();
        let (changed, retry_consumed) = self.sync_params(desired);
        let decision = {
            let state = self.state.lock();
            ensure_decision(&state, changed, retry_consumed)
        };
        match decision {
            EnsureDecision::Skip => {}
            EnsureDecision::Spawn | EnsureDecision::Retry | EnsureDecision::Respawn => {
                if decision == EnsureDecision::Respawn {
                    let rpc = {
                        let state = self.state.lock();
                        match &*state {
                            ServerState::Alive { rpc, .. } => Some(Arc::clone(rpc)),
                            _ => None,
                        }
                    };
                    if let Some(rpc) = rpc {
                        rpc.kill();
                    }
                }
                // `sync_params` already stored the attempt's params; only
                // the Retry spawn consumes the params-keyed budget.
                let _ = self
                    .spawn_in_slot(decision == EnsureDecision::Retry, epoch)
                    .await;
            }
        }
    }

    /// The live pipe for one call, spawning lazily when the server was
    /// never started (the spec's literal "spawn on first tool use" — a
    /// reload-mid-run edge lands here). Caller must hold `gate`. Dead
    /// servers error fast WITHOUT respawning — the retry belongs to the
    /// next send's ensure, never inline (no restart loop). The epoch
    /// re-check shares reload's `state` critical section: a pre-reload
    /// execute that merely queued behind the gate must not start one more
    /// doomed handshake and postpone reload's own reconcile.
    async fn live_or_spawn(
        &self,
        server: &str,
        full_name: &str,
        epoch: u64,
    ) -> Result<Arc<Rpc>, String> {
        enum Step {
            Call(Arc<Rpc>),
            Spawn,
        }
        let step = {
            let state = self.state.lock();
            if self.epoch() != epoch {
                return Err(format!("mcp server {server:?} was reloaded"));
            }
            match &*state {
                ServerState::Alive { rpc, tools } => {
                    if tools.iter().any(|t| t.name == full_name) {
                        Step::Call(Arc::clone(rpc))
                    } else {
                        return Err(format!("unknown tool {full_name:?}"));
                    }
                }
                ServerState::NotSpawned => Step::Spawn,
                ServerState::Dead { error, tools } => {
                    if tools.iter().any(|t| t.name == full_name) {
                        return Err(format!(
                            "mcp server {server:?} is dead ({error}) — it respawns on the next Ask"
                        ));
                    }
                    return Err(format!("unknown tool {full_name:?}"));
                }
                ServerState::Removed => {
                    return Err(format!("mcp server {server:?} was removed"));
                }
            }
        };
        match step {
            Step::Call(rpc) => Ok(rpc),
            Step::Spawn => {
                let (rpc, tools) = self.spawn_in_slot(false, epoch).await?;
                if tools.iter().any(|t| t.name == full_name) {
                    Ok(rpc)
                } else {
                    Err(format!("unknown tool {full_name:?}"))
                }
            }
        }
    }
}

/// The post-publication half of one `tools/call`. Authorization is
/// re-checked here rather than trusting `live_or_spawn`: removal/reload
/// can land in the gap after publication. The `state` lock is the
/// issuance linearization point — once this exact rpc and generation are
/// observed Alive, the call is logically issued; later lifecycle
/// preemption kills its pipe but never waits for its response.
async fn execute_published(
    slot: &Arc<ServerSlot>,
    server: &str,
    tool: &str,
    rpc: Arc<Rpc>,
    args: Value,
    epoch: u64,
) -> Result<ToolOutput, String> {
    if !slot.call_authorized(&rpc, epoch) {
        return Err(format!("mcp server {server:?} is no longer live"));
    }
    let result = match tokio::time::timeout(
        CALL_TIMEOUT,
        rpc.call("tools/call", json!({ "name": tool, "arguments": args })),
    )
    .await
    {
        Ok(r) => r,
        Err(_) => Err(RpcError::Transport(format!(
            "the call did not answer within {}s",
            CALL_TIMEOUT.as_secs()
        ))),
    };
    match result {
        Ok(value) => parse_call_result(&value),
        // Error strings stay BARE — the loop's `execute_call` already
        // wraps every error as `tool {name:?} failed: {e}`; the full
        // namespaced name there carries the server identity.
        Err(RpcError::Server(message)) => Err(message),
        Err(RpcError::Transport(message)) => {
            // The pipe is dead — mark the server so the next send's
            // ensure respawns it exactly once, but only if this corpse is
            // still current. Calls finish outside the lifecycle gate now;
            // a reload/respawn must not be clobbered by the old transport's
            // late EOF. The cache rides along so `is_known` keeps resolving
            // the names.
            rpc.kill();
            slot.mark_dead_if_current(&rpc, message.clone());
            Err(message)
        }
    }
}

/// `mcp_status`'s per-server row — wire-shaped (the command serializes
/// it); `state` is the settings badge vocabulary.
pub(crate) struct McpServerStatus {
    pub name: String,
    pub command: String,
    pub args: Vec<String>,
    /// `alive` | `dead` | `not_spawned` | `disabled`.
    pub state: &'static str,
    /// The cached namespaced specs — non-empty only after a successful
    /// handshake, kept through death so the UI still shows what the
    /// server offers.
    pub tools: Vec<ToolSpec>,
    pub error: Option<String>,
}

/// The MCP lifecycle owner — `Arc`'d in `AppState` like `tools`/`memory`
/// and shared into the registry. All interior-mutable; `&self` throughout.
pub(crate) struct McpService {
    servers: Mutex<HashMap<String, Arc<ServerSlot>>>,
}

impl McpService {
    pub(crate) fn new() -> Self {
        Self {
            servers: Mutex::new(HashMap::new()),
        }
    }

    /// The send-time reconcile: configured rows spawn lazily
    /// (concurrently — one slow server must not serialize the others),
    /// changed rows respawn, removed rows die. Never errors — per-server
    /// outcomes live in the slots.
    pub(crate) async fn ensure_all(&self, rows: &[McpServerPref], env_path: Option<&str>) {
        // Disabled rows reconcile as absent — the removal path below
        // tombstones their slots and kills any live child, and nothing
        // spawns them back. Re-enabling is just the row returning.
        let rows: Vec<McpServerPref> = rows.iter().filter(|r| !r.disabled).cloned().collect();
        let rows: &[McpServerPref] = &rows;
        // Drop slots whose server left the config — tombstone first so an
        // in-progress lazy spawn can't publish afterward, then kill any
        // already-live child. Map lock before state lock, both synchronous.
        {
            let mut map = self.servers.lock();
            let configured: std::collections::HashSet<&str> =
                rows.iter().map(|r| r.name.as_str()).collect();
            let removed: Vec<String> = map
                .keys()
                .filter(|k| !configured.contains(k.as_str()))
                .cloned()
                .collect();
            for name in removed {
                if let Some(slot) = map.remove(&name) {
                    if let Some(rpc) = slot.mark_removed() {
                        rpc.kill();
                    }
                }
            }
        }
        let ensures: Vec<_> = rows
            .iter()
            .map(|row| {
                let desired = SpawnParams {
                    row: row.clone(),
                    env_path: env_path.map(str::to_string),
                };
                let slot = self
                    .servers
                    .lock()
                    .entry(row.name.clone())
                    .or_insert_with(|| Arc::new(ServerSlot::new(desired.clone())))
                    .clone();
                async move { slot.ensure_one(&desired).await }
            })
            .collect();
        futures_util::future::join_all(ensures).await;
    }

    /// Live MCP specs for the advertised merge — ALIVE servers only: a
    /// dead server's tools stay `is_known` (the cache survives) but are
    /// never advertised to the model.
    pub(crate) fn specs(&self) -> Vec<ToolSpec> {
        self.servers
            .lock()
            .values()
            .flat_map(|slot| match &*slot.state.lock() {
                ServerState::Alive { rpc, tools } if !rpc.is_closed() => tools.clone(),
                _ => Vec::new(),
            })
            .collect()
    }

    /// `mcp:<server>:<tool>` names resolve while their cache survives —
    /// alive OR dead (a dead server's calls error honestly instead of
    /// falling to "unknown tool").
    pub(crate) fn is_known(&self, name: &str) -> bool {
        let Some((server, _tool)) = name
            .strip_prefix("mcp:")
            .and_then(|rest| rest.split_once(':'))
        else {
            return false;
        };
        let servers = self.servers.lock();
        let Some(slot) = servers.get(server) else {
            return false;
        };
        let state = slot.state.lock();
        match &*state {
            ServerState::Alive { tools, .. } | ServerState::Dead { tools, .. } => {
                tools.iter().any(|t| t.name == name)
            }
            ServerState::NotSpawned | ServerState::Removed => false,
        }
    }

    /// One `tools/call` on a namespaced `mcp:<server>:<tool>` name — the
    /// registry routes here without knowing anything about MCP. The gate
    /// covers only spawn/state transitions: holding it across the response
    /// wait would let one hung third-party tool keep reload out for the
    /// whole [`CALL_TIMEOUT`]. `Rpc` already serializes writes and demuxes
    /// concurrent responses, so the authorized call waits outside the
    /// lifecycle gate. A transport failure kills + marks the server dead
    /// (the in-flight error the spec calls for); server-error responses
    /// and `isError` results leave it alive.
    pub(crate) async fn execute(&self, name: &str, args: Value) -> Result<ToolOutput, String> {
        let Some((server, tool)) = name
            .strip_prefix("mcp:")
            .and_then(|rest| rest.split_once(':'))
        else {
            return Err(format!("unknown tool {name:?}"));
        };
        let slot = self
            .servers
            .lock()
            .get(server)
            .cloned()
            .ok_or_else(|| format!("unknown tool {name:?}"))?;
        let epoch = slot.epoch();
        let rpc = {
            let _gate = slot.gate.lock().await;
            slot.live_or_spawn(server, name, epoch).await?
        };
        execute_published(&slot, server, tool, rpc, args, epoch).await
    }

    /// `mcp_reload` — kill every server, reset the retry budgets, then
    /// run the same reconcile a send would. Configured rows come back
    /// with a fresh `tools/list`; dead ones get a full new budget.
    pub(crate) async fn reload(&self, rows: &[McpServerPref], env_path: Option<&str>) {
        let slots: Vec<Arc<ServerSlot>> = self.servers.lock().values().cloned().collect();
        // Cancel the current generation and preempt wedged calls BEFORE
        // waiting on any lifecycle gate. The epoch bump shares the `state`
        // critical section with publication/authorization checks, so a lazy
        // spawn that finishes after this pass cannot publish and issue a
        // pre-reload call merely because its child was not yet visible here.
        for slot in &slots {
            let rpc = {
                let state = slot.state.lock();
                slot.bump_epoch_locked();
                match &*state {
                    ServerState::Alive { rpc, .. } => Some(Arc::clone(rpc)),
                    _ => None,
                }
            };
            if let Some(rpc) = rpc {
                rpc.kill();
            }
        }
        for slot in slots {
            let _gate = slot.gate.lock().await;
            // A spawn that was already in progress may have published while
            // this reload waited for the gate; kill that late child too.
            let rpc = {
                let state = slot.state.lock();
                match &*state {
                    ServerState::Alive { rpc, .. } => Some(Arc::clone(rpc)),
                    _ => None,
                }
            };
            if let Some(rpc) = rpc {
                rpc.kill();
            }
            let reset = {
                let mut state = slot.state.lock();
                if matches!(&*state, ServerState::Removed) {
                    false
                } else {
                    *state = ServerState::NotSpawned;
                    true
                }
            };
            if reset {
                slot.params.lock().retry_consumed = false;
            }
        }
        self.ensure_all(rows, env_path).await;
    }

    /// `mcp_status`'s read model — one row per CONFIGURED server (the
    /// rows drive the list; a never-ensured server reports
    /// `not_spawned`). Read-only: status never spawns.
    pub(crate) fn status(&self, rows: &[McpServerPref]) -> Vec<McpServerStatus> {
        rows.iter()
            .map(|row| {
                let fallback = || McpServerStatus {
                    name: row.name.clone(),
                    command: row.command.clone(),
                    args: row.args.clone(),
                    state: "not_spawned",
                    tools: Vec::new(),
                    error: None,
                };
                if row.disabled {
                    let mut s = fallback();
                    s.state = "disabled";
                    return s;
                }
                let servers = self.servers.lock();
                let Some(slot) = servers.get(&row.name) else {
                    return fallback();
                };
                let state = slot.state.lock();
                match &*state {
                    ServerState::Alive { rpc, tools } if rpc.is_closed() => McpServerStatus {
                        name: row.name.clone(),
                        command: row.command.clone(),
                        args: row.args.clone(),
                        state: "dead",
                        tools: tools.clone(),
                        error: Some("the server closed the pipe".to_string()),
                    },
                    ServerState::Alive { tools, .. } => McpServerStatus {
                        name: row.name.clone(),
                        command: row.command.clone(),
                        args: row.args.clone(),
                        state: "alive",
                        tools: tools.clone(),
                        error: None,
                    },
                    ServerState::Dead { error, tools, .. } => McpServerStatus {
                        name: row.name.clone(),
                        command: row.command.clone(),
                        args: row.args.clone(),
                        state: "dead",
                        tools: tools.clone(),
                        error: Some(error.clone()),
                    },
                    ServerState::NotSpawned | ServerState::Removed => fallback(),
                }
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::McpServerPref;
    use serde_json::json;
    use std::collections::BTreeMap;
    use std::path::{Path, PathBuf};
    use std::sync::atomic::AtomicU32;
    use std::time::Duration;
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

    /// Wire an `Rpc` to a scripted peer over a duplex pair — the test
    /// plays the server end by hand: read one request line, write one
    /// response line. No child process, no flakes.
    fn rpc_pair() -> (
        Rpc,
        tokio::io::BufReader<tokio::io::ReadHalf<tokio::io::DuplexStream>>,
        tokio::io::WriteHalf<tokio::io::DuplexStream>,
    ) {
        let (client, server) = tokio::io::duplex(64 * 1024);
        let (server_read, server_write) = tokio::io::split(server);
        let (client_read, client_write) = tokio::io::split(client);
        (
            Rpc::new(client_write, BufReader::new(client_read), None),
            BufReader::new(server_read),
            server_write,
        )
    }

    /// Read one request line off the server end and parse it.
    async fn read_request(
        reader: &mut tokio::io::BufReader<tokio::io::ReadHalf<tokio::io::DuplexStream>>,
    ) -> serde_json::Value {
        let mut line = String::new();
        reader.read_line(&mut line).await.unwrap();
        serde_json::from_str(line.trim()).unwrap()
    }

    #[tokio::test]
    async fn call_frames_one_json_object_per_line() {
        let (rpc, mut server_r, mut server_w) = rpc_pair();
        let server = tokio::spawn(async move {
            let req = read_request(&mut server_r).await;
            // Newline-delimited JSON-RPC 2.0 — no Content-Length headers.
            assert_eq!(req["jsonrpc"], "2.0");
            assert_eq!(req["method"], "tools/list");
            assert_eq!(req["params"], json!({}));
            let id = req["id"].as_u64().unwrap();
            server_w
                .write_all(
                    format!(
                        "{}\n",
                        json!({"jsonrpc":"2.0","id":id,"result":{"tools":[]}})
                    )
                    .as_bytes(),
                )
                .await
                .unwrap();
            server_w.flush().await.unwrap();
        });
        let result = rpc.call("tools/list", json!({})).await.unwrap();
        assert_eq!(result["tools"], json!([]));
        server.await.unwrap();
    }

    #[tokio::test]
    async fn responses_demux_by_id_out_of_order() {
        let (rpc, mut server_r, mut server_w) = rpc_pair();
        let server = tokio::spawn(async move {
            let first = read_request(&mut server_r).await;
            let second = read_request(&mut server_r).await;
            // Answer in REVERSE order — each call must still resolve its
            // own response.
            for req in [second, first] {
                let id = req["id"].as_u64().unwrap();
                let method = req["method"].as_str().unwrap().to_string();
                server_w
                    .write_all(
                        format!("{}\n", json!({"jsonrpc":"2.0","id":id,"result":{"method":method}}))
                            .as_bytes(),
                    )
                    .await
                    .unwrap();
            }
            server_w.flush().await.unwrap();
        });
        let (a, b) = tokio::join!(rpc.call("one", json!({})), rpc.call("two", json!({})));
        assert_eq!(a.unwrap()["method"], "one");
        assert_eq!(b.unwrap()["method"], "two");
        server.await.unwrap();
    }

    #[tokio::test]
    async fn server_requests_never_resolve_pending_calls() {
        let (rpc, mut server_r, mut server_w) = rpc_pair();
        let server = tokio::spawn(async move {
            let req = read_request(&mut server_r).await;
            let id = req["id"].as_u64().unwrap();
            // A server→client request can collide with the client's id —
            // it is still not a response and must not resolve the call.
            server_w
                .write_all(
                    format!(
                        "{}\n",
                        json!({"jsonrpc":"2.0","id":id,"method":"roots/list","params":{}})
                    )
                    .as_bytes(),
                )
                .await
                .unwrap();
            server_w
                .write_all(
                    format!(
                        "{}\n",
                        json!({"jsonrpc":"2.0","id":id,"result":{"ok":true}})
                    )
                    .as_bytes(),
                )
                .await
                .unwrap();
            server_w.flush().await.unwrap();
        });
        let result = rpc.call("tools/list", json!({})).await.unwrap();
        assert_eq!(result, json!({"ok": true}));
        server.await.unwrap();
    }

    #[tokio::test]
    async fn calls_after_eof_error_fast() {
        let (rpc, mut server_r, mut server_w) = rpc_pair();
        let server = tokio::spawn(async move {
            let _req = read_request(&mut server_r).await;
            // Half-close: the client sees EOF, but its own write side
            // stays open — the hang shape this regression covers.
            server_w.shutdown().await.unwrap();
            server_r
        });
        let err = rpc.call("prime", json!({})).await.unwrap_err();
        assert!(matches!(err, RpcError::Transport(_)));
        let _server_r = server.await.unwrap();

        let err = tokio::time::timeout(
            std::time::Duration::from_secs(1),
            rpc.call("after-eof", json!({})),
        )
        .await
        .expect("post-EOF call hung")
        .unwrap_err();
        assert!(matches!(err, RpcError::Transport(_)));
    }

    #[tokio::test]
    async fn error_objects_map_to_server_errors() {
        let (rpc, mut server_r, mut server_w) = rpc_pair();
        let server = tokio::spawn(async move {
            let req = read_request(&mut server_r).await;
            let id = req["id"].as_u64().unwrap();
            server_w
                .write_all(
                    format!(
                        "{}\n",
                        json!({"jsonrpc":"2.0","id":id,"error":{"code":-32601,"message":"method not found"}})
                    )
                    .as_bytes(),
                )
                .await
                .unwrap();
            server_w.flush().await.unwrap();
        });
        let err = rpc.call("nope", json!({})).await.unwrap_err();
        assert!(matches!(err, RpcError::Server(ref m) if m == "method not found"));
        server.await.unwrap();
    }

    #[tokio::test]
    async fn eof_fails_pending_calls_as_transport() {
        let (rpc, mut server_r, server_w) = rpc_pair();
        let server = tokio::spawn(async move {
            let _req = read_request(&mut server_r).await;
            drop(server_w); // close the pipe without answering — child-death shape
        });
        let err = rpc.call("tools/call", json!({})).await.unwrap_err();
        assert!(matches!(err, RpcError::Transport(_)));
        server.await.unwrap();
    }

    #[tokio::test]
    async fn notifications_carry_no_id() {
        let (rpc, mut server_r, _server_w) = rpc_pair();
        let server = tokio::spawn(async move {
            let req = read_request(&mut server_r).await;
            assert_eq!(req["method"], "notifications/initialized");
            assert!(req.get("id").is_none());
        });
        rpc.notify("notifications/initialized").await.unwrap();
        server.await.unwrap();
    }

    // ------------------------------------------------------------------
    // McpService lifecycle — real spawns of the python fixture; every
    // test skips gracefully when python3 is absent.
    // ------------------------------------------------------------------

    /// `python3` on PATH? Probed once — dev machines have it; a minimal
    /// CI image may not, and integration coverage must degrade, not fail.
    fn python3_available() -> bool {
        static HAVE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        *HAVE.get_or_init(|| {
            std::process::Command::new("python3")
                .arg("--version")
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .status()
                .map(|s| s.success())
                .unwrap_or(false)
        })
    }

    fn fake_row(name: &str) -> McpServerPref {
        McpServerPref {
            name: name.into(),
            command: "python3".into(),
            args: vec![format!(
                "{}/tests/fixtures/fake_mcp_server.py",
                env!("CARGO_MANIFEST_DIR")
            )],
            env: BTreeMap::new(),
            disabled: false,
        }
    }

    fn row(name: &str, command: &str) -> McpServerPref {
        McpServerPref {
            name: name.into(),
            command: command.into(),
            args: vec![],
            env: BTreeMap::new(),
            disabled: false,
        }
    }

    fn fake_row_mode(name: &str, mode: &str) -> McpServerPref {
        let mut row = fake_row(name);
        row.args.push(mode.into());
        row
    }

    fn fake_row_mode_sentinel(name: &str, mode: &str, sentinel: &Path) -> McpServerPref {
        let mut row = fake_row_mode(name, mode);
        row.args.push(sentinel.to_string_lossy().into_owned());
        row
    }

    fn slow_fake_row(name: &str, sentinel: &Path) -> McpServerPref {
        fake_row_mode_sentinel(name, "slow-list", sentinel)
    }

    fn hang_fake_row(name: &str, sentinel: &Path) -> McpServerPref {
        fake_row_mode_sentinel(name, "hang-on-call", sentinel)
    }

    fn slow_hang_fake_row(name: &str, sentinel: &Path) -> McpServerPref {
        fake_row_mode_sentinel(name, "slow-list+hang-on-call", sentinel)
    }

    fn test_temp_dir() -> PathBuf {
        static N: AtomicU32 = AtomicU32::new(0);
        let dir = std::env::temp_dir().join(format!(
            "marvis-mcp-test-{}-{}",
            std::process::id(),
            N.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn slot(svc: &McpService, server: &str) -> Option<Arc<ServerSlot>> {
        svc.servers.lock().get(server).cloned()
    }

    fn transport_closed(svc: &McpService, server: &str) -> bool {
        let Some(slot) = slot(svc, server) else {
            return false;
        };
        let state = slot.state.lock();
        match &*state {
            ServerState::Alive { rpc, .. } => rpc.is_closed(),
            _ => false,
        }
    }

    fn slot_is_dead(svc: &McpService, server: &str) -> bool {
        let Some(slot) = slot(svc, server) else {
            return false;
        };
        let state = slot.state.lock();
        matches!(&*state, ServerState::Dead { .. })
    }

    fn gate_is_locked(svc: &McpService, server: &str) -> bool {
        let Some(slot) = slot(svc, server) else {
            return false;
        };
        let guard = slot.gate.try_lock();
        guard.is_err()
    }

    async fn wait_for_transport_closed(svc: &McpService, server: &str) {
        for _ in 0..200 {
            if transport_closed(svc, server) {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("transport for {server} did not close");
    }

    async fn wait_for_file(path: &Path) {
        for _ in 0..200 {
            if path.exists() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("fixture sentinel {} never appeared", path.display());
    }

    #[tokio::test]
    async fn handshake_spawns_lazily_and_caches_namespaced_tools() {
        if !python3_available() {
            eprintln!("python3 missing — skipping");
            return;
        }
        let svc = McpService::new();
        // Nothing spawned before the first ensure — status reads the
        // config rows without touching the lifecycle.
        let rows = vec![fake_row("fake")];
        let before = svc.status(&rows);
        assert_eq!(before[0].state, "not_spawned");
        assert!(svc.specs().is_empty());

        svc.ensure_all(&rows, None).await;
        let specs = svc.specs();
        let names: Vec<&str> = specs.iter().map(|t| t.name.as_str()).collect();
        assert_eq!(names, ["mcp:fake:echo", "mcp:fake:fail", "mcp:fake:die"]);
        let echo = &specs[0];
        assert_eq!(echo.description, "Echo back the text argument.");
        assert!(echo.parameters["properties"]["text"].is_object());
        assert!(svc.is_known("mcp:fake:echo"));
        assert!(!svc.is_known("mcp:fake:nope"));
        assert!(!svc.is_known("echo"));
        let after = svc.status(&rows);
        assert_eq!(after[0].state, "alive");
        assert_eq!(after[0].tools.len(), 3);
        assert!(after[0].error.is_none());
    }

    #[tokio::test]
    async fn execute_echoes_and_iserror_does_not_kill_the_server() {
        if !python3_available() {
            eprintln!("python3 missing — skipping");
            return;
        }
        let svc = McpService::new();
        let rows = vec![fake_row("fake")];
        svc.ensure_all(&rows, None).await;

        let out = svc
            .execute("mcp:fake:echo", json!({"text": "hello"}))
            .await
            .unwrap();
        assert_eq!(out.content, "hello");
        assert!(out.image_jpeg.is_none());

        // isError → Err, but the server is a live tool-level failure —
        // a following call still works.
        let err = svc.execute("mcp:fake:fail", json!({})).await.unwrap_err();
        assert!(err.contains("boom"), "{err}");
        assert_eq!(svc.status(&rows)[0].state, "alive");
        let out = svc
            .execute("mcp:fake:echo", json!({"text": "still alive"}))
            .await
            .unwrap();
        assert_eq!(out.content, "still alive");
    }

    #[tokio::test]
    async fn registry_routes_mcp_calls_end_to_end() {
        if !python3_available() {
            eprintln!("python3 missing — skipping");
            return;
        }
        let svc = Arc::new(McpService::new());
        svc.ensure_all(&[fake_row("fake")], None).await;
        let registry = crate::tools::ToolRegistry::new(Arc::clone(&svc));
        // The merged catalog: 8 built-ins plus the fixture's 3 tools.
        let specs = registry.specs(&[]);
        assert_eq!(specs.len(), 11);
        assert!(specs.iter().any(|s| s.name == "mcp:fake:echo"));
        assert!(registry.is_known("mcp:fake:echo"));
        let ctx = crate::tools::ToolContext {
            app: None,
            shot: || Ok(None),
        };
        let out = registry
            .execute("mcp:fake:echo", json!({"text": "routed"}), &ctx)
            .await
            .unwrap();
        assert_eq!(out.content, "routed");
    }

    #[tokio::test]
    async fn child_death_errors_in_flight_and_respawns_once_on_ensure() {
        if !python3_available() {
            eprintln!("python3 missing — skipping");
            return;
        }
        let svc = McpService::new();
        let rows = vec![fake_row("fake")];
        svc.ensure_all(&rows, None).await;

        // `die` kills the child mid-call — the in-flight call errors,
        // the server marks dead but its cache survives for is_known.
        let err = svc.execute("mcp:fake:die", json!({})).await.unwrap_err();
        assert!(err.contains("pipe"), "{err}");
        let dead = svc.status(&rows);
        assert_eq!(dead[0].state, "dead");
        assert!(dead[0].error.is_some());
        assert_eq!(dead[0].tools.len(), 3, "the cache survives death");
        assert!(svc.is_known("mcp:fake:echo"), "dead but still known");
        assert!(svc.specs().is_empty(), "dead servers never advertise");

        // Calls hitting the dead server error fast WITHOUT respawning —
        // the retry belongs to the next send's ensure.
        let err = svc.execute("mcp:fake:echo", json!({"text": "x"})).await.unwrap_err();
        assert!(err.contains("dead"), "{err}");
        assert_eq!(svc.status(&rows)[0].state, "dead");

        // The next send's ensure is the single automatic retry.
        svc.ensure_all(&rows, None).await;
        assert_eq!(svc.status(&rows)[0].state, "alive");
        let out = svc
            .execute("mcp:fake:echo", json!({"text": "back"}))
            .await
            .unwrap();
        assert_eq!(out.content, "back");
    }

    #[tokio::test]
    async fn successful_respawn_consumes_retry_budget() {
        if !python3_available() {
            eprintln!("python3 missing — skipping");
            return;
        }
        let svc = McpService::new();
        let rows = vec![fake_row("fake")];
        svc.ensure_all(&rows, None).await;

        // First death earns exactly one automatic retry, and attempting it
        // consumes the budget even though the respawn succeeds.
        let err = svc.execute("mcp:fake:die", json!({})).await.unwrap_err();
        assert!(err.contains("pipe"), "{err}");
        svc.ensure_all(&rows, None).await;
        assert_eq!(svc.status(&rows)[0].state, "alive");

        // The respawned server dies again: unchanged params must NOT earn
        // another respawn. This is the die→respawn→die loop regression.
        let err = svc.execute("mcp:fake:die", json!({})).await.unwrap_err();
        assert!(err.contains("pipe"), "{err}");
        svc.ensure_all(&rows, None).await;
        assert_eq!(svc.status(&rows)[0].state, "dead");
        assert!(svc.specs().is_empty());
    }

    #[tokio::test]
    async fn idle_death_after_handshake_is_reconciled_and_not_advertised() {
        if !python3_available() {
            eprintln!("python3 missing — skipping");
            return;
        }
        let svc = McpService::new();
        let rows = vec![fake_row_mode("fake", "exit-after-list")];
        svc.ensure_all(&rows, None).await;
        wait_for_transport_closed(&svc, "fake").await;

        // Even before ensure mutates the lifecycle, read models must not
        // present the enum-Alive corpse as live or advertise its tools.
        assert!(
            svc.specs().is_empty(),
            "a closed transport never advertises"
        );
        assert_ne!(svc.status(&rows)[0].state, "alive");

        // The next ensure reconciles the corpse BEFORE deciding, so it
        // spends the one retry. The replacement fixture exits after its own
        // tools/list too; once that EOF lands, a further ensure reconciles
        // it but must not spend another retry.
        svc.ensure_all(&rows, None).await;
        wait_for_transport_closed(&svc, "fake").await;
        svc.ensure_all(&rows, None).await;

        assert!(
            slot_is_dead(&svc, "fake"),
            "the corpse must reconcile to Dead"
        );
        assert!(svc.specs().is_empty(), "dead servers never advertise");
        let status = svc.status(&rows);
        assert_eq!(status[0].state, "dead");
        assert_eq!(status[0].tools.len(), 3, "the cache survives death");
        assert!(status[0].error.is_some());
        assert!(
            svc.is_known("mcp:fake:echo"),
            "dead but still honestly known"
        );
    }

    #[tokio::test]
    async fn spawn_failure_marks_dead_and_retry_budget_is_single() {
        if !python3_available() {
            eprintln!("python3 missing — skipping");
            return;
        }
        let svc = McpService::new();
        let rows = vec![row("ghost", "marvis-no-such-binary-xyz")];
        svc.ensure_all(&rows, None).await;
        let dead = svc.status(&rows);
        assert_eq!(dead[0].state, "dead");
        assert!(dead[0].error.is_some());
        assert!(dead[0].tools.is_empty());

        // Second ensure consumes the single retry (spawn fails again —
        // still dead); third ensure is a no-op — the budget is spent.
        svc.ensure_all(&rows, None).await;
        assert_eq!(svc.status(&rows)[0].state, "dead");
        svc.ensure_all(&rows, None).await;
        assert_eq!(svc.status(&rows)[0].state, "dead");
        // A config change re-arms: same name, fixed command respawns.
        let fixed = vec![fake_row("ghost")];
        svc.ensure_all(&fixed, None).await;
        assert_eq!(svc.status(&fixed)[0].state, "alive");
    }

    #[tokio::test]
    async fn reload_respawns_and_removed_servers_die() {
        if !python3_available() {
            eprintln!("python3 missing — skipping");
            return;
        }
        let svc = McpService::new();
        let rows = vec![fake_row("fake")];
        svc.ensure_all(&rows, None).await;
        assert_eq!(svc.status(&rows)[0].state, "alive");

        // Reload keeps the row and comes back alive with fresh tools.
        svc.reload(&rows, None).await;
        assert_eq!(svc.status(&rows)[0].state, "alive");
        assert_eq!(svc.status(&rows)[0].tools.len(), 3);

        // A row leaving the config dies on the next ensure — its slot
        // disappears and the name stops resolving.
        svc.ensure_all(&[], None).await;
        assert!(!svc.is_known("mcp:fake:echo"));
        assert!(svc.specs().is_empty());
    }

    #[tokio::test]
    async fn disabled_rows_never_spawn_and_kill_on_disable() {
        if !python3_available() {
            eprintln!("python3 missing — skipping");
            return;
        }
        let svc = McpService::new();
        let rows = vec![fake_row("fake")];
        svc.ensure_all(&rows, None).await;
        assert_eq!(svc.status(&rows)[0].state, "alive");

        // The same row, now disabled: the next ensure kills the child and
        // the status reads disabled — the removal machinery does the work.
        let mut disabled_rows = vec![fake_row("fake")];
        disabled_rows[0].disabled = true;
        svc.ensure_all(&disabled_rows, None).await;
        assert_eq!(svc.status(&disabled_rows)[0].state, "disabled");
        assert!(svc.specs().is_empty());

        // Re-enabling respawns lazily on the next ensure.
        svc.ensure_all(&rows, None).await;
        assert_eq!(svc.status(&rows)[0].state, "alive");
    }

    #[tokio::test]
    async fn disabled_row_without_history_reports_disabled_not_spawned() {
        let svc = McpService::new();
        let mut rows = vec![row("off", "npx")];
        rows[0].disabled = true;
        svc.ensure_all(&rows, None).await;
        let st = svc.status(&rows);
        assert_eq!(st[0].state, "disabled");
        assert!(st[0].tools.is_empty());
    }

    #[tokio::test]
    async fn removal_to_empty_tombstones_and_kills_the_last_server() {
        if !python3_available() {
            eprintln!("python3 missing — skipping");
            return;
        }
        let svc = McpService::new();
        let rows = vec![fake_row("fake")];
        svc.ensure_all(&rows, None).await;
        assert_eq!(svc.status(&rows)[0].state, "alive");
        let held = slot(&svc, "fake").expect("published slot missing");
        let rpc = match &*held.state.lock() {
            ServerState::Alive { rpc, .. } => Arc::clone(rpc),
            _ => panic!("the server must be alive before removal"),
        };

        // The last `[[mcp.servers]]` row deleted → an empty row set,
        // which is pure removal: `send` calls `ensure_all` on it
        // unconditionally because this pass is the only thing that
        // revokes the final server's access (remove = revoke).
        svc.ensure_all(&[], None).await;

        // The slot leaves the map entirely — the name stops resolving,
        // the tools stop advertising, and a re-listed row reads
        // `not_spawned`. Calls hit the honest "unknown tool" error.
        assert!(slot(&svc, "fake").is_none(), "the slot must be evicted");
        assert!(!svc.is_known("mcp:fake:echo"));
        assert!(svc.specs().is_empty());
        assert_eq!(svc.status(&rows)[0].state, "not_spawned");
        let err = svc
            .execute("mcp:fake:echo", json!({"text": "x"}))
            .await
            .unwrap_err();
        assert!(err.contains("unknown tool"), "{err}");
        // The tombstone landed synchronously under the state lock; the
        // kill's pipe EOF follows it — the child must actually die.
        assert!(matches!(&*held.state.lock(), ServerState::Removed));
        for _ in 0..200 {
            if rpc.is_closed() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert!(
            rpc.is_closed(),
            "the removed server's child was never killed"
        );
    }

    #[tokio::test]
    async fn reload_preempts_wedged_call() {
        if !python3_available() {
            eprintln!("python3 missing — skipping");
            return;
        }
        let dir = test_temp_dir();
        let sentinel = dir.join("call-events");
        let hang_marker = dir.join("call-events.hang");
        let svc = Arc::new(McpService::new());
        let rows = vec![hang_fake_row("fake", &sentinel)];
        svc.ensure_all(&rows, None).await;

        let call = {
            let svc = Arc::clone(&svc);
            tokio::spawn(async move { svc.execute("mcp:fake:hang", json!({})).await })
        };
        // The fixture writes this marker inside the never-answering tool —
        // unlike the lifecycle gate, it proves the call itself is in flight.
        wait_for_file(&hang_marker).await;
        assert!(!call.is_finished(), "the hang call must still be in flight");

        // 5s is far below the 120s tools/call budget: reload must not wait
        // for the wedged response, and its kill must make the caller finish.
        tokio::time::timeout(Duration::from_secs(5), svc.reload(&rows, None))
            .await
            .expect("reload waited behind the wedged call");
        let joined = tokio::time::timeout(Duration::from_secs(5), call)
            .await
            .expect("killed call did not finish")
            .expect("call task panicked");
        let err = joined.unwrap_err();
        assert!(err.contains("pipe"), "{err}");
        assert_eq!(svc.status(&rows)[0].state, "alive");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test(flavor = "current_thread")]
    async fn reload_during_lazy_spawn_cancels_publication_and_completes() {
        if !python3_available() {
            eprintln!("python3 missing — skipping");
            return;
        }
        let dir = test_temp_dir();
        let sentinel = dir.join("handshake-started");
        let hang_marker = dir.join("handshake-started.hang");
        let row = slow_hang_fake_row("fake", &sentinel);
        let rows = vec![row.clone()];
        let svc = Arc::new(McpService::new());
        svc.servers.lock().insert(
            "fake".to_string(),
            Arc::new(ServerSlot::new(SpawnParams {
                row,
                env_path: None,
            })),
        );

        // The lazy execute holds the lifecycle gate through the handshake.
        // The fixture touches the sentinel after receiving tools/list, then
        // sleeps — reload therefore starts in the exact pre-publication
        // window rather than merely racing task startup.
        let call = {
            let svc = Arc::clone(&svc);
            tokio::spawn(async move { svc.execute("mcp:fake:hang", json!({})).await })
        };
        wait_for_file(&sentinel).await;
        assert!(
            gate_is_locked(&svc, "fake"),
            "the lazy spawn must still own the lifecycle gate"
        );
        let reload = {
            let svc = Arc::clone(&svc);
            let rows = rows.clone();
            tokio::spawn(async move { svc.reload(&rows, None).await })
        };
        // current_thread plus this yield makes the ordering deterministic:
        // reload polls its synchronous epoch-bump pre-pass and queues on the
        // gate before the fixture's 300ms tools/list delay can expire.
        tokio::task::yield_now().await;

        tokio::time::timeout(Duration::from_secs(5), reload)
            .await
            .expect("reload waited behind the spawn-turned-hanging-call")
            .expect("reload task panicked");
        let joined = tokio::time::timeout(Duration::from_secs(5), call)
            .await
            .expect("cancelled lazy spawn never finished")
            .expect("call task panicked");
        let err = joined.unwrap_err();
        assert!(
            err.contains("reloaded during spawn"),
            "the pre-reload spawn must be semantically cancelled: {err}"
        );
        assert!(
            !hang_marker.exists(),
            "a cancelled pre-reload publication issued the hanging tools/call"
        );
        assert_eq!(svc.status(&rows)[0].state, "alive");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn tombstone_after_publication_blocks_call_issuance() {
        if !python3_available() {
            eprintln!("python3 missing — skipping");
            return;
        }
        let dir = test_temp_dir();
        let sentinel = dir.join("server-events");
        let echo_marker = dir.join("server-events.echo");
        let row = fake_row_mode_sentinel("fake", "normal", &sentinel);
        let rows = vec![row];
        let svc = McpService::new();
        svc.ensure_all(&rows, None).await;
        assert_eq!(svc.status(&rows)[0].state, "alive");
        let slot = slot(&svc, "fake").expect("published slot missing");
        let epoch = slot.epoch();

        // Tombstone AFTER publication but deliberately do not kill the child:
        // if the issuance path skips its authorization check, the live fixture
        // really will execute echo and write the marker. That makes deletion
        // of the post-publication check fail this test rather than slip past it.
        let rpc = slot.mark_removed().expect("published rpc missing");
        let err = execute_published(
            &slot,
            "fake",
            "echo",
            Arc::clone(&rpc),
            json!({"text": "must not run"}),
            epoch,
        )
        .await
        .unwrap_err();
        assert!(err.contains("no longer live"), "{err}");
        assert!(
            !echo_marker.exists(),
            "the tombstoned server executed a tools/call"
        );
        rpc.kill();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn removal_during_lazy_spawn_blocks_call_issuance() {
        if !python3_available() {
            eprintln!("python3 missing — skipping");
            return;
        }
        let dir = test_temp_dir();
        let sentinel = dir.join("handshake-started");
        let echo_marker = dir.join("handshake-started.echo");
        let row = slow_fake_row("fake", &sentinel);
        let svc = Arc::new(McpService::new());
        svc.servers.lock().insert(
            "fake".to_string(),
            Arc::new(ServerSlot::new(SpawnParams {
                row: row.clone(),
                env_path: None,
            })),
        );

        // The call itself performs the lazy spawn. The fixture touches the
        // sentinel when it reaches tools/list, so removal is guaranteed to
        // race an in-progress handshake rather than merely racing task start.
        let call = {
            let svc = Arc::clone(&svc);
            tokio::spawn(async move {
                svc.execute("mcp:fake:echo", json!({"text": "must not run"}))
                    .await
            })
        };
        wait_for_file(&sentinel).await;
        svc.ensure_all(&[], None).await;

        let joined = tokio::time::timeout(Duration::from_secs(5), call)
            .await
            .expect("removed lazy spawn never finished")
            .expect("call task panicked");
        let err = joined.unwrap_err();
        assert!(err.contains("removed"), "{err}");
        assert!(
            !echo_marker.exists(),
            "the removed server executed a tools/call"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn stale_epoch_after_gate_never_starts_a_doomed_spawn() {
        let slot = Arc::new(ServerSlot::new(SpawnParams {
            // An invalid command makes the mutation observable: without the
            // epoch gate this is an immediate spawn error, never the reloaded
            // fast-path this test asserts.
            row: row("fake", "marvis-no-such-binary-xyz"),
            env_path: None,
        }));
        let epoch = slot.epoch();
        {
            let _state = slot.state.lock();
            slot.bump_epoch_locked();
        }

        let _gate = slot.gate.lock().await;
        let err = match slot.live_or_spawn("fake", "mcp:fake:echo", epoch).await {
            Ok(_) => panic!("a stale epoch must never authorize a live rpc"),
            Err(err) => err,
        };
        assert!(err.contains("reloaded"), "{err}");
        assert!(
            matches!(&*slot.state.lock(), ServerState::NotSpawned),
            "a stale execute must not consume the slot with a doomed spawn"
        );
    }

    #[tokio::test]
    async fn unknown_and_malformed_names_error_before_any_spawn() {
        let svc = McpService::new();
        assert!(svc.execute("mcp:nope:echo", json!({})).await.is_err());
        assert!(svc.execute("mcp:no-second-colon", json!({})).await.is_err());
        assert!(svc.execute("echo", json!({})).await.is_err());
    }

    // ------------------------------------------------------------------
    // Pure state-machine + parsing units.
    // ------------------------------------------------------------------

    // NOTE: `#[tokio::test]`, not `#[test]` — constructing the fixture
    // `Rpc` spawns the reader task, which panics outside a runtime.
    #[tokio::test]
    async fn ensure_decision_matrix() {
        let alive = ServerState::Alive {
            rpc: Arc::new(Rpc::new(
                tokio::io::sink(),
                BufReader::new(tokio::io::empty()),
                None,
            )),
            tools: vec![],
        };
        assert_eq!(ensure_decision(&alive, false, false), EnsureDecision::Skip);
        assert_eq!(
            ensure_decision(&alive, true, false),
            EnsureDecision::Respawn
        );
        assert_eq!(
            ensure_decision(&ServerState::NotSpawned, false, false),
            EnsureDecision::Spawn
        );
        assert_eq!(
            ensure_decision(&ServerState::NotSpawned, true, false),
            EnsureDecision::Spawn
        );
        assert_eq!(
            ensure_decision(&ServerState::Removed, false, false),
            EnsureDecision::Skip
        );
        let dead = ServerState::Dead {
            error: "x".into(),
            tools: vec![],
        };
        assert_eq!(ensure_decision(&dead, false, false), EnsureDecision::Retry);
        assert_eq!(ensure_decision(&dead, true, false), EnsureDecision::Spawn);
        assert_eq!(ensure_decision(&dead, false, true), EnsureDecision::Skip);
        assert_eq!(ensure_decision(&dead, true, true), EnsureDecision::Spawn);
    }

    #[test]
    fn parse_tools_list_namespaces_and_drops_malformed() {
        let result = json!({
            "tools": [
                {"name": "read_file", "description": "Read.", "inputSchema": {"type": "object", "properties": {}}},
                {"name": "no_schema"},
                {"name": "bad:colon"},
                {"noname": true}
            ]
        });
        let tools = parse_tools_list("fs", &result).unwrap();
        assert_eq!(tools.len(), 2);
        assert_eq!(tools[0].name, "mcp:fs:read_file");
        assert_eq!(tools[0].description, "Read.");
        assert_eq!(tools[1].name, "mcp:fs:no_schema");
        assert_eq!(tools[1].description, "");
        assert_eq!(tools[1].parameters["type"], "object");
        assert!(parse_tools_list("fs", &json!({"nope": 1})).is_err());
    }

    #[test]
    fn parse_call_result_concatenates_text_and_maps_iserror() {
        let ok = parse_call_result(&json!({
            "content": [
                {"type": "text", "text": "one"},
                {"type": "text", "text": "two"}
            ]
        }))
        .unwrap();
        assert_eq!(ok.content, "one\n\ntwo");
        assert!(ok.image_jpeg.is_none());

        let noted = parse_call_result(&json!({
            "content": [
                {"type": "text", "text": "head"},
                {"type": "image", "data": "..."}
            ]
        }))
        .unwrap();
        assert!(noted.content.contains("head"));
        assert!(noted.content.contains("1 non-text content block(s) omitted"));

        let err = parse_call_result(&json!({
            "content": [{"type": "text", "text": "boom"}],
            "isError": true
        }))
        .unwrap_err();
        assert_eq!(err, "boom");

        let empty = parse_call_result(&json!({})).unwrap();
        assert_eq!(empty.content, "");
    }
}
