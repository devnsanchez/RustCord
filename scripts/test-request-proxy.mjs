// Exercise the injected request paths with only in-memory stubs, no network.
import { strict as assert } from 'node:assert'
import { registerHooks } from 'node:module'
import { test } from 'node:test'
import { readFileSync } from 'node:fs'

// Node 24 requires the suffix omitted by the injection bundler.
const hooks = registerHooks({
  resolve(specifier, context, next) {
    if (specifier === './util' || specifier === './wait_elm') specifier += '.ts'
    return next(specifier, context)
  },
})
const { proxyFetch, proxyXHR, proxyOpen, proxyAddEventListener } = await import('../src-tauri/injection/shared/recreate.ts')
const { fetchImage } = await import('../src-tauri/injection/shared/util.ts')
hooks.deregister()

async function setup(extension) {
  const native = []
  const bridge = []
  globalThis.window = {
    __TAURI__: {
      core: { invoke: async () => extension },
      http: { fetch: async (...args) => bridge.push(args) },
    },
    fetch: async (...args) => native.push(args),
  }
  await proxyFetch()
  return { native, bridge }
}

test('native fetch wraps each URL once and forwards the original request', async () => {
  const { native, bridge } = await setup(false)
  let conversions = 0
  const relative = { toString() { conversions++; return '/api/v10/channels' } }
  const urls = [relative, 'ipc://localhost/state', new URL('https://discord.com/api/v10/channels'),
    'https://cdn.discordapp.com/image', 'https://ptb.discord.com/api/v10/users']
  const options = Object.freeze({ method: 'GET' })
  for (const url of urls) await window.fetch(url, options)
  assert.equal(conversions, 1)
  assert.equal(native.length, urls.length)
  for (const [i, [url, original]] of native.entries()) {
    assert.equal(url, urls[i])
    assert.equal(original, options)
  }
  assert.equal(bridge.length, 0)
})

test('external traffic stays in the WebView with or without the extension', async () => {
  for (const extension of [false, true]) {
    const { native, bridge } = await setup(extension)
    for (let i = 0; i < 2; i++) {
      assert.equal((await window.fetch('/api/v10/science')).status, 204)
      await window.fetch('https://discord.com/api/v9/track')
    }
    assert.deepEqual(native, [])
    assert.deepEqual(bridge, [])
    const external = 'https://example.invalid/asset'
    await window.fetch(external)
    assert.deepEqual(native, [[external, undefined]])
    assert.deepEqual(bridge, [])
  }
})

test('XHR preserves the receiver and arguments for non-telemetry requests', () => {
  globalThis.XMLHttpRequest = class {
    calls = []
    open(...args) { this.calls.push(args) }
  }
  proxyXHR()
  const xhr = new XMLHttpRequest()
  const args = ['GET', new URL('https://discord.com/api/v10/channels'), true]
  for (let i = 0; i < 2; i++) {
    xhr.open('POST', '/api/v10/science')
    xhr.open('POST', '/api/v9/track')
    xhr.open(...args)
  }
  assert.deepEqual(xhr.calls, [args, args])
})

test('Request objects keep their native body and signal and follow the same telemetry filter', async () => {
  const { native, bridge } = await setup(false)
  const req = new Request('https://discord.com/api/v10/channels', { method: 'POST', body: 'test' })
  await window.fetch(req)
  await window.fetch(new Request('https://discord.com/api/v10/science'))
  assert.equal(bridge.length, 0)
  assert.equal(native.length, 1)
  assert.equal(native[0][0], req)
  assert.equal(req.bodyUsed, false)
})

test('reusing frozen options never replaces a caller’s body or headers', async () => {
  const { native, bridge } = await setup(false)
  const headers = new Headers({ 'Content-Type': 'text/plain' })
  const options = Object.freeze({ method: 'POST', headers, body: 'test' })
  for (let i = 0; i < 2; i++) await window.fetch('https://example.invalid/', options)
  assert.equal(bridge.length, 0)
  assert.equal(native.length, 2)
  for (const [, init] of native) assert.equal(init, options)
})

