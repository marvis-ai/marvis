/**
 * Settings mode — the prototype's `osx-body`: 168px sidebar + scrolling
 * main. Icons are lucide glyphs; the active item is a surface pill, not
 * a second hue.
 */
import { useEffect, useState } from 'react';
import {
  BrainIcon,
  InfoIcon,
  KeyboardIcon,
  KeyRoundIcon,
  MessageSquareTextIcon,
  PanelTopIcon,
  ShieldIcon,
  SlidersHorizontalIcon,
  VideoIcon,
  WrenchIcon,
} from '@marvis/ui';
import { AboutTab } from './AboutTab';
import { BarTab } from './BarTab';
import { GeneralTab } from './GeneralTab';
import { HotkeysTab } from './HotkeysTab';
import { MemoryTab } from './MemoryTab';
import { PrivacyTab } from './PrivacyTab';
import { PresetsTab } from './PresetsTab';
import { ProvidersTab } from './ProvidersTab';
import { RecordingTab } from './RecordingTab';
import { ToolsTab } from './ToolsTab';
import { cn } from '@/lib/classes';
import type { PrefsData } from './types';

const TABS = [
  { id: 'general', label: 'General', icon: SlidersHorizontalIcon },
  { id: 'bar', label: 'Bar', icon: PanelTopIcon },
  { id: 'recording', label: 'Recording', icon: VideoIcon },
  { id: 'presets', label: 'Presets', icon: MessageSquareTextIcon },
  { id: 'memory', label: 'Memory', icon: BrainIcon },
  { id: 'tools', label: 'Tools', icon: WrenchIcon },
  { id: 'providers', label: 'Providers', icon: KeyRoundIcon },
  { id: 'hotkeys', label: 'Hotkeys', icon: KeyboardIcon },
  { id: 'privacy', label: 'Privacy & data', icon: ShieldIcon },
  { id: 'about', label: 'About', icon: InfoIcon },
] as const;

type TabId = (typeof TABS)[number]['id'];

export const SettingsMode = ({ data }: { data: PrefsData }) => {
  const [tab, setTab] = useState<TabId>('general');
  // Deep-link: "providers.agents" → Providers sidebar + agents sub-tab.
  const [subSeed, setSubSeed] = useState<'llm' | 'agents' | undefined>();
  useEffect(() => {
    const [root, sub] = data.section.split('.');
    if (root === 'providers' || root === 'tools') setTab(root);
    setSubSeed(sub === 'agents' || sub === 'llm' ? sub : undefined);
  }, [data.section]);

  return (
    <div className='grid min-h-0 flex-1 grid-cols-[168px_1fr]'>
      <nav
        className='prefs-side flex flex-col gap-0.5 border-r border-border bg-[color-mix(in_oklch,var(--bg)_55%,var(--surface))] px-2 pt-9 pb-2.5'
        aria-label='Settings sections'>
        {TABS.map(({ id, label, icon: Icon }) => (
          <button
            key={id}
            type='button'
            className={cn(
              'flex w-full items-center gap-2 rounded-[7px] border-0 bg-transparent px-2.25 py-1.5 text-left text-[12.5px] font-medium text-foreground transition-[background,color] duration-(--motion-fast) ease-(--ease) hover:bg-fg-soft motion-reduce:transition-none',
              tab === id && 'bg-[color-mix(in_oklch,var(--fg)_8%,transparent)]',
            )}
            onClick={() => setTab(id)}>
            <Icon
              className={cn(
                'size-3.75 flex-none',
                tab === id ? 'text-accent-text' : 'text-muted-foreground',
              )}
            />
            {label}
          </button>
        ))}
        <span className='flex-1' />
        <span className='px-2.25 pt-2 pb-0.5 text-center font-mono text-[10px] leading-[1.7] text-muted-foreground'>
          @2026 Marvis AI
          <br />
          made with 💗
        </span>
      </nav>
      <div className='min-w-0 overflow-y-auto bg-background px-6 pt-8 pb-5.5'>
        {/* `key` remounts the pane per tab, so the enter fade replays
            on every switch — the same state-change cue the onboarding
            steps use. */}
        <div
          key={tab}
          className='animate-fade-in'>
          {tab === 'general' && <GeneralTab data={data} />}
          {tab === 'bar' && <BarTab />}
          {tab === 'recording' && <RecordingTab data={data} />}
          {tab === 'presets' && <PresetsTab data={data} />}
          {tab === 'memory' && <MemoryTab data={data} />}
          {tab === 'tools' && <ToolsTab />}
          {tab === 'providers' && (
            <ProvidersTab
              data={data}
              subSeed={subSeed}
            />
          )}
          {tab === 'hotkeys' && <HotkeysTab data={data} />}
          {tab === 'privacy' && <PrivacyTab />}
          {tab === 'about' && <AboutTab />}
        </div>
      </div>
    </div>
  );
};
