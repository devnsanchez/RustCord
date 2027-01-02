type Preferences = { fps: number, resolution: number, hint: string, sound?: boolean }
type Generator<T = VideoFrame> = MediaStreamTrack & { writable: WritableStream<T> }
type BufferEvent = { additionalData?: { rustcordScreen?: string, rustcordResize?: boolean }, getBuffer(): ArrayBuffer }
type ScreenWindow = Window & typeof globalThis & {
  MediaStreamTrackGenerator: {
    new (init: {kind: 'video'}): Generator
    new (init: {kind: 'audio'}): Generator<AudioData>
  }
  chrome?: { webview?: {
    addEventListener(name: 'sharedbufferreceived', handler: (event: BufferEvent) => void): void
    removeEventListener(name: 'sharedbufferreceived', handler: (event: BufferEvent) => void): void
    releaseBuffer(buffer: ArrayBuffer): void
  }}
}

/** RustCord panel. No devices are opened until the returned function is called. */
export function nativeScreen(browser: Window = window, privatePackets = false) {
  const host = browser as ScreenWindow
  const bridge = host.chrome?.webview
  const core = host.__TAURI__?.core
  const Generator = host.MediaStreamTrackGenerator
  const canMap = typeof bridge?.addEventListener === 'function' &&
    typeof bridge?.removeEventListener === 'function' && typeof bridge?.releaseBuffer === 'function'
  if (!core?.invoke || !host.crypto?.randomUUID || !Generator || !host.MediaStream || !host.VideoFrame) {
    return undefined
  }

  // Some Chromium builds expose only video generators. This is a disposable
  // empty track, with no device, stream or request for system audio.
  function canGenerateAudio() {
    if (typeof host.AudioData !== 'function') return false
    try {
      const probe = new Generator({ kind: 'audio' })
      try { return probe.kind === 'audio' && typeof probe.writable?.getWriter === 'function' }
      finally { probe.stop() }
    } catch { return false }
  }
  const supportsAudio = canGenerateAudio()
  const sampleRate = 48000, channels = 2, bytesPerFrame = channels * 2
  const audioCapacity = sampleRate * bytesPerFrame
  const packetFrames = 480, packetBytes = packetFrames * bytesPerFrame

  type Opening = { since: number, waiting: boolean }
  let opening: Opening | undefined
  const pending = () => new DOMException('Sélecteur déjà ouvert.', 'AbortError')
  const pick = async (prefs: Preferences): Promise<MediaStream> => {
    // Reserve synchronously. Two callers must never share consent or tracks.
    // Only Rust can decide whether an unanswered picker can be replaced.
    const now = host.performance.now()
    if (opening && (!opening.waiting || now - opening.since <= 12000)) throw pending()
    const owner = { since: now, waiting: true }
    opening = owner
    try { return await openScreen(prefs, owner) }
    finally { if (opening === owner) opening = undefined }
  }

  async function openScreen({ fps, resolution, hint, sound }: Preferences, owner: Opening): Promise<MediaStream> {
    const id = host.crypto.randomUUID()
    let rate = [15,30,60,120].includes(fps) ? fps : 30
    let stage = 'generator'
    const failure = () => new DOMException('RustCord/' + stage, 'NotReadableError')
    let track: Generator
    let writer: WritableStreamDefaultWriter<VideoFrame>
    try {
      track = new Generator({ kind: 'video' })
      writer = track.writable.getWriter()
    } catch { throw failure() }

    let buffer: ArrayBuffer | undefined, raw = !canMap
    let replacement: ArrayBuffer | undefined, wakeResize: (() => void) | undefined
    let received!: () => void
    const ready = new Promise<void>(resolve => { received = resolve })
    let abort!: (error: DOMException) => void
    const interrupted = new Promise<never>((_, reject) => { abort = reject })
    const stopTrack = track.stop.bind(track)
    let closed = false, started = false, requested = false, timer: number | undefined
    let audioAuthorized = false, audioActive = false
    let audioTrack: Generator<AudioData> | undefined
    let audioWriter: WritableStreamDefaultWriter<AudioData> | undefined
    let stopAudioTrack: (() => void) | undefined
    let audioWatch: number | undefined, unblockAudio: (() => void) | undefined
    let stream: MediaStream | undefined
    let indicator: HTMLDivElement | undefined
    let stopButton: HTMLButtonElement | undefined
    let pcm: Uint8Array<ArrayBuffer> | undefined
    let filled = 0, audioTime = 0, lastPacketAt: number | undefined

    // Keep the original frame size separate from the scaled WebRTC track.
    // A settings change belongs to exactly one capture and one frame request.
    type Change = { resolution:number, fps:number, resolve:()=>void, reject:(e:Error)=>void }
    let pendingChange: Change | undefined
    let sourceWidth = 0, sourceHeight = 0
    const video = {
      get: () => ({width:sourceWidth, height:sourceHeight, resolution, fps:rate}),
      set: (height:number, fps:number) => new Promise<void>((resolve, reject) => {
        if (closed || !started || track.readyState !== 'live') throw Error('Le partage a pris fin.')
        if (pendingChange) throw Error('Un réglage est déjà en cours.')
        if (![0,480,720,1080,1440,2160].includes(height) || ![15,30,60,120].includes(fps))
          throw Error('Qualité non prise en charge.')
        pendingChange = {resolution:height, fps, resolve, reject}
      }),
      onSettings: undefined as (() => void) | undefined,
      onStop: undefined as (() => void) | undefined
    }

    function mute() {
      if (!audioActive) return
      audioActive = false
      if (!closed) {
        try { void core.invoke('rustcord_screen_mute', { id }).catch(() => {}) } catch { /* pagehide */ }
      }
      host.clearTimeout(audioWatch)
      unblockAudio?.()
      if (audioTrack) {
        audioTrack.removeEventListener('ended', mute)
        if (audioTrack.readyState !== 'ended') stopAudioTrack?.()
        stream?.removeTrack?.(audioTrack)
      }
      void audioWriter?.abort().catch(() => {})
      pcm = undefined
      audioTrack = undefined
      audioWriter = undefined
    }

    function enableAudio() {
      try {
        audioTrack = new Generator({ kind: 'audio' })
        stopAudioTrack = audioTrack.stop.bind(audioTrack)
        Object.defineProperty(audioTrack, 'stop', { value: mute, configurable: true, writable: true })
        audioTrack.addEventListener('ended', mute)
        audioWriter = audioTrack.writable.getWriter()
        void audioWriter.closed.then(mute, mute)
        pcm = new Uint8Array(packetBytes)
        // A stalled generator must not starve video. Check once per second
        // instead of scheduling a timeout for every audio or video frame.
        let previous: (() => void) | undefined
        const check = () => {
          if (!audioActive) return
          if (unblockAudio && previous === unblockAudio) return mute()
          previous = unblockAudio
          audioWatch = host.setTimeout(check, 1000)
        }
        check()
      } catch { mute() }
    }

    async function writeAudio(data: ArrayBuffer, bytes: number, now: number, offset = data.byteLength - audioCapacity) {
      if (!audioActive || !audioTrack || !audioWriter || !pcm) return
      if (audioTrack.readyState === 'ended' || !Number.isSafeInteger(bytes) ||
          bytes < 0 || bytes > audioCapacity || bytes % bytesPerFrame !== 0) return mute()
      if (!bytes) return
      try {
        const input = new Uint8Array(data, offset, bytes)
        // Use the video clock for the first packet and after prolonged silence.
        // All contiguous 10 ms packets carry exact sample-based timestamps.
        if (lastPacketAt === undefined || now - lastPacketAt > 150000) audioTime = Math.max(audioTime, now)
        lastPacketAt = now
        for (let offset = 0; audioActive && offset < bytes;) {
          const count = Math.min(packetBytes - filled, bytes - offset)
          pcm.set(input.subarray(offset, offset + count), filled)
          filled += count
          offset += count
          if (filled < packetBytes) break
          const sample = new host.AudioData({
            format: 's16', sampleRate, numberOfChannels: channels, numberOfFrames: packetFrames,
            timestamp: audioTime, data: pcm
          })
          audioTime += 10000
          filled = 0
          try {
            const muted = new Promise<void>(resolve => { unblockAudio = resolve })
            await Promise.race([audioWriter.write(sample), muted])
          } finally {
            unblockAudio = undefined
            sample.close()
          }
        }
      } catch { mute() }
    }

    function release(data?: ArrayBuffer) {
      if (data) {
        try { bridge!.releaseBuffer(data) } catch { /* WebView unloaded */ }
      }
    }

    function onBuffer(event: BufferEvent) {
      if (closed || event.additionalData?.rustcordScreen !== id) return
      try {
        const next = event.getBuffer()
        if (event.additionalData.rustcordResize) {
          if (!raw && buffer && !replacement && next.byteLength > 0 && next.byteLength !== buffer.byteLength) {
            replacement = next
            wakeResize?.()
          } else if (next !== buffer && next !== replacement) release(next)
          return
        }
        if (raw || buffer) {
          if (buffer !== next) release(next)
          return
        }
        buffer = next
        received()
      } catch {
        if (event.additionalData.rustcordResize) wakeResize?.()
        else { raw = true; received() }
      }
    }

    async function resize(length: number) {
      if (!buffer || !Number.isSafeInteger(length) || length <= 0 || length === buffer.byteLength) throw failure()
      // Rust has stopped writing to the previous mapping. Accept only the
      // matching replacement, regardless of event / IPC delivery order.
      saved = undefined
      if (!replacement) {
        let timeout: number | undefined
        await new Promise<void>(resolve => {
          wakeResize = resolve
          timeout = host.setTimeout(resolve, 500)
        })
        host.clearTimeout(timeout)
        wakeResize = undefined
      }
      if (closed) throw failure()
      release(buffer)
      buffer = replacement
      replacement = undefined
      if (buffer?.byteLength !== length) {
        release(buffer)
        buffer = undefined
        raw = true
      }
    }

    // Both Desktop Duplication and borderless WGC need a local stop
    // action visible in RustCord without sending source names to the page.
    function showDesktopIndicator() {
      stage = 'indicator'
      const doc = host.document
      indicator = doc.createElement('div')
      indicator.setAttribute('role', 'group')
      indicator.setAttribute('aria-label', 'Partage d’écran')
      indicator.style.cssText = 'position:fixed;right:16px;bottom:min(88px,25vh);z-index:10000;' +
        'display:flex;align-items:center;gap:12px;padding:5px 5px 5px 12px;max-width:calc(100vw - 32px);' +
        'border-radius:8px;border:1px solid var(--background-modifier-accent,#ffffff14);pointer-events:auto;' +
        'background:var(--background-floating,#111214)!important;color:var(--header-primary,#f2f3f5);' +
        'box-shadow:0 3px 12px #0003;font:600 13px/18px var(--font-primary,"Segoe UI",sans-serif)'
      const status = doc.createElement('button')
      status.type = 'button'
      status.textContent = 'Écran partagé'
      status.title = 'Régler la vidéo (Ctrl + Maj + F8)'
      status.setAttribute('aria-label', 'Écran partagé · Régler la vidéo')
      status.style.cssText = 'background:transparent;color:inherit;font:inherit;border:0;padding:4px 0;cursor:pointer;display:flex;align-items:center;gap:6px'
      const icon = doc.createElement('span')
      icon.setAttribute('aria-hidden', 'true')
      icon.style.cssText = 'width:6px;height:6px;border-right:2px solid currentColor;border-bottom:2px solid currentColor;transform:rotate(45deg);margin:0 2px 3px'
      status.append(icon)
      status.onclick = () => video.onSettings?.()
      stopButton = doc.createElement('button')
      stopButton.type = 'button'
      stopButton.textContent = 'Arrêter'
      stopButton.setAttribute('aria-label', 'Arrêter le partage d’écran')
      stopButton.style.cssText = 'border:0;border-radius:4px;padding:5px 10px;cursor:pointer;font:inherit;' +
        'background:var(--button-danger-background,#da373c)!important;color:white'
      stopButton.onclick = endShare
      indicator.append(status, stopButton)
      doc.body.append(indicator)
      if (!stopButton.isConnected || !stopButton.getClientRects().length ||
        host.getComputedStyle(stopButton).visibility !== 'visible') throw failure()
    }

    function endShare() {
      if (closed) return
      const live = track.readyState !== 'ended'
      stop()
      // MediaStreamTrack.stop() alone does not dispatch ended to Discord.
      if (live) track.dispatchEvent(new host.Event('ended'))
    }

    function stop() {
      if (closed) return
      closed = true
      pendingChange?.reject(Error('Le partage a pris fin.'))
      pendingChange = undefined
      video.onSettings = undefined
      try { video.onStop?.() } catch { /* a closing menu cannot keep capture alive */ }
      video.onStop = undefined
      if (stopButton) stopButton.onclick = null
      indicator?.remove()
      indicator = undefined
      stopButton = undefined
      mute()
      if (!started) abort(failure())
      received() // unblock a pending wait for the buffer after pagehide/timeout
      host.clearTimeout(timer)
      host.removeEventListener('pagehide', stop)
      if (canMap) bridge!.removeEventListener('sharedbufferreceived', onBuffer)
      track.removeEventListener('ended', stop)
      if (track.readyState !== 'ended') stopTrack()
      void writer.abort().catch(() => {})
      // The WebView owns only a read-only mapping. No frame references that
      // mapping after construction (VideoFrame copies without a transfer list).
      wakeResize?.()
      saved = undefined
      release(replacement)
      release(buffer)
      replacement = buffer = undefined
      if (requested) {
        try { void core.invoke('rustcord_screen_stop', { id }).catch(() => {}) } catch { /* pagehide */ }
      }
    }

    let lastTimestamp = -1, firstImage = -1
    let transferable = privatePackets
    let saved: {data:ArrayBuffer, offset:number, width:number, height:number, originalWidth:number, originalHeight:number} | undefined
    const automaticHint = !['motion','detail','text'].includes(hint)
    function setHint(fps: number) {
      try { track.contentHint = automaticHint ? (fps >= 60 ? 'motion' : 'detail') : hint } catch { /* optional */ }
    }
    async function readFrame(): Promise<boolean> {
      // Rust paces requests, writes exactly one image and does not touch the
      // buffer again until the previous frame has been handed to the writer.
      stage = 'transport'
      const change = pendingChange
      const result = await core.invoke('rustcord_screen_frame', {
        id, raw, ...(change ? {fps:change.fps, resolution:change.resolution, refresh:true} : {})
      })
      if (closed || track.readyState === 'ended') throw failure()
      // A document replacement must not leave a desktop share running without its control.
      if (stopButton && !stopButton.isConnected) throw failure()
      if (!raw && Array.isArray(result) && result.length === 4 && result[0] === 0 && result[1] === 0 && result[2] === 0) {
        await resize(result[3])
        return false
      }
      if (!raw && (result instanceof ArrayBuffer || (Array.isArray(result) && result.length >= 12))) {
        raw = true
        saved = undefined
      }
      if (raw && buffer) {
        // The worker has acknowledged binary transport. Drop the obsolete
        // read-only view now, even when the stream stays open for hours.
        release(buffer)
        buffer = undefined
      }
      let data = buffer, offset = 0, width: number, height: number, audioBytes: number
      let originalWidth: number, originalHeight: number
      if (raw) {
        data = result instanceof ArrayBuffer ? result : Array.isArray(result) ? Uint8Array.from(result).buffer : undefined
        if (!data || data.byteLength < 12) throw failure()
        const header = new DataView(data)
        width = header.getUint32(0, true)
        height = header.getUint32(4, true)
        audioBytes = header.getInt32(8, true)
        offset = 12
        const end = offset + width * height * 4 + Math.max(0, audioBytes)
        // Only GPU-reduced frames have an eight-byte trailer. PCM stays
        // directly after the pixels even on an in-flight audio opt-out.
        if (end + 8 === data.byteLength) {
          originalWidth = header.getUint32(end, true)
          originalHeight = header.getUint32(end + 4, true)
        } else if (end === data.byteLength) {
          originalWidth = width
          originalHeight = height
        } else throw failure()
      } else {
        [width, height, audioBytes = 0] = result
        originalWidth = result[3] ?? width
        originalHeight = result[4] ?? height
      }
      if (!data) throw failure()
      const now = Math.round(host.performance.now() * 1000)
      if (audioActive) await writeAudio(data, audioBytes, now, raw ? offset + width * height * 4 : undefined)
      if (closed) throw failure()
      // WGC may provide only a single image of a static desktop. New WebRTC
      // subscribers need one *after* attaching to learn the track dimensions.
      if (firstImage >= 0 && now - firstImage > 1500000) saved = undefined
      if (width === 0 && height === 0) {
        if (!saved || now - lastTimestamp < 80000) return false
        ;({data, offset, width, height, originalWidth, originalHeight} = saved)
      }
      // The audio area remains reserved even after the audio track is muted.
      const videoBytes = data.byteLength - offset - (!raw && audioAuthorized ? audioCapacity : 0)
      stage = 'dimensions'
      if (!Number.isSafeInteger(width) || !Number.isSafeInteger(height) ||
          width < 1 || height < 1 || width * height * 4 > videoBytes ||
          !Number.isSafeInteger(originalWidth) || !Number.isSafeInteger(originalHeight) ||
          originalWidth < width || originalHeight < height || originalWidth > 16384 ||
          originalHeight > 16384 || originalWidth * originalHeight > 8192 * 4320) throw failure()
      const target = change?.resolution ?? resolution
      const scale = target > 0 ? Math.min(1, target / originalHeight) : 1
      lastTimestamp = Math.max(lastTimestamp + 1, now)
      if (firstImage < 0) firstImage = now
      if (now - firstImage <= 1500000) saved = {data, offset, width, height, originalWidth, originalHeight}
      const pixels = audioAuthorized || offset || data.byteLength !== width * height * 4
        ? new Uint8Array(data, offset, width * height * 4) : data
      stage = 'pixels'
      const init: VideoFrameBufferInit = {
        format: 'BGRX', codedWidth: width, codedHeight: height, timestamp: lastTimestamp,
        displayWidth: Math.max(1, Math.round(originalWidth * scale)),
        displayHeight: Math.max(1, Math.round(originalHeight * scale))
      }
      let frame: VideoFrame
      try {
        // After priming, a private IPC packet has a single owner and its
        // audio has already been consumed. Never detach a shared mapping,
        // or an image still needed to prime a later WebRTC subscriber.
        if (raw && !saved && transferable) {
          try {
            const options: VideoFrameBufferInit & { transfer: ArrayBuffer[] } = { ...init, transfer: [data] }
            frame = new host.VideoFrame(pixels, options)
            transferable = data.byteLength === 0
          } catch (error) {
            if (!data.byteLength) throw error
            transferable = false
            frame = new host.VideoFrame(pixels, init)
          }
        } else frame = new host.VideoFrame(pixels, init)
      } catch {
        // Some WebView2 builds refuse mapped backing stores in WebCodecs.
        // Retry with private memory, without asking for another capture.
        if (raw) throw failure()
        frame = new host.VideoFrame(new Uint8Array(data, offset, width * height * 4).slice(), init)
        raw = true
        saved = undefined
      }
      stage = 'writer'
      try { await writer.write(frame) } finally { frame.close() }
      sourceWidth = originalWidth
      sourceHeight = originalHeight
      if (change && change === pendingChange && !closed) {
        resolution = change.resolution
        rate = change.fps
        if (automaticHint) setHint(rate)
        pendingChange = undefined
        change.resolve()
      }
      return true
    }

    async function start() {
      // MediaStreamTrack.stop() does not fire ended. Override this instance
      // only, preserving the platform prototype and all unrelated tracks.
      Object.defineProperty(track, 'stop', { value: stop, configurable: true, writable: true })
      track.addEventListener('ended', stop)
      host.addEventListener('pagehide', stop)
      if (canMap) bridge!.addEventListener('sharedbufferreceived', onBuffer)
      void writer.closed.then(stop, stop)
      const requestSound = sound === true && supportsAudio
      stage = 'picker'
      const light = host.document?.documentElement?.classList.contains('theme-light') ||
        !!host.document?.querySelector('#app-mount.theme-light, #app-mount > .theme-light')
      // Last resort if the IPC reply is lost. The native dialog closes
      // after 120 seconds and the worker stops waiting after 130 seconds.
      timer = host.setTimeout(() => { stage = 'options'; stop() }, 150000)
      requested = true
      const choice = await core.invoke('rustcord_screen_pick', {
        id, fps:rate, resolution, sound:requestSound, shared:canMap, ...(light ? { light:true } : {})
      })
      if (closed) throw failure()
      owner.waiting = false
      host.clearTimeout(timer)
      const configured = choice && typeof choice === 'object'
      audioAuthorized = configured ? choice.sound === true : choice === true
      if (configured) {
        resolution = choice.resolution
        rate = choice.fps
        raw ||= !choice.shared
      }
      setHint(rate)
      timer = host.setTimeout(stop, 10000)
      stage = 'buffer'
      if (!raw && !buffer && configured) {
        // A missing event must not invalidate an already selected source.
        let fallback: number | undefined
        await Promise.race([ready, new Promise<void>(resolve => { fallback = host.setTimeout(resolve, 500) })])
        host.clearTimeout(fallback)
        raw = !buffer
      } else if (!raw) await ready
      if (closed) throw failure()
      if (audioAuthorized) {
        audioActive = true
        if (requestSound) enableAudio()
        else mute()
      }
      while (!closed && !await readFrame()) { /* unchanged */ }
      if (closed) throw failure()
      if (configured && choice.desktop === true) {
        showDesktopIndicator()
        stage = 'generator'
      }
      stream = new host.MediaStream(audioTrack ? [track, audioTrack] : [track])
      Object.defineProperty(stream, 'rustcordQuality', {get:() => ({resolution, fps:rate, sound:audioAuthorized})})
      Object.defineProperty(stream, 'rustcordVideo', {value:video})
      // write() resolves before Chromium publishes width/height. Handing off
      // earlier makes the first frameRate constraint fail on a new track.
      if (typeof track.getSettings === 'function') {
        const deadline = host.performance.now() + 1800
        while (!closed && host.performance.now() < deadline) {
          const settings = track.getSettings()
          if (settings.width && settings.height) break
          await readFrame()
        }
      }
      if (closed || track.readyState === 'ended') throw failure()
      host.clearTimeout(timer)
      return stream
    }

    async function pump() {
      try {
        while (!closed) await readFrame()
      } catch {
        endShare()
      }
    }

    try {
      const stream = await Promise.race([start(), interrupted])
      if (closed) throw failure()
      started = true
      void pump()
      return stream
    } catch (error) {
      const reason = error instanceof Error ? error.message : error
      if (stage === 'picker' && (reason === 'pending' || reason === 'busy')) requested = false
      stop()
      if (reason === 'pending') throw pending()
      if (reason === 'cancelled') {
        throw new DOMException('Partage annulé.', 'NotAllowedError')
      }
      const reasons = ['window','selection','sources','options','unsupported','runtime','size','device','denied',
        'closed','read','timeout','memory','buffer','transport','origin','request','thread']
      if (reason === 'busy' && stage === 'picker') stage = 'busy'
      else if (typeof reason === 'string' && reasons.includes(reason)) stage = reason
      throw failure()
    }
  }
  return Object.assign(pick, { supportsAudio, unified: true })
}
