// Optional headless test. Only typed arrays of generated pixels, no devices.
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { createRequire } from 'node:module'
import { nativeScreen } from '../src-tauri/injection/shared/native_screen.ts'

test('synthetic Windows buffer produces a readable WebRTC video track', {
  skip: !process.env.PLAYWRIGHT_CORE || !process.env.TEST_CHROMIUM,
  timeout: 90000
}, async () => {
  const { chromium } = createRequire(import.meta.url)(process.env.PLAYWRIGHT_CORE)
  const browser = await chromium.launch({ executablePath: process.env.TEST_CHROMIUM, headless: true })
  try {
    const page = await browser.newPage()
    await page.route('**/*', route => route.fulfill({ contentType: 'text/html', body: '<!doctype html>' }))
    await page.goto('https://localhost/test')
    await page.addScriptTag({content: 'window.nativeScreen = ' + nativeScreen.toString()})
    const result = await page.evaluate(async () => {
      const bytes = new Uint8Array(640 * 360 * 4)
      const event = new EventTarget()
      let stops = 0, releases = 0, frames = 0
      event.releaseBuffer = () => { releases++ }
      const host = {
        Event, crypto, performance, MediaStream, MediaStreamTrackGenerator, VideoFrame,
        addEventListener: window.addEventListener.bind(window),
        removeEventListener: window.removeEventListener.bind(window),
        setTimeout: window.setTimeout.bind(window), clearTimeout: window.clearTimeout.bind(window),
        chrome: { webview: event },
        __TAURI__: {core: {async invoke(cmd, input) {
          if (cmd === 'rustcord_screen_pick') {
            event.dispatchEvent(Object.assign(new Event('sharedbufferreceived'), {
              additionalData: {rustcordScreen:input.id}, getBuffer: () => bytes.buffer
            }))
          } else if (cmd === 'rustcord_screen_frame') {
            await new Promise(resolve => setTimeout(resolve, 20))
            bytes.fill(++frames % 255)
            return [640,360]
          } else if (cmd === 'rustcord_screen_stop') stops++
          else throw new Error('Unrecognized operation')
        }}}
      }
      const stream = await window.nativeScreen(host)({fps:30, resolution:180, hint:'detail'})
      const [track] = stream.getVideoTracks()
      const reader = new MediaStreamTrackProcessor({track}).readable.getReader()
      const {value} = await reader.read()
      const size = [value.displayWidth, value.displayHeight]
      const pixels = new Uint8Array(value.allocationSize())
      await value.copyTo(pixels)
      value.close()
      track.stop()
      await reader.cancel()
      await new Promise(resolve => setTimeout(resolve, 80))
      const end = frames
      await new Promise(resolve => setTimeout(resolve, 80))
      return {stops, releases, size, state:track.readyState, stable:end === frames,
        sound:stream.getAudioTracks().length, frame: pixels.some(v => v !== 0)}
    })
    assert.deepEqual(result, {stops:1, releases:1, size:[320,180], state:'ended', stable:true, sound:0, frame:true})
  } finally { await browser.close() }
})

