//! builtins — the eight starter tools' specs and runners. Each `run`
//! delegates to a pure `fn(&Value) -> Result<ToolOutput,String>` core
//! (ctx only where the OS/plugin needs it) so validation is testable
//! without an AppHandle. Platform variants live in `mod os` below.

use std::process::{Command, Stdio};

use serde_json::{json, Value};

use super::{ToolContext, ToolOutput, ToolRun};
use crate::llm::ToolSpec;

fn spec(name: &str, description: &str, parameters: Value) -> ToolSpec {
    ToolSpec {
        name: name.into(),
        description: description.into(),
        parameters,
    }
}

fn obj(props: Value, required: &[&str]) -> Value {
    json!({"type":"object","properties":props,"required":required,"additionalProperties":false})
}

fn str_prop(desc: &str) -> Value {
    json!({"type":"string","description":desc})
}

/// Clipboard reads cap here — a pasteboard can hold far more text than
/// the model's context deserves. `execute` re-bounds at 8k chars on
/// top of this; the cap here is about not buffering the whole dump.
const CLIPBOARD_READ_CAP: usize = 64 * 1024;

/// `window_list` lines cap here — a busy desktop can enumerate
/// hundreds of windows and the model only needs the front of the
/// z-order anyway; the tail is summarized as "+N more".
const WINDOW_LIST_CAP: usize = 50;

/// `http://`/`https://` prefix check, ASCII-case-insensitive (URL
/// schemes are case-insensitive per RFC 3986). `get(..n)` returns
/// `None` on short or non-char-boundary input instead of panicking.
fn is_http_url(url: &str) -> bool {
    ["https://", "http://"].iter().any(|prefix| {
        url.get(..prefix.len())
            .is_some_and(|s| s.eq_ignore_ascii_case(prefix))
    })
}

/// `clipboard_read` takes no arguments — the spec advertises an empty
/// object. An empty pasteboard is a normal state, not a failure: the
/// model hears "clipboard is empty" either way.
fn clipboard_read(_args: &Value) -> Result<ToolOutput, String> {
    let text = os::clipboard_read()?;
    let content = if text.trim().is_empty() {
        "clipboard is empty".to_string()
    } else {
        text
    };
    Ok(ToolOutput {
        content,
        image_jpeg: None,
    })
}

/// `clipboard_write` — the only arg is the text; writing "" legitimately
/// clears the pasteboard, so emptiness is not rejected.
fn clipboard_write(args: &Value) -> Result<ToolOutput, String> {
    let text = args["text"]
        .as_str()
        .ok_or("clipboard_write: missing \"text\"")?;
    os::clipboard_write(text)?;
    Ok(ToolOutput {
        content: format!("copied {} chars to clipboard", text.chars().count()),
        image_jpeg: None,
    })
}

/// `open_url` validates the scheme BEFORE any OS call — the model's
/// URL is untrusted input and only http(s) may reach the platform
/// opener (`file:`, `javascript:`, `data:` … all rejected here).
fn open_url(args: &Value) -> Result<ToolOutput, String> {
    let url = args["url"].as_str().ok_or("open_url: missing \"url\"")?;
    let url = url.trim();
    if !is_http_url(url) {
        return Err(format!("open_url: refusing non-http(s) URL {url:?}"));
    }
    // `is_http_url` only checks the prefix — a `"` deeper in the string
    // still reaches here. It's invalid in URLs anyway, and on Windows
    // it would break out of cmd's quoting (see `cmd_quoted_arg`) —
    // reject it on every platform for a uniform contract.
    if url.contains('"') {
        return Err(format!("open_url: refusing URL containing a quote {url:?}"));
    }
    os::open_url(url)?;
    Ok(ToolOutput {
        content: format!("opened {url}"),
        image_jpeg: None,
    })
}

fn open_app(args: &Value) -> Result<ToolOutput, String> {
    let name = args["name"].as_str().ok_or("open_app: missing \"name\"")?;
    let name = name.trim();
    if name.is_empty() {
        return Err("open_app: empty \"name\"".into());
    }
    // `"` is absurd in an app name and would break cmd's quoting on
    // Windows — reject everywhere rather than platform-diverge.
    if name.contains('"') {
        return Err(format!("open_app: refusing name containing a quote {name:?}"));
    }
    os::open_app(name)?;
    Ok(ToolOutput {
        content: format!("opened {name}"),
        image_jpeg: None,
    })
}

