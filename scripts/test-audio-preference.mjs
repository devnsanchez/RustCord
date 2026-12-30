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
