import { readFileSync, writeFileSync, copyFileSync, mkdirSync, readdirSync } from 'node:fs'
import { execFileSync } from 'node:child_process'
import { fileURLToPath } from 'node:url'
import { join } from 'node:path'

const root = fileURLToPath(new URL('../', import.meta.url))
const icons = join(root, 'src-tauri', 'icons')
const out = join(root, 'src-tauri', 'target', 'rustcord-icon')
const tauri = join(root, 'node_modules', '@tauri-apps', 'cli', 'tauri.js')
const source = join(icons, 'icon.svg')
mkdirSync(out, { recursive: true })
function generate(input, ...args) {
  execFileSync(process.execPath, [tauri, 'icon', input, '-o', out, ...args], { cwd: root })
}
generate(source)
for (const name of readdirSync(icons)) {
  if (/\.(png|ico|icns)$/.test(name)) copyFileSync(join(out, name), join(icons, name))
}
// Keep the existing microphone and screen status symbols. Only the unread
// badge uses the app mark in the Windows tray.
const unread = join(out, 'unread.svg')
writeFileSync(unread, readFileSync(source, 'utf8').replace('</svg>',
  '<circle cx="207" cy="207" r="44" fill="#ff485c" stroke="#262452" stroke-width="10"/></svg>'))
generate(unread, '-p', '32')
copyFileSync(join(out, '32x32.png'), join(icons, 'tray', 'unread.png'))