/// `notify` needs the plugin's managed state, reachable only through a
/// real `AppHandle` — `ctx.app` is `None` in tests, so validation runs
/// BEFORE the context check and the missing-app error stays honest.
/// `body` is optional per the spec; a present-but-non-string body is
/// rejected rather than silently dropped.
fn notify(args: &Value, ctx: &ToolContext) -> Result<ToolOutput, String> {
    use tauri_plugin_notification::NotificationExt;

    let title = args["title"].as_str().ok_or("notify: missing \"title\"")?;
    let title = title.trim();
    if title.is_empty() {
        return Err("notify: empty \"title\"".into());
    }
    let body = match &args["body"] {
        Value::Null => "",
        Value::String(s) => s.trim(),
        _ => return Err("notify: \"body\" must be a string".into()),
    };
    let app = ctx
        .app
        .as_ref()
        .ok_or("notifications unavailable in this context")?;
    app.notification()
        .builder()
        .title(title)
        .body(body)
        .show()
        .map_err(|e| format!("notify: {e}"))?;
    Ok(ToolOutput {
        content: format!("notification shown: {title}"),
        image_jpeg: None,
    })
}

/// `insert_text` types into whatever field is focused — enigo posts
/// Unicode key events through the OS input pipeline, so shortcuts and
/// dead keys behave like real typing. macOS gates this behind
/// Accessibility permission: `Enigo::new` surfaces that as
/// `NewConError::NoPermission` (and may show the system consent
/// prompt on first use) — either way the model gets an honest error,
/// never a panic.
fn insert_text(args: &Value) -> Result<ToolOutput, String> {
    use enigo::{Enigo, Keyboard, Settings};

    let text = args["text"].as_str().ok_or("insert_text: missing \"text\"")?;
    let mut enigo = Enigo::new(&Settings::default())
        .map_err(|e| format!("insert_text: failed to connect to input: {e}"))?;
    enigo
        .text(text)
        .map_err(|e| format!("insert_text: failed to type: {e}"))?;
    Ok(ToolOutput {
        content: format!("typed {} chars", text.chars().count()),
        image_jpeg: None,
    })
}

/// `window_list` takes no arguments. The os layer returns `(app,
/// title)` pairs in z-order; untitled windows still list (the model
/// should know they exist) and the cap keeps a busy desktop inside the
/// context budget — a truncated tail is announced, never silent.
fn window_list(_args: &Value) -> Result<ToolOutput, String> {
    let windows = os::window_list()?;
    if windows.is_empty() {
        return Ok(ToolOutput {
            content: "no windows found".into(),
            image_jpeg: None,
        });
    }
    let mut lines: Vec<String> = windows
        .iter()
        .take(WINDOW_LIST_CAP)
        .map(|(app, title)| {
            let title = title.trim();
            if title.is_empty() {
                format!("{app} — (untitled window)")
            } else {
                format!("{app} — {title}")
            }
        })
        .collect();
    if windows.len() > WINDOW_LIST_CAP {
        lines.push(format!("… and {} more", windows.len() - WINDOW_LIST_CAP));
    }
    Ok(ToolOutput {
        content: lines.join("\n"),
        image_jpeg: None,
    })
}

/// `screen_capture` grabs a fresh frame through the same one-shot seam
/// the ask pipeline uses (`ctx.shot` = `capture::shot_fullscreen` in
/// prod). `Ok(None)` means the OS call succeeded but delivered no
/// pixels — reported as an error because the model asked for an image
/// and got nothing. The JPEG rides `image_jpeg` so adapters serialize
/// it natively instead of base64-inlining it into `content`.
fn screen_capture(_args: &Value, ctx: &ToolContext) -> Result<ToolOutput, String> {
    let frame = (ctx.shot)()
        .map_err(|e| format!("screen_capture: {e}"))?
        .ok_or("screen_capture: capture returned no frame")?;
    Ok(ToolOutput {
        content: format!(
            "screenshot captured ({}x{}, {} bytes jpeg)",
            frame.width,
            frame.height,
            frame.jpeg.len()
        ),
        image_jpeg: Some(frame.jpeg),
    })
}

