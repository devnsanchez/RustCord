// node --test scripts/test-display-media.mjs (Node 24+). No real media devices.
import { strict as assert } from 'node:assert'
import { test } from 'node:test'
import { configureDisplayMedia } from '../src-tauri/injection/shared/display_media.ts'

function fakeBrowser(platform = 'Win32', restrictOwnAudio = true) {
  const calls = []
  const stream = { id: 'synthetic-stream' }
  const mediaDevices = {
    getSupportedConstraints: () => ({ restrictOwnAudio }),
    async getDisplayMedia(options) {
      assert.equal(this, mediaDevices)
      calls.push(options)
      for (const key of ['width', 'height', 'frameRate']) {
        const range = options?.video?.[key]
        if (range?.exact !== undefined || range?.min !== undefined) throw new TypeError(key)
        if (range?.max <= 0) throw new DOMException(key, 'OverconstrainedError')
      }
      return stream
    }
  }
  return { platform, mediaDevices, calls, stream }
}

test('Windows repairs invalid startup quality synchronously, with muted audio', async () => {
  const browser = fakeBrowser('Win32', false)
  const devices = browser.mediaDevices
  const video = Object.freeze({
    width: Object.freeze({ exact: 1280 }),
    height: Object.freeze({ min: 720, max: 480 }),
    frameRate: Object.freeze({ max: 0 }),
    displaySurface: 'monitor'
  })
  const options = Object.freeze({ video, audio: false, surfaceSwitching: 'include' })
  await assert.rejects(devices.getDisplayMedia(options), TypeError)
  await assert.rejects(devices.getDisplayMedia({ video: { frameRate: video.frameRate } }),
    { name: 'OverconstrainedError' })
  browser.calls.length = 0
  configureDisplayMedia(browser)
  const result = devices.getDisplayMedia(options)
  assert.deepEqual(browser.calls, [{
    ...options,
    video: {
      width: { ideal: 1280, max: 1280 },
      height: { ideal: 480, max: 480 },
      frameRate: { max: 30 },
      displaySurface: 'monitor'
    }
  }])
  assert.equal(await result, browser.stream)
})

test('Vencord audio choices survive while valid quality and source stay intact', async () => {
  const browser = fakeBrowser()
  configureDisplayMedia(browser)
  const video = { frameRate: { max: 15 }, displaySurface: 'window' }
  for (const systemAudio of ['include', 'exclude']) {
    const options = { video, audio: { echoCancellation: false }, systemAudio }
    await browser.mediaDevices.getDisplayMedia(options)
    const sent = browser.calls.at(-1)
    assert.equal(sent.video, video)
    assert.deepEqual(sent.audio, { echoCancellation: false, restrictOwnAudio: true })
    assert.equal(sent.windowAudio, systemAudio === 'exclude' ? 'exclude' : 'window')
    assert.equal(sent.systemAudio, systemAudio)
    assert.equal(options.audio.restrictOwnAudio, undefined)
  }
})

test('other platforms and requests with no repairs are passed through', async () => {
  for (const platform of ['Linux', 'Win32']) {
    const browser = fakeBrowser(platform)
    const original = browser.mediaDevices.getDisplayMedia
    configureDisplayMedia(browser)
    if (platform === 'Linux') assert.equal(browser.mediaDevices.getDisplayMedia, original)
    const options = { video: { height: { ideal: 720 }, frameRate: { max: 30 } }, audio: false }
    await browser.mediaDevices.getDisplayMedia(options)
    assert.equal(browser.calls[0], options)
  }
})

test('cancellation is propagated once without retry', async () => {
  const browser = fakeBrowser()
  const denial = new DOMException('Cancelled', 'NotAllowedError')
  let count = 0
  browser.mediaDevices.getDisplayMedia = async () => { count++; throw denial }
  configureDisplayMedia(browser)
  await assert.rejects(browser.mediaDevices.getDisplayMedia({ video: true, audio: true }), denial)
  assert.equal(count, 1)
})
