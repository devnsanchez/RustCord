import { strict as assert } from 'node:assert'
import { readFileSync } from 'node:fs'
import { stripTypeScriptTypes } from 'node:module'
import { test } from 'node:test'
import { runInNewContext } from 'node:vm'

// Run only the initial style loader against disposable elements and a fake IPC.
const source = readFileSync(new URL('../src-tauri/injection/preinject.ts', import.meta.url), 'utf8')
const start = source.indexOf('function decodeStyles')
const end = source.indexOf('async function displayLoadingTop', start)
assert.ok(start >= 0 && end > start)
const loader = stripTypeScriptTypes(source.slice(start, end).replace("import('./postinject')", 'postinject()'))
const customCss = '.café { content: "🦀"; }'
const modCss = '.mod { color: red; }'

function packet(theme, mods) {
  const size = Buffer.alloc(4)
  size.writeUInt32LE(Buffer.byteLength(theme))
  const bytes = Buffer.concat([Buffer.from(theme), Buffer.from(mods), size])
  return bytes.buffer.slice(bytes.byteOffset, bytes.byteOffset + bytes.length)
}

async function load(themes, platform = 'windows', binary = packet(customCss, modCss)) {
  const calls = [], styles = [], sanitized = [], errors = []
  let initialized = 0
  async function invoke(cmd, args) {
    calls.push([cmd, args])
    if (cmd === 'rustcord_startup_styles') return binary
    if (cmd === 'load_mods_css') return modCss
    if (cmd === 'get_themes') return customCss
    if (cmd === 'get_enabled_themes') return themes
    if (cmd === 'localize_imports') return args.css + ' /* processed */'
    throw Error(cmd)
  }
  await runInNewContext(loader + ';installStyles(platform)', {
    window: { __TAURI__: {core: {invoke}}, __DORION_CONFIG__: {themes} },
    document: {
      createElement: tag => { assert.equal(tag, 'style'); return { textContent: '' } },
      body: { append: (...els) => styles.push(...els) }
    },
    postinject() {
      initialized++
      assert.deepEqual(styles.map(s => s.id), ['dorion-client-mods-themes', 'dorion-theme'])
      assert.deepEqual(styles.map(s => s.textContent), ['', ''])
    },
    platform, updateOverlay() {}, TextDecoder,
    console: {error: e => errors.push(e)},
    cssSanitize(text) { sanitized.push(text); return text }
  })
  assert.equal(initialized, 1)
  return { calls, errors, sanitized, result: styles.map(s => s.textContent) }
}

test('default configuration preserves both style placeholders and needs no separate theme request', async () => {
  for (const themes of [undefined, [], ['none'], ['', 'none']]) {
    const {calls, sanitized, result} = await load(themes, 'windows', packet('', modCss))
    assert.deepEqual(calls, [['rustcord_startup_styles', undefined]])
    assert.deepEqual(sanitized, [modCss])
    assert.deepEqual(result, [modCss, ''])
  }
})

test('one Windows request delivers two UTF-8 styles in cascade order, including array transport', async () => {
  const binary = packet(customCss, modCss)
  for (const response of [binary, [...new Uint8Array(binary)]]) {
    const {calls, sanitized, result} = await load(['none', 'custom.css'], 'windows', response)
    assert.deepEqual(calls, [['rustcord_startup_styles', undefined]])
    assert.deepEqual(sanitized, [modCss, customCss])
    assert.deepEqual(result, [modCss, customCss])
  }
})

test('theme text never leaves the WebView as generated script, including embedded quotes', async () => {
  const theme = '.theme::after { content: "\\\";throw Error();"; }'
  const {calls, result} = await load(['custom.css'], 'windows', packet(theme, ''))
  assert.deepEqual(calls, [['rustcord_startup_styles', undefined]])
  assert.deepEqual(result, ['', theme.replaceAll('\\"', '\'')])
  assert.doesNotMatch(source, /get_injection_js|saferEval/)
})

test('truncated, invalid boundary and bad UTF-8 responses fall back to public style commands', async () => {
  for (const binary of [[1], [1, 0, 0, 0], [255, 1, 0, 0, 0]]) {
    const {calls, errors, result} = await load(['custom.css'], 'windows', binary)
    assert.equal(errors.length, 1)
    assert.deepEqual(calls.map(([cmd]) => cmd), ['rustcord_startup_styles', 'load_mods_css', 'get_themes'])
    assert.equal(calls[2][1].localize, true)
    assert.deepEqual(result, [modCss, customCss])
  }
})

test('other platforms retain import localization and skip unselected themes', async () => {
  const {calls, result} = await load(['custom.css'], 'linux')
  assert.deepEqual(calls.map(([cmd]) => cmd), ['load_mods_css', 'get_themes', 'get_enabled_themes', 'localize_imports'])
  assert.equal(calls[1][1].localize, false)
  assert.equal(calls[3][1].name, 'custom.css')
  assert.deepEqual(result, [modCss, customCss + ' /* processed */'])
  assert.deepEqual((await load([], 'macos')).calls, [['load_mods_css', undefined]])
})

test('CSS validation always removes temporary elements, including missing or unreadable sheets', () => {
  const util = readFileSync(new URL('../src-tauri/injection/shared/util.ts', import.meta.url), 'utf8')
  const validator = stripTypeScriptTypes(util.slice(util.indexOf('function cssSanitize'), util.indexOf('export async function timeout')))
  let attached = 0, sheet
  const cssSanitize = runInNewContext(validator + ';cssSanitize', {
    document: {
      createElement: () => ({ sheet, remove() { attached-- } }),
      body: { appendChild() { attached++ } }
    }
  })
  assert.equal(cssSanitize(''), undefined)
  assert.equal(attached, 0)
  sheet = {get cssRules() { throw Error('unreadable') }}
  assert.throws(() => cssSanitize(''), /unreadable/)
  assert.equal(attached, 0)
  sheet = {cssRules: [{cssText: modCss}, {cssText: customCss}]}
  assert.equal(cssSanitize(''), modCss + '\n' + customCss)
  assert.equal(attached, 0)
})