/// `(spec_factory, run)` — CATALOG order = advertise + Settings order.
/// All eight runners are live; nothing advertises tools to the model
/// until Task 10 anyway.
pub(crate) static CATALOG: &[(fn() -> ToolSpec, ToolRun)] = &[
    (
        || spec(
            "clipboard_read",
            "Read the system clipboard's text content.",
            obj(json!({}), &[]),
        ),
        |args, _ctx| clipboard_read(args),
    ),
    (
        || spec(
            "clipboard_write",
            "Write text to the system clipboard.",
            obj(
                json!({"text": str_prop("Text to place on the clipboard")}),
                &["text"],
            ),
        ),
        |args, _ctx| clipboard_write(args),
    ),
    (
        || spec(
            "open_url",
            "Open an http(s) URL in the default browser.",
            obj(
                json!({"url": str_prop("https?:// URL to open")}),
                &["url"],
            ),
        ),
        |args, _ctx| open_url(args),
    ),
    (
        || spec(
            "open_app",
            "Open an application by name (e.g. \"Safari\", \"Spotify\").",
            obj(
                json!({"name": str_prop("Application name or identifier")}),
                &["name"],
            ),
        ),
        |args, _ctx| open_app(args),
    ),
    (
        || spec(
            "notify",
            "Show a native desktop notification.",
            obj(
                json!({
                    "title": str_prop("Notification title"),
                    "body": str_prop("Notification body"),
                }),
                &["title"],
            ),
        ),
        |args, ctx| notify(args, ctx),
    ),
    (
        || spec(
            "insert_text",
            "Type text into whatever field is currently focused.",
            obj(
                json!({"text": str_prop("Text to type")}),
                &["text"],
            ),
        ),
        |args, _ctx| insert_text(args),
    ),
    (
        || spec(
            "window_list",
            "List open windows and their owning apps.",
            obj(json!({}), &[]),
        ),
        |args, _ctx| window_list(args),
    ),
    (
        || spec(
            "screen_capture",
            "Capture a fresh screenshot of the primary display.",
            obj(json!({}), &[]),
        ),
        |args, ctx| screen_capture(args, ctx),
    ),
];

/// Exit-status failure text: stderr when the tool said something,
/// bare status otherwise — never empty, never internal paths.
fn command_err(cmd: &str, status: std::process::ExitStatus, stderr: &[u8]) -> String {
    let stderr = String::from_utf8_lossy(stderr);
    let detail = stderr.trim();
    if detail.is_empty() {
        format!("{cmd}: exited {status}")
    } else {
        format!("{cmd}: {detail}")
    }
}

/// Spawn `cmd args`, stream `input` to its stdin, close stdin (EOF),
/// and wait — the shape every "set clipboard" backend needs
/// (pbcopy / wl-copy / xclip read stdin until EOF). The payload rides
/// stdin, never argv, so model-controlled text can't hit quoting or
/// shell parsing. A failed write kills the child rather than leaving
/// it blocked on a stdin nobody will close.
fn command_stdin(cmd: &str, args: &[&str], input: &[u8]) -> Result<(), String> {
    use std::io::Write;

    let mut child = Command::new(cmd)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("{cmd}: failed to start: {e}"))?;
    let write = match child.stdin.take() {
        Some(mut stdin) => stdin
            .write_all(input)
            .map_err(|e| format!("{cmd}: stdin write failed: {e}")),
        None => Err(format!("{cmd}: stdin unavailable")),
    };
    // `stdin` drops at the end of its match arm → the child sees EOF
    // before we wait on it.
    if let Err(e) = write {
        let _ = child.kill();
        let _ = child.wait();
        return Err(e);
    }
    let out = child
        .wait_with_output()
        .map_err(|e| format!("{cmd}: wait failed: {e}"))?;
    if out.status.success() {
        Ok(())
    } else {
        Err(command_err(cmd, out.status, &out.stderr))
    }
}

/// Spawn `cmd args`, wait for exit, and return at most `cap` bytes of
/// stdout (UTF-8-lossy). stdout keeps draining past the cap — a huge
/// pasteboard must not fill the pipe and deadlock the wait, and only
/// the first `cap` bytes are ever buffered.
fn command_stdout_capped(cmd: &str, args: &[&str], cap: usize) -> Result<String, String> {
    use std::io::Read;

    let mut child = Command::new(cmd)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("{cmd}: failed to start: {e}"))?;

    // stderr drains on a helper thread — a chatty child can't fill
    // the pipe and wedge the capped stdout read below.
    let stderr_reader = child.stderr.take().map(|mut err| {
        std::thread::spawn(move || {
            let mut v = Vec::new();
            let _ = err.read_to_end(&mut v);
            v
        })
    });

    let mut stdout = child
        .stdout
        .take()
        .ok_or_else(|| format!("{cmd}: stdout unavailable"))?;
    let mut buf = Vec::new();
    // cap+1 so "exactly cap" vs "over cap" stays observable; either
    // way the caller sees a bounded prefix.
    let read = stdout.by_ref().take(cap as u64 + 1).read_to_end(&mut buf);
    if let Err(e) = read {
        let _ = child.kill();
        let _ = child.wait();
        return Err(format!("{cmd}: read failed: {e}"));
    }
    // Whatever the tool still has to say drains to a sink: it must see
    // its stdout consumed to exit, and we must not buffer it.
    let _ = std::io::copy(&mut stdout, &mut std::io::sink());
    drop(stdout);
    let stderr = stderr_reader
        .map(|h| h.join().unwrap_or_default())
        .unwrap_or_default();
    let status = child
        .wait()
        .map_err(|e| format!("{cmd}: wait failed: {e}"))?;
    if !status.success() {
        return Err(command_err(cmd, status, &stderr));
    }
    buf.truncate(cap);
    Ok(String::from_utf8_lossy(&buf).into_owned())
}

