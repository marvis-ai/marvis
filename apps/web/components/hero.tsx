import { MvBar } from './mv';
import { GITHUB_RELEASES } from '@/lib/constants';
import Link from 'next/link';

/* Poster title block inside the datasheet grid — Anton mega type,
 * FIG.0 shows the bar at rest as a numbered specimen.
 * Ported from design-demos/dir-4.html. */
export const Hero = () => (
  <section
    className='hero frame'
    id='top'
    data-od-id='hero'>
    <div className='hero-inner'>
      <h1 className='mega'>
        <span className='line'>Your screen,</span>
        <span className='line'>your meetings,</span>
        <span className='line'>
          your machine<span className='accent'>.</span>
        </span>
      </h1>
      <p className='sub'>
        A floating bar that sees your screen only with permission, transcribes
        your meetings, and answers through the AI providers you choose — your
        keys, history, and screen data never leave your device.
      </p>
      <div className='hero-actions'>
        <Link
          className='btn-order'
          href={GITHUB_RELEASES}
          target='_blank'
          rel='noopener noreferrer'
          data-od-id='hero-cta-primary'>
          Download Marvis ↓
        </Link>
        <a
          className='btn-ghost-m'
          href='#privacy'
          data-od-id='hero-cta-secondary'>
          Privacy spec — § 03
        </a>
      </div>
      <div className='hero-tags'>
        <span>
          <i />
          macOS — available now
        </span>
        <span>
          <i />
          Windows — available now
        </span>
        <span>
          <i />
          Linux — available now
        </span>
      </div>
    </div>
    <div className='hero-plate'>
      <div className='plate-cap'>
        <span>
          <span className='pno'>FIG. 0</span> — the bar at rest
        </span>
        <span>172 × 64 px · always on top</span>
      </div>
      <div
        className='plate-frame'
        data-od-id='hero-scene'>
        <MvBar
          gate='mini'
          className='marvis-bar'
          data-od-id='marvis-bar'
        />
      </div>
    </div>
  </section>
);
