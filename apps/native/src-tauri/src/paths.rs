use std::path::PathBuf;

/// `~/.marvis` — the only data root. Created with 0700 on first call.
pub fn root() -> PathBuf {
    let dir = dirs::home_dir().expect("no home dir").join(".marvis");
    if !dir.exists() {
        std::fs::create_dir_all(&dir).expect("create ~/.marvis");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700));
        }
    }
    dir
}

/// `keys.json` — plaintext provider→key map (0600 inside the 0700 root).
/// The retired `keys.enc` was an AES-GCM vault keyed by a Keychain DEK;
/// old installs may still carry one — it is left in place (unreadable
/// without the DEK, harmless) rather than deleted under the user.
pub fn keys_file() -> PathBuf {
    root().join("keys.json")
}

pub fn config_file() -> PathBuf {
    root().join("config.toml")
}

pub fn db_file() -> PathBuf {
    root().join("marvis.db")
}

/// `voiceprint.bin` — the enrolled speaker embedding (little-endian f32
/// vector) that pins the mic channel's speaker 0 to the user.
pub fn voiceprint_file() -> PathBuf {
    root().join("voiceprint.bin")
}

/// Path only — callers create the directory when they need it.
#[allow(dead_code)] // Phase 2 models/ directory
pub fn models_dir() -> PathBuf {
    root().join("models")
}

/// `~/.marvis/models/whisper` — path only; callers create it when needed.
#[allow(dead_code)]
pub fn whisper_dir() -> PathBuf {
    models_dir().join("whisper")
}

/// `~/.marvis/models/whisper/bin` — path only; callers create it when needed.
#[allow(dead_code)]
pub fn whisper_bin_dir() -> PathBuf {
    whisper_dir().join("bin")
}

/// Return the architecture-specific Whisper CLI staged beside the application
/// executable by Tauri's `externalBin` bundle layout (`Contents/MacOS` on macOS).
/// Packaging stages exactly this target-triple name, so discovery cannot select a
/// neighboring architecture's binary. This helper remains platform-neutral and
/// does not inspect the filesystem.
#[allow(dead_code)] // Used by Task 4 after resolving the executable directory.
pub fn bundled_whisper_cli(executable_dir: &std::path::Path) -> PathBuf {
    executable_dir.join(format!(
        "whisper-cli-{}{}",
        whisper_target_triple(),
        EXE_SUFFIX
    ))
}

/// Return the sidecar name emitted by Tauri inside a packaged app.
/// Tauri consumes the target-suffixed staging file and strips that suffix when
/// it copies the external binary beside the application executable —
/// `whisper-cli.exe` on Windows.
#[allow(dead_code)]
pub fn packaged_whisper_cli(executable_dir: &std::path::Path) -> PathBuf {
    executable_dir.join(format!("whisper-cli{EXE_SUFFIX}"))
}

/// `marvis_mcp_shim` beside the application executable — the MCP
/// bridge shim CLIs spawn as their stdio MCP server. One name resolves
/// in both layouts: cargo builds the bin target into `target/debug` in
/// dev (already beside the dev executable), and Tauri's externalBin
/// copy strips the target-triple suffix inside a packaged app, exactly
/// like `packaged_whisper_cli`. Platform-neutral like the whisper
/// helpers; the bridge itself is unix-only.
#[allow(dead_code)] // Task 5 (per-CLI injection) resolves the shim through this.
pub fn bundled_mcp_shim(executable_dir: &std::path::Path) -> PathBuf {
    executable_dir.join(format!("marvis_mcp_shim{EXE_SUFFIX}"))
}

#[cfg(target_os = "windows")]
const EXE_SUFFIX: &str = ".exe";
#[cfg(not(target_os = "windows"))]
const EXE_SUFFIX: &str = "";

#[cfg(target_os = "macos")]
#[allow(dead_code)]
const fn whisper_target_triple() -> &'static str {
    #[cfg(target_arch = "aarch64")]
    {
        "aarch64-apple-darwin"
    }
    #[cfg(target_arch = "x86_64")]
    {
        "x86_64-apple-darwin"
    }
    #[cfg(not(any(target_arch = "aarch64", target_arch = "x86_64")))]
    {
        "unknown-apple-darwin"
    }
}

#[cfg(target_os = "linux")]
#[allow(dead_code)]
const fn whisper_target_triple() -> &'static str {
    #[cfg(target_arch = "aarch64")]
    {
        "aarch64-unknown-linux-gnu"
    }
    #[cfg(target_arch = "x86_64")]
    {
        "x86_64-unknown-linux-gnu"
    }
    #[cfg(not(any(target_arch = "aarch64", target_arch = "x86_64")))]
    {
        "unknown-unknown-linux-gnu"
    }
}

#[cfg(target_os = "windows")]
#[allow(dead_code)]
const fn whisper_target_triple() -> &'static str {
    #[cfg(target_arch = "aarch64")]
    {
        "aarch64-pc-windows-msvc"
    }
    #[cfg(target_arch = "x86_64")]
    {
        "x86_64-pc-windows-msvc"
    }
    #[cfg(not(any(target_arch = "aarch64", target_arch = "x86_64")))]
    {
        "unknown-pc-windows-msvc"
    }
}

