/**
 * The cli card's model/effort popover — the expanded provider row's
 * MODEL and EFFORT fields each open it with a `surface` filtering
 * which section renders: model (search + grouped listbox + datalist)
 * or effort (fixed-options listbox / free-text variant). Model listing
 * self-fetches on mount — but only in the model surface; the effort
 * surface never invokes `model_list_available`.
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
import { logJs, modelListAvailable } from '@/lib/commands';
import type { ModelGroup } from '@/lib/commands';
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
  surface,
  placement,
  onModel,
  onEffort,
  onOpenSettings,
  onClose,
}: {
  def: ProviderDef;
  rememberedModel: string;
  rememberedEffort: string;
  surface: 'model' | 'effort';
  placement: 'up' | 'down';
  onModel: (v: string) => void;
  /** `close` reports the gesture, not just the value: deliberate picks
   * (a listbox click, Enter) pass true; the free-text blur passes false
   * — the webview blurs a focused input on ANY button mousedown
   * (including the effort trigger's own press), so a blur-driven close
   * would make the trigger reopen its own popover instead of closing
   * it. Committing is unaffected — every emission is a write. */
  onEffort: (v: string, close: boolean) => void;
  onOpenSettings: () => void;
  onClose: () => void;
}) => {
  const [groups, setGroups] = useState<ModelGroup[]>([]);
  const [q, setQ] = useState('');
  const [pos, setPos] = useState<{ top: number; left: number } | null>(
    null,
  );
  const anchorRef = useRef<HTMLSpanElement>(null);
  const ref = useRef<HTMLDivElement>(null);

  useEffect(() => {
    // The effort surface renders no model UI — skip the fetch entirely.
    if (surface !== 'effort') {
      void modelListAvailable(def.id)
        .then((list) => {
          logJs(`[model-pick] mount+list ${def.id}: ${list.length} groups`);
          setGroups(list);
        })
        .catch((e) => {
          logJs(`[model-pick] list FAILED ${def.id}: ${String(e)}`);
          setGroups([]);
        });
    }
    return () => logJs(`[model-pick] unmount ${def.id}`);
  }, [def.id, surface]);

  // Outside-press + Escape close. `mousedown`, not `click`: the pill's
  // click that mounts this popover keeps bubbling to `document`, and a
  // `click` listener registered during that same dispatch sees the
  // opening gesture as an outside click and closes instantly — the
  // `mousedown` for that gesture already fired before we exist.
  useEffect(() => {
    const onDown = (e: MouseEvent) => {
      if (ref.current && !ref.current.contains(e.target as Node)) onClose();
    };
    const onKey = (e: KeyboardEvent) => e.key === 'Escape' && onClose();
    document.addEventListener('mousedown', onDown);
    document.addEventListener('keydown', onKey);
    return () => {
      document.removeEventListener('mousedown', onDown);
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
  // Re-place when the list or the filter changes the popover's height —
  // a flipped-up box anchors by its bottom edge, so a shrinking list
  // must pull it back down or it detaches from the trigger.
  useLayoutEffect(place, [placement, groups, q]);
  useEffect(() => {
    const a = anchorRef.current?.parentElement?.getBoundingClientRect();
    logJs(
      `[model-pick] pos ${JSON.stringify(pos)} anchor=${
        a ? `${Math.round(a.top)},${Math.round(a.bottom)}` : 'none'
      } viewport=${window.innerWidth}x${window.innerHeight} el=${ref.current ? `${ref.current.offsetWidth}x${ref.current.offsetHeight}` : 'none'}`,
    );
  }, [pos]);
  useEffect(() => {
    window.addEventListener('scroll', place, true);
    window.addEventListener('resize', place);
    return () => {
      window.removeEventListener('scroll', place, true);
      window.removeEventListener('resize', place);
    };
  });

  const all = groups.flatMap((g) => g.models);
  // Live filter — typing narrows every group at once; needed at devin's
  // ~750 rows. The input is search-only: a typed id commits on Enter,
  // never on blur — search text must not become the selection.
  const ql = q.trim().toLowerCase();
  const match = (m: string) => !ql || m.toLowerCase().includes(ql);
  const filteredGroups = groups
    .map((g) => ({ ...g, models: g.models.filter(match) }))
    .filter((g) => g.models.length > 0);
  // A remembered pick missing from the live list stays pinned above the
  // groups so the selection never looks lost.
  const rememberedMissing =
    rememberedModel !== '' && !all.includes(rememberedModel);
  const hasList = all.length > 0 || rememberedMissing;
  const noMatch =
    ql !== '' && filteredGroups.length === 0 && !match(rememberedModel);
  const hasEffort = !!def.effortOptions?.length || !!def.effortFree;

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
          {surface === 'model' && <p className={LBL}>Model</p>}
          {surface === 'model' && (def.cli || all.length > 0) && (
            <Input
              className={cn(FIELD, 'mt-1 focus:shadow-none')}
              list={def.cli ? `mp-${def.id}` : undefined}
              value={q}
              onChange={(e) => setQ(e.target.value)}
              onKeyDown={(e) =>
                def.cli && e.key === 'Enter' && onModel(q.trim())
              }
              placeholder={
                all.length > 0
                  ? def.cli
                    ? 'Filter or type a model id…'
                    : 'Filter models…'
                  : 'model — blank uses the CLI’s default'
              }
              autoComplete='off'
              aria-label={`${def.label} model`}
            />
          )}
          {surface === 'model' && hasList && (
            <div
              role='listbox'
              aria-label={`${def.label} model`}
              className='mt-1 max-h-56 overflow-y-auto rounded-lg border border-border bg-input-well py-0.5'>
              <Opt
                label={def.cli ? 'CLI default' : 'Default'}
                selected={rememberedModel === ''}
                onPick={() => onModel('')}
              />
              {rememberedMissing && match(rememberedModel) && (
                <Opt
                  label={rememberedModel}
                  selected
                  onPick={() => onModel(rememberedModel)}
                />
              )}
              {filteredGroups.map((g, gi) => (
                <div
                  key={g.label || `flat-${gi}`}
                  role='group'
                  aria-label={g.label || undefined}>
                  {g.label !== '' && (
                    <p className='sticky top-0 bg-input-well px-2 pt-1.5 pb-0.5 text-[10px] font-semibold uppercase tracking-wider text-muted-foreground'>
                      {g.label}
                    </p>
                  )}
                  {g.models.map((m) => (
                    <Opt
                      key={m}
                      label={m}
                      selected={rememberedModel === m}
                      onPick={() => {
                        logJs(
                          `[model-pick] pick ${def.id}: ${JSON.stringify(m)}`,
                        );
                        onModel(m);
                      }}
                    />
                  ))}
                </div>
              ))}
              {noMatch && (
                <p className='px-2 py-1.5 text-[11px] text-muted-foreground'>
                  No matches
                </p>
              )}
            </div>
          )}
          {surface === 'model' && def.cli && (
            <datalist id={`mp-${def.id}`}>
              {(def.suggestedModels ?? []).map((m) => (
                <option key={m} value={m} />
              ))}
            </datalist>
          )}

          {surface === 'effort' && hasEffort && (
            <>
              <p className={cn(LBL, 'mt-2.5')}>Effort</p>
              {def.effortFree ? (
                <>
                  <Input
                    className={cn(FIELD, 'mt-1')}
                    defaultValue={rememberedEffort}
                    onBlur={(e) => onEffort(e.target.value.trim(), false)}
                    onKeyDown={(e) =>
                      e.key === 'Enter' &&
                      onEffort((e.target as HTMLInputElement).value.trim(), true)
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
                    onPick={() => onEffort('', true)}
                  />
                  {(def.effortOptions ?? []).map((o) => (
                    <Opt
                      key={o}
                      label={o}
                      selected={rememberedEffort === o}
                      onPick={() => onEffort(o, true)}
                    />
                  ))}
                </div>
              )}
            </>
          )}

          <div className='mt-2.5 flex items-center justify-between'>
            {def.cli && all.length > 0 ? (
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
