import { Fragment, type ReactNode } from 'react';
import { PreLines } from './pre-lines';

/* .filetree is white-space: pre — the leading indent is content, emitted by
 * PreLines, which renders literal newlines + indent inside the div.filetree
 * host. On ≤640px the .dim annotations drop onto their own indented line. */
const FILE_TREE: ReactNode[] = [
  '~/.marvis/',
  <Fragment key='keys'>
    ├── keys.json{' '}
    <span className='dim'>0600 · BYOK — masked …last4</span>
  </Fragment>,
  <Fragment key='config'>
    ├── config.toml{' '}
    <span className='dim'>0644 · providers, models, hotkeys</span>
  </Fragment>,
  <Fragment key='db'>
    ├── marvis.db{' '}
    <span className='dim'>0600 · SQLite — sessions + transcripts</span>
  </Fragment>,
  <Fragment key='voiceprint'>
    ├── voiceprint.bin{' '}
    <span className='dim'>speaker embedding — pins speaker 0 to you</span>
  </Fragment>,
  <Fragment key='audios'>
    ├── audios/{' '}
    <span className='dim'>recording_*.wav at 0600 — retained</span>
  </Fragment>,
  <Fragment key='models'>
    ├── models/{' '}
    <span className='dim'>whisper + sherpa models, on demand</span>
  </Fragment>,
  <Fragment key='tmp'>
    └── tmp/ <span className='dim'>scratch audio workspace</span>
  </Fragment>,
];

/* § 03 Privacy — the datasheet entry stays on paper; the numbers break out
 * into the full-bleed black interruption (§ 03.1) right after it.
 * Ported from design-demos/dir-4.html. */
export const Privacy = () => (
  <>
    <section
      className='entry frame'
      id='privacy'
      data-od-id='privacy'>
      <div className='e-rail'>
        <div className='e-rail-inner'>
          <div className='e-no'>§ 03</div>
          <div className='e-name'>
            Privacy
            <br />
            data sheet
          </div>
        </div>
      </div>
      <div className='e-body'>
        <h2>Your keys, your voice, your machine.</h2>
        <p className='e-lead'>
          No accounts, no sync, no Marvis servers. Provider keys live in{' '}
          <span className='num'>keys.json</span> and go only to the LLM you
          choose. Listen and dictation transcribe on-device — whisper.cpp or
          sherpa — with hosted Deepgram strictly opt-in.
        </p>
        <p className='e-lead-sm'>
          An ask sends your prompt plus one screen frame to your LLM; every
          five turns the rolling TLDR sends transcript text to the same
          provider. Nothing else leaves.
        </p>

        <div className='plate'>
          <div className='plate-cap'>
            <span>
              <span className='pno'>PLATE 6</span> — everything Marvis writes ·
              one folder you own
            </span>
            <span>perms 0700</span>
          </div>
          <div
            className='plate-frame'
            style={{ padding: 'clamp(14px,2.6vw,32px)' }}
            data-od-id='marvis-dir-card'>
            <div className='filetree'>
              <PreLines
                lines={FILE_TREE}
                indent='      '
              />
            </div>
          </div>
        </div>
        <p
          className='e-lead-sm'
          style={{ marginTop: '16px' }}>
          The folder itself is <span className='num'>0700</span> — delete{' '}
          <span className='num'>~/.marvis</span> and every trace of Marvis is
          gone. Open source under Apache-2.0 — every claim on this page maps to
          a file in the repo.
        </p>
      </div>
    </section>

    {/* § 03.1 — privacy in numbers: the poster interruption */}
    <section
      className='bandblock'
      id='stats'
      data-od-id='stats-band'>
      <div className='band-inner'>
        <div className='band-head'>
          <span>§ 03.1 — Privacy, in numbers</span>
          <span>the whole story</span>
        </div>
        <div className='bandrow'>
          <div
            className='bn'
            data-od-id='stat-zero'>
            <div className='bn-n'>0</div>
            <div className='bn-sk'>accounts · syncs · servers</div>
            <p>keys are never proxied; there is nothing to phone home to.</p>
          </div>
          <div
            className='bn'
            data-od-id='stat-sixty'>
            <div className='bn-n'>
              60<span>s</span>
            </div>
            <div className='bn-sk'>second memory ring</div>
            <p>≤120 frames, ≤64 MB, kept in RAM — never written to disk.</p>
          </div>
          <div
            className='bn'
            data-od-id='stat-one'>
            <div className='bn-n'>1</div>
            <div className='bn-sk'>folder holds everything</div>
            <p>
              keys, config, history, recordings, models — all under ~/.marvis,
              mode 0700.
            </p>
          </div>
        </div>
      </div>
    </section>
  </>
);
