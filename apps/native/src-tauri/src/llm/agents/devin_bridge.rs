//! Devin persists its MCP config. Recheck on each actual Devin invocation so
//! a transient failure, changed install path or user disable takes effect.
use std::{path::Path, time::Duration};
use tokio::process::Command;

fn plain_shim(row: &serde_json::Value) -> Option<&Path> {
    let command = Path::new(row.get("command")?.as_str()?);
    (command.is_absolute()
        && command.file_name()? == "marvis_mcp_shim"
        && row == &serde_json::json!({"command":command, "transport":"stdio"}))
        .then_some(command)
}

#[derive(Debug, PartialEq)]
enum Action {
    Add,
    Keep,
    Conflict,
}

fn decide(list: &str, config: &serde_json::Value, shim: &Path) -> Action {
    let row = config.pointer("/mcpServers/marvis");
    for line in list.lines() {
        let mut words = line.split_whitespace();
        match (words.next(), words.next()) {
            (Some("✗"), Some("marvis")) => return Action::Keep,
            (Some("•"), Some("marvis")) => {
                return match row.and_then(plain_shim) {
                    Some(path) if path == shim => Action::Keep,
                    Some(_) => Action::Add,
                    None => Action::Conflict,
                }
            }
            _ => {}
        }
    }
    if row.is_none()
        && (list.trim_start().starts_with("No MCP servers configured")
            || list.trim_start().starts_with("Configured MCP servers"))
    {
        Action::Add
    } else {
        Action::Conflict
    }
}

async fn register(
    mut command: impl FnMut() -> Command,
    file: &Path,
    shim: &Path,
) -> Result<(), &'static str> {
    let list = command()
        .arg("list")
        .output()
        .await
        .map_err(|_| "list spawn failed")?;
    if !list.status.success() {
        return Err("list failed");
    }
    let config = match tokio::fs::read(file).await {
        Ok(bytes) => serde_json::from_slice(&bytes).map_err(|_| "invalid user config")?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => serde_json::json!({}),
        Err(_) => return Err("unreadable user config"),
    };
    match decide(&String::from_utf8_lossy(&list.stdout), &config, shim) {
        Action::Keep => return Ok(()),
        Action::Conflict => return Err("unrecognized or customized registration left unchanged"),
        Action::Add => {}
    }
    // Devin upserts by name. Never remove the existing entry first.
    let result = command()
        .args(["add", "marvis", "--scope", "user", "--"])
        .arg(shim)
        .output()
        .await
        .map_err(|_| "add spawn failed")?;
    if !result.status.success() {
        return Err("add failed");
    }
    Ok(())
}

pub(super) async fn ensure(bin: &Path, shim: &Path, path: Option<&str>, cwd: &Path) {
    let Some(home) = std::env::var_os("HOME").filter(|s| !s.is_empty()) else {
        return;
    };
    let file = Path::new(&home).join(".config/devin/mcp_config.json");
    let command = || {
        let mut cmd = Command::new(bin);
        cmd.current_dir(cwd)
            .kill_on_drop(true)
            .args(["--process-model", "in-process", "mcp"]);
        if let Some(path) = path {
            cmd.env("PATH", path);
        }
        cmd
    };
    match tokio::time::timeout(Duration::from_secs(5), register(command, &file, shim)).await {
        Ok(Ok(())) => {}
        Ok(Err(reason)) => log::warn!("Devin MCP bridge: {reason}"),
        Err(_) => log::warn!("Devin MCP registration timed out"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn registration_preserves_user_choices_and_matches_exact_names() {
        let shim = Path::new("/new path/marvis_mcp_shim");
        let list = "Configured MCP servers\n  • marvis\n";
        assert_eq!(decide(list, &json!({}), shim), Action::Conflict);
        assert_eq!(
            decide("Configured MCP servers\n • marvis-other", &json!({}), shim),
            Action::Add
        );
        assert_eq!(
            decide("No MCP servers configured.", &json!({}), shim),
            Action::Add
        );
        assert_eq!(decide("", &json!({}), shim), Action::Conflict);
        assert_eq!(
            decide("  ✗ marvis (disabled)", &json!({}), shim),
            Action::Keep
        );
        for row in [
            json!({"command":"other","transport":"stdio"}),
            json!({"command":shim,"transport":"stdio","env":{"X":"Y"}}),
        ] {
            assert_eq!(
                decide(list, &json!({"mcpServers":{"marvis":row}}), shim),
                Action::Conflict
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn only_refresh_plain_shim_paths() {
        let config =
            json!({"mcpServers":{"marvis":{"command":"/old/marvis_mcp_shim","transport":"stdio"}}});
        let list = "  • marvis";
        assert_eq!(
            decide(list, &config, Path::new("/old/marvis_mcp_shim")),
            Action::Keep
        );
        assert_eq!(
            decide(list, &config, Path::new("/new path/marvis_mcp_shim")),
            Action::Add
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn retries_after_failure_and_waits_for_add() {
        let home = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        tokio::fs::create_dir(&home).await.unwrap();
        let file = home.join("config.json");
        let shim = Path::new("/new app/marvis_mcp_shim");
        assert!(register(|| Command::new("/missing-devin-cli"), &file, shim)
            .await
            .is_err());
        let fake = || {
            let mut cmd = Command::new("/bin/sh");
            cmd.current_dir(&home).args([
                "-c",
                r#"
                case "$1" in
                    list) echo 'No MCP servers configured.' ;;
                    add) test "$2 $3 $4 $5" = "marvis --scope user --" || exit 1
                         printf '%s' "$6" > registered ;;
                    *) exit 1 ;;
                esac
            "#,
                "mcp",
            ]);
            cmd
        };
        register(fake, &file, shim).await.unwrap();
        assert_eq!(
            tokio::fs::read_to_string(home.join("registered"))
                .await
                .unwrap(),
            shim.to_str().unwrap()
        );
        tokio::fs::remove_dir_all(home).await.unwrap();
    }
}
