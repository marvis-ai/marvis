import { useEffect, useState } from 'react';
import type { DragEvent, KeyboardEvent } from 'react';
import {
  RefreshCwIcon,
  Tabs,
  TabsContent,
  TabsList,
  TabsTrigger,
} from '@marvis/ui';
import {
  agentsStatus,
  modelGetSelected,
  providersReorder,
  providerSetEnabled,
} from '@/lib/commands';
import { orderedProviders, type ProviderDef } from '@/lib/providers';
import { cn, H2, SUB } from '@/lib/classes';
import { ProviderCard } from './ProviderCard';
import { VisionSection } from './VisionSection';
import { VoiceSetup } from './VoiceSetup';
import type { PrefsData } from './types';

/** Every mutation that can change the chain head also re-resolves it —
 * reorder/enable writes return the config but not the selection, and a
 * new head is exactly what the "answering" marker needs to reflect. */
const refreshSelection = (data: PrefsData) => {
  void modelGetSelected()
    .then(data.setSelected)
    .catch(() => {});
};

type SubTab = 'llm' | 'agents' | 'vision' | 'voice';

const SUB_TABS: { id: SubTab; label: string }[] = [
  { id: 'llm', label: 'LLM' },
  { id: 'agents', label: 'Agents' },
  { id: 'vision', label: 'Vision' },
  { id: 'voice', label: 'Voice' },
];

