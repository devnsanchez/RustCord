// A single insertion can contain a whole panel. Return the matching descendant,
// just as the initial lookup does, so the next selector stays inside that panel.
function observeDom(root: Element, find: (node: Element, parent: Node) => Element | undefined, subtree: boolean, deadline?: number): Promise<Element | null> {
  return new Promise((resolve, reject) => {
    let timer: ReturnType<typeof setTimeout> | undefined
    const cleanup = () => {
      observer.disconnect()
      if (timer !== undefined) clearTimeout(timer)
    }
    const observer = new MutationObserver(mutations => {
      try {
        for (const mutation of mutations) {
          for (let i = 0; i < mutation.addedNodes.length; i++) {
            const node = mutation.addedNodes[i]
            if (node.nodeType !== Node.ELEMENT_NODE || !root.contains(node)) continue
            const match = find(node as Element, mutation.target)
            if (match) {
              cleanup()
              resolve(match)
              return
            }
          }
        }
      } catch (error) {
        cleanup()
        reject(error)
      }
    })
    observer.observe(root, { childList: true, subtree })
    if (deadline !== undefined) {
      timer = setTimeout(() => {
        cleanup()
        resolve(null)
      }, Math.max(0, deadline - performance.now()))
    }
  })
}

// Ensure at least one element on the chain would callback
type query = Array<string> | string
type waitCfg = { callbackFn: null | ((elm: Element) => void), root: Element, timeout: number }
const isString = (v: unknown) => typeof v === 'string' || v instanceof String
type Selector = { direct: boolean, selector: string }

function findChild(parent: Element, selectors: Selector[]) {
  const children = parent.children
  for (let i = 0; i < children.length; i++) {
    const child = children[i]
    for (const { selector } of selectors) if (child.matches(selector)) return child
  }
  return
}
const queryFind = (p: Element, selectors: Selector[]) => {
  for (const q of selectors) {
    const elm = q.direct ? findChild(p, [q]) : p.querySelector(q.selector)
    if (elm) return elm
  }
  return
}

export async function waitForElmEx(queries: Array<query> | query, cfg: Partial<waitCfg> = {}): Promise<Element> {
  const callbackFn = cfg.callbackFn
  let root = typeof cfg.root !== 'undefined' ? cfg.root : document.body
  const timeout = cfg.timeout

  const deadline = timeout ? performance.now() + timeout : undefined

  // Plugins may reuse the same selector chain across multiple mounts.
  for (const q of isString(queries) ? [queries] : queries) {
    if (!q) break
    const query = isString(q) ? [q] : q
    // Parse once per wait. A direct child never needs a subtree search,
    // even when other alternatives require observing deeper mutations.
    const selectors = query.map(q => q[0] === '>'
      ? { direct: true, selector: q.slice(1) }
      : { direct: false, selector: q })
    const directChild = selectors.every(q => q.direct)
    const elm = directChild ? findChild(root, selectors) : queryFind(root, selectors)
    if (elm) { root = elm; if (callbackFn) callbackFn(root); continue }
    const found = await observeDom(root, (e, parent) => {
      for (const { direct, selector } of selectors) {
        if (direct) {
          if (parent === root && e.parentNode === root && e.matches(selector)) return e
        } else {
          if (e.matches(selector)) return e
          const nested = e.querySelector(selector)
          if (nested) return nested
        }
      }
      return undefined
    }, !directChild, deadline)
    // On timeout return the last resolved parent, without a false match.
    if (!found) return root
    root = found
    // callback after found
    if (callbackFn) callbackFn(root)
  }
  return root
}
