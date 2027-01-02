// node --test scripts/test-native-screen.mjs (Node 24+).
// Every endpoint, byte, media track and clock here is synthetic.
import { strict as assert } from 'node:assert'
import { readFileSync } from 'node:fs'
import { test } from 'node:test'
import { setImmediate as flush } from 'node:timers/promises'
import { nativeScreen } from '../src-tauri/injection/shared/native_screen.ts'

const prefs = { fps: 60, resolution: 2, hint: 'motion' }

test('screen commands are registered and allowed for the main Discord window', () => {
  const load = path => readFileSync(new URL('../src-tauri/' + path, import.meta.url), 'utf8')
  const commands = load('src/main.rs')
  const acl = load('permissions/dorion.toml').split('commands.allow = [')[1].split(']')[0]
  const capability = JSON.parse(load('capabilities/default.json'))
  assert.ok(capability.permissions.includes('dorion-commands'))
  assert.deepEqual(capability.windows, ['main'])
  assert.deepEqual(capability.remote.urls.slice().sort(), [
    'https://canary.discord.com/*', 'https://discord.com/*', 'https://ptb.discord.com/*'
  ])
  for (const action of ['supported','pick','frame','mute','stop']) {
    const name = 'rustcord_screen_' + action
    assert.ok(commands.includes('screen::' + name + ','), name)
    assert.ok(acl.includes('"' + name + '"'), name)
  }
})

function fixture({ autoBuffer = true, cancellation = false, audio = false, denied = false, choice } = {}) {
  const videoBytes = 8 * 4 * 4
  const buffer = new ArrayBuffer(videoBytes + (audio && !denied ? 192000 : 0))
  new Uint8Array(buffer).fill(27)
  const calls = [], writes = [], released = [], timers = new Map()
  const closed = Promise.withResolvers(), audioClosed = Promise.withResolvers()
  const audioWrites = [], generators = []
  let track, request, listener, pagehide, concurrent = 0, time = 12.5, serial = 0, authorized = false
  const writer = {
    closed: closed.promise,
    async abort() { closed.reject(new Error('closed')) },
    async write(frame) { writes.push(frame) }
  }
  const audioWriter = {
    closed: audioClosed.promise,
    async abort() { audioClosed.reject(Error('closed')) },
    async write(chunk) { audioWrites.push(chunk) }
  }
  class Generator extends EventTarget {
    constructor({ kind }) {
      super()
      this.kind = kind
      this.readyState = 'live'
      this.writable = { getWriter: () => kind === 'audio' ? audioWriter : writer }
      if (kind === 'video') track = this
      generators.push(this)
    }
    stop() { this.readyState = 'ended' }
  }
  const originalStop = Generator.prototype.stop
  function send(id = 'test-id') {
    listener?.({
      additionalData: { rustcordScreen: id },
      getBuffer() { assert.equal(id, 'test-id'); return buffer }
    })
  }
  const bridge = {
    addEventListener(name, fn) { assert.equal(name, 'sharedbufferreceived'); listener = fn },
    removeEventListener(name, fn) { assert.equal(listener, fn); listener = undefined },
    releaseBuffer(buf) { released.push(buf) }
  }
  const browser = {
    Event, MediaStreamTrackGenerator: Generator,
    MediaStream: class {
      constructor(tracks) { this.tracks = tracks }
      removeTrack(track) { this.tracks = this.tracks.filter(t => t !== track) }
      getVideoTracks() { return this.tracks.filter(t => t.kind === 'video') }
      getAudioTracks() { return this.tracks.filter(t => t.kind === 'audio') }
    },
    VideoFrame: class {
      constructor(bytes, init) {
        if (choice && bytes.buffer !== buffer) {
          assert.equal(bytes.byteLength,init.codedWidth * init.codedHeight * 4)
          assert.equal(bytes[0],91)
        } else if (authorized || bytes.buffer === buffer) {
          assert.equal(bytes.buffer, buffer)
          assert.equal(bytes.byteLength,init.codedWidth * init.codedHeight * 4)
          assert.ok(bytes.byteOffset + bytes.byteLength <= videoBytes)
        } else assert.equal(bytes, buffer)
        this.init = init
      }
      close() { this.closed = true }
    },
    AudioData: audio ? class {
      constructor(init) {
        this.init = { ...init, data: init.data.slice() }
      }
      close() { this.closed = true }
    } : undefined,
    performance: { now: () => time },
    crypto: { randomUUID: () => 'test-id' },
    addEventListener(name, fn) { assert.equal(name, 'pagehide'); pagehide = fn },
    removeEventListener(name, fn) { assert.equal(pagehide, fn); pagehide = undefined },
    setTimeout(fn, ms) { assert.ok([500,1000,10000,150000].includes(ms)); timers.set(++serial, {fn, ms}); return serial },
    clearTimeout(id) { timers.delete(id) },
    chrome: { webview: bridge },
    __TAURI__: { core: {
      async invoke(method, args) {
        calls.push([method, args])
        assert.equal(args.id, 'test-id')
        switch (method) {
          case 'rustcord_screen_pick':
            if (cancellation) throw 'cancelled'
            if (autoBuffer) send()
            authorized = audio && !denied && args.sound
            return choice ?? authorized
          case 'rustcord_screen_frame':
            assert.equal(++concurrent, 1)
            request = Promise.withResolvers()
            try { return await request.promise } finally { concurrent-- }
          case 'rustcord_screen_stop': return
          case 'rustcord_screen_mute': return
          default: throw Error('unexpected command')
        }
      }
    }}
  }
  return {
    browser, calls, writes, timers, send, writer, closed, generators, released,
    remap: (data, id = 'test-id') => listener?.({
      additionalData: { rustcordScreen: id, rustcordResize: true },
      getBuffer() { assert.equal(id, 'test-id'); return data }
    }),
    audioWrites, audioWriter, audioClosed,
    tick: ms => {
      const [id, {fn}] = [...timers].find(([, timer]) => ms === undefined || timer.ms === ms)
      timers.delete(id)
      fn()
    },
    advance: ms => { time += ms },
    packet: (length, value) => new Uint8Array(buffer, videoBytes, length).fill(value),
    launch: (changes = {}) => nativeScreen(browser)({ ...prefs, ...changes }),
    hide: () => pagehide(),
    get track() { return track },
    frame: dimensions => request.resolve(dimensions),
    fail: (reason = 'private native error') => request.reject(reason),
    verify(release = true, extra = []) {
      assert.equal(calls.filter(([cmd]) => cmd === 'rustcord_screen_stop').length, 1)
      assert.equal(Generator.prototype.stop, originalStop)
      assert.equal(track.readyState, 'ended')
      assert.equal(timers.size, 0)
      assert.equal(listener, undefined)
      assert.equal(pagehide, undefined)
      assert.deepEqual(released, release ? [buffer, ...extra] : [])
      assert.ok(new Uint8Array(buffer, 0, videoBytes).every(x => x === 27))
      assert.ok(generators.every(t => t.readyState === 'ended'))
      assert.ok(audioWrites.every(a => a.closed))
      assert.ok(writes.every(frame => frame.closed))
    }
  }
}

