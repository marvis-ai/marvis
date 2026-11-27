'use client';

import { useTheme } from 'next-themes';
import { useSyncExternalStore } from 'react';
import { MicIcon, MonitorIcon, MoonIcon, SunIcon, VideoIcon, XIcon } from '@marvis/ui';
import { MvAskPanel, MvBar, MvListen } from './mv';

const noopSubscribe = () => () => {};

const TILES: { initials: string; name: string; cls: string }[] = [
  { initials: 'AK', name: 'Ava', cls: 'av-1' },
  { initials: 'JO', name: 'Jonah', cls: 'av-2' },
  { initials: 'MR', name: 'Meera', cls: 'av-3' },
  { initials: 'RS', name: 'Rui', cls: 'av-4' },
];

/* § 02 Interface — the app's real views as numbered datasheet plates.
 * Keeps the production light/dark toggle: the specimens are honest either
 * way. Ported from design-demos/dir-4.html. */
export const InterfaceSection = () => {
  const { theme, setTheme } = useTheme();
  /* mounted comes from useSyncExternalStore: getServerSnapshot holds 'light'
   * through SSR and the hydration pass, getSnapshot flips true right after —
   * the saved theme lands post-hydration without an effect-driven setState. */
  const mounted = useSyncExternalStore(
    noopSubscribe,
    () => true,
    () => false,
  );
  const active = mounted && theme === 'dark' ? 'dark' : 'light';

  return (
    <section
      className='entry frame'
      id='interface'
      data-od-id='interface'>
      <div className='e-rail'>
        <div className='e-rail-inner'>
          <div className='e-no'>§ 02</div>
          <div className='e-name'>
            Interface
            <br />
            plates 1–5
          </div>
        </div>
      </div>
      <div className='e-body'>
        <div className='iface-head'>
          <div>
            <h2>One bar. Cards when you need them.</h2>
            <p className='e-lead'>
              A capsule at rest, an input for asks, one grown window for chat,
              listen, and history — floating above your work. These are the
              app&rsquo;s real views, recreated faithfully; the toggle swaps in
              its dark theme.
            </p>
          </div>
          <div
            className='seg'
            role='group'
            aria-label='Interface theme'
            data-od-id='interface-theme-toggle'>
            <button
              type='button'
              className={`seg-btn ${active === 'light' ? 'is-on' : ''}`}
              aria-pressed={active === 'light'}
              onClick={() => setTheme('light')}>
              <SunIcon />
              Light
            </button>
            <button
              type='button'
              className={`seg-btn ${active === 'dark' ? 'is-on' : ''}`}
              aria-pressed={active === 'dark'}
              onClick={() => setTheme('dark')}>
              <MoonIcon />
              Dark
            </button>
          </div>
        </div>

        <div className='plate'>
          <div className='plate-cap'>
            <span>
              <span className='pno'>PLATE 1</span> — resting capsule · 172 px
            </span>
            <span>state: idle</span>
          </div>
          <div className='plate-frame'>
            <MvBar gate='mini' />
          </div>
        </div>

        <div className='plate'>
          <div className='plate-cap'>
            <span>
              <span className='pno'>PLATE 2</span> — input, grown · 353 → 600 px
            </span>
            <span>state: main</span>
          </div>
          <div className='plate-frame'>
            <MvBar gate='main' />
          </div>
        </div>

        <div className='plate'>
          <div className='plate-cap'>
            <span>
              <span className='pno'>PLATE 3</span> — permission gate
            </span>
            <span>state: needs_permission</span>
          </div>
          <div className='plate-frame'>
            <MvBar gate='permission' />
          </div>
        </div>

        <div className='plate'>
          <div className='plate-cap'>
            <span>
              <span className='pno'>PLATE 4</span> — listen card · in situ over
              a meeting
            </span>
            <span>state: listening</span>
          </div>
          <div
            className='plate-frame'
            style={{ padding: 'clamp(12px,2.4vw,28px)' }}>
            <div
              className='meet'
              aria-hidden='true'>
              <div className='meet-chrome'>
                <span className='dot' />
                <span className='dot' />
                <span className='dot' />
                <span className='meta'>Design sync — 4 participants</span>
              </div>
              <div className='meet-body'>
                {TILES.map((t) => (
                  <div
                    key={t.name}
                    className='meet-tile'>
                    <span className={`meet-av ${t.cls}`}>{t.initials}</span>
                    <span className='meet-name'>{t.name}</span>
                  </div>
                ))}
              </div>
              <div className='meet-bar'>
                <span className='meet-btn'>
                  <MicIcon />
                </span>
                <span className='meet-btn'>
                  <VideoIcon />
                </span>
                <span className='meet-btn'>
                  <MonitorIcon />
                </span>
                <span className='meet-btn is-leave'>
                  <XIcon />
                </span>
              </div>
              <MvListen
                className='marvis-panel'
                data-od-id='listen-panel'
              />
            </div>
          </div>
        </div>

        <div className='plate'>
          <div className='plate-cap'>
            <span>
              <span className='pno'>PLATE 5</span> — ask panel · markdown answer
              stream
            </span>
            <span>state: answered</span>
          </div>
          <div className='plate-frame'>
            <MvAskPanel
              className='shot-ask-flat'
              question='Where do my API keys actually live?'>
              <p>
                In <code>keys.json</code> inside <code>~/.marvis</code> — a
                plaintext file at <code>0600</code> in a <code>0700</code>{' '}
                folder, with no copy anywhere else. The UI only ever shows the
                masked form, like <code>…7B2q</code>, so a typed key is never
                echoed back on screen.
                <span className='mv-caret' />
              </p>
            </MvAskPanel>
          </div>
        </div>
      </div>
    </section>
  );
};
