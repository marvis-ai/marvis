//! Login-shell PATH capture — a macOS/Linux GUI app launched from
//! Finder/Dock/a desktop launcher inherits the bare system PATH
//! (`/usr/bin:/bin:/usr/sbin:/sbin`), not the user's shell PATH. Every
//! agent cli lives outside that set (`~/.local/bin`, homebrew, pnpm,
//! nvm-shimmed node, `~/.opencode/bin`, …), so a production build would
//! report every cli as not-installed where the terminal-launched dev
//! build finds them all. Worse, several clis are shell shims that exec
//! `node` at runtime — even a resolved binary spawns broken unless the
//! CHILD's env carries the user's PATH too.
//!
//! The user's real PATH exists only in their shell startup files, so
//! the one faithful source is a login+interactive shell of their own
//! `$SHELL`: `-l` alone misses everything users keep in `.zshrc`/
//! `.bashrc` (verified: nvm, pnpm, homebrew shellenv all live there).
//! The capture runs once per app run behind the `AppState` `OnceCell`
//! — heavy rc files (nvm worst of all) can cost seconds, so it is
//! always awaited off the critical path, never on the main thread.

use std::ffi::OsStr;

/// Sentinel pair bracketing the PATH payload in the shell's stdout.
/// rc-file noise (nvm's "Now using node…", fortune, prompt escapes)
/// lands outside the markers and is discarded; the leading `\n` in the
/// printf guarantees the begin marker starts a fresh line even when
/// the noise had no trailing newline.
#[cfg(unix)]
const MARK_BEGIN: &str = "__MARVIS_PATH_BEGIN__";
#[cfg(unix)]
const MARK_END: &str = "__MARVIS_PATH_END__";

/// The probe command line passed to `$SHELL -l -i -c`. `%s` carries the
/// PATH verbatim — no echo escape interpretation, no `$PATH`-inside-
/// double-quotes identifier collision (`$PATH__MPE__` parses as one
/// variable name; the marker must not abut the expansion).
#[cfg(unix)]
const CAPTURE_SCRIPT: &str = "printf '\\n__MARVIS_PATH_BEGIN__%s__MARVIS_PATH_END__\\n' \"$PATH\"";

/// Worst-case budget for one capture. nvm-heavy rc files measure ~6 s
/// cold on a real machine; a shell stuck past that is broken anyway and
/// the fallback is the process PATH — no worse than pre-capture behavior.
#[cfg(unix)]
const CAPTURE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(10);

/// stdout of the probe → the PATH it embedded, `None` when the markers
/// are missing, inverted, or bracket an empty value (a shell that never
/// ran the printf — timeout, crash, exec failure — leaves nothing
/// parseable, and an empty PATH is never a real login result).
#[cfg(unix)]
fn parse_capture(stdout: &str) -> Option<String> {
    let start = stdout.find(MARK_BEGIN)? + MARK_BEGIN.len();
    let end = stdout[start..].find(MARK_END)? + start;
    let path = stdout[start..end].trim();
    if path.is_empty() {
        return None;
    }
    // A genuine PATH is one line of `:`-joined dirs; noise inside the
    // brackets means the shell mangled the printf — distrust it.
    if path.contains('\n') || path.contains('\r') {
        return None;
    }
    Some(path.to_string())
}

/// One PATH string for lookups and child envs: the captured shell PATH
/// first (the user's own ordering), then any process-PATH entries the
/// capture missed. The union covers both worlds — a terminal-launched
/// dev build whose process PATH already carries everything, and a
/// Finder-launched production build where the capture does. Dedup keeps
/// the child env and the per-dir lookup free of repeats.
fn merge_paths(captured: Option<&str>, process: Option<&OsStr>) -> String {
    let mut dirs: Vec<std::path::PathBuf> = Vec::new();
    let mut push_missing = |candidates: Vec<std::path::PathBuf>| {
        for dir in candidates {
            if !dir.as_os_str().is_empty() && !dirs.contains(&dir) {
                dirs.push(dir);
            }
        }
    };
    if let Some(captured) = captured {
        push_missing(std::env::split_paths(OsStr::new(captured)).collect());
    }
    if let Some(process) = process {
        push_missing(std::env::split_paths(process).collect());
    }
    std::env::join_paths(dirs.iter())
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// `$SHELL -l -i -c '<probe>'` → the login shell's PATH. Interactive is
/// required — zsh only sources `.zshrc` for interactive shells and that
/// is where nvm/pnpm/opencode/bun put their entries. stdin is null so a
/// prompt that reads (compinit's insecure-dirs prompt) eats EOF instead
/// of hanging; stderr is dropped; the timeout + `kill_on_drop` bound a
/// stuck shell. Non-unix platforms have no such split — Windows GUI
/// apps inherit a full user PATH — so the capture is unix-only.
#[cfg(unix)]
async fn capture_login_shell_path() -> Option<String> {
    let shell = std::env::var("SHELL")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| {
            if cfg!(target_os = "macos") {
                "/bin/zsh".to_string() // macOS default since Catalina
            } else {
                "/bin/sh".to_string()
            }
        });
    let fut = tokio::process::Command::new(shell)
        .args(["-l", "-i", "-c", CAPTURE_SCRIPT])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true)
        .output();
    match tokio::time::timeout(CAPTURE_TIMEOUT, fut).await {
        Ok(Ok(out)) if out.status.success() => parse_capture(&String::from_utf8_lossy(&out.stdout)),
        _ => None,
    }
}