/// The wait+status half of [`command_status`], split so callers that
/// must hand a process verbatim arguments (`CommandExt::raw_arg` on
/// Windows — `.args()` quoting can't express cmd's rules) share the
/// same exit-status contract.
fn command_wait_status(cmd: &mut Command, label: &str) -> Result<(), String> {
    let out = cmd
        .output()
        .map_err(|e| format!("{label}: failed to start: {e}"))?;
    if out.status.success() {
        Ok(())
    } else {
        Err(command_err(label, out.status, &out.stderr))
    }
}

/// Spawn `cmd args`, wait, require exit 0 — for OS verbs that hand off
/// and exit (`open`, `xdg-open`, `gtk-launch`). stderr is the failure
/// signal. Windows `start` can't use this — its `cmd /c` tail needs
/// `raw_arg`, so it calls [`command_wait_status`] directly.
#[allow(dead_code)] // unused on Windows — its os mod builds the Command itself
fn command_status(cmd: &str, args: &[&str]) -> Result<(), String> {
    command_wait_status(Command::new(cmd).args(args).stdin(Stdio::null()), cmd)
}

/// Pre-quote a `cmd /c start` target for `raw_arg` delivery: cmd
/// re-parses its tail and `&`/`|` inside `"…"` are literal, so a bare
/// `&` in a URL query or app name would otherwise split the command.
/// `"` in the input would break out of the quoting — rejected honestly
/// (a `"` is invalid in a URL and absurd in an app name; the cores
/// reject it earlier, this is the delivery contract). `%VAR%` still
/// expands inside quotes — inherent to `cmd /c`, accepted.
///
/// Must go through `CommandExt::raw_arg`: a normal `.args()` entry
/// containing `"` is re-escaped to `\"`, which cmd doesn't understand —
/// the quotes would toggle off mid-arg and `&` would split anyway.
#[allow(dead_code)] // called by the Windows backend; ungated so tests exercise it everywhere
fn cmd_quoted_arg(target: &str) -> Result<String, String> {
    if target.contains('"') {
        return Err(format!("cmd start target contains a quote: {target:?}"));
    }
    Ok(format!("\"{target}\""))
}

/// macOS — `/usr/bin` tools on every install: `pbcopy`/`pbpaste` for
/// the pasteboard, `open` for LaunchServices (default browser for
/// URLs, `-a` for app names). No new deps, no consent prompts — the
/// pasteboard is unprotected and `open` just asks LaunchServices.
#[cfg(target_os = "macos")]
mod os {
    use super::{command_status, command_stdin, command_stdout_capped, CLIPBOARD_READ_CAP};

    /// `pbpaste` dumps the whole pasteboard; the shared helper caps
    /// the buffer at [`CLIPBOARD_READ_CAP`].
    pub(super) fn clipboard_read() -> Result<String, String> {
        command_stdout_capped("pbpaste", &[], CLIPBOARD_READ_CAP)
    }

    /// `pbcopy` copies stdin → pasteboard and exits on EOF.
    pub(super) fn clipboard_write(text: &str) -> Result<(), String> {
        command_stdin("pbcopy", &[], text.as_bytes())
    }

    /// `open <url>` returns once LaunchServices accepts the hand-off;
    /// non-zero means the launch itself failed and stderr says why.
    pub(super) fn open_url(url: &str) -> Result<(), String> {
        command_status("open", &[url])
    }

    /// `open -a <name>` resolves app names and paths; `-b` bundle IDs
    /// are out of scope — the spec advertises names.
    pub(super) fn open_app(name: &str) -> Result<(), String> {
        command_status("open", &["-a", name])
    }

    /// `(app name, window title)` for every window the ScreenCaptureKit
    /// picker would offer, in enumeration order. Reuses
    /// `capture::macos::pick_window_ok` so the list matches what
    /// `screen_capture`/the picker consider real windows: on-screen,
    /// layer 0, ≥140×100, owned by another process. `SCShareableContent`
    /// may withhold other apps' titles without screen-recording
    /// consent — untitled entries degrade to the "(untitled window)"
    /// label in the core rather than failing the whole list.
    pub(super) fn window_list() -> Result<Vec<(String, String)>, String> {
        use screencapturekit::shareable_content::SCShareableContent;

        let content = SCShareableContent::get().map_err(|e| format!("window_list: {e}"))?;
        let own_pid = std::process::id() as i32;
        let mut out = Vec::new();
        for w in content.windows() {
            let Some(app) = crate::capture::macos::pick_window_ok(&w, own_pid) else {
                continue;
            };
            let title = w
                .title()
                .filter(|t| !t.trim().is_empty())
                .unwrap_or_default();
            out.push((app.application_name(), title));
        }
        Ok(out)
    }
}

