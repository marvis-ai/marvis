//! mcpserver — Marvis as an MCP server: the mirror of `mcp.rs`'s
//! client. NDJSON-RPC over a unix socket; CLIs reach it through the
//! shim. `tools/list` feeds from the same registry seam as the native
//! loop so Settings toggles govern both identically.
//!
//! One task per connection; messages within a connection are answered
//! in order of receipt (CLIs issue them serially in practice). The
//! shim may open with a one-line session preamble
//! (`{"marvis_session":"…"}`) — consumed here before protocol parsing,
//! never JSON-RPC — keying every ungranted `tools/call` on the
//! connection to the ask that minted the token, so the approval card
//! lands in the exact Ask conversation that spawned the CLI.
//!
//! The module is unix-only: the socket is a unix domain socket, the
//! app is macOS-first, and Windows has no shim surface.

use std::collections::HashMap;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use base64::{engine::general_purpose::STANDARD as B64, Engine as _};
use parking_lot::Mutex;
use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader};

use crate::ask::tools::{resolve_call, PendingApproval, ToolRunConfig};
use crate::config::Config;
use crate::llm::ToolCall;
use crate::tools::{ToolContext, ToolOutput, ToolRegistry};
use crate::McpSessions;

/// Everything the server shares into every connection task — the gate
/// inputs the ungranted path needs beyond the execution surface
/// (`registry`/`config`/`ctx`, held since the execution task): the
/// session routing map the ask pipeline writes per cli-candidate run,
/// and the pending-approval map the card's answer resolves through
/// (the SAME `AskService::pending_tools` share the native loop uses —
/// `ask_tool_respond` can't tell a cli-origin card from a native one).
/// Clone is cheap (Arcs + the `ToolContext`'s own Arc/fn-ptr fields)
/// and happens once per connection, never per call.
#[derive(Clone)]
pub(crate) struct GateShares {
    pub registry: Arc<ToolRegistry>,
    pub config: Arc<Mutex<Config>>,
    pub ctx: ToolContext,
    pub sessions: McpSessions,
    pub pending: Arc<Mutex<HashMap<String, PendingApproval>>>,
}

/// JSON-RPC 2.0's parse error — a line that isn't JSON at all. The
/// response id is null per spec (there is nothing to echo).
const PARSE_ERROR: i64 = -32700;

/// JSON-RPC 2.0's method-not-found — unknown methods.
const METHOD_NOT_FOUND: i64 = -32601;

/// JSON-RPC 2.0's invalid-params — a `tools/call` frame whose `name`
/// isn't a string or whose `arguments` isn't object-or-absent. These
/// are PROTOCOL errors (the CLI spoke wrong), unlike tool failures,
/// which are content the model reads.
const INVALID_PARAMS: i64 = -32602;

/// One frame = one compact JSON object + `\n`. Newline-delimited
/// JSON-RPC — the exact mirror of the client codec's writer in
/// `mcp.rs` (kept private on both sides; the two codecs evolve with
/// their own transports).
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

/// One error response frame — `id` is the request's own, or null for
/// a parse error where nothing echoable arrived.
fn error_frame(id: &Value, code: i64, message: String) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": { "code": code, "message": message },
    })
}

/// What the connection's first parsed object is. Only line one can be
/// the shim's preamble — everything after it is protocol traffic.
enum FirstLine {
    /// `{"marvis_session":"…"}` — capture the token for Task 3's
    /// approval routing (a non-string value still consumes the line
    /// but carries no usable token). Never treated as JSON-RPC, even
    /// when the object also carries request-shaped keys.
    Preamble(Option<String>),
    /// Anything else — the client started speaking MCP from byte zero.
    Traffic,
}

/// Classify the first line's parsed object: presence of the
/// `marvis_session` key alone makes it the preamble.
fn classify_first_line(msg: &Value) -> FirstLine {
    match msg.get("marvis_session") {
        Some(token) => FirstLine::Preamble(token.as_str().map(str::to_string)),
        None => FirstLine::Traffic,
    }
}

/// One `tools/call` result frame — `content` parts plus the explicit
/// `isError` flag. Tool-level outcomes (unknown, disabled, ungranted,
/// execution failure) are CONTENT the CLI's model reads and reacts to,
/// never JSON-RPC error objects; only malformed call params earn the
/// transport-level `-32602`.
fn call_result_frame(id: &Value, content: Vec<Value>, is_error: bool) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "result": {
            "content": content,
            "isError": is_error,
        },
    })
}

/// The single-text-part isError frame every rejection/failure shares.
fn call_error_frame(id: &Value, message: String) -> Value {
    call_result_frame(id, vec![json!({ "type": "text", "text": message })], true)
}

/// The MCP content parts one execution maps to — text first, then the
/// jpeg as base64 image content when the tool captured one. Shared by
/// the granted fast path (`ToolOutput`) and the gated path
/// (`ToolResult`) — both carry the same two fields.
fn content_parts(content: String, image_jpeg: Option<Vec<u8>>) -> Vec<Value> {
    let mut parts = vec![json!({ "type": "text", "text": content })];
    if let Some(jpeg) = image_jpeg {
        parts.push(json!({
            "type": "image",
            "data": B64.encode(jpeg),
            "mimeType": "image/jpeg",
        }));
    }
    parts
}

/// The ungranted arm — the session-routed approval card. The call
/// resolves through the native loop's own [`resolve_call`] with the
/// emitting ask's transplanted run/session/emit/cancel, so the card
/// lands in the exact Ask conversation that spawned the cli and its
/// answer comes back through the same `ask_tool_respond` oneshot.
/// Routing: the connection's preamble token keys the map directly;
/// a missing/unknown token falls back per spec — exactly one live
/// entry routes there (the call had to come from the only in-flight
/// cli ask), zero entries rejects with the approval-context message,
/// multiple rejects naming the ambiguity (front-most is unknowable).
/// Deny/cancel inside the gate reads back as isError content the
/// cli's model can react to — never a hang, never a transport error.
async fn ungranted_call_frame(
    id: &Value,
    name: &str,
    args: Value,
    shares: &GateShares,
    conn_token: Option<&str>,
) -> Value {
    // One short locked read — the context clones out (`Arc` + ids) and
    // the guard drops inside this block, before any `.await` (rule 14).
    let (context, entries) = {
        let map = shares.sessions.lock();
        let direct = conn_token.and_then(|token| map.get(token).cloned());
        let entries = map.len();
        let fallback = if direct.is_none() && entries == 1 {
            map.values().next().cloned()
        } else {
            None
        };
        (direct.or(fallback), entries)
    };
    let Some(context) = context else {
        if entries > 1 {
            return call_error_frame(
                id,
                format!(
                    "tool {name:?} needs approval but {entries} Marvis asks are in flight — \
                     the approval card can't be routed unambiguously; grant the tool in \
                     Settings → Tools or retry with a single ask running"
                ),
            );
        }
        return call_error_frame(
            id,
            format!("tool {name:?} needs Marvis approval context — invoke through a Marvis Ask"),
        );
    };
    // The gate's run config: registry/config/pending/ctx are the
    // server's startup shares; run/session/emit/cancel transplant from
    // the routed ask's entry. `specs`/`max_calls` are loop-level
    // fields the gate never reads (advertising and budgeting belong
    // to the native stream, not to one routed call) — inert here.
    // `app` mirrors the pipeline's construction: the same handle the
    // ctx carries, for the `Always` grant's `config:changed` emit.
    static MCP_CALLS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let call = ToolCall {
        // Process-unique call id — pending keys are run-scoped, but two
        // connections serving one run could reuse the same JSON-RPC id.
        id: format!(
            "mcp-{}",
            MCP_CALLS.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ),
        name: name.to_string(),
        arguments: args,
    };
    let tc = ToolRunConfig {
        specs: Vec::new(),
        registry: Arc::clone(&shares.registry),
        ctx: shares.ctx.clone(),
        pending: Arc::clone(&shares.pending),
        run: context.run,
        session_id: context.session_id,
        config: Arc::clone(&shares.config),
        app: shares.ctx.app.clone(),
        max_calls: 0,
    };
    let result = resolve_call(&tc, &call, context.emit.as_ref(), &context.cancel).await;
    call_result_frame(
        id,
        content_parts(result.content, result.image_jpeg),
        result.is_error,
    )
}

