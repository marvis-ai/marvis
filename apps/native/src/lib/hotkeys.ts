/**
 * Accelerator matching for the bar-local hotkeys. This mirrors the
 * Rust `parse_accelerator` grammar closely enough for the bindings the
 * rebind UI can write (plus the same named/symbol keys when hand-edited),
 * but it intentionally has no global-shortcut dependency: these chords
 * are matched only by keydown events inside the focused bar webview.
 */

export type InAppHotkeyId = 'toggle_capture' | 'show_history' | 'toggle_lock';

/** Settings row order — deterministic winner when two rows share a chord. */
export const IN_APP_HOTKEY_ORDER: InAppHotkeyId[] = [
  'toggle_capture',
  'show_history',
  'toggle_lock',
];

/** The modifier/key fields accelerator matching needs from KeyboardEvent. */
export interface HotkeyEvent {
  key: string;
  /** Physical key (`KeyR`, `Digit1`, `Slash`…) — modifiers-independent,
   *  unlike macOS Option-transformed `key` values such as `®`. */
  code?: string;
  metaKey: boolean;
  ctrlKey: boolean;
  altKey: boolean;
  shiftKey: boolean;
}

type Mod = 'cmd' | 'ctrl' | 'alt' | 'shift' | 'cmdOrCtrl';

type ParsedAccelerator = Record<Mod, boolean> & { key: string };

const MODIFIERS: Record<string, Mod> = {
  cmd: 'cmd',
  command: 'cmd',
  meta: 'cmd',
  super: 'cmd',
  ctrl: 'ctrl',
  control: 'ctrl',
  alt: 'alt',
  option: 'alt',
  shift: 'shift',
  cmdorctrl: 'cmdOrCtrl',
};

const KEY_ALIASES: Record<string, string> = {
  arrowup: 'up',
  up: 'up',
  arrowdown: 'down',
  down: 'down',
  arrowleft: 'left',
  left: 'left',
  arrowright: 'right',
  right: 'right',
  enter: 'enter',
  return: 'enter',
  space: 'space',
  spacebar: 'space',
  ' ': 'space',
  tab: 'tab',
  backspace: 'backspace',
  delete: 'delete',
  escape: 'escape',
  esc: 'escape',
  slash: '/',
  bracketleft: '[',
  bracketright: ']',
  backslash: '\\',
  backquote: '`',
  comma: ',',
  period: '.',
  minus: '-',
  equal: '=',
  semicolon: ';',
  quote: "'",
};

/** Accelerator token / `KeyboardEvent.key` → one canonical key name.
 *  Unknown long tokens fail closed instead of accidentally matching a
 *  browser key the Rust grammar would have rejected. */
const normalizeKey = (token: string): string | null => {
  const lower = token.toLowerCase();
  const alias = KEY_ALIASES[lower];
  if (alias) return alias;
  if (/^key[a-z]$/.test(lower)) return lower.slice(3);
  if (/^digit\d$/.test(lower)) return lower.slice(5);
  if (/^f(?:[1-9]|1\d|2[0-4])$/.test(lower)) return lower;
  if (token.length === 1) return lower;
  return null;
};

const parseAccelerator = (accelerator: string): ParsedAccelerator | null => {
  const parsed = {
    cmd: false,
    ctrl: false,
    alt: false,
    shift: false,
    cmdOrCtrl: false,
  };
  let key: string | null = null;
  for (const raw of accelerator.split('+')) {
    const token = raw.trim();
    if (!token) return null;
    const mod = MODIFIERS[token.toLowerCase()];
    if (mod) {
      parsed[mod] = true;
      continue;
    }
    if (key !== null) return null;
    key = normalizeKey(token);
    if (key === null) return null;
  }
  return key === null ? null : { ...parsed, key };
};

const platformIsMac = () =>
  typeof navigator !== 'undefined' && navigator.userAgent.includes('Mac');

/** Whether a keydown exactly matches an accelerator string. Modifier
 *  state is exact — an extra Shift/Ctrl/Alt/Meta makes the chord miss.
 *  `CmdOrCtrl` resolves to Meta on macOS and Ctrl elsewhere. */
export const acceleratorMatches = (
  event: HotkeyEvent,
  accelerator: string | undefined,
  isMac = platformIsMac(),
): boolean => {
  if (!accelerator) return false;
  const parsed = parseAccelerator(accelerator);
  // Prefer the physical code: the Rust accelerator grammar is code-shaped
  // (`KeyR`), and on macOS Option can transform `event.key` into a
  // composition character even while Command/Ctrl is held.
  const eventKey =
    (event.code ? normalizeKey(event.code) : null) ?? normalizeKey(event.key);
  if (!parsed || eventKey === null) return false;
  const wantMeta = parsed.cmd || (isMac && parsed.cmdOrCtrl);
  const wantCtrl = parsed.ctrl || (!isMac && parsed.cmdOrCtrl);
  return (
    event.metaKey === wantMeta &&
    event.ctrlKey === wantCtrl &&
    event.altKey === parsed.alt &&
    event.shiftKey === parsed.shift &&
    eventKey === parsed.key
  );
};

/** The first configured in-app action whose binding matches this keydown.
 *  Malformed hand-edited bindings simply do not match. */
export const inAppHotkeyForEvent = (
  event: HotkeyEvent,
  hotkeys: Record<string, string> | undefined,
  isMac = platformIsMac(),
): InAppHotkeyId | null => {
  for (const action of IN_APP_HOTKEY_ORDER) {
    if (acceleratorMatches(event, hotkeys?.[action], isMac)) {
      return action;
    }
  }
  return null;
};
