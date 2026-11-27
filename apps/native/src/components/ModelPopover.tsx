/**
 * The shared model+effort popover — the Agents-tab card's model field
 * and the bar's ModelChip both open it. MODEL row (select over the live
 * list, else `suggestedModels` datalist, else free-text), EFFORT row
 * (only when the def exposes a surface), footer (Synced-from-CLI badge
 * + a settings deep-link). Model listing self-fetches on mount.
 */
import { useEffect, useLayoutEffect, useRef, useState } from 'react';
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
  const [dir, setDir] = useState(placement);
  const ref = useRef<HTMLDivElement>(null);

  // `placement` is only the preferred direction — a card near the
  // window's bottom edge would open `down` below the fold. Measure and
  // flip to whichever side actually has room.
  useLayoutEffect(() => {
    const el = ref.current;
    const anchor = el?.parentElement;
    if (!el || !anchor) return;
    const r = anchor.getBoundingClientRect();
    if (!r.bottom) return;
    const need = el.offsetHeight + 8;
    const below = window.innerHeight - r.bottom;
    const above = r.top;
    setDir(
      placement === 'down'
        ? below >= need || below >= above
          ? 'down'
          : 'up'
        : above >= need || above >= below
          ? 'up'
          : 'down',
    );
  }, [placement, models.length]);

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

  const options =
    rememberedModel && !models.includes(rememberedModel)
      ? [rememberedModel, ...models]
      : models;
  const hasEffort = !!def.effortOptions?.length || !!def.effortFree;
  // `''` commits too — it's the free-text path back to the provider
  // default, same as the select's `''` option.
  const commitModel = (v: string) => onModel(v.trim());

  return (
    <div
      ref={ref}
      className={cn(
        'absolute right-0 z-50 max-h-[60vh] w-60 overflow-y-auto rounded-xl border border-border bg-surface p-3 shadow-lg',
        dir === 'up' ? 'bottom-full mb-2' : 'top-full mt-2',
      )}>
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
    </div>
  );
};