/// `tools/call` — validate, gate, execute, map. The gate mirrors the
/// native loop's precedence (`ask/tools.rs`): unknown → isError;
/// disabled → isError even when granted; granted → execute with no
/// approval surface and no sessions lookup at all; ungranted → the
/// session-routed approval card ([`ungranted_call_frame`]). The config
/// guard is taken and dropped inside its one short block, before any
/// `.await` (rule 14).
async fn tools_call_frame(
    id: &Value,
    params: Option<&Value>,
    shares: &GateShares,
    conn_token: Option<&str>,
) -> Value {
    // Params validation — protocol-level, so these answer -32602
    // error objects rather than tool results.
    let Some(name) = params.and_then(|p| p.get("name")).and_then(Value::as_str) else {
        return error_frame(
            id,
            INVALID_PARAMS,
            "tools/call: params must carry a string \"name\"".into(),
        );
    };
    let args = match params.and_then(|p| p.get("arguments")) {
        None | Some(Value::Null) => json!({}),
        Some(v) if v.is_object() => v.clone(),
        Some(_) => {
            return error_frame(
                id,
                INVALID_PARAMS,
                "tools/call: \"arguments\" must be an object".into(),
            )
        }
    };

    // The gate. `mcp:`-prefixed names are never this server's tools —
    // the same non-goal `tools/list` enforces: exposing downstream
    // servers back through the bridge adds no capability, so they read
    // as unknown here even when live and granted in the native loop.
    if name.starts_with("mcp:") || !shares.registry.is_known(name) {
        return call_error_frame(id, format!("unknown tool {name:?} — not available"));
    }
    let (disabled, granted) = {
        let cfg = shares.config.lock();
        (
            cfg.tools.disabled.iter().any(|d| d == name),
            cfg.tools.allowed.iter().any(|a| a == name),
        )
    };
    if disabled {
        return call_error_frame(id, format!("tool {name:?} is disabled"));
    }
    if !granted {
        return ungranted_call_frame(id, name, args, shares, conn_token).await;
    }
    match shares.registry.execute(name, args, &shares.ctx).await {
        Ok(ToolOutput {
            content,
            image_jpeg,
        }) => call_result_frame(id, content_parts(content, image_jpeg), false),
        Err(e) => call_error_frame(id, format!("tool {name:?} failed: {e}")),
    }
}

/// One request's full response frame. Async since Task 2: `tools/call`
/// awaits the registry's execution; every config read still happens in
/// a short synchronous guard block dropped before the await (rule 14).
async fn dispatch_frame(
    method: &str,
    id: &Value,
    params: Option<&Value>,
    shares: &GateShares,
    conn_token: Option<&str>,
) -> Value {
    match method {
        "initialize" => {
            // Echo the client's protocol version when offered — the
            // handshake agrees on whatever the CLI speaks; the server's
            // own default is the version the client codec handshakes.
            let version = params
                .and_then(|p| p.get("protocolVersion"))
                .and_then(Value::as_str)
                .unwrap_or("2025-03-26");
            json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": {
                    "protocolVersion": version,
                    "capabilities": { "tools": {} },
                    "serverInfo": { "name": "marvis", "version": env!("CARGO_PKG_VERSION") },
                },
            })
        }
        "ping" => json!({ "jsonrpc": "2.0", "id": id, "result": {} }),
        "tools/list" => {
            // Re-read per request — a Settings toggle applies on the
            // next CLI call without restarting anything. One short
            // locked read, cloned out, guard dropped (rule 14).
            let disabled = shares.config.lock().tools.disabled.clone();
            let tools: Vec<Value> = shares
                .registry
                .specs(&disabled)
                .into_iter()
                // The spec's non-goal: downstream `mcp:server:tool` names
                // are never re-exposed through this server — CLIs can
                // configure those servers themselves, chaining adds no
                // capability. `specs` itself keeps the merge because the
                // native loop needs it; the filter is the socket's own.
                .filter(|spec| !spec.name.starts_with("mcp:"))
                .map(|spec| {
                    json!({
                        "name": spec.name,
                        "description": spec.description,
                        "inputSchema": spec.parameters,
                    })
                })
                .collect();
            json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": { "tools": tools },
            })
        }
        "tools/call" => tools_call_frame(id, params, shares, conn_token).await,
        _ => error_frame(id, METHOD_NOT_FOUND, format!("unknown method {method:?}")),
    }
}

// Inbound JSON only, including the newline. Outbound screenshots are unaffected.
const MAX_REQUEST_BYTES: usize = 1024 * 1024;

/// One connection's serve loop: optional preamble, then one JSON
/// object per line. Messages with a `method` but no `id` are
/// notifications — ignored by spec; method-less messages are
/// responses or noise a server never answers. Malformed JSON earns a
/// parse error and the connection stays up; EOF or a dead write half
/// ends the task. The captured session token keys every ungranted
/// `tools/call` on this connection into the sessions map — one shim
/// serves one cli run, so the token can't change mid-connection.
async fn handle_connection<S>(stream: S, shares: GateShares)
where
    S: AsyncRead + AsyncWrite + Unpin + Send,
{
    let (read, mut write) = tokio::io::split(stream);
    let mut reader = BufReader::new(read);
    let mut line = String::new();
    let mut first = true;
    // The preamble's routing token — `None` for a tokenless shim (a
    // devin persistent registration, or a shim launched outside Marvis):
    // ungranted calls then take the spec's fallback routing instead.
    let mut session_token: Option<String> = None;
    loop {
        line.clear();
        // Stop even if the peer never sends a newline. Close on overflow so
        // a trailing fragment cannot be interpreted as a separate request.
        let mut frame = (&mut reader).take((MAX_REQUEST_BYTES + 1) as u64);
        match frame.read_line(&mut line).await {
            Ok(0) => break,
            Ok(n) if n > MAX_REQUEST_BYTES => {
                log::debug!("mcpserver: request exceeds byte limit");
                break;
            }
            Ok(_) => {
                let trimmed = line.trim();
                if trimmed.is_empty() {
                    continue;
                }
                if first {
                    first = false;
                    if let Ok(msg) = serde_json::from_str::<Value>(trimmed) {
                        if let FirstLine::Preamble(token) = classify_first_line(&msg) {
                            session_token = token;
                            continue;
                        }
                    }
                    // Not a preamble — protocol traffic from byte zero;
                    // fall through and dispatch this same line.
                }
                let msg = match serde_json::from_str::<Value>(trimmed) {
                    Ok(msg) => msg,
                    Err(_) => {
                        let frame =
                            error_frame(&Value::Null, PARSE_ERROR, "parse error".to_string());
                        if write_frame(&mut write, &frame).await.is_err() {
                            break;
                        }
                        continue;
                    }
                };
                let Some(method) = msg.get("method").and_then(Value::as_str) else {
                    log::debug!("mcpserver: dropping method-less message ({trimmed:.80})");
                    continue;
                };
                let Some(id) = msg.get("id") else {
                    // A notification — `notifications/initialized` is
                    // the handshake's only one. No response, by spec.
                    continue;
                };
                let frame = dispatch_frame(
                    method,
                    id,
                    msg.get("params"),
                    &shares,
                    session_token.as_deref(),
                )
                .await;
                if write_frame(&mut write, &frame).await.is_err() {
                    break; // the peer hung up mid-conversation
                }
            }
            Err(e) => {
                log::debug!("mcpserver: read failed: {e}");
                break;
            }
        }
    }
}

/// Secure the directory before creating any socket or startup lock.
fn prepare_socket_dir(parent: &Path) -> io::Result<()> {
    use std::fs::{self, DirBuilder};
    use std::os::unix::fs::{DirBuilderExt, PermissionsExt};

    DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(parent)?;
    let metadata = fs::symlink_metadata(parent)?;
    if !metadata.is_dir() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "socket parent is not a directory",
        ));
    }
    if metadata.permissions().mode() & 0o7777 != 0o700 {
        fs::set_permissions(parent, fs::Permissions::from_mode(0o700))?;
    }
    let metadata = fs::symlink_metadata(parent)?;
    if !metadata.is_dir() || metadata.permissions().mode() & 0o7777 != 0o700 {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "socket directory mode is not 0700",
        ));
    }
    Ok(())
}

async fn bind_socket(path: &Path) -> io::Result<(std::fs::File, tokio::net::UnixListener)> {
    use std::fs::{self, OpenOptions};
    use std::os::unix::fs::{FileTypeExt, OpenOptionsExt};
    use tokio::net::{UnixListener, UnixStream};

    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidInput,
                "socket path needs a parent directory",
            )
        })?;
    prepare_socket_dir(parent)?;

    // Acquire before the first bind and hold for the listener's lifetime:
    // on macOS a full accept queue can also refuse a connection. Never
    // unlink the lock file, so every contender locks the same inode.
    let lock = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .open(parent.join(".mcp-socket.lock"))?;
    lock.try_lock()?;

    let listener = match UnixListener::bind(path) {
        Err(e) if e.kind() == io::ErrorKind::AddrInUse => {
            if !fs::symlink_metadata(path)?.file_type().is_socket() {
                return Err(e);
            }
            // Check for a live listener that predates the startup lock.
            match UnixStream::connect(path).await {
                Ok(_) => Err(e),
                Err(probe) if probe.kind() == io::ErrorKind::ConnectionRefused => {
                    fs::remove_file(path)?;
                    UnixListener::bind(path)
                }
                Err(probe) => Err(probe),
            }
        }
        result => result,
    }?;
    Ok((lock, listener))
}

