/**
 * `?view=prefs` — the decorated 720×520 settings + onboarding window
 * (`PREFS_LABEL` in windows/mod.rs). Native traffic lights overlay the
 * liquid-glass sidebar; the content column is opaque, and the window
 * floats only while focused: it's an app window, not overlay chrome.
 * The webview
 * hosts both modes; the backend pushes `prefs:mode` on every
 * `show_prefs` and this view re-reads `prefs_mode` on mount, so a show
 * that raced the load still lands.
 *
 * Shared state (keystore status, config, model selection) loads once
 * here — both modes touch the same surface, and every mutation also
 * arrives via `keystore:changed` / `config:changed`.
 *
 * Mode switches remount the mode subtree (`key={mode}`), which is the
 * spec's "mode switch resets to step 1" — a re-run wizard starts at
 * welcome with fields re-initialized from live config.
 */
import { useCallback, useEffect, useState } from 'react';
import { getCurrentWindow } from '@tauri-apps/api/window';
import {
  agentsStatus,
  configGet,
  keystoreStatus,
  modelGetSelected,
  openDevTools,
  prefsMode,
  type AgentStatus,
  type Config,
  type KeystoreStatus,
  type ModelSelection,
} from '../lib/commands';
import {
  EV_AGENTS_STATUS,
  EV_CONFIG_CHANGED,
  EV_KEYSTORE_CHANGED,
  EV_PREFS_MODE,
  useTauriEvent,
} from '../lib/events';
import { SettingsMode } from '../components/prefs/SettingsMode';
import { Onboarding } from '../components/prefs/Onboarding';
import { RetryCard } from '../components/RetryCard';

type Mode = 'settings' | 'onboarding';

const TITLES: Record<Mode, string> = {
  settings: 'Marvis — Settings',
  onboarding: 'Marvis — Set up',
};

/** One bootstrap invoke with a deadline — a wedged command (main-thread
 *  contention, a state lock held elsewhere) must surface as a named
 *  failure, not a blank window: `Promise.all` never settles while one
 *  invoke pends and `mode === null` renders nothing. 8s covers a slow
 *  but healthy `agents_status` cli probe round. */
const BOOT_TIMEOUT_MS = 8000;
const withTimeout = <T,>(label: string, p: Promise<T>): Promise<T> =>
  Promise.race([
    p,
    new Promise<T>((_, reject) =>
      setTimeout(() => reject(new Error(`${label} timed out`)), BOOT_TIMEOUT_MS),
    ),
  ]);

const Prefs = () => {
  const [mode, setMode] = useState<Mode | null>(null);
  const [section, setSection] = useState('');
  const [status, setStatus] = useState<KeystoreStatus | null>(null);
  const [config, setConfig] = useState<Config | null>(null);
  const [selected, setSelected] = useState<ModelSelection | null>(null);
  const [agents, setAgents] = useState<AgentStatus[]>([]);
  const [bootError, setBootError] = useState(false);
  const [bootDetail, setBootDetail] = useState('');

  const bootstrap = useCallback(async () => {
    try {
      const [pm, ks, cfg, sel, ag] = await Promise.all([
        withTimeout('prefs_mode', prefsMode()),
        withTimeout('keystore_status', keystoreStatus()),
        withTimeout('config_get', configGet()),
        withTimeout('model_get_selected', modelGetSelected()),
        withTimeout('agents_status', agentsStatus()),
      ]);
      setMode(pm.mode === 'onboarding' ? 'onboarding' : 'settings');
      setSection(pm.section);
      setStatus(ks);
      setConfig(cfg);
      setSelected(sel);
      setAgents(ag);
      setBootError(false);
    } catch (e) {
      console.error('prefs bootstrap failed:', e);
      setBootDetail(e instanceof Error ? e.message : '');
      setBootError(true);
    }
  }, []);

  useEffect(() => {
    void bootstrap();
  }, [bootstrap]);

  useTauriEvent<{ mode: string; section: string }>(EV_PREFS_MODE, (p) => {
    setMode(p.mode === 'onboarding' ? 'onboarding' : 'settings');
    setSection(p.section);
  });
  useTauriEvent<KeystoreStatus>(EV_KEYSTORE_CHANGED, setStatus);
  useTauriEvent<Config>(EV_CONFIG_CHANGED, setConfig);
  // The background re-probe lands after the cached rows — swap them in.
  useTauriEvent<AgentStatus[]>(EV_AGENTS_STATUS, setAgents);

  // The backend sets the title on show_prefs; this keeps it right for
  // in-window switches (sidebar "Re-run setup", wizard "Open settings").
  useEffect(() => {
    if (mode) {
      void getCurrentWindow()
        .setTitle(TITLES[mode])
        .catch(() => {});
    }
  }, [mode]);

  const data = {
    status,
    config,
    selected,
    section,
    agents,
    setStatus,
    setConfig,
    setSelected,
    setAgents,
  };

  return (
    <div
      className='prefs-shell relative flex h-full flex-col overflow-hidden bg-background text-foreground'
      onContextMenu={(e) => {
        // Dev-only: this window has no native menu — right-click opens
        // its own web inspector. Production leaves right-click dead.
        if (import.meta.env.DEV) {
          e.preventDefault();
          void openDevTools().catch(() => {});
        }
      }}>
      {bootError ? (
        <div className='grid flex-1 place-items-center p-5'>
          <RetryCard
            onRetry={() => void bootstrap()}
            message={bootDetail ? `Failed to load — ${bootDetail}` : undefined}
          />
        </div>
      ) : mode === 'onboarding' ? (
        <Onboarding
          key='onboarding'
          data={data}
        />
      ) : mode === 'settings' ? (
        <SettingsMode
          key='settings'
          data={data}
        />
      ) : null}
    </div>
  );
};

export default Prefs;