/// Windows — PowerShell for the clipboard (`Get-Clipboard`/`Set-Clipboard`
/// are the shell-free clipboard API); `cmd /c start` resolves app
/// names/exes and URLs through the shell's association table. `start`
/// can't verify its target launched, so success means cmd accepted the
/// command — the honest limit of this backend.
#[cfg(target_os = "windows")]
mod os {
    use std::os::windows::process::CommandExt;
    use std::process::{Command, Stdio};

    use super::{
        cmd_quoted_arg, command_stdin, command_stdout_capped, command_wait_status,
        CLIPBOARD_READ_CAP,
    };

    /// UTF-8 output encoding keeps non-ASCII clipboard text intact
    /// through the pipe (PS 5.1 defaults to the OEM codepage).
    pub(super) fn clipboard_read() -> Result<String, String> {
        command_stdout_capped(
            "powershell",
            &[
                "-NoProfile",
                "-Command",
                "[Console]::OutputEncoding=[Text.Encoding]::UTF8; Get-Clipboard",
            ],
            CLIPBOARD_READ_CAP,
        )
    }

    /// The text rides stdin, never the command line —
    /// `[Console]::In.ReadToEnd()` slurps it verbatim, so quotes/`;`/
    /// newlines in clipboard content can't break out into PowerShell
    /// syntax. UTF-8 both directions for the same non-ASCII reason.
    pub(super) fn clipboard_write(text: &str) -> Result<(), String> {
        command_stdin(
            "powershell",
            &[
                "-NoProfile",
                "-Command",
                "[Console]::InputEncoding=[Text.Encoding]::UTF8; [Console]::In.ReadToEnd() | Set-Clipboard",
            ],
            text.as_bytes(),
        )
    }

    /// `cmd /c start "" "<target>"` — `start` resolves app names/exes
    /// and URLs through the shell's association table. The tail goes
    /// through `raw_arg` verbatim + `cmd_quoted_arg`'s `"…"` wrap: a
    /// normal `.args()` entry would be re-escaped (`\"`), which cmd
    /// doesn't understand, and an unquoted `&` in a URL query would
    /// split the command at the shell. `start` can't verify its target
    /// launched — success means cmd accepted the line.
    fn start(target: &str) -> Result<(), String> {
        let quoted = cmd_quoted_arg(target)?;
        let mut cmd = Command::new("cmd");
        cmd.arg("/c")
            .raw_arg(format!("start \"\" {quoted}"))
            .stdin(Stdio::null());
        command_wait_status(&mut cmd, "cmd")
    }

    pub(super) fn open_url(url: &str) -> Result<(), String> {
        start(url)
    }

    pub(super) fn open_app(name: &str) -> Result<(), String> {
        start(name)
    }

    /// `(process name, window title)` for every capturable window.
    /// `Window::enumerate` IS `EnumWindows` + `IsWindowVisible` +
    /// tool-window/child filtering under the hood — the same wrapper
    /// `capture/windows.rs` builds its picker on, so no raw Win32 or
    /// extra `windows`-crate features are needed here.
    /// `process_name` resolves the owning exe for the "app" half.
    /// Same eligibility rule as `pick_candidates`: not ours, ≥140×100.
    pub(super) fn window_list() -> Result<Vec<(String, String)>, String> {
        use windows_capture::window::Window;

        /// Same minimums as the macOS `pick_window_ok` — drops
        /// palette/tooling slivers on both platforms.
        const PICK_MIN_W: i32 = 140;
        const PICK_MIN_H: i32 = 100;

        let own_pid = std::process::id();
        let mut out = Vec::new();
        for w in Window::enumerate().map_err(|e| format!("window_list: {e}"))? {
            // `enumerate` already keeps only `is_valid()` windows;
            // re-check anyway — HWNDs can go stale between listing
            // and use, same defensive posture as `pick_candidates`.
            if !w.is_valid() || w.process_id().map(|p| p == own_pid).unwrap_or(false) {
                continue;
            }
            let (width, height) = (w.width().unwrap_or(0), w.height().unwrap_or(0));
            if width < PICK_MIN_W || height < PICK_MIN_H {
                continue;
            }
            out.push((
                w.process_name().unwrap_or_else(|_| "unknown".into()),
                w.title().unwrap_or_default(),
            ));
        }
        Ok(out)
    }
}

