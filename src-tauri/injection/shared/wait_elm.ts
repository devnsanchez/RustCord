// Observes the DOM for newly added nodes and executes a callback for each.
function observeDom(root: Element, matches: (node: Element) => boolean, subtree: boolean, deadline?: number): Promise<Element | null> {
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
            if (node.nodeType === Node.ELEMENT_NODE && matches(node as Element)) {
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
const subtreeFind = (p: Element, q: Array<string>) => Array.from(p.children).find(c => q.some(q => c.matches(q)))
const queryFind = (p: Element, query: Array<string>) => {
  for (let q of query) {
    const subtree = q[0] === '>'
    if (subtree) q = q.slice(1)
    const elm = subtree ? subtreeFind(p, [q]) : p.querySelector(q)
    if (elm) return elm
  }
  return
}

export async function waitForElmEx(queries: Array<query> | query, cfg: Partial<waitCfg> = {}): Promise<Element> {
  const callbackFn = cfg.callbackFn
  let root = typeof cfg.root !== 'undefined' ? cfg.root : document.body
  const timeout = cfg.timeout

  let query: string[]
  const deadline = timeout ? performance.now() + timeout : undefined

  if (isString(queries)) queries = [queries]
  loop: while (queries.length) {
    // prepare query
    const q = queries.shift()
    if (!q) break
    query = isString(q) ? [q] : q
    const directChild = query.every(q => q[0] === '>')
    if (directChild) query = query.map(q => q.slice(1))
    // no observe if this elm already exist
    const elm = directChild ? subtreeFind(root, query) : queryFind(root, query)
    if (elm) { root = elm; if (callbackFn) callbackFn(root); continue loop }
    // start observer
    const found = await observeDom(root, e => {
      for (let q of query) {
        if (!directChild) {
          const s = q[0] === '>'
          if (s) q = q.slice(1)
        }
        if (e.matches(q) || e.querySelector(q)) return true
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
