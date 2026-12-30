// Isolated in-memory WebRTC loopback. No portal, screen, microphone, user input or external site.
import { test } from 'node:test'
import { strict as assert } from 'node:assert'
import { createRequire } from 'node:module'
import { readFileSync } from 'node:fs'
import { runInNewContext } from 'node:vm'
import { buildSync } from 'esbuild'
import { fileURLToPath } from 'node:url'

const require = createRequire(import.meta.url)
const injection = path => fileURLToPath(new URL('../src-tauri/injection/' + path, import.meta.url))
const script = readFileSync(injection('rustcord/menus.js'), 'utf8')
function part(from, to) {
  const i = script.indexOf(from), j = script.indexOf(to, i + from.length)
  assert.ok(i >= 0 && j > i)
  return script.slice(i, j)
}
const commands = [
  part('const resolutions =', 'function qualityControls'),
  'const common = () => window.Vencord.Webpack.Common;',
  'let lastQuality; function monitorStart() {}',
  'function captureNotice() {}',
  part('function initialPreferences', 'function sourcePanel'),
  'window.liveTest = {startCapture, currentShare, setVideo, available};'
].join('\n')
const native = buildSync({
  entryPoints:[injection('shared/native_screen.ts')], bundle:true, write:false, format:'iife', globalName:'nativeTest'
}).outputFiles[0].text

