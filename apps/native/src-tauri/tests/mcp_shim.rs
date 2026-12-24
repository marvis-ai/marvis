//! Integration tests for the real `marvis_mcp_shim` binary: a fixture
//! unix listener stands in for the app's MCP server, the shim spawns
//! with HOME pointed at the fixture root, and the assertions pin the
//! byte-pipe contract — the session preamble as exactly one first line,
//! frames through byte-for-byte in both directions, nothing but
//! protocol bytes on stdout, and a clean exit when either peer hangs up.
//!
//! Unix-only like the shim itself (`std::os::unix` sockets); the file
//! compiles to nothing elsewhere.

#![cfg(unix)]

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::{UnixListener, UnixStream};
use tokio::process::{Child, Command};

const SHIM: &str = env!("CARGO_BIN_EXE_marvis_mcp_shim");

/// Short-named unique temp dir per test — unix socket paths cap at
/// ~104 bytes on macOS, so the leaf stays tiny. The harness resolves
/// the socket as `$HOME/.marvis/mcp.sock`, exactly like production.
fn tmp_home() -> PathBuf {
    static N: AtomicU32 = AtomicU32::new(0);
    let dir = std::env::temp_dir().join(format!(
        "msh-{}-{}",
        std::process::id(),
        N.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::create_dir_all(dir.join(".marvis")).unwrap();
    dir
}

fn sock_path(home: &Path) -> PathBuf {
    home.join(".marvis").join("mcp.sock")
}

/// Spawn the real shim binary with piped stdio and HOME overridden to
/// the fixture root. `kill_on_drop` keeps a failing test from leaking
/// a shim wired to the test's pipes.
fn spawn_shim(home: &Path, args: &[&str]) -> Child {
    Command::new(SHIM)
        .args(args)
        .env("HOME", home)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .expect("the shim binary spawns")
}

/// Bind the fixture listener and hand back the accept of exactly one
/// connection as an awaitable value.
async fn fixture_listener(home: &Path) -> UnixListener {
    UnixListener::bind(sock_path(home)).expect("the fixture socket binds")
}

/// One accepted connection wrapped for line reads + writes. BufReader
/// passes writes through to the stream, so one object drives both
/// directions of the fixture side.
async fn accept_one(listener: UnixListener) -> BufReader<UnixStream> {
    let (stream, _) = listener.accept().await.expect("a connection arrives");
    BufReader::new(stream)
}

async fn read_line_timeout(reader: &mut BufReader<UnixStream>, what: &str) -> String {
    let mut line = String::new();
    tokio::time::timeout(Duration::from_secs(5), reader.read_line(&mut line))
        .await
        .unwrap_or_else(|_| panic!("timed out waiting for {what}"))
        .expect("the fixture read succeeds");
    assert!(!line.is_empty(), "{what}: the shim hung up instead");
    line
}

/// The child must exit on its own within the timeout — a hang here is
/// exactly the regression the explicit process-exit design prevents.
async fn wait_exit(child: &mut Child, what: &str) -> std::process::ExitStatus {
    tokio::time::timeout(Duration::from_secs(5), child.wait())
        .await
        .unwrap_or_else(|_| panic!("timed out waiting for the shim to exit ({what})"))
        .expect("the shim wait succeeds")
}

#[tokio::test]
async fn session_preamble_then_bytes_pipe_both_ways() {
    let home = tmp_home();
    let listener = fixture_listener(&home).await;
    let mut shim = spawn_shim(&home, &["--session", "tok-123"]);
    let mut server = accept_one(listener).await;

    // Line one is the preamble, byte-exact — the server strips it
    // before protocol parsing, so its shape is the contract.
    let first = read_line_timeout(&mut server, "the preamble line").await;
    assert_eq!(first, "{\"marvis_session\":\"tok-123\"}\n");

    // stdin → socket: a frame written to the shim's stdin arrives at
    // the fixture byte-for-byte, unicode and all.
    let frame = "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"tools/call\",\"params\":{\"name\":\"screen_capture\",\"note\":\"héllo\"}}\n";
    shim.stdin
        .as_mut()
        .unwrap()
        .write_all(frame.as_bytes())
        .await
        .unwrap();
    let arrived = read_line_timeout(&mut server, "the piped frame").await;
    assert_eq!(arrived, frame);

    // socket → stdout: the fixture's answer comes back byte-for-byte,
    // and stdout carries nothing but protocol bytes.
    let answer = "{\"jsonrpc\":\"2.0\",\"id\":1,\"result\":{\"content\":[]}}\n";
    server.write_all(answer.as_bytes()).await.unwrap();
    server.flush().await.unwrap();
    let mut buf = vec![0u8; answer.len()];
    tokio::time::timeout(
        Duration::from_secs(5),
        shim.stdout.as_mut().unwrap().read_exact(&mut buf),
    )
    .await
    .expect("the shim's stdout answers within the timeout")
    .expect("the shim's stdout is readable");
    assert_eq!(buf, answer.as_bytes());

    // stdin EOF ends the session: the shim exits 0 on its own.
    drop(shim.stdin.take());
    let status = wait_exit(&mut shim, "stdin EOF").await;
    assert!(status.success(), "stdin EOF must exit 0, got {status}");

    std::fs::remove_dir_all(&home).ok();
}

#[tokio::test]
async fn session_token_is_json_escaped_in_the_preamble() {
    // The preamble line is hand-built around a serde_json-escaped token —
    // a token with JSON-special characters must still parse back to the
    // exact string, or the server's routing key silently corrupts.
    let home = tmp_home();
    let listener = fixture_listener(&home).await;
    let token = "tok\"\\\nspecial";
    let mut shim = spawn_shim(&home, &["--session", token]);
    let mut server = accept_one(listener).await;

    let first = read_line_timeout(&mut server, "the preamble line").await;
    let parsed: serde_json::Value =
        serde_json::from_str(first.trim_end()).expect("the preamble is valid JSON");
    assert_eq!(parsed["marvis_session"].as_str(), Some(token));
    // And it is exactly one line — the escaping must not leak raw newlines.
    assert_eq!(first.matches('\n').count(), 1);

    drop(shim.stdin.take());
    let status = wait_exit(&mut shim, "stdin EOF").await;
    assert!(status.success());
    std::fs::remove_dir_all(&home).ok();
}

#[tokio::test]
async fn no_session_means_no_preamble_line() {
    let home = tmp_home();
    let listener = fixture_listener(&home).await;
    let mut shim = spawn_shim(&home, &[]);
    let mut server = accept_one(listener).await;

    let frame = "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"ping\"}\n";
    shim.stdin
        .as_mut()
        .unwrap()
        .write_all(frame.as_bytes())
        .await
        .unwrap();
    let first = read_line_timeout(&mut server, "the first frame").await;
    assert_eq!(
        first, frame,
        "a sessionless shim must speak protocol from byte zero"
    );

    drop(shim.stdin.take());
    let status = wait_exit(&mut shim, "stdin EOF").await;
    assert!(status.success());
    std::fs::remove_dir_all(&home).ok();
}

#[tokio::test]
async fn connect_failure_is_stderr_truth_and_exit_one() {
    // HOME with no socket inside — Marvis is not running, and the shim
    // says exactly that.
    let home = tmp_home();
    let output = tokio::time::timeout(
        Duration::from_secs(5),
        Command::new(SHIM).env("HOME", &home).output(),
    )
    .await
    .expect("the shim exits within the timeout")
    .expect("the shim spawns");
    assert_eq!(output.status.code(), Some(1));
    assert_eq!(
        String::from_utf8(output.stderr).unwrap(),
        "marvis-mcp-shim: cannot connect to Marvis (is Marvis running?)\n"
    );
    assert!(
        output.stdout.is_empty(),
        "stdout is the protocol pipe — a failed shim writes nothing to it"
    );
    std::fs::remove_dir_all(&home).ok();
}

#[tokio::test]
async fn server_hangup_exits_zero() {
    let home = tmp_home();
    let listener = fixture_listener(&home).await;
    let mut shim = spawn_shim(&home, &[]);
    let server = accept_one(listener).await;

    // The server side of the socket drops with stdin still open — the
    // socket→stdout copy EOFs and the shim exits cleanly rather than
    // waiting on a stdin read that would never finish.
    drop(server);
    let status = wait_exit(&mut shim, "server hangup").await;
    assert!(status.success(), "server hangup must exit 0, got {status}");
    std::fs::remove_dir_all(&home).ok();
}

#[tokio::test]
async fn unknown_argument_is_a_usage_error() {
    let home = tmp_home();
    let output = Command::new(SHIM)
        .args(["--bogus"])
        .env("HOME", &home)
        .output()
        .await
        .expect("the shim spawns");
    assert_eq!(output.status.code(), Some(1));
    let stderr = String::from_utf8(output.stderr).unwrap();
    assert!(
        stderr.contains("unknown argument"),
        "the usage error names the problem: {stderr}"
    );
    assert!(output.stdout.is_empty());
    std::fs::remove_dir_all(&home).ok();
}

#[tokio::test]
async fn non_unicode_argument_is_a_usage_error_not_a_panic() {
    // `std::env::args()` panics on non-Unicode argv; the shim must
    // instead reject it as a clean usage error — a malformed spawn is
    // still a spawn failure, and panic-text is not the contract.
    use std::os::unix::ffi::OsStrExt;
    let home = tmp_home();
    let output = Command::new(SHIM)
        .arg(std::ffi::OsStr::from_bytes(b"\xff\xfe"))
        .env("HOME", &home)
        .output()
        .await
        .expect("the shim spawns");
    assert_eq!(output.status.code(), Some(1));
    let stderr = String::from_utf8(output.stderr).unwrap();
    assert!(
        stderr.contains("unknown argument"),
        "non-Unicode argv is a usage error, not a panic: {stderr}"
    );
    assert!(
        !stderr.contains("panicked"),
        "a panic would leak runtime text instead of the usage error: {stderr}"
    );
    assert!(output.stdout.is_empty());
    std::fs::remove_dir_all(&home).ok();
}

#[tokio::test]
async fn non_unicode_session_token_is_rejected_cleanly() {
    // The token is machine-read JSON protocol data — lossy conversion
    // would silently corrupt the server's routing key, so a non-UTF-8
    // token is a clean usage error rather than a panic or a mangled
    // preamble.
    use std::os::unix::ffi::OsStrExt;
    let home = tmp_home();
    let output = Command::new(SHIM)
        .arg("--session")
        .arg(std::ffi::OsStr::from_bytes(b"tok\xff"))
        .env("HOME", &home)
        .output()
        .await
        .expect("the shim spawns");
    assert_eq!(output.status.code(), Some(1));
    let stderr = String::from_utf8(output.stderr).unwrap();
    assert!(
        stderr.contains("not valid UTF-8"),
        "the error names the token problem: {stderr}"
    );
    assert!(
        !stderr.contains("panicked"),
        "a panic would leak runtime text instead of the usage error: {stderr}"
    );
    assert!(output.stdout.is_empty());
    std::fs::remove_dir_all(&home).ok();
}