/// Linux — clipboard tooling splits by session: Wayland (`wl-clipboard`)
/// first, X11 (`xclip`/`xsel`) as fallback; first exit-0 wins on both
/// read and write so the pair stays consistent. URLs go to `xdg-open`;
/// apps to `gtk-launch`, which wants a desktop-file ID, so friendly
/// names resolve against the applications dirs first.
#[cfg(target_os = "linux")]
mod os {
    use std::path::PathBuf;

    use super::{command_status, command_stdin, command_stdout_capped, CLIPBOARD_READ_CAP};

    /// `(binary, args)` tried in order — first exit-0 answers.
    const READ_CMDS: &[(&str, &[&str])] = &[
        ("wl-paste", &["--no-newline"]),
        ("xclip", &["-selection", "clipboard", "-o"]),
        ("xsel", &["--clipboard", "--output"]),
    ];
    const WRITE_CMDS: &[(&str, &[&str])] = &[
        ("wl-copy", &[]),
        ("xclip", &["-selection", "clipboard"]),
        ("xsel", &["--clipboard", "--input"]),
    ];

    /// A missing binary or dead session just moves to the next
    /// candidate; only when every backend fails does the model see the
    /// combined error naming each attempt.
    pub(super) fn clipboard_read() -> Result<String, String> {
        let mut errs = Vec::new();
        for &(cmd, args) in READ_CMDS {
            match command_stdout_capped(cmd, args, CLIPBOARD_READ_CAP) {
                Ok(text) => return Ok(text),
                Err(e) => errs.push(e),
            }
        }
        Err(errs.join("; "))
    }

    pub(super) fn clipboard_write(text: &str) -> Result<(), String> {
        let mut errs = Vec::new();
        for &(cmd, args) in WRITE_CMDS {
            match command_stdin(cmd, args, text.as_bytes()) {
                Ok(()) => return Ok(()),
                Err(e) => errs.push(e),
            }
        }
        Err(errs.join("; "))
    }

    /// `xdg-open` hands the URL to the desktop's registered opener;
    /// non-zero means no opener accepted it.
    pub(super) fn open_url(url: &str) -> Result<(), String> {
        command_status("xdg-open", &[url])
    }

    /// `gtk-launch` wants a desktop-file ID, not a menu name —
    /// [`desktop_id_for`] resolves `Name=` matches; unresolved names
    /// pass through (they may already be IDs) and gtk-launch's own
    /// error is the honest failure.
    pub(super) fn open_app(name: &str) -> Result<(), String> {
        let id = desktop_id_for(name).unwrap_or_else(|| name.to_string());
        command_status("gtk-launch", &[&id])
    }

    /// No portable window enumeration on Linux — `xdotool`/`wmctrl`
    /// cover X11 only and need the right tool installed per session;
    /// a shell-out that half-works is worse than an honest unsupported.
    pub(super) fn window_list() -> Result<Vec<(String, String)>, String> {
        Err("window_list is not supported on Linux yet".into())
    }

