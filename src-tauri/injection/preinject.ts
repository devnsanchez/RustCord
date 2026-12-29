import { badPostMessagePatch, proxyFetch, proxyXHR, proxyAddEventListener, proxyOpen, proxyNotification } from './shared/recreate'
import { extraCssChangeWatch, safemodeTimer } from './shared/ui'
import { cssSanitize, fetchImage, isJson, waitForApp, waitForElm, saferEval, timeout } from './shared/util'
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

  const platform = await window.__TAURI__.core.invoke('get_platform')
  document.documentElement.setAttribute('data-dorion-platform', platform)

  if (platform === 'windows') {
    const pick = nativeScreen()
    if (pick && await window.__TAURI__.core.invoke('rustcord_screen_supported').catch(() => false))
      Object.defineProperty(window.Dorion, 'nativeScreen', { value: pick })
  }

  if (platform === 'linux') {
    focusGuard()
    sdpCodecRewrite()
  }

  const { invoke } = window.__TAURI__.core
  // Read once per navigation, including changes made since the last reload.
  // The host merges defaults and serializes the validated config.
  window.__DORION_CONFIG__ = JSON.parse(await invoke('read_config_file'))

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

  init(platform)
})()

async function init(platform: string) {
  const { event, app } = window.__TAURI__
  const { invoke } = window.__TAURI__.core

  window.Dorion.shouldShowUnreadBadge = window.__DORION_CONFIG__.unread_badge

  // Les menus du client sont toujours inclus, même sur un profil vierge.
  await import('./rustcord/dist/menus.js')
  await invoke('load_plugins')

  const version = await app.getVersion()

  await displayLoadingTop()

  // Start the safemode timer
  safemodeTimer(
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

  // Both functions insert their style placeholder before the first await.
  // Read local themes while mod CSS is in flight, then apply in cascade order.
  const [mods, themes] = await Promise.all([
    handleClientModThemeInjection(), handleThemeInjection(platform)
  ])
  const themeJs = mods + themes

  updateOverlay({
    midtitle: 'Chargement de Discord…'
  })

  const injectionJs = await invoke('get_injection_js', {
    themeJs,
  })

  saferEval(injectionJs)

  updateOverlay({
    midtitle: 'Prêt'
  })

  // Remove loading container
  const loadingContainer = document.getElementById('loadingContainer')
  if (loadingContainer) {
    loadingContainer.style.opacity = '0'
    setTimeout(() => loadingContainer.remove(), 200)
  }
}

function updateOverlay(toUpdate: { midtitle?: string, subtitle?: string }) {
  const overlay = document.getElementById('loadingContainer')
  if (!overlay) return
  for (const [key, value] of Object.entries(toUpdate)) {
    const target = overlay.querySelector('#' + key)
    if (target) target.textContent = value
  }
}

function styleString(contents: string, className: string) {
  // This will use the DOM in a funky way to validate the css, then we make sure to fix up quotes
  const cleanContents = cssSanitize(contents)?.replaceAll('\\"', '\'')

  return `;(() => {
    const ts = document.querySelector('#${className}')
    ts.textContent = ${JSON.stringify(cleanContents ?? '')}

    console.log('[Theme Loader] Appending Styles to ${className}')
  })()`
}

async function handleThemeInjection(platform: string) {
  const { invoke } = window.__TAURI__.core

  // This needs to exist for hot-switching to work
  const ts = document.createElement('style')
  ts.id = 'dorion-theme'
  document.body.appendChild(ts)

  if (!window.__DORION_CONFIG__?.themes?.some((name: string) => name && name !== 'none')) return ''

  updateOverlay({
    midtitle: 'Chargement du thème…'
  })

  // Windows can reorder imports before returning the CSS. No need to send
  // the entire stylesheet back to the client for a second pass.
  const windows = platform === 'windows'
  const themeContents = await invoke('get_themes', { localize: windows }).catch(e => console.error(e)) || ''
  if (windows) return styleString(themeContents, 'dorion-theme')

  updateOverlay({
    midtitle: 'Préparation du thème…'
  })

  // Create a "name" for the "theme" (or combo) based on the retrieved enabled theme list
  const themeNames = await invoke('get_enabled_themes').catch(e => console.error(e)) || []
  // Gotta adhere to filename length restrictions
  const themeName = themeNames.join('').substring(0, 254)

  // Other platforms still use the name as a cache key.
  const localized = await invoke('localize_imports', {
    css: themeContents,
    name: themeName
  })

  return styleString(localized, 'dorion-theme')
}

async function handleClientModThemeInjection() {
  const { invoke } = window.__TAURI__.core

  const ts = document.createElement('style')
  ts.id = 'dorion-client-mods-themes'
  document.body.appendChild(ts)

  updateOverlay({
    midtitle: 'Chargement des styles…'
  })

  // Get the initial theme
  const themeContents = await invoke('load_mods_css')

  return styleString(themeContents, 'dorion-client-mods-themes')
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
