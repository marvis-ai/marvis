/// <reference types="bun-types" />
import { afterEach, beforeEach, expect, test } from 'bun:test';
import { GlobalWindow } from 'happy-dom';
import { act } from 'react';
import { useInAppHotkeys } from '@/hooks/useInAppHotkeys';

const win = new GlobalWindow();
Object.assign(globalThis, {
  window: win,
  document: win.document,
  navigator: win.navigator,
  IS_REACT_ACT_ENVIRONMENT: true,
});
const { createRoot } = await import('react-dom/client');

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

const Probe = ({
  hotkeys,
  handlers,
}: {
  hotkeys: Record<string, string>;
  handlers: Parameters<typeof useInAppHotkeys>[1];
}) => {
  useInAppHotkeys(hotkeys, handlers);
  return null;
};

const press = (init: KeyboardEventInit) => {
  const event = new window.KeyboardEvent('keydown', {
    bubbles: true,
    cancelable: true,
    ...init,
  });
  window.dispatchEvent(event);
  return event;
};

test('a matching chord dispatches once and repeat keydowns are ignored', async () => {
  let history = 0;
  await act(async () =>
    root.render(
      <Probe
        hotkeys={{ show_history: 'Cmd+Alt+H' }}
        handlers={{ toggle_capture: () => {}, show_history: () => history++, toggle_lock: () => {} }}
      />,
    ),
  );
  const event = press({
    key: 'h',
    code: 'KeyH',
    metaKey: true,
    altKey: true,
  });
  expect(history).toBe(1);
  expect(event.defaultPrevented).toBe(true);
  press({ key: 'h', code: 'KeyH', metaKey: true, altKey: true, repeat: true });
  expect(history).toBe(1);
});

test('the fixed settings chord keeps priority over a duplicate rebind', async () => {
  let capture = 0;
  await act(async () =>
    root.render(
      <Probe
        hotkeys={{ toggle_capture: 'Cmd+Comma' }}
        handlers={{ toggle_capture: () => capture++, show_history: () => {}, toggle_lock: () => {} }}
      />,
    ),
  );
  press({ key: ',', code: 'Comma', metaKey: true });
  expect(capture).toBe(0);
});
