/**
 * The shared model+effort popover — the Agents-tab card's model field
 * and the bar's ModelChip both open it. MODEL row (select over the live
 * list, else `suggestedModels` datalist, else free-text), EFFORT row
 * (only when the def exposes a surface), footer (Synced-from-CLI badge
 * + a settings deep-link). Model listing self-fetches on mount.
 *
 * Positioning: the popover is PORTALED to `document.body` and placed
 * with `position: fixed` measured from an invisible anchor marker —
 * an `absolute` box inside the card's scroll column can be clipped by
 * `overflow`, trapped by a stacking context, or opened below the fold;
 * none of that applies here. `placement` stays the preferred side.
 */
import { useEffect, useLayoutEffect, useRef, useState } from 'react';
import { createPortal } from 'react-dom';
import { Input } from '@marvis/ui';
import { modelListAvailable } from '@/lib/commands';
import type { ProviderDef } from '@/lib/providers';
import { FIELD, LBL, MODEL_SEL, NUM, PROV_NOTE, cn } from '@/lib/classes';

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
          {options.length > 0 ? (
            <select
              className={cn(MODEL_SEL, 'mt-1 w-full')}
              value={rememberedModel}
              onChange={(e) => onModel(e.target.value)}
              aria-label={`${def.label} model`}>
              <option value=''>{def.cli ? 'CLI default' : 'Default'}</option>
              {options.map((m) => (
                <option key={m} value={m}>{m}</option>
              ))}
            </select>
          ) : (
            <>
              <Input
                className={cn(FIELD, 'mt-1')}
                list={`mp-${def.id}`}
                value={modelText}
                onChange={(e) => setModelText(e.target.value)}
                onBlur={() => commitModel(modelText)}
                onKeyDown={(e) => e.key === 'Enter' && commitModel(modelText)}
                placeholder='model — blank uses the CLI’s default'
                autoComplete='off'
                aria-label={`${def.label} model`}
              />
              <datalist id={`mp-${def.id}`}>
                {(def.suggestedModels ?? []).map((m) => (
                  <option key={m} value={m} />
                ))}
              </datalist>
            </>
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
                <select
                  className={cn(MODEL_SEL, 'mt-1 w-full')}
                  value={rememberedEffort}
                  onChange={(e) => onEffort(e.target.value)}
                  aria-label={`${def.label} effort`}>
                  <option value=''>Default</option>
                  {(def.effortOptions ?? []).map((o) => (
                    <option key={o} value={o}>{o}</option>
                  ))}
                </select>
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
              className='text-[11px] font-medium text-accent hover:underline'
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