test('a generated track survives two shared buffer replacements, including padding', {
  skip: !process.env.PLAYWRIGHT_CORE || !process.env.TEST_CHROMIUM,
  timeout: 90000
}, async () => {
  const { chromium } = createRequire(import.meta.url)(process.env.PLAYWRIGHT_CORE)
  const browser = await chromium.launch({ executablePath: process.env.TEST_CHROMIUM, headless: true })
  try {
    const page = await browser.newPage()
    await page.route('**/*', route => route.fulfill({ contentType: 'text/html', body: '<!doctype html>' }))
    await page.goto('https://localhost/test')
    await page.addScriptTag({content: 'window.nativeScreen = ' + nativeScreen.toString()})
    const result = await page.evaluate(async () => {
      const event = new EventTarget()
      const frames = [[320,180], [640,360], [960,540]]
      const buffers = frames.map(([w,h], i) => new Uint8Array(w*h*4 + i*4096).fill(60 + i))
      const releases = [], sizes = []
      let stops = 0, picks = 0, raw = 0, index = 0, grow = false
      event.releaseBuffer = buffer => {
        releases.push(buffers.findIndex(view => view.buffer === buffer))
        structuredClone(buffer, {transfer:[buffer]})
      }
      const host = {
        Event, crypto, performance, MediaStream, MediaStreamTrackGenerator, VideoFrame,
        addEventListener: window.addEventListener.bind(window),
        removeEventListener: window.removeEventListener.bind(window),
        setTimeout: window.setTimeout.bind(window), clearTimeout: window.clearTimeout.bind(window),
        chrome: { webview: event },
        __TAURI__: {core: {async invoke(cmd, input) {
          function post(i) {
            event.dispatchEvent(Object.assign(new Event('sharedbufferreceived'), {
              additionalData: {rustcordScreen:input.id, rustcordResize:i > 0},
              getBuffer: () => buffers[i].buffer
            }))
          }
          if (cmd === 'rustcord_screen_pick') {
            picks++
            post(0)
            return {resolution:0, fps:30, sound:false, shared:true}
          }
          if (cmd === 'rustcord_screen_stop') { stops++; return }
          if (cmd !== 'rustcord_screen_frame') throw Error('Unexpected request')
          if (input.raw) raw++
          await new Promise(resolve => setTimeout(resolve, 20))
          if (grow) {
            grow = false
            const i = ++index
            if (i === 1) post(i)
            else setTimeout(() => post(i), 0)
            return [0,0,0,buffers[i].byteLength]
          }
          return [...frames[index],0]
        }}}
      }
      const stream = await window.nativeScreen(host)({fps:30, resolution:0, hint:'detail'})
      const [track] = stream.getVideoTracks()
      const reader = new MediaStreamTrackProcessor({track}).readable.getReader()
      for (const [width] of frames) {
        grow = sizes.length > 0
        for (;;) {
          const {value} = await reader.read()
          if (!value) throw Error('Track ended during growth')
          const size = [value.displayWidth, value.displayHeight]
          value.close()
          if (size[0] === width) { sizes.push(size); break }
        }
      }
      track.stop()
      await reader.cancel()
      return {picks,raw,stops,releases,sizes}
    })
    assert.deepEqual(result, {picks:1, raw:0, stops:1, releases:[0,1,2], sizes:[[320,180],[640,360],[960,540]]})
  } finally { await browser.close() }
})

