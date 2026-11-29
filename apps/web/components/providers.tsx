/* § 05 Providers — compatibility as spec rows with availability dots.
 * Ported from design-demos/dir-4.html. */
export const Providers = () => (
  <section
    className='entry frame'
    id='providers'
    data-od-id='providers'>
    <div className='e-rail'>
      <div className='e-rail-inner'>
        <div className='e-no'>§ 05</div>
        <div className='e-name'>
          Providers
          <br />
          compatibility
        </div>
      </div>
    </div>
    <div className='e-body'>
      <h2>Bring your own everything.</h2>
      <p className='e-lead'>
        Keys talk straight to the providers you pick — no proxy in the middle.
        Order them into a failover chain; a failed call hands off to the next.
      </p>
      <p
        className='e-name'
        style={{ marginTop: '24px' }}>
        LLM — BYOK
      </p>
      <div className='tagrow'>
        <span className='tagm'>OpenAI</span>
        <span className='tagm'>Anthropic</span>
        <span className='tagm'>Gemini</span>
        <span className='tagm'>OpenRouter</span>
        <span className='tagm'>Ollama · local</span>
        <span className='tagm'>OpenAI-compatible</span>
      </div>
      <p
        className='e-name'
        style={{ marginTop: '22px' }}>
        Transcription
      </p>
      <div className='tagrow'>
        <span className='tagm'>Deepgram · streaming</span>
        <span className='tagm'>whisper.cpp · local</span>
        <span className='tagm'>sherpa · local</span>
      </div>
      <p
        className='e-lead-sm'
        style={{ marginTop: '18px' }}>
        Keys live in <span className='num'>keys.json</span>, shown masked —{' '}
        <span className='num'>…last4</span>. An optional vision provider reads
        each frame first, so any text model can still answer about your screen.
      </p>
      <div
        className='spec-rows'
        style={{ marginTop: '26px' }}
        data-od-id='platform-list'>
        <div
          className='sr'
          data-od-id='platform-macos'>
          <span className='sk'>macOS</span>
          <span className='sv'>
            Apple Silicon &amp; Intel · ScreenCaptureKit
            <span
              className='note'
              style={{ display: 'inline', marginLeft: '10px' }}>
              <span className='avail'>
                <i />
                available now
              </span>
            </span>
          </span>
        </div>
        <div
          className='sr'
          data-od-id='platform-windows'>
          <span className='sk'>Windows</span>
          <span className='sv'>
            x86_64 · WGC capture · WASAPI audio
            <span
              className='note'
              style={{ display: 'inline', marginLeft: '10px' }}>
              <span className='avail'>
                <i />
                available now
              </span>
            </span>
          </span>
        </div>
        <div
          className='sr'
          data-od-id='platform-linux'>
          <span className='sk'>Linux</span>
          <span className='sv'>
            x86_64 · XDG portal + PipeWire
            <span
              className='note'
              style={{ display: 'inline', marginLeft: '10px' }}>
              <span className='avail'>
                <i />
                available now
              </span>
            </span>
          </span>
        </div>
      </div>
    </div>
  </section>
);
