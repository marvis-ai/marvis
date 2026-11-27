/* § 06 Comparison — the datasheet comparison table.
 * Ported from design-demos/dir-4.html. */

interface ComparisonRow {
  dimension: string;
  marvis: string;
  others: string;
  marvisGood: boolean;
}

const COMPARISONS: ComparisonRow[] = [
  {
    dimension: 'Architecture & storage',
    marvis: '100% on-device — no cloud servers or sync',
    others: 'Cloud servers, remote storage & telemetry',
    marvisGood: true,
  },
  {
    dimension: 'Screen context',
    marvis: '60s rolling RAM ring (≤64 MB) — never on disk',
    others: 'Stored in cloud database or disk history',
    marvisGood: true,
  },
  {
    dimension: 'Meeting transcription',
    marvis: 'On-device whisper.cpp & sherpa ASR (offline ready)',
    others: 'Live audio streamed to third-party APIs',
    marvisGood: true,
  },
  {
    dimension: 'Model choice',
    marvis: 'BYOK: OpenAI, Claude, Gemini, Ollama & local servers',
    others: 'Locked to a single vendor subscription',
    marvisGood: true,
  },
  {
    dimension: 'Account & identity',
    marvis: 'No accounts — no sign-in or tracking required',
    others: 'Account often required; billing applies to paid plans',
    marvisGood: true,
  },
  {
    dimension: 'License & cost',
    marvis: 'Free & open source (Apache-2.0)',
    others: 'Free tiers exist; paid plans run $20 – $30+ / user / month',
    marvisGood: true,
  },
];

export const Comparison = () => (
  <section
    className='entry frame'
    id='comparison'
    data-od-id='comparison'
    aria-labelledby='comparison-heading'>
    <div className='e-rail'>
      <div className='e-rail-inner'>
        <div className='e-no'>§ 06</div>
        <div className='e-name'>
          Comparison
          <br />
          vs. cloud copilots
        </div>
      </div>
    </div>
    <div className='e-body'>
      <h2 id='comparison-heading'>Marvis vs. cloud copilots.</h2>
      <p className='e-lead'>
        The same jobs — with your screen, your meetings, and your keys staying
        on your machine.
      </p>
      <table className='cmp'>
        <thead>
          <tr>
            <th>Dimension</th>
            <th>Marvis — local &amp; BYOK</th>
            <th>Cloud copilots</th>
          </tr>
        </thead>
        <tbody>
          {COMPARISONS.map((row) => (
            <tr key={row.dimension}>
              <td className='dim-name'>{row.dimension}</td>
              <td className='good'>{row.marvis}</td>
              <td className='bad'>{row.others}</td>
            </tr>
          ))}
        </tbody>
      </table>
    </div>
  </section>
);
