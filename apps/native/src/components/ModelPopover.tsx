/**
 * The shared model+effort popover — the Agents-tab card's model field
 * and the bar's ModelChip both open it. MODEL row (a DOM listbox over
 * the live list, plus free-text for cli defs), EFFORT row (only when
 * the def exposes a surface), footer (Synced-from-CLI badge + a
 * settings deep-link). Model listing self-fetches on mount.
 *
 * Native <select>/<datalist> are deliberately avoided — their popups
 * are native overlays that can fail to appear inside a fixed portal in
 * the frameless webview. The listbox is plain buttons; nothing can
 * suppress it.
 *
 * Positioning: the popover is PORTALED to `document.body` and placed
 * with `position: fixed` measured from an invisible anchor marker —
 * an `absolute` box inside the card's scroll column can be clipped by
 * `overflow`, trapped by a stacking context, or opened below the fold;
 * none of that applies here. `placement` stays the preferred side.
 */
import { useEffect, useLayoutEffect, useRef, useState } from 'react';
import { createPortal } from 'react-dom';
import { CheckIcon, Input } from '@marvis/ui';
import { modelListAvailable } from '@/lib/commands';
import type { ProviderDef } from '@/lib/providers';
import { FIELD, LBL, NUM, PROV_NOTE, cn } from '@/lib/classes';

const OPT =
  'flex w-full cursor-pointer items-center gap-2 px-2 py-1.5 text-left font-mono text-[11.5px] text-foreground transition-colors duration-(--motion-fast) hover:bg-fg-soft';

const Opt = ({
  label,
  selected,
  onPick,
}: {
  label: string;
  selected: boolean;
  onPick: () => void;
}) => (
  <button
    type='button'
    role='option'
    aria-selected={selected}
    className={OPT}
    // mousedown-preventDefault keeps the free-text input from blurring —
    // a blur would commit the stale text AND unmount the row before its
    // click could land the actual pick.
    onMouseDown={(e) => e.preventDefault()}
    onClick={onPick}>
    <span className='min-w-0 flex-1 truncate'>{label}</span>
    {selected && <CheckIcon className='size-3 flex-none text-accent' />}
  </button>
);

