// Observes the DOM for newly added nodes and executes a callback for each.
function observeDom(root: Element, matches: (node: Element, parent: Node) => boolean, subtree: boolean, deadline?: number): Promise<Element | null> {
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
            if (node.nodeType === Node.ELEMENT_NODE && matches(node as Element, mutation.target)) {
              cleanup()
              resolve(node as Element)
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

  if (isString(queries)) queries = [queries]
  loop: while (queries.length) {
    // prepare query
    const q = queries.shift()
    if (!q) break
    const query = isString(q) ? [q] : q
    // Parse once per wait. A direct child never needs a subtree search,
    // even when other alternatives require observing deeper mutations.
    const selectors = query.map(q => q[0] === '>'
      ? { direct: true, selector: q.slice(1) }
      : { direct: false, selector: q })
    const directChild = selectors.every(q => q.direct)
    const elm = directChild ? findChild(root, selectors) : queryFind(root, selectors)
    if (elm) { root = elm; if (callbackFn) callbackFn(root); continue loop }
    const found = await observeDom(root, (e, parent) => {
      for (const { direct, selector } of selectors) {
        if (direct) {
          if (parent === root && e.matches(selector)) return true
        } else if (e.matches(selector) || e.querySelector(selector)) return true
      }
      return false
    }, !directChild, deadline)
    // On timeout return the last resolved parent, without a false match.
    if (!found) return root
    root = found
    // callback after found
    if (callbackFn) callbackFn(root)
  }
  return root
}
