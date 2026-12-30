import { isJson } from './util'

// Stateless expressions shared across requests. Avoid allocating match arrays
// and scanning full message URLs to classify the Discord host.
const discordHost = /https?:\/\/(?:[a-z]+\.)?(?:discord\.com|discordapp\.com)/
const scienceEndpoint = /\/api\/v.*\/(science|track)/

export async function proxyFetch() {
  window.nativeFetch = window.fetch

  const extensionInjected = await window.__TAURI__.core.invoke('extension_injected')

  console.log('[Proxy Fetch] Extension injected: ', extensionInjected)

  window.fetch = async (url, options) => {
    // Request.toString() only gives "[object Request]". Keep the original
    // stream, headers, signal and credentials in the WebView's fetch path.
    const request = typeof Request !== 'undefined' && url instanceof Request
    const address = request ? url.url : url.toString()

    // If it matches, just let it go through native OR its a relative URL
    if (request || extensionInjected || address.startsWith('/') || address.startsWith('ipc://') || discordHost.test(address)) {
      // Block science though!
      if (scienceEndpoint.test(address)) {
        return
      }

      return window.nativeFetch(url, options)
    }

    const { http } = window.__TAURI__
    // Only the bridge needs the converted values. Callers may freeze or reuse options.
    const init = { responseType: 3, ...options }
    if (options?.body) {
      const bodyContent = isJson(String(options.body)) ? http.Body.json(options.body) : typeof options.body === 'string' ? http.Body.text(options.body) : http.Body.bytes(options.body)
      init.body = bodyContent
    }

    if (options?.headers) {
      // Check if header object, if so convert back to Record<String, any>
      if (options.headers instanceof Headers) {
        const headers = {}

        // @ts-expect-error Headers is iterable
        for (const [key, value] of options.headers.entries()) {
          // @ts-expect-error Headers is iterable
          headers[key] = value
        }

        init.headers = headers
      }
    }

    const response = await http.fetch(url, init).catch((e: Error) => console.error('[Proxy Fetch] Failed to fetch: ', e))

    return response
  }
}

export function proxyXHR() {
  const open = XMLHttpRequest.prototype.open

  XMLHttpRequest.prototype.open = function(...args: unknown[]) {
    const [_method, url] = args
    const address = String(url)
    if (scienceEndpoint.test(address)) {
      return
    }

    // @ts-expect-error this is fine
    open.apply(this, args)
  }
}

export function proxyAddEventListener() {
  const add = window.addEventListener
  const remove = window.removeEventListener
  // Match DOM listener identity across add/remove (including duplicate adds,
  // capture, once and AbortSignal). Detached handlers must remain collectible.
  const handlers = new WeakMap<EventListenerOrEventListenerObject, EventListener>()

  function wrapped(listener: EventListenerOrEventListenerObject): EventListener {
    const previous = handlers.get(listener)
    if (previous) return previous
    const handler: EventListener = function(this: Window, ...listenerArgs: Parameters<EventListener>) {
      // @ts-expect-error this is fine
      const isTrustedOverwrite = listenerArgs[0]?.isTrustedOverwrite

      if (isTrustedOverwrite !== undefined) {
        const event = listenerArgs[0]
        listenerArgs[0] = new Proxy(event, {
          get(target, prop, receiver) {
            if (prop === 'isTrusted') return isTrustedOverwrite
            return Reflect.get(target, prop, receiver)
          }
        })
      }

      return typeof listener === 'function' ? listener.apply(this, listenerArgs) : listener.handleEvent(...listenerArgs)
    }
    handlers.set(listener, handler)
    return handler
  }

  window.addEventListener = function(this: Window, ...args: Parameters<typeof window.addEventListener>) {
    if (args[0] === 'beforeunload' && args[1]) args[1] = wrapped(args[1])
    return add.apply(this ?? window, args)
  }
  window.removeEventListener = function(this: Window, ...args: Parameters<typeof window.removeEventListener>) {
    if (args[0] === 'beforeunload' && args[1]) args[1] = handlers.get(args[1]) ?? args[1]
    return remove.apply(this ?? window, args)
  }
}

const INTERNAL_DOMAINS = [
  'discord.com',
  'discordapp.com',
  'cdn.discordapp.com'
]

const LOCAL_PROTOCOLS = ['about:', 'blob:', 'data:', 'javascript:']

function externalAddress(url: string) {
  try {
    const parsed = new URL(url, window.location.href)

    if (LOCAL_PROTOCOLS.includes(parsed.protocol)) return

    if (parsed.protocol === 'http:' || parsed.protocol === 'https:') {
      if (INTERNAL_DOMAINS.some(domain => parsed.hostname === domain || parsed.hostname.endsWith(`.${domain}`))) return
    }

    return parsed.href
  } catch {
    return
  }
}

function closedPopup(url: string): Window {
  const obj = {
    url,
    closed: false,
    name: '',
    title: ''
  }

  const stub = new Proxy(obj, {
    get(target, prop) {
      if (prop === 'closed') return target.closed
      if (prop === 'close' || prop === 'blur') {
        return () => {
          target.closed = true
        }
      }
      if (prop in target) return Reflect.get(target, prop)

      return () => stub
    },
    set<T>(target: T, prop: keyof T, value: T[keyof T]) {
      target[prop] = value
      return true
    }
  })

  return stub as unknown as Window
}

export function proxyOpen() {
  // Make window.open become window.__TAURI__.shell.open
  window.nativeOpen = window.open
  window.open = (url: string | undefined | URL, target?: string, features?: string) => {
    if (!url) {
      return window.nativeOpen(url, target, features)
    }

    const urlStr = url.toString()

    // If this needs to open externally, do so
    const external = (target === '_blank' || !target) && externalAddress(urlStr)
    if (external) {
      window.__TAURI__.shell.open(external).catch(() => console.error('[Proxy Open] Failed to open externally'))
      return closedPopup(urlStr)
    }

    // Otherwise, use the native open
    return window.nativeOpen(urlStr, target, features)
  }
}

export function badPostMessagePatch() {
  // this should support all OS
  // @ts-expect-error shut up
  window.__TAURI_POST_MESSAGE__ = () => {
    return null
  }
}

export function proxyNotification() {
  let permVal = 'granted'

  // @ts-expect-error shut up
  window.nativeNotification = window.Notification

  // @ts-expect-error shut up
  window.Notification = function(..._args) {
    // Stub this
  }

  window.Notification.requestPermission = async () => 'granted'
  // For checking if we have stubbed
  Object.defineProperty(window.Notification, '__IS_STUBBED__', {
    enumerable: true,
    value: true
  })

  Object.defineProperty(window.Notification, 'permission', {
    enumerable: true,
    get: () => permVal,
    set: (v) => {
      permVal = v
    }
  })
}
