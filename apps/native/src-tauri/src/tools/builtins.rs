//! builtins — the eight starter tools' specs and runners. Each `run`
//! delegates to a pure `fn(&Value) -> Result<ToolOutput,String>` core
//! (ctx only where the OS/plugin needs it) so validation is testable
//! without an AppHandle. Platform variants live in `mod os` below.

use serde_json::{json, Value};

use super::ToolRun;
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

/// `(spec_factory, run)` — CATALOG order = advertise + Settings order.
/// Runs land in Tasks 8–9; stubs error honestly until then (nothing
/// advertises tools to the model until Task 10 anyway).
pub(crate) static CATALOG: &[(fn() -> ToolSpec, ToolRun)] = &[
    (
        || spec(
            "clipboard_read",
            "Read the system clipboard's text content.",
            obj(json!({}), &[]),
        ),
        |_, _| Err("not implemented".into()),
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
        |_, _| Err("not implemented".into()),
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
        |_, _| Err("not implemented".into()),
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
        |_, _| Err("not implemented".into()),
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
        |_, _| Err("not implemented".into()),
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
        |_, _| Err("not implemented".into()),
    ),
    (
        || spec(
            "window_list",
            "List open windows and their owning apps.",
            obj(json!({}), &[]),
        ),
        |_, _| Err("not implemented".into()),
    ),
    (
        || spec(
            "screen_capture",
            "Capture a fresh screenshot of the primary display.",
            obj(json!({}), &[]),
        ),
        |_, _| Err("not implemented".into()),
    ),
];
