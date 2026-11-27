/**
 * The composer's provider+model readout — the chain head
 * (`model_get_selected`). Click opens the shared ModelPopover: model +
 * (for effort-capable agents) effort, and an "Execution settings"
 * deep-link into the right Providers sub-tab.
 */
import { useState } from 'react';
import type { ModelSelection } from '@/lib/commands';
import { modelSetSelected, providerSetEffort, windowShowSettings } from '@/lib/commands';
import { providerFor, providerLabel } from '@/lib/providers';
import { ModelPopover } from '@/components/ModelPopover';
import { cn } from '@/lib/classes';
import type { Config } from '@/lib/commands';

export const ModelChip = ({
  selection,
  config,
  onSelection,
  onConfig,
}: {
  selection: ModelSelection | null;
  config: Config | null;
  onSelection: (s: ModelSelection | null) => void;
  onConfig: (c: Config) => void;
}) => {
  const [open, setOpen] = useState(false);
  const def = selection ? providerFor(selection.provider) : undefined;
  const label = selection
    ? `${providerLabel(selection.provider, config?.compat.name ?? '')}${
        selection.model ? ` · ${selection.model}` : ''
      }`
    : 'No provider';

  return (
    <span className='relative flex-none'>
      <button
        type='button'
        title={label}
        disabled={!def}
        onClick={() => setOpen(true)}
        className='flex h-7 max-w-40 cursor-pointer items-center gap-1.5 rounded-full bg-fg-soft px-2.5 text-[11.5px] font-medium text-foreground transition-colors duration-(--motion-fast) hover:bg-[color-mix(in_oklch,var(--fg)_14%,transparent)]'>
        <span
          className={cn(
            'size-1.5 flex-none rounded-full',
            def ? 'bg-accent' : 'bg-muted-foreground/50',
          )}
        />
        <span className='truncate'>{label}</span>
      </button>
      {open && def && selection && (
        <ModelPopover
          def={def}
          rememberedModel={config?.providers.models?.[def.id] ?? ''}
          rememberedEffort={config?.providers.efforts?.[def.id] ?? ''}
          placement='up'
          onModel={(v) => {
            void modelSetSelected(def.id, v).then(onSelection);
            setOpen(false);
          }}
          onEffort={(v) => {
            void providerSetEffort(def.id, v).then(onConfig);
          }}
          onOpenSettings={() =>
            void windowShowSettings(
              def.cli ? 'providers.agents' : 'providers.llm',
            )
          }
          onClose={() => setOpen(false)}
        />
      )}
    </span>
  );
};
