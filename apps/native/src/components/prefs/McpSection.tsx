/**
 * McpSection — the Tools tab's MCP server list. Rows persist as
 * `[[mcp.servers]]` in config.toml through whole-list `mcp.servers`
 * writes (the `prompts.custom` pattern — confirmed-list ref plus a
 * serialized write chain); runtime state reads from `mcp_status` and
 * Reload re-spawns everything through `mcp_reload`. Servers spawn
 * LAZILY — a row the model has never needed reads "not started", and
 * edits apply on the next Ask or Reload (no respawn on save). `env`
 * is plaintext in config.toml like every non-secret pref — never put
 * real secrets in it.
 */
import { useEffect, useRef, useState } from 'react';
import { RefreshCwIcon, Trash2Icon } from '@marvis/ui';
import {
  configGet,
  configSet,
  mcpReload,
  mcpStatus,
  type McpServerPref,
  type McpServerStatus,
} from '@/lib/commands';
import { EV_CONFIG_CHANGED, useTauriEvent } from '@/lib/events';
import { parseMcpServersJson, serializeMcpServers } from '@/lib/mcp-json';
import {
  BTN_OUTLINE,
  BTN_PRIMARY,
  BTN_SM,
  ICON_BTN,
  PRF_ROW,
  PRF_ROWS,
  PROV_ERR,
  PR_LABEL,
  PR_SUB,
  cn,
} from '@/lib/classes';
import { PrefRow, Switch } from './bits';

const INPUT =
  'w-full rounded-lg border border-border bg-input-well px-2.5 py-1.5 text-[12.5px] text-foreground outline-none transition-[border-color,box-shadow] duration-(--motion-fast) ease-(--ease) focus:border-accent focus:shadow-(--focus-ring)';

/** What the empty textarea offers — the exact wrapper shape providers
 *  document, so a first paste is verbatim. */
const JSON_EXAMPLE = `{
  "mcpServers": {
    "fs": {
      "command": "npx",
      "args": ["-y", "@modelcontextprotocol/server-filesystem", "/path/to/dir"]
    }
  }
}`;

/** One editor draft — args/env edit as line-oriented text and parse on
 *  save: args one per line, env as `KEY=VALUE` lines. */
interface Draft {
  name: string;
  command: string;
  argsText: string;
  envText: string;
}

const draftFor = (s?: McpServerPref): Draft => ({
  name: s?.name ?? '',
  command: s?.command ?? '',
  argsText: (s?.args ?? []).join('\n'),
  envText: Object.entries(s?.env ?? {})
    .map(([k, v]) => `${k}=${v}`)
    .join('\n'),
});

/** Parse the draft into a row — server-side validation is authoritative
 *  (`validate_mcp_servers`); the client only rejects shape it can't
 *  even represent (env lines without `=`). */
const parseDraft = (
  draft: Draft,
): { row?: McpServerPref; error?: string } => {
  const args = draft.argsText
    .split('\n')
    .map((l) => l.trimEnd())
    .filter((l) => l.length > 0);
  const env: Record<string, string> = {};
  for (const line of draft.envText.split('\n')) {
    const trimmed = line.trim();
    if (!trimmed) continue;
    const eq = trimmed.indexOf('=');
    if (eq <= 0) {
      return { error: `env line ${JSON.stringify(trimmed)} needs KEY=VALUE` };
    }
    env[trimmed.slice(0, eq)] = trimmed.slice(eq + 1);
  }
  return {
    row: {
      name: draft.name.trim(),
      command: draft.command.trim(),
      args,
      env,
    },
  };
};

/** The state badge's text — alive carries the connected-tool count,
 *  dead its error, and a never-needed server reads honestly as not
 *  started (lazy spawn). */
const stateLine = (s?: McpServerStatus): string => {
  if (s?.state === 'disabled') return 'disabled — enable to spawn on next use';
  if (!s || s.state === 'not_spawned') return 'not started — spawns on first use';
  if (s.state === 'dead') return `dead — ${s.error ?? 'unknown error'}`;
  return `${s.tools.length} tool${s.tools.length === 1 ? '' : 's'}`;
};

