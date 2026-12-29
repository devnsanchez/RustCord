import { strict as assert } from 'node:assert'
import { test } from 'node:test'
import { waitForElmEx } from '../src-tauri/injection/shared/wait_elm.ts'

// No DOM or window is needed. A retained observer would keep its root alive.
const active = new Set()
globalThis.Node = { ELEMENT_NODE: 1 }
globalThis.MutationObserver = class {
  constructor(callback) { this.callback = callback }
  observe() { active.add(this) }
  disconnect() { active.delete(this) }
}
const root = { querySelector: () => null, contains: () => true }
const added = { nodeType: 1, matches: q => q === 'menu', ...root }

test('a quiet tree releases all pending observers at the deadline', async t => {
  t.mock.timers.enable({ apis: ['setTimeout'] })
  const waits = Array.from({ length: 100 }, () =>
    waitForElmEx(['missing', 'child'], { root, timeout: 10, callbackFn: () => assert.fail() }))
  assert.equal(active.size, 100)
  t.mock.timers.tick(20)
  assert.equal(active.size, 0)
  assert.ok((await Promise.all(waits)).every(result => result === root))
})

test('a match disconnects immediately even without a timeout', async () => {
  for (const timeout of [undefined, 60000]) {
    const matches = []
    const result = waitForElmEx('menu', { root, timeout, callbackFn: node => matches.push(node) })
    const [observer] = active
    observer.callback([{ type: 'childList', addedNodes: [{ nodeType: 3 }, added, added] }])
    assert.equal(await result, added)
    assert.deepEqual(matches, [added])
    assert.equal(active.size, 0)
  }
})

test('a chained search only returns the parent actually found on timeout', async t => {
  t.mock.timers.enable({ apis: ['setTimeout'] })
  const result = waitForElmEx(['menu', 'item'], { root, timeout: 15 })
  const [observer] = active
  observer.callback([{ type: 'childList', addedNodes: [added] }])
  await Promise.resolve()
  assert.equal(active.size, 1)
  t.mock.timers.tick(20)
  assert.equal(await result, added)
  assert.equal(active.size, 0)
})

test('a direct-child search stops reading the live collection at the first match', async () => {
  const children = [added, null]
  Object.defineProperty(children, '1', { get() { assert.fail('read past the first match') } })
  assert.equal(await waitForElmEx('>menu', { root: { children } }), added)
})

test('waiting for direct children never searches the subtrees of sibling panels', async () => {
  const parent = { ...root, children: [] }
  const panel = { nodeType: 1, parentNode: parent, matches: () => false, querySelector: () => assert.fail('subtree scan') }
  const menu = { ...added, parentNode: parent }
  const result = waitForElmEx('>menu', { root: parent })
  const [observer] = active
  observer.callback([{ target: parent, addedNodes: [...Array(1000).fill(panel), menu] }])
  assert.equal(await result, menu)
  assert.equal(active.size, 0)
})

test('mixed searches distinguish direct children from nested alternatives', async () => {
  const parent = { ...root, children: [] }
  const result = waitForElmEx([['>menu', 'item']], { root: parent })
  const [observer] = active
  observer.callback([{ target: root, addedNodes: [added] }])
  assert.equal(active.size, 1)
  const item = { ...added, matches: q => q === 'item' }
  observer.callback([{ target: root, addedNodes: [item] }])
  assert.equal(await result, item)
  assert.equal(active.size, 0)
})

test('a late nested match scopes the next lookup and leaves the original chain intact', async () => {
  const chain = Object.freeze(['menu', 'item'])
  const item = { ...added }
  const menu = { ...added, querySelector: q => q === 'item' ? item : null }
  const wrapper = { ...added, matches: () => false, querySelector: q => q === 'menu' ? menu : added }
  const matches = []
  const result = waitForElmEx(chain, { root, callbackFn: e => matches.push(e) })
  const [observer] = active
  observer.callback([{ target: root, addedNodes: [wrapper] }])
  assert.equal(await result, item)
  assert.deepEqual(matches, [menu, item])
  assert.equal(await waitForElmEx(chain, { root: wrapper }), item)
  assert.equal(active.size, 0)
})

test('transient insertions removed before the observer runs are never searched', async () => {
  const detached = { ...added, matches: () => assert.fail('detached panel') }
  const parent = { ...root, contains: e => e !== detached }
  const result = waitForElmEx('menu', { root: parent })
  const [observer] = active
  observer.callback([{ target: parent, addedNodes: [detached, added] }])
  assert.equal(await result, added)
  assert.equal(active.size, 0)
})
