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
  assert.match(panel, /BS_OWNERDRAW/)
  assert.match(panel, /SetDlgItemTextW\(dlg/)
  assert.doesNotMatch(panel + paint, /PrintWindow|BitBlt|GetWindowDC|GetDC\(|GetDesktopWindow|DwmRegisterThumbnail/)
  assert.doesNotMatch(panel, /LBS_SORT|WS_CAPTION|[Nn]itro/)
  const consent = share.indexOf('options::choose(')
  const claim = share.indexOf('advance(id, Phase::Selected)')
  assert.ok(consent >= 0 && claim > consent && claim < share.indexOf('.open()?'))
  assert.match(sources, /CreateForMonitor/)
  assert.match(sources, /CreateForWindow/)
  assert.doesNotMatch(sources, /tauri::command|serde::Serialize/)
})

test('the source grid and quality page have distinct controls and a common Discord palette', () => {
  for (const [key, dark, light] of [
    ['frame','2b2d31','f2f3f5'], ['panel','313338','ffffff'], ['surface','1e1f22','ebedef'],
    ['ink','f2f3f5','060607'], ['muted','b5bac1','4e5058'], ['accent','5865f2','5865f2'],
  ]) {
    for (const value of [dark, light]) assert.ok(paint.includes(key + ': rgb(0x' + value + ')'), key + ' #' + value)
  }
  assert.match(panel, /Sources,\s*Role::Source,\s*TILE/)
  assert.match(panel, /Settings,\s*Role::Current,\s*CHANGE/)
  assert.match(panel, /BACK \| CHANGE => model.selected.set\(None\)/)
  assert.match(panel, /SHARE => model.selection\(\).is_some\(\)/)
  assert.match(panel, /PAGE_SIZE: u16 = 4/)
  assert.match(panel, /SMOOTH => \(p.resolution, p.fps\) == \(720, 60\)/)
  assert.match(panel, /TEXT => \(p.resolution, p.fps\) == \(1080, 30\)/)
  for(const label of ['Partage d’écran','Écrans','Applications','Résolution','Images par seconde','Partager le son','Uniquement cette application','Exclure les voix Discord','Annuler','Retour','Go Live','Vidéo fluide','Texte net']) {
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
