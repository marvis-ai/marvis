# Direct Agent Images Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Coding-agent CLIs and API providers receive images directly; the `[vision]` provider becomes a lazy fallback invoked only after an explicit image-input rejection, and continuous background screen reads are removed.

**Architecture:** Agents accept `ImageJpeg` at the adapter boundary — Claude gets inline base64 blocks via stream-json stdin, file-based CLIs get private per-run temp files wired through their native flags (`--image`/`--file`/`@file`/`@`-manifest). Screen flow goes raw-frame-first for all providers; the background `ScreenReader` is deleted. The multimodal fallback in `stream.rs` lazily describes current-turn image bytes (attachments + ambient frame) once per run, only after `MultimodalUnsupported`.

**Tech Stack:** Rust (tokio, serde_json, base64), Tauri 2, React/TS webview. Spec: `docs/superpowers/specs/2026-11-28-direct-agent-images-design.md`.

## Global Constraints

- Rust verification: `cargo test` in `apps/native/src-tauri` — must pass after every task.
- Webview tests: `bun test` in `apps/native` (only needed when TS changes — Task 7).
- No comments added or removed except where the plan explicitly shows it; match existing comment style (dense doc-comments explaining WHY).
- Temp image files: dir mode `0700`, file mode `0600`, names `image-N.jpg` inside `marvis-agent-images-<pid>-<nanos>/`, reaped by drop guard on every exit.
- `[image N]` markers number images across the whole serialized conversation in traversal order; extraction must use the identical traversal.
- TDD: every behavior change starts with a failing test.
- Commits: one per task, message style matching `git log` (short imperative subject).
- Do NOT touch `apps/native/src/components/prefs/ProviderCard.tsx` or its test — unrelated uncommitted user changes live there.

---

### Task 1: Image extraction + `[image N]` serialization markers in agents.rs

**Files:**
- Modify: `apps/native/src-tauri/src/llm/agents.rs` (`serialize_conversation` ~line 191, tests at end)

**Interfaces:**
- Produces: `fn extract_images(msgs: &[ChatMessage]) -> Vec<Vec<u8>>` — every `ImageJpeg`'s bytes in conversation order (system messages excluded, same traversal as `serialize_conversation`). Later tasks rely on index `i` of the returned vec corresponding to marker `[image i+1]`.
- Produces: reworked `serialize_conversation` — emits `[image N]` inline in part order. Text-only serialization output must be byte-identical to today.

- [ ] **Step 1: Write the failing tests**

Add to the `#[cfg(test)] mod tests` in `agents.rs`:

```rust
#[test]
fn serialize_conversation_marks_images_in_part_order() {
    let msgs = vec![
        ChatMessage::text(Role::System, "sys"),
        ChatMessage::user_with_images("look at this".into(), vec![vec![1, 2]]),
        ChatMessage::text(Role::Assistant, "nice shot"),
        ChatMessage::user_with_images("and this".into(), vec![vec![3]]),
    ];
    let out = serialize_conversation(&msgs);
    assert_eq!(
        out,
        "User:\nlook at this\n[image 1]\n\nAssistant:\nnice shot\n\nUser:\nand this\n[image 2]"
    );
}

#[test]
fn extract_images_matches_marker_order() {
    let msgs = vec![
        ChatMessage::text(Role::System, "sys"),
        ChatMessage::user_with_images("a".into(), vec![vec![9], vec![8]]),
        ChatMessage::text(Role::User, "plain"),
        ChatMessage::user_with_images("b".into(), vec![vec![7]]),
    ];
    let images = extract_images(&msgs);
    assert_eq!(images, vec![vec![9u8], vec![8u8], vec![7u8]]);
}

#[test]
fn serialize_conversation_text_only_is_unchanged() {
    let msgs = vec![
        ChatMessage::text(Role::System, "sys"),
        ChatMessage::text(Role::User, "first"),
        ChatMessage::text(Role::Assistant, "answer"),
        ChatMessage::text(Role::User, "second"),
    ];
    assert_eq!(
        serialize_conversation(&msgs),
        "User:\nfirst\n\nAssistant:\nanswer\n\nUser:\nsecond"
    );
}
```

Check `ChatMessage::user_with_images` signature in `llm/mod.rs` first — it is `pub fn user_with_images(text: String, images: Vec<Vec<u8>>)`; adjust the test construction if it differs.

- [ ] **Step 2: Run tests to verify they fail**

Run: `cd apps/native/src-tauri && cargo test llm::agents::tests::serialize_conversation_marks 2>&1 | tail -5`
Expected: FAIL — `serialize_conversation` is private/missing markers; `extract_images` doesn't exist (compile error is an acceptable red).

- [ ] **Step 3: Implement**

Replace `serialize_conversation` in `agents.rs` (keep its doc comment, updating the stale "Images never reach this" line to describe markers):

```rust
/// `msgs` → just the visible conversation: `User:`/`Assistant:` blocks,
/// final turn last. Images serialize as `[image N]` markers in part
/// order — N indexes the `extract_images` traversal, so callers can
/// attach the same bytes in the same order.
fn serialize_conversation(msgs: &[ChatMessage]) -> String {
    let mut out = String::new();
    let mut n = 0usize;
    for m in msgs.iter().filter(|m| m.role != Role::System) {
        if !out.is_empty() {
            out.push_str("\n\n");
        }
        match m.role {
            Role::System => {}
            Role::User => out.push_str("User:\n"),
            Role::Assistant => out.push_str("Assistant:\n"),
        }
        let mut first = true;
        for part in &m.content {
            if !first {
                out.push('\n');
            }
            first = false;
            match part {
                ContentPart::Text(t) => out.push_str(t),
                ContentPart::ImageJpeg(_) => {
                    n += 1;
                    out.push_str(&format!("[image {n}]"));
                }
            }
        }
    }
    out
}

/// Every `ImageJpeg` in conversation order — system messages excluded,
/// the identical traversal `serialize_conversation` numbers its
/// `[image N]` markers by, so index `i` here IS marker `N = i + 1`.
fn extract_images(msgs: &[ChatMessage]) -> Vec<Vec<u8>> {
    msgs.iter()
        .filter(|m| m.role != Role::System)
        .flat_map(|m| m.content.iter())
        .filter_map(|p| match p {
            ContentPart::ImageJpeg(bytes) => Some(bytes.clone()),
            _ => None,
        })
        .collect()
}
```

- [ ] **Step 4: Run tests**