export const ModelPopover = ({
  def,
  rememberedModel,
  rememberedEffort,
  placement,
  onModel,
  onEffort,
  onOpenSettings,
  onClose,
}: {
  def: ProviderDef;
  rememberedModel: string;
  rememberedEffort: string;
  placement: 'up' | 'down';
  onModel: (v: string) => void;
  onEffort: (v: string) => void;
  onOpenSettings: () => void;
  onClose: () => void;
}) => {
  const [models, setModels] = useState<string[]>([]);
  const [modelText, setModelText] = useState(rememberedModel);
  const [pos, setPos] = useState<{ top: number; left: number } | null>(
    null,
  );
  const anchorRef = useRef<HTMLSpanElement>(null);
  const ref = useRef<HTMLDivElement>(null);

  useEffect(() => {
    void modelListAvailable(def.id)
      .then(setModels)
      .catch(() => setModels([]));
  }, [def.id]);

  // Outside-click + Escape close.
  useEffect(() => {
    const onDown = (e: MouseEvent) => {
      if (ref.current && !ref.current.contains(e.target as Node)) onClose();
    };
    const onKey = (e: KeyboardEvent) => e.key === 'Escape' && onClose();
    document.addEventListener('click', onDown);
    document.addEventListener('keydown', onKey);
    return () => {
      document.removeEventListener('click', onDown);
      document.removeEventListener('keydown', onKey);
    };
  }, [onClose]);

  // Measure the anchor marker's parent (the trigger's wrapper) and pin
  // the portaled popover to it. Flip to whichever side fits; when the
  // anchor is scrolled out of / unmounted (zero rect) keep it hidden.
  const place = () => {
    const anchor = anchorRef.current?.parentElement;
    const el = ref.current;
    if (!anchor || !el) return;
    const a = anchor.getBoundingClientRect();
    if (!a.bottom) {
      setPos(null);
      return;
    }
    const need = el.offsetHeight + 8;
    const below = window.innerHeight - a.bottom;
    const above = a.top;
    const down =
      placement === 'down'
        ? below >= need || below >= above
        : !(above >= need || above >= below);
    setPos({
      top: down ? a.bottom + 8 : a.top - 8 - el.offsetHeight,
      left: Math.min(
        Math.max(a.right - el.offsetWidth, 8),
        Math.max(window.innerWidth - el.offsetWidth - 8, 8),
      ),
    });
  };
  useLayoutEffect(place, [placement, models.length]);
  useEffect(() => {
    window.addEventListener('scroll', place, true);
    window.addEventListener('resize', place);
    return () => {
      window.removeEventListener('scroll', place, true);
      window.removeEventListener('resize', place);
    };
  });

  const options =
    rememberedModel && !models.includes(rememberedModel)
      ? [rememberedModel, ...models]
      : models;
  // Live filter — the free-text input doubles as it for cli defs; llm
  // defs get a dedicated filter field. Needed at devin's ~750 rows.
  const [q, setQ] = useState('');
  const ql = q.trim().toLowerCase();
  const filtered = ql
    ? options.filter((m) => m.toLowerCase().includes(ql))
    : options;
  const hasEffort = !!def.effortOptions?.length || !!def.effortFree;
  // `''` commits too — it's the free-text path back to the provider
  // default, same as the select's `''` option.
  const commitModel = (v: string) => onModel(v.trim());

  return (
    <>
      <span
        ref={anchorRef}
        aria-hidden='true'
        className='pointer-events-none absolute right-0 top-full h-0 w-0'
      />
      {createPortal(
        <div
          ref={ref}
          className='fixed z-50 max-h-[60vh] w-60 overflow-y-auto rounded-xl border border-border bg-surface p-3 shadow-lg'
          style={{
            top: pos?.top ?? 0,
            left: pos?.left ?? 0,
            visibility: pos ? 'visible' : 'hidden',
          }}>
          <p className={LBL}>Model</p>
          {(def.cli || options.length > 0) && (
            <Input
              className={cn(FIELD, 'mt-1')}
              list={def.cli ? `mp-${def.id}` : undefined}
              value={def.cli ? modelText : q}
              onChange={(e) => {
                if (def.cli) setModelText(e.target.value);
                setQ(e.target.value);
              }}
              onBlur={() => def.cli && commitModel(modelText)}
              onKeyDown={(e) =>
                def.cli && e.key === 'Enter' && commitModel(modelText)
              }
              placeholder={
                options.length > 0
                  ? def.cli
                    ? 'Filter or type a model id…'
                    : 'Filter models…'
                  : 'model — blank uses the CLI’s default'
              }
              autoComplete='off'
              aria-label={`${def.label} model`}
            />
          )}
          {options.length > 0 && (
            <div
              role='listbox'
              aria-label={`${def.label} model`}
              className='mt-1 max-h-56 overflow-y-auto rounded-lg border border-border bg-input-well py-0.5'>
              <Opt
                label={def.cli ? 'CLI default' : 'Default'}
                selected={rememberedModel === ''}
                onPick={() => onModel('')}
              />
              {filtered.map((m) => (
                <Opt
                  key={m}
                  label={m}
                  selected={rememberedModel === m}
                  onPick={() => onModel(m)}
                />
              ))}
              {filtered.length === 0 && (
                <p className='px-2 py-1.5 text-[11px] text-muted-foreground'>
                  No matches
                </p>
              )}
            </div>
          )}
          {def.cli && (
            <datalist id={`mp-${def.id}`}>
              {(def.suggestedModels ?? []).map((m) => (
                <option key={m} value={m} />
              ))}
            </datalist>
          )}

          {hasEffort && (
            <>
              <p className={cn(LBL, 'mt-2.5')}>Effort</p>
              {def.effortFree ? (
                <>
                  <Input
                    className={cn(FIELD, 'mt-1')}
                    defaultValue={rememberedEffort}
                    onBlur={(e) => onEffort(e.target.value.trim())}
                    onKeyDown={(e) =>
                      e.key === 'Enter' &&
                      onEffort((e.target as HTMLInputElement).value.trim())
                    }
                    placeholder='variant — needs a model set'
                    disabled={!rememberedModel}
                    aria-label={`${def.label} effort`}
                  />
                  {!rememberedModel && (
                    <p className={cn(PROV_NOTE, 'mt-1')}>requires a model set</p>
                  )}
                </>
              ) : (
                <div
                  role='listbox'
                  aria-label={`${def.label} effort`}
                  className='mt-1 overflow-y-auto rounded-lg border border-border bg-input-well py-0.5'>
                  <Opt
                    label='Default'
                    selected={rememberedEffort === ''}
                    onPick={() => onEffort('')}
                  />
                  {(def.effortOptions ?? []).map((o) => (
                    <Opt
                      key={o}
                      label={o}
                      selected={rememberedEffort === o}
                      onPick={() => onEffort(o)}
                    />
                  ))}
                </div>
              )}
            </>
          )}

          <div className='mt-2.5 flex items-center justify-between'>
            {def.cli && models.length > 0 ? (
              <span className={cn(NUM, 'text-[10px] text-muted-foreground')}>
                Synced from CLI
              </span>
            ) : (
              <span />
            )}
            <button
              type='button'
              className='cursor-pointer text-[11px] font-medium text-accent hover:underline'
              onClick={onOpenSettings}>
              Execution settings
            </button>
          </div>
        </div>,
        document.body,
      )}
    </>
  );
};
