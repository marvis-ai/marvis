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
async fn write_frame(writer: &mut (dyn AsyncWrite + Unpin), frame: &Value) -> Result<(), String> {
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

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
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
}
