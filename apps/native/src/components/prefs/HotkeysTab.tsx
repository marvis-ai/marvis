/**
 * Hotkeys — two scopes of rebindable `hotkeys.*` chords plus the fixed
 * keys the bar webview owns. Global chords are registered with the OS;
 * in-app chords are matched only while the bar itself is focused. Click
 * a rebindable binding to arm its row: the next chord becomes the
 * accelerator (a modifier is required — a bare key would hijack normal
 * typing), Esc cancels. Writes go through `config_set`; global writes
 * delta-swap the registered set.
 */
import { useEffect, useState } from 'react';
import { configSet } from '@/lib/commands';
import { H2, PRF_ROWS, SUB, cn } from '@/lib/classes';
import { Kbd, PrefRow } from './bits';
import type { PrefsData } from './types';

type BindingAction = { id: string; label: string; description: string };

const GLOBAL_ACTIONS: BindingAction[] = [
  {
    id: 'bring_to_front',
    label: 'Bring Marvis to front',
    description: 'Raises and focuses the bar without opening the input.',
  },
  {
    id: 'start_listen',
    label: 'Start Listening',
    description: 'Starts a meeting transcription session.',
  },
];

const IN_APP_ACTIONS: BindingAction[] = [
  {
    id: 'toggle_capture',
    label: 'Start / stop screen recording',
    description: 'Starts or stops ambient screen recording.',
  },
  {
    id: 'show_history',
    label: 'History',
    description: 'Opens the conversation history card.',
  },
  {
    id: 'toggle_lock',
    label: 'Lock bar position',
    description: 'Prevents or allows dragging the bar.',
  },
];

/** The bar webview's fixed bindings — displayed, never rebindable. */
const FIXED: { label: string; sub: string; accels: string[] }[] = [
  {
    label: 'Settings',
    sub: 'Opens Settings while the bar is active.',
    accels: ['CmdOrCtrl+,'],
  },
  {
    label: 'Send · new line',
    sub: 'Enter sends; Shift+Enter adds a line.',
    accels: ['Enter', 'Shift+Enter'],
  },
  {
    label: 'Send with screenshot',
    sub: 'Sends the Ask with the current screen frame.',
    accels: ['CmdOrCtrl+Enter'],
  },
];

/** Keys that are a modifier being held, not a bindable key press. */
const HELD_MODIFIERS = new Set([
  'Meta',
  'Control',
  'Alt',
  'Shift',
  'CapsLock',
  'Fn',
]);

/** Keyboard event → the accelerator token `parse_accelerator`
 * accepts. Prefer the physical `code`: macOS Option can transform
 * `key` into composition characters (`®` for KeyR), while the Rust
 * accelerator grammar is physical-key shaped. Letters digits and the
 * spec's symbol set pass verbatim (letters uppercased); arrows and
 * friends get named. */
const keyToken = (key: string, code?: string): string | null => {
  const named: Record<string, string> = {
    Enter: 'Enter',
    Tab: 'Tab',
    Backspace: 'Backspace',
    Delete: 'Delete',
    ArrowUp: 'Up',
    ArrowDown: 'Down',
    ArrowLeft: 'Left',
    ArrowRight: 'Right',
    Space: 'Space',
    ' ': 'Space',
  };
  const punctuation: Record<string, string> = {
    Slash: '/',
    BracketLeft: '[',
    BracketRight: ']',
    Backslash: '\\',
    Backquote: '`',
    Comma: ',',
    Period: '.',
    Minus: '-',
    Equal: '=',
    Semicolon: ';',
    Quote: "'",
  };
  if (code) {
    if (/^Key[A-Z]$/.test(code)) return code.slice(3);
    if (/^Digit\d$/.test(code)) return code.slice(5);
    if (named[code]) return named[code];
    if (punctuation[code]) return punctuation[code];
    if (/^F\d{1,2}$/.test(code)) return code;
  }
  if (named[key]) {
    return named[key];
  }
  if (key.length === 1) {
    return /[a-z]/.test(key) ? key.toUpperCase() : key;
  }
  return /^F\d{1,2}$/.test(key) ? key : null;
};