// One factory, multiple calls. Each attempt owns its clock, writer and ID.
function delayedPicker() {
  const f = fixture()
  const requests = [], stopped = [], frames = []
  const page = new EventTarget()
  delete f.browser.chrome
  f.browser.addEventListener = page.addEventListener.bind(page)
  f.browser.removeEventListener = page.removeEventListener.bind(page)
  f.browser.crypto.randomUUID = () => 'request-' + (requests.length + 1)
  f.browser.MediaStreamTrackGenerator = class extends EventTarget {
    readyState = 'live'
    writable = new WritableStream()
    stop() { this.readyState = 'ended' }
  }
  f.browser.__TAURI__.core.invoke = async (command, args) => {
    if (command === 'rustcord_screen_stop') return void stopped.push(args.id)
    if (command === 'rustcord_screen_frame') { frames.push(args.id); throw 'transport' }
    assert.equal(command, 'rustcord_screen_pick')
    const request = Promise.withResolvers()
    requests.push({ ...request, args })
    return request.promise
  }
  return { ...f, pick:nativeScreen(f.browser), requests, stopped, frames,
    hide: () => page.dispatchEvent(new Event('pagehide')) }
}

test('duplicate calls reject synchronously without sharing a picker or stopping its owner', async () => {
  const f = delayedPicker()
  const first = f.pick(prefs)
  const duplicate = f.pick({ ...prefs, fps:15, sound:true })
  assert.equal(f.requests.length, 1)
  await assert.rejects(duplicate, {name:'AbortError'})
  f.advance(12000)
  await assert.rejects(f.pick(prefs), {name:'AbortError'})
  assert.equal(f.requests.length, 1)
  assert.equal(f.requests[0].args.fps, prefs.fps)
  assert.deepEqual(f.stopped, [])
  f.requests[0].reject('cancelled')
  await assert.rejects(first, {name:'NotAllowedError'})
  const next = f.pick(prefs)
  f.requests[1].reject('pending')
  await assert.rejects(next, {name:'AbortError'})
  const busy = f.pick(prefs)
  f.requests[2].reject('busy')
  await assert.rejects(busy, {name:'NotReadableError', message:'RustCord/busy'})
  assert.deepEqual(f.stopped, ['request-1'])
  assert.equal(f.timers.size, 0)
})

test('Rust arbitrates an unanswered picker retry and late cleanup cannot unlock the new owner', async () => {
  const f = delayedPicker()
  const first = f.pick(prefs)
  f.advance(12001)
  const second = f.pick({ ...prefs, fps:15 })
  assert.equal(f.requests.length, 2)
  assert.deepEqual(f.stopped, [])
  f.requests[0].reject('cancelled')
  await assert.rejects(first, {name:'NotAllowedError'})
  await assert.rejects(f.pick(prefs), {name:'AbortError'})
  assert.deepEqual(f.stopped, ['request-1'])
  assert.equal(f.requests.length, 2)
  f.requests[1].resolve(false)
  await assert.rejects(second, {message:'RustCord/transport'})
  assert.deepEqual(f.frames, ['request-2'])
  assert.deepEqual(f.stopped, ['request-1', 'request-2'])
  assert.equal(f.timers.size, 0)
})

