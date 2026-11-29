import Link from 'next/link';
import { Mark } from './icons';
import { GITHUB_RELEASES, GITHUB_REPO } from '@/lib/constants';

/* The colophon — back to paper after the black order form, like the inside
 * of a back cover. Ported from design-demos/dir-4.html; keeps the production
 * llms.txt link. */
export const SiteFooter = () => (
  <footer
    className='sheet-end'
    data-od-id='footer'>
    <div className='frame'>
      <div className='end-row'>
        <div className='fl'>
          <Mark
            width={18}
            height={18}
          />
          <span>© 2026 Marvis AI LLC</span>
        </div>
        <nav>
          <a
            href={GITHUB_RELEASES}
            target='_blank'
            rel='noopener noreferrer'>
            Releases
          </a>
          <a
            href={GITHUB_REPO}
            target='_blank'
            rel='noopener noreferrer'>
            GitHub
          </a>
          <a
            href='https://www.apache.org/licenses/LICENSE-2.0'
            target='_blank'
            rel='noopener noreferrer'>
            Apache-2.0
          </a>
          <Link href='/llms.txt'>llms.txt</Link>
        </nav>
      </div>
      <p className='colophon'>
        This datasheet was typeset from the public repository. Every claim
        herein maps to a file therein. No servers were involved in the
        rendering of this page.
      </p>
    </div>
  </footer>
);