test('shipped extension and native permissions preserve the browser security boundary', () => {
  const source = file => readFileSync(new URL('../src-tauri/' + file, import.meta.url), 'utf8')
  const cap = JSON.parse(source('capabilities/default.json'))
  assert.deepEqual(cap.windows, ['main'])
  assert.deepEqual(cap.remote.urls, ['https://discord.com/*', 'https://ptb.discord.com/*', 'https://canary.discord.com/*'])
  assert.ok(cap.permissions.every(p => !(p.identifier || p).startsWith('http:')))
  const manifest = JSON.parse(source('extension/manifest.json'))
  assert.deepEqual(manifest.permissions, ['privacy'])
  assert.equal(manifest.host_permissions, undefined)
  assert.equal(manifest.declarative_net_request, undefined)
  assert.deepEqual(JSON.parse(source('extension/dnr-rules.json')), [])
  assert.doesNotMatch(source('src/main.rs'), /tauri_plugin_http|set_bypass_csp_policy|fetch_image|localize_all_js|theme_from_link/)
  assert.doesNotMatch(source('permissions/dorion.toml'), /fetch_image|localize_all_js|theme_from_link/)
})

test('image helper refuses unsupported content, redirects and oversized streams', async () => {
  let calls = 0
  globalThis.window = {
    location: {href: 'https://discord.com/'},
    async fetch(address, options) {
      calls++
      assert.equal(options.credentials, 'omit')
      assert.equal(options.redirect, 'error')
      if (address.pathname === '/redirect') throw new TypeError('redirect blocked')
      const headers = { 'Content-Type': address.pathname === '/svg' ? 'image/svg+xml' : 'image/png' }
      return new Response(new Uint8Array(address.pathname === '/large' ? 8 * 1024 * 1024 + 1 : 3), { headers })
    }
  }
  for (const url of ['http://example.invalid/', 'data:,text', '/svg', '/redirect', '/large']) {
    assert.equal(await fetchImage(url), null)
  }
  assert.equal(calls, 3)
  globalThis.FileReader = class {
    readAsDataURL(blob) {
      this.result = 'data:' + blob.type + ';size=' + blob.size
      this.onloadend()
    }
  }
  assert.equal(await fetchImage('/good'), 'data:image/png;size=3')
  delete globalThis.FileReader
})

test('repeated listener mounting and removal leave no beforeunload callbacks', () => {
  globalThis.window = new EventTarget()
  proxyAddEventListener()
  let times = 0
  function handler() { times++; assert.equal(this, window) }
  for (let i = 0; i < 1000; i++) {
    window.addEventListener('beforeunload', handler)
    window.removeEventListener('beforeunload', handler)
  }
  window.dispatchEvent(new Event('beforeunload'))
  assert.equal(times, 0)
  window.addEventListener('beforeunload', handler)
  window.addEventListener('beforeunload', handler)
  window.dispatchEvent(new Event('beforeunload'))
  assert.equal(times, 1)
})

test('object handlers, signal cancellation, once and unrelated events retain native behavior', () => {
  globalThis.window = new EventTarget()
  proxyAddEventListener()
  const listener = { times: 0, handleEvent() { this.times++ } }
  const controller = new AbortController()
  window.addEventListener('beforeunload', listener, { signal: controller.signal })
  window.addEventListener('pagehide', listener)
  controller.abort()
  window.dispatchEvent(new Event('beforeunload'))
  assert.equal(listener.times, 0)
  window.addEventListener('beforeunload', listener, { once: true })
  window.dispatchEvent(new Event('beforeunload'))
  window.dispatchEvent(new Event('beforeunload'))
  window.dispatchEvent(new Event('pagehide'))
  assert.equal(listener.times, 2)
})

test('protocol-relative external links resolve against the document, internal links stay native', () => {
  const external = [], local = []
  globalThis.window = {
    location: { href: 'https://discord.com/channels/' },
    __TAURI__: { shell: { open: async href => external.push(href) } },
    open: href => local.push(href)
  }
  proxyOpen()
  window.open('//example.invalid/path?q=1', '_blank')
  window.open('/channels/example')
  assert.deepEqual(external, ['https://example.invalid/path?q=1'])
  assert.deepEqual(local, ['/channels/example'])
})
