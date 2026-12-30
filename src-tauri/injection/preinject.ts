import { badPostMessagePatch, proxyFetch, proxyXHR, proxyAddEventListener, proxyOpen, proxyNotification } from './shared/recreate'
import { extraCssChangeWatch, safemodeTimer } from './shared/ui'
import { cssSanitize, fetchImage, isJson, waitForApp, waitForElm, timeout } from './shared/util'
import { waitForElmEx } from './shared/wait_elm'
import { configureDisplayMedia } from './shared/display_media'
import { nativeScreen } from './shared/native_screen'
import { focusGuard } from './shared/focus_guard'
import { sdpCodecRewrite } from './shared/sdp_codec'

// Let's expose some stuff for use in plugins and such
window.Dorion = {
  util: {
    cssSanitize,
    isJson,
    fetchImage,
    waitForApp,
    waitForElm,
    waitForElmEx,
  },
  shouldShowUnreadBadge: false
};

(async () => {
  // if we are in an iframe we don't really need to load anything, else we bork whatever is inside
  if (window.self !== window.top) {
    // fixes activities
    console.log('Patching postMessage...')
    badPostMessagePatch()

    console.log('Stopping here, we are in an iframe!')
    return
  }

  configureDisplayMedia()
  proxyXHR()
  proxyAddEventListener()
  proxyNotification()

  while (!window.__TAURI__) {
    console.log('Waiting for definition...')
    await timeout(50)
  }

  window.__TAURI__.event.emit('js_context_loaded', null)

  proxyFetch()

  console.log('__TAURI__ defined!')

  extraCssChangeWatch()
  proxyOpen()

  const { invoke } = window.__TAURI__.core
  const startup = await invoke('rustcord_startup').catch(() => undefined)
  const platform = startup?.platform ?? await invoke('get_platform')
  document.documentElement.setAttribute('data-dorion-platform', platform)

  if (platform === 'windows') {
    if (startup?.native_screen ?? await invoke('rustcord_screen_supported').catch(() => false)) {
      const pick = nativeScreen(window, startup?.private_packets === true)
      if (pick) Object.defineProperty(window.Dorion, 'nativeScreen', { value: pick })
    }
  }

  if (platform === 'linux') {
    focusGuard()
    sdpCodecRewrite()
  }

  // Read once per navigation, including changes made since the last reload.
  // The host merges defaults and serializes the validated config.
  window.__DORION_CONFIG__ = startup?.config ?? JSON.parse(await invoke('read_config_file'))

  // Keep the user's selected themes in charge of the Discord shell.
  document.documentElement.toggleAttribute('data-rustcord-custom',
    window.__DORION_CONFIG__.themes?.some((name: string) => name && name !== 'none') ?? false)

  const debug = !window.__DORION_CONFIG__.client_plugins
  const INJECTED_PLUGIN_OPTIONS = {
    isVisible: debug,
    allowedActions: { toggle: debug },
    loaderName: 'RustCord'
  }

  window.SHELTER_INJECTOR_PLUGINS = {
    'Antitrack': ['https://yellowsink.github.io/shelter-plugins/antitrack/', {
      ...INJECTED_PLUGIN_OPTIONS,
      allowedActions: {
        toggle: true,
      }
    }],
    'Dorion Titlebar': ['https://spikehd.dev/shelter-plugins/dorion-titlebar/', INJECTED_PLUGIN_OPTIONS],
    'Dorion Settings': ['https://spikehd.dev/shelter-plugins/dorion-settings/', INJECTED_PLUGIN_OPTIONS],
    'Always Trust': ['https://spikehd.dev/shelter-plugins/always-trust/', INJECTED_PLUGIN_OPTIONS],
    'Dorion Notifications': ['https://spikehd.dev/shelter-plugins/dorion-notifications/', INJECTED_PLUGIN_OPTIONS],
    'Dorion Streamer Mode': ['https://spikehd.dev/shelter-plugins/dorion-streamer-mode/', INJECTED_PLUGIN_OPTIONS],
    'Dorion PTT': ['https://spikehd.dev/shelter-plugins/dorion-ptt/', INJECTED_PLUGIN_OPTIONS],
    'Dorion Tray': ['https://spikehd.dev/shelter-plugins/dorion-tray/', INJECTED_PLUGIN_OPTIONS],
    'Dorion Fullscreen': ['https://spikehd.dev/shelter-plugins/dorion-fullscreen/', INJECTED_PLUGIN_OPTIONS],
    'Dorion Custom Keybinds': ['https://spikehd.dev/shelter-plugins/dorion-custom-keybinds/', INJECTED_PLUGIN_OPTIONS],
    'Dorion Helpers': ['https://spikehd.dev/shelter-plugins/dorion-helpers/', INJECTED_PLUGIN_OPTIONS],
    'Web Keybinds': ['https://spikehd.dev/shelter-plugins/web-keybinds/', {
      ...INJECTED_PLUGIN_OPTIONS,
      allowedActions: {
        toggle: true,
      }
    }],
  }

  init(platform, startup?.version)
})()

