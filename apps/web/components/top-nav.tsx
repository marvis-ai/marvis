import { GithubLink } from './github-link';
import { Mark } from './icons';
import { APP_VERSION } from '@/lib/constants';

/* The catalog number tracks the version: positional encoding
 * major×100 + minor×10 + patch, zero-padded to three digits —
 * 0.1.5 → MV-015, 0.2.0 → MV-020, 1.0.0 → MV-100. */
const catalogNumber = (version: string) => {
  const [major = 0, minor = 0, patch = 0] = version
    .split('.')
    .map((part) => parseInt(part, 10) || 0);
  return `MV-${String(major * 100 + minor * 10 + patch).padStart(3, '0')}`;
};

/* Datasheet catalog header — the document's cover: masthead with the
 * catalog number, two spec rows of product facts, then the sticky
 * index strip. Ported from design-demos/dir-4.html. */
export const TopNav = () => {
  return (
    <>
      <header
        className='sheet'
        data-od-id='topnav'>
        <div className='frame'>
          <div className='masthead'>
            <a
              className='brandline'
              href='#top'
              data-od-id='brand'
              aria-label='Marvis home'>
              <Mark
                width={34}
                height={34}
              />
              <span className='wordmark'>Marvis</span>
            </a>
            <div className='catno'>
              CAT. NO. {catalogNumber(APP_VERSION)}
              <br />
              PERSONAL AI AGENT — DATASHEET
            </div>
          </div>
          <div className='sheet-row'>
            <div className='cell'>
              <span className='k'>Product</span>
              <span className='v'>Marvis AI — personal agent</span>
            </div>
            <div className='cell'>
              <span className='k'>Version / channel</span>
              <span className='v'>v{APP_VERSION} · GitHub Releases</span>
            </div>
            <div className='cell'>
              <span className='k'>Platforms</span>
              <span className='v'>macOS · Windows · Linux</span>
            </div>
            <div className='cell'>
              <span className='k'>License / price</span>
              <span className='v slate'>Apache-2.0 · free</span>
            </div>
          </div>
          <div className='sheet-row'>
            <div className='cell'>
              <span className='k'>Accounts required</span>
              <span className='v'>none</span>
            </div>
            <div className='cell'>
              <span className='k'>Cloud sync</span>
              <span className='v'>none — no servers</span>
            </div>
            <div className='cell'>
              <span className='k'>Screen context</span>
              <span className='v'>60 s RAM ring · ≤64 MB</span>
            </div>
            <div className='cell'>
              <span className='k'>Speech</span>
              <span className='v'>on-device · whisper.cpp / sherpa</span>
            </div>
          </div>
        </div>
      </header>

      <nav className='index'>
        <div className='frame'>
          <a href='#features'>
            <span className='n'>01</span>Features
          </a>
          <a href='#interface'>
            <span className='n'>02</span>Interface
          </a>
          <a href='#privacy'>
            <span className='n'>03</span>Privacy
          </a>
          <a href='#hotkeys'>
            <span className='n'>04</span>Hotkeys
          </a>
          <a href='#providers'>
            <span className='n'>05</span>Providers
          </a>
          <a href='#comparison'>
            <span className='n'>06</span>Comparison
          </a>
          <a href='#faq'>
            <span className='n'>07</span>FAQ
          </a>
          <GithubLink />
        </div>
      </nav>
    </>
  );
};