test('lost IPC and pagehide release only their own request and ignore a late reply', async () => {
  for (const reason of ['timeout', 'pagehide']) {
    const f = delayedPicker()
    const first = f.pick(prefs)
    if (reason === 'timeout') f.tick(150000)
    else f.hide()
    await assert.rejects(first, {name:'NotReadableError'})
    assert.deepEqual(f.stopped, ['request-1'])
    const next = f.pick(prefs)
    f.requests[0].resolve(false)
    await flush()
    assert.deepEqual(f.frames, [])
    assert.equal(f.timers.size, 1)
    f.requests[1].reject(new Error('pending'))
    await assert.rejects(next, {name:'AbortError'})
    assert.deepEqual(f.stopped, ['request-1'])
    assert.equal(f.timers.size, 0)
  }
})

test('an accepted picker awaiting its first frame cannot be superseded, frame busy means transport', async () => {
  const f = fixture()
  const pick = nativeScreen(f.browser)
  const first = pick(prefs)
  await flush()
  f.advance(12001)
  await assert.rejects(pick(prefs), {name:'AbortError'})
  assert.deepEqual(f.calls.map(([cmd]) => cmd), ['rustcord_screen_pick','rustcord_screen_frame'])
  f.fail('busy')
  await assert.rejects(first, {message:'RustCord/transport'})
  f.verify()
})

test('only private packets after priming transfer ownership, with a fallback for older hosts', async () => {
  for (const supported of [false, true]) {
    const f = fixture({autoBuffer:false, choice:{sound:false, shared:false, resolution:0, fps:30}})
    let attempts = 0
    f.browser.VideoFrame = class {
      constructor(bytes, init) {
        assert.equal(bytes.byteOffset, 12)
        assert.equal(bytes.byteLength, 128)
        if (init.transfer) {
          attempts++
          if (!supported) throw new TypeError('no transfer')
          bytes = structuredClone(bytes, {transfer:init.transfer})
        }
        assert.ok(bytes.every(x => x === 91))
      }
      close() { this.closed = true }
    }
    const opening = nativeScreen(f.browser, true)(prefs)
    await flush()
    for (let i = 0; i < 3; i++) {
      const packet = new Uint8Array(12 + 128).fill(91)
      new Uint32Array(packet.buffer,0,3).set([8,4,0])
      f.frame(packet.buffer)
      if (!i) await opening
      await flush()
      assert.equal(packet.byteLength, supported && i ? 0 : 140)
      f.advance(1600)
    }
    assert.equal(attempts, supported ? 2 : 1)
    f.track.stop()
    f.verify(false)
  }
})

test('unsupported hosts never open a native picker and a missing bridge allows IPC', () => {
  assert.equal(nativeScreen({}), undefined)
  const f = fixture()
  delete f.browser.chrome.webview.releaseBuffer
  assert.equal(typeof nativeScreen(f.browser), 'function')
  assert.deepEqual(f.calls, [])
})

test('waits for the right buffer and first written image; one request at a time', async () => {
  const f = fixture({autoBuffer: false})
  let started = false
  const promise = f.launch().then(stream => { started = true; return stream })
  await flush()
  f.send('unrelated')
  await flush()
  assert.deepEqual(f.calls, [['rustcord_screen_pick', {id:'test-id', fps:60, resolution:2, sound:false, shared:true}]])
  f.send()
  await flush()
  f.frame([0, 0])
  await flush()
  assert.equal(started, false)
  assert.equal(f.writes.length, 0)
  f.frame([8, 4])
  const stream = await promise
  assert.deepEqual(stream.getAudioTracks(), [])
  assert.deepEqual(stream.getVideoTracks(), [f.track])
  assert.equal(f.track.contentHint, 'motion')
  assert.deepEqual(f.writes[0].init, {
    format:'BGRX', codedWidth:8, codedHeight:4, timestamp:12500, displayWidth:4, displayHeight:2
  })
  assert.equal(f.timers.size, 0)
  f.frame([3, 1])
  await flush()
  assert.equal(f.writes[1].init.displayWidth, 3)
  assert.ok(f.writes[1].init.timestamp > f.writes[0].init.timestamp)
  f.track.stop()
  f.track.stop()
  const requests = f.calls.length
  f.frame([8, 4])
  await flush()
  assert.equal(f.calls.length, requests)
  assert.equal(f.writes.length, 2)
  f.verify()
})

test('a single Windows selection survives a lost shared buffer, including PCM', async () => {
  for (const shared of [true,false]) {
    const choice = {resolution:0,fps:30,sound:true,shared}
    const f = fixture({autoBuffer:false, audio:true, choice})
    const opening = f.launch({sound:true})
    await flush()
    if (shared) {
      f.tick(500)
      await flush()
    }
    const bytes = new Uint8Array(12 + 8*4*4 + 1920)
    new Int32Array(bytes.buffer,0,3).set([8,4,1920])
    bytes.fill(91,12,12 + 8*4*4)
    bytes.fill(17,12 + 8*4*4)
    f.frame(bytes.buffer)
    const stream = await opening
    assert.equal(f.writes[0].init.displayHeight,4)
    assert.deepEqual(stream.rustcordQuality,{resolution:0,fps:30,sound:true})
    assert.equal(f.audioWrites.length,1)
    assert.ok(f.audioWrites[0].init.data.every(v => v === 17))
    assert.equal(f.calls.filter(([cmd]) => cmd === 'rustcord_screen_pick').length,1)
    assert.equal(f.calls[1][1].raw,true)
    f.track.stop()
    f.verify(false)
  }
})

