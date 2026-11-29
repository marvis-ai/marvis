import { ChevronDownIcon } from '@marvis/ui';
import { FAQS } from '@/lib/faq';

/* § 07 FAQ — the addendum: numbered questions, hairline rows.
 * Ported from design-demos/dir-4.html. */
export const Faq = () => (
  <section
    className='entry frame'
    id='faq'
    data-od-id='faq'
    aria-labelledby='faq-heading'>
    <div className='e-rail'>
      <div className='e-rail-inner'>
        <div className='e-no'>§ 07</div>
        <div className='e-name'>
          FAQ
          <br />
          addendum
        </div>
      </div>
    </div>
    <div className='e-body'>
      <h2 id='faq-heading'>Questions, answered.</h2>
      <div className='faq-list'>
        {FAQS.map((faq, index) => (
          <details
            key={faq.question}
            open={index === 0}>
            <summary>
              <span>
                <span className='qn'>
                  Q.{String(index + 1).padStart(2, '0')}
                </span>
                {faq.question}
              </span>
              <ChevronDownIcon className='faq-icon' />
            </summary>
            <p className='faq-a'>{faq.answer}</p>
          </details>
        ))}
      </div>
    </div>
  </section>
);
