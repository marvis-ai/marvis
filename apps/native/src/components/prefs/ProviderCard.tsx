/**
 * One provider row in the failover list (DESIGN.md §6 "Saved endpoints
 * register in Settings → Providers with masked key"). The head is a flex
 * row: drag grip (failover priority — the parent list owns the DnD
 * wiring) · dot + name + state + chevron (the expander) · "answering"
 * marker on the provider that would answer right now · the enabled
 * switch.
 * The body holds the key field, endpoint fields for the compatible
 * provider, and the model picker.
 *
 * Key hygiene (same contract as the retired mini panel): the input is
 * `type="password"`, cleared on successful save, and only ever renders
 * the backend's `…last4` mask — a typed key never echoes back into the
 * DOM. Save is validate-then-store: `model_validate_key` probes without
 * persisting; only `keystore_set_key` writes `keys.json`.
 *
 * The compatible provider differs in four ways: a name + base URL pair
 * in `config.toml` (`compat.*`), a wire API mode (`compat.api_mode`), an
 * optional key (open local endpoints), and a free-text model field with
 * its live `/models` listing attached as a datalist — no static catalog
 * exists for an arbitrary endpoint.
 *
 * Cli providers (local coding-agent CLIs) have no key field at all:
 * the row's state comes from `agents_status` — the collapsed head shows
 * the brand tile, catalog pills, and the picked model (only a missing
 * binary earns a "not installed" note) while the open body shows the
 * resolved path + version, or the install hint. A card whose binary is
 * missing grays and its switch locks off, whatever the config's enabled
 * flag says. Their model+effort fields are inline rows opening the
 * shared `ModelPopover` in its model or effort surface.
 *
 * Model memory is per-provider (`providers.models.<id>`): the picker
 * persists this row's model; which provider actually answers is decided
 * by `providers.order` — the `answering` marker labels that row.
 */
import { useEffect, useState } from 'react';
import type { DragEvent, KeyboardEvent } from 'react';
import { ChevronDownIcon, ChevronRightIcon, GripVerticalIcon, Input } from '@marvis/ui';
import {
  configSet,
  type CompatApiMode,
  keystoreRemoveKey,
  keystoreSetKey,
  logJs,
  modelGetSelected,
  modelListAvailable,
  modelSetSelected,
  modelValidateKey,
  providerSetEffort,
  windowShowSettings,
} from '@/lib/commands';
import {
  CLI_BINS,
  compatApiMode,
  compatGenerationPath,
  providerLabel,
  type ProviderDef,
} from '@/lib/providers';
import {
  BTN_LG,
  BTN_LINK,
  BTN_LINK_LG,
  BTN_OUTLINE,
  BTN_PRIMARY,
  FIELD,
  LBL,
  MODEL_SEL,
  NUM,
  PROV_CARD,
  PROV_ERR,
  PROV_NOTE,
  SPIN,
  cn,
} from '@/lib/classes';
import { ModelPopover } from '@/components/ModelPopover';
import { ProviderIcon } from '@/components/ProviderIcon';
import { Seg, Switch } from './bits';
import type { PrefsData } from './types';

const URL_RE = /^https?:\/\//i;

/** The DnD wiring `ProvidersTab` hands each row — the grip is the drag
 * source (whole-row `draggable` would break the body's text inputs) and
 * the row is the drop target. */
export interface ProviderDrag {
  grip: {
    onDragStart: (e: DragEvent) => void;
    onDragEnd: (e: DragEvent) => void;
    onKeyDown: (e: KeyboardEvent) => void;
  };
  row: {
    onDragOver: (e: DragEvent) => void;
    onDragLeave: (e: DragEvent) => void;
    onDrop: (e: DragEvent) => void;
  };
  /** This row is the one in flight — dims it. */
  active: boolean;
  /** This row is the current drop target — accent edge. */
  over: boolean;
}