test('a window can outgrow the first buffer between selection and the first frame', async () => {
  const choice = {resolution:0,fps:60,sound:false,shared:true}
  const f = fixture({choice})
  const opening = f.launch()
  await flush()
  const packet = new Uint8Array(12 + 16 * 8 * 4)
  new Int32Array(packet.buffer,0,3).set([16,8,0])
  packet.fill(91,12)
  f.frame(packet.buffer)
  const stream = await opening
  assert.equal(f.writes[0].init.displayWidth,16)
  assert.equal(f.writes[0].init.displayHeight,8)
  assert.equal(f.calls.at(-1)[1].raw,true)
  assert.equal(f.released.length, 1)
  stream.getVideoTracks()[0].stop()
  f.verify()
})

test('growth keeps the shared path, PCM and quality change for either IPC delivery order', async () => {
  for (const eventFirst of [true, false]) {
    const f = fixture({audio:true, choice:{resolution:0,fps:60,sound:true,shared:true}})
    const opening = f.launch({sound:true})
    await flush()
    f.frame([8,4,0])
    const stream = await opening
    const change = stream.rustcordVideo.set(720,30)
    const bytes = new Uint8Array(16*8*4 + 192000)
    bytes.fill(91, 0, 16*8*4)
    bytes.fill(17, 16*8*4)
    f.remap(bytes.buffer, 'another-share')
    if (eventFirst) f.remap(bytes.buffer)
    f.frame([0,0,0,bytes.length])
    await flush()
    if (!eventFirst) {
      assert.equal(f.released.length, 0)
      f.remap(bytes.buffer)
      await flush()
    }
    assert.equal(f.released.length, 1)
    assert.equal(f.calls.at(-1)[1].raw, false)
    assert.equal(f.calls.at(-1)[1].fps, 30)
    f.frame([16,8,1920])
    await change
    assert.equal(f.audioWrites.length, 1)
    assert.ok(f.audioWrites[0].init.data.every(v => v === 17))
    assert.equal(f.writes[1].init.codedWidth, 16)
    assert.equal(stream.rustcordVideo.get().fps, 30)
    await flush()
    assert.equal(f.calls.at(-1)[1].raw, false)
    assert.equal(f.calls.filter(([cmd]) => cmd === 'rustcord_screen_pick').length, 1)
    f.track.stop()
    f.verify(true, [bytes.buffer])
  }
})

test('a stable smaller source releases the big mapping, preserving PCM and a static frame', async () => {
  for (const eventFirst of [true, false]) {
    const f = fixture({audio:true, choice:{resolution:0,fps:30,sound:true,shared:true}})
    const opening = f.launch({sound:true})
    await flush()
    f.frame([8,4,0])
    const stream = await opening
    const small = new Uint8Array(4*2*4 + 192000)
    small.fill(91, 0, 4*2*4)
    small.fill(13, 4*2*4)
    if (eventFirst) f.remap(small.buffer)
    f.frame([0,0,0,small.length])
    await flush()
    if (!eventFirst) {
      assert.equal(f.released.length, 0)
      f.remap(small.buffer)
      await flush()
    }
    assert.equal(f.released.length, 1)
    assert.equal(f.calls.at(-1)[1].raw, false)
    f.frame([4,2,1920])
    await flush()
    assert.equal(f.audioWrites.length, 1)
    assert.ok(f.audioWrites[0].init.data.every(v => v === 13))
    assert.equal(f.writes[1].init.codedWidth, 4)
    assert.equal(stream.rustcordVideo.get().width, 4)
    assert.equal(f.calls.filter(([cmd]) => cmd === 'rustcord_screen_pick').length, 1)
    f.track.stop()
    f.verify(true, [small.buffer])
  }
})

test('resize before first picture survives timeout, wrong length, late delivery and cancellation', async () => {
  for (const scenario of ['lost', 'wrong', 'cancel']) {
    const f = fixture({choice:{resolution:0,fps:60,sound:false,shared:true}})
    const opening = f.launch()
    await flush()
    const bytes = new Uint8Array(16*8*4)
    const extra = []
    if (scenario === 'wrong') {
      extra.push(new ArrayBuffer(bytes.length - 4))
      f.remap(extra[0])
    }
    f.frame([0,0,0,bytes.length])
    await flush()
    if (scenario === 'cancel') {
      f.hide()
      await assert.rejects(opening, {name:'NotReadableError'})
      await flush()
      f.verify()
      continue
    }
    if (scenario === 'lost') {
      f.tick(500)
      await flush()
      extra.push(bytes.buffer)
      f.remap(bytes.buffer)
    }
    assert.equal(f.calls.at(-1)[1].raw, true)
    const packet = new Uint8Array(12 + bytes.length)
    new Int32Array(packet.buffer,0,3).set([16,8,0])
    packet.fill(91,12)
    f.frame(packet.buffer)
    const stream = await opening
    assert.equal(stream.rustcordVideo.get().width, 16)
    assert.equal(f.calls.filter(([cmd]) => cmd === 'rustcord_screen_pick').length, 1)
    f.track.stop()
    f.verify(true, extra)
  }
})

