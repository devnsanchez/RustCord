import { readFileSync, writeFileSync, copyFileSync, mkdirSync, readdirSync } from 'node:fs'
import { execFileSync } from 'node:child_process'
import { fileURLToPath } from 'node:url'
import { join } from 'node:path'

const root = fileURLToPath(new URL('../', import.meta.url))
const icons = join(root, 'src-tauri', 'icons')
const out = join(root, 'src-tauri', 'target', 'rustcord-icon')
const tauri = join(root, 'node_modules', '@tauri-apps', 'cli', 'tauri.js')
const source = join(icons, 'icon.svg')
const check = process.argv.includes('--check-tray')
mkdirSync(out, { recursive: true })
function generate(input, ...args) {
  execFileSync(process.execPath, [tauri, 'icon', input, '-o', out, ...args], { cwd: root })
}
function publish(name, relative = name) {
  const generated = join(out, name)
  const destination = join(icons, relative)
  if (check) {
    if (!readFileSync(generated).equals(readFileSync(destination))) throw new Error('Outdated icon: ' + relative)
  } else {
    copyFileSync(generated, destination)
  }
}
if (!check && !process.argv.includes('--tray')) {
  generate(source)
  for (const name of readdirSync(icons)) {
    if (/\.(png|ico|icns)$/.test(name)) publish(name)
  }
}

const mark = readFileSync(source, 'utf8')
function render(name, svg, size, destination) {
  const file = join(out, name + '.svg')
  writeFileSync(file, svg)
  generate(file, '-p', String(size))
  publish(size + 'x' + size + '.png', destination)
}

// Keep the face visible above each badge, including at the 16 px tray size.
function tray(name, badge) {
  render(name, mark.replace('</svg>', badge + '</svg>'), 32, join('tray', name + '.png'))
}
tray('unread', '<circle cx="51" cy="50" r="11" fill="#ff485c" stroke="#262452" stroke-width="2.5"/>')
const colors = {
  connected: '#f3f5ff', muted: '#ff7079', deafened: '#ffae62',
  speaking: '#47e69b', video: '#5ddfff', streaming: '#ffdc69'
}
for (const [name, color] of Object.entries(colors)) {
  const symbol = readFileSync(join(icons, 'tray', name + '.svg'), 'utf8')
  const paths = symbol.match(/<svg\b[^>]*viewBox="0 0 24 24"[^>]*>([\s\S]*)<\/svg>/)?.[1]
  if (!paths) throw new Error('Unexpected tray symbol: ' + name)
  tray(name, '<circle cx="46" cy="46" r="17" fill="' + color + '" stroke="#191633" stroke-width="2"/>' +
    '<g transform="translate(32 32) scale(1.166667)">' + paths.replaceAll(/fill="#[a-fA-F0-9]{6}"/g, 'fill="#191633"') + '</g>')
}

// Monochrome masks for the macOS menu bar and Icon Composer.
const mono = color => mark.replaceAll(/fill="url\([^)]+\)"/g, 'fill="' + color + '"')
render('macos', mono('#000000'), 512, join('tray', 'macos.png'))
render('vector', mono('#ffffff'), 256, join('AppIcon.icon', 'Assets', 'Vector.png'))
