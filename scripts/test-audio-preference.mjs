// Render the WebView choices in memory. Never call a picker or a media device.
import { readFileSync } from 'node:fs'
import { runInNewContext } from 'node:vm'
import { test } from 'node:test'
import assert from 'node:assert/strict'

const source = readFileSync(new URL('../src-tauri/injection/rustcord/menus.js', import.meta.url), 'utf8')
function section(start, end) {
  const i = source.indexOf(start), j = source.indexOf(end, i)
  assert.ok(i >= 0 && j > i, start)
  return source.slice(i, j)
}
const fragment = [
  section('const create =', 'function menuStyles()'),
  section('const resolutions =', 'function webShare()'),
  section('function qualityControls(', 'function captureNotice('),
  section('function initialPreferences(', 'async function prepareStream('),
  section('function canPickWindows(', 'async function startCapture('),
  section('function sourcePanel(', 'function installPicker('),
  'sourcePanel(null, null, options)'
].join('\n')

function choices(soundshareEnabled, options) {
  const elements = []
  const createElement = tag => {
    const attrs = new Map()
    const el = { tag, style: {}, dataset: {}, append() {}, addEventListener() {}, showModal() {},
      getAttribute: name => attrs.get(name), setAttribute: (name, value) => attrs.set(name, value) }
    elements.push(el)
    return el
  }
  runInNewContext(fragment, {
    document: { createElement, querySelector() {}, body: { append() {} } },
    window: { Vencord: { Webpack: {} } }, options, webShare() {}, captureNotice() {},
    common: () => ({ ApplicationStreamingSettingsStore: { getState: () => ({ soundshareEnabled }) } })
  })
  return elements
}

test('WebView audio stays unchecked when disabled by the user', () => {
  for (const enabled of [false, true]) {
    const elements = choices(enabled, {audio:true})
    assert.equal(elements.find(el => el.tag === 'input')?.checked, enabled)
    const selected = elements.filter(el => el.getAttribute('aria-pressed') === 'true')
    assert.deepEqual(selected.map(el => el.getAttribute('aria-label')), ['Source, résolution d’origine', '30 images par seconde'])
    assert.equal(elements.find(el => el.dataset.resolution === 1080).getAttribute('aria-label'), '1080p')
  }
})

test('audio exclusions override a saved preference', () => {
  for (const options of [{}, {audio:false}, {audio:true,systemAudio:'exclude'}]) {
    assert.equal(choices(true, options).some(el => el.tag === 'input'), false)
  }
})

test('Discord renders the active quality submenu and keeps the audio action', async () => {
  const React = {createElement: (type,props,...children) => ({type,props:{...props,children}})}
  const Menu = {MenuItem:'item',MenuGroup:'group',MenuRadioItem:'radio'}
  const state = {fps:60,resolution:720}
  const share = {video:{get:()=>state}}
  const actions = []
  let patch
  const code = section('function liveQualityItem(', 'function addLocalButton(')
  const run = () => runInNewContext('let lastQuality;'+code+';menuIntegration()', {
    common:()=>({Menu,React}),window:{Vencord:{Api:{ContextMenu:{addGlobalContextMenuPatch:fn=>{patch=fn}}}}},
    available:()=>({sizes:[480,720,1080,0],rates:[15,30,60,120]}),currentShare:()=>share,
    setVideo:(owner,height,fps)=>actions.push([owner===share,height,fps])
  })
  const audio = {props:{id:'stream-settings-audio-enable'}}
  const icon = () => {}
  const entry = () => ({props:{id:'stream-settings',icon,children:[audio]}})
  assert.ok(run())
  const items = [entry()]
  patch('stream',items)
  assert.equal(items[1],audio)
  assert.equal(items[0].props.icon,icon)
  const [,sizes,rates] = items[0].props.children
  const labels = group => group.props.children.map(item=>item.props.label)
  assert.deepEqual(labels(sizes),['Source','1080p','720p','480p'])
  assert.deepEqual(labels(rates),['120 FPS','60 FPS','30 FPS','15 FPS'])
  assert.equal(sizes.props.children[2].props.checked,true)
  assert.equal(rates.props.children[1].props.checked,true)
  await sizes.props.children[1].props.action()
  state.resolution = 1080
  await rates.props.children[2].props.action()
  assert.deepEqual(actions,[[true,1080,60],[true,1080,30]])
  delete Menu.MenuRadioItem
  const legacy = [entry()]
  patch('stream',legacy)
  assert.equal(legacy[0].props.label,'Régler la vidéo')
  assert.equal(legacy[1],audio)
  const other = entry()
  other.props.children.push({props:{id:'change-source',action(){}}})
  const list = [other]
  patch('stream',list)
  assert.equal(list[0],other)
})
