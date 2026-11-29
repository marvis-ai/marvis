# Normal z-order + bring-to-front hotkey — design

Status: approved · Date: 2026-11-28 · Branch: `feature/add_code_agents_to_marvis`

Marvis currently pins its overlay windows above other apps and binds
`CmdOrCtrl+Alt+Space` to **Start conversation**. This slice makes every
Marvis window obey normal z-order and repurposes that default chord as a
rebindable **Bring Marvis to front** hotkey. The summon action raises and
focuses the bar only; it never opens the input or starts a conversation.

## Non-goals

- No hide/show toggle: pressing the summon hotkey while the bar is already
  focused does not hide it.
- No change to visibility on all workspaces. This is z-order behavior only.
- No removal of the explicit **Start Conversation** menu action or the
  capsule/input interaction. Only its global hotkey goes away.
- No migration of a customized legacy `toggle_input` binding. The retired
  key is treated as stale config and dropped on load.

## Behavior contract

- Every Marvis window uses normal operating-system z-order. Nothing is
  always-on-top: the persistent bar, alert toast, picker, palette, and
  Settings/onboarding window included.
- A window can still come to the front when explicitly shown or focused;
  normal z-order means it does not remain pinned above unrelated apps
  afterward.
- `bring_to_front` defaults to `CmdOrCtrl+Alt+Space`: Cmd+Option+Space on
  macOS and Ctrl+Alt+Space on Windows/Linux.
- Pressing `bring_to_front` brings the bar forward and gives it keyboard
  focus in whichever shape it already has (collapsed pill, input pill,
  permission card, or open card). It does not mutate that shape.
- If the bar is intentionally hidden for onboarding, the hotkey does not
  force it visible. The existing platform window focus behavior is already
  a no-op for hidden windows.
- The other global hotkeys keep their existing actions.

## Implementation shape

- `windows/build.rs`: remove the shared `.always_on_top(true)` builder flag
  and update the window contract comments.
- `windows/pool.rs` / `windows/build.rs`: remove explicit
  `set_always_on_top` promotion/demotion for the alert and prefs windows,
  including the prefs focus-follows-float event arm.
- `config::default_hotkeys`: replace `toggle_input` with
  `bring_to_front = "CmdOrCtrl+Alt+Space"`. Existing merge logic then drops
  legacy `toggle_input` entries automatically because only current default
  action names survive deserialization.
- `hotkey.rs`: replace `Action::ToggleInput` with `Action::BringToFront`,
  map the new config name, and update registration tests.
- `dispatch.rs`: dispatch `BringToFront` through the existing
  `window_focus_bar` behavior. Do not emit `bar:toggle-input` for this
  hotkey.
- Keep `bar:toggle-input` as the explicit menu-driven Start Conversation
  signal. `menus.rs` keeps the menu item but stops labeling it with a
  global accelerator.
- Settings → Hotkeys replaces the **Start conversation** row with **Bring
  Marvis to front**, still rebindable through the existing `config_set`
  flow.
- Update source comments and current user-facing product documentation
  that describe Marvis as always-on-top.

## Error handling and edge cases

- Invalid or duplicate rebinds continue through the existing hotkey
  validation, delta-swap, warning, and rollback paths; no new error model
  is introduced.
- A hand-edited config containing `toggle_input` does not fail to load. It
  is ignored as a stale key and `bring_to_front` receives its default or
  user-written value.
- The hotkey is gate-independent like the other chrome-level bindings, but
  because hidden windows cannot be focused it cannot expose the bar during
  onboarding.

## Verification

- Update Rust tests covering default hotkeys, action mapping, binding
  order, rebinding delta plans, and stale config keys.
- Add or update a source-contract assertion that overlay window code no
  longer pins `always_on_top`.
- Run `cargo test` in `apps/native/src-tauri`.
- Run `bun test` in `apps/native` to ensure the webview suite remains
  green, including the independently modified ProviderCard tests.
- Do not stage, revert, or overwrite the existing uncommitted prompt,
  agent, package, and ProviderCard changes.
