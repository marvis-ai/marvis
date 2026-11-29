/**
 * Bar-local configurable hotkeys. The hook deliberately lives only in
 * the bar webview: keydown reaches it solely while that window is
 * focused, which is exactly the in-app scope — no OS-global
 * registration, no firing while the bar is hidden or Settings is focused.
 */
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
      // A held key must not toggle capture/lock repeatedly. Settings is
      // a fixed bar key, so it wins deterministically even if the user
      // rebinds an action to the same chord; other already-handled keys
      // win through `defaultPrevented`.
      const fixedSettings =
        event.key === ',' &&
        (event.metaKey || event.ctrlKey) &&
        !event.altKey &&
        !event.shiftKey;
      if (event.repeat || event.defaultPrevented || fixedSettings) return;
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
