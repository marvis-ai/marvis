# Normal z-order + bring-to-front hotkey Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Make every Marvis window use normal z-order and replace the global Start Conversation hotkey with a rebindable Bring Marvis to front hotkey.

**Architecture:** Remove top-most window flags at the existing Tauri window-building boundary, then rename the config-driven hotkey action from `toggle_input` to `bring_to_front` and dispatch it to the existing bar-focus path. The webview keeps `bar:toggle-input` only for the explicit Start Conversation menu action.

**Tech Stack:** Rust/Tauri 2 (`apps/native/src-tauri`), React/TypeScript webview (`apps/native/src`), `cargo test`, `bun test`, `tsc --noEmit`.

**Spec:** `docs/superpowers/specs/2026-11-28-normal-z-order-summon-hotkey-design.md`

## Global Constraints

- Use `bun` for JavaScript/TypeScript package scripts.
- Webview tests live only under `apps/native/src/__tests__/`.
- Do not use `invoke()` or `listen()` inside components; this change does not add either.
- Do not stage or modify the user's dirty ProviderCard files:
  `apps/native/src/components/prefs/ProviderCard.tsx` and
  `apps/native/src/__tests__/components/prefs/ProviderCard.test.tsx`.
- Do not rewrite unrelated historical docs, including
  `docs/superpowers/plans/2026-11-27-agent-ux.md`.
- Keep commits narrow: stage only files explicitly listed in the completed task.

---

### Task 1: Normal z-order for every Marvis window

**Files:**
- Modify: `apps/native/src-tauri/src/windows/build.rs`
- Modify: `apps/native/src-tauri/src/windows/pool.rs`
- Modify: `apps/native/src-tauri/src/windows/mod.rs`
- Modify: `apps/native/src-tauri/src/tests.rs`
- Modify: `apps/native/src/views/Bar.tsx`

**Interfaces:**
- Consumes: existing `build_window`, `show_alert`, `build_prefs_window`, and `hide_prefs` behavior.
- Produces: no new API. Later tasks rely on windows having normal z-order so `set_focus()` is the bring-to-front operation.

- [ ] **Step 1: Write the failing source-contract test**

Append to `apps/native/src-tauri/src/tests.rs`:

```rust
#[test]
fn overlay_windows_never_pin_always_on_top() {
    for (name, src) in [
        ("windows/build.rs", include_str!("windows/build.rs")),
        ("windows/pool.rs", include_str!("windows/pool.rs")),
    ] {
        assert!(
            !src.contains(concat!(".always", "_on_top(true)")),
            "{name} must not build windows always-on-top"
        );
        assert!(
            !src.contains(concat!("set_always", "_on_top")),
            "{name} must not change the always-on-top level"
        );
    }
}
```

- [ ] **Step 2: Run the focused test and verify it fails**

Run:

```bash
cd apps/native/src-tauri
cargo test overlay_windows_never_pin_always_on_top
```

Expected: FAIL because `windows/build.rs` contains `.always_on_top(true)` and both window files contain `set_always_on_top` calls.

- [ ] **Step 3: Remove every top-most pin**

In `apps/native/src-tauri/src/windows/build.rs`:

1. Change the shared-builder comment from:

```rust
/// Shared builder flags for every Marvis overlay window (spec): frameless,
/// transparent, always-on-top, non-resizable, skip-taskbar, no shadow —
/// then `set_visible_on_all_workspaces` and the liquid-glass material.
```

to:

```rust
/// Shared builder flags for every Marvis overlay window (spec): frameless,
/// transparent, non-resizable, skip-taskbar, no shadow — normal z-order,
/// then `set_visible_on_all_workspaces` and the liquid-glass material.
```

2. Delete this builder line:

```rust
        .always_on_top(true)
```

3. Change the prefs-window contract paragraph from:

```rust
/// uses. It joins the bar's floating
/// level ONLY while focused (so it can overlap the bar the user keeps
/// on top) and drops back on blur — focus events keep `always_on_top`
/// mirroring the window's active state. It follows `build_window`'s
```

to:

```rust
/// uses. It uses normal z-order like every Marvis window. It follows
/// `build_window`'s
```

4. In `build_prefs_window`'s `CloseRequested` arm, delete:

```rust
                let _ = handle.set_always_on_top(false);
```

5. Delete the whole prefs focus arm:

```rust
            // Float only while active: focused prefs may overlap the
            // always-on-top bar; on blur it drops to the normal level.
            tauri::WindowEvent::Focused(focused) => {
                let _ = handle.set_always_on_top(focused);
            }
```

In `apps/native/src-tauri/src/windows/pool.rs`:

1. In `show_alert`, delete:

```rust
        let _ = win.set_always_on_top(true);
```

2. In `hide_prefs`, replace:

```rust
        if let Some(win) = &self.prefs {
            // Drop the focused-only float before hiding — a hidden
            // window must never hold the always-on-top level.
            let _ = win.set_always_on_top(false);
            let _ = win.hide();
        }
```

with:

```rust
        if let Some(win) = &self.prefs {
            let _ = win.hide();
        }
```

In `apps/native/src-tauri/src/windows/mod.rs`, replace:

```rust
/// The preferences window — a decorated macOS window backed by the
/// AbuttedSidebar liquid-glass material (transparent titlebar, traffic
/// lights overlaying the sidebar column), not an overlay panel. It
/// floats only while
/// focused — the bar keeps its global always-on-top level. Label
/// `prefs`, `?view=prefs`; it hosts both the settings sidebar and
/// the onboarding wizard, switched by `prefs:mode` emits.
```

with:

```rust
/// The preferences window — a decorated macOS window backed by the
/// AbuttedSidebar liquid-glass material (transparent titlebar, traffic
/// lights overlaying the sidebar column), not an overlay panel. It uses
/// normal z-order like every Marvis window. Label `prefs`,
/// `?view=prefs`; it hosts both the settings sidebar and the onboarding
/// wizard, switched by `prefs:mode` emits.
```

In `apps/native/src/views/Bar.tsx`, change the first comment line from:

```ts
 * The always-on-top bar (`?view=bar`) — the UNIFIED window. Two shapes:
```

to:

```ts
 * The floating bar (`?view=bar`) — the UNIFIED window. Two shapes:
```

- [ ] **Step 4: Format and run the focused test**

Run:

```bash
cd apps/native/src-tauri
cargo fmt --check
cargo test overlay_windows_never_pin_always_on_top
```

Expected: `cargo fmt --check` passes; the focused test PASSes.

- [ ] **Step 5: Commit**

Run:

```bash
git add \
  apps/native/src-tauri/src/windows/build.rs \
  apps/native/src-tauri/src/windows/pool.rs \
  apps/native/src-tauri/src/windows/mod.rs \
  apps/native/src-tauri/src/tests.rs \
  apps/native/src/views/Bar.tsx
git commit -m "fix: keep Marvis windows at normal z-order"
```

---

### Task 2: Replace `toggle_input` with `bring_to_front` in config, registration, and dispatch

**Files:**
- Modify: `apps/native/src-tauri/src/config/prefs.rs`
- Modify: `apps/native/src-tauri/src/config/tests.rs`
- Modify: `apps/native/src-tauri/src/hotkey.rs`
- Modify: `apps/native/src-tauri/src/dispatch.rs`
- Modify: `apps/native/src-tauri/src/menus.rs`
- Modify: `apps/native/src-tauri/src/commands/windows.rs`

**Interfaces:**
- Consumes: `window_focus_bar(app: AppHandle)` from `commands/windows.rs`.
- Produces: config key `hotkeys.bring_to_front`, default accelerator `CmdOrCtrl+Alt+Space`, and `hotkey::Action::BringToFront`. The webview task relies on this config key.

- [ ] **Step 1: Update the failing Rust tests**

In `apps/native/src-tauri/src/config/tests.rs`:

1. Replace both occurrences of:

```rust
    assert_eq!(cfg.hotkeys["toggle_input"], "CmdOrCtrl+Alt+Space");
```

with:

```rust
    assert_eq!(cfg.hotkeys["bring_to_front"], "CmdOrCtrl+Alt+Space");
```

2. Replace `partial_hotkeys_merge_with_defaults_and_drop_stale` with:

```rust
#[test]
fn partial_hotkeys_merge_with_defaults_and_drop_stale() {
    // A user override on the one rebindable action lands; names
    // this build doesn't know — including retired `toggle_input`,
    // `toggle_visibility`/`next_step`/`screen_only`/`show_settings`
    // keys — are dropped rather than kept forever.
    let tmp = tempfile_dir();
    let path = tmp.join("config.toml");
    std::fs::write(
            &path,
            "[hotkeys]\nbring_to_front = \"Ctrl+Alt+J\"\ntoggle_input = \"CmdOrCtrl+Alt+Space\"\ntoggle_visibility = \"Cmd+/\"\nnext_step = \"Cmd+Enter\"\n",
        )
        .unwrap();
    let cfg = Config::load_from(&path).unwrap();
    assert_eq!(cfg.hotkeys["bring_to_front"], "Ctrl+Alt+J");
    assert!(!cfg.hotkeys.contains_key("toggle_input"));
    assert!(!cfg.hotkeys.contains_key("toggle_visibility"));
    assert!(!cfg.hotkeys.contains_key("next_step"));
    // The user override lands alongside the defaults it didn't set.
    assert_eq!(cfg.hotkeys.len(), default_hotkeys().len());
    let _ = std::fs::remove_dir_all(&tmp);
}
```

3. In `default_hotkeys_matches_spec_table`, replace:

```rust
    assert_eq!(hk["toggle_input"], "CmdOrCtrl+Alt+Space");
```

with:

```rust
    assert_eq!(hk["bring_to_front"], "CmdOrCtrl+Alt+Space");
```

In `apps/native/src-tauri/src/hotkey.rs` tests:

1. Rename `accelerator_for_toggle_input_parses_cmd_or_ctrl_alt_space` to
   `accelerator_for_bring_to_front_parses_cmd_or_ctrl_alt_space` and replace
   `accelerator_for("toggle_input")` with `accelerator_for("bring_to_front")`.
2. In `action_for_maps_config_names`, replace:

```rust
        assert_eq!(action_for("toggle_input"), Some(Action::ToggleInput));
```

with:

```rust
        assert_eq!(action_for("bring_to_front"), Some(Action::BringToFront));
```

and add this stale-key assertion beside the other retired actions:

```rust
        assert_eq!(action_for("toggle_input"), None);
```

3. In `bindings_returns_the_default_set`, update the ordering comment and expected vector to:

```rust
        // BTreeMap iterates alphabetically: bring_to_front, show_history,
        // start_listen, toggle_capture, toggle_lock.
        let got = bindings(&config::default_hotkeys());
        assert_eq!(
            got,
            vec![
                (
                    accelerator_for("CmdOrCtrl+Alt+Space").unwrap(),
                    Action::BringToFront
                ),
                (
                    accelerator_for("CmdOrCtrl+Alt+H").unwrap(),
                    Action::ShowHistory
                ),
                (
                    accelerator_for("CmdOrCtrl+Alt+T").unwrap(),
                    Action::StartListen
                ),
                (
                    accelerator_for("CmdOrCtrl+Alt+R").unwrap(),
                    Action::ToggleCapture
                ),
                (
                    accelerator_for("CmdOrCtrl+Shift+L").unwrap(),
                    Action::ToggleLock
                ),
            ]
        );
```

4. In `plan_swap_rebound_shortcut_is_drop_plus_add`, replace the rebind key,
   old/new action comments, and expected action from `toggle_input` /
   `Action::ToggleInput` to `bring_to_front` / `Action::BringToFront`. The
   concrete lines become:

```rust
        binds.insert("bring_to_front".to_string(), "Ctrl+Alt+J".to_string());
```

```rust
        assert_eq!(add, vec![(rebound, Action::BringToFront)]);
        assert_eq!(drop, vec![(old, Action::BringToFront)]);
```

- [ ] **Step 2: Run focused tests and verify they fail**

Run:

```bash
cd apps/native/src-tauri
cargo test hotkeys
cargo test accelerator_for_bring_to_front_parses_cmd_or_ctrl_alt_space
```

Expected: FAIL because `bring_to_front` and `Action::BringToFront` do not exist yet.

- [ ] **Step 3: Implement the config/action replacement**

In `apps/native/src-tauri/src/config/prefs.rs`:

1. Replace the hotkeys doc paragraph with:

```rust
/// The configurable bindings (Settings → Hotkeys rebinds each).
/// `bring_to_front` raises and focuses the bar without changing its
/// shape; the rest map to the shared menu's actions — the
/// screen-recording toggle, meeting Listen, the history card, and the
/// position lock. Every other key is fixed inside the bar webview:
/// `Cmd+,` opens settings while the bar is active, and at the input
/// `Enter` sends / `Shift+Enter` adds a line / `Cmd+Enter` sends with
/// the current screen frame.
```