    /// Scan the applications dirs (user-local first — it overrides
    /// system entries) for a desktop file whose `Name=` matches `name`
    /// ASCII-case-insensitively; the file's basename is the launch ID.
    fn desktop_id_for(name: &str) -> Option<String> {
        let needle = name.trim();
        if needle.is_empty() {
            return None;
        }
        let mut dirs = Vec::new();
        if let Some(home) = std::env::var_os("HOME") {
            dirs.push(PathBuf::from(home).join(".local/share/applications"));
        }
        dirs.push(PathBuf::from("/usr/local/share/applications"));
        dirs.push(PathBuf::from("/usr/share/applications"));
        for dir in dirs {
            let Ok(entries) = std::fs::read_dir(&dir) else {
                continue;
            };
            for entry in entries.flatten() {
                let path = entry.path();
                if path.extension().and_then(|e| e.to_str()) != Some("desktop") {
                    continue;
                }
                let Ok(text) = std::fs::read_to_string(&path) else {
                    continue;
                };
                // `Name[locale]=` variants must not satisfy the bare
                // `Name=` prefix — strip_prefix only matches the key.
                let matched = text.lines().any(|line| {
                    line.strip_prefix("Name=")
                        .is_some_and(|v| v.trim().eq_ignore_ascii_case(needle))
                });
                if matched {
                    return path
                        .file_stem()
                        .and_then(|s| s.to_str())
                        .map(str::to_string);
                }
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tools::ToolContext;
    use serde_json::json;

    /// `ToolContext` has no `AppHandle` in tests (`app: None`) — the
    /// Task-8 tools never read it anyway (no plugin calls yet).
    fn test_ctx() -> ToolContext {
        ToolContext {
            app: None,
            shot: || Ok(None),
        }
    }

    #[test]
    fn clipboard_write_requires_text() {
        assert_eq!(
            clipboard_write(&json!({})).unwrap_err(),
            "clipboard_write: missing \"text\""
        );
        // Wrong JSON types are "missing" too — as_str() only accepts
        // strings, and the model sees the same honest error either way.
        assert!(clipboard_write(&json!({"text": 42})).is_err());
        assert!(clipboard_write(&json!({"text": null})).is_err());
    }

    #[test]
    fn open_url_requires_http_scheme() {
        assert!(open_url(&json!({})).is_err());
        assert!(open_url(&json!({"url": "javascript:alert(1)"})).is_err());
        assert!(open_url(&json!({"url": "file:///etc/passwd"})).is_err());
        assert!(open_url(&json!({"url": "ftp://example.com"})).is_err());
        assert!(open_url(&json!({"url": ""})).is_err());
        // A `"` passes the prefix check but is invalid in URLs — and on
        // Windows it would break out of cmd's quoting; rejected on
        // every platform for a uniform contract.
        assert!(open_url(&json!({"url": "https://example.com/\"oops\""})).is_err());
        // Scheme check runs BEFORE the os call, so these never touch
        // the platform opener — safe to assert on any OS.
        let err = open_url(&json!({"url": "file:///etc/passwd"})).unwrap_err();
        assert!(err.contains("http"), "unexpected error: {err}");
    }

    #[test]
    fn http_scheme_check_is_case_insensitive() {
        assert!(is_http_url("https://example.com"));
        assert!(is_http_url("http://example.com"));
        assert!(is_http_url("HTTPS://EXAMPLE.COM")); // RFC 3986: schemes are case-insensitive
        assert!(!is_http_url("file:///etc/passwd"));
        assert!(!is_http_url("javascript:alert(1)"));
        assert!(!is_http_url("https:/missing-slash"));
        assert!(!is_http_url(""));
    }

    #[test]
    fn open_app_requires_nonempty_name() {
        assert!(open_app(&json!({})).is_err());
        assert!(open_app(&json!({"name": ""})).is_err());
        assert!(open_app(&json!({"name": "   "})).is_err());
        assert!(open_app(&json!({"name": 7})).is_err());
        // `"` would break cmd's quoting on Windows — rejected everywhere.
        assert!(open_app(&json!({"name": "Foo \"Bar\""})).is_err());
    }

    /// The Windows `cmd /c start` tail is `cmd_quoted_arg`'s `"…"` wrap
    /// delivered via `raw_arg` — pure string logic, so testable on any
    /// OS. The `&` MUST land inside the quotes or cmd splits the
    /// command at the shell.
    #[test]
    fn cmd_quoted_arg_wraps_and_rejects_quotes() {
        assert_eq!(
            cmd_quoted_arg("https://x/?a=1&b=2").unwrap(),
            "\"https://x/?a=1&b=2\""
        );
        assert_eq!(cmd_quoted_arg("Spotify").unwrap(), "\"Spotify\"");
        // `"` would break out of cmd's quoting — rejected, not escaped.
        assert!(cmd_quoted_arg("a\"b").is_err());
    }

    /// The four Task-8 tools must be wired to real cores — a leftover
    /// `Err("not implemented")` stub fails this on purpose.
    #[test]
    fn task8_catalog_runners_are_wired() {
        for &(spec_fn, run) in CATALOG {
            let name = spec_fn().name;
            if !matches!(
                name.as_str(),
                "clipboard_read" | "clipboard_write" | "open_url" | "open_app"
            ) {
                continue;
            }
            let result = run(&json!({}), &test_ctx());
            if name == "clipboard_read" {
                // No required args — it touches the real OS clipboard
                // (always present on macOS; may honestly error where
                // no backend exists). Either way, never the stub.
                if let Err(e) = result {
                    assert_ne!(e, "not implemented");
                }
            } else {
                // All three require args → the core's validation error.
                let err = result.unwrap_err();
                assert!(err.contains("missing"), "{name}: {err}");
            }
        }
    }

    /// REAL clipboard roundtrip — writes a pid-unique sentinel, reads
    /// it back, restores the prior text. NOTE: this touches the user's
    /// actual pasteboard; non-text flavors are not preserved on
    /// restore, and the prior text is restored best-effort.
    #[cfg(target_os = "macos")]
    #[test]
    fn clipboard_roundtrip_pid_sentinel() {
        let sentinel = format!("marvis-clipboard-test-{}", std::process::id());
        // Prior text via the os layer: the core maps "" → "clipboard
        // is empty", which must NOT be written back as literal text.
        let prior = os::clipboard_read().ok();
        clipboard_write(&json!({ "text": sentinel.as_str() })).expect("clipboard_write core");
        let out = clipboard_read(&json!({})).expect("clipboard_read core");
        // Restore BEFORE asserting so a failed assert still leaves the
        // clipboard as found.
        if let Some(prior) = prior {
            let _ = os::clipboard_write(&prior);
        }
        assert!(
            out.content.contains(&sentinel),
            "clipboard roundtrip lost the sentinel: {:?}",
            out.content
        );
    }

    /// `notify` validates args before touching `ctx.app` — tests have
    /// `app: None`, so a well-formed call must reach the honest
    /// "unavailable in this context" error, never a panic or stub.
    #[test]
    fn notify_requires_title_and_string_body() {
        assert_eq!(
            notify(&json!({}), &test_ctx()).unwrap_err(),
            "notify: missing \"title\""
        );
        assert!(notify(&json!({"title": 42}), &test_ctx()).is_err());
        assert!(notify(&json!({"title": ""}), &test_ctx()).is_err());
        assert!(notify(&json!({"title": "   "}), &test_ctx()).is_err());
        // `body` is optional, but a present non-string is rejected —
        // silently dropping it would lie about what was shown.
        assert!(notify(&json!({"title": "hi", "body": 7}), &test_ctx()).is_err());
        // Valid args + no AppHandle → the honest context error.
        assert_eq!(
            notify(&json!({"title": "hi"}), &test_ctx()).unwrap_err(),
            "notifications unavailable in this context"
        );
        assert_eq!(
            notify(&json!({"title": "hi", "body": "there"}), &test_ctx())
                .unwrap_err(),
            "notifications unavailable in this context"
        );
    }

    /// `insert_text` validation only — actually typing needs a focused
    /// field plus OS input permission, neither of which a unit test
    /// can provide honestly.
    #[test]
    fn insert_text_requires_text() {
        assert_eq!(
            insert_text(&json!({})).unwrap_err(),
            "insert_text: missing \"text\""
        );
        assert!(insert_text(&json!({"text": 42})).is_err());
        assert!(insert_text(&json!({"text": null})).is_err());
    }

    /// `screen_capture` goes through the injected `shot` seam — a fake
    /// Frame proves the jpeg rides `image_jpeg` and the dims/bytes land
    /// in `content`, with no display or permission involved.
    #[test]
    fn screen_capture_returns_frame_as_image_jpeg() {
        use crate::capture::Frame;

        let ctx = ToolContext {
            app: None,
            shot: || {
                Ok(Some(Frame {
                    jpeg: vec![1, 2, 3],
                    width: 2,
                    height: 1,
                    ts: 0,
                    hash: 0,
                }))
            },
        };
        let out = screen_capture(&json!({}), &ctx).unwrap();
        assert_eq!(out.image_jpeg, Some(vec![1, 2, 3]));
        assert!(out.content.contains("2x1"), "content: {}", out.content);
        assert!(out.content.contains("3 bytes"), "content: {}", out.content);
    }

    /// `Ok(None)` (capture succeeded, no pixels) and `Err` (permission
    /// denied etc.) are both honest tool errors — the model asked for
    /// an image and must not be told it got one.
    #[test]
    fn screen_capture_none_and_err_are_errors() {
        let none_ctx = ToolContext {
            app: None,
            shot: || Ok(None),
        };
        assert!(screen_capture(&json!({}), &none_ctx).is_err());
        let err_ctx = ToolContext {
            app: None,
            shot: || Err(anyhow::anyhow!("screen recording denied")),
        };
        assert!(screen_capture(&json!({}), &err_ctx).is_err());
    }

    /// The four Task-9 tools must be wired to real cores — a leftover
    /// `Err("not implemented")` stub fails this on purpose. Arg-less
    /// calls exercise validation/OS paths only; nothing here asserts
    /// platform success (permissions, focused fields, real windows).
    #[test]
    fn task9_catalog_runners_are_wired() {
        for &(spec_fn, run) in CATALOG {
            let name = spec_fn().name;
            if !matches!(
                name.as_str(),
                "notify" | "insert_text" | "window_list" | "screen_capture"
            ) {
                continue;
            }
            let result = run(&json!({}), &test_ctx());
            if let Err(e) = result {
                assert_ne!(e, "not implemented", "{name} still stubbed");
            }
        }
    }
}