for (const privatePackets of [false, true]) test('live resolution and rate changes, private packets = ' + privatePackets, {
  skip: !process.env.TEST_CHROMIUM && 'Set TEST_CHROMIUM to a headless Chromium binary'
}, async () => {
  const {chromium} = require(process.env.PLAYWRIGHT_CORE || 'playwright-core')
  const browser = await chromium.launch({executablePath:process.env.TEST_CHROMIUM, headless:true, args:['--disable-background-networking']})
  try {
    const page = await browser.newPage({permissions:[]})
    await page.route('**/*', route => route.request().url() === 'https://rustcord.test/'
      ? route.fulfill({contentType:'text/html',body:'<!doctype html><title>Loopback</title>'}) : route.abort())
    await page.goto('https://rustcord.test/')
    await page.addScriptTag({content:native})
    await page.addScriptTag({content:commands})
    const result = await page.evaluate(async privatePackets => {
      const sleep = ms => new Promise(resolve => setTimeout(resolve, ms))
      const [tx, rx] = [new RTCPeerConnection({iceServers:[]}), new RTCPeerConnection({iceServers:[]})]
      const streamPackets = [], measures = [], qualityChanges = []
      const width = 1280, height = 720
      const packet = new Uint8Array(12 + width * height * 4)
      new Int32Array(packet.buffer,0,3).set([width, height, 0])
      let counter = 0, rate = 30, picks = 0, stops = 0, conn
      window.__TAURI__ = {core:{async invoke(command, opts) {
        if (command === 'rustcord_screen_pick') {
          picks++
          return {resolution:480, fps:rate, sound:false, shared:false}
        }
        if (command === 'rustcord_screen_stop') { stops++; return }
        if (command !== 'rustcord_screen_frame') throw Error('unexpected command')
        rate = opts.fps ?? rate
        await sleep(1000/rate)
        packet.fill((counter++ * 13) & 255, 12, 12 + width * 100 * 4)
        // Simulate both a legacy source that reuses its data, and the native
        // host which returns a new private packet with each IPC response.
        return privatePackets ? packet.buffer.slice(0) : packet.buffer
      }}}
      const common = {
        UserStore:{getCurrentUser:()=>({id:'local'})},
        MediaEngineStore:{getMediaEngine:()=>({eachConnection:fn=>fn(conn)})},
        FluxDispatcher:{dispatch:evt=>streamPackets.push([evt.resolution,evt.frameRate])}
      }
      window.Vencord = {Webpack:{Common:common}, Plugins:{
        isPluginEnabled:()=>true, plugins:{WebScreenShare:{
          async applyGoLiveQuality(engine, source) {
            const {resolution, frameRate} = source.quality
            qualityChanges.push([resolution, frameRate])
            await track.applyConstraints({frameRate:{max:frameRate}})
          }
        }}
      }}
      const api = window.liveTest
      const stream = await api.startCapture(null, {}, {video:true, audio:false},
        {fps:30, resolution:480, hint:'detail'}, nativeTest.nativeScreen(window, privatePackets))
      const track = stream.getVideoTracks()[0]
      conn = {context:'stream',userId:'local',streamUserId:'local',input:{getVideoStream:()=>stream},pc:tx}
      const sender = tx.addTrack(track, stream)
      tx.onicecandidate = e => { if (e.candidate) rx.addIceCandidate(e.candidate) }
      rx.onicecandidate = e => { if (e.candidate) tx.addIceCandidate(e.candidate) }
      await tx.setLocalDescription(await tx.createOffer())
      await rx.setRemoteDescription(tx.localDescription)
      await rx.setLocalDescription(await rx.createAnswer())
      await tx.setRemoteDescription(rx.localDescription)
      const current = api.currentShare()
      const sizes = api.available(track).sizes
      async function sample(target, fps) {
        let stat
        await sleep(1450)
        for(let i=0;i<42;i++) {
          await sleep(150)
          stat = [...(await sender.getStats()).values()].find(s=>s.type === 'outbound-rtp' && s.kind === 'video')
          if (stat?.frameHeight === target && stat.framesPerSecond > 0 &&
              stat.framesPerSecond <= fps + 3 && stat.framesPerSecond >= fps * 0.8) break
        }
        const settings = track.getSettings()
        measures.push({height:stat?.frameHeight, fps:stat?.framesPerSecond,
          reason:stat?.qualityLimitationReason, generated:settings.height, same:sender.track === track && track.readyState === 'live'})
      }
      await sample(480,30)
      await api.setVideo(current, 0,15)
      await sample(720,15)
      await api.setVideo(current, 480,30)
      await sample(480,30)
      await api.setVideo(current, 720,30)
      await sample(720,30)
      const report = {measures, streamPackets, qualityChanges, sizes, picks, stops}
      track.stop()
      tx.close()
      rx.close()
      return report
    }, privatePackets)
    console.log(JSON.stringify(result))
    assert.deepEqual(result.sizes,[480,720,0])
    assert.equal(result.picks,1)
    assert.equal(result.stops,0)
    assert.deepEqual(result.streamPackets,[[480,30],[0,15],[480,30],[720,30]])
    assert.deepEqual(result.qualityChanges, result.streamPackets.slice(1))
    assert.ok(result.measures.every(s=>s.same && s.generated === s.height))
    assert.deepEqual(result.measures.map(s=>s.height), [480,720,480,720])
    assert.ok(result.measures[1].fps <= 18)
    assert.ok(result.measures[2].fps > result.measures[1].fps)
  } finally { await browser.close() }
})
test('native controls stay local if the extension sees an unrelated track or the source changes', async () => {
  const calls = []
  const camera = {id:'camera', readyState:'live', kind:'video',
    applyConstraints:()=>calls.push('camera'), stop:()=>calls.push('stop')}
  const conn = {context:'stream',userId:'local',streamUserId:'local',
    input:{getVideoStream:()=>({getVideoTracks:()=>[camera]})}}
  const common = {
    UserStore:{getCurrentUser:()=>({id:'local'})},
    MediaEngineStore:{getMediaEngine:()=>({eachConnection:fn=>fn(conn)})},
    FluxDispatcher:{dispatch:()=>calls.push('dispatch')}
  }
  const window = {Vencord:{Webpack:{Common:common},Plugins:{isPluginEnabled:()=>true,
    plugins:{WebScreenShare:{applyGoLiveQuality:()=>calls.push('plugin')}}}}}
  runInNewContext(commands, {window, setTimeout, DOMException})
  const api = window.liveTest
  async function share(id) {
    const track = {kind:'video', id, readyState:'live',getCapabilities:()=>({height:{max:480},frameRate:{max:15}})}
    const video = {get:()=>({width:3840,height:2160,fps:15,resolution:480}),
      set:async(height,fps)=>calls.push([id,height,fps])}
    const stream = {rustcordVideo:video, getVideoTracks:()=>[track], getAudioTracks:()=>[]}
    await api.startCapture(null, {}, {video:true, audio:false},
      {fps:15, resolution:480, hint:''}, async()=>stream)
    calls.length = 0
    return api.currentShare()
  }
  const original = await share('first')
  assert.deepEqual([...api.available(original.track).sizes], [480,720,1080,1440,2160,0])
  assert.deepEqual([...api.available(original.track).rates], [15,30,60,120])
  await api.setVideo(original, 2160, 60)
  assert.deepEqual(calls, [['first',2160,60]])
  const replacement = await share('second')
  original.video.onStop()
  await assert.rejects(api.setVideo(original, 720, 15))
  await assert.rejects(api.setVideo(replacement, 1440, 99))
  assert.deepEqual(calls, [])
  await api.setVideo(replacement, 0, 30)
  assert.deepEqual(calls, [['second',0,30]])
})