export const ProviderCard = ({
  def,
  data,
  enabled,
  isPrimary,
  onToggleEnabled,
  drag,
}: {
  def: ProviderDef;
  data: PrefsData;
  enabled: boolean;
  isPrimary: boolean;
  onToggleEnabled: (on: boolean) => void;
  drag: ProviderDrag;
}) => {
  const { status, config } = data;

  const [open, setOpen] = useState(false);
  const [keyInput, setKeyInput] = useState('');
  const [keyEditing, setKeyEditing] = useState(false);
  const [error, setError] = useState('');
  const [saving, setSaving] = useState(false);
  const [models, setModels] = useState<string[] | null>(null);
  const [ollamaChecked, setOllamaChecked] = useState(false);
  const [openPicker, setOpenPicker] = useState<'model' | 'effort' | null>(
    null,
  );

  // Compat endpoint fields — seeded from the loaded config (the tab only
  // renders once `config` is non-null).
  const [name, setName] = useState(config?.compat.name ?? '');
  const [baseUrl, setBaseUrl] = useState(config?.compat.base_url ?? '');
  const [modelText, setModelText] = useState(
    config?.providers.models[def.id] ?? '',
  );

  const masked = status?.keys.find(([p]) => p === def.id)?.[1] ?? null;
  const compatConfigured = !!config?.compat.base_url;
  const apiMode = compatApiMode(config?.compat.api_mode);
  /** The `agents_status` row for cli defs — detection, never stored keys. */
  const agent = def.cli ? data.agents.find((a) => a.id === def.id) : undefined;
  const isSet =
    def.id === 'ollama'
      ? false
      : def.cli
        ? (agent?.installed ?? false)
        : def.compat
          ? compatConfigured
          : !!masked;
  /** This provider's remembered model (`providers.models.<id>`). */
  const remembered = config?.providers.models[def.id] ?? '';
  /** This provider's remembered effort (`providers.efforts.<id>`). */
  const rememberedEffort = config?.providers.efforts?.[def.id] ?? '';
  /** cli defs with an effort surface render the EFFORT row — hidden
   * for gemini-cli/devin exactly as the combined popover hid it. */
  const hasEffortSurface = !!def.effortOptions?.length || !!def.effortFree;
  /** The MODEL row's source hint — live-list first: devin has both a
   * live list and aliases, and the live hint wins. */
  const modelRowLabel = def.liveModels
    ? 'Model · synced from CLI'
    : def.suggestedModels?.length
      ? 'Model · aliases'
      : 'Model';
  /** What the provider would answer with — memory or the static default
   * (hosted only; live-list providers have no static default). */
  const resolvedModel = remembered || def.defaultModel || '';

  /** Mirrors the backend's chain-usability rule: a switch can only turn
   * ON when the provider could actually answer — key where one is
   * required (hosted providers always resolve a model via the static
   * first), `base_url` + a picked model for a compatible endpoint, a
   * picked model for Ollama, a resolved binary for a cli agent.
   * Turning OFF is always allowed. */
  const usable = def.cli
    ? !!agent?.installed
    : def.id === 'ollama'
      ? remembered !== ''
      : def.compat
        ? compatConfigured && remembered !== ''
        : !!masked;
  /** Why the switch won't turn on — surfaced as the tooltip. */
  const enableHint = usable
    ? undefined
    : def.cli
      ? 'Install the CLI first'
      : def.id === 'ollama'
        ? 'Pick a model first — expand and check the daemon'
        : def.compat
          ? compatConfigured
            ? 'Pick a model first'
            : 'Set the endpoint first'
          : 'Save an API key first';

  /** A missing cli binary can't answer no matter what the config's
   * enabled flag says — the card grays and the switch locks off until
   * the binary lands on PATH. */
  const cliMissing = def.cli && !(agent?.installed ?? false);
  const switchOn = enabled && !cliMissing;

  // Prototype state text: masked key + chosen model (`…7B2q · gpt-4o`).
  // A cli head shows no path — that lives in the open body; the collapsed
  // row carries the picked model (or the 'CLI default' fallback), and a
  // missing binary keeps its detection note instead.
  const stateText = def.cli
    ? agent?.installed
      ? remembered || 'CLI default'
      : 'not installed'
    : def.id === 'ollama'
      ? 'local · no key needed'
      : def.compat
        ? compatConfigured
          ? `${masked ?? 'no key'} · ${hostLabel(config!.compat.base_url)}`
          : 'not configured'
        : masked
          ? `${masked} · ${resolvedModel}`
          : 'not set';

  const refreshModels = async () => {
    try {
      // The card's datalist/select take the flat list — groups only
      // matter to the popover's sectioned render.
      setModels((await modelListAvailable(def.id)).flatMap((g) => g.models));
    } catch {
      setModels([]);
    }
  };

  // Models load lazily on first expand and again after a save (a fresh
  // key/endpoint can change the list).
  useEffect(() => {
    if (open && models === null) {
      void refreshModels();
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [open]);

  const save = async () => {
    if (saving) {
      return;
    }
    const key = keyInput.trim();
    setError('');

    if (def.id === 'ollama') {
      setSaving(true);
      setOllamaChecked(true);
      try {
        await refreshModels();
      } finally {
        setSaving(false);
      }
      return;
    }

    if (def.compat) {
      const url = baseUrl.trim();
      if (!URL_RE.test(url)) {
        setError(
          'Base URL must start with http:// or https:// — e.g. https://api.groq.com/openai/v1',
        );
        return;
      }
      setSaving(true);
      try {
        // Persist the endpoint BEFORE validating — `model_validate_key`
        // reads `compat.base_url` server-side to build the probe.
        let c = await configSet('compat.name', name.trim());
        c = await configSet('compat.base_url', url);
        data.setConfig(c);
        const verdict = await modelValidateKey(def.id, key);
        if (!verdict.ok) {
          setError(verdict.error);
          return;
        }
        if (key) {
          data.setStatus(await keystoreSetKey(def.id, key));
          setKeyInput('');
        }
        setModels(null); // refetch — a keyed endpoint lists more models
        await refreshModels();
        // A newly-usable provider may now head the chain.
        data.setSelected(await modelGetSelected());
      } catch (e) {
        setError(typeof e === 'string' ? e : 'Save failed');
      } finally {
        setSaving(false);
      }
      return;
    }

    if (!key) {
      return;
    }
    setSaving(true);
    try {
      const verdict = await modelValidateKey(def.id, key);
      if (!verdict.ok) {
        setError(verdict.error);
        return;
      }
      data.setStatus(await keystoreSetKey(def.id, key));
      setKeyInput('');
      await refreshModels();
      data.setSelected(await modelGetSelected());
    } catch (e) {
      setError(typeof e === 'string' ? e : 'Save failed');
    } finally {
      setSaving(false);
    }
  };

  const remove = async () => {
    if (saving) {
      return;
    }
    setSaving(true);
    setError('');
    try {
      if (def.compat) {
        // Clearing the endpoint un-registers the provider; the key goes
        // with it when present.
        if (masked) {
          data.setStatus(await keystoreRemoveKey(def.id));
        }
        let c = await configSet('compat.base_url', '');
        c = await configSet('compat.name', '');
        data.setConfig(c);
        setName('');
        setBaseUrl('');
        setModels(null);
      } else {
        data.setStatus(await keystoreRemoveKey(def.id));
      }
      // Losing a key/endpoint can change the chain head — re-resolve it
      // so the "answering" marker stays honest.
      data.setSelected(await modelGetSelected());
    } catch (e) {
      setError(typeof e === 'string' ? e : 'Remove failed');
    } finally {
      setSaving(false);
    }
  };

  const setApiMode = (mode: CompatApiMode) => {
    void configSet('compat.api_mode', mode)
      .then(data.setConfig)
      .catch(() => setError('Could not save API mode'));
  };

  const chooseModel = (model: string) => {
    if (!model) {
      return;
    }
    // Returns the resolved (chain-head) selection — a non-primary row's
    // write must not relabel `data.selected`.
    void modelSetSelected(def.id, model)
      .then(data.setSelected)
      .catch(() => setError('Could not save model selection'));
  };

  /** Model options; keep a stale configured selection visible. */
  const modelOptions = (): string[] => {
    const list = models ?? [];
    return remembered && !list.includes(remembered)
      ? [remembered, ...list]
      : list;
  };

  const saveLabel =
    def.id === 'ollama'
      ? 'Check daemon'
      : def.compat
        ? 'Validate endpoint'
        : masked
          ? 'Replace'
          : 'Validate & save';

  const label = providerLabel(def.id, name || config?.compat.name || '');

  /** One popover element per surface — only one row's popover is open
   * at a time (`openPicker`), and the element mounts inside that row's
   * trigger wrapper so the anchor measurement pins to the right field. */
  const renderPopover = (surface: 'model' | 'effort') => (
    <ModelPopover
      surface={surface}
      def={def}
      rememberedModel={remembered}
      rememberedEffort={rememberedEffort}
      placement='down'
      onModel={(v) => {
        logJs(`[model-pick] set ${def.id} ${JSON.stringify(v)}`);
        void modelSetSelected(def.id, v)
          .then((sel) => {
            logJs(`[model-pick] resolved ${JSON.stringify(sel)}`);
            data.setSelected(sel);
          })
          .catch((e) => logJs(`[model-pick] set FAILED ${String(e)}`));
        setOpenPicker(null);
      }}
      onEffort={(v, close) => {
        // Every emission commits; only deliberate gestures close. The
        // opencode free-text input blurs on this very trigger's
        // mousedown — closing on that blur meant the trailing click
        // reopened the popover and it could never be closed.
        void providerSetEffort(def.id, v)
          .then(data.setConfig)
          .catch((e) => logJs(`[effort-pick] set FAILED ${String(e)}`));
        if (close) {
          setOpenPicker(null);
        }
      }}
      onOpenSettings={() => void windowShowSettings('providers.agents')}
      onClose={() => setOpenPicker(null)}
    />
  );

  return (
    <div
      data-prov-row
      className={cn(
        PROV_CARD,
        drag.over
          ? 'border-accent'
          : open
            ? 'border-[color-mix(in_oklch,var(--accent)_50%,var(--border))]'
            : 'border-border',
        drag.active ? 'opacity-40' : !switchOn && 'opacity-55',
      )}
      {...drag.row}>
      <div className='flex items-center gap-2.5'>
        <span
          className='grid flex-none cursor-grab place-items-center rounded text-muted-foreground select-none [-webkit-user-drag:element] active:cursor-grabbing focus-visible:outline-2 focus-visible:outline-accent focus-visible:outline-offset-1'
          draggable
          role='button'
          tabIndex={0}
          title='Drag to set failover priority — ↑/↓ also moves'
          aria-label={`Reorder ${label}`}
          {...drag.grip}>
          <GripVerticalIcon className='size-3.25' />
        </span>
        <button
          type='button'
          className='flex min-w-0 flex-1 cursor-pointer items-center gap-2.5 border-0 bg-transparent p-0 text-left text-inherit'
          aria-expanded={open}
          onClick={() => setOpen((o) => !o)}>
          <span
            className={cn(
              'size-1.75 flex-none rounded-full',
              isSet || def.id === 'ollama'
                ? 'bg-accent'
                : 'bg-[color-mix(in_oklch,var(--fg)_20%,transparent)]',
            )}
          />
          {def.cli && (
            <span
              data-agent-tile
              className='grid size-7 flex-none place-items-center rounded-md border border-border bg-fg-soft'>
              <ProviderIcon
                provider={def.id}
                className='size-4'
              />
            </span>
          )}
          <span className='text-[13.5px] font-semibold'>{label}</span>
          {def.cli &&
            def.badges?.map((b) => (
              <span
                key={b}
                className='flex-none rounded-full border border-border px-1.5 py-px text-[10px] font-medium text-muted-foreground'>
                {b}
              </span>
            ))}
          <span
            className={cn(
              'ml-auto max-w-65 truncate font-mono text-[10.5px]',
              isSet ? 'text-foreground' : 'text-muted-foreground',
            )}>
            {stateText}
          </span>
          <span className='grid flex-none place-items-center text-muted-foreground'>
            <ChevronRightIcon
              className={cn(
                'size-3 transition-transform duration-(--motion-fast) ease-(--ease) motion-reduce:transition-none',
                open && 'rotate-90',
              )}
            />
          </span>
        </button>
        {isPrimary && (
          <span className='flex flex-none items-center gap-1 text-[10.5px] font-medium text-accent'>
            <span className='size-1.5 rounded-full bg-accent' />
            answering
          </span>
        )}
        {/* The hint rides a wrapper — tooltips on a `disabled` button
            don't fire reliably. */}
        <span title={enableHint}>
          <Switch
            checked={switchOn}
            onChange={onToggleEnabled}
            disabled={!switchOn && !usable}
            ariaLabel={`${switchOn ? 'Disable' : 'Enable'} ${label}`}
          />
        </span>
      </div>

      <div className={cn('pt-3', open ? 'animate-fade-in' : 'hidden')}>
        {def.compat && (
          <>
            {compatConfigured && (
              <p className={cn(PROV_NOTE, 'mt-0 mb-2.5')}>
                endpoint ·{' '}
                <span className={NUM}>{config!.compat.base_url}</span>
              </p>
            )}
            <div className='mb-2 flex flex-col gap-2'>
              <Input
                className={FIELD}
                value={name}
                onChange={(e) => setName(e.target.value)}
                placeholder='Provider name — e.g. Groq, OpenRouter, vLLM'
                autoComplete='off'
                aria-label='Compatible provider name'
              />
              <Input
                className={FIELD}
                value={baseUrl}
                onChange={(e) => setBaseUrl(e.target.value)}
                onKeyDown={(e) => e.key === 'Enter' && void save()}
                placeholder='Base URL — e.g. https://api.groq.com/openai/v1'
                autoComplete='off'
                spellCheck={false}
                aria-label='Compatible base URL'
              />
            </div>
            <div className='mb-2 flex items-center gap-2'>
              <span className={LBL}>API</span>
              <Seg
                options={[
                  { id: 'auto', label: 'Auto' },
                  { id: 'responses', label: 'Responses' },
                  { id: 'chat', label: 'Chat' },
                ]}
                value={apiMode}
                onChange={setApiMode}
                ariaLabel='Compatible endpoint API mode'
              />
            </div>
          </>
        )}

        {def.cli &&
          (agent?.installed ? (
            <>
              <p className={cn(PROV_NOTE, 'mt-0 mb-2.5')}>
                <span className={NUM}>{agent.resolved_path}</span>
                {agent.version && (
                  <>
                    {' '}
                    · <span className={NUM}>{agent.version}</span>
                  </>
                )}
              </p>
              {/* The resolved spawn cwd (`agents.workdir` → per-agent
                  override → $HOME) — read-only: the CLI runs its own
                  tools there while only the text reply reaches the chat. */}
              <p className={cn(PROV_NOTE, 'mt-0 mb-2.5')}>
                workdir · <span className={NUM}>{agent.workdir}</span> — the
                CLI runs its own tools there; chat shows text only
              </p>
            </>
          ) : (
            <p className={cn(PROV_NOTE, 'mt-0 mb-2.5')}>
              {CLI_BINS[def.id] ?? def.id} not found on PATH — install it and
              reopen Settings
            </p>
          ))}

        {def.id !== 'ollama' && !def.cli && (
          <div className='mt-1.5 flex items-center gap-1.5'>
            {/* A saved key fills the field as the backend's `…last4`
                mask (readOnly, type=text so the mask stays readable);
                focus flips to a fresh password entry. The mask is the
                only form a key ever takes in the DOM — plaintext never
                echoes back. */}
            <Input
              className={FIELD}
              type={keyEditing || keyInput ? 'password' : 'text'}
              readOnly={!keyEditing && masked !== null}
              autoComplete='off'
              value={keyEditing || keyInput ? keyInput : (masked ?? '')}
              onFocus={() => setKeyEditing(true)}
              onBlur={() => setKeyEditing(false)}
              onChange={(e) => setKeyInput(e.target.value)}
              onKeyDown={(e) => e.key === 'Enter' && void save()}
              placeholder={
                def.compat
                  ? def.keyPlaceholder
                  : masked
                    ? 'Replace key'
                    : def.keyPlaceholder
              }
              aria-label={`${label} API key`}
            />
            <button
              type='button'
              className={cn(BTN_LG, BTN_PRIMARY)}
              disabled={saving || (!def.compat && !keyInput.trim())}
              onClick={() => void save()}>
              {saving ? (
                <>
                  <span className={SPIN} />
                  Validating…
                </>
              ) : (
                saveLabel
              )}
            </button>
          </div>
        )}
        {def.id === 'ollama' && (
          <div className='mt-1.5 flex items-center gap-1.5'>
            <span className={cn(PROV_NOTE, 'mt-0 flex-1')}>
              Reads the daemon's <span className={NUM}>/api/tags</span> —
              nothing leaves this Mac.
            </span>
            <button
              type='button'
              className={cn(BTN_LG, BTN_OUTLINE)}
              disabled={saving}
              onClick={() => void save()}>
              {saving ? (
                <>
                  <span className={SPIN} />
                  Checking…
                </>
              ) : (
                saveLabel
              )}
            </button>
          </div>
        )}

        {masked && !def.compat && (
          <p className={PROV_NOTE}>
            Shown masked — the plaintext key never re-enters the DOM.{' '}
            <button
              type='button'
              className={cn(BTN_LINK_LG, BTN_LINK)}
              disabled={saving}
              onClick={() => void remove()}>
              Remove key
            </button>
          </p>
        )}
        {def.compat && compatConfigured && (
          <p className={PROV_NOTE}>
            Posts to{' '}
            <span className={NUM}>
              {config!.compat.base_url}/{compatGenerationPath(apiMode)}
            </span>
            {apiMode === 'auto'
              ? ' · falls back to chat/completions when unsupported'
              : ''}
            {masked ? ` · key ${masked}` : ' · no key — open endpoint'}.{' '}
            <button
              type='button'
              className={cn(BTN_LINK_LG, BTN_LINK)}
              disabled={saving}
              onClick={() => void remove()}>
              Remove endpoint
            </button>
          </p>
        )}
        {error && <p className={PROV_ERR}>{error}</p>}
        {def.id === 'ollama' &&
          ollamaChecked &&
          (models?.length ?? 0) === 0 && (
            <p className={PROV_NOTE}>
              No models — is the Ollama daemon running?
            </p>
          )}

        {def.cli ? (
          <div className='mt-2.5 flex flex-col gap-2'>
            <div className='flex items-center gap-2'>
              <span className={LBL}>{modelRowLabel}</span>
              <span className='relative flex min-w-0 flex-1'>
                {/* The trigger sits outside the popover's portal, so its
                    own mousedown would reach the document-level outside-press
                    listener and close the picker before this click lands —
                    the click would then reopen instead of toggling closed. */}
                <button
                  type='button'
                  aria-label={`${label} model picker`}
                  className={cn(
                    FIELD,
                    'flex cursor-pointer items-center gap-1.5 text-left',
                    !remembered && 'text-muted-foreground',
                  )}
                  onMouseDown={(e) => e.stopPropagation()}
                  onClick={() =>
                    setOpenPicker((p) => (p === 'model' ? null : 'model'))
                  }>
                  <span className='min-w-0 flex-1 truncate'>
                    {remembered || 'CLI default'}
                  </span>
                  <ChevronDownIcon className='size-3 flex-none text-muted-foreground' />
                </button>
                {openPicker === 'model' && renderPopover('model')}
              </span>
            </div>
            {hasEffortSurface && (
              <div className='flex items-center gap-2'>
                <span className={LBL}>Effort</span>
                <span className='relative flex min-w-0 flex-1'>
                  {/* Same guard as the model trigger: keep this press's
                      mousedown from the popover's outside-press listener or
                      the click reopens rather than toggling closed. */}
                  <button
                    type='button'
                    aria-label={`${label} effort picker`}
                    className={cn(
                      FIELD,
                      'flex cursor-pointer items-center gap-1.5 text-left',
                      !rememberedEffort && 'text-muted-foreground',
                    )}
                    onMouseDown={(e) => e.stopPropagation()}
                    onClick={() =>
                      setOpenPicker((p) => (p === 'effort' ? null : 'effort'))
                    }>
                    <span className='min-w-0 flex-1 truncate'>
                      {rememberedEffort || 'Default'}
                    </span>
                    <ChevronDownIcon className='size-3 flex-none text-muted-foreground' />
                  </button>
                  {openPicker === 'effort' && renderPopover('effort')}
                </span>
              </div>
            )}
          </div>
        ) : (
          <div className='mt-2.5 flex items-center gap-2'>
            <span className={LBL}>Model</span>
            {def.compat ? (
              <>
                <Input
                  className={FIELD}
                  list={`models-${def.id}`}
                  value={modelText}
                  onChange={(e) => setModelText(e.target.value)}
                  onBlur={() => modelText.trim() && chooseModel(modelText.trim())}
                  onKeyDown={(e) =>
                    e.key === 'Enter' &&
                    modelText.trim() &&
                    chooseModel(modelText.trim())
                  }
                  placeholder='model id — e.g. llama-3.3-70b-versatile'
                  autoComplete='off'
                  aria-label='Compatible model id'
                />
                <datalist id={`models-${def.id}`}>
                  {(models ?? []).map((m) => (
                    <option
                      key={m}
                      value={m}
                    />
                  ))}
                </datalist>
              </>
            ) : (
              <select
                className={MODEL_SEL}
                value={resolvedModel}
                disabled={
                  saving ||
                  modelOptions().length === 0 ||
                  (!isSet && def.id !== 'ollama')
                }
                onChange={(e) => chooseModel(e.target.value)}
                aria-label={`${label} model`}>
                <option value=''>
                  {models === null
                    ? 'Loading…'
                    : modelOptions().length === 0
                      ? 'No models found'
                      : 'Select model'}
                </option>
                {modelOptions().map((m) => (
                  <option
                    key={m}
                    value={m}>
                    {m}
                  </option>
                ))}
              </select>
            )}
          </div>
        )}
      </div>
    </div>
  );
};

/** `https://api.groq.com/openai/v1` → `api.groq.com` — the row's compact
 * endpoint label (no scheme, no path). */
const hostLabel = (url: string): string =>
  url.replace(/^https?:\/\//i, '').split(/[/:?#]/)[0] ?? url;