test('refused WebView memory uses private pixels without another picker', async () => {
  const f = fixture()
  let copies = 0
  f.browser.VideoFrame = class {
    constructor(bytes) {
      if (bytes instanceof ArrayBuffer) throw Error('unsupported memory')
      assert.equal(bytes.byteLength,8 * 4 * 4)
      assert.equal(bytes[0],27)
      copies++
    }
    close() { this.closed = true }
  }
  const opening = f.launch()
  await flush()
  f.frame([8,4,0])
  await opening
  assert.equal(copies,1)
  assert.equal(f.calls.at(-1)[1].raw,true)
  const packet = new Uint8Array(12 + 8*4*4)
  new Int32Array(packet.buffer,0,3).set([8,4,0])
  packet.fill(27,12)
  f.frame(packet.buffer)
  await flush()
  assert.equal(copies,2)
  assert.equal(f.released.length,1)
  assert.equal(f.calls.filter(([cmd]) => cmd === 'rustcord_screen_pick').length,1)
  f.track.stop()
  f.verify()
})

test('cancel, lost buffer, invalid image and rejected writer all clean up', async () => {
  for (const reason of ['cancel', 'timeout', 'bad-size', 'failed-write', 'pagehide']) {
    const f = fixture({ cancellation:reason === 'cancel', autoBuffer:reason !== 'timeout' })
    if (reason === 'failed-write') f.writer.write = async () => { throw Error('private') }
    const check = assert.rejects(f.launch(), error =>
      error.name === (reason === 'cancel' ? 'NotAllowedError' : 'NotReadableError') &&
      !error.message.includes('private'))
    await flush()
    if (reason === 'timeout') f.tick(10000)
    if (reason === 'bad-size') f.frame([9, 4])
    if (reason === 'failed-write') f.frame([8, 4])
    if (reason === 'pagehide') f.hide()
    await check
    f.verify(!['cancel', 'timeout'].includes(reason))
  }
})

test('ended, writer.closed, pagehide and native failure stop the live session', async () => {
  for (const reason of ['ended', 'writer', 'pagehide', 'failed-frame']) {
    const f = fixture()
    const opening = f.launch()
    await flush()
    f.frame([8, 4])
    await opening
    let ended = 0
    f.track.addEventListener('ended', () => ended++)
    if (reason === 'ended') f.track.dispatchEvent(new Event('ended'))
    if (reason === 'writer') f.closed.resolve()
    if (reason === 'pagehide') f.hide()
    if (reason === 'failed-frame') f.fail()
    await flush()
    f.verify()
    if (reason === 'failed-frame') assert.equal(ended, 1)
  }
})

test('sound needs a real boolean, a supported generator and native consent', async () => {
  for (const reason of ['no-codec', 'video-only', 'not-requested', 'string', 'no-consent']) {
    const f = fixture({ audio: reason !== 'no-codec', denied: reason === 'no-consent' })
    if (reason === 'video-only') {
      f.browser.MediaStreamTrackGenerator = class extends f.browser.MediaStreamTrackGenerator {
        constructor(init) {
          if (init.kind === 'audio') throw Error('unsupported')
          super(init)
        }
      }
    }
    const pick = nativeScreen(f.browser)
    assert.equal(pick.supportsAudio, !['no-codec', 'video-only'].includes(reason))
    assert.ok(f.generators.every(t => t.readyState === 'ended'))
    assert.deepEqual(f.calls, [])
    const sound = reason === 'string' ? 'true' : reason === 'not-requested' ? undefined : true
    const opening = pick({...prefs, sound})
    await flush()
    assert.equal(f.calls[0][1].sound, reason === 'no-consent')
    f.frame([8, 4, 0])
    const stream = await opening
    assert.deepEqual(stream.getAudioTracks(), [])
    f.track.stop()
    assert.ok(!f.calls.some(([cmd]) => cmd === 'rustcord_screen_mute'))
    f.verify()
  }
})