export const ProvidersTab = ({
  data,
  subSeed,
}: {
  data: PrefsData;
  /** Deep-link seed — the prefs window lands on this sub-tab. */
  subSeed?: 'llm' | 'agents';
}) => {
  const { config } = data;
  const [sub, setSub] = useState<SubTab>('llm');
  const [dragId, setDragId] = useState<string | null>(null);
  const [overId, setOverId] = useState<string | null>(null);
  const [scanning, setScanning] = useState(false);

  useEffect(() => {
    if (subSeed) setSub(subSeed);
  }, [subSeed]);

  if (data.status === null || config === null) {
    return (
      <>
        <h2 className={H2}>Providers</h2>
        <p className='text-[12.5px] text-muted-foreground'>Loading…</p>
      </>
    );
  }

  const defs = orderedProviders(config.providers.order);
  const llmDefs = defs.filter((d) => !d.cli);
  const agentDefs = defs.filter((d) => d.cli);
  const firstCli = defs.findIndex((d) => d.cli);
  const firstApi = defs.findIndex((d) => !d.cli);
  /** Group priority derives from the flat order — whichever group's
   * first member sorts earlier answers first. */
  const agentsFirst =
    firstCli !== -1 && (firstApi === -1 || firstCli < firstApi);
  const llmIds = llmDefs.map((d) => d.id);
  const agentIds = agentDefs.map((d) => d.id);
  const disabled = new Set(config.providers.disabled);
  const commitOrder = (ids: string[]) => {
    void providersReorder(ids)
      .then((c) => {
        data.setConfig(c);
        refreshSelection(data);
      })
      .catch(() => {});
  };
  /** Rebuild `providers.order` after one group's ids change — the other
   * group's subsequence is spliced back at its group boundary. */
  const commitGroup = (agentGroup: boolean, ids: string[]) => {
    const [agents, llms] = agentGroup ? [ids, llmIds] : [agentIds, ids];
    commitOrder(agentsFirst ? [...agents, ...llms] : [...llms, ...agents]);
  };
  const move = (id: string, delta: -1 | 1, agentGroup: boolean) => {
    const ids = [...(agentGroup ? agentIds : llmIds)];
    const from = ids.indexOf(id);
    const to = from + delta;
    if (from < 0 || to < 0 || to >= ids.length) return;
    [ids[from], ids[to]] = [ids[to], ids[from]];
    commitGroup(agentGroup, ids);
  };
  const drop = (targetId: string, agentGroup: boolean) => {
    const sourceId = dragId;
    setDragId(null);
    setOverId(null);
    if (!sourceId || sourceId === targetId) return;
    const ids = [...(agentGroup ? agentIds : llmIds)];
    const from = ids.indexOf(sourceId);
    const to = ids.indexOf(targetId);
    if (from < 0 || to < 0) return;
    const [moved] = ids.splice(from, 1);
    if (moved === undefined) return;
    ids.splice(to, 0, moved);
    commitGroup(agentGroup, ids);
  };

  /** One provider row — identical between the LLM and Agents lists;
   * only the group flag handed to `move`/`drop` differs. */
  const renderCard = (def: ProviderDef, agentGroup: boolean) => (
    <ProviderCard
      key={def.id}
      def={def}
      data={data}
      enabled={!disabled.has(def.id)}
      isPrimary={data.selected?.provider === def.id}
      onToggleEnabled={(on) => {
        void providerSetEnabled(def.id, on)
          .then((c) => {
            data.setConfig(c);
            refreshSelection(data);
          })
          .catch(() => {});
      }}
      drag={{
        grip: {
          onDragStart: (e: DragEvent) => {
            e.dataTransfer.effectAllowed = 'move';
            e.dataTransfer.setData('text/plain', def.id);
            const row = (e.target as HTMLElement).closest(
              '[data-prov-row]',
            );
            if (row instanceof HTMLElement)
              e.dataTransfer.setDragImage(row, 24, 16);
            setDragId(def.id);
          },
          onDragEnd: () => {
            setDragId(null);
            setOverId(null);
          },
          onKeyDown: (e: KeyboardEvent) => {
            if (e.key === 'ArrowUp') {
              e.preventDefault();
              move(def.id, -1, agentGroup);
            } else if (e.key === 'ArrowDown') {
              e.preventDefault();
              move(def.id, 1, agentGroup);
            }
          },
        },
        row: {
          onDragOver: (e: DragEvent) => {
            e.preventDefault();
            if (dragId && dragId !== def.id) {
              e.dataTransfer.dropEffect = 'move';
              setOverId(def.id);
            }
          },
          onDragLeave: (e: DragEvent) => {
            if (!e.currentTarget.contains(e.relatedTarget as Node))
              setOverId((cur) => (cur === def.id ? null : cur));
          },
          onDrop: (e: DragEvent) => {
            e.preventDefault();
            drop(def.id, agentGroup);
          },
        },
        active: dragId === def.id,
        over: overId === def.id,
      }}
    />
  );

  return (
    <>
      <h2 className={H2}>Providers</h2>
      <p className={SUB}>Your keys, your models.</p>
      <Tabs
        value={sub}
        onValueChange={(v) => setSub(v as SubTab)}
        className='gap-3'>
        <TabsList className='h-auto w-full gap-0.5 rounded-lg border border-border bg-fg-soft p-0.5'>
          {SUB_TABS.map((t) => (
            <TabsTrigger
              key={t.id}
              value={t.id}
              className='h-6.5 rounded-md text-[11.5px] font-[550] text-muted-foreground transition-[background,color] duration-(--motion-fast) ease-(--ease) hover:text-foreground data-active:bg-surface data-active:text-foreground data-active:shadow-[0_1px_2px_color-mix(in_oklch,var(--fg)_20%,transparent)] motion-reduce:transition-none'>
              {t.label}
            </TabsTrigger>
          ))}
        </TabsList>
        {/* Panels stay mounted (`hidden` → display:none when inactive),
            so the enter fade restarts every time a panel re-shows. */}
        <TabsContent
          value='llm'
          className='animate-fade-in'
          keepMounted>
          <p className={SUB}>
            Drag to set failover priority — the top provider answers, the rest
            back it up. Switched-off providers are skipped; their keys stay put.
          </p>
          {llmDefs.map((def) => renderCard(def, false))}
        </TabsContent>
        <TabsContent
          value='agents'
          className='animate-fade-in'
          keepMounted>
          <div className='mb-3 flex items-center justify-between'>
            <div className='inline-flex overflow-hidden rounded-md border border-border'>
              {(['LLMs first', 'Agents first'] as const).map((lbl, i) => (
                <button
                  key={lbl}
                  type='button'
                  className={cn(
                    'h-6.5 px-2.5 text-[11.5px] font-[550]',
                    (i === 1) === agentsFirst
                      ? 'bg-fg-soft text-foreground'
                      : 'text-muted-foreground hover:text-foreground',
                  )}
                  onClick={() =>
                    commitOrder(
                      i === 1
                        ? [...agentIds, ...llmIds]
                        : [...llmIds, ...agentIds],
                    )
                  }>
                  {lbl}
                </button>
              ))}
            </div>
            <button
              type='button'
              disabled={scanning}
              className='inline-flex items-center gap-1 text-[11.5px] font-medium text-muted-foreground hover:text-foreground disabled:opacity-50'
              onClick={() => {
                setScanning(true);
                void agentsStatus()
                  .then(data.setAgents)
                  .catch(() => {})
                  .finally(() => setScanning(false));
              }}>
              <RefreshCwIcon
                className={cn('size-3', scanning && 'animate-spin')}
              />
              Rescan
            </button>
          </div>
          <p className={SUB}>
            Agent CLIs answer in their own block — the toggle picks whether they
            try before or after the API providers.
          </p>
          {agentDefs.map((def) => renderCard(def, true))}
        </TabsContent>
        <TabsContent
          value='vision'
          className='animate-fade-in'
          keepMounted>
          <VisionSection data={data} />
        </TabsContent>
        <TabsContent
          value='voice'
          className='animate-fade-in'>
          <p className={SUB}>
            Choose the speech-to-text provider for listen mode. API keys stay
            masked.
          </p>
          <VoiceSetup data={data} />
        </TabsContent>
      </Tabs>
    </>
  );
};