Run: `cargo test llm::agents 2>&1 | tail -5`
Expected: PASS (all agents tests, including the pre-existing `image_parts_reject_multimodal_upfront` — it still passes because the rejection isn't removed until Task 2).

- [ ] **Step 5: Commit**

```bash
git add apps/native/src-tauri/src/llm/agents.rs
git commit -m "agents: serialize images as ordered [image N] markers"
```

---

### Task 2: File-agent image transport (temp files, argv, manifest, error mapping)

**Files:**
- Modify: `apps/native/src-tauri/src/llm/agents.rs` (`write_private_file` ~306, `AgentProvider::argv` ~397, `stream_chat_inner` ~518, `map_exit_error` ~761)

**Interfaces:**
- Consumes: `extract_images` (Task 1).
- Produces: `struct ImageArgs<'a> { files: &'a [PathBuf], stream_json_input: bool }` — argv image input bundle; `stream_json_input` is only ever set in Task 3, default `false` now.
- Produces: `async fn write_image_files(images: &[Vec<u8>]) -> Result<(TempDirGuard, Vec<PathBuf>), LlmError>`.
- Produces: `fn image_manifest(files: &[PathBuf]) -> String`.
- Changed signature: `fn argv(&self, prompt_file: Option<&Path>, system: &str, images: &ImageArgs) -> Vec<String>` — existing test callers pass `&ImageArgs::default()`.

- [ ] **Step 1: Write the failing tests**

First, invert the old rejection test for a FILE agent (devin) — replace `image_parts_reject_multimodal_upfront` with:

```rust
#[cfg(unix)]
#[tokio::test]
async fn file_agent_accepts_images_and_reaps_temp_dir() {
    // Fake devin: capture the prompt file, emit one line.
    let dir = std::env::temp_dir().join(format!("marvis-devin-img-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let bin = dir.join("fake-devin");
    let script = format!(
        "#!/bin/sh\nwhile [ \"$#\" -gt 0 ]; do\n  if [ \"$1\" = \"--prompt-file\" ]; then shift; cat \"$1\" > '{0}/captured-prompt'; shift; continue; fi\n  shift\ndone\nprintf 'answer\\n'\n",
        dir.display()
    );
    std::fs::write(&bin, script).unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).unwrap();
    let p = AgentProvider::for_test(&DEVIN_SPEC, bin);

    let image_dirs = || {
        let prefix = format!("marvis-agent-images-{}-", std::process::id());
        std::fs::read_dir(std::env::temp_dir())
            .unwrap()
            .filter_map(|e| e.ok())
            .map(|e| e.file_name())
            .filter(|n| n.to_string_lossy().starts_with(&prefix))
            .collect::<Vec<_>>()
    };
    let before = image_dirs();
    let msgs = vec![ChatMessage::user_with_image("what is this?", vec![1, 2, 3])];
    let reply = p.stream_chat(&msgs, &mut |_| {}).await.unwrap();
    assert_eq!(reply.full, "answer\n");
    let prompt = std::fs::read_to_string(dir.join("captured-prompt")).unwrap();
    assert!(prompt.contains("[image 1]"), "marker missing: {prompt}");
    assert!(prompt.contains("<image_files>"), "manifest missing: {prompt}");
    assert!(prompt.contains("- image 1: @/"), "manifest path missing: {prompt}");
    // Temp dir reaped after the run.
    let leaked: Vec<_> = image_dirs().into_iter().filter(|n| !before.contains(n)).collect();
    assert!(leaked.is_empty(), "image temp dir left behind: {leaked:?}");
    std::fs::remove_dir_all(&dir).unwrap();
}

#[cfg(unix)]
#[tokio::test]
async fn image_temp_files_are_private_and_reaped_on_drop() {
    let (guard, files) = write_image_files(&[vec![1, 2], vec![3]]).await.unwrap();
    assert_eq!(files.len(), 2);
    use std::os::unix::fs::PermissionsExt;
    let root = guard.0.as_ref().unwrap().clone();
    let dir_mode = std::fs::metadata(&root).unwrap().permissions().mode() & 0o777;
    assert_eq!(dir_mode, 0o700);
    for (i, f) in files.iter().enumerate() {
        let mode = std::fs::metadata(f).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600, "image-{} mode", i + 1);
        assert_eq!(f.file_name().unwrap(), format!("image-{}.jpg", i + 1).as_str());
    }
    assert_eq!(std::fs::read(&files[0]).unwrap(), vec![1u8, 2]);
    drop(guard);
    assert!(!root.exists(), "image temp dir must be reaped on drop");
}

#[tokio::test]
async fn claude_still_rejects_images_until_inline_input_lands() {
    let p = AgentProvider::for_test(&CLAUDE_SPEC, "/bin/cat".into());
    let msgs = vec![ChatMessage::user_with_image("see", vec![1, 2])];
    let err = p.stream_chat(&msgs, &mut |_| {}).await.unwrap_err();
    assert!(matches!(err, LlmError::MultimodalUnsupported));
}

#[test]
fn cli_image_rejection_maps_to_multimodal_unsupported() {
    let err = map_exit_error(
        Some(1),
        "Error: this model does not support image input",
        "",
        &CODEX_SPEC,
    );
    assert!(matches!(err, LlmError::MultimodalUnsupported));
    // Unrelated errors stay Cli.
    let err = map_exit_error(Some(1), "boom", "", &CODEX_SPEC);
    assert!(matches!(err, LlmError::Cli(_)));
}

#[test]
fn argv_renders_per_agent_image_transport() {
    let files = vec![
        PathBuf::from("/tmp/marvis-agent-images-x/image-1.jpg"),
        PathBuf::from("/tmp/marvis-agent-images-x/image-2.jpg"),
    ];
    let images = ImageArgs { files: &files, stream_json_input: false };

    let codex = AgentProvider::for_test(&CODEX_SPEC, "/bin/cat".into());
    let args = codex.argv(None, "", &images);
    let pos = args.iter().position(|a| a == "--image").expect("--image missing");
    assert_eq!(
        &args[pos + 1..pos + 3],
        [files[0].to_string_lossy().as_ref(), files[1].to_string_lossy().as_ref()]
    );

    let opencode = AgentProvider::for_test(&OPENCODE_SPEC, "/bin/cat".into());
    let args = opencode.argv(None, "", &images);
    let count = args.iter().filter(|a| a.as_str() == "--file").count();
    assert_eq!(count, 2);
    assert!(args.iter().any(|a| a.contains("image-1.jpg")));

    let pi = AgentProvider::for_test(&PI_SPEC, "/bin/cat".into());
    let args = pi.argv(None, "", &images);
    assert!(args.iter().any(|a| a == "@/tmp/marvis-agent-images-x/image-1.jpg"));
    assert!(args.iter().any(|a| a == "@/tmp/marvis-agent-images-x/image-2.jpg"));

    let gemini = AgentProvider::for_test(&GEMINI_SPEC, "/bin/cat".into());
    let args = gemini.argv(None, "", &images);
    let pos = args.iter().position(|a| a == "--include-directories").expect("include-directories missing");
    assert_eq!(args[pos + 1], "/tmp/marvis-agent-images-x");

    // No images → no transport args at all.
    let none = ImageArgs::default();
    assert!(!codex.argv(None, "", &none).iter().any(|a| a == "--image"));
    assert!(!pi.argv(None, "", &none).iter().any(|a| a.starts_with('@')));
}
```

Also update the pre-existing `argv(None, system)` call sites in the test module (there are ~6, e.g. in `native_system_prompt_channels_render_per_agent`) to `argv(None, system, &ImageArgs::default())`.

- [ ] **Step 2: Run tests to verify they fail**

Run: `cargo test llm::agents 2>&1 | tail -8`
Expected: compile errors / FAIL — `ImageArgs` doesn't exist.

- [ ] **Step 3: Implement**

3a. Refactor the private-file writer next to `write_private_file` (~line 306):

```rust
async fn write_private_bytes(path: &Path, contents: &[u8]) -> std::io::Result<()> {
    let mut options = tokio::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    options.mode(0o600);
    let mut file = options.open(path).await?;
    file.write_all(contents).await
}

async fn write_private_file(path: &Path, contents: &str) -> std::io::Result<()> {
    write_private_bytes(path, contents.as_bytes()).await
}
```

(Delete the old body of `write_private_file`; it becomes the wrapper.)

3b. Add after `temp_dir_path`:

```rust
/// Per-run image temp files: `marvis-agent-images-<pid>-<nanos>/image-N.jpg`
/// (dir 0700, files 0600). The guard is created BEFORE any write so a
/// mid-loop failure still reaps the directory.
async fn write_image_files(images: &[Vec<u8>]) -> Result<(TempDirGuard, Vec<PathBuf>), LlmError> {
    let root = temp_dir_path("images");
    tokio::fs::create_dir(&root)
        .await
        .map_err(|e| LlmError::Cli(format!("image temp dir: {e}")))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&root, std::fs::Permissions::from_mode(0o700));
    }
    let guard = TempDirGuard(Some(root));
    let mut paths = Vec::with_capacity(images.len());
    for (i, bytes) in images.iter().enumerate() {
        let path = guard
            .0
            .as_ref()
            .expect("image temp dir")
            .join(format!("image-{}.jpg", i + 1));
        write_private_bytes(&path, bytes)
            .await
            .map_err(|e| LlmError::Cli(format!("image temp file: {e}")))?;
        paths.push(path);
    }
    Ok((guard, paths))
}

/// The ordered image-file manifest appended to file-agent prompts:
/// correlation glue for the native attachments (codex/opencode/pi),
/// the `@` references gemini's mention processor inlines, and the
/// paths devin reads with its image-capable file tooling.
fn image_manifest(files: &[PathBuf]) -> String {
    let mut out = format!(
        "\n\n<image_files>\nThe user attached {} image(s); [image N] markers in the conversation show where each belongs. Inspect them with your image input capability.\n",
        files.len()
    );
    for (i, f) in files.iter().enumerate() {
        out.push_str(&format!("- image {}: @{}\n", i + 1, f.display()));
    }
    out.push_str("</image_files>");
    out
}

/// argv's image inputs: `files` are the per-run temp paths file
/// agents attach; `stream_json_input` switches claude's stdin to
/// the stream-json event protocol (inline base64 blocks, no files).
#[derive(Default)]
struct ImageArgs<'a> {
    files: &'a [PathBuf],
    stream_json_input: bool,
}
```

3c. Change `argv`'s signature to `fn argv(&self, prompt_file: Option<&Path>, system: &str, images: &ImageArgs) -> Vec<String>` and add per-agent transport inside the match (BEFORE the trailing `args.extend(self.entry.extra_args…)`):

- `"claude"` branch, right after the base five args:
```rust
if images.stream_json_input {
    args.extend(["--input-format".into(), "stream-json".into()]);
}
```
- `"codex"` branch, right after the base `exec/--json/--skip-git-repo-check` args (single `--image` followed by all paths — clap ends the variadic at the next flag):
```rust
if !images.files.is_empty() {
    args.push("--image".into());
    args.extend(images.files.iter().map(|f| f.to_string_lossy().into_owned()));
}
```
- `"opencode"` branch, after the base `run/--format/json`:
```rust
for f in images.files {
    args.extend(["--file".into(), f.to_string_lossy().into_owned()]);
}
```
- `"gemini"` branch, after the base `-p/--output-format/stream-json`:
```rust
if let Some(dir) = images.files.first().and_then(|f| f.parent()) {
    args.extend(["--include-directories".into(), dir.to_string_lossy().into_owned()]);
}
```
- `"pi"` branch, at the END of the branch (positional args):
```rust
for f in images.files {
    args.push(format!("@{}", f.display()));
}
```
- `"devin"` — nothing (manifest only).

Update the argv call in `stream_chat_inner` and every test call site.

3d. Rework the top of `stream_chat_inner`. Replace the rejection block (lines 523-529) and prompt construction with:

```rust
let images = extract_images(msgs);
// Claude's inline stream-json input lands separately — until then it
// keeps the upfront rejection so its fallback stays honest.
if !images.is_empty() && self.spec.bin == "claude" {
    return Err(LlmError::MultimodalUnsupported);
}
let system = system_text(msgs);
let mut prompt = match self.spec.system_prompt {
    SystemPromptDelivery::Embedded => serialize_prompt(msgs),
    _ => serialize_conversation(msgs),
};
// File transports: private per-run temp images, reaped by the guard
// on every exit. The manifest correlates `[image N]` markers with
// the files (and carries gemini's @-refs / devin's read paths).
let mut image_files: Vec<PathBuf> = Vec::new();
let image_guard = if images.is_empty() {
    TempDirGuard(None)
} else {
    let (guard, files) = write_image_files(&images).await?;
    prompt.push_str(&image_manifest(&files));
    image_files = files;
    guard
};
```

The existing prompt-file/system-file/opencode-workspace setup follows unchanged (it already operates on `prompt`/`system`). The argv call becomes:

```rust
cmd.args(self.argv(
    prompt_file.0.as_deref(),
    &system,
    &ImageArgs { files: &image_files, stream_json_input: false },
))
```

`image_guard` must remain alive until after `child.wait()` — it does, as a function-scope local (drop order is fine: guards declared before `child` drop after it).

3e. Add the error mapping in `map_exit_error`, after the auth check:

```rust
/// stderr/stdout substrings meaning "the model can't take image
/// input" — mapped to `MultimodalUnsupported` so the ask chain's
/// lazy vision fallback retries text-only. A false positive degrades
/// to the pre-direct-images behavior (describe + text retry), never
/// to a lost answer.
const IMAGE_UNSUPPORTED_PATTERNS: &[&str] = &[
    "does not support image",
    "image input is not supported",
    "images are not supported",
    "does not support images",
    "no image input",
    "multimodal is not supported",
];
```

In `map_exit_error` after the auth-pattern block:

```rust
if IMAGE_UNSUPPORTED_PATTERNS.iter().any(|p| hay.contains(p)) {
    return LlmError::MultimodalUnsupported;
}
```

- [ ] **Step 4: Run tests**

Run: `cargo test llm::agents 2>&1 | tail -8`
Expected: PASS. Then full suite: `cargo test 2>&1 | tail -5` — PASS.

- [ ] **Step 5: Verify opencode `--file` image behavior manually (one-off)**

Run: `opencode run --help 2>&1 | grep -A1 -- '--file'` — confirm the flag exists. The v2 docs say image files become image media parts when the model supports them; the silent-text-degradation caveat is documented in the spec and needs no code.

- [ ] **Step 6: Commit**

```bash
git add apps/native/src-tauri/src/llm/agents.rs
git commit -m "agents: attach images to file-based CLIs via per-run temp files"
```

---

### Task 3: Claude inline stream-json image input

**Files:**
- Modify: `apps/native/src-tauri/src/llm/agents.rs` (`stream_chat_inner`, new builder, tests)

**Interfaces:**
- Consumes: `ImageArgs.stream_json_input` (Task 2), `extract_images` (Task 1).
- Produces: `fn claude_image_input(msgs: &[ChatMessage]) -> String` — one NDJSON user event, text/image blocks interleaved in part order.

- [ ] **Step 1: Write the failing tests**

```rust
#[test]
fn claude_image_input_interleaves_text_and_image_blocks() {
    let msgs = vec![
        ChatMessage::text(Role::System, "sys"),
        ChatMessage::user_with_images("what is this?".into(), vec![vec![1, 2, 3]]),
    ];
    let line = claude_image_input(&msgs);
    assert!(line.ends_with('\n'));
    let v: Value = serde_json::from_str(line.trim_end()).unwrap();
    assert_eq!(v["type"], "user");
    assert_eq!(v["message"]["role"], "user");
    let content = v["message"]["content"].as_array().unwrap();
    let types: Vec<&str> = content.iter().map(|b| b["type"].as_str().unwrap()).collect();
    assert_eq!(types, ["text", "image"]);
    assert!(content[0]["text"].as_str().unwrap().contains("User:\nwhat is this?"));
    assert_eq!(content[1]["source"]["type"], "base64");
    assert_eq!(content[1]["source"]["media_type"], "image/jpeg");
    use base64::{engine::general_purpose::STANDARD as B64, Engine as _};
    let bytes = B64.decode(content[1]["source"]["data"].as_str().unwrap()).unwrap();
    assert_eq!(bytes, vec![1u8, 2, 3]);
}

#[cfg(unix)]
#[tokio::test]
async fn claude_image_run_uses_stream_json_stdin_without_temp_files() {
    let dir = std::env::temp_dir().join(format!("marvis-claude-img-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let bin = dir.join("fake-claude");
    std::fs::write(
        &bin,
        "#!/bin/sh\nprintf '%s\\n' \"$@\" > captured-args\ncat > captured-stdin\nprintf '%s\\n' '{\"type\":\"result\",\"subtype\":\"success\",\"is_error\":false,\"result\":\"ok\",\"usage\":{}}'\n",
    )
    .unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).unwrap();
    let p = AgentProvider {
        workdir: dir.to_string_lossy().to_string(),
        ..AgentProvider::for_test(&CLAUDE_SPEC, bin)
    };
    let image_dirs = || {
        let prefix = format!("marvis-agent-images-{}-", std::process::id());
        std::fs::read_dir(std::env::temp_dir())
            .unwrap()
            .filter_map(|e| e.ok())
            .map(|e| e.file_name())
            .filter(|n| n.to_string_lossy().starts_with(&prefix))
            .count()
    };
    let before = image_dirs();
    let msgs = vec![
        ChatMessage::text(Role::System, "sys"),
        ChatMessage::user_with_image("what color?", vec![9, 9]),
    ];
    let reply = p.stream_chat(&msgs, &mut |_| {}).await.unwrap();
    assert_eq!(reply.full, "ok");
    let args = std::fs::read_to_string(dir.join("captured-args")).unwrap();
    assert!(args.contains("--input-format"), "argv: {args}");
    assert!(args.contains("stream-json"));
    let stdin = std::fs::read_to_string(dir.join("captured-stdin")).unwrap();
    let v: Value = serde_json::from_str(stdin.trim()).unwrap();
    assert_eq!(v["type"], "user");
    assert!(v["message"]["content"].as_array().unwrap().iter().any(|b| b["type"] == "image"));
    assert_eq!(image_dirs(), before, "claude must not write image temp files");
    std::fs::remove_dir_all(&dir).unwrap();
}
```

Delete `claude_still_rejects_images_until_inline_input_lands` (Task 2 placeholder) as part of this change.

- [ ] **Step 2: Run tests to verify they fail**

Run: `cargo test llm::agents 2>&1 | tail -5`
Expected: compile error — `claude_image_input` doesn't exist.

- [ ] **Step 3: Implement**

3a. Add the builder near `serialize_conversation`:

```rust
/// Claude's stream-json stdin: ONE user event whose content blocks
/// interleave the serialized transcript with base64 JPEG image blocks
/// in exact part order — positions are precise, so no `[image N]`
/// markers are needed. Ends with a newline (NDJSON); EOF after the
/// line starts the run.
fn claude_image_input(msgs: &[ChatMessage]) -> String {
    use base64::{engine::general_purpose::STANDARD as B64, Engine as _};
    let mut blocks: Vec<Value> = Vec::new();
    let mut text = String::new();
    macro_rules! flush_text {
        () => {
            if !text.is_empty() {
                blocks.push(serde_json::json!({"type": "text", "text": std::mem::take(&mut text)}));
            }
        };
    }
    for m in msgs.iter().filter(|m| m.role != Role::System) {
        match m.role {
            Role::System => {}
            Role::User => text.push_str("User:\n"),
            Role::Assistant => text.push_str("Assistant:\n"),
        }
        for part in &m.content {
            match part {
                ContentPart::Text(t) => {
                    text.push_str(t);
                    text.push('\n');
                }
                ContentPart::ImageJpeg(bytes) => {
                    flush_text!();
                    blocks.push(serde_json::json!({
                        "type": "image",
                        "source": {
                            "type": "base64",
                            "media_type": "image/jpeg",
                            "data": B64.encode(bytes),
                        }
                    }));
                }
            }
        }
        text.push('\n');
    }
    flush_text!();
    let event = serde_json::json!({
        "type": "user",
        "message": {"role": "user", "content": blocks},
    });
    format!("{event}\n")
}
```

3b. In `stream_chat_inner`, replace the claude rejection and prompt selection:

```rust
let images = extract_images(msgs);
let system = system_text(msgs);
// Claude takes images inline as stream-json blocks — no temp files;
// every other agent uses the file transport below.
let claude_inline = self.spec.bin == "claude" && !images.is_empty();
let mut prompt = if claude_inline {
    claude_image_input(msgs)
} else {
    match self.spec.system_prompt {
        SystemPromptDelivery::Embedded => serialize_prompt(msgs),
        _ => serialize_conversation(msgs),
    }
};
```

The file-transport guard condition becomes `if images.is_empty() || claude_inline` (TempDirGuard(None) in those cases). The argv call passes `stream_json_input: claude_inline`.

- [ ] **Step 4: Run tests**

Run: `cargo test 2>&1 | tail -5`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add apps/native/src-tauri/src/llm/agents.rs
git commit -m "agents: inline claude images as stream-json content blocks"
```

---

### Task 4: resolve_screen raw-frame-first + screen-text chain removal

**Files:**
- Modify: `apps/native/src-tauri/src/ask/screen.rs` (full rewrite of truth table)
- Modify: `apps/native/src-tauri/src/ask/pipeline.rs` (`resolve_screen` call ~410, destructure ~424)
- Modify: `apps/native/src-tauri/src/ask/stream.rs` (drop `screen` param from `stream_candidate`/`build_messages`)
- Modify: `apps/native/src-tauri/src/prompts.rs` (`live_user_prompt` ~54, drop `screen` param)
- Modify: `apps/native/src-tauri/src/ask/mod.rs` (ScreenInput construction ~835)
- Modify: `apps/native/src-tauri/src/ask/tests.rs` (helpers + truth-table region ~4274-4498 + mechanical call-site updates)

**Interfaces:**
- Produces: `resolve_screen(input: &ScreenInput<'_>, emit) -> Result<Option<Frame>, String>` — no `vision` param, no `ScreenMaterial` enum (deleted), no cache.
- Produces: `ScreenInput` WITHOUT `reader`/`read_interval_secs` fields.
- Produces: `live_user_prompt(request, history, attached)` — 3 params; `<screen_context>` block support deleted (nothing produces it anymore).
- Produces: `build_messages`/`stream_candidate` without the `screen` parameter.
- Note: `send_chain` still takes `vision` — the fallback uses it (Task 6).

- [ ] **Step 1: Rewrite the truth-table tests (red)**

In `ask/tests.rs`, replace the whole truth-table test region (currently `recording_on_with_vision_uses_cached_context` through `recording_off_shot_failure_without_permission_warns_ui`, roughly lines 4270-4498) with:

```rust
#[tokio::test]
async fn recording_on_ambient_attaches_ring_frame() {
    let ring = Mutex::new(RingBuffer::new(4, 1 << 20));
    ring.lock().push(test_frame());
    let mut i = input(&ring);
    i.capture_running = true;
    let (events, emit) = recorder();
    let r = resolve_screen(&i, &emit).await.unwrap();
    assert!(matches!(r, Some(f) if f.jpeg == vec![1, 2, 3]));
    assert!(events.lock().is_empty());
}

#[tokio::test]
async fn recording_on_explicit_empty_ring_errors() {
    let ring = Mutex::new(RingBuffer::new(4, 1 << 20));
    let mut i = input(&ring);
    i.capture_running = true;
    i.explicit = true;
    let (_events, emit) = recorder();
    let err = resolve_screen(&i, &emit).await.unwrap_err();
    assert!(err.contains("No screen material"));
}

#[tokio::test]
async fn recording_on_ambient_empty_ring_is_none() {
    let ring = Mutex::new(RingBuffer::new(4, 1 << 20));
    let mut i = input(&ring);
    i.capture_running = true;
    let (_events, emit) = recorder();
    assert!(resolve_screen(&i, &emit).await.unwrap().is_none());
}

#[tokio::test]
async fn recording_on_revoked_permission_drops_frame_and_warns() {
    let ring = Mutex::new(RingBuffer::new(4, 1 << 20));
    ring.lock().push(test_frame());
    let mut i = input(&ring);
    i.capture_running = true;
    i.screen_permission = || false;
    let (events, emit) = recorder();
    assert!(resolve_screen(&i, &emit).await.unwrap().is_none());
    assert!(events.lock().iter().any(|(n, _)| n == "capture:permission-needed"));
}

#[tokio::test]
async fn recording_off_no_intent_is_text_only() {
    let ring = Mutex::new(RingBuffer::new(4, 1 << 20));
    let i = input(&ring);
    let (_events, emit) = recorder();
    assert!(resolve_screen(&i, &emit).await.unwrap().is_none());
}

#[tokio::test]
async fn recording_off_intent_shot_returns_the_frame() {
    let ring = Mutex::new(RingBuffer::new(4, 1 << 20));
    let i = input_with_frame(&ring);
    let (_events, emit) = recorder();
    let r = resolve_screen(&i, &emit).await.unwrap();
    assert!(r.is_some());
}

#[tokio::test]
async fn recording_off_shot_failure_errors() {
    let ring = Mutex::new(RingBuffer::new(4, 1 << 20));
    let mut i = input_with_frame(&ring);
    i.shot = || Ok(None);
    let (_events, emit) = recorder();
    assert!(resolve_screen(&i, &emit).await.is_err());
}

#[tokio::test]
async fn recording_off_shot_failure_without_permission_warns_ui() {
    let ring = Mutex::new(RingBuffer::new(4, 1 << 20));
    let mut i = input_with_frame(&ring);
    i.shot = || Ok(None);
    i.screen_permission = || false;
    let (events, emit) = recorder();
    assert!(resolve_screen(&i, &emit).await.is_err());
    assert!(events.lock().iter().any(|(n, _)| n == "capture:permission-needed"));
}
```

Check how the existing tests in that region invoke `resolve_screen` — they currently pass a vision candidate as the middle argument; the new signature drops it. Match the module's `recorder()`/event-tuple shape exactly (look at neighboring tests).

Update the two helpers:

```rust
fn input(ring: &Mutex<RingBuffer>) -> ScreenInput<'_> {
    ScreenInput {
        ring,
        capture_running: false,
        needs_screen: false,
        explicit: false,
        screen_permission: || true,
        shot: || Ok(Some(test_frame())),
    }
}

fn input_with_frame(ring: &Mutex<RingBuffer>) -> ScreenInput<'_> {
    let mut i = input(ring);
    i.needs_screen = true;
    i.explicit = true;
    i
}
```

- [ ] **Step 2: Mechanical call-site updates in ask/tests.rs**

Every `send_chain` test constructs `input(&reader, &ring)` or `input_with_frame(&reader, &ring)` after a `let reader = screen_read::ScreenReader::new();` line. Run:

```bash
cd apps/native/src-tauri
sed -i '' 's/input(&reader, &ring)/input(\&ring)/g; s/input_with_frame(&reader, &ring)/input_with_frame(\&ring)/g' src/ask/tests.rs
sed -i '' '/^[[:space:]]*let reader = screen_read::ScreenReader::new();$/d' src/ask/tests.rs
```

- [ ] **Step 3: Run to verify red**

Run: `cargo test 2>&1 | grep -E "^error" | head -20`
Expected: compile errors — `resolve_screen` signature, `ScreenInput` fields, `stream_candidate`/`build_messages` arity, `live_user_prompt` arity in prompts.rs tests.

- [ ] **Step 4: Implement**

4a. Rewrite `ask/screen.rs` — delete `ScreenMaterial`, `unix_now`, and the cache logic:

```rust
use super::*;

/// Everything `resolve_screen` needs — bundled so `send_chain` keeps
/// one param instead of seven. No `AppHandle`: side-effects are injected
/// seams so the truth table is unit-testable.
pub(crate) struct ScreenInput<'a> {
    pub ring: &'a Mutex<RingBuffer>,
    /// `state.capture` is live — ring frames are fresh.
    pub capture_running: bool,
    /// `with_screen`/`screen_required`/intent — the user asked about
    /// the screen: no material at all errors rather than answering blind.
    pub explicit: bool,
    /// explicit || capture_running — the OFF branch's shot gate.
    pub needs_screen: bool,
    /// `crate::permissions::screen_status` in prod; stubbed in tests.
    pub screen_permission: fn() -> bool,
    /// `crate::capture::shot_fullscreen` in prod; stubbed in tests.
    pub shot: fn() -> anyhow::Result<Option<Frame>>,
}

/// The screen-material truth table, raw-frame-first: recording ON →
/// the newest ring frame for explicit AND ambient asks (the answering
/// model reads images directly; the vision fallback is a lazy
/// post-rejection path, never a pre-read); OFF + intent → one-shot
/// frame; OFF + no intent → None. `Err` = required capture failed →
/// ask:error. `emit` is the ask task's gen-guarded sender — reused
/// for the `capture:permission-needed` broadcast.
pub(crate) async fn resolve_screen(
    input: &ScreenInput<'_>,
    emit: &(dyn Fn(&str, serde_json::Value) + Send + Sync),
) -> Result<Option<Frame>, String> {
    if input.capture_running {
        // Permission revoked mid-session → drop the stale frame and
        // warn the UI.
        let frame = input.ring.lock().latest();
        let material = if frame.is_some() && !(input.screen_permission)() {
            emit(
                "capture:permission-needed",
                json!({ "permission": "screen" }),
            );
            None
        } else {
            frame
        };
        // An explicit screen ask must never answer blind. Ambient asks
        // still get Ok(None) → plain text.
        if material.is_none() && input.explicit {
            return Err("No screen material captured — check screen permission".into());
        }
        return Ok(material);
    }
    if !input.needs_screen {
        return Ok(None);
    }
    // One-shot: SCScreenshotManager is a sync Cocoa call — keep it off
    // the async executor.
    let frame = match tokio::task::spawn_blocking(input.shot).await {
        Ok(Ok(Some(f))) => f,
        Ok(Ok(None)) | Ok(Err(_)) | Err(_) => {
            if !(input.screen_permission)() {
                emit(
                    "capture:permission-needed",
                    json!({ "permission": "screen" }),
                );
            }
            return Err("Screenshot failed — check screen permission".into());
        }
    };
    log::info!(
        "screen_read: one-shot screenshot — {}x{}, {}B jpeg",
        frame.width,
        frame.height,
        frame.jpeg.len()
    );
    Ok(Some(frame))
}
```

4b. `pipeline.rs`: the call becomes `resolve_screen(screen_input, emit).await` and the destructure:

```rust
let (frame, shot) = match resolved {
    Some(f) if screen_input.explicit => (None, Some(f)),
    Some(f) => (Some(f), None),
    None => (None, None),
};
```

Delete `screen` from the `stream_candidate` call (the `screen.as_deref()` argument).

4c. `stream.rs`: remove the `screen: Option<&str>` parameter from `stream_candidate` and `build_messages`, and the `screen` argument to `live_user_prompt` inside `build_messages`. Update the doc comments that mention `<screen_context>` (the build_messages comment block) — the description now reads that images ride as bytes. In the two retry paths inside `stream_candidate`, drop the `screen` argument from the retry `build_messages` calls (keep them otherwise unchanged — Task 6 reworks the logic).

4d. `prompts.rs`: `live_user_prompt` loses the `screen` param:

```rust
pub fn live_user_prompt(request: &str, history: &str, attached: Option<&str>) -> String {
    let mut prompt = request.to_string();
    if !history.trim().is_empty() {
        prompt.push_str("\n\n");
        prompt.push_str(&data_block("meeting_context", history));
    }
    if let Some(attached) = attached.filter(|s| !s.trim().is_empty()) {
        prompt.push_str("\n\n");
        prompt.push_str(&data_block("attached_images", attached));
    }
    prompt
}
```

Update its doc comment (drop the `<screen_context>` clause) and its tests in the same file (lines ~201-226 — remove `screen`-related assertions and fix arities; the `live_user_prompt_omits_empty_context_blocks` test drops the `Some("  ")`/screen-position argument).

4e. `ask/mod.rs` (~line 835): the `ScreenInput` construction drops `reader`/`read_interval_secs`; delete the now-unused `let read_interval_secs = …` and `let reader = …` lines (keep `ring`).

4f. Fix remaining compile errors in `ask/tests.rs`: a few tests reference `resolve_screen`'s old vision argument or seed the cache — the truth-table rewrite (Step 1) replaced those; if stragglers remain, port them to the new signature (no vision arg). Also check `grep -n "screen_read::" src/ask/tests.rs` — remaining uses should be none after Task 5, but `ScreenReader` construction is already gone after Step 2.

- [ ] **Step 5: Run tests**

Run: `cargo test 2>&1 | tail -5`
Expected: PASS. If the truth-table tests fail, compare against the implementation — the new contract is exactly the truth table in the tests.

- [ ] **Step 6: Commit**

```bash
git add apps/native/src-tauri/src/ask apps/native/src-tauri/src/prompts.rs
git commit -m "ask: raw-frame-first screen resolution, drop screen-context text chain"
```

---

### Task 5: ScreenReader machinery removal + read_interval_secs pref removal

**Files:**
- Modify: `apps/native/src-tauri/src/capture_control.rs` (reader feed ~110-114, describer wiring ~131-166, stop ~200, fps/read_interval fetch ~86-89)
- Modify: `apps/native/src-tauri/src/state.rs` (field ~57, deps ~130, construction ~189)
- Modify: `apps/native/src-tauri/src/lib.rs` (construction ~207)
- Modify: `apps/native/src-tauri/src/ask/mod.rs` (`Deps.reader` ~210)
- Modify: `apps/native/src-tauri/src/screen_read.rs` (prune to intent + describe_images)
- Modify: `apps/native/src-tauri/src/config/prefs.rs` (`read_interval_secs` ~148-155, 191-193, 205)
- Modify: `apps/native/src-tauri/src/config/mod.rs` (normalization ~161)
- Modify: `apps/native/src-tauri/src/config/tests.rs` (`recording_read_interval_defaults_and_sets` ~511)
- Modify: `apps/native/src-tauri/src/commands/config.rs` (doc comment ~18)
- Modify: `apps/native/src/lib/commands.ts` (doc comment ~878)

**Interfaces:**
- Consumes: Task 4 removed the reader's only cache consumer — this task deletes the machinery.
- Produces: nothing new; `screen_read` keeps `looks_like_screen_intent` and `describe_images` exactly as they are.

- [ ] **Step 1: Prune screen_read.rs**

Delete: `ScreenContext`, `describe_screen`, `Describer`, `ScreenReader` (impl + struct), the `SETTLE` const, the entire `mod reader_tests`. Keep: `INTENT_KEYWORDS`, `looks_like_screen_intent`, `describe_images`, `mod tests` (intent tests). Update the module doc comment:

```rust
//! Screen reading: intent detection plus the vision-model describe
//! call the ask chain's lazy multimodal fallback uses after a provider
//! rejects image input.
```

Remove now-unused imports (`AtomicBool`/`AtomicU64`/`Ordering`, `Arc` if unused, `futures_util`, `Notify`, `time`/`Instant`, `Frame` if unused, `screen_prompt` — check: `describe_images` uses `attachment_prompt` only). Compile-driven: delete what rustc flags.

- [ ] **Step 2: capture_control.rs**

- In `start_capture_with_resolver`: replace the `(fps, read_interval_secs)` fetch with just `let fps = state.config.lock().recording.fps;`; delete the `let reader = Arc::clone(&state.screen_reader);` line and change the callback to only `ring.lock().push(frame)`; delete the entire background-reader block (the `if state.capture.lock()…is_running` block that builds `describe` and calls `state.screen_reader.start(...)`). Update the function doc comment: drop "feeds the screen reader ahead of the ring" → the callback feeds the ring only.
- In `stop_capture`: delete `state.screen_reader.stop();`.

- [ ] **Step 3: state.rs / lib.rs / ask/mod.rs**

- `state.rs`: delete the `screen_reader` field, its construction in both places (~line 189 and the `Default`/`new`), and the `reader: Arc::clone(&self.screen_reader)` line in `deps()`; fix the deps doc comment.
- `lib.rs` ~207: delete the `screen_reader:` field initialization.
- `ask/mod.rs`: delete `pub reader: Arc<screen_read::ScreenReader>` from `Deps` and its doc line.

- [ ] **Step 4: prefs + config**

- `prefs.rs`: delete the `recording.read_interval_secs` arm in `apply_recording_config` (~148-156), the field + doc on `RecordingPrefs`, and the `read_interval_secs: 3` default line. Update the `[vision]` doc comment on `VisionPrefs` (lines 224-231) to the fallback framing:

```rust
/// The fallback image describer (`[vision]`): when `provider` names one
/// of the vision-capable providers (`ProviderKind::is_vision`) and an
/// answering provider rejects image input, the run's images go to this
/// model ONCE — the reply is a text description the chat candidate's
/// text-only retry answers over. It never pre-reads the screen. Keys
/// and `compat.base_url` are shared with the matching provider row;
/// `providers.order`/`disabled` don't apply here — this pick is
/// independent of the chain. `""` = off: a multimodal rejection fails
/// over to the next candidate instead.
```

- `config/mod.rs` ~161: delete the `read_interval_secs` normalization line.
- `config/tests.rs`: delete `recording_read_interval_defaults_and_sets`.
- `commands/config.rs` doc (~line 18): remove the `recording.read_interval_secs` mention.
- `apps/native/src/lib/commands.ts` (~line 878): remove the `recording.read_interval_secs` mention from the `configSet` doc comment.

- [ ] **Step 5: Run tests**

Run: `cargo test 2>&1 | tail -5`
Expected: PASS — compile errors point at any missed reference; fix by completing the removal. Note: serde ignores the stale key in existing user config files (no `deny_unknown_fields`), so no migration is needed; `config_set` for the key now returns the unknown-key error, which is the spec'd behavior.

- [ ] **Step 6: Commit**

```bash
git add apps/native/src-tauri/src apps/native/src/lib/commands.ts
git commit -m "capture: remove the background screen reader and read-interval pref"
```

---

### Task 6: Lazy fallback describes the ambient frame

**Files:**
- Modify: `apps/native/src-tauri/src/ask/stream.rs` (`stream_candidate` retry logic ~141-187)
- Modify: `apps/native/src-tauri/src/ask/tests.rs` (multimodal tests)

**Interfaces:**
- Consumes: final `build_messages`/`stream_candidate` signatures from Task 4.
- Produces: retry contract — ANY current-turn image bytes (attachments + ambient frame, in that order) trigger one `describe`; history-only images retry markers-only with no describe (unchanged).

- [ ] **Step 1: Write the failing tests**

Add to `ask/tests.rs` near the existing multimodal tests (mirror their `MockProvider`/`Behavior`/`candidate`/`recorder` harness exactly — see `send_chain_multimodal_rejection_describes_attachments_via_vision` ~line 2547):

```rust
/// The ambient frame joins the lazy describe: a text-only rejection
/// with recording on sends BOTH the attachments and the frame to the
/// vision reader in one call — the retry answers over the description
/// instead of dropping the screen.
#[tokio::test]
async fn multimodal_rejection_describes_frame_and_attachments_together() {
    let dir = tmp_dir();
    let db = Db::at(dir.join("marvis.db")).unwrap();
    let att_root = dir.join("attachments");
    let vision = MockProvider::new(vec![Behavior::Tokens(vec!["a terminal".into()])]);
    let chat = MockProvider::new(vec![
        Behavior::Fail(LlmError::MultimodalUnsupported),
        Behavior::Tokens(vec!["answer".into()]),
    ]);
    let vision_calls = vision.calls();
    let chat_calls = chat.calls();
    let (_events, emit) = recorder();
    let ring = Mutex::new(RingBuffer::new(4, 1 << 20));
    ring.lock().push(test_frame());
    let mut input = input(&ring);
    input.capture_running = true;
    let cancel = CancellationToken::new();

    let full = send_chain(
        vec![candidate("openai", chat)],
        Some(candidate("gemini", vision)),
        &db,
        &emit,
        &input,
        &cancel,
        ChainOpts {
            text: "what broke?",
            language: "en",
            attachments: vec![AskAttachmentInput {
                name: "shot.png".into(),
                jpeg_base64: jpeg_b64(),
            }],
            attachments_root: Some(&att_root),
            ..ChainOpts::default()
        },
    )
    .await
    .unwrap();
    assert_eq!(full, "answer");

    // One vision read; images in order — attachment(s) first, frame last.
    let vcalls = vision_calls.lock();
    assert_eq!(vcalls.len(), 1);
    let vimages: Vec<&Vec<u8>> = vcalls[0][0]
        .content
        .iter()
        .filter_map(|p| match p {
            ContentPart::ImageJpeg(b) => Some(b),
            _ => None,
        })
        .collect();
    assert_eq!(vimages.len(), 2);
    assert_eq!(vimages[1], &vec![1u8, 2, 3]); // test_frame's jpeg
    drop(vcalls);

    // The retry carries no image bytes and includes the description.
    let ccalls = chat_calls.lock();
    assert_eq!(ccalls.len(), 2);
    let retry = &ccalls[1][1];
    assert!(!has_image(retry));
    let text = match &retry.content[0] {
        ContentPart::Text(t) => t.clone(),
        _ => panic!("retry must start with text"),
    };
    assert!(text.contains("<attached_images>"));
    let _ = std::fs::remove_dir_all(&dir);
}

/// The direct-first contract: a candidate that ACCEPTS the images
/// answers without the vision reader ever firing — zero describe
/// calls for the whole run.
#[tokio::test]
async fn successful_direct_image_answer_never_calls_vision() {
    let dir = tmp_dir();
    let db = Db::at(dir.join("marvis.db")).unwrap();
    let att_root = dir.join("attachments");
    let vision = MockProvider::new(vec![Behavior::Tokens(vec!["unused".into()])]);
    let chat = MockProvider::new(vec![Behavior::Tokens(vec!["read it myself".into()])]);
    let vision_calls = vision.calls();
    let chat_calls = chat.calls();
    let (_events, emit) = recorder();
    let ring = Mutex::new(RingBuffer::new(4, 1 << 20));
    let input = input(&ring);
    let cancel = CancellationToken::new();

    let full = send_chain(
        vec![candidate("openai", chat)],
        Some(candidate("gemini", vision)),
        &db,
        &emit,
        &input,
        &cancel,
        ChainOpts {
            text: "what is this?",
            language: "en",
            attachments: vec![AskAttachmentInput {
                name: "shot.png".into(),
                jpeg_base64: jpeg_b64(),
            }],
            attachments_root: Some(&att_root),
            ..ChainOpts::default()
        },
    )
    .await
    .unwrap();
    assert_eq!(full, "read it myself");
    assert_eq!(vision_calls.lock().len(), 0, "no lazy describe on success");
    // The answering provider got the real image bytes on the first try.
    let ccalls = chat_calls.lock();
    assert_eq!(ccalls.len(), 1);
    assert!(has_image(&ccalls[0][1]));
    let _ = std::fs::remove_dir_all(&dir);
}

/// A frame-only rejection (no composer attachments) still describes —
/// the pre-change behavior dropped the frame silently.
#[tokio::test]
async fn multimodal_rejection_with_frame_only_describes_the_frame() {
    let dir = tmp_dir();
    let db = Db::at(dir.join("marvis.db")).unwrap();
    let vision = MockProvider::new(vec![Behavior::Tokens(vec!["the screen".into()])]);
    let chat = MockProvider::new(vec![
        Behavior::Fail(LlmError::MultimodalUnsupported),
        Behavior::Tokens(vec!["ok".into()]),
    ]);
    let vision_calls = vision.calls();
    let (_events, emit) = recorder();
    let ring = Mutex::new(RingBuffer::new(4, 1 << 20));
    ring.lock().push(test_frame());
    let mut input = input(&ring);
    input.capture_running = true;
    let cancel = CancellationToken::new();

    let full = send_chain(
        vec![candidate("openai", chat)],
        Some(candidate("gemini", vision)),
        &db,
        &emit,
        &input,
        &cancel,
        ChainOpts { text: "q", language: "en", ..ChainOpts::default() },
    )
    .await
    .unwrap();
    assert_eq!(full, "ok");
    assert_eq!(vision_calls.lock().len(), 1);
    let _ = std::fs::remove_dir_all(&dir);
}
```

- [ ] **Step 2: Run to verify red**

Run: `cargo test multimodal_rejection 2>&1 | tail -6`
Expected: FAIL — the frame-only test errors or drops (vision not called / answer blind), the combined test sees 1 image not 2. (`successful_direct_image_answer_never_calls_vision` is a regression pin — it may already pass; that's expected, keep it.)

- [ ] **Step 3: Implement in stream.rs**

Replace the two retry branches inside `stream_candidate` (the `if !user_images.is_empty()` / `else if frame.is_some() || history_has_images(history)` structure) with:

```rust
if !retried && e.is_multimodal() {
    // Current-turn image bytes: attachments first, the ambient
    // frame last — the same order `build_messages` packs them, so
    // the description's "image N" reads match what the model saw.
    let mut describe_set: Vec<Vec<u8>> = user_images.to_vec();
    if let Some(f) = frame {
        describe_set.push(f.jpeg.clone());
    }
    if !describe_set.is_empty() {
        match image_fallback
            .describe(&describe_set, text, usage, cancel)
            .await
        {
            Ok(true) => {
                retried = true;
                msgs = build_messages(
                    &text_only_history(history),
                    listen_history,
                    text,
                    &[],
                    None,
                    image_fallback.described.as_deref(),
                    language,
                    instruction,
                    profile,
                    compaction,
                );
                continue;
            }
            Ok(false) => return CandidateOutcome::Cancelled,
            Err(_) => {}
        }
    } else if history_has_images(history) {
        // Nothing current to describe — persisted history images a
        // text-only model would reject degrade to markers.
        retried = true;
        msgs = build_messages(
            &text_only_history(history),
            listen_history,
            text,
            &[],
            None,
            None,
            language,
            instruction,
            profile,
            compaction,
        );
        continue;
    }
}
```

Update the `stream_candidate` doc comment — the retry now describes attachments AND the ambient frame, never drops either silently.

- [ ] **Step 4: Run tests**

Run: `cargo test 2>&1 | tail -5`
Expected: PASS — including the pre-existing multimodal fallback tests (`send_chain_multimodal_rejection_describes_attachments_via_vision`, reuse-across-candidates, cancellation, no-reader handoff), which encode unchanged behavior.

- [ ] **Step 5: Commit**

```bash
git add apps/native/src-tauri/src/ask
git commit -m "ask: lazy vision fallback describes the ambient frame too"
```

---

### Task 7: Vision settings copy + docs

**Files:**
- Modify: `apps/native/src/components/prefs/VisionSection.tsx` (module doc + line ~139 copy)
- Modify: `README.md` (line ~42 privacy copy)
- Check: `DESIGN.md` for vision-first copy; update only if it describes the old flow as current behavior

**Interfaces:** none — copy only, no behavior.

- [ ] **Step 1: VisionSection.tsx copy**

Rewrite the module doc comment (lines 1-26) to the fallback framing:

```
 * Screen reading fallback — the optional vision describer (`[vision]`
 * config), the Vision tab under Settings → Providers. Images normally
 * go straight to the answering provider or agent: this model is only
 * invoked after a provider rejects image input — it describes the
 * turn's images once so the text-only retry can still answer. "Off"
 * means a multimodal rejection fails over to the next chain provider.
```

(Keep the remaining paragraphs about the ToggleGroup/keys/model memory — they are still accurate.)

The body copy near line 139 — currently "A separate vision model describes each screenshot and hands the text to…" — becomes:

```
A fallback vision model. Images go straight to the answering provider —
this model only steps in when that provider can't read images, describing
them once so the retry can still answer.
```

Read the exact current JSX before editing and preserve element structure/classes — only the text changes.

- [ ] **Step 2: README privacy copy**

Read README.md around line 42. The current copy claims screenshots are never written to disk. With agent CLIs, frames are written to private per-run temp files (mode 0600, deleted after the run) because most CLIs only accept file input. Update the sentence to say exactly that — e.g. screenshots stay local, are never written to disk for API providers, and coding-agent CLIs receive them through private temp files deleted after each run. Match the surrounding tone; keep it one or two sentences.

- [ ] **Step 3: DESIGN.md check**

Run: `grep -n -i "vision" DESIGN.md | head -10` — if any line describes vision-first screen reading as the current design, update that sentence to the lazy-fallback contract. If it only describes history or doesn't mention it, leave it.

- [ ] **Step 4: Run webview tests**

Run: `cd apps/native && bun test 2>&1 | tail -5`
Expected: PASS (no test should depend on the copy, but run to be sure).

- [ ] **Step 5: Commit**

```bash
git add apps/native/src/components/prefs/VisionSection.tsx README.md DESIGN.md apps/native/src/lib/commands.ts
git commit -m "prefs: reframe vision as the fallback image describer"
```

(Only stage files actually changed.)

---

## Self-review notes (completed by the planner)

- Spec coverage: agent transports (T1-3), raw-frame-first screen flow (T4), ScreenReader removal + pref removal (T5), lazy fallback incl. ambient frame (T6), settings/docs copy (T7), error mapping for CLI image rejections (T2, step 3e), history-image markers-only contract (T6 unchanged branch). The spec's "silent CLI degradation undetectable" limitation needs no code.
- Gemini workspace-restriction risk: `--include-directories` verified present in gemini 0.71.1. If real-world runs show `@`-refs outside the workspace don't inline, the follow-up is copying into a workdir temp subdir — out of scope here; the fallback still protects the answer.
- Ordering constraint honored: claude keeps rejecting until T3 so no silent image drop mid-branch.
- `recording.fps` live-restart logic in config commands is untouched — it doesn't depend on the reader.
