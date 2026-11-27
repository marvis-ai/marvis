import { APP_VERSION, GITHUB_RELEASES, GITHUB_REPO } from '@/lib/constants';

/* § 08 Distribution — the datasheet's last page is black: poster-type CTA,
 * inverse button, mono order rows. Ported from design-demos/dir-4.html. */
export const DownloadCta = () => (
  <section
    className='dlblock'
    id='download'
    data-od-id='cta-strip'>
    <div className='dl-inner'>
      <div className='band-head'>
        <span>§ 08 — Distribution</span>
        <span>order form</span>
      </div>
      <h2 className='mega'>
        Download
        <br />
        Marvis<span className='accent'>.</span>
      </h2>
      <div className='dl-grid'>
        <div>
          <p className='dl-lead'>
            Free and open source under Apache-2.0. Everything runs on your
            device — no telemetry, no account. Builds ship on GitHub Releases.
          </p>
          <div className='order-cta dark'>
            <a
              className='btn-inverse'
              href={GITHUB_RELEASES}
              target='_blank'
              rel='noopener noreferrer'
              data-od-id='cta-primary'>
              Download Marvis ↓
            </a>
            <a
              className='btn-ghost-d'
              href={GITHUB_REPO}
              target='_blank'
              rel='noopener noreferrer'
              data-od-id='cta-github'>
              View source
            </a>
          </div>
        </div>
        <div>
          <div className='order-row'>
            <span className='k'>Catalog no.</span>
            <span className='v'>MV-015</span>
          </div>
          <div className='order-row'>
            <span className='k'>Latest release</span>
            <span className='v'>v{APP_VERSION}</span>
          </div>
          <div className='order-row'>
            <span className='k'>License</span>
            <span className='v'>Apache-2.0</span>
          </div>
          <div className='order-row'>
            <span className='k'>Price</span>
            <span className='v'>free</span>
          </div>
          <div className='order-row'>
            <span className='k'>Telemetry</span>
            <span className='v'>none</span>
          </div>
          <div className='order-row'>
            <span className='k'>Account</span>
            <span className='v'>none required</span>
          </div>
        </div>
      </div>
    </div>
  </section>
);