test('variable stereo PCM becomes 10 ms chunks including unchanged video and partial packets', async () => {
  const f = fixture({audio:true})
  const opening = f.launch({sound:true})
  await flush()
  f.packet(800, 1)
  f.frame([0, 0, 800])
  await flush()
  assert.equal(f.audioWrites.length, 0)
  f.packet(3200, 2)
  f.frame([8, 4, 3200])
  const stream = await opening
  assert.equal(stream.getAudioTracks().length, 1)
  assert.equal(f.audioWrites.length, 2)
  const {data, ...meta} = f.audioWrites[0].init
  assert.deepEqual(meta, {
    format:'s16', sampleRate:48000, numberOfChannels:2, numberOfFrames:480, timestamp:12500
  })
  assert.equal(data.length, 1920)
  assert.deepEqual(data, new Uint8Array(1920).fill(2).fill(1, 0, 800))
  assert.deepEqual(f.audioWrites[1].init.data, new Uint8Array(1920).fill(2))
  f.packet(1760, 3)
  f.frame([0, 0, 1760])
  await flush()
  assert.equal(f.writes.length, 1)
  assert.deepEqual(f.audioWrites[2].init.data, new Uint8Array(1920).fill(3).fill(2, 0, 160))
  assert.deepEqual(f.audioWrites.map(s => s.init.timestamp), [12500,22500,32500])
  f.advance(1000)
  f.frame([0, 0, 1920])
  await flush()
  assert.equal(f.audioWrites[3].init.timestamp, 1012500)
  f.track.stop()
  assert.ok(!f.calls.some(([cmd]) => cmd === 'rustcord_screen_mute'))
  f.verify()
})

test('audio stop, rejection and invalid payloads mute once while video continues', async () => {
  for (const reason of ['stop', 'ended', 'writer', 'rejected', -1, 1, 192004]) {
    const f = fixture({audio:true})
    const opening = f.launch({sound:true})
    await flush()
    f.frame([8, 4, 0])
    const stream = await opening
    const [audio] = stream.getAudioTracks()
    if (reason === 'stop') {
      audio.stop()
      assert.equal(f.calls.at(-1)[0], 'rustcord_screen_mute')
      audio.stop()
    }
    if (reason === 'ended') audio.dispatchEvent(new Event('ended'))
    if (reason === 'writer') f.audioClosed.reject(Error('device lost'))
    if (reason === 'rejected') f.audioWriter.write = async () => { throw Error('write failed') }
    await flush()
    f.frame([0, 0, typeof reason === 'number' ? reason : 1920])
    await flush()
    assert.equal(audio.readyState, 'ended')
    assert.deepEqual(stream.getAudioTracks(), [])
    f.frame([8, 4, 1920])
    await flush()
    assert.equal(f.writes.length, 2)
    assert.equal(f.audioWrites.length, 0)
    f.track.stop()
    assert.equal(f.calls.filter(([cmd]) => cmd === 'rustcord_screen_mute').length, 1)
    f.verify()
  }
})

test('video cannot read PCM bytes and an audio failure at startup leaves video usable', async () => {
  for (const overlap of [true, false]) {
    const f = fixture({audio:true})
    const opening = f.launch({sound:true})
    await flush()
    f.frame([overlap ? 9 : 8, 4, -1])
    if (overlap) await assert.rejects(opening, {name:'NotReadableError'})
    else {
      assert.deepEqual((await opening).getAudioTracks(), [])
      f.track.stop()
    }
    f.verify()
  }
})

test('audio backpressure protects the shared buffer and a stalled writer cannot block video', async () => {
  for (const stalled of [false, true]) {
    const f = fixture({audio:true})
    const hold = Promise.withResolvers()
    f.audioWriter.write = sample => { f.audioWrites.push(sample); return hold.promise }
    const opening = f.launch({sound:true})
    await flush()
    f.frame([8, 4, 0])
    const stream = await opening
    const calls = f.calls.length
    f.frame([8, 4, 1920])
    await flush()
    assert.equal(f.calls.length, calls)
    assert.equal(f.audioWrites.length, 1)
    assert.ok(!f.audioWrites[0].closed)
    if (stalled) { f.tick(); f.tick() }
    else hold.resolve()
    await flush()
    assert.equal(f.audioWrites[0].closed, true)
    assert.equal(stream.getAudioTracks().length, stalled ? 0 : 1)
    assert.equal(f.writes.length, 2)
    f.track.stop()
    f.verify()
  }
})

test('global stop while audio writes are pending releases both tracks without a second native request', async () => {
  const f = fixture({audio:true})
  const hold = Promise.withResolvers()
  f.audioWriter.write = sample => { f.audioWrites.push(sample); return hold.promise }
  const opening = f.launch({sound:true})
  await flush()
  f.frame([8, 4, 1920])
  await flush()
  assert.equal(f.audioWrites.length, 1)
  f.hide()
  await assert.rejects(opening, {name:'NotReadableError'})
  hold.resolve()
  await flush()
  assert.deepEqual(f.calls.map(([cmd]) => cmd), [
    'rustcord_screen_pick', 'rustcord_screen_frame', 'rustcord_screen_stop'
  ])
  assert.equal(f.writes.length, 0)
  f.verify()
})

function desktopFixture(desktop = true, visible = true) {
  const choice = {resolution:0, fps:30, sound:true, shared:true, desktop}
  const f = fixture({choice, audio:true})
  const body = {isConnected:true, children:[], append}
  function append(...items) {
    this.children.push(...items)
    for (const item of items) item.parent = this
  }
  f.browser.document = {
    body, querySelector: () => null,
    createElement(tagName) {
      return {
        tagName, style:{}, attributes:{}, children:[], append,
        get isConnected() { return !!this.parent?.isConnected },
        getClientRects() { return visible ? [{}] : [] },
        setAttribute(name, value) { this.attributes[name] = value },
        remove() {
          if (!this.parent) return
          this.parent.children.splice(this.parent.children.indexOf(this), 1)
          this.parent = undefined
        }
      }
    }
  }
  f.browser.getComputedStyle = () => ({visibility:'visible'})
  return {f, roots:body.children}
}