async function init(platform: string, hostVersion?: string) {
  const { event, app } = window.__TAURI__
  const { invoke } = window.__TAURI__.core

  window.Dorion.shouldShowUnreadBadge = window.__DORION_CONFIG__.unread_badge

  // Les menus du client sont toujours inclus, même sur un profil vierge.
  await import('./rustcord/dist/menus.js')
  await invoke('load_plugins')

  const version = hostVersion ?? await app.getVersion()

  await displayLoadingTop()

  // Start the safemode timer
  const stopWatching = safemodeTimer(
    document.querySelector('#loadingContainer #safemode') as HTMLDivElement
  )

  updateOverlay({
    subtitle: `Version ${version} · D’après le client de SpikeHD`,
    midtitle: 'Préparation des extensions…'
  })

  // Discord Web depends on the `beforeunload` event being dispatched by the browser when
  // a tab is closed. However, this event is not triggered by the Webview so we need to
  // dispatch the `beforeunload` event ourselves.
  const dispatchBeforeUnload = () => {
    const event = new Event('beforeunload') as Event & { isTrustedOverwrite: boolean }
    event.isTrustedOverwrite = true
    window.dispatchEvent(event)
  }

  event.listen('beforeunload', dispatchBeforeUnload)
  event.listen(event.TauriEvent.WINDOW_CLOSE_REQUESTED, dispatchBeforeUnload)

  await installStyles(platform)

  updateOverlay({
    midtitle: 'Prêt'
  })

  // Remove loading container
  const loadingContainer = document.getElementById('loadingContainer')
  if (loadingContainer) {
    loadingContainer.style.opacity = '0'
    setTimeout(() => {
      loadingContainer.remove()
      stopWatching()
    }, 200)
  } else stopWatching()
}

function updateOverlay(toUpdate: { midtitle?: string, subtitle?: string }) {
  const overlay = document.getElementById('loadingContainer')
  if (!overlay) return
  for (const [key, value] of Object.entries(toUpdate)) {
    const target = overlay.querySelector('#' + key)
    if (target) target.textContent = value
  }
}

function decodeStyles(packet: ArrayBuffer | number[]): [string, string] {
  const buffer = Array.isArray(packet) ? Uint8Array.from(packet).buffer : packet
  const end = buffer.byteLength - 4
  if (end < 0) throw RangeError('Missing stylesheet boundary')
  const boundary = new DataView(buffer).getUint32(end, true)
  if (boundary > end) throw RangeError('Invalid stylesheet boundary')
  const decoder = new TextDecoder('utf-8', { fatal: true, ignoreBOM: true })
  return [
    decoder.decode(new Uint8Array(buffer, boundary, end - boundary)),
    decoder.decode(new Uint8Array(buffer, 0, boundary))
  ]
}

async function loadStyles(platform: string, custom: boolean): Promise<[string, string]> {
  const { invoke } = window.__TAURI__.core
  if (platform === 'windows') {
    try {
      return decodeStyles(await invoke('rustcord_startup_styles'))
    } catch (e) {
      // Older hosts may only support the separate public style commands.
      console.error(e)
    }
  }
  return Promise.all([invoke('load_mods_css'), custom ? loadTheme(platform) : ''])
}

async function loadTheme(platform: string) {
  const { invoke } = window.__TAURI__.core
  const windows = platform === 'windows'
  const themeContents = await invoke('get_themes', { localize: windows }).catch(e => console.error(e)) || ''
  if (windows) return themeContents

  updateOverlay({
    midtitle: 'Préparation du thème…'
  })

  // Create a "name" for the "theme" (or combo) based on the retrieved enabled theme list
  const themeNames = await invoke('get_enabled_themes').catch(e => console.error(e)) || []
  // Gotta adhere to filename length restrictions
  const themeName = themeNames.join('').substring(0, 254)

  // Other platforms still use the name as a cache key.
  return invoke('localize_imports', {
    css: themeContents,
    name: themeName
  })

}

async function installStyles(platform: string) {
  // Keep the two hot-switch targets in cascade order, even without a theme.
  const mods = document.createElement('style')
  const theme = document.createElement('style')
  mods.id = 'dorion-client-mods-themes'
  theme.id = 'dorion-theme'
  document.body.append(mods, theme)

  const custom = window.__DORION_CONFIG__?.themes?.some((name: string) => name && name !== 'none') ?? false
  updateOverlay({
    midtitle: custom ? 'Chargement du thème…' : 'Chargement des styles…'
  })
  const [modCss, themeCss] = await loadStyles(platform, custom)
  const clean = (css: string) => css ? cssSanitize(css)?.replaceAll('\\"', '\'') ?? '' : ''
  const modText = clean(modCss)
  const themeText = custom ? clean(themeCss) : ''

  updateOverlay({ midtitle: 'Chargement de Discord…' })
  // esbuild bundles this module locally. CSS never enters JS source or eval.
  await import('./postinject')
  mods.textContent = modText
  if (custom) theme.textContent = themeText
}

/**
 * Display the splashscreen
 */
async function displayLoadingTop() {
  const { invoke } = window.__TAURI__.core
  const html = await invoke('get_index')
  const loadingContainer = document.createElement('div') satisfies HTMLDivElement
  loadingContainer.id = 'loadingContainer'
  loadingContainer.innerHTML = html

  loadingContainer.style.zIndex = '99999'
  loadingContainer.style.position = 'absolute'
  loadingContainer.style.top = '0'
  loadingContainer.style.left = '0'
  loadingContainer.style.width = '100vw'
  loadingContainer.style.height = '100vh'

  document.body.appendChild(loadingContainer)
}
