/**
 * The composer's provider+model readout — the chain head
 * (`model_get_selected`). In the bar it's a display pill only: the
 * provider mark shows at rest, the model name slides out on hover, and
 * switching stays in Settings (the ProviderCard popover) — a
 * `position:fixed` popover over the frameless bar can't be trusted to
 * land where the user can see it.
 */
import type { Config, ModelSelection } from '@/lib/commands';
import { providerLabel } from '@/lib/providers';
import { ProviderIcon } from '@/components/ProviderIcon';

export const ModelChip = ({
  selection,
  config,
}: {
  selection: ModelSelection | null;
  config: Config | null;
}) => {
  const provider = providerLabel(
    selection?.provider ?? '',
    config?.compat.name ?? '',
  );
  const full = selection
    ? `${provider}${selection.model ? ` · ${selection.model}` : ''}`
    : 'No provider';
  // The icon already says *who* — the hover reveal carries just the
  // model (or the provider name when it has no explicit pick).
  const reveal = selection ? selection.model || provider : 'No provider';

  return (
    <span
      title={full}
      className='group flex h-7 flex-none cursor-default items-center gap-1.5 rounded-full bg-fg-soft px-2 text-[11.5px] font-medium text-foreground transition-colors duration-(--motion-fast) hover:bg-[color-mix(in_oklch,var(--fg)_14%,transparent)]'>
      <ProviderIcon
        provider={selection?.provider ?? ''}
        compatName={config?.compat.name ?? ''}
        compatBase={config?.compat.base_url ?? ''}
        className='size-3.5 text-[11px] text-muted-foreground transition-colors duration-(--motion-fast) group-hover:text-foreground'
      />
      <span className='max-w-0 overflow-hidden whitespace-nowrap transition-all duration-(--motion-fast) group-hover:max-w-36'>
        {reveal}
      </span>
    </span>
  );
};
