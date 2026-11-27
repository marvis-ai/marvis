/* § 01 Capabilities — features as datasheet spec rows.
 * Ported from design-demos/dir-4.html. */
export const Features = () => (
  <section
    className='entry frame'
    id='features'
    data-od-id='features'>
    <div className='e-rail'>
      <div className='e-rail-inner'>
        <div className='e-no'>§ 01</div>
        <div className='e-name'>
          Capabilities
          <br />
          what it does
        </div>
      </div>
    </div>
    <div className='e-body'>
      <h2>Two jobs, done quietly — over everything you open.</h2>
      <div className='spec-rows'>
        <div
          className='sr'
          data-od-id='feature-screen-aware'>
          <span className='sk'>01-A · Screen-aware ask</span>
          <span className='sv'>
            Press ⌘⏎ and the latest screen frame rides along with your prompt —
            “explain this”, “what changed”, “compare these”. The answer streams
            back as markdown.
            <span className='note'>
              60-second memory ring — frames never touch disk
            </span>
          </span>
        </div>
        <div
          className='sr'
          data-od-id='feature-listen'>
          <span className='sk'>01-B · Live transcription</span>
          <span className='sv'>
            Mic and system audio become a speaker-labeled transcript while the
            call runs — pause, filter by voice, copy it out. A rolling TLDR
            lands every five turns.
            <span className='note'>
              deepgram · whisper.cpp · sherpa — local if you want
            </span>
          </span>
        </div>
        <div
          className='sr'
          data-od-id='feature-private'>
          <span className='sk'>01-C · Private by design</span>
          <span className='sv'>
            No account, no sync, no Marvis servers. Keys live in{' '}
            <span className='num'>~/.marvis</span> masked to{' '}
            <span className='num'>…last4</span> — calls go straight to your
            provider, or to Ollama on-device.
            <span className='note'>free &amp; open source · Apache-2.0</span>
          </span>
        </div>
      </div>
    </div>
  </section>
);
