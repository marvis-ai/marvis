const GROUPS: {
  label: string;
  odId: string;
  rows: [string, string][];
}[] = [
  {
    label: 'Global — rebindable',
    odId: 'hotkey-table-global',
    rows: [
      ['Show / hide the input', '⌘ ⌥ Space'],
      ['Toggle screen capture', '⌘ ⌥ R'],
      ['Start a Listen', '⌘ ⌥ T'],
      ['Session history', '⌘ ⌥ H'],
      ['Lock bar position', '⌘ ⇧ L'],
    ],
  },
  {
    label: 'In the bar — fixed',
    odId: 'hotkey-table-bar',
    rows: [
      ['Send', 'Enter'],
      ['New line', '⇧ Enter'],
      ['Send with screen frame', '⌘ ⏎'],
      ['Settings', '⌘ ,'],
    ],
  },
];

/* § 04 Hotkeys — bindings as datasheet spec rows.
 * Ported from design-demos/dir-4.html. */
export const Hotkeys = () => (
  <section
    className='entry frame'
    id='hotkeys'
    data-od-id='hotkeys'>
    <div className='e-rail'>
      <div className='e-rail-inner'>
        <div className='e-no'>§ 04</div>
        <div className='e-name'>
          Hotkeys
          <br />
          bindings table
        </div>
      </div>
    </div>
    <div className='e-body'>
      <h2>Five chords, all rebindable.</h2>
      <p className='e-lead'>
        Rebind in Settings → Hotkeys, or edit{' '}
        <span className='num'>[hotkeys]</span> in{' '}
        <span className='num'>~/.marvis/config.toml</span>. Four fixed keys live
        inside the bar. The bar drags anywhere and remembers; Settings → Bar
        snaps it to a screen edge. ⌘ reads Ctrl on Windows and Linux.
      </p>
      <div className='hk-wrap'>
        {GROUPS.map(({ label, odId, rows }) => (
          <div key={odId}>
            <p
              className='e-name'
              style={{ marginBottom: '12px' }}>
              {label}
            </p>
            <div
              className='spec-rows'
              style={{ marginTop: 0 }}
              data-od-id={odId}>
              {rows.map(([action, keys]) => (
                <div
                  className='sr'
                  key={keys}>
                  <span className='sk'>{action}</span>
                  <span className='sv'>
                    <span className='kbd'>{keys}</span>
                  </span>
                </div>
              ))}
            </div>
          </div>
        ))}
      </div>
      <div
        className='deeplink'
        data-od-id='deeplink-card'>
        <p className='num'>marvis://ask?text=what+changed+here</p>
        <p className='d'>
          Fires an Ask from anywhere — a browser, a script, a launcher. Any
          other <span className='num'>marvis://</span> link just surfaces the
          overlay.
        </p>
      </div>
    </div>
  </section>
);