/// Bind the socket, then accept with one task per connection. Startup failures
/// disable the bridge for this session without affecting the native loop.
pub(crate) async fn serve(path: PathBuf, shares: GateShares) {
    let (_lock, listener) = match bind_socket(&path).await {
        Ok(bound) => bound,
        Err(e) => {
            log::warn!(
                "mcpserver: start {} failed: {e} — the MCP bridge is disabled this session",
                path.display()
            );
            return;
        }
    };
    loop {
        match listener.accept().await {
            Ok((stream, _addr)) => {
                tokio::spawn(handle_connection(stream, shares.clone()));
            }
            Err(e) => {
                // Accept errors are per-connection (fd exhaustion and
                // the like) — the listener itself stays up.
                log::debug!("mcpserver: accept failed: {e}");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::time::Duration;
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

    fn test_registry() -> Arc<ToolRegistry> {
        Arc::new(ToolRegistry::new(Arc::new(
            crate::tools::mcp::McpService::new(),
        )))
    }

    /// The shared locked config the handlers read per request —
    /// `configure` seeds `[tools]` state before the value is locked
    /// and shared with the connection task.
    fn test_config(configure: Arc<dyn Fn(&mut Config) + Send + Sync>) -> Arc<Mutex<Config>> {
        let mut cfg = Config::default();
        configure(&mut cfg);
        Arc::new(Mutex::new(cfg))
    }

    /// The shares bundle every connection test builds — a fresh registry,
    /// empty sessions/pending maps, and the seeded `[tools]` config.
    /// Routing tests build theirs by hand to pre-seed the sessions map.
    fn test_shares(configure: Arc<dyn Fn(&mut Config) + Send + Sync>) -> GateShares {
        GateShares {
            registry: test_registry(),
            config: test_config(configure),
            ctx: test_ctx(),
            sessions: crate::new_mcp_sessions(),
            pending: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    /// In-memory duplex pipe stand-in for the socket — the server's
    /// connection handler is transport-agnostic over AsyncRead+AsyncWrite.
    async fn serve_pair() -> (tokio::io::DuplexStream, tokio::task::JoinHandle<()>) {
        let (client, server) = tokio::io::duplex(64 * 1024);
        let handle = tokio::spawn(handle_connection(
            server,
            test_shares(std::sync::Arc::new(|_| {})),
        ));
        (client, handle)
    }

    /// The fixture frame the stubbed `shot` seam returns — no display,
    /// no permission, no OS call. Mirrors ask/tests.rs's `test_frame`.
    fn test_frame() -> crate::capture::Frame {
        crate::capture::Frame {
            jpeg: vec![1, 2, 3],
            width: 8,
            height: 8,
            ts: 0,
            hash: 0,
        }
    }

    /// `ToolContext` exactly as the tests need it: no `AppHandle` (it
    /// has no test constructor — notify errors honestly on `None`) and
    /// the shot seam stubbed to the fixture frame. `screen_capture` is
    /// the one fully deterministic built-in through this seam — the
    /// same reasoning ask/tests.rs documents for its granted-path test.
    fn test_ctx() -> crate::tools::ToolContext {
        crate::tools::ToolContext {
            app: None,
            shot: || Ok(Some(test_frame())),
        }
    }

    /// `serve_pair` with a configured `[tools]` state — the tools/call
    /// tests seed grants/disables before the connection spawns.
    async fn serve_pair_configured(
        configure: Arc<dyn Fn(&mut Config) + Send + Sync>,
    ) -> (tokio::io::DuplexStream, tokio::task::JoinHandle<()>) {
        let (client, server) = tokio::io::duplex(64 * 1024);
        let handle = tokio::spawn(handle_connection(server, test_shares(configure)));
        (client, handle)
    }

    /// One tools/call round-trip. `params` is whatever the test needs —
    /// validation tests deliberately malformed ones.
    async fn call_tool(
        client: &mut tokio::io::DuplexStream,
        id: i64,
        params: serde_json::Value,
    ) -> serde_json::Value {
        rpc(
            client,
            serde_json::json!({"jsonrpc":"2.0","id":id,"method":"tools/call","params":params}),
        )
        .await
    }

    async fn rpc(
        client: &mut tokio::io::DuplexStream,
        frame: serde_json::Value,
    ) -> serde_json::Value {
        write_rpc(client, frame).await;
        read_frame(client).await
    }

    /// Write one frame without waiting for the answer — the routed-card
    /// tests must interleave test-side work (answer the approval) before
    /// the response can arrive, so write/read split apart.
    async fn write_rpc(client: &mut tokio::io::DuplexStream, frame: serde_json::Value) {
        let mut bytes = serde_json::to_vec(&frame).unwrap();
        bytes.push(b'\n');
        client.write_all(&bytes).await.unwrap();
    }

    /// One response frame off the connection.
    async fn read_frame(client: &mut tokio::io::DuplexStream) -> serde_json::Value {
        let mut line = String::new();
        BufReader::new(client).read_line(&mut line).await.unwrap();
        serde_json::from_str(&line).unwrap()
    }

    // ---- session routing (the approval-card path) ----

    type Events = Arc<Mutex<Vec<(String, serde_json::Value)>>>;

    /// Everything a routing test drives: the connection's shares plus
    /// the pieces the test pokes at — the sessions map registrations
    /// go into, the pending map cards resolve through, and per-ask
    /// event captures the cards land in.
    struct RoutingFixture {
        shares: GateShares,
        sessions: crate::McpSessions,
        pending: Arc<Mutex<HashMap<String, PendingApproval>>>,
    }

    /// Shares wired like production minus the AppHandle (no test ctor):
    /// empty sessions/pending the test seeds per scenario.
    fn routing_fixture() -> RoutingFixture {
        let sessions = crate::new_mcp_sessions();
        let pending = Arc::new(Mutex::new(HashMap::new()));
        RoutingFixture {
            shares: GateShares {
                registry: test_registry(),
                config: test_config(std::sync::Arc::new(|_| {})),
                ctx: test_ctx(),
                sessions: Arc::clone(&sessions),
                pending: Arc::clone(&pending),
            },
            sessions,
            pending,
        }
    }

    /// Register one ask's approval context exactly as the pipeline's
    /// guard does, with the emit captured into a fresh event vec —
    /// returns the guard (the test holds it for the run's lifetime),
    /// the token, and the capture.
    fn register_ask(
        sessions: &crate::McpSessions,
        run: u64,
    ) -> (crate::McpSessionGuard, String, Events) {
        let events: Events = Arc::new(Mutex::new(Vec::new()));
        let token = crate::mint_mcp_session_token();
        let capture = Arc::clone(&events);
        let emit: crate::SharedEmit = Arc::new(move |name, payload| {
            capture.lock().push((name.to_string(), payload));
        });
        let guard = crate::McpSessionGuard::register(
            sessions,
            token.clone(),
            crate::McpAskContext {
                session_id: Some(1),
                run,
                emit,
                cancel: tokio_util::sync::CancellationToken::new(),
            },
        );
        (guard, token, events)
    }

    /// Wait for the routed `ask:tool` card to land in the capture —
    /// the server resolves approvals on its own task, so the test
    /// polls with a bounded timeout rather than racing the emit.
    async fn await_card(events: &Events) -> serde_json::Value {
        tokio::time::timeout(Duration::from_secs(2), async {
            loop {
                {
                    let captured = events.lock();
                    if let Some((_, payload)) = captured.iter().find(|(name, _)| name == "ask:tool")
                    {
                        return payload.clone();
                    }
                }
                tokio::task::yield_now().await;
            }
        })
        .await
        .expect("the approval card never emitted")
    }

    /// The card's answer, exactly as `ask_tool_respond` resolves it:
    /// remove the pending entry keyed `run:call_id` and send the
    /// decision down its oneshot.
    fn answer_card(
        pending: &Arc<Mutex<HashMap<String, PendingApproval>>>,
        run: u64,
        call_id: &str,
        decision: crate::ask::tools::ToolDecision,
    ) {
        let key = crate::ask::tools::pending_key(run, call_id);
        let entry = pending
            .lock()
            .remove(&key)
            .unwrap_or_else(|| panic!("no pending approval under {key}"));
        entry
            .tx
            .send(decision)
            .expect("the gate's receiver is live");
    }

    /// Connect the fixture's connection task and optionally hand it the
    /// shim's session preamble, then write an ungranted `screen_capture`
    /// call — the shared setup every routing scenario starts from.
    async fn connect_and_call(
        fixture: &RoutingFixture,
        preamble_token: Option<&str>,
    ) -> tokio::io::DuplexStream {
        let (mut client, server) = tokio::io::duplex(64 * 1024);
        // Dropping the join handle detaches — the connection task runs
        // for the test's duration like every other serve_pair here.
        let _handle = tokio::spawn(handle_connection(server, fixture.shares.clone()));
        if let Some(token) = preamble_token {
            client
                .write_all(format!("{{\"marvis_session\":\"{token}\"}}\n").as_bytes())
                .await
                .unwrap();
        }
        write_rpc(
            &mut client,
            json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"screen_capture"}}),
        )
        .await;
        client
    }

    #[tokio::test]
    async fn initialize_handshake_advertises_tools_capability() {
        let (mut client, _h) = serve_pair().await;
        let r = rpc(&mut client, serde_json::json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-03-26","capabilities":{},"clientInfo":{"name":"t","version":"0"}}})).await;
        assert_eq!(r["id"], 1);
        assert!(r["result"]["capabilities"]["tools"].is_object());
        assert!(r["result"]["serverInfo"]["name"]
            .as_str()
            .unwrap()
            .contains("marvis"));
    }

    #[tokio::test]
    async fn tools_list_mirrors_the_registry_shape() {
        let (mut client, _h) = serve_pair().await;
        let r = rpc(
            &mut client,
            serde_json::json!({"jsonrpc":"2.0","id":2,"method":"tools/list"}),
        )
        .await;
        let tools = r["result"]["tools"].as_array().unwrap();
        assert!(tools.iter().any(|t| t["name"] == "screen_capture"));
        let sc = tools
            .iter()
            .find(|t| t["name"] == "screen_capture")
            .unwrap();
        assert!(sc["description"].is_string());
        assert!(sc["inputSchema"].is_object());
    }

    #[tokio::test]
    async fn tools_list_re_reads_disabled_per_request() {
        // ONE connection, two lists, the toggle landing BETWEEN them —
        // the catalog switch governs the socket identically, and a
        // snapshot-at-connect implementation fails the second half.
        let (mut client, server) = tokio::io::duplex(64 * 1024);
        let shares = test_shares(std::sync::Arc::new(|_| {}));
        let shared = Arc::clone(&shares.config);
        let _h = tokio::spawn(handle_connection(server, shares));
        let first = rpc(
            &mut client,
            serde_json::json!({"jsonrpc":"2.0","id":1,"method":"tools/list"}),
        )
        .await;
        let tools = first["result"]["tools"].as_array().unwrap();
        assert!(tools.iter().any(|t| t["name"] == "screen_capture"));
        assert_eq!(tools.len(), 8);

        // The Settings toggle lands mid-connection — the next list on
        // this same connection must already reflect it. Ordering is
        // deterministic: the mutation happens-before the second request
        // is written, and the connection answers in order of receipt.
        shared.lock().tools.disabled.push("screen_capture".into());

        let second = rpc(
            &mut client,
            serde_json::json!({"jsonrpc":"2.0","id":2,"method":"tools/list"}),
        )
        .await;
        let tools = second["result"]["tools"].as_array().unwrap();
        assert!(!tools.iter().any(|t| t["name"] == "screen_capture"));
        assert!(tools.iter().any(|t| t["name"] == "clipboard_read"));
        assert_eq!(tools.len(), 7);
    }

    /// `python3` on PATH? Same probe as the mcp.rs lifecycle tests —
    /// seeding a real downstream cache requires the fixture spawn, and
    /// integration coverage degrades rather than fails.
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

    /// The mcp.rs fixture row — a real spawn is the only way a downstream
    /// tool cache enters the service (`McpService`'s slots are private).
    fn fake_row(name: &str) -> crate::config::McpServerPref {
        crate::config::McpServerPref {
            name: name.into(),
            command: "python3".into(),
            args: vec![format!(
                "{}/tests/fixtures/fake_mcp_server.py",
                env!("CARGO_MANIFEST_DIR")
            )],
            env: std::collections::BTreeMap::new(),
            disabled: false,
        }
    }

    #[tokio::test]
    async fn tools_list_never_re_exposes_downstream_mcp_tools() {
        if !python3_available() {
            eprintln!("python3 missing — skipping");
            return;
        }
        // A live downstream server cached in the service — the registry
        // merge the native loop relies on DOES carry its `mcp:` names…
        let svc = Arc::new(crate::tools::mcp::McpService::new());
        svc.ensure_all(&[fake_row("fake")], None).await;
        let registry = Arc::new(ToolRegistry::new(svc));
        assert!(
            registry
                .specs(&[])
                .iter()
                .any(|s| s.name.starts_with("mcp:")),
            "the seed must carry downstream tools or this test is vacuous"
        );
        // …but the socket's tools/list filters them out — the spec's
        // non-goal: chaining adds no capability, CLIs configure those
        // servers themselves.
        let (mut client, server) = tokio::io::duplex(64 * 1024);
        let shares = GateShares {
            registry,
            config: test_config(std::sync::Arc::new(|_| {})),
            ctx: test_ctx(),
            sessions: crate::new_mcp_sessions(),
            pending: Arc::new(Mutex::new(HashMap::new())),
        };
        let _h = tokio::spawn(handle_connection(server, shares));
        let r = rpc(
            &mut client,
            serde_json::json!({"jsonrpc":"2.0","id":2,"method":"tools/list"}),
        )
        .await;
        let tools = r["result"]["tools"].as_array().unwrap();
        assert!(
            !tools
                .iter()
                .any(|t| t["name"].as_str().unwrap_or("").starts_with("mcp:")),
            "downstream mcp: names leaked into tools/list: {tools:?}"
        );
        // The built-ins still advertise — exactly the catalog, nothing more.
        assert!(tools.iter().any(|t| t["name"] == "screen_capture"));
        assert_eq!(tools.len(), 8);
    }

    #[tokio::test]
    async fn unknown_method_is_a_jsonrpc_error_not_a_drop() {
        let (mut client, _h) = serve_pair().await;
        let r = rpc(
            &mut client,
            serde_json::json!({"jsonrpc":"2.0","id":9,"method":"bogus/nope"}),
        )
        .await;
        assert!(r["error"].is_object());
        assert_eq!(r["error"]["code"], -32601);
    }

    // ---- tools/call ----

    /// A granted tool executes with no approval surface and the output
    /// maps to MCP content: text part first, no error flag. The brief's
    /// skeleton names `clipboard_write` as the granted example — here it
    /// is `screen_capture` instead, deliberately: clipboard_write's
    /// success path really spawns pbcopy/xclip (clobbering the user's
    /// pasteboard on macOS dev machines, failing outright on the
    /// headless ubuntu CI runner), while `screen_capture` through the
    /// stubbed `shot` seam is the one fully deterministic built-in —
    /// the exact reasoning ask/tests.rs documents for its own
    /// granted-path test. The seeded grant, the fast path, and the
    /// content assertions are the skeleton's intent unchanged.
    #[tokio::test]
    async fn tools_call_granted_executes_and_returns_text_content() {
        let (mut client, _h) = serve_pair_configured(std::sync::Arc::new(|cfg| {
            cfg.tools.allowed.push("screen_capture".into());
        }))
        .await;
        // `arguments` absent entirely — the default {} applies.
        let r = call_tool(&mut client, 1, json!({"name": "screen_capture"})).await;
        assert!(
            r["error"].is_null(),
            "a granted call must answer a result, not a transport error: {r}"
        );
        let result = &r["result"];
        assert_ne!(
            result["isError"].as_bool(),
            Some(true),
            "isError must be absent/false on success: {r}"
        );
        let content = result["content"].as_array().unwrap();
        assert_eq!(content[0]["type"], "text");
        assert!(
            content[0]["text"]
                .as_str()
                .unwrap()
                .contains("screenshot captured"),
            "the tool's own output text rides the text part: {content:?}"
        );
    }

    /// The caller's `arguments` object is what the registry executes —
    /// a passthrough regression to `{}` must fail loudly. `open_url` is
    /// the safe probe: its scheme validation runs BEFORE any platform
    /// opener (the builtins tests pin that ordering), so a non-http
    /// sentinel never opens anything yet echoes verbatim in the tool
    /// error. That exact echo is stronger than merely asserting the
    /// "missing required argument" class of error is absent.
    #[tokio::test]
    async fn tools_call_passes_caller_arguments_to_the_executor() {
        let (mut client, _h) = serve_pair_configured(std::sync::Arc::new(|cfg| {
            cfg.tools.allowed.push("open_url".into());
        }))
        .await;
        let r = call_tool(
            &mut client,
            1,
            json!({"name": "open_url", "arguments": {"url": "file:///hello-pin"}}),
        )
        .await;
        assert!(
            r["error"].is_null(),
            "tool validation failure is content, not transport: {r}"
        );
        assert_eq!(r["result"]["isError"], true);
        let text = r["result"]["content"][0]["text"].as_str().unwrap();
        assert_eq!(
            text,
            r#"tool "open_url" failed: open_url: refusing non-http(s) URL "file:///hello-pin""#
        );
    }

    /// No grant, no session routing yet (Task 3 wires the card path) —
    /// the call is rejected as isError CONTENT naming the approval
    /// requirement, never a transport error and never a silent execute.
    #[tokio::test]
    async fn tools_call_ungranted_rejected_with_approval_context_message() {
        let (mut client, _h) = serve_pair_configured(std::sync::Arc::new(|_| {})).await;
        let r = call_tool(&mut client, 1, json!({"name": "screen_capture"})).await;
        assert!(
            r["error"].is_null(),
            "rejection is content, not transport: {r}"
        );
        assert_eq!(r["result"]["isError"], true);
        let text = r["result"]["content"][0]["text"].as_str().unwrap();
        assert!(
            text.contains("needs Marvis approval context"),
            "the rejection names the approval requirement: {text}"
        );
        assert!(
            text.contains("invoke through a Marvis Ask"),
            "the rejection names the supported path: {text}"
        );
        assert!(
            text.contains("screen_capture"),
            "the rejection names the tool: {text}"
        );
    }

    /// Unknown tool: isError:true CONTENT, NOT a jsonrpc error object —
    /// the CLI's model reads tool errors as tool results so it can
    /// choose differently instead of the transport tearing down.
    #[tokio::test]
    async fn tools_call_unknown_tool_is_error_result_not_transport_error() {
        let (mut client, _h) = serve_pair_configured(std::sync::Arc::new(|_| {})).await;
        let r = call_tool(&mut client, 1, json!({"name": "bogus_tool"})).await;
        assert!(
            r["error"].is_null(),
            "an unknown tool is a tool result, not a transport error: {r}"
        );
        assert_eq!(r["result"]["isError"], true);
        let content = r["result"]["content"].as_array().unwrap();
        assert_eq!(content[0]["type"], "text");
        let text = content[0]["text"].as_str().unwrap();
        assert!(
            text.contains("bogus_tool"),
            "the error names the tool: {text}"
        );
    }

    /// Disabled beats allowed — the same precedence as the native gate:
    /// a tool in BOTH lists is still rejected.
    #[tokio::test]
    async fn tools_call_disabled_tool_rejected_even_when_granted() {
        let (mut client, _h) = serve_pair_configured(std::sync::Arc::new(|cfg| {
            cfg.tools.allowed.push("screen_capture".into());
            cfg.tools.disabled.push("screen_capture".into());
        }))
        .await;
        let r = call_tool(&mut client, 1, json!({"name": "screen_capture"})).await;
        assert!(
            r["error"].is_null(),
            "rejection is content, not transport: {r}"
        );
        assert_eq!(r["result"]["isError"], true);
        let text = r["result"]["content"][0]["text"].as_str().unwrap();
        assert!(text.contains("disabled"), "the rejection says why: {text}");
    }

    /// ONE connection, two calls, the grant landing BETWEEN them — the
    /// gate re-reads `[tools]` per call, so a snapshot-at-connect
    /// implementation fails the second half. Mirrors the tools/list
    /// re-read pin; same ordering argument (the mutation happens-before
    /// the second request is written, answers arrive in order).
    #[tokio::test]
    async fn tools_call_re_reads_grants_per_call() {
        let (mut client, server) = tokio::io::duplex(64 * 1024);
        let shares = test_shares(std::sync::Arc::new(|_| {}));
        let shared = Arc::clone(&shares.config);
        let _h = tokio::spawn(handle_connection(server, shares));
        let first = call_tool(&mut client, 1, json!({"name": "screen_capture"})).await;
        assert_eq!(
            first["result"]["isError"], true,
            "ungranted at first: {first}"
        );

        shared.lock().tools.allowed.push("screen_capture".into());

        let second = call_tool(&mut client, 2, json!({"name": "screen_capture"})).await;
        assert_ne!(
            second["result"]["isError"].as_bool(),
            Some(true),
            "the mid-connection grant applies to the very next call: {second}"
        );
    }

    /// The image part shape: `screen_capture`'s jpeg rides a second
    /// content part as base64 with the jpeg mime type — the CLI's model
    /// can actually see the capture. vec![1,2,3] encodes to "AQID" in
    /// standard base64.
    #[tokio::test]
    async fn screen_capture_result_maps_jpeg_to_image_content() {
        let (mut client, _h) = serve_pair_configured(std::sync::Arc::new(|cfg| {
            cfg.tools.allowed.push("screen_capture".into());
        }))
        .await;
        let r = call_tool(&mut client, 1, json!({"name": "screen_capture"})).await;
        assert_ne!(r["result"]["isError"].as_bool(), Some(true), "{r}");
        let content = r["result"]["content"].as_array().unwrap();
        assert_eq!(content.len(), 2, "text part + image part: {content:?}");
        assert_eq!(content[0]["type"], "text");
        assert_eq!(content[1]["type"], "image");
        assert_eq!(content[1]["data"], "AQID");
        assert_eq!(content[1]["mimeType"], "image/jpeg");
    }

    /// Protocol-level validation failures are JSON-RPC -32602 error
    /// objects — unlike tool-level failures they mean the CLI spoke
    /// wrong, so there is nothing for the model to read.
    #[tokio::test]
    async fn tools_call_invalid_params_are_jsonrpc_errors() {
        let (mut client, _h) = serve_pair_configured(std::sync::Arc::new(|cfg| {
            cfg.tools.allowed.push("screen_capture".into());
        }))
        .await;
        for params in [
            json!({}),                                              // name missing
            json!({"name": 42}),                                    // name not a string
            json!({"name": null}),                                  // name null
            json!({"name": "screen_capture", "arguments": "nope"}), // arguments not an object
            json!({"name": "screen_capture", "arguments": [1, 2]}),
        ] {
            let r = call_tool(&mut client, 1, params.clone()).await;
            assert!(
                r["error"].is_object(),
                "params {params} must be a transport error, not a tool result: {r}"
            );
            assert_eq!(r["error"]["code"], -32602, "params {params}: {r}");
        }
        // No `params` key at all — same -32602, the `name` is unreachable.
        let r = rpc(
            &mut client,
            serde_json::json!({"jsonrpc":"2.0","id":2,"method":"tools/call"}),
        )
        .await;
        assert_eq!(r["error"]["code"], -32602, "{r}");
    }

    /// `arguments` present-but-null reads as absent — JSON-RPC's null≈
    /// absent leniency; the call executes with the {} default.
    #[tokio::test]
    async fn tools_call_null_arguments_default_to_empty_object() {
        let (mut client, _h) = serve_pair_configured(std::sync::Arc::new(|cfg| {
            cfg.tools.allowed.push("screen_capture".into());
        }))
        .await;
        let r = call_tool(
            &mut client,
            1,
            json!({"name": "screen_capture", "arguments": null}),
        )
        .await;
        assert!(r["error"].is_null(), "{r}");
        assert_ne!(r["result"]["isError"].as_bool(), Some(true), "{r}");
    }

    /// A failure INSIDE execute — here clipboard_write's own validation
    /// rejecting a missing "text" before any OS call runs (so no
    /// pasteboard is touched) — surfaces as isError:true content with
    /// the tool's message, single text part.
    #[tokio::test]
    async fn tools_call_tool_failure_is_error_content_not_transport() {
        let (mut client, _h) = serve_pair_configured(std::sync::Arc::new(|cfg| {
            cfg.tools.allowed.push("clipboard_write".into());
        }))
        .await;
        let r = call_tool(
            &mut client,
            1,
            json!({"name": "clipboard_write", "arguments": {}}),
        )
        .await;
        assert!(
            r["error"].is_null(),
            "tool failure is content, not transport: {r}"
        );
        assert_eq!(r["result"]["isError"], true);
        let content = r["result"]["content"].as_array().unwrap();
        assert_eq!(
            content.len(),
            1,
            "an error carries one text part: {content:?}"
        );
        assert_eq!(content[0]["type"], "text");
        assert!(
            content[0]["text"].as_str().unwrap().contains("text"),
            "the tool's own error message rides the part: {content:?}"
        );
    }

    /// The socket's non-goal holds for execution too, not just
    /// advertising: downstream `mcp:` tools are never callable through
    /// this server — even when one is live in the service AND granted
    /// in config. Chaining adds no capability; CLIs configure those
    /// servers themselves.
    #[tokio::test]
    async fn tools_call_never_executes_downstream_mcp_tools() {
        if !python3_available() {
            eprintln!("python3 missing — skipping");
            return;
        }
        let svc = Arc::new(crate::tools::mcp::McpService::new());
        svc.ensure_all(&[fake_row("fake")], None).await;
        let registry = Arc::new(ToolRegistry::new(svc));
        assert!(
            registry.is_known("mcp:fake:echo"),
            "the seed must carry the downstream tool or this test is vacuous"
        );
        let (mut client, server) = tokio::io::duplex(64 * 1024);
        let shares = GateShares {
            registry,
            config: test_config(std::sync::Arc::new(|cfg| {
                cfg.tools.allowed.push("mcp:fake:echo".into());
            })),
            ctx: test_ctx(),
            sessions: crate::new_mcp_sessions(),
            pending: Arc::new(Mutex::new(HashMap::new())),
        };
        let _h = tokio::spawn(handle_connection(server, shares));
        let r = call_tool(
            &mut client,
            1,
            json!({"name": "mcp:fake:echo", "arguments": {"text": "hi"}}),
        )
        .await;
        assert!(r["error"].is_null(), "{r}");
        assert_eq!(
            r["result"]["isError"], true,
            "a granted downstream mcp: tool must still not execute through the socket: {r}"
        );
    }

    // ---- session routing: the approval card path ----

    #[tokio::test]
    async fn disabling_a_tool_during_approval_blocks_execution_and_grants() {
        use crate::ask::tools::ToolDecision;

        for decision in [ToolDecision::AllowOnce, ToolDecision::Always] {
            let fixture = routing_fixture();
            let (_guard, token, events) = register_ask(&fixture.sessions, 42);
            let mut client = connect_and_call(&fixture, Some(&token)).await;

            let card = await_card(&events).await;
            let call_id = card["call_id"].as_str().unwrap();
            fixture
                .shares
                .config
                .lock()
                .tools
                .disabled
                .push("screen_capture".into());
            answer_card(&fixture.pending, 42, call_id, decision);

            let result = read_frame(&mut client).await;
            assert_eq!(result["result"]["isError"], true, "{result}");
            assert!(result["result"]["content"][0]["text"]
                .as_str()
                .unwrap()
                .contains("disabled"));
            assert!(fixture.shares.config.lock().tools.allowed.is_empty());
        }
    }

    /// The core routing proof: an ungranted call on a connection whose
    /// preamble token keys a live registration emits the SAME `ask:tool`
    /// card the native loop emits — into that ask's captured emit — and
    /// pends instead of answering. `AllowOnce` then executes through the
    /// shared gate: success content, no error flag, and the pending map
    /// drained exactly like a native card's resolution.
    #[tokio::test]
    async fn routed_card_emits_into_the_registering_ask_and_allow_once_executes() {
        let fixture = routing_fixture();
        let (_guard, token, events) = register_ask(&fixture.sessions, 42);
        let mut client = connect_and_call(&fixture, Some(&token)).await;

        let card = await_card(&events).await;
        assert_eq!(card["tool"], "screen_capture");
        let call_id = card["call_id"]
            .as_str()
            .expect("the card carries its call id");
        assert!(
            call_id.starts_with("mcp-"),
            "cli-origin call ids are server-minted, never the model's: {call_id}"
        );
        assert!(
            card["summary"].is_string(),
            "the arg preview rides the card: {card}"
        );
        // The call is still pending — no response frame may arrive before
        // the user decides. (A short timeout read hears nothing.)
        let mut line = String::new();
        let premature = tokio::time::timeout(
            Duration::from_millis(150),
            BufReader::new(&mut client).read_line(&mut line),
        )
        .await;
        assert!(
            premature.is_err(),
            "the call answered before the decision: {line:?}"
        );

        answer_card(
            &fixture.pending,
            42,
            call_id,
            crate::ask::tools::ToolDecision::AllowOnce,
        );
        let r = read_frame(&mut client).await;
        assert!(
            r["error"].is_null(),
            "tool resolution is content, not transport: {r}"
        );
        assert_ne!(
            r["result"]["isError"].as_bool(),
            Some(true),
            "an allowed call executes: {r}"
        );
        let text = r["result"]["content"][0]["text"].as_str().unwrap();
        assert!(
            text.contains("screenshot captured"),
            "the execution's own output rides the answer: {text}"
        );
        assert!(
            fixture.pending.lock().is_empty(),
            "the decision drained the pending entry exactly like the native loop"
        );
    }

    /// The deny path: the user's `Deny` reads back as isError CONTENT
    /// naming the decline — the cli's model can choose differently
    /// instead of hanging, and the transport never errors.
    #[tokio::test]
    async fn always_persists_and_revocation_applies_on_the_same_connection() {
        // Always uses the production config path. Isolate HOME in a child
        // process so no other test can observe it or touch real grants.
        const MARKER: &str = "MARVIS_GRANT_TEST_HOME";
        let Some(home) = std::env::var_os(MARKER) else {
            let home = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
            std::fs::create_dir(&home).unwrap();
            let status = std::process::Command::new(std::env::current_exe().unwrap())
                .arg("always_persists_and_revocation_applies_on_the_same_connection")
                .env("HOME", &home)
                .env(MARKER, &home)
                .status()
                .unwrap();
            std::fs::remove_dir_all(home).unwrap();
            assert!(status.success());
            return;
        };
        let path = crate::paths::config_file();
        assert!(path.starts_with(Path::new(&home)));
        let fixture = routing_fixture();
        let (guard, token, events) = register_ask(&fixture.sessions, 42);
        let mut client = connect_and_call(&fixture, Some(&token)).await;
        let card = await_card(&events).await;
        answer_card(
            &fixture.pending,
            42,
            card["call_id"].as_str().unwrap(),
            crate::ask::tools::ToolDecision::Always,
        );
        assert_eq!(
            read_frame(&mut client).await["result"]["content"][1]["type"],
            "image"
        );
        drop(guard);
        let mut saved = Config::load_from(&path).unwrap();
        assert_eq!(saved.tools.allowed, ["screen_capture"]);
        *fixture.shares.config.lock() = saved.clone();
        let args = json!({"name":"screen_capture"});
        let allowed = call_tool(&mut client, 2, args.clone()).await;
        assert_eq!(allowed["result"]["content"][1]["type"], "image");
        saved.tools.allowed.clear();
        saved.save_to(&path).unwrap();
        *fixture.shares.config.lock() = Config::load_from(&path).unwrap();
        let denied = call_tool(&mut client, 3, args).await;
        assert_eq!(denied["result"]["isError"], true);
    }

    #[tokio::test]
    async fn routed_card_deny_returns_iserror_content() {
        let fixture = routing_fixture();
        let (_guard, token, events) = register_ask(&fixture.sessions, 7);
        let mut client = connect_and_call(&fixture, Some(&token)).await;

        let card = await_card(&events).await;
        let call_id = card["call_id"].as_str().unwrap().to_string();
        answer_card(
            &fixture.pending,
            7,
            &call_id,
            crate::ask::tools::ToolDecision::Deny,
        );
        let r = read_frame(&mut client).await;
        assert!(
            r["error"].is_null(),
            "denial is content, not transport: {r}"
        );
        assert_eq!(
            r["result"]["isError"], true,
            "denial is an error result: {r}"
        );
        let text = r["result"]["content"][0]["text"].as_str().unwrap();
        assert!(
            text.contains("declined"),
            "the denial names what happened so the model can choose differently: {text}"
        );
        assert!(
            text.contains("screen_capture"),
            "the denial names the tool: {text}"
        );
    }

    /// Token-keyed routing among SEVERAL live entries: the card lands
    /// in the keyed ask's capture and nowhere else — concurrent asks
    /// must not cross.
    #[tokio::test]
    async fn token_keys_the_right_ask_among_several() {
        let fixture = routing_fixture();
        let (_guard_a, _token_a, events_a) = register_ask(&fixture.sessions, 1);
        let (_guard_b, token_b, events_b) = register_ask(&fixture.sessions, 2);
        let mut client = connect_and_call(&fixture, Some(&token_b)).await;

        let card = await_card(&events_b).await;
        assert_eq!(card["tool"], "screen_capture");
        assert!(
            !events_a.lock().iter().any(|(name, _)| name == "ask:tool"),
            "the unkeyed ask must never see the card"
        );
        // Drain cleanly so the connection task can't outlive the test.
        let call_id = card["call_id"].as_str().unwrap().to_string();
        answer_card(
            &fixture.pending,
            2,
            &call_id,
            crate::ask::tools::ToolDecision::Deny,
        );
        let _ = read_frame(&mut client).await;
    }

    /// The spec's fallback: a tokenless connection (devin's static
    /// registration, a shim launched outside Marvis) with EXACTLY ONE
    /// ask live routes there — the call had to come from the only
    /// in-flight cli ask.
    #[tokio::test]
    async fn tokenless_connection_falls_back_to_the_single_live_entry() {
        let fixture = routing_fixture();
        let (_guard, _token, events) = register_ask(&fixture.sessions, 5);
        let mut client = connect_and_call(&fixture, None).await;

        let card = await_card(&events).await;
        assert_eq!(card["tool"], "screen_capture");
        let call_id = card["call_id"].as_str().unwrap().to_string();
        answer_card(
            &fixture.pending,
            5,
            &call_id,
            crate::ask::tools::ToolDecision::Deny,
        );
        let r = read_frame(&mut client).await;
        assert_eq!(
            r["result"]["isError"], true,
            "the deny round-trip completes: {r}"
        );
    }

    /// An UNKNOWN token degrades to the same fallback as a missing one
    /// (spec: "unknown/missing token") — a stale or foreign shim token
    /// must not strand the call when exactly one ask could approve it.
    #[tokio::test]
    async fn unknown_token_falls_back_to_the_single_live_entry() {
        let fixture = routing_fixture();
        let (_guard, _token, events) = register_ask(&fixture.sessions, 6);
        let mut client = connect_and_call(&fixture, Some("mcp-not-a-live-token")).await;

        let card = await_card(&events).await;
        assert_eq!(card["tool"], "screen_capture");
        let call_id = card["call_id"].as_str().unwrap().to_string();
        answer_card(
            &fixture.pending,
            6,
            &call_id,
            crate::ask::tools::ToolDecision::Deny,
        );
        let _ = read_frame(&mut client).await;
    }

    /// Several live asks and nothing to key on: front-most is
    /// unknowable — the call is rejected naming the ambiguity, and NO
    /// ask sees a card. Nothing executes silently.
    #[tokio::test]
    async fn multiple_live_entries_reject_naming_the_ambiguity() {
        let fixture = routing_fixture();
        let (_guard_a, _token_a, events_a) = register_ask(&fixture.sessions, 1);
        let (_guard_b, _token_b, events_b) = register_ask(&fixture.sessions, 2);
        let mut client = connect_and_call(&fixture, None).await;

        let r = read_frame(&mut client).await;
        assert!(
            r["error"].is_null(),
            "rejection is content, not transport: {r}"
        );
        assert_eq!(r["result"]["isError"], true, "{r}");
        let text = r["result"]["content"][0]["text"].as_str().unwrap();
        assert!(
            text.contains("can't be routed") || text.contains("unambiguously"),
            "the rejection names the ambiguity: {text}"
        );
        assert!(
            !events_a.lock().iter().any(|(name, _)| name == "ask:tool")
                && !events_b.lock().iter().any(|(name, _)| name == "ask:tool"),
            "no ask may see a card the user would answer for the wrong one"
        );
    }

    /// A stopped run must not hang a cli waiting on a click that can't
    /// come: the registration's cancel token pre-fired, the gate's
    /// select resolves Deny immediately — isError content, no card wait.
    #[tokio::test]
    async fn cancelled_run_denies_the_routed_call() {
        let fixture = routing_fixture();
        let events: Events = Arc::new(Mutex::new(Vec::new()));
        let cancel = tokio_util::sync::CancellationToken::new();
        cancel.cancel(); // the run is already stopped when the call arrives
        let capture = Arc::clone(&events);
        let token = crate::mint_mcp_session_token();
        let _guard = crate::McpSessionGuard::register(
            &fixture.sessions,
            token.clone(),
            crate::McpAskContext {
                session_id: Some(1),
                run: 9,
                emit: Arc::new(move |name, payload| {
                    capture.lock().push((name.to_string(), payload));
                }),
                cancel,
            },
        );
        let mut client = connect_and_call(&fixture, Some(&token)).await;
        let r = read_frame(&mut client).await;
        assert_eq!(r["result"]["isError"], true, "cancel reads as denial: {r}");
        let text = r["result"]["content"][0]["text"].as_str().unwrap();
        assert!(
            text.contains("declined"),
            "the cancel surfaces as a denial: {text}"
        );
    }

    /// The stranded-approval lifecycle the run-end cancel exists for:
    /// the card is LIVE and the gate genuinely parked on the user's
    /// click when the run ends underneath it — the cli's MCP timeout
    /// fired or it crashed, so nobody is ever answering, yet the run
    /// completed naturally (no user-stop, no gate-exit). Firing the
    /// run's token mid-wait is exactly what kick's drop guard does when
    /// the task's `send_chain` completes; the parked select must then
    /// resolve Deny, answer the connection with isError content, and
    /// drain the pending entry — so `ask_runs` can't resync the stale
    /// card into a remount, where a very-late click would execute in
    /// the dead run's context. The pre-cancelled test above can't pin
    /// this: its token fired before the call even arrived.
    #[tokio::test]
    async fn run_end_mid_wait_denies_and_drains_the_stranded_approval() {
        let fixture = routing_fixture();
        // Registration exactly as the pipeline's guard, except the test
        // keeps its own clone of the run's token — firing it IS the
        // simulated natural run end (the same shared token state the
        // kick task's drop guard cancels).
        let events: Events = Arc::new(Mutex::new(Vec::new()));
        let cancel = tokio_util::sync::CancellationToken::new();
        let capture = Arc::clone(&events);
        let token = crate::mint_mcp_session_token();
        let _guard = crate::McpSessionGuard::register(
            &fixture.sessions,
            token.clone(),
            crate::McpAskContext {
                session_id: Some(1),
                run: 11,
                emit: Arc::new(move |name, payload| {
                    capture.lock().push((name.to_string(), payload));
                }),
                cancel: cancel.clone(),
            },
        );
        let mut client = connect_and_call(&fixture, Some(&token)).await;
        let card = await_card(&events).await;
        let call_id = card["call_id"].as_str().unwrap().to_string();
        // Genuinely parked: the entry is live, nobody has answered —
        // the exact strand shape when the cli stops waiting. (An
        // already-resolved select would have drained the entry BEFORE
        // its answer frame could exist, so presence proves the wait.)
        let key = crate::ask::tools::pending_key(11, &call_id);
        assert!(
            fixture.pending.lock().contains_key(&key),
            "the approval must be mid-wait when the run ends"
        );
        // Run end — the natural-completion case: no user ever clicks.
        cancel.cancel();
        let r = tokio::time::timeout(Duration::from_secs(2), read_frame(&mut client))
            .await
            .expect("the stranded call never resolved — the run-end cancel didn't reach the gate");
        assert!(
            r["error"].is_null(),
            "run-end denial is content, not transport: {r}"
        );
        assert_eq!(
            r["result"]["isError"], true,
            "the stranded call resolves as a denial: {r}"
        );
        let text = r["result"]["content"][0]["text"].as_str().unwrap();
        assert!(
            text.contains("declined"),
            "run end reads back as the decline the model can react to: {text}"
        );
        assert!(
            fixture.pending.lock().is_empty(),
            "the pending entry drained — no stale card resyncs into a remounting chat"
        );
    }

    /// Registration lifecycle through the server: while the guard lives
    /// the call routes; once it drops (the run ended) the SAME call
    /// falls to the zero-entry rejection — the map never outlives the
    /// approval context it routes to.
    #[tokio::test]
    async fn dropped_registration_removes_the_routing() {
        let fixture = routing_fixture();
        let (guard, token, events) = register_ask(&fixture.sessions, 3);
        let mut client = connect_and_call(&fixture, Some(&token)).await;
        let card = await_card(&events).await;
        let call_id = card["call_id"].as_str().unwrap().to_string();
        answer_card(
            &fixture.pending,
            3,
            &call_id,
            crate::ask::tools::ToolDecision::Deny,
        );
        let _ = read_frame(&mut client).await;

        drop(guard);
        assert!(
            fixture.sessions.lock().is_empty(),
            "the guard's drop removed the entry"
        );
        write_rpc(
            &mut client,
            json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"screen_capture"}}),
        )
        .await;
        let r = read_frame(&mut client).await;
        assert_eq!(r["result"]["isError"], true, "{r}");
        let text = r["result"]["content"][0]["text"].as_str().unwrap();
        assert!(
            text.contains("needs Marvis approval context"),
            "a dead run's token falls to the zero-entry rejection: {text}"
        );
    }

    #[tokio::test]
    async fn notifications_get_no_response() {
        let (mut client, _h) = serve_pair().await;
        // notifications/initialized (no id) must not produce a frame —
        // assert via a timeout read.
        client
            .write_all(b"{\"jsonrpc\":\"2.0\",\"method\":\"notifications/initialized\"}\n")
            .await
            .unwrap();
        let mut line = String::new();
        let silent = tokio::time::timeout(
            Duration::from_millis(200),
            BufReader::new(&mut client).read_line(&mut line),
        )
        .await;
        assert!(silent.is_err(), "a notification produced a frame: {line:?}");
        // ping WITH an id answers {} — the connection is still live.
        let r = rpc(
            &mut client,
            serde_json::json!({"jsonrpc":"2.0","id":5,"method":"ping"}),
        )
        .await;
        assert_eq!(r["id"], 5);
        assert_eq!(r["result"], json!({}));
    }

    #[tokio::test]
    async fn session_preamble_is_consumed_before_protocol_traffic() {
        let (mut client, _h) = serve_pair().await;
        client
            .write_all(b"{\"marvis_session\":\"tok-abc\"}\n")
            .await
            .unwrap();
        // The preamble is not JSON-RPC — no frame comes back for it,
        // and the protocol traffic behind it answers normally.
        let mut line = String::new();
        let silent = tokio::time::timeout(
            Duration::from_millis(200),
            BufReader::new(&mut client).read_line(&mut line),
        )
        .await;
        assert!(silent.is_err(), "the preamble produced a frame: {line:?}");
        let r = rpc(&mut client, serde_json::json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-03-26","capabilities":{},"clientInfo":{"name":"t","version":"0"}}})).await;
        assert_eq!(r["id"], 1);
        assert!(r["result"]["serverInfo"]["name"]
            .as_str()
            .unwrap()
            .contains("marvis"));
    }

    #[tokio::test]
    async fn request_limit_resets_per_line_and_stops_unterminated_input() {
        let (mut client, server) = serve_pair().await;
        let mut ping = br#"{"jsonrpc":"2.0","method":"ping","id":1}"#.to_vec();
        ping.resize(MAX_REQUEST_BYTES - 1, b' ');
        ping.push(b'\n');
        for _ in 0..2 {
            client.write_all(&ping).await.unwrap();
            assert_eq!(read_frame(&mut client).await["result"], json!({}));
        }

        client
            .write_all(&vec![b' '; MAX_REQUEST_BYTES + 1])
            .await
            .unwrap();
        tokio::time::timeout(std::time::Duration::from_secs(2), server)
            .await
            .expect("oversized input must close without waiting for EOF")
            .unwrap();
    }

    #[tokio::test]
    async fn malformed_json_is_a_parse_error_and_the_connection_survives() {
        let (mut client, _h) = serve_pair().await;
        client.write_all(b"{not json\n").await.unwrap();
        let mut line = String::new();
        BufReader::new(&mut client)
            .read_line(&mut line)
            .await
            .unwrap();
        let err: serde_json::Value = serde_json::from_str(&line).unwrap();
        assert_eq!(err["error"]["code"], -32700);
        assert!(err["id"].is_null());
        // The connection stays up — a well-formed request still answers.
        let r = rpc(
            &mut client,
            serde_json::json!({"jsonrpc":"2.0","id":7,"method":"ping"}),
        )
        .await;
        assert_eq!(r["id"], 7);
    }

    #[tokio::test]
    async fn initialize_echoes_the_client_protocol_version() {
        let (mut client, _h) = serve_pair().await;
        let r = rpc(&mut client, serde_json::json!({"jsonrpc":"2.0","id":3,"method":"initialize","params":{"protocolVersion":"1999-01-01","capabilities":{},"clientInfo":{"name":"t","version":"0"}}})).await;
        assert_eq!(r["result"]["protocolVersion"], "1999-01-01");
        // No version offered → the server's own default.
        let (mut client2, _h2) = serve_pair().await;
        let r2 = rpc(
            &mut client2,
            serde_json::json!({"jsonrpc":"2.0","id":4,"method":"initialize"}),
        )
        .await;
        assert_eq!(r2["result"]["protocolVersion"], "2025-03-26");
    }

    #[test]
    fn first_line_classification() {
        // The shim's preamble carries the key — even beside request-
        // shaped keys it is never protocol traffic.
        match classify_first_line(&json!({"marvis_session":"tok"})) {
            FirstLine::Preamble(token) => assert_eq!(token.as_deref(), Some("tok")),
            FirstLine::Traffic => panic!("preamble classified as traffic"),
        }
        assert!(matches!(
            classify_first_line(&json!({"marvis_session":"tok","id":1,"method":"ping"})),
            FirstLine::Preamble(_)
        ));
        assert!(matches!(
            classify_first_line(&json!({"jsonrpc":"2.0","id":1,"method":"initialize"})),
            FirstLine::Traffic
        ));
    }

    fn test_temp_dir() -> std::path::PathBuf {
        static N: AtomicU32 = AtomicU32::new(0);
        let dir = std::env::temp_dir().join(format!(
            "marvis-mcpserver-test-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// Connect with a short retry budget — the accept loop binds
    /// asynchronously after `serve` spawns.
    async fn connect_retry(path: &std::path::Path) -> tokio::net::UnixStream {
        for _ in 0..100 {
            match tokio::net::UnixStream::connect(path).await {
                Ok(s) => return s,
                Err(_) => tokio::time::sleep(Duration::from_millis(10)).await,
            }
        }
        panic!("never connected to {}", path.display());
    }

    /// One initialize round-trip over a raw unix stream — proof the
    /// listener accepted and dispatched the connection.
    async fn assert_initialize_roundtrip(stream: tokio::net::UnixStream) {
        let (read, mut write) = tokio::io::split(stream);
        write
            .write_all(b"{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"initialize\",\"params\":{}}\n")
            .await
            .unwrap();
        let mut line = String::new();
        BufReader::new(read).read_line(&mut line).await.unwrap();
        let r: serde_json::Value = serde_json::from_str(&line).unwrap();
        assert_eq!(r["id"], 1);
        assert!(r["result"]["capabilities"]["tools"].is_object());
    }

    #[tokio::test]
    async fn serve_replaces_a_stale_socket_file() {
        let dir = test_temp_dir();
        let sock = dir.join("mcp.sock");
        // A dropped listener leaves a socket inode but refuses connections.
        drop(std::os::unix::net::UnixListener::bind(&sock).unwrap());
        tokio::spawn(serve(
            sock.clone(),
            test_shares(std::sync::Arc::new(|_| {})),
        ));
        let stream = connect_retry(&sock).await;
        assert_initialize_roundtrip(stream).await;
    }

    #[tokio::test]
    async fn startup_preserves_a_live_listener_and_secures_an_existing_parent() {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};

        let dir = test_temp_dir();
        let sock = dir.join("mcp.sock");
        let _live = tokio::net::UnixListener::bind(&sock).unwrap();
        let original_inode = std::fs::symlink_metadata(&sock).unwrap().ino();
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).unwrap();

        assert_eq!(
            bind_socket(&sock).await.unwrap_err().kind(),
            io::ErrorKind::AddrInUse
        );
        assert_eq!(
            std::fs::metadata(&dir).unwrap().permissions().mode() & 0o7777,
            0o700
        );
        assert_eq!(
            std::fs::symlink_metadata(&sock).unwrap().ino(),
            original_inode
        );
        let _client = tokio::net::UnixStream::connect(&sock).await.unwrap();
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[tokio::test]
    async fn startup_does_not_touch_the_socket_while_another_startup_holds_the_lock() {
        let dir = test_temp_dir();
        let sock = dir.join("mcp.sock");
        drop(std::os::unix::net::UnixListener::bind(&sock).unwrap());
        let lock = std::fs::File::create(dir.join(".mcp-socket.lock")).unwrap();
        lock.try_lock().unwrap();

        assert_eq!(
            bind_socket(&sock).await.unwrap_err().kind(),
            io::ErrorKind::WouldBlock
        );
        assert!(sock.exists());
        drop(lock);
        let (_lock, _listener) = bind_socket(&sock).await.unwrap();
        assert_eq!(
            bind_socket(&sock).await.unwrap_err().kind(),
            io::ErrorKind::WouldBlock
        );
        let _client = tokio::net::UnixStream::connect(&sock).await.unwrap();
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[tokio::test]
    async fn serve_creates_the_parent_dir_with_user_only_perms() {
        let dir = test_temp_dir().join("not-yet-created");
        let sock = dir.join("mcp.sock");
        tokio::spawn(serve(
            sock.clone(),
            test_shares(std::sync::Arc::new(|_| {})),
        ));
        let _stream = connect_retry(&sock).await;
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&dir).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o700, "dir mode {mode:o}");
    }
}
