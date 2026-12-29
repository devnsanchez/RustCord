// Exercise the injected request paths with only in-memory stubs, no network.
import { strict as assert } from 'node:assert'
import { registerHooks } from 'node:module'
import { test } from 'node:test'

// Node 24 requires the suffix omitted by the injection bundler.
const hooks = registerHooks({
  resolve(specifier, context, next) {
    if (specifier === './util' || specifier === './wait_elm') specifier += '.ts'
    return next(specifier, context)
  },
})
const { proxyFetch, proxyXHR } = await import('../src-tauri/injection/shared/recreate.ts')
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

test('external routing respects the extension and repeated telemetry blocks stay effective', async () => {
  for (const extension of [false, true]) {
    const { native, bridge } = await setup(extension)
    for (let i = 0; i < 2; i++) {
      await window.fetch('/api/v10/science')
      await window.fetch('https://discord.com/api/v9/track')
    }
    assert.deepEqual(native, [])
    assert.deepEqual(bridge, [])
    const external = 'https://example.invalid/asset'
    await window.fetch(external)
    assert.deepEqual(native, extension ? [[external, undefined]] : [])
    assert.deepEqual(bridge, extension ? [] : [[external, { responseType: 3 }]])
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
