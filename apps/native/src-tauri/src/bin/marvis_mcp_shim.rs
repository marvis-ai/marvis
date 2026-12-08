//! marvis-mcp-shim — stdio↔unix-socket byte pipe. CLIs spawn this as
//! their MCP server; the real server is the running Marvis app.
//! `--session <token>` writes one preamble line before piping.
//!
//! The shim never parses frames: NDJSON is line-oriented in both
//! directions, so after the optional preamble it is strictly a byte
//! pipe. Nothing but protocol bytes ever lands on stdout — diagnostics
//! are stderr-only. The socket server (`tools/mcpserver.rs`) is
//! unix-only, so the real implementation is too; other platforms get
//! an honest stub (the binary still compiles everywhere — `tauri
//! build` compiles every bin target for whatever platform it bundles).

#[cfg(unix)]
mod imp {
    use std::path::PathBuf;

    use tokio::io::AsyncWriteExt;
    use tokio::net::UnixStream;

    /// The one connect-failure line — the CLI surfaces it as the MCP
    /// server's startup failure, which is the honest truth.
    pub const CONNECT_FAILURE: &str =
        "marvis-mcp-shim: cannot connect to Marvis (is Marvis running?)";

    /// `~/.marvis/mcp.sock` — resolved from `$HOME` directly rather than
    /// a home-dir crate: the shim is a standalone byte pipe, and the
    /// integration test overrides HOME to point at a fixture socket.
    fn socket_path() -> Option<PathBuf> {
        let home = std::env::var_os("HOME")?;
        if home.is_empty() {
            return None;
        }
        Some(PathBuf::from(home).join(".marvis").join("mcp.sock"))
    }

    /// `--session <token>` — manual argv parse, no clap for a byte pipe.
    /// Unknown args are a usage error, not a silent ignore: the CLI
    /// spawns the shim with exactly the args Marvis configured, so an
    /// unexpected one is a real bug surfacing early. `args_os` because
    /// `args()` panics on non-Unicode argv — a malformed spawn is a
    /// usage error, never a panic. The token itself must be UTF-8: it
    /// is machine-read JSON protocol data, so lossy conversion would
    /// silently corrupt the server's routing key instead of failing.
    fn parse_session() -> Result<Option<String>, String> {
        let mut session = None;
        let mut args = std::env::args_os().skip(1);
        while let Some(arg) = args.next() {
            if arg.to_str() == Some("--session") {
                let Some(token) = args.next() else {
                    return Err("--session needs a value".into());
                };
                let token = token
                    .into_string()
                    .map_err(|_| "session token is not valid UTF-8".to_string())?;
                session = Some(token);
            } else {
                return Err(format!("unknown argument {:?}", arg.to_string_lossy()));
            }
        }
        Ok(session)
    }

    /// Connect, optionally write the preamble, then pipe bytes until
    /// either direction ends. Returns the process exit code.
    pub async fn run() -> i32 {
        let session = match parse_session() {
            Ok(session) => session,
            Err(e) => {
                eprintln!("marvis-mcp-shim: {e}");
                return 1;
            }
        };
        let stream = match socket_path() {
            Some(path) => match UnixStream::connect(&path).await {
                Ok(stream) => stream,
                Err(_) => {
                    eprintln!("{CONNECT_FAILURE}");
                    return 1;
                }
            },
            // No $HOME means no socket path at all — for the CLI the
            // outcome is the same as an unanswered connect.
            None => {
                eprintln!("{CONNECT_FAILURE}");
                return 1;
            }
        };
        let (mut sock_read, mut sock_write) = stream.into_split();
        if let Some(token) = &session {
            // One line `{"marvis_session":"<token>"}` before anything
            // else — the server consumes and strips it before protocol
            // parsing. serde_json owns the string escaping: the token
            // is alphanumeric in practice, but the line is machine-read
            // JSON either way.
            let encoded =
                serde_json::to_string(token).expect("a string always serializes to JSON");
            let preamble = format!("{{\"marvis_session\":{encoded}}}\n");
            if let Err(e) = sock_write.write_all(preamble.as_bytes()).await {
                eprintln!("marvis-mcp-shim: session preamble write failed: {e}");
                return 1;
            }
        }

        let mut stdin = tokio::io::stdin();
        let mut stdout = tokio::io::stdout();
        // Race the copies. The first EOF wins: the loser's future drops
        // mid-flight inside the select, both socket halves close right
        // after, and the shim exits without waiting for the other
        // direction — the session is over the moment either peer hangs
        // up. A copy that ERRORS first likewise ends the session, but
        // honestly: stderr plus a nonzero exit.
        let outcome = tokio::select! {
            res = tokio::io::copy(&mut stdin, &mut sock_write) => ("stdin→socket", res),
            res = tokio::io::copy(&mut sock_read, &mut stdout) => ("socket→stdout", res),
        };
        drop(sock_write);
        drop(sock_read);
        // Best-effort — the copy already wrote through unbuffered, so
        // this only guards the boundary.
        let _ = stdout.flush().await;
        match outcome {
            (_, Ok(_)) => 0,
            (direction, Err(e)) => {
                eprintln!("marvis-mcp-shim: {direction} copy failed: {e}");
                1
            }
        }
    }
}

#[cfg(unix)]
#[tokio::main]
async fn main() {
    let code = imp::run().await;
    // Exit explicitly rather than returning from main: an outstanding
    // Tokio stdin read lives on a blocking thread that never finishes,
    // so a graceful runtime shutdown would wait on it forever.
    std::process::exit(code);
}

#[cfg(not(unix))]
fn main() {
    eprintln!("marvis-mcp-shim: the Marvis MCP bridge is not supported on this platform");
    std::process::exit(1);
}
