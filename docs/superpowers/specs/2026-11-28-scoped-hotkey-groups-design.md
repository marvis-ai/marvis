# Scoped hotkey groups — design

Status: approved · Date: 2026-11-28 · Branch: `feature/add_code_agents_to_marvis`

Marvis currently registers every configurable `hotkeys.*` chord as an
OS-global shortcut. This slice narrows the global set to the two actions
that must work outside the app, keeps the remaining actions rebindable,
and groups the Settings → Hotkeys surface by scope with a description on
every row.

## Behavior contract

### Global hotkeys

These remain registered with the operating system and work while any app
is focused:

| Action | Default | Behavior |
| --- | --- | --- |
| `bring_to_front` | `CmdOrCtrl+Alt+Space` | Raises and focuses the bar without changing its shape. |
| `start_listen` | `CmdOrCtrl+Alt+T` | Starts a meeting transcription session. |

### In-app hotkeys

These remain configurable in `[hotkeys]`, but are no longer registered
with the operating system. They fire only while the bar window itself is
focused:

| Action | Default | Behavior |
| --- | --- | --- |
| `toggle_capture` | `CmdOrCtrl+Alt+R` | Starts or stops ambient screen recording. |
| `show_history` | `CmdOrCtrl+Alt+H` | Opens the conversation history card. |
| `toggle_lock` | `CmdOrCtrl+Shift+L` | Prevents or allows dragging the bar. |

Existing user customizations for these three keys remain valid; only
their scope narrows. No config migration is required because the keys and
default values stay present in `default_hotkeys()`.

“In-app” means the bar window specifically. The keys do not fire while
another application is focused, while the bar is hidden, or while only
the Settings window is focused. Capture and history keep their existing
`Gate::Main` behavior; lock remains a chrome-level bar preference.

## Implementation shape

- `hotkey.rs` maps and registers only `bring_to_front` and
  `start_listen` as `Action`s. The three in-app names are no longer
  global actions, but they remain known config keys.
- `config/prefs.rs` keeps all five defaults so existing custom bindings
  survive and Settings can rebind all five rows.
- Add a small TypeScript accelerator matcher, tested in isolation, that
  interprets the same user-facing accelerator spellings the Settings
  capture UI can write: modifiers, `CmdOrCtrl`, letters, digits, function
  keys, named editing/navigation keys, and punctuation tokens. Matching
  uses exact modifier state; extra modifiers do not match.
- Add a bar-side in-app hotkey hook that listens to the bar window's
  `keydown` stream, compares the configured bindings in row order, and
  invokes the matching handler. A duplicate binding therefore resolves
  deterministically to the first matching row, consistent with the Rust
  registry's existing first-wins dedupe behavior. Malformed hand-edited
  in-app bindings do not match anything.
- Add narrow command wrappers:
  - `capture_toggle` reuses the existing Rust `toggle_capture` boundary.
  - `window_toggle_lock` reuses the existing `set_bar_locked` boundary.
- History needs no new backend command: the bar pins `history` and uses
  the existing `window_set_chat_open` command.
- Menu items remain clickable. Start Listening keeps its displayed global
  accelerator. Start Screen Recording, History, and Lock Bar Position no
  longer display accelerators in menus, because those chords are not
  active system-wide.

## Settings → Hotkeys layout

The page is split into two labeled groups: **Global hotkeys** and
**In-app hotkeys**. The global group contains Bring Marvis to front and
Start Listening. The in-app group contains the three rebindable rows
first, followed by the fixed bar keys. Every row has a description.

Row copy:

| Row | Description |
| --- | --- |
| Bring Marvis to front | Raises and focuses the bar without opening the input. |
| Start Listening | Starts a meeting transcription session. |
| Start / stop screen recording | Starts or stops ambient screen recording. |
| History | Opens the conversation history card. |
| Lock bar position | Prevents or allows dragging the bar. |
| Settings | Opens Settings while the bar is active. |
| Send · new line | Enter sends; Shift+Enter adds a line. |
| Send with screenshot | Sends the Ask with the current screen frame. |

The first five rows remain clickable and rebindable through the existing
`config_set` flow. While a row is armed, the capture hint appears in
addition to the description rather than replacing it. The fixed rows are
display-only as before.

## Documentation and comments

Update source comments plus `apps/native/README.md` and
`apps/native/DESIGN.md` so they no longer describe screen recording,
history, or lock as global hotkeys. The docs should identify only Bring
Marvis to front and Start Listening as global.

## Verification

- Rust tests cover the reduced global action mapping, registration order,
  rebinding delta behavior, stale-key handling, continued presence of all
  five config defaults, and registration of the two new commands.
- TypeScript tests cover accelerator matching, including `CmdOrCtrl`,
  exact modifiers, letters, named keys, punctuation, malformed bindings,
  and duplicate-binding order.
- Settings tests cover both group headings, row order, descriptions, and
  the continued rebindable state of the first five rows.
- Run `cargo test` in `apps/native/src-tauri`, `bun test` in
  `apps/native`, and `bun run check-types` in `apps/native`.
- Do not stage or overwrite unrelated user edits, including the current
  provider-icon/test work or the untracked direct-agent-images spec.