2. In `default_hotkeys`, replace:

```rust
        ("toggle_input".into(), "CmdOrCtrl+Alt+Space".into()),
```

with:

```rust
        ("bring_to_front".into(), "CmdOrCtrl+Alt+Space".into()),
```

In `apps/native/src-tauri/src/hotkey.rs`:

1. Update the module doc's action sentence to:

```rust
//! menu's items (`menus.rs`): `bring_to_front` surfaces the bar,
//! `toggle_capture` the recorder, `start_listen` a meeting Listen,
//! `show_history` the session list, `toggle_lock` the position lock.
```

2. Replace the `ToggleInput` enum variant and doc with:

```rust
    /// `bring_to_front` — raise and focus the bar (`CmdOrCtrl+Alt+Space`
    /// by default). Dispatch is Rust-side; the webview's shape is not
    /// mutated.
    BringToFront,
```

3. In `action_for`, replace:

```rust
        "toggle_input" => Some(Action::ToggleInput),
```

with:

```rust
        "bring_to_front" => Some(Action::BringToFront),
```

4. Update the fallback comment example from `toggle_input` to
   `bring_to_front`.

In `apps/native/src-tauri/src/dispatch.rs`:

1. Replace the `EV_BAR_TOGGLE_INPUT` doc with:

```rust
/// Rust→bar event the shared menu's Start Conversation item fires. The
/// webview owns the capsule⇄input morph (and the "open card counts as
/// shown" collapse), so dispatch only emits — it never touches
/// `chat_open`.
```

2. Replace the hotkey dispatch arm:

```rust
        hotkey::Action::ToggleInput => {
            let _ = app.emit_to(windows::BAR_LABEL, EV_BAR_TOGGLE_INPUT, ());
        }
```

with:

```rust
        hotkey::Action::BringToFront => window_focus_bar(app.clone()),
```

In `apps/native/src-tauri/src/menus.rs`:

1. Replace the Ask item construction with:

```rust
    let ask = MenuItem::with_id(app, MENU_ASK, "Start Conversation", true, None::<&str>)?;
```

2. Replace the existing accelerator comment:

```rust
    // The item's displayed accelerator is the configured binding — a
    // rebind rewrites the label on the next build. It is display-only:
    // the real chords are the global-shortcut registrations.
```

with:

```rust
    // Action items besides Start Conversation display their configured
    // binding — a rebind rewrites the label on the next build. These are
    // display-only: the real chords are the global-shortcut registrations.
    // Start Conversation deliberately carries no accelerator now that it
    // is menu-only.
```

In `apps/native/src-tauri/src/commands/windows.rs`, replace the
`window_focus_bar` doc with:

```rust
/// Bring the bar window to the front and focus it. Hidden windows are
/// left hidden; callers use this both for the global bring-to-front
/// hotkey and for explicit menu-driven conversation reveals.
```

- [ ] **Step 4: Format and run Rust tests**

Run:

```bash
cd apps/native/src-tauri
cargo fmt --check
cargo test hotkeys
cargo test accelerator_for_bring_to_front_parses_cmd_or_ctrl_alt_space
cargo test action_for_maps_config_names
cargo test bindings_returns_the_default_set
cargo test plan_swap_rebound_shortcut_is_drop_plus_add
```

Expected: all PASS.

- [ ] **Step 5: Commit**

Run:

```bash
git add \
  apps/native/src-tauri/src/config/prefs.rs \
  apps/native/src-tauri/src/config/tests.rs \
  apps/native/src-tauri/src/hotkey.rs \
  apps/native/src-tauri/src/dispatch.rs \
  apps/native/src-tauri/src/menus.rs \
  apps/native/src-tauri/src/commands/windows.rs
git commit -m "feat: bind summon hotkey to bar focus"
```

---

### Task 3: Settings label, webview contract comments, and current docs

**Files:**
- Create: `apps/native/src/__tests__/components/prefs/HotkeysTab.test.tsx`
- Modify: `apps/native/src/components/prefs/HotkeysTab.tsx`
- Modify: `apps/native/src/lib/commands.ts`
- Modify: `apps/native/src/lib/events.ts`
- Modify: `apps/native/src/views/Bar.tsx`
- Modify: `apps/native/README.md`
- Modify: `apps/native/DESIGN.md`

