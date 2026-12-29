// Offline integration contracts. The actual controls are also painted on a
// synthetic in-memory bitmap by Rust tests in screen/options.rs.
import { strict as assert } from 'node:assert'
import { readFileSync } from 'node:fs'
import { test } from 'node:test'
const read = path => readFileSync(new URL('../' + path, import.meta.url), 'utf8')
const panel = read('src-tauri/src/screen/options.rs')
const paint = read('src-tauri/src/screen/paint.rs')
const share = read('src-tauri/src/screen/mod.rs')
const sources = read('src-tauri/src/screen/sources.rs')

test('native private selection is independent of the WebView2 renderer and Windows async picker', () => {
  assert.doesNotMatch(share + panel, /PickSingleItemAsync|GraphicsCapturePicker|GetResults\(/)
  assert.doesNotMatch(panel, /CreateCoreWebView|NavigateToString|WebMessageReceived|picker\.html|requestAnimationFrame|WebView2Controller|SetForegroundWindow|MoveFocus|SetFocus/)
  assert.match(panel, /DialogBoxIndirectParamW\(/)
  assert.match(panel, /WM_DRAWITEM/)
  assert.match(panel, /role: Role/)
  assert.match(panel, /Some\(owner\)/)
  assert.match(panel, /run_on_main_thread/)
  assert.match(panel, /LBS_OWNERDRAWFIXED/)
  assert.doesNotMatch(panel, /LBS_SORT|WS_CAPTION|[Nn]itro/)
  const consent = share.indexOf('options::choose(')
  const claim = share.indexOf('advance(id, Phase::Selected)')
  assert.ok(consent >= 0 && claim > consent && claim < share.indexOf('.open()?'))
  assert.match(sources, /CreateForMonitor/)
  assert.match(sources, /CreateForWindow/)
  assert.doesNotMatch(sources, /tauri::command|serde::Serialize/)
})

test('the native dialog matches the dark and light RustCord theme tokens', () => {
  const keys = ['frame', 'panel', 'surface', 'raised', 'line', 'accent', 'ink', 'muted']
  const css = read('src/extra.css')
  const cssValues = key => Array.from(css.matchAll(new RegExp('--dorion-' + key + ':\\s*#([0-9a-f]{3,6})','g')), match =>
    match[1].length === 3 ? [...match[1]].map(c => c+c).join('') : match[1])
  for (const key of keys) {
    const colors = cssValues(key).slice(0,2)
    assert.equal(colors.length,2)
    for (const value of colors) assert.ok(paint.includes(key + ': rgb(0x' + value + ')'), key + ' #' + value)
  }
  const menus = read('src-tauri/injection/rustcord/menus.js')
  for (const key of ['accent', 'ink', 'muted', 'raised', 'line', 'outline', 'on', 'panel']) {
    assert.ok(menus.includes('var(--dorion-' + key + ','), key)
  }
  assert.deepEqual(cssValues('outline'), ['c8e5ff', '114574'])
  assert.deepEqual(cssValues('accent'), ['92c8f6', '185a8d'])
  assert.ok(css.includes(':not([data-rustcord-custom])'))
  for(const label of ['Écrans','Applications','Résolution','Images par seconde (IPS)','Partager le son','Uniquement cette application','Exclure les voix Discord','Annuler','Partager']) {
    assert.ok(panel.includes('"' + label + '"'),label)
  }
})

test('only the private picker can opt out of voice filtering, with a local stop control for borderless shares', () => {
  const args = share.slice(share.indexOf('pub async fn rustcord_screen_pick('), share.indexOf(') -> Reply<Choice>'))
  assert.ok(args.includes('sound: Option<bool>'))
  assert.doesNotMatch(args, /filter_discord|borderless|process_id/)
  assert.match(share, /filter_discord: true/)
  const picker = share.indexOf('pick(&window, id, defaults)?')
  const permission = share.indexOf('windows::request_borderless(')
  const firstFrame = share.indexOf('frames.recv_timeout(IDLE)')
  assert.ok(picker > 0 && picker < permission && permission < firstFrame)
  assert.match(share, /choice\.desktop = borderless \|\| matches!/)
  assert.match(share, /Reader::new\(item, fps, borderless, id\)/)
  const wgc = read('src-tauri/src/screen/windows.rs')
  assert.match(wgc, /RequestAccessAsync\(GraphicsCaptureAccessKind::Borderless\)/)
  assert.match(wgc, /SetIsBorderRequired\(false\)/)
  assert.doesNotMatch(wgc, /SetIsBorderRequired\(true\)/)
})