test('a larger first desktop image switches to IPC without losing PCM or the stop control', async () => {
  const {f, roots} = desktopFixture()
  const opening = f.launch({sound:true})
  await flush()
  assert.equal(f.calls[1][1].raw, false)
  const pcmOffset = 12 + 16 * 8 * 4
  const packet = new Uint8Array(pcmOffset + 1920)
  new Int32Array(packet.buffer, 0, 3).set([16, 8, 1920])
  packet.fill(91, 12, pcmOffset)
  packet.fill(17, pcmOffset)
  f.frame(packet.buffer)
  const stream = await opening
  assert.equal(f.writes[0].init.codedWidth, 16)
  assert.equal(f.writes[0].init.codedHeight, 8)
  assert.equal(f.calls.at(-1)[1].raw, true)
  assert.equal(f.audioWrites.length, 1)
  assert.equal(f.audioWrites[0].init.data.byteLength, 1920)
  assert.ok(f.audioWrites[0].init.data.every(v => v === 17))
  assert.equal(stream.getAudioTracks().length, 1)
  assert.equal(roots.length, 1)
  assert.equal(roots[0].children[0].textContent, 'Écran partagé')
  assert.equal(roots[0].children[1].textContent, 'Arrêter')
  f.track.stop()
  assert.equal(roots.length, 0)
  f.verify()
})

test('desktop fallback offers one local stop action only after video starts', async () => {
  const {f, roots} = desktopFixture()
  const opening = f.launch({sound:true})
  await flush()
  assert.equal(roots.length, 0)
  f.frame([0, 0, 0])
  await flush()
  assert.equal(roots.length, 0)
  f.frame([8, 4, 0])
  const stream = await opening
  assert.equal(roots.length, 1)
  const [status, button] = roots[0].children
  assert.equal(status.textContent, 'Écran partagé')
  assert.equal(button.tagName, 'button')
  assert.equal(button.textContent, 'Arrêter')
  assert.equal(button.attributes['aria-label'], 'Arrêter le partage d’écran')
  let ends = 0
  f.track.addEventListener('ended', () => ends++)
  const endShare = button.onclick
  endShare()
  endShare()
  assert.equal(ends, 1)
  assert.equal(button.onclick, null)
  assert.equal(roots.length, 0)
  assert.equal(stream.getAudioTracks().length, 0)
  f.verify()
})

test('desktop indicator follows source loss, page teardown, track stop and removal', async () => {
  for (const reason of ['source', 'pagehide', 'track', 'removed']) {
    const {f, roots} = desktopFixture()
    const opening = f.launch({sound:true})
    await flush()
    f.frame([8, 4, 0])
    await opening
    assert.equal(roots.length, 1)
    if (reason === 'source') f.fail()
    if (reason === 'pagehide') f.hide()
    if (reason === 'track') f.track.stop()
    if (reason === 'removed') {
      roots[0].remove()
      f.frame([8, 4, 0])
    }
    await flush()
    assert.equal(roots.length, 0)
    f.verify()
  }
})

test('an invisible desktop control prevents handoff and releases the session', async () => {
  const {f, roots} = desktopFixture(true, false)
  const opening = f.launch({sound:true})
  await flush()
  f.frame([8, 4, 0])
  await assert.rejects(opening, {name:'NotReadableError', message:'RustCord/indicator'})
  assert.equal(roots.length, 0)
  f.verify()
})

test('window capture and non-boolean desktop flags never add a control', async () => {
  for (const flag of [false, 'true']) {
    const {f, roots} = desktopFixture(flag)
    const opening = f.launch({sound:true})
    await flush()
    f.frame([8, 4, 0])
    await opening
    assert.equal(roots.length, 0)
    f.track.stop()
    f.verify()
  }
})

test('GPU reduction keeps the original size, the PCM boundary and the live rate across both transports', async () => {
  for (const shared of [true,false]) {
    const choice = {resolution:720, fps:60, sound:true, shared}
    const f = fixture({choice, audio:true, autoBuffer:shared})
    const opening = f.launch({sound:true,hint:''})
    await flush()
    const frame = () => {
      if (shared) {
        f.packet(1920,17)
        f.frame([4,2,1920,8,4])
      } else {
        const bytes = new Uint8Array(12+32+1920+8)
        new Int32Array(bytes.buffer,0,3).set([4,2,1920])
        bytes.fill(91,12,44)
        bytes.fill(17,44,44+1920)
        new Uint32Array(bytes.buffer,44+1920,2).set([8,4])
        f.frame(bytes.buffer)
      }
    }
    frame()
    const stream = await opening
    const api = stream.rustcordVideo
    assert.deepEqual(api.get(), {width:8,height:4,resolution:720,fps:60})
    assert.equal(f.writes[0].init.codedWidth,4)
    assert.equal(f.track.contentHint,'motion')
    assert.ok(f.audioWrites[0].init.data.every(x=>x===17))
    const change = api.set(0,30)
    frame()
    await flush()
    const request = f.calls.at(-1)[1]
    assert.equal(request.resolution,0)
    assert.equal(request.fps,30)
    frame()
    await change
    assert.equal(f.writes.at(-1).init.displayWidth,8)
    assert.equal(f.track.contentHint,'detail')
    assert.equal(stream.getAudioTracks().length,1)
    f.track.stop()
    f.verify(shared)
  }
})

