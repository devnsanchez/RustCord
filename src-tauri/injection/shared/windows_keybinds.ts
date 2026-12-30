const { invoke } = window.__TAURI__.core

const currentlyPressed = new Set<string>()

export async function initWindowsKeybinds(platform?: string | null) {
  try {
    platform ??= await invoke('get_platform')
    if (platform !== 'windows') return
  } catch {
    return
  }

  document.addEventListener('keydown', handleKeyDown)
  document.addEventListener('keyup', handleKeyUp)
}

// Only the ordered codes are needed for matching. Rust also accepts the
// legacy payload used by plugins, which includes localized display names.
function dispatch(pressed: boolean) {
  invoke('trigger_keys_pressed', { codes: [...currentlyPressed], pressed }).catch(() => {})
}

function handleKeyDown(event: KeyboardEvent) {
  currentlyPressed.add(event.code)
  dispatch(true)
}

function handleKeyUp(event: KeyboardEvent) {
  dispatch(false)
  currentlyPressed.delete(event.code)
}