#[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "windows")))]
#[allow(dead_code)]
const fn whisper_target_triple() -> &'static str {
    "unknown-unknown-unknown"
}

/// `~/.marvis/models/whisper/models` — path only; callers create it when needed.
#[allow(dead_code)]
pub fn whisper_models_dir() -> PathBuf {
    whisper_dir().join("models")
}

/// `~/.marvis/models/sherpa` — path only; callers create it when needed.
pub fn sherpa_dir() -> PathBuf {
    models_dir().join("sherpa")
}

/// `~/.marvis/models/sherpa/models` — path only; callers create it when needed.
pub fn sherpa_models_dir() -> PathBuf {
    sherpa_dir().join("models")
}

/// `~/.marvis/tmp` — callers create it when they need it.
#[allow(dead_code)]
pub fn audio_tmp_dir() -> PathBuf {
    root().join("tmp")
}

/// `~/.marvis/audios` — retained session recordings (`recording_*.wav`).
/// Path only; callers create the directory when they need it.
pub fn audios_dir() -> PathBuf {
    root().join("audios")
}

/// `~/.marvis/attachments` — managed Ask composer images (normalized
/// JPEGs with generated names). Path only; callers create the
/// directory when they need it.
pub fn attachments_dir() -> PathBuf {
    root().join("attachments")
}

/// `~/.marvis/mcp.sock` — the MCP bridge server's unix domain socket.
/// Stable across restarts so shim invocations never need updating;
/// the parent dir's 0700 mode is the same-user trust boundary (the
/// approval gate, not the socket, is the security boundary).
/// Unix-only like the server itself — Windows has no shim surface.
#[cfg(unix)]
pub fn mcp_sock() -> PathBuf {
    root().join("mcp.sock")
}

/// `~/.marvis/portal_restore_token` — the XDG screencast portal's
/// `PersistMode::ExplicitlyRevoked` token, letting later captures skip
/// the consent dialog. Linux only; not a credential, but it lives under
/// the 0700 root like everything else.
#[cfg(target_os = "linux")]
pub fn portal_token_file() -> PathBuf {
    root().join("portal_restore_token")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_live_under_marvis_root() {
        let root = root();
        assert!(root.ends_with(".marvis"));
        assert_eq!(keys_file(), root.join("keys.json"));
        assert_eq!(config_file(), root.join("config.toml"));
        assert_eq!(db_file(), root.join("marvis.db"));
        assert_eq!(audios_dir(), root.join("audios"));
        let attachments = root.join("attachments");
        let existed = attachments.exists();
        assert_eq!(attachments_dir(), attachments);
        assert_eq!(attachments.exists(), existed);
        // models_dir() must not create the directory eagerly.
        let existed = root.join("models").exists();
        assert_eq!(models_dir(), root.join("models"));
        assert_eq!(root.join("models").exists(), existed);

        let whisper = root.join("models").join("whisper");
        let bin = whisper.join("bin");
        let models = whisper.join("models");
        let tmp = root.join("tmp");
        let existed = [
            whisper.exists(),
            bin.exists(),
            models.exists(),
            tmp.exists(),
        ];
        assert_eq!(whisper_dir(), whisper);
        assert_eq!(whisper_bin_dir(), bin);
        assert_eq!(whisper_models_dir(), models);
        assert_eq!(audio_tmp_dir(), tmp);
        assert_eq!(
            [
                whisper.exists(),
                bin.exists(),
                models.exists(),
                tmp.exists()
            ],
            existed
        );

        let sherpa = root.join("models").join("sherpa");
        let sherpa_models = sherpa.join("models");
        let existed = [sherpa.exists(), sherpa_models.exists()];
        assert_eq!(sherpa_dir(), sherpa);
        assert_eq!(sherpa_models_dir(), sherpa_models);
        assert_eq!([sherpa.exists(), sherpa_models.exists()], existed);
    }

    #[test]
    fn bundled_whisper_cli_is_relative_to_external_bin_dir_and_target_specific() {
        let executable_dir = PathBuf::from("/app/Contents/MacOS");
        let candidate = bundled_whisper_cli(&executable_dir);
        assert_eq!(candidate.parent(), Some(executable_dir.as_path()));
        // Windows sidecars keep the PE `.exe` extension through staging
        // and packaging; every other platform is suffix-free.
        assert_eq!(
            candidate.file_name().unwrap().to_string_lossy(),
            format!("whisper-cli-{}{}", whisper_target_triple(), EXE_SUFFIX)
        );
        assert_eq!(
            packaged_whisper_cli(&executable_dir),
            executable_dir.join(format!("whisper-cli{EXE_SUFFIX}"))
        );
    }

    #[test]
    fn bundled_mcp_shim_is_a_sibling_of_the_executable() {
        // One name in both layouts: cargo's dev bin-target output and
        // Tauri's suffix-stripped externalBin bundle copy.
        let executable_dir = PathBuf::from("/app/Contents/MacOS");
        let candidate = bundled_mcp_shim(&executable_dir);
        assert_eq!(candidate.parent(), Some(executable_dir.as_path()));
        assert_eq!(
            candidate.file_name().unwrap().to_string_lossy(),
            format!("marvis_mcp_shim{EXE_SUFFIX}")
        );
    }

    #[cfg(unix)]
    #[test]
    fn root_has_0700_permissions() {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(root()).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o700);
    }
}
