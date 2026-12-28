// Only generated BGRX bytes and a mock bridge. No native picker, media devices,
// audio, keyboard, mouse, screenshots or external requests are used.
import { strict as assert } from 'node:assert'
import { createRequire } from 'node:module'
import { test } from 'node:test'
import { nativeScreen } from '../src-tauri/injection/shared/native_screen.ts'

test('a single synthetic image primes the outgoing track and a later WebRTC clone', {
  skip: !process.env.PLAYWRIGHT_CORE || !process.env.TEST_CHROMIUM,
  timeout: 90000
}, async () => {
  const { chromium } = createRequire(import.meta.url)(process.env.PLAYWRIGHT_CORE)
  const browser = await chromium.launch({
    executablePath: process.env.TEST_CHROMIUM,
    headless: true,
    args: ['--disable-audio-output', '--disable-background-networking']
  })
  try {
    const page = await browser.newPage({ serviceWorkers: 'block' })
    await page.route('**/*', route => route.fulfill({ contentType: 'text/html', body: '<!doctype html>' }))
    await page.goto('https://localhost/test')
    await page.addScriptTag({ content: 'window.nativeScreen = ' + nativeScreen.toString() })
    for (const [width, height, resolution, fps] of [
      [640, 360, 0, 60], [1920, 1080, 720, 30], [640, 360, 0, 15], [960, 540, 0, 120]
    ]) {
      const report = await page.evaluate(async ({ width, height, resolution, fps }) => {
        const delay = ms => new Promise(resolve => setTimeout(resolve, ms))
        const bytes = new Uint8Array(width * height * 4).fill(91)
        const bridge = new EventTarget()
        let requests = 0, stops = 0, released = 0
        bridge.releaseBuffer = () => { released++ }
        const pick = window.nativeScreen({
          Event, crypto, performance, MediaStream, MediaStreamTrackGenerator, VideoFrame,
          addEventListener: window.addEventListener.bind(window),
          removeEventListener: window.removeEventListener.bind(window),
          setTimeout: window.setTimeout.bind(window), clearTimeout: window.clearTimeout.bind(window),
          chrome: { webview: bridge },
          __TAURI__: { core: { async invoke(cmd, input) {
            if (cmd === 'rustcord_screen_pick' && input.sound === false) {
              bridge.dispatchEvent(Object.assign(new Event('sharedbufferreceived'), {
                additionalData: { rustcordScreen: input.id }, getBuffer: () => bytes.buffer
              }))
              return false
            }
            if (cmd === 'rustcord_screen_frame') {
              await delay(Math.round(1000 / fps))
              return ++requests === 1 ? [width, height, 0] : [0, 0, 0]
            }
            if (cmd === 'rustcord_screen_stop') { stops++; return }
            throw Error('Unexpected mock request')
          } } }
        })
        const stream = await pick({ resolution, fps, hint: 'detail' })
        const [track] = stream.getVideoTracks()
        const size = t => [t.getSettings().width, t.getSettings().height]
        // Intentionally no yielding here. The caller must see real dimensions
        // and be able to set the Vencord frame-rate constraint immediately.
        const initial = size(track)
        let copy
        let stage = 'original'
        try {
          await track.applyConstraints({ frameRate: { max: fps } })
          const cap = track.getConstraints().frameRate?.max
          stage = 'clone'
          copy = track.clone()
          // The late subscriber has never received the initial image.
          const deadline = performance.now() + 2500
          while (performance.now() < deadline && !copy.getSettings().width) await delay(15)
          const cloneSize = size(copy)
          await copy.applyConstraints({ frameRate: { max: 30 } })
          const cloneCap = copy.getConstraints().frameRate?.max
          copy.stop()
          const live = track.readyState === 'live'
          track.stop()
          return { initial, cap, cloneSize, cloneCap, live, stops, released, static: requests > 1 }
        } catch (error) {
          throw Error(stage + ' track ' + width + '×' + height + ' (' + requests +
            ' pulls), initial dimensions ' + JSON.stringify(initial) + ': ' + error)
        } finally {
          if (copy?.readyState === 'live') copy.stop()
          if (track.readyState === 'live') track.stop()
        }
      }, { width, height, resolution, fps })
      const scale = resolution ? Math.min(resolution / height, 1) : 1
      const size = [Math.round(width * scale), Math.round(height * scale)]
      assert.deepEqual(report, {
        initial: size, cap: fps, cloneSize: size, cloneCap: 30,
        live: true, stops: 1, released: 1, static: true
      })
    }
  } finally { await browser.close() }
})