const GROUP =
  'mb-1 mt-4 font-mono text-[10px] font-medium uppercase tracking-[0.08em] text-muted-foreground';

export const HotkeysTab = ({ data }: { data: PrefsData }) => {
  const hk = data.config?.hotkeys ?? {};
  /** The action id currently listening for a chord. */
  const [listening, setListening] = useState<string | null>(null);
  const [hint, setHint] = useState<string | null>(null);

  useEffect(() => {
    if (!listening) {
      return;
    }
    const onKey = (e: KeyboardEvent) => {
      e.preventDefault();
      e.stopPropagation();
      if (e.key === 'Escape') {
        setListening(null);
        setHint(null);
        return;
      }
      if (HELD_MODIFIERS.has(e.key)) {
        return; // still holding modifiers — keep listening
      }
      const mods = [
        e.metaKey && 'Cmd',
        e.ctrlKey && 'Ctrl',
        e.altKey && 'Alt',
        e.shiftKey && 'Shift',
      ].filter(Boolean) as string[];
      if (mods.length === 0) {
        setHint('Add ⌘, ⌃ or ⌥ — a bare key would fire while typing');
        return;
      }
      const token = keyToken(e.key, e.code);
      if (!token) {
        return;
      }
      const accel = [...mods, token].join('+');
      if (accel === hk[listening]) {
        // The existing chord — keep it. For a global binding this press
        // may already have fired the real action through the OS.
        setListening(null);
        setHint(null);
        return;
      }
      setListening(null);
      setHint(null);
      void configSet(`hotkeys.${listening}`, accel)
        .then(data.setConfig)
        .catch(() => setHint("That chord doesn't parse — try another"));
    };
    window.addEventListener('keydown', onKey, true);
    return () => window.removeEventListener('keydown', onKey, true);
    // `listening`/`hk` are read fresh per render's closure — the listener
    // re-arms whenever the armed action or the bindings change.
  }, [listening, hk]);

  const bindingRow = (a: BindingAction, last = false) => {
    const accel = hk[a.id];
    const armed = listening === a.id;
    return (
      <PrefRow
        key={a.id}
        label={a.label}
        sub={
          <>
            {a.description}
            {armed && (
              <span className='mt-0.5 block text-accent'>
                {hint ?? 'press a shortcut with ⌘, ⌃ or ⌥'}
              </span>
            )}
          </>
        }
        last={last}>
        <button
          type='button'
          className={cn(
            'cursor-pointer rounded-md border-0 bg-transparent p-0',
            armed && 'shadow-(--focus-ring)',
          )}
          title='Click to rebind'
          onClick={() => {
            setListening(armed ? null : a.id);
            setHint(null);
          }}>
          <Kbd accel={accel ?? ''} />
        </button>
      </PrefRow>
    );
  };

  return (
    <>
      <h2 className={H2}>Hotkeys</h2>
      <p className={SUB}>
        Global chords work anywhere. In-app chords fire while the bar is
        focused. Click a binding, then press the new one; Esc cancels.
      </p>

      <h3 className={GROUP}>Global hotkeys</h3>
      <div className={PRF_ROWS}>
        {GLOBAL_ACTIONS.map((a, i) =>
          bindingRow(a, i === GLOBAL_ACTIONS.length - 1),
        )}
      </div>

      <h3 className={GROUP}>In-app hotkeys</h3>
      <div className={PRF_ROWS}>
        {IN_APP_ACTIONS.map((a) => bindingRow(a))}
        {FIXED.map((f, i) => (
          <PrefRow
            key={f.label}
            label={f.label}
            sub={f.sub}
            last={i === FIXED.length - 1}>
            {f.accels.map((accel) => (
              <Kbd
                key={accel}
                accel={accel}
              />
            ))}
          </PrefRow>
        ))}
      </div>
    </>
  );
};