test('synthetic stereo continues on still pictures and mutes without stopping video', {
  skip: !process.env.PLAYWRIGHT_CORE || !process.env.TEST_CHROMIUM,
  timeout: 90000
}, async () => {
  const { chromium } = createRequire(import.meta.url)(process.env.PLAYWRIGHT_CORE)
  const browser = await chromium.launch({ executablePath: process.env.TEST_CHROMIUM, headless: true })
  try {
    const page = await browser.newPage()
    await page.route('**/*', route => route.fulfill({ contentType: 'text/html', body: '<!doctype html>' }))
    await page.goto('https://localhost/test')
    await page.addScriptTag({content: 'window.nativeScreen = ' + nativeScreen.toString()})
    const result = await page.evaluate(async () => {
      // No audio device, player, screen source or native IPC. Left and right
      // contain distinct constant values, deliberately split across packets.
      const videoBytes = 320 * 180 * 4
      const buffer = new ArrayBuffer(videoBytes + 192000)
      const sound = new Int16Array(buffer, videoBytes)
      for (let i = 0; i < sound.length; i += 2) {
        sound[i] = 8192
        sound[i + 1] = -16384
      }
      const event = new EventTarget()
      let stops = 0, mutes = 0, releases = 0, frames = 0
      event.releaseBuffer = () => { releases++ }
      const host = {
        Event, crypto, performance, MediaStream, MediaStreamTrackGenerator, VideoFrame, AudioData,
        addEventListener: window.addEventListener.bind(window),
        removeEventListener: window.removeEventListener.bind(window),
        setTimeout: window.setTimeout.bind(window), clearTimeout: window.clearTimeout.bind(window),
        chrome: { webview: event },
        __TAURI__: {core: {async invoke(cmd, input) {
          if (cmd === 'rustcord_screen_pick') {
            if (!input.sound) throw Error('Expected explicit opt-in')
            event.dispatchEvent(Object.assign(new Event('sharedbufferreceived'), {
              additionalData: {rustcordScreen:input.id}, getBuffer: () => buffer
            }))
            return true
          } else if (cmd === 'rustcord_screen_frame') {
            await new Promise(resolve => setTimeout(resolve, 12))
            if (++frames === 1) return [320,180,0]
            if (mutes) return [320,180,-1]
            return [0,0,frames % 2 === 0 ? 1152 : 2688]
          } else if (cmd === 'rustcord_screen_mute') mutes++
          else if (cmd === 'rustcord_screen_stop') stops++
          else throw Error('Unrecognized operation')
        }}}
      }
      const pick = window.nativeScreen(host)
      if (!pick.supportsAudio) throw Error('Missing audio generator')
      const stream = await pick({fps:60, resolution:0, hint:'detail',sound:true})
      const [video] = stream.getVideoTracks()
      const [audio] = stream.getAudioTracks()
      if (!audio) throw Error('Missing audio track')
      const reader = new MediaStreamTrackProcessor({track:audio}).readable.getReader()
      const read = async () => {
        const {value} = await Promise.race([reader.read(), new Promise((_,reject) =>
          setTimeout(() => reject(new Error('Audio timed out')), 8000))])
        const samples = []
        for (const planeIndex of [0,1]) {
          const out = new Float32Array(value.numberOfFrames)
          value.copyTo(out, {planeIndex,format:'f32-planar'})
          samples.push(out[0])
        }
        const info = [value.sampleRate,value.numberOfChannels,value.numberOfFrames,...samples]
        value.close()
        return info
      }
      const first = await read()
      const second = await read()
      // Exercise the WebRTC sender and a local peer. No STUN/TURN server,
      // playback element, system audio, screen or microphone is involved.
      const tx = new RTCPeerConnection({iceServers:[]})
      const rx = new RTCPeerConnection({iceServers:[]})
      const complete = pc => new Promise(resolve => {
        if (pc.iceGatheringState === 'complete') return resolve()
        pc.onicegatheringstatechange = () => { if (pc.iceGatheringState === 'complete') resolve() }
      })
      let delivered = false
      try {
        tx.addTrack(audio,stream)
        await tx.setLocalDescription(await tx.createOffer())
        await complete(tx)
        await rx.setRemoteDescription(tx.localDescription)
        await rx.setLocalDescription(await rx.createAnswer())
        await complete(rx)
        await tx.setRemoteDescription(rx.localDescription)
        const deadline = performance.now() + 15000
        while (performance.now() < deadline) {
          const stats = [...(await rx.getStats()).values()]
          if (stats.some(r => r.type === 'inbound-rtp' && r.kind === 'audio' && r.packetsReceived > 3 && r.bytesReceived > 0)) {
            delivered = true
            break
          }
          await new Promise(resolve => setTimeout(resolve,100))
        }
      } finally { tx.close(); rx.close() }
      const before = frames
      audio.stop()
      await reader.cancel()
      await new Promise(resolve => setTimeout(resolve, 120))
      const continued = video.readyState === 'live' && frames > before
      video.stop()
      return {stops, mutes, releases, first, second, delivered, continued, muted: audio.readyState === 'ended'}
    })
    const {first,second,...lifecycle} = result
    for (const packet of [first,second]) {
      assert.deepEqual(packet.slice(0,3),[48000,2,480])
      // Positive s16 can be normalized by 32767 or by 32768. Allow one
      // quantization step when reading back through planar floats.
      assert.ok(Math.abs(packet[3] - 0.25) < 1 / 32768)
      assert.ok(Math.abs(packet[4] + 0.5) < 1 / 32768)
    }
    assert.deepEqual(lifecycle, {stops:1, mutes:1, releases:1, delivered:true, continued:true, muted:true})
  } finally { await browser.close() }
})
