//! Discover render clients, never the device mix. A mixer can play back
//! Discord on a second endpoint under its own PID. Keep both trees out.
use ::windows::{
  Win32::{
    Foundation::{ERROR_NO_MORE_FILES, FILETIME, HANDLE, S_FALSE, S_OK, WAIT_TIMEOUT},
    Media::Audio::{
      AudioSessionStateActive, DEVICE_STATE_ACTIVE, IAudioSessionControl, IAudioSessionControl2,
      IAudioSessionManager2, IMMDevice, IMMDeviceEnumerator, MMDeviceEnumerator, eRender,
    },
    System::{
      Com::{CLSCTX_INPROC_SERVER, CoCreateInstance},
      Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW,
        TH32CS_SNAPPROCESS,
      },
      RemoteDesktop::ProcessIdToSessionId,
      Threading::{
        GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE,
        WaitForSingleObject,
      },
    },
  },
  core::{Interface, Owned, Result},
};
use std::collections::{BTreeMap, HashMap, HashSet};

/// Hold the process object from discovery through loopback activation.
pub(super) struct Owner {
  pid: u32,
  handle: Owned<HANDLE>,
}

impl Owner {
  pub(super) fn open(pid: u32) -> Option<Self> {
    let rights = PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE;
    // SAFETY: OpenProcess returns a new non-inheritable handle owned here.
    let handle = unsafe { Owned::new(OpenProcess(rights, false, pid).ok()?) };
    Some(Self { pid, handle })
  }

  pub(super) fn pid(&self) -> u32 {
    self.pid
  }

  pub(super) fn alive(&self) -> bool {
    // SAFETY: zero-time poll on the process, never wait on the audio thread.
    unsafe { WaitForSingleObject(*self.handle, 0) == WAIT_TIMEOUT }
  }

  pub(super) fn started(&self) -> Option<u64> {
    let [mut start, mut end, mut kernel, mut user] = [FILETIME::default(); 4];
    // SAFETY: the live handle permits queries, all four outputs are disjoint.
    unsafe { GetProcessTimes(*self.handle, &mut start, &mut end, &mut kernel, &mut user) }.ok()?;
    self
      .alive()
      .then_some((u64::from(start.dwHighDateTime) << 32) | u64::from(start.dwLowDateTime))
  }
}

fn session_id(pid: u32) -> Result<u32> {
  let mut id = 0;
  // SAFETY: the output is a writable DWORD.
  unsafe { ProcessIdToSessionId(pid, &mut id)? };
  Ok(id)
}

fn single_owner(session: &IAudioSessionControl) -> Option<u32> {
  let control: IAudioSessionControl2 = session.cast().ok()?;
  let mut pid = 0;
  // SAFETY: the vtable belongs to this live interface. The generated wrapper
  // accepts AUDCLNT_S_NO_SINGLE_PROCESS too, which is not an unambiguous owner.
  unsafe {
    if control.IsSystemSoundsSession() != S_FALSE
      || session.GetState().ok()? != AudioSessionStateActive
    {
      return None;
    }
    let status = (control.vtable().GetProcessId)(control.as_raw(), &mut pid);
    (status == S_OK && pid > 4).then_some(pid)
  }
}

fn collect(device: IMMDevice, current: u32, owners: &mut BTreeMap<u32, Owner>) -> Result<()> {
  // SAFETY: all interfaces are used and released on the calling MTA worker.
  unsafe {
    let manager: IAudioSessionManager2 = device.Activate(CLSCTX_INPROC_SERVER, None)?;
    let sessions = manager.GetSessionEnumerator()?;
    for index in 0..sessions.GetCount()? {
      let Ok(session) = sessions.GetSession(index) else {
        continue;
      };
      let Some(pid) = single_owner(&session) else {
        continue;
      };
      if let std::collections::btree_map::Entry::Vacant(slot) = owners.entry(pid)
        && let Some(owner) = Owner::open(pid)
        && session_id(pid).ok() == Some(current)
        && single_owner(&session) == Some(pid)
      {
        slot.insert(owner);
      }
    }
  }
  Ok(())
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
  Excluded,
  System,
  WebView,
  App,
}

fn classify(exe: &str) -> Kind {
  match exe.to_ascii_lowercase().as_str() {
    "rustcord.exe"
    | "dorion.exe"
    | "vesktop.exe"
    | "discord.exe"
    | "discordptb.exe"
    | "discordcanary.exe"
    | "discorddevelopment.exe"
    | "rustmeeter.exe"
    | "ondes.exe" => Kind::Excluded,
    name if name.starts_with("voicemeeter") => Kind::Excluded,
    "msedgewebview2.exe" => Kind::WebView,
    ""
    | "svchost.exe"
    | "audiodg.exe"
    | "explorer.exe"
    | "sihost.exe"
    | "shellexperiencehost.exe"
    | "runtimebroker.exe" => Kind::System,
    _ => Kind::App,
  }
}

type Tree = HashMap<u32, (u32, Kind)>;

fn processes() -> Result<Tree> {
  let mut tree = Tree::new();
  let mut entry = PROCESSENTRY32W {
    dwSize: size_of::<PROCESSENTRY32W>() as u32,
    ..Default::default()
  };
  // SAFETY: the snapshot is owned locally. Only retain relationships and
  // categories. No executable names leave this function.
  unsafe {
    let snapshot = Owned::new(CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0)?);
    Process32FirstW(*snapshot, &mut entry)?;
    loop {
      let name = entry
        .szExeFile
        .split(|&v| v == 0)
        .next()
        .unwrap_or_default();
      let kind = classify(&String::from_utf16_lossy(name));
      tree.insert(entry.th32ProcessID, (entry.th32ParentProcessID, kind));
      if let Err(e) = Process32NextW(*snapshot, &mut entry) {
        if e.code() == ERROR_NO_MORE_FILES.to_hresult() {
          break;
        }
        return Err(e);
      }
    }
  }
  Ok(tree)
}