**Interfaces:**
- Consumes: `hotkeys.bring_to_front` from Task 2.
- Produces: Settings row label **Bring Marvis to front**; no webview API changes.

- [ ] **Step 1: Write the failing webview test**

Create `apps/native/src/__tests__/components/prefs/HotkeysTab.test.tsx`:

```tsx
/// <reference types="bun-types" />
import { afterEach, beforeEach, expect, mock, test } from 'bun:test';
import { GlobalWindow } from 'happy-dom';
import { act } from 'react';
import type { Config } from '@/lib/commands';
import type { PrefsData } from '@/components/prefs/types';

const win = new GlobalWindow();
Object.assign(globalThis, {
  window: win,
  document: win.document,
  navigator: win.navigator,
  IS_REACT_ACT_ENVIRONMENT: true,
});
const { createRoot } = await import('react-dom/client');

mock.module('@tauri-apps/api/core', () => ({
  convertFileSrc: (path: string) => path,
  invoke: (command: string) => {
    throw new Error(`Unexpected command: ${command}`);
  },
}));

const { HotkeysTab } = await import('@/components/prefs/HotkeysTab');

const config = {
  hotkeys: {
    bring_to_front: 'CmdOrCtrl+Alt+Space',
    toggle_capture: 'CmdOrCtrl+Alt+R',
    start_listen: 'CmdOrCtrl+Alt+T',
    show_history: 'CmdOrCtrl+Alt+H',
    toggle_lock: 'CmdOrCtrl+Shift+L',
  },
} as unknown as Config;

const data: PrefsData = {
  status: { keys: [] },
  config,
  selected: null,
  section: '',
  agents: [],
  setStatus: () => {},
  setConfig: () => {},
  setSelected: () => {},
  setAgents: () => {},
};

let host: HTMLDivElement;
let root: ReturnType<typeof createRoot>;
beforeEach(() => {
  host = document.createElement('div');
  document.body.appendChild(host);
  root = createRoot(host);
});
afterEach(async () => {
  await act(async () => root.unmount());
  host.remove();
});

test('shows bring-to-front instead of the retired start-conversation hotkey', async () => {
  await act(async () => root.render(<HotkeysTab data={data} />));
  expect(host.textContent).toContain('Bring Marvis to front');
  expect(host.textContent).not.toContain('Start conversation');
});
```

- [ ] **Step 2: Run the webview test and verify it fails**

Run:

```bash
cd apps/native
bun test src/__tests__/components/prefs/HotkeysTab.test.tsx
```

Expected: FAIL because the row still says **Start conversation**.

- [ ] **Step 3: Update the Settings row and contract comments**

In `apps/native/src/components/prefs/HotkeysTab.tsx`, replace:

```ts
  { id: 'toggle_input', label: 'Start conversation' },
```

with:

```ts
  { id: 'bring_to_front', label: 'Bring Marvis to front' },
```

In `apps/native/src/lib/commands.ts`:

1. Replace the `windowFocusBar` doc with:

```ts
/** Bring the bar window to the front and focus it. Used by the global
 * bring-to-front hotkey and by explicit menu-driven conversation reveals. */
```

2. Replace `hotkeys.toggle_input` in the writable-keys comment with
   `hotkeys.bring_to_front`.

In `apps/native/src/lib/events.ts`, replace the `EV_BAR_TOGGLE_INPUT` doc with:

```ts
/** Emitted to the `bar` window only — the shared menu's Start Conversation
 * item. The webview morphs capsule ⇄ input pill; an open card counts as
 * "shown" and collapses. */
```

In `apps/native/src/views/Bar.tsx`, replace the event comment above
`useTauriEvent(EV_BAR_TOGGLE_INPUT, ...)` with:

```ts
  // The shared menu's Start Conversation item (lib.rs emits
  // `bar:toggle-input`): morph capsule ⇄ input pill only — it never
  // opens the card; an open card counts as "shown" and collapses.
```

and replace the inner focus comment with:

```ts
    // A menu-driven show must focus the window too, or the user's typing
    // lands in whatever app was frontmost.
```

- [ ] **Step 4: Update current product documentation**

In `apps/native/README.md`:

1. Replace the opening description's `always-on-top floating bar` with
   `floating bar`.
2. Replace the Hotkeys feature bullet with:

```md
- **Hotkeys** — `Cmd`/`Ctrl+Alt+Space` brings Marvis to the front
  (global, rebindable in Settings → Hotkeys). Additional global chords
  control screen recording, listening, history, and the bar position lock.
  Inside the bar: `Cmd`/`Ctrl+,` opens settings, `Enter` /
  `Cmd`/`Ctrl+Enter` sends, `Shift+Enter` adds a line.
```

In `apps/native/DESIGN.md`:

1. Replace the Settings-window sentence:

```md
sidebar; the content column is opaque `--bg`. The window floats
above other apps only while focused; on blur it returns to normal
level, while the bar stays always-on-top. **Sidebar** (settings
```

with:

```md
sidebar; the content column is opaque `--bg`. Every Marvis window uses
normal z-order — nothing stays pinned above unrelated apps. **Sidebar**
(settings
```

2. Replace the Hotkeys paragraph with:

```md
- **Hotkeys** — the global, rebindable chords live in `[hotkeys]`:
  `bring_to_front` (`CmdOrCtrl+Alt+Space`) raises and focuses the bar
  without changing its shape; `toggle_capture`, `start_listen`,
  `show_history`, and `toggle_lock` keep their menu actions. Clicking a
  binding captures the next chord (modifier required, Esc cancels) and
  writes it through `config_set`, which delta-swaps the registered set.
  The rest are fixed keys inside the bar: `Cmd+,` opens settings while
  the bar is active, `Enter` sends / `Shift+Enter` adds a line /
  `Cmd+Enter` sends with the current screenshot at the input. No fixed
  move/scroll/click-through/display shortcuts — the bar moves by drag
  or the Bar-tab picker.
```

- [ ] **Step 5: Run the webview test and typecheck**

Run:

```bash
cd apps/native
bun test src/__tests__/components/prefs/HotkeysTab.test.tsx
bun run check-types
```

Expected: focused test PASSes; TypeScript reports no errors.

- [ ] **Step 6: Commit**

Run:

```bash
git add \
  apps/native/src/__tests__/components/prefs/HotkeysTab.test.tsx \
  apps/native/src/components/prefs/HotkeysTab.tsx \
  apps/native/src/lib/commands.ts \
  apps/native/src/lib/events.ts \
  apps/native/src/views/Bar.tsx \
  apps/native/README.md \
  apps/native/DESIGN.md
git commit -m "feat: rename summon hotkey in settings"
```

---

### Task 4: Full verification

**Files:**
- No file modifications expected.

**Interfaces:**
- Consumes: all previous tasks.
- Produces: verified working tree.

- [ ] **Step 1: Verify no top-most calls remain**

Run:

```bash
rg -n "always_on_top|set_always_on_top" apps/native/src-tauri/src
```

Expected: no matches.

- [ ] **Step 2: Verify no global-hotkey references to `toggle_input` remain**

Run:

```bash
rg -n "toggle_input|Action::ToggleInput" apps/native/src-tauri/src apps/native/src
```

Expected: remaining references may only be the legacy stale-key assertions,
`bar:toggle-input` event documentation/usage, or migration-test input. No
`Action::ToggleInput` or `hotkeys.toggle_input` default may remain.

- [ ] **Step 3: Run full Rust tests**

Run:

```bash
cd apps/native/src-tauri
cargo fmt --check
cargo test
```

Expected: all PASS.

- [ ] **Step 4: Run full webview tests and typecheck**

Run:

```bash
cd apps/native
bun test
bun run check-types
```

Expected: all PASS. If the user's independently modified ProviderCard tests
fail, stop and report that separately instead of editing those files.

- [ ] **Step 5: Review final diff**

Run:

```bash
git status --short
git diff --stat HEAD~3..HEAD
git diff HEAD~3..HEAD -- \
  apps/native/src-tauri/src/windows/build.rs \
  apps/native/src-tauri/src/windows/pool.rs \
  apps/native/src-tauri/src/hotkey.rs \
  apps/native/src-tauri/src/dispatch.rs \
  apps/native/src/components/prefs/HotkeysTab.tsx
```

Expected: only the three task commits are part of this feature; the user's
ProviderCard files remain uncommitted and untouched by this implementation.