#[cfg(not(unix))]
async fn capture_login_shell_path() -> Option<String> {
    None
}

/// The effective PATH for cli resolution and agent spawns: login-shell
/// capture merged over the process PATH. In dev the two are near-equal;
/// in production the capture is the only complete one. A failed capture
/// degrades to the process PATH alone — exactly the pre-capture
/// behavior, so the fallback never regresses anything.
pub(crate) async fn effective_path() -> String {
    merge_paths(
        capture_login_shell_path().await.as_deref(),
        std::env::var_os("PATH").as_deref(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn parse_capture_extracts_between_markers() {
        let stdout = format!("noise line\n\n{MARK_BEGIN}/a/bin:/usr/bin{MARK_END}\nmore noise");
        assert_eq!(parse_capture(&stdout).as_deref(), Some("/a/bin:/usr/bin"));
    }

    #[cfg(unix)]
    #[test]
    fn parse_capture_ignores_noise_glued_before_marker() {
        // rc output without a trailing newline glues onto the printf's
        // leading `\n` — the marker still starts its own line's tail.
        let stdout = format!("Now using node v26{MARK_BEGIN}/x{MARK_END}\n");
        assert_eq!(parse_capture(&stdout).as_deref(), Some("/x"));
    }

    #[cfg(unix)]
    #[test]
    fn parse_capture_rejects_missing_empty_and_multiline() {
        assert_eq!(parse_capture("no markers at all"), None);
        assert_eq!(parse_capture(&format!("{MARK_BEGIN}{MARK_END}")), None);
        assert_eq!(
            parse_capture(&format!("{MARK_BEGIN}/a\n/b{MARK_END}")),
            None
        );
        assert_eq!(parse_capture(&format!("{MARK_END}/a{MARK_BEGIN}")), None);
    }

    fn joined_paths(paths: &[&str]) -> std::ffi::OsString {
        std::env::join_paths(paths.iter().map(std::path::PathBuf::from)).unwrap()
    }

    #[test]
    fn merge_paths_prefers_capture_and_dedups() {
        let captured = joined_paths(&["/u/bin", "/opt/homebrew/bin", "/usr/bin"]);
        let process = joined_paths(&["/usr/bin", "/bin", "/u/bin"]);
        let merged = merge_paths(captured.to_str(), Some(process.as_os_str()));
        let dirs: Vec<_> = std::env::split_paths(OsStr::new(&merged)).collect();
        assert_eq!(
            dirs,
            vec![
                std::path::PathBuf::from("/u/bin"),
                std::path::PathBuf::from("/opt/homebrew/bin"),
                std::path::PathBuf::from("/usr/bin"),
                std::path::PathBuf::from("/bin"),
            ]
        );
    }

    #[test]
    fn merge_paths_falls_back_to_process_path() {
        let process = joined_paths(&["/usr/bin", "/bin"]);
        let merged = merge_paths(None, Some(process.as_os_str()));
        let dirs: Vec<_> = std::env::split_paths(OsStr::new(&merged)).collect();
        assert_eq!(
            dirs,
            vec![
                std::path::PathBuf::from("/usr/bin"),
                std::path::PathBuf::from("/bin"),
            ]
        );
    }

    #[cfg(unix)]
    #[test]
    fn parse_capture_accepts_real_zsh_shape() {
        // The exact payload shape the probe emits — the printf's own
        // leading newline means the marker line never shares with noise.
        let stdout = format!(
            "Now using node v26.13.1 (npm v11.20.0)\n\n{MARK_BEGIN}/opt/homebrew/bin:/usr/bin{MARK_END}\n"
        );
        assert_eq!(
            parse_capture(&stdout).as_deref(),
            Some("/opt/homebrew/bin:/usr/bin")
        );
    }
}
