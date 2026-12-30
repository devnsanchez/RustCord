// Only generated frames and private, offline documents. Never attach to a live browser.
import { strict as assert } from 'node:assert'
import { readFileSync } from 'node:fs'
import { createRequire } from 'node:module'
import { test } from 'node:test'
import { runInNewContext } from 'node:vm'

const script = readFileSync(new URL('../src-tauri/src/injection/injection_runner.rs', import.meta.url), 'utf8')
const template = script.match(/const BOOTSTRAP: &str = r#"([\s\S]*?)"#;/)?.[1]
const wrap = (pre, mods) => template.replace('/*PREINJECT*/', () => pre).replace('/*MODS*/', () => mods)

test('only top-level documents start the client, including independent popouts', () => {
  assert.ok(template)
  const code = wrap('window.init++', 'var Plugin = true; window.mods++;//# sourceURL=mod.js')
  for (const frame of ['main', 'popout', 'embedded']) {
    const window = { init: 0, mods: 0 }
    window.self = window
    window.top = frame === 'embedded' ? {} : window
    const context = { window }
    runInNewContext(code, context)
    if (frame === 'embedded') {
      assert.equal(window.mods, 0)
      assert.equal(window.init, 0)
      assert.equal(window.__TAURI_POST_MESSAGE__(), null)
    } else {
      assert.equal(window.init, 1)
      assert.equal(window.mods, 1)
      assert.equal(context.Plugin, true)
      assert.throws(() => runInNewContext(code, context), /already began/)
    }
  }
})

test('isolated allocation check for embedded pages', {
  skip: !process.env.PLAYWRIGHT_CORE || !process.env.TEST_CHROMIUM
}, async () => {
  const { chromium } = createRequire(import.meta.url)(process.env.PLAYWRIGHT_CORE)
  const browser = await chromium.launch({ executablePath: process.env.TEST_CHROMIUM, headless: true,
    args: ['--disable-background-networking'] })
  try {
    // One deliberately known allocation per synthetic module. This measures
    // duplication, not the footprint of any particular external extension.
    const mock = 'window.example = new Uint8Array(1024 * 1024).fill(1)'
    const rows = []
    for (const before of [true, false, true]) {
      const page = await browser.newPage()
      await page.route('**/*', route => route.fulfill({ contentType: 'text/html',
        body: route.request().url().endsWith('/main') ? '<iframe src="/child"></iframe>'.repeat(8) : '<body></body>' }))
      await page.addInitScript({ content: before ? mock : wrap('', mock) })
      await page.goto('https://localhost/main')
      const sizes = await Promise.all(page.frames().map(f => f.evaluate(() => window.example?.byteLength || 0)))
      assert.equal(sizes.length, 9)
      assert.equal(sizes[0], 1024 * 1024)
      const bytes = sizes.reduce((n, size) => n + size, 0)
      assert.equal(bytes, (before ? 9 : 1) * 1024 * 1024)
      rows.push(bytes)
      await page.close()
    }
    console.log(JSON.stringify({syntheticModuleBytes: rows}))
  } finally { await browser.close() }
})