export const McpSection = () => {
  const [servers, setServers] = useState<McpServerPref[]>([]);
  const [status, setStatus] = useState<McpServerStatus[]>([]);
  const [error, setError] = useState('');
  const [saveError, setSaveError] = useState('');
  const [editing, setEditing] = useState<Draft | null>(null);
  /** The row name being edited — `null`-ish for a new row (rename =
   *  replace in place at the same list slot). */
  const [editingName, setEditingName] = useState<string | null>(null);
  const [reloading, setReloading] = useState(false);
  const [mode, setMode] = useState<'form' | 'json'>('form');
  const [jsonDraft, setJsonDraft] = useState('');
  /** False only until the first `config_get` lands — entering JSON mode
   *  before then would snapshot an empty confirmed list, and saving it
   *  would wipe the real servers. Never resets: later refreshes only
   *  refine the list. */
  const [loaded, setLoaded] = useState(false);
  /** In-flight serialized writes — JSON entry gates on quiescence so the
   *  snapshot can't resurrect a row whose removal write hasn't landed. */
  const [pendingWrites, setPendingWrites] = useState(0);
  /** True from a successful JSON parse until its write settles — the
   *  textarea and Save/Cancel stay inert so the settling write's
   *  mode/error transitions can't land in a re-entered editing context. */
  const [saving, setSaving] = useState(false);
  const confirmed = useRef<McpServerPref[]>([]);
  const writes = useRef(Promise.resolve());

  const refresh = () => {
    void configGet()
      .then((c) => {
        confirmed.current = c.mcp.servers ?? [];
        setServers(c.mcp.servers ?? []);
        setLoaded(true);
      })
      .catch(() => setError('Could not load MCP servers'));
    void mcpStatus()
      .then((r) => setStatus(r.servers))
      .catch(() => {});
  };
  // eslint-disable-next-line react-hooks/exhaustive-deps
  useEffect(refresh, []);
  useTauriEvent(EV_CONFIG_CHANGED, refresh);

  /** Whole-list writes, serialized — build the next list only after the
   *  previous write confirmed (the PresetsTab pattern). A rejected
   *  write leaves the confirmed list intact and never wedges the chain. */
  const write = (update: (current: McpServerPref[]) => McpServerPref[]) => {
    setPendingWrites((n) => n + 1);
    const result = writes.current.then(async () => {
      const config = await configSet('mcp.servers', update(confirmed.current));
      confirmed.current = config.mcp.servers ?? [];
      setServers(config.mcp.servers ?? []);
    });
    writes.current = result.catch(() => {});
    // Exactly once per write, success or failure — kept off the chain so
    // the count never wedges behind a queued write.
    const settle = () => setPendingWrites((n) => n - 1);
    void result.then(settle, settle);
    return result;
  };

  // Discard the draft when its row disappears from the confirmed list,
  // including when the removal arrives through config refresh.
  if (editing && editingName !== null && !servers.some((s) => s.name === editingName)) {
    setEditing(null);
    setEditingName(null);
    setSaveError('');
  }

  const startNew = () => {
    setEditingName(null);
    setSaveError('');
    setEditing(draftFor());
  };

  const save = () => {
    if (!editing) return;
    const { row, error: parseError } = parseDraft(editing);
    setSaveError(parseError ?? '');
    if (!row) return;
    void write((current) => {
      if (editingName === null) return [...current, row];
      // The form never edits `disabled` — the row switch owns it — so
      // the replacement carries the row's CURRENT flag, read here at
      // write time (after any queued toggle write has landed in
      // `current`), never a snapshot from when Edit was clicked. The
      // lookup uses the original name so a rename still finds its row;
      // a vanished row writes without the key.
      const existing = current.find((s) => s.name === editingName);
      const merged = existing?.disabled ? { ...row, disabled: true } : row;
      return current.map((s) => (s.name === editingName ? merged : s));
    })
      .then(() => setEditing(null))
      .catch((e) => setSaveError(typeof e === 'string' ? e : 'Save failed'));
  };

  const reload = () => {
    setReloading(true);
    setError('');
    void mcpReload()
      .then((r) => setStatus(r.servers))
      .catch(() => setError('Reload failed'))
      .finally(() => setReloading(false));
  };

  /** Entering JSON mode snapshots the confirmed list — never the
   *  in-flight write state — so the textarea always opens from the same
   *  rows the form shows. */
  const enterJson = () => {
    setSaveError('');
    setJsonDraft(serializeMcpServers(confirmed.current));
    setMode('json');
  };

  const cancelJson = () => {
    setSaveError('');
    setMode('form');
  };

  /** Whole-list replace through the existing serialized chain — the
   *  JSON document IS the list, so the update ignores `current`.
   *  Server-side validate_mcp_servers stays authoritative; its
   *  rejection keeps the draft in JSON mode. */
  const saveJson = () => {
    const { rows, error: parseError } = parseMcpServersJson(jsonDraft);
    setSaveError(parseError ?? '');
    if (!rows) return;
    setSaving(true);
    void write(() => rows)
      .then(() => {
        setSaving(false);
        setMode('form');
      })
      .catch((e) => {
        setSaving(false);
        setSaveError(typeof e === 'string' ? e : 'Save failed');
      });
  };

  const commandLine = (s: McpServerPref) => [s.command, ...(s.args ?? [])].join(' ');

  /** The editor body, shared by both placements: inline under the row
   *  being edited (existing server), or in the bottom slot (new server). */
  const editorFields = editing ? (
    <>
      <div className='flex gap-2'>
        <input
          aria-label='Server name'
          maxLength={32}
          placeholder='Name — a-z 0-9 -'
          className={cn(INPUT, 'w-40')}
          value={editing.name}
          onChange={(e) => setEditing({ ...editing, name: e.target.value })}
        />
        <input
          aria-label='Server command'
          placeholder='Command — e.g. npx'
          className={INPUT}
          value={editing.command}
          onChange={(e) => setEditing({ ...editing, command: e.target.value })}
        />
      </div>
      <textarea
        aria-label='Server args'
        placeholder={'Args — one per line, e.g.\n-y\n@modelcontextprotocol/server-filesystem'}
        className={cn(INPUT, 'min-h-16 resize-y font-mono text-[11.5px] leading-relaxed')}
        value={editing.argsText}
        onChange={(e) => setEditing({ ...editing, argsText: e.target.value })}
      />
      <textarea
        aria-label='Server env'
        placeholder={'Env — KEY=VALUE per line (optional). Plaintext in config.toml — no real secrets.'}
        className={cn(INPUT, 'min-h-10 resize-y font-mono text-[11.5px] leading-relaxed')}
        value={editing.envText}
        onChange={(e) => setEditing({ ...editing, envText: e.target.value })}
      />
      {saveError && <p className={PROV_ERR}>{saveError}</p>}
      <div className='flex justify-end gap-2'>
        <button
          type='button'
          className={cn(BTN_SM, BTN_OUTLINE)}
          onClick={() => setEditing(null)}>
          Cancel
        </button>
        <button
          type='button'
          className={cn(BTN_SM, BTN_PRIMARY)}
          disabled={!editing.name.trim() || !editing.command.trim()}
          onClick={save}>
          {editingName === null ? 'Add server' : 'Save'}
        </button>
      </div>
    </>
  ) : null;

  return (
    <>
      <div className='mt-6 mb-2 flex items-center justify-between'>
        <h3 className='text-[13px] font-[550]'>MCP servers</h3>
        <span className='inline-flex items-center gap-2'>
          <span className='inline-flex rounded-lg border border-border p-0.5'>
            {(['form', 'json'] as const).map((m) => (
              <button
                key={m}
                type='button'
                className={cn(
                  'rounded-md px-2 py-0.5 text-[11px] transition-colors disabled:opacity-40',
                  mode === m ? 'bg-input-well text-foreground' : 'text-muted-foreground',
                )}
                disabled={
                  mode === 'json' ||
                  (m === 'json' && (editing !== null || !loaded || pendingWrites > 0))
                }
                onClick={() => (m === 'json' ? enterJson() : setMode('form'))}>
                {m === 'form' ? 'Form' : 'JSON'}
              </button>
            ))}
          </span>
          <button
            type='button'
            aria-label='Reload MCP servers'
            className={cn(BTN_SM, BTN_OUTLINE, 'inline-flex items-center gap-1.5')}
            disabled={reloading}
            onClick={reload}>
            <RefreshCwIcon className='size-3' />
            {reloading ? 'Reloading…' : 'Reload'}
          </button>
        </span>
      </div>
      <p className={PR_SUB}>
        Stdio MCP servers — their tools join the list above as{' '}
        <code>mcp:name:tool</code> and pass the same approval gate. Servers
        spawn on first use; edits apply on the next Ask or Reload.
      </p>

      {mode === 'json' ? (
        <div className={PRF_ROWS}>
          <div className={cn(PRF_ROW, 'flex-col items-stretch gap-2.5 border-b-0')}>
            <textarea
              aria-label='MCP servers JSON'
              placeholder={JSON_EXAMPLE}
              spellCheck={false}
              disabled={saving}
              className={cn(INPUT, 'min-h-56 resize-y font-mono text-[11.5px] leading-relaxed')}
              value={jsonDraft}
              onChange={(e) => setJsonDraft(e.target.value)}
            />
            <p className={PR_SUB}>
              Standard <code>mcpServers</code> format — paste a provider's snippet verbatim.
              Env values are plaintext in config.toml — no real secrets.
            </p>
            {saveError && <p className={cn(PROV_ERR, 'whitespace-pre-line')}>{saveError}</p>}
            <div className='flex justify-end gap-2'>
              <button
                type='button'
                className={cn(BTN_SM, BTN_OUTLINE)}
                disabled={saving}
                onClick={cancelJson}>
                Cancel
              </button>
              <button
                type='button'
                className={cn(BTN_SM, BTN_PRIMARY)}
                disabled={saving}
                onClick={saveJson}>
                Save
              </button>
            </div>
          </div>
        </div>
      ) : (
      <div className={PRF_ROWS}>
        {servers.map((s) => {
          const st = status.find((r) => r.name === s.name);
          return (
            <div key={s.name}>
              <PrefRow
                label={s.name}
                sub={
                    <>
                      <span className='line-clamp-2'>{commandLine(s)}</span>
                      {stateLine(st)}
                    </>
                }>
                <Switch
                  checked={!s.disabled}
                  ariaLabel={`${s.disabled ? 'Enable' : 'Disable'} ${s.name}`}
                  disabled={pendingWrites > 0}
                  onChange={() =>
                    void write((current) =>
                      current.map((x) => {
                        if (x.name !== s.name) return x;
                        const next = { ...x };
                        if (next.disabled) delete next.disabled;
                        else next.disabled = true;
                        return next;
                      }),
                    ).catch(() => {})
                  }
                />
                <button
                  type='button'
                  className={cn(BTN_SM, BTN_OUTLINE)}
                  onClick={() => {
                    setEditingName(s.name);
                    setSaveError('');
                    setEditing(draftFor(s));
                  }}>
                  Edit
                </button>
                <button
                  type='button'
                  aria-label={`Remove ${s.name}`}
                  className={ICON_BTN}
                  onClick={() =>
                    void write((current) => current.filter((x) => x.name !== s.name)).catch(
                      () => {},
                    )
                  }>
                  <Trash2Icon className='size-3.5' />
                </button>
              </PrefRow>
              {st && st.tools.length > 0 && (
                <div className='border-b border-border px-3.5 pb-2 break-words'>
                  {st.tools.map((t) => (
                    <div
                      key={t.name}
                      className='line-clamp-2 py-0.5 text-[11.5px] text-muted-foreground'>
                      <code>{t.name}</code>
                      {t.description ? ` — ${t.description}` : ''}
                      {t.granted && ' · always allowed'}
                    </div>
                  ))}
                </div>
              )}
              {editing && editingName === s.name && (
                <div data-mcp-editor className={cn(PRF_ROW, 'flex-col items-stretch gap-2.5 border-b-0')}>
                  {editorFields}
                </div>
              )}
            </div>
          );
        })}
        {servers.length === 0 && !editing && (
          <div className={cn(PRF_ROW, 'border-b-0')}>
            <div className={PR_SUB}>
              {loaded ? 'No MCP servers configured.' : 'Loading…'}
            </div>
          </div>
        )}

        {editing && editingName === null ? (
          <div data-mcp-editor className={cn(PRF_ROW, 'flex-col items-stretch gap-2.5 border-b-0')}>
            {editorFields}
          </div>
        ) : (
          <div className={cn(PRF_ROW, 'border-b-0')}>
            <div>
              <div className={PR_LABEL}>New server</div>
              <div className={PR_SUB}>
                The name becomes the <code>mcp:name:…</code> namespace for its tools.
              </div>
            </div>
            <span className='inline-flex flex-none items-center gap-2'>
              <button type='button' className={cn(BTN_SM, BTN_OUTLINE)} onClick={startNew}>
                Add server
              </button>
            </span>
          </div>
        )}
      </div>
      )}
      {error && <p className={PROV_ERR}>{error}</p>}
    </>
  );
};