test('malformed native source dimensions cannot change track settings', async () => {
  for (const dimensions of [[8,4,0,4,2],[8,4,0,16385,4],[8,4,0,8192,8192]]) {
    const f = fixture()
    const failed = assert.rejects(f.launch(), /RustCord\/dimensions/)
    await flush()
    f.frame(dimensions)
    await failed
    assert.equal(f.writes.length,0)
    f.verify()
  }
})

test('live quality uses source dimensions and waits for the refreshed IPC image to be written', async () => {
  const choice = {resolution:480, fps:30, sound:true, shared:true}
  const f = fixture({choice, audio:true})
  const opening = f.launch({sound:true})
  await flush()
  // A larger first image forces IPC. The same bytes model a static desktop.
  const offset = 12 + 960 * 720 * 4
  const packet = new Uint8Array(offset + 1920)
  new Int32Array(packet.buffer, 0, 3).set([960, 720, 1920])
  packet.fill(91, 12, offset)
  packet.fill(17, offset)
  f.frame(packet.buffer)
  const stream = await opening
  const video = stream.rustcordVideo
  const [picture] = stream.getVideoTracks()
  const [sound] = stream.getAudioTracks()
  const generatorCount = f.generators.length
  assert.deepEqual(video.get(), {width:960, height:720, resolution:480, fps:30})
  assert.equal(f.writes[0].init.displayHeight, 480)

  // One frame is already in flight. Its completion cannot acknowledge set().
  const before = f.calls.length
  let applied = false
  const change = video.set(0, 120).then(() => { applied = true })
  await flush()
  assert.equal(f.calls.length, before)
  f.frame(packet.buffer)
  await flush()
  assert.equal(applied, false)
  assert.equal(f.calls.length, before + 1)
  const [command, request] = f.calls.at(-1)
  assert.equal(command, 'rustcord_screen_frame')
  assert.equal(request.raw, true)
  assert.equal(request.fps, 120)
  assert.equal(request.refresh, true)

  const hold = Promise.withResolvers()
  f.writer.write = frame => { f.writes.push(frame); return hold.promise }
  f.frame(packet.buffer)
  await flush()
  assert.equal(applied, false)
  assert.equal(f.writes.at(-1).init.displayHeight, 720)
  hold.resolve()
  await change
  assert.deepEqual(video.get(), {width:960, height:720, resolution:0, fps:120})
  assert.equal(stream.getVideoTracks()[0], picture)
  assert.equal(stream.getAudioTracks()[0], sound)
  assert.equal(sound.readyState, 'live')
  assert.equal(f.audioWrites.length, 3)
  assert.ok(f.audioWrites.every(chunk => chunk.init.data.every(v => v === 17)))
  assert.equal(f.generators.length, generatorCount)
  assert.ok(f.calls.slice(1).every(([cmd]) => cmd === 'rustcord_screen_frame'))
  picture.stop()
  f.verify()
})

test('live quality rejects invalid or concurrent changes and never upscales a small source', async () => {
  const {f} = desktopFixture()
  const opening = f.launch({sound:true})
  await flush()
  f.frame([8, 4, 0])
  const stream = await opening
  const video = stream.rustcordVideo
  const initial = {width:8, height:4, resolution:0, fps:30}
  assert.deepEqual(video.get(), initial)
  await assert.rejects(async () => video.set(777, 25))
  assert.deepEqual(video.get(), initial)
  const change = video.set(480, 15)
  await assert.rejects(async () => video.set(0, 120))
  f.frame([0, 0, 0])
  await flush()
  const [, request] = f.calls.at(-1)
  assert.equal(request.raw, false)
  assert.equal(request.fps, 15)
  assert.equal(request.refresh, true)
  f.frame([8, 4, 0])
  await change
  assert.equal(video.get().fps, 15)
  assert.equal(f.writes.at(-1).init.displayWidth, 8)
  assert.equal(f.writes.at(-1).init.displayHeight, 4)
  assert.ok(f.calls.slice(1).every(([cmd]) => cmd === 'rustcord_screen_frame'))
  f.track.stop()
  await assert.rejects(async () => video.set(0, 120))
  f.verify()
})

test('stopping a live track rejects a pending quality change without waiting for another frame', async () => {
  const {f} = desktopFixture()
  const opening = f.launch({sound:true})
  await flush()
  f.frame([8, 4, 0])
  const stream = await opening
  const interrupted = assert.rejects(stream.rustcordVideo.set(0, 120))
  f.track.stop()
  await interrupted
  f.verify()
})
