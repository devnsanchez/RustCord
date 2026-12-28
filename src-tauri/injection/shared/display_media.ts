type DisplayAudioConstraints = MediaTrackConstraints & {
  restrictOwnAudio?: ConstrainBoolean
}

type DisplayAudioOptions = Omit<DisplayMediaStreamOptions, 'audio'> & {
  audio?: boolean | DisplayAudioConstraints
  systemAudio?: 'include' | 'exclude'
  windowAudio?: 'window' | 'system' | 'exclude'
}

// getDisplayMedia rejects min/exact and zero maxima *before* opening the
// picker. Only repair video quality, preserving user choices and lower caps.
function displayVideo(video: DisplayMediaStreamOptions['video']) {
  if (!video || typeof video !== 'object') return video
  const fallback = { width: 1280, height: 720, frameRate: 30 }
  let next = video
  for (const key of ['width', 'height', 'frameRate'] as const) {
    const constraint = video[key]
    if (!constraint || typeof constraint !== 'object') continue
    const { min, exact, ...range } = constraint
    const badMax = range.max !== undefined && (!Number.isFinite(range.max) || range.max <= 0)
    if (!badMax && min === undefined && exact === undefined) continue

    if (badMax) range.max = fallback[key]
    if (exact !== undefined && Number.isFinite(exact) && exact > 0) {
      range.ideal = range.max = Math.min(exact, range.max ?? exact)
    } else if (min !== undefined && Number.isFinite(min) && min > 0 && range.ideal === undefined) {
      range.ideal = Math.min(min, range.max ?? min)
    }
    if (next === video) next = { ...video }
    next[key] = range
  }
  return next
}

/** Prepare Windows display capture before client mods retain the native method. */
export function configureDisplayMedia(browser: Pick<Navigator, 'platform' | 'mediaDevices'> = navigator) {
  if (!browser.platform.startsWith('Win')) return

  const devices = browser.mediaDevices
  if (!devices?.getDisplayMedia) return

  const supported = devices.getSupportedConstraints?.() as MediaTrackSupportedConstraints & {
    restrictOwnAudio?: boolean
  }

  devices.getDisplayMedia = new Proxy(devices.getDisplayMedia, {
    apply(target, receiver, args: unknown[]) {
      const options = args[0] as DisplayAudioOptions | undefined
      if (!options || typeof options !== 'object') return Reflect.apply(target, receiver, args)

      const { audio, video } = options
      const nextVideo = displayVideo(video)
      const prepareAudio = supported?.restrictOwnAudio === true &&
        (audio === true || (typeof audio === 'object' && audio !== null))
      if (!prepareAudio && nextVideo === video) {
        return Reflect.apply(target, receiver, args)
      }

      const nextArgs = [...args]
      const next = { ...options }
      if (nextVideo !== video) next.video = nextVideo
      if (prepareAudio) {
        next.systemAudio ??= 'include'
        // Vencord's mute control excludes system audio without setting audio:false.
        next.windowAudio ??= options.systemAudio === 'exclude' ? 'exclude' : 'window'
        next.audio = {
          ...(typeof audio === 'object' ? audio : {}),
          restrictOwnAudio: true
        }
      }
      nextArgs[0] = next
      return Reflect.apply(target, receiver, nextArgs)
    }
  })
}
