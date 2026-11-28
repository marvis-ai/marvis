# Scoped Hotkey Groups Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Split Marvis hotkeys into two global actions and three bar-local rebindable actions, with grouped, descriptive Settings rows.

**Architecture:** Rust's global-shortcut registry narrows to `bring_to_front` and `start_listen`. The bar webview matches `toggle_capture`, `show_history`, and `toggle_lock` in a tested accelerator matcher while the bar is focused, dispatching capture/lock through narrow Rust commands and history through the existing card surface.

**Tech Stack:** Tauri 2/Rust, React/TypeScript, Bun tests, Cargo tests.

## Global Constraints

- Only `bring_to_front` and `start_listen` are OS-global hotkeys.
- `toggle_capture`, `show_history`, and `toggle_lock` remain rebindable under their existing `hotkeys.*` keys and defaults.
- In-app hotkeys fire only while the bar window itself is focused; they must not fire while hidden, in another app, or in Settings.
- Menu items remain clickable; accelerator labels for capture/history/lock are removed. Start Listening keeps its global binding label.
- Do not touch the user's dirty `ProviderIcon.tsx`, `ModelChip.tsx`, `ModelChip.test.tsx`, or `agents.rs` changes.
- Webview imports use `@/`; webview tests live in `src/__tests__/` mirroring source layout.
- Rust contract tests assert command/menu/hotkey wiring from source text.

---

### Task 1: Narrow the Rust global-hotkey registry

**Files:**
- Modify: `apps/native/src-tauri/src/hotkey.rs`
- Modify: `apps/native/src-tauri/src/dispatch.rs`

**Interfaces:**
- Consumes: existing `config::default_hotkeys()` five-key map.
- Produces: `hotkey::Action` containing only `BringToFront` and `StartListen`; `bindings()` returns only global pairs.

- [ ] **Step 1: Update the failing Rust hotkey tests**

In `hotkey.rs`'s test module:

- `action_for_maps_config_names` expects `Some` only for `bring_to_front` and `start_listen`, and `None` for `toggle_capture`, `show_history`, `toggle_lock`, plus the retired names.
- `bindings_returns_the_default_set` expects exactly two pairs in BTreeMap order:

```rust
vec![
    (
        accelerator_for("CmdOrCtrl+Alt+Space").unwrap(),
        Action::BringToFront
    ),
    (
        accelerator_for("CmdOrCtrl+Alt+T").unwrap(),
        Action::StartListen
    ),
]
```

- Keep `every_config_default_parses` at five entries: all five accelerators remain valid config values even though only two are global.
- Update the swap-test comment from “untouched four” to “the untouched global pair”.

- [ ] **Step 2: Run the focused tests and verify they fail**

Run:

```bash
cd apps/native/src-tauri && cargo test hotkey::tests::action_for_maps_config_names hotkey::tests::bindings_returns_the_default_set
```

Expected: compile or assertion failure because the demoted actions still exist.

- [ ] **Step 3: Implement the narrowed registry**

In `hotkey.rs`:

- Update the module doc: only bring-to-front and start-listening are OS-global; capture/history/lock remain config-backed bar-local bindings.
- Delete `Action::ToggleCapture`, `Action::ShowHistory`, and `Action::ToggleLock`.
- Make `action_for` match only:

```rust
match name {
    "bring_to_front" => Some(Action::BringToFront),
    "start_listen" => Some(Action::StartListen),
    _ => None,
}
```

- In `bindings`, silently skip names with no global action (the config merge retains the three bar-local keys, so warning on every startup would be noise). Keep the malformed-accelerator fallback and duplicate-shortcut behavior unchanged for the two global actions.

In `dispatch.rs`:

- Update the module doc so hotkey dispatch covers only global actions; menu dispatch continues to use the shared boundaries.
- Delete the `ToggleCapture`, `ShowHistory`, and `ToggleLock` match arms from `hotkey_dispatch` so it contains only:

```rust
hotkey::Action::BringToFront => window_focus_bar(app.clone()),
hotkey::Action::StartListen => {
    let _ = app.emit_to(windows::BAR_LABEL, EV_BAR_START_LISTEN, ());
}
```

- Keep `EV_BAR_SHOW_HISTORY`: the menu still emits it.
- Update comments that call capture/history/lock hotkeys where they are now bar-local or menu-only.

- [ ] **Step 4: Run focused tests and verify they pass**

Run:

```bash
cd apps/native/src-tauri && cargo test hotkey::tests
```

Expected: all hotkey tests pass.

- [ ] **Step 5: Commit**

```bash
git add apps/native/src-tauri/src/hotkey.rs apps/native/src-tauri/src/dispatch.rs
git commit -m "narrow global hotkey registry"
```

---

### Task 2: Add narrow capture/lock commands for the bar-local hotkeys

**Files:**
- Modify: `apps/native/src-tauri/src/commands/capture.rs`
- Modify: `apps/native/src-tauri/src/commands/windows.rs`
- Modify: `apps/native/src-tauri/src/lib.rs`
- Modify: `apps/native/src-tauri/src/tests.rs`
- Modify: `apps/native/src/lib/commands.ts`

**Interfaces:**
- Produces Rust commands `capture_toggle(app: AppHandle)` and `window_toggle_lock(app: AppHandle)`.
- Produces TypeScript wrappers `captureToggle(): Promise<void>` and `windowToggleLock(): Promise<void>`.

- [ ] **Step 1: Write the failing source-contract test**

Add to `src-tauri/src/tests.rs`:

```rust
#[test]
fn in_app_hotkey_commands_are_registered_and_reuse_shared_boundaries() {
    let lib = include_str!("lib.rs");
    assert!(lib.contains(concat!("capture", "_toggle,")));
    assert!(lib.contains(concat!("window", "_toggle_lock,")));
    assert!(include_str!("commands/capture.rs")
        .contains("pub(crate) fn capture_toggle(app: AppHandle)"));
    assert!(include_str!("commands/capture.rs").contains("toggle_capture(&app)"));
    assert!(include_str!("commands/windows.rs")
        .contains("pub(crate) fn window_toggle_lock(app: AppHandle)"));
    assert!(include_str!("commands/windows.rs").contains("set_bar_locked(&app, !locked)"));
}
```

Run:

```bash
cd apps/native/src-tauri && cargo test in_app_hotkey_commands_are_registered_and_reuse_shared_boundaries
```

Expected: FAIL, the commands are not registered yet.

- [ ] **Step 2: Implement the Rust commands and registration**

In `commands/capture.rs`, after `capture_stop`:

```rust
/// Bar-local hotkey boundary for the recorder toggle — deliberately the
/// menu action's primary-display start/stop path, not the picker flow
/// owned by the bar button.
#[tauri::command]
pub(crate) fn capture_toggle(app: AppHandle) {
    toggle_capture(&app);
}
```

In `commands/windows.rs`, near the other window commands:

```rust
/// Bar-local hotkey boundary for the position lock — same config write
/// and menu refresh as the Lock menu item.
#[tauri::command]
pub(crate) fn window_toggle_lock(app: AppHandle) {
    let locked = app.state::<AppState>().config.lock().window.bar_locked;
    set_bar_locked(&app, !locked);
}
```

In `lib.rs`'s `generate_handler!` list add `capture_toggle,` beside the other capture commands and `window_toggle_lock,` beside the other window commands.

- [ ] **Step 3: Add TypeScript wrappers**

In `src/lib/commands.ts` capture section:

```ts
/** Bar-local recorder hotkey — the menu action's primary-display
 *  toggle, distinct from the record button's picker flow. */
export const captureToggle = () => invoke<void>('capture_toggle');
```

In the window section:

```ts
/** Bar-local hotkey for the persisted bar-position lock. */
export const windowToggleLock = () => invoke<void>('window_toggle_lock');
```

Update the stale writable-keys comment so `hotkeys.<action>` (not only `hotkeys.bring_to_front`) is documented.

- [ ] **Step 4: Run the contract test and verify it passes**

Run:

```bash
cd apps/native/src-tauri && cargo test in_app_hotkey_commands_are_registered_and_reuse_shared_boundaries
```

Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add apps/native/src-tauri/src/commands/capture.rs apps/native/src-tauri/src/commands/windows.rs apps/native/src-tauri/src/lib.rs apps/native/src-tauri/src/tests.rs apps/native/src/lib/commands.ts
git commit -m "add in-app hotkey command boundaries"
```

---

### Task 3: Build the TypeScript accelerator matcher

**Files:**
- Create: `apps/native/src/lib/hotkeys.ts`
- Test: `apps/native/src/__tests__/lib/hotkeys.test.ts`

**Interfaces:**
- Produces:

```ts
export type InAppHotkeyId = 'toggle_capture' | 'show_history' | 'toggle_lock';
export const IN_APP_HOTKEY_ORDER: InAppHotkeyId[];
export const acceleratorMatches(event, accelerator, isMac?): boolean;
export const inAppHotkeyForEvent(event, hotkeys, isMac?): InAppHotkeyId | null;
```

- Consumed by: `useInAppHotkeys` in Task 4.

- [ ] **Step 1: Write the failing matcher tests**

Create `src/__tests__/lib/hotkeys.test.ts` covering at least:

- `CmdOrCtrl+Alt+Space` matches `meta+alt+Space` on macOS and `ctrl+alt+Space` off macOS.
- Exact modifiers are required: an extra Shift or missing Alt fails.
- Letters are case-insensitive (`CmdOrCtrl+Alt+R` matches key `r`).
- `CmdOrCtrl+Shift+L` requires Shift and matches uppercase/lowercase `L`.
- Symbol aliases work: `CmdOrCtrl+Slash` and `CmdOrCtrl+/` match `/`; `CmdOrCtrl+[` matches `[`.
- Named keys work: `CmdOrCtrl+Up` matches `ArrowUp`.
- Malformed accelerators (`''`, `'Cmd+'`, `'Cmd+Alt+M+Extra'`) never match.
- `inAppHotkeyForEvent` resolves duplicate in-app bindings in `toggle_capture`, `show_history`, `toggle_lock` order and returns `null` for a malformed or absent binding.

Use a helper event object:

```ts
const key = (key: string, mods: Partial<HotkeyEvent> = {}): HotkeyEvent => ({
  key,
  metaKey: false,
  ctrlKey: false,
  altKey: false,
  shiftKey: false,
  ...mods,
});
```

Run:

```bash
cd apps/native && bun test src/__tests__/lib/hotkeys.test.ts
```

Expected: FAIL because `@/lib/hotkeys` does not exist.

- [ ] **Step 2: Implement `src/lib/hotkeys.ts`**

Implement a small parser mirroring the Rust accelerator grammar only as far as the rebind UI can produce plus hand-edited named/symbol keys:

- Modifier aliases: `Cmd`/`Command`/`Meta`/`Super`, `Ctrl`/`Control`, `Alt`/`Option`, `Shift`, `CmdOrCtrl`.
- Key aliases: arrows (`Up`/`ArrowUp` etc.), `Enter`/`Return`, `Space`/`Spacebar`/physical space, `Tab`, `Backspace`, `Delete`, `Escape`, function keys, `KeyA`-style and `Digit1`-style names, and the punctuation aliases `Slash`, `BracketLeft`, `BracketRight`, `Backslash`, `Backquote`, `Comma`, `Period`, `Minus`, `Equal`, `Semicolon`, `Quote`.
- Exactly one non-modifier key is required; otherwise parsing fails.
- Modifier state is exact: unmatched extra modifiers make the event not match.
- `CmdOrCtrl` means Meta on macOS and Ctrl elsewhere; it does not make the other primary modifier optional.
- `IN_APP_HOTKEY_ORDER` is exactly `['toggle_capture', 'show_history', 'toggle_lock']`.

- [ ] **Step 3: Run matcher tests and verify they pass**

Run:

```bash
cd apps/native && bun test src/__tests__/lib/hotkeys.test.ts
```

Expected: PASS.

- [ ] **Step 4: Commit**

```bash
git add apps/native/src/lib/hotkeys.ts apps/native/src/__tests__/lib/hotkeys.test.ts
git commit -m "add bar-local hotkey matching"
```

---

### Task 4: Wire the in-app hotkeys into the focused bar window

**Files:**
- Create: `apps/native/src/hooks/useInAppHotkeys.ts`
- Modify: `apps/native/src/views/Bar.tsx`
- Modify: `apps/native/src/lib/events.ts` comments only

**Interfaces:**
- Consumes: `inAppHotkeyForEvent` from Task 3; `captureToggle`/`windowToggleLock` from Task 2.
- Produces: `useInAppHotkeys(hotkeys, handlers)` hook used only by `Bar`.

- [ ] **Step 1: Implement the hook**

Create `src/hooks/useInAppHotkeys.ts`:

```ts
import { useEffect, useRef } from 'react';
import { inAppHotkeyForEvent, type InAppHotkeyId } from '@/lib/hotkeys';

export type InAppHotkeyHandlers = Record<InAppHotkeyId, () => void>;

export const useInAppHotkeys = (
  hotkeys: Record<string, string> | undefined,
  handlers: InAppHotkeyHandlers,
) => {
  const latest = useRef({ hotkeys, handlers });
  latest.current = { hotkeys, handlers };

  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      if (event.repeat || event.defaultPrevented) return;
      const action = inAppHotkeyForEvent(event, latest.current.hotkeys ?? {});
      if (!action) return;
      event.preventDefault();
      event.stopPropagation();
      latest.current.handlers[action]();
    };
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  }, []);
};
```

The repeat check prevents a held chord from toggling capture/lock repeatedly. The `defaultPrevented` check gives the bar's fixed `Cmd/Ctrl+,` handler priority if a user duplicates that binding.

- [ ] **Step 2: Wire it in `Bar.tsx`**

- Import `captureToggle` and `windowToggleLock` from `@/lib/commands`, and `useInAppHotkeys` from `@/hooks/useInAppHotkeys`.
- Extract the existing `EV_BAR_SHOW_HISTORY` body into a local `showHistoryCard` callback and pass that callback to `useTauriEvent` unchanged semantically:

```ts
const showHistoryCard = () => {
  if (gate !== 'main') return;
  setPinned('history');
  void windowSetChatOpen(true).catch(() => {});
};
useTauriEvent(EV_BAR_SHOW_HISTORY, showHistoryCard);
```

- After the config state exists, call:

```ts
useInAppHotkeys(cfg?.hotkeys, {
  toggle_capture: () => void captureToggle().catch(() => {}),
  show_history: showHistoryCard,
  toggle_lock: () => void windowToggleLock().catch(() => {}),
});
```

The listener exists only in the bar webview and keydown reaches it only while that window is focused; no additional focus check is needed.

- Update the comments in `events.ts`: `EV_BAR_SHOW_HISTORY` is now used by the menu and the bar-local history hotkey; `EV_BAR_START_LISTEN` remains the global hotkey/menu event.

- [ ] **Step 3: Typecheck**

Run:

```bash
cd apps/native && bun run check-types
```

Expected: PASS.

- [ ] **Step 4: Commit**

```bash
git add apps/native/src/hooks/useInAppHotkeys.ts apps/native/src/views/Bar.tsx apps/native/src/lib/events.ts
git commit -m "dispatch in-app hotkeys in the bar"
```

---

### Task 5: Remove misleading menu accelerator labels

**Files:**
- Modify: `apps/native/src-tauri/src/menus.rs`
- Modify: `apps/native/src-tauri/src/menubar.rs` comments only if needed
- Modify: `apps/native/src-tauri/src/tests.rs` if a contract test still asserts the old labels

**Interfaces:**
- Consumes: no new interfaces.
- Produces: menus in which only Start Listening displays a configurable global binding; capture/history/lock show no accelerator.

- [ ] **Step 1: Update menus**

In `menus.rs`:

- Update the accelerator comment: only `start_listen` displays its configured global binding. Capture/history/lock omit labels because their chords now fire only in the focused bar and a tray/menu label would imply global scope.
- Pass no accelerator for capture, history, and lock. Keep `accel("start_listen")` and Settings' existing display-only `CmdOrCtrl+,` unchanged.
- Update `lock_item`'s menubar comment: it no longer refers to a global `toggle_lock` hotkey; explain the menubar still passes `None` so no real menu key-equivalent double-fires with the bar-local key.

- [ ] **Step 2: Run menu-related Rust tests**

Run:

```bash
cd apps/native/src-tauri && cargo test menubar menus
```

Expected: PASS, adjusting only tests that explicitly encode the old global-scope assumption.

- [ ] **Step 3: Commit**

```bash
git add apps/native/src-tauri/src/menus.rs apps/native/src-tauri/src/menubar.rs apps/native/src-tauri/src/tests.rs
git commit -m "remove in-app hotkey menu accelerators"
```

---

### Task 6: Group and describe Settings hotkeys

**Files:**
- Modify: `apps/native/src/components/prefs/HotkeysTab.tsx`
- Test: `apps/native/src/__tests__/components/prefs/HotkeysTab.test.tsx`

**Interfaces:**
- Consumes: existing `PrefsData.config.hotkeys` and `configSet`.
- Produces: grouped Settings rows; no new command or event surface.

- [ ] **Step 1: Write the failing grouped-settings test**

Extend `HotkeysTab.test.tsx` with assertions that:

- The text contains `Global hotkeys` before `Bring Marvis to front` before `Start Listening` before `In-app hotkeys`.
- The in-app section orders `Start / stop screen recording`, `History`, `Lock bar position`, then `Settings`.
- Every row exposes its exact spec description:
  - `Raises and focuses the bar without opening the input.`
  - `Starts a meeting transcription session.`
  - `Starts or stops ambient screen recording.`
  - `Opens the conversation history card.`
  - `Prevents or allows dragging the bar.`
  - `Opens Settings while the bar is active.`
  - `Enter sends; Shift+Enter adds a line.`
  - `Sends the Ask with the current screen frame.`
- Exactly five `button[title="Click to rebind"]` rows exist (the two global + three configurable in-app rows).

Run:

```bash
cd apps/native && bun test src/__tests__/components/prefs/HotkeysTab.test.tsx
```

Expected: FAIL because the groups/descriptions do not exist yet.

- [ ] **Step 2: Implement the grouped Settings UI**

In `HotkeysTab.tsx`:

- Split the rebindable rows into:

```ts
const GLOBAL_ACTIONS = [
  { id: 'bring_to_front', label: 'Bring Marvis to front', description: 'Raises and focuses the bar without opening the input.' },
  { id: 'start_listen', label: 'Start Listening', description: 'Starts a meeting transcription session.' },
];
const IN_APP_ACTIONS = [
  { id: 'toggle_capture', label: 'Start / stop screen recording', description: 'Starts or stops ambient screen recording.' },
  { id: 'show_history', label: 'History', description: 'Opens the conversation history card.' },
  { id: 'toggle_lock', label: 'Lock bar position', description: 'Prevents or allows dragging the bar.' },
];
```

- Update `FIXED` descriptions to the exact strings above.
- Render one `PRF_ROWS` group under heading `Global hotkeys` and one under `In-app hotkeys`.
- Update the intro copy: global chords work anywhere; in-app chords fire while the bar is focused; clicking a binding captures a replacement and Esc cancels.
- Every rebindable row always passes its description as `sub`; while armed, append/render the existing hint without removing the description.
- Keep the existing capture-listener rebinding behavior unchanged.

- [ ] **Step 3: Run the focused test and verify it passes**

Run:

```bash
cd apps/native && bun test src/__tests__/components/prefs/HotkeysTab.test.tsx
```

Expected: PASS.

- [ ] **Step 4: Commit**

```bash
git add apps/native/src/components/prefs/HotkeysTab.tsx apps/native/src/__tests__/components/prefs/HotkeysTab.test.tsx
git commit -m "group hotkeys settings by scope"
```

---

### Task 7: Documentation and full verification

**Files:**
- Modify: `apps/native/README.md`
- Modify: `apps/native/DESIGN.md`

**Interfaces:**
- No runtime interfaces.

- [ ] **Step 1: Update product docs**

In `README.md`:

- Replace the hotkey bullet with: `Cmd/Ctrl+Alt+Space` and `Cmd/Ctrl+Alt+T` are the two global, rebindable chords. Screen recording, history, and lock are rebindable bar-local chords shown in Settings → Hotkeys; fixed bar keys remain as documented.
- Update the architecture text that says enter/leave Main changes the hotkey set: registration is gate-independent and global scope is limited to the two chords.

In `DESIGN.md`:

- Update the Hotkeys section: two global configurable chords; three bar-local configurable chords; the bar webview owns matching; Settings rows are grouped by scope; menu capture/history/lock labels are intentionally absent.

- [ ] **Step 2: Full verification**

Run:

```bash
cd apps/native/src-tauri && cargo test
cd apps/native && bun test
cd apps/native && bun run check-types
```

Expected: all pass. Do not use `cargo fmt --check` as a repo gate; the existing tree has unrelated formatting drift.

- [ ] **Step 3: Final stale-contract scan**

Run targeted searches for old assumptions:

```bash
rg -n "global.*(toggle_capture|show_history|toggle_lock)|(toggle_capture|show_history|toggle_lock).*global|full hotkey set|limited hotkeys" apps/native/src-tauri/src apps/native/src apps/native/README.md apps/native/DESIGN.md
```

Expected: no stale statements. Historic specs/plans are not rewritten.

- [ ] **Step 4: Commit**

```bash
git add apps/native/README.md apps/native/DESIGN.md
git commit -m "document scoped hotkey groups"
```
