/**
 * Tools — the built-in catalog Ask's agentic loop can call, merged with
 * its `[tools]` state: the switch writes `disabled` (off = hidden from
 * the model), the grant badge + Revoke write `allowed` (an "Always
 * allow" grant skips the approval card). Both commands broadcast
 * `config:changed`, which doubles as the refetch trigger — the rows
 * always mirror config.toml, and the local patch keeps the click
 * instant.
 */
import { useEffect, useState } from 'react';
import {
  toolSetDisabled,
  toolSetGrant,
  toolsStatus,
  type ToolInfo,
} from '@/lib/commands';
import { EV_CONFIG_CHANGED, useTauriEvent } from '@/lib/events';
import {
  BTN_OUTLINE,
  BTN_SM,
  H2,
  PRF_ROWS,
  PROV_ERR,
  SUB,
  cn,
} from '@/lib/classes';
import { McpSection } from './McpSection';
import { PrefRow, Switch } from './bits';

export const ToolsTab = () => {
  const [tools, setTools] = useState<ToolInfo[]>([]);
  const [error, setError] = useState('');

  const refresh = () => {
    void toolsStatus()
      .then((r) => setTools(r.tools))
      .catch(() => setError('Could not load tools'));
  };
  // eslint-disable-next-line react-hooks/exhaustive-deps
  useEffect(refresh, []);
  useTauriEvent(EV_CONFIG_CHANGED, refresh);

  /** `enabled` is the switch's new state; `[tools].disabled` stores the
   *  inverse — the OFF tools. */
  const setEnabled = async (t: ToolInfo, enabled: boolean) => {
    setError('');
    try {
      await toolSetDisabled(t.name, !enabled);
      setTools((rows) =>
        rows.map((r) => (r.name === t.name ? { ...r, enabled } : r)),
      );
    } catch {
      setError(`Could not update ${t.name}`);
    }
  };

  const revoke = async (t: ToolInfo) => {
    setError('');
    try {
      await toolSetGrant(t.name, false);
      setTools((rows) =>
        rows.map((r) => (r.name === t.name ? { ...r, granted: false } : r)),
      );
    } catch {
      setError(`Could not update ${t.name}`);
    }
  };

  return (
    <>
      <h2 className={H2}>Tools</h2>
      <p className={SUB}>
        Actions Marvis can take during an Ask. Switch one off to hide it from
        the model; an always-allow grant skips the approval card — revoke it
        here to be asked again. MCP server tools appear here as <code>mcp:name:tool</code> once
        connected — they can't be individually disabled; remove or edit
        their server below instead. The same rows govern what agent CLIs
        (codex/claude/devin) may call through Marvis's local MCP bridge —
        same switches, same grants.
      </p>

      {tools.length > 0 && (
        <div className={PRF_ROWS}>
          {tools.map((t, i) => (
            <PrefRow
              key={t.name}
              label={t.name}
              sub={<span className='line-clamp-2'>{t.description}</span>}
              last={i === tools.length - 1}>
              {t.granted && (
                <>
                  <span className='flex-none rounded-full border border-border px-1.5 py-px text-[10px] font-medium text-muted-foreground'>
                    always allowed
                  </span>
                  <button
                    type='button'
                    aria-label={`Revoke ${t.name}`}
                    className={cn(BTN_SM, BTN_OUTLINE)}
                    onClick={() => void revoke(t)}>
                    Revoke
                  </button>
                </>
              )}
              {t.name.startsWith('mcp:') ? (
                <span className='flex-none rounded-full border border-border px-1.5 py-px text-[10px] font-medium text-muted-foreground'>
                  mcp
                </span>
              ) : (
                <Switch
                  checked={t.enabled}
                  onChange={(on) => void setEnabled(t, on)}
                  ariaLabel={`${t.enabled ? 'Disable' : 'Enable'} ${t.name}`}
                />
              )}
            </PrefRow>
          ))}
        </div>
      )}
      {tools.length === 0 && !error && (
        <p className='text-[12.5px] text-muted-foreground'>Loading…</p>
      )}
      {error && <p className={PROV_ERR}>{error}</p>}
      <McpSection />
    </>
  );
};
