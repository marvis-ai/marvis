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
      // A held key must not toggle capture/lock repeatedly; an already
      // handled fixed key (notably Cmd/Ctrl+,) keeps priority.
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