// INCLUDE_TARGET_PROCESS_TREE also includes silent descendants once they
// start rendering. Never choose an ancestor of an excluded client. Other
// children of the same launcher remain eligible in their own right.
fn roots(
  tree: &Tree,
  me: u32,
  active: impl Iterator<Item = u32>,
  started: impl Fn(u32) -> Option<u64>,
) -> HashSet<u32> {
  let mut reserved = HashSet::new();
  for (&pid, &(_, kind)) in tree {
    if kind == Kind::Excluded || pid == me {
      let mut node = pid;
      while node != 0 && reserved.insert(node) {
        let Some(&(parent, _)) = tree.get(&node) else {
          break;
        };
        node = parent;
      }
    }
  }
  let mut candidates = HashMap::new();
  'next: for pid in active {
    if reserved.contains(&pid) || !matches!(tree.get(&pid), Some((_, Kind::App | Kind::WebView))) {
      continue;
    }
    let mut ancestors = HashSet::new();
    let mut node = pid;
    while let Some(&(parent, kind)) = tree.get(&node) {
      if node == me || kind == Kind::Excluded {
        continue 'next;
      }
      if kind == Kind::WebView {
        // A missing host or a parent PID reused after WebView2 started
        // cannot establish that this runtime belongs to another app.
        if !tree.contains_key(&parent)
          || !matches!((started(parent), started(node)), (Some(p), Some(c)) if p <= c)
        {
          continue 'next;
        }
      }
      if parent == 0 {
        break;
      }
      if !ancestors.insert(parent) {
        continue 'next;
      }
      node = parent;
    }
    candidates.insert(pid, ancestors);
  }
  candidates
    .iter()
    .filter_map(|(&pid, ancestors)| {
      (!ancestors.iter().any(|id| candidates.contains_key(id))).then_some(pid)
    })
    .collect()
}

pub(super) fn selected(pid: u32, start: u64) -> Result<Owner> {
  use ::windows::Win32::Foundation::E_ACCESSDENIED;
  let me = std::process::id();
  let owner = Owner::open(pid).ok_or(E_ACCESSDENIED)?;
  let current = session_id(me)?;
  if current == 0 || current != session_id(pid)? || owner.started() != Some(start) {
    return Err(E_ACCESSDENIED.into());
  }
  let tree = processes()?;
  if !roots(&tree, me, std::iter::once(pid), |p| {
    Owner::open(p)?.started()
  })
  .contains(&pid)
    || !owner.alive()
  {
    return Err(E_ACCESSDENIED.into());
  }
  Ok(owner)
}

pub(super) fn allowed() -> Result<Vec<Owner>> {
  let me = std::process::id();
  let current = session_id(me)?;
  let mut owners = BTreeMap::new();
  if current == 0 {
    return Ok(Vec::new());
  }
  // SAFETY: the caller initialized WinRT MTA. Only enumerate render endpoints,
  // including virtual outputs. No microphone or loopback stream is opened here.
  unsafe {
    let api: IMMDeviceEnumerator =
      CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_INPROC_SERVER)?;
    let devices = api.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE)?;
    for i in 0..devices.GetCount()? {
      if let Ok(device) = devices.Item(i) {
        // One disconnected endpoint should not silence unrelated applications.
        let _ = collect(device, current, &mut owners);
      }
    }
  }
  if owners.is_empty() {
    return Ok(Vec::new());
  }
  let tree = processes()?;
  let include = roots(&tree, me, owners.keys().copied(), |pid| {
    Owner::open(pid)?.started()
  });
  Ok(
    owners
      .into_values()
      .filter(|o| include.contains(&o.pid) && o.alive())
      .collect(),
  )
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn discord_and_mixer_are_excluded_even_when_silent_with_active_children() {
    for exe in [
      "RustMeeter.exe",
      "Ondes.exe",
      "Discord.exe",
      "DISCORDPTB.EXE",
      "DiscordCanary.exe",
      "Dorion.exe",
      "RustCord.exe",
    ] {
      let tree = Tree::from([
        (10, (0, Kind::App)),
        (20, (10, classify(exe))),
        (30, (20, Kind::WebView)),
        (40, (30, Kind::WebView)),
        (50, (10, Kind::App)),
        (60, (50, Kind::WebView)),
      ]);
      assert_eq!(
        roots(&tree, 99, [10, 30, 40, 60].into_iter(), |p| Some(p.into())),
        HashSet::from([60]),
        "{exe}"
      );
    }
  }

  #[test]
  fn skip_unknown_hosts_reused_pids_system_and_duplicate_subtrees() {
    let tree = Tree::from([
      (10, (0, Kind::System)),
      (20, (10, Kind::App)),
      (30, (20, Kind::App)),
      (40, (30, Kind::WebView)),
      (50, (99, Kind::WebView)),
      (60, (70, Kind::WebView)),
      (70, (0, Kind::App)),
      (80, (80, Kind::App)),
      (90, (10, Kind::App)),
      (91, (90, Kind::App)),
    ]);
    let active = [10, 20, 20, 30, 40, 50, 60, 80, 90, 91, 100];
    assert_eq!(
      roots(&tree, 90, active.into_iter(), |p| Some(p.into())),
      HashSet::from([20])
    );
  }
}
