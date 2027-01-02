import { waitForElmEx } from './wait_elm'

export function cssSanitize(css: string) {
  const style = document.createElement('style')
  style.innerHTML = css

  document.body.appendChild(style)

  try {
    if (!style.sheet) return
    return Array.from(style.sheet.cssRules, rule => rule.cssText || '').join('\n')
  } finally {
    style.remove()
  }
}

export async function timeout(ms: number) {
  return new Promise(r => setTimeout(r, ms))
}

export function isJson(s: string) {
  try {
    JSON.parse(s)
  } catch (_e) {
    return false
  }
  return true
}

export function waitForDom() {
  return new Promise<void>((resolve) => {
    if (document.body) return resolve()
    document.addEventListener('DOMContentLoaded', () => {
      resolve()
    }, { once: true })
  })
}

/**
 * Ensure appMount exists
 * Sorta yoinked from https://github.com/uwu/shelter/blob/main/packages/shelter/src/index.ts
 */
export async function waitForApp() {
  return await waitForElmEx(['>div#app-mount', '>*'])
}

export async function waitForElm(selector: string, max: number | undefined = undefined) {
  return await waitForElmEx(selector, {timeout: max})
}

// Plugins keep the data-URL helper without a second network stack in Rust.
export async function fetchImage(url: string): Promise<string | null> {
  const limit = 8 * 1024 * 1024
  try {
    const address = new URL(url, window.location.href)
    if (address.protocol !== 'https:' || address.username || address.password) return null
    const response = await window.fetch(address, { credentials: 'omit', redirect: 'error' })
    const type = response.headers.get('content-type')?.split(';')[0].trim().toLowerCase()
    if (!response.ok || !response.body || !type || !/^image\/(png|jpeg|webp|gif|avif)$/.test(type)
      || Number(response.headers.get('content-length')) > limit) {
      await response.body?.cancel()
      return null
    }
    const reader = response.body.getReader()
    const chunks: BlobPart[] = []
    let size = 0
    for (;;) {
      const { done, value } = await reader.read()
      if (done) break
      size += value.byteLength
      if (size > limit) {
        await reader.cancel()
        return null
      }
      chunks.push(new Uint8Array(value))
    }
    if (!size) return null
    return await new Promise(resolve => {
      const file = new FileReader()
      file.onloadend = () => resolve(typeof file.result === 'string' ? file.result : null)
      file.readAsDataURL(new Blob(chunks, { type }))
    })
  } catch {
    return null
  }
}

export async function saferEval(code: string) {
  return eval?.(`"use strict";${code}`)
}
