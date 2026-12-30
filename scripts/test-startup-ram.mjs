// Isolated document with a fake host. No account, input, network or devices.
import { strict as assert } from 'node:assert'
import { readFileSync } from 'node:fs'
import { createRequire } from 'node:module'
import { basename } from 'node:path'
import { test } from 'node:test'
const read = path => readFileSync(new URL('../src-tauri/' + path, import.meta.url), 'utf8')

test('main and embedded documents keep the same features with the combined or legacy host', {
  skip: !process.env.PLAYWRIGHT_CORE || !process.env.TEST_CHROMIUM
}, async () => {
  assert.equal(basename(process.env.TEST_CHROMIUM), 'chrome-headless-shell.exe')
  const template = read('src/injection/injection_runner.rs').match(/const BOOTSTRAP: &str = r#"([\s\S]*?)"#;/)[1]
  const script = template.replace('/*PREINJECT*/', () => read('injection/preinject_min.js'))
    .replace('/*MODS*/', () => read('injection/shelter.js') + '\n;')
  const { chromium } = createRequire(import.meta.url)(process.env.PLAYWRIGHT_CORE)
  const browser = await chromium.launch({executablePath:process.env.TEST_CHROMIUM,headless:true,
    args:['--disable-background-networking','--host-resolver-rules=MAP * ~NOTFOUND','--disable-sync','--disable-component-update']})
  try {
    for (const legacy of [false, true]) {
      const page = await browser.newPage({offline:true,serviceWorkers:'block'})
      const errors = []
      // The offline fixture has no Discord module graph. Shelter starts but
      // cannot publish its API until that graph exists.
      let shelterStarts = 0
      page.on('console', message => {
        if (message.text().includes('shelter is initializing')) shelterStarts++
      })
      page.on('pageerror', e => errors.push(e.message))
      await page.route('**/*', route => route.fulfill({ contentType:'text/html; charset=utf-8',
        body:'<!doctype html><body><div id="app-mount"><p>Test</p></div>' + '<iframe srcdoc="<p>Embedded</p>"></iframe>'.repeat(8),
        headers:{'Permissions-Policy':'camera=(), microphone=(), display-capture=(), geolocation=()',
          'Content-Security-Policy':"default-src 'none'; script-src 'unsafe-eval' 'unsafe-inline'; frame-src 'self'; style-src 'unsafe-inline'; connect-src 'none'"}
      }))
      function mock(legacy, html, css) {
        if (self !== top) return
        const config = {themes:['none'], blur:'none', unread_badge:true}
        const calls = window.calls = []
        const invoke = async name => {
          calls.push(name)
          if (name === 'rustcord_startup' || name === 'get_platform') {
            if (!document.body) await new Promise(resolve => document.addEventListener('DOMContentLoaded', resolve, {once:true}))
            if (name === 'get_platform') return 'windows'
            if (legacy) throw Error('Old host')
            return {platform:'windows',version:'7.1.11',config,native_screen:false,private_packets:true}
          }
          switch (name) {
            case 'extension_injected': return true
            case 'get_os_accent': return '#000000'
            case 'get_index': return html
            case 'get_extra_css': return css
            case 'load_plugins': return
            case 'read_config_file': return JSON.stringify(config)
            case 'rustcord_startup_styles': return new ArrayBuffer(4)
            case 'rustcord_screen_supported': return false
            case 'version': return '7.1.11'
            default: throw Error(name)
          }
        }
        window.__TAURI__ = {core:{invoke}, app:{getVersion:()=>invoke('version')},
          event:{TauriEvent:{WINDOW_CLOSE_REQUESTED:'close'}, emit(){}, listen:async()=>()=>{}}}
      }
      const args = [legacy, read('html/index.html'), read('html/extra.css')].map(x => JSON.stringify(x))
      await page.addInitScript({content:'(' + mock.toString() + ')(' + args.join(',') + ');\n' + script})
      await page.goto('https://rustcord.invalid/',{waitUntil:'load'})
      await page.waitForFunction(()=>document.getElementById('dorion-extra-css') && !document.getElementById('loadingContainer'), null,{timeout:5000})
      const state = await page.evaluate(()=>({
        calls:window.calls, enabled:window.Dorion.shouldShowUnreadBadge, theme:!!document.getElementById('dorion-theme'),
        platform:document.documentElement.dataset.dorionPlatform,
        frames:Array.from(frames, f=>[!!f.__DORION_INIT__, f.__TAURI_POST_MESSAGE__?.()===null])
      }))
      assert.deepEqual(errors, [])
      assert.deepEqual(state.frames, Array(8).fill([false,true]))
      assert.equal(shelterStarts,1)
      assert.ok(state.enabled && state.theme, JSON.stringify(state))
      assert.equal(state.platform,'windows')
      for (const command of ['rustcord_startup','get_index','load_plugins','rustcord_startup_styles','get_extra_css']) {
        assert.equal(state.calls.filter(x=>x===command).length,1,command)
      }
      for (const command of ['get_platform','read_config_file','rustcord_screen_supported','version']) {
        assert.equal(state.calls.includes(command),legacy,command)
      }
      console.log(JSON.stringify({legacy, calls:state.calls}))
      await page.close()
    }
  } finally { await browser.close() }
})
