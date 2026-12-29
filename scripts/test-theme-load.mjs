import { strict as assert } from 'node:assert'
import { readFileSync } from 'node:fs'
import { stripTypeScriptTypes } from 'node:module'
import { test } from 'node:test'
import { runInNewContext } from 'node:vm'

// Run just the initial theme loader. No native client, DOM, profile or network.
const source = readFileSync(new URL('../src-tauri/injection/preinject.ts', import.meta.url), 'utf8')
const start = source.indexOf('async function handleThemeInjection')
const end = source.indexOf('async function handleClientModThemeInjection', start)
assert.ok(start >= 0 && end > start)
const loader = stripTypeScriptTypes(source.slice(start, end))

async function load(themes, platform = 'windows') {
  const calls = [], styles = []
  const css = '.example { color: red }'
  async function invoke(cmd, args) {
    calls.push([cmd, args])
    if (cmd === 'get_themes') return css
    if (cmd === 'get_enabled_themes') return themes
    if (cmd === 'localize_imports') return args.css + ' /* processed */'
    throw Error(cmd)
  }
  const result = await runInNewContext(loader + ';handleThemeInjection(platform)', {
    window: { __TAURI__: {core: {invoke}}, __DORION_CONFIG__: {themes} },
    document: { createElement: () => ({}), body: {appendChild: s => styles.push(s)} },
    platform, updateOverlay() {}, styleString: text => text
  })
  assert.equal(styles.length, 1)
  assert.equal(styles[0].id, 'dorion-theme')
  return { calls, css, result }
}

test('default configuration preserves the style placeholder without native theme requests', async () => {
  for (const themes of [undefined, [], ['none'], ['', 'none']]) {
    const {calls, result} = await load(themes)
    assert.deepEqual(calls, [])
    assert.equal(result, '')
  }
})

test('Windows reads and orders themes once, other platforms retain import localization', async () => {
  const {calls, css, result} = await load(['none', 'custom.css'])
  assert.equal(result, css)
  assert.equal(calls.length, 1)
  assert.equal(calls[0][0], 'get_themes')
  assert.equal(calls[0][1].localize, true)
  const other = await load(['custom.css'], 'linux')
  assert.deepEqual(other.calls.map(([cmd]) => cmd), ['get_themes', 'get_enabled_themes', 'localize_imports'])
  assert.equal(other.calls[0][1].localize, false)
  assert.equal(other.calls[2][1].name, 'custom.css')
  assert.equal(other.result, css + ' /* processed */')
})
