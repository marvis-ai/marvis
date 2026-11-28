import { expect, test } from 'bun:test';
import {
  acceleratorMatches,
  inAppHotkeyForEvent,
  type HotkeyEvent,
} from '@/lib/hotkeys';

const key = (key: string, mods: Partial<HotkeyEvent> = {}): HotkeyEvent => ({
  key,
  metaKey: false,
  ctrlKey: false,
  altKey: false,
  shiftKey: false,
  ...mods,
});

test('CmdOrCtrl resolves to meta on macOS and ctrl elsewhere', () => {
  const chord = 'CmdOrCtrl+Alt+Space';
  expect(
    acceleratorMatches(key(' ', { metaKey: true, altKey: true }), chord, true),
  ).toBe(true);
  expect(
    acceleratorMatches(key(' ', { ctrlKey: true, altKey: true }), chord, false),
  ).toBe(true);
  expect(
    acceleratorMatches(key(' ', { ctrlKey: true, altKey: true }), chord, true),
  ).toBe(false);
  expect(
    acceleratorMatches(key(' ', { metaKey: true, altKey: true }), chord, false),
  ).toBe(false);
});

test('modifier matching is exact', () => {
  const chord = 'CmdOrCtrl+Alt+R';
  const base = { metaKey: true, altKey: true };
  expect(acceleratorMatches(key('r', base), chord, true)).toBe(true);
  expect(acceleratorMatches(key('r', { ...base, shiftKey: true }), chord, true)).toBe(false);
  expect(acceleratorMatches(key('r', { metaKey: true }), chord, true)).toBe(false);
  expect(acceleratorMatches(key('r', { ...base, ctrlKey: true }), chord, true)).toBe(false);
});

test('physical code survives macOS option-transformed key characters', () => {
  expect(
    acceleratorMatches(
      key('®', { code: 'KeyR', metaKey: true, altKey: true }),
      'CmdOrCtrl+Alt+R',
      true,
    ),
  ).toBe(true);
});

test('letters match case-insensitively and shift is explicit', () => {
  const chord = 'CmdOrCtrl+Shift+L';
  expect(
    acceleratorMatches(key('L', { metaKey: true, shiftKey: true }), chord, true),
  ).toBe(true);
  expect(
    acceleratorMatches(key('l', { metaKey: true, shiftKey: true }), chord, true),
  ).toBe(true);
  expect(acceleratorMatches(key('l', { metaKey: true }), chord, true)).toBe(false);
});

test('symbol aliases and literal symbols match', () => {
  const mods = { metaKey: true };
  for (const accel of ['CmdOrCtrl+Slash', 'CmdOrCtrl+/']) {
    expect(acceleratorMatches(key('/', mods), accel, true)).toBe(true);
  }
  expect(acceleratorMatches(key('[', mods), 'CmdOrCtrl+[', true)).toBe(true);
  expect(acceleratorMatches(key('[', mods), 'CmdOrCtrl+BracketLeft', true)).toBe(true);
  expect(acceleratorMatches(key(',', mods), 'CmdOrCtrl+Comma', true)).toBe(true);
});

test('named keys match browser event keys', () => {
  const mods = { metaKey: true };
  expect(acceleratorMatches(key('ArrowUp', mods), 'CmdOrCtrl+Up', true)).toBe(true);
  expect(acceleratorMatches(key('Enter', mods), 'CmdOrCtrl+Enter', true)).toBe(true);
  expect(acceleratorMatches(key(' ', mods), 'CmdOrCtrl+Space', true)).toBe(true);
  expect(acceleratorMatches(key('F5', mods), 'CmdOrCtrl+F5', true)).toBe(true);
});

test('malformed accelerators never match', () => {
  const event = key('m', { metaKey: true, altKey: true });
  for (const accel of ['', 'Cmd+', 'Cmd+Alt+M+Extra', 'NotAKey+M']) {
    expect(acceleratorMatches(event, accel, true)).toBe(false);
  }
});

test('in-app duplicates resolve in row order and malformed bindings miss', () => {
  const event = key('h', { metaKey: true, altKey: true });
  expect(
    inAppHotkeyForEvent(
      event,
      {
        toggle_capture: 'CmdOrCtrl+Alt+H',
        show_history: 'CmdOrCtrl+Alt+H',
        toggle_lock: 'CmdOrCtrl+Alt+H',
      },
      true,
    ),
  ).toBe('toggle_capture');
  expect(
    inAppHotkeyForEvent(
      event,
      {
        toggle_capture: 'broken',
        show_history: 'CmdOrCtrl+Alt+H',
        toggle_lock: 'CmdOrCtrl+Alt+H',
      },
      true,
    ),
  ).toBe('show_history');
  expect(inAppHotkeyForEvent(event, {}, true)).toBe(null);
});
