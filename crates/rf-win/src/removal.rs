//! "Safely remove" support, the way Explorer does it.
//!
//! Windows refuses to eject a USB stick (or dismount any volume) while a process holds a handle
//! on it — our folder watcher, an open preview handler, a running size walk. Explorer keeps a
//! handle on every volume root registered with `RegisterDeviceNotification`, so the system
//! asks it first (`DBT_DEVICEQUERYREMOVE`); it then closes its windows on that drive and lets go.
//!
//! This module does the same on its own thread (never the UI or shell STA thread: the app is
//! given a moment to release its handles while the system waits for our answer):
//! - one notification per non-system volume, re-synced when drives come and go. The root is open only while it is registered:
//!   Explorer's "Eject" on a memory card or a camera locks the volume without any removal query, and one open handle on the
//!   root, ours, is enough to refuse that lock ("the drive is in use");
//! - on a removal query: drop our notification, call the app, wait (bounded) for its ack, allow;
//! - on a volume lock (`GUID_IO_VOLUME_LOCK`): drop our notification too; on a removable drive or a disc, also call the app the
//!   same way. A fixed disk is locked by chkdsk and the like, not to be taken out: the app's panes on it stay;
//! - removal failed (someone else still uses it): register again.

use std::collections::HashMap;
use std::sync::OnceLock;
use std::sync::mpsc::Sender;
use std::time::{Duration, Instant};

use parking_lot::Mutex;
use windows::Win32::Foundation::{CloseHandle, HANDLE, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, FILE_FLAG_BACKUP_SEMANTICS, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE, GetDriveTypeW,
    GetLogicalDrives, OPEN_EXISTING,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DBT_CUSTOMEVENT, DBT_DEVICEARRIVAL, DBT_DEVICEQUERYREMOVE, DBT_DEVICEQUERYREMOVEFAILED, DBT_DEVICEREMOVECOMPLETE,
    DBT_DEVICEREMOVEPENDING, DBT_DEVTYP_HANDLE, DEV_BROADCAST_HANDLE, DEV_BROADCAST_HDR, DEVICE_NOTIFY_WINDOW_HANDLE,
    DefWindowProcW, DispatchMessageW, GUID_IO_VOLUME_LOCK, GetMessageW, HDEVNOTIFY, MSG, RegisterClassW, RegisterDeviceNotificationW,
    SetTimer, TranslateMessage, UnregisterDeviceNotification, WM_DEVICECHANGE, WM_TIMER, WNDCLASSW, WS_EX_TOOLWINDOW,
    WS_POPUP,
};
use windows::core::{GUID, PCWSTR, w};

use crate::wide::wide;

/// Called on the removal thread with the drive letter (on a removal query and on a volume lock)
/// and an ack sender; send (or drop) the ack once the app has let go of everything on that drive.
type OnQuery = Box<dyn Fn(char, Sender<()>) + Send>;

#[derive(Default)]
struct State {
    hwnd: isize,
    /// The notification (`HDEVNOTIFY`) of each watched drive.
    regs: HashMap<char, isize>,
    /// Letters released for a pending removal: not re-registered until it completes, fails,
    /// or the grace period passes (re-opening a handle now would block the eject again).
    released: HashMap<char, Instant>,
    /// Volumes that can't be watched (a virtual drive such as Google Drive's refuses the
    /// notification): not tried again while the letter stays, instead of every few seconds.
    refused: std::collections::HashSet<char>,
}

static STATE: OnceLock<Mutex<State>> = OnceLock::new();
static CALLBACK: OnceLock<Mutex<Option<OnQuery>>> = OnceLock::new();

/// How long the system's removal request waits for the app; the eject proceeds regardless.
const APP_WAIT: Duration = Duration::from_secs(3);
/// Handle closes that happen just after the ack (watcher threads) get this much extra time.
const SETTLE: Duration = Duration::from_millis(300);
const RELEASE_GRACE: Duration = Duration::from_secs(20);

fn state() -> &'static Mutex<State> {
    STATE.get_or_init(|| Mutex::new(State::default()))
}

/// Starts watching (idempotent; the first callback wins).
pub fn start(on_query_remove: impl Fn(char, Sender<()>) + Send + 'static) {
    // (not waited for: opening each drive's root can take a while with a sleeping disk, and the
    // app's start must not wait on it)
    let _ = start_inner(on_query_remove);
}

/// [`start`], with a receiver that gets a message once the drives are registered.
fn start_inner(on_query_remove: impl Fn(char, Sender<()>) + Send + 'static) -> Option<std::sync::mpsc::Receiver<()>> {
    let cb = CALLBACK.get_or_init(|| Mutex::new(None));
    {
        let mut c = cb.lock();
        if c.is_some() {
            return None;
        }
        *c = Some(Box::new(on_query_remove));
    }
    let (tx, rx) = std::sync::mpsc::channel::<()>();
    let _ = std::thread::Builder::new().name("rf-removal".into()).spawn(move || unsafe {
        let hinst = GetModuleHandleW(None).unwrap_or_default();
        let class = w!("renandock.DeviceRemoval");
        let wc = WNDCLASSW { lpfnWndProc: Some(wndproc), hInstance: hinst.into(), lpszClassName: class, ..Default::default() };
        RegisterClassW(&wc);
        // A hidden top-level window (not message-only): volume arrival broadcasts only reach those.
        let hwnd = CreateWindowExW(WS_EX_TOOLWINDOW, class, w!(""), WS_POPUP, 0, 0, 0, 0, None, None, Some(hinst.into()), None)
            .unwrap_or_default();
        state().lock().hwnd = hwnd.0 as isize;
        sync(hwnd);
        let _ = tx.send(());
        // fallback for drives that appear without a broadcast (and expired grace periods)
        SetTimer(Some(hwnd), 1, 3000, None);
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    });
    Some(rx)
}

fn system_drive() -> char {
    std::env::var("SystemDrive").ok().and_then(|s| s.chars().next()).unwrap_or('C').to_ascii_uppercase()
}

/// Registers new volumes, forgets vanished ones.
fn sync(hwnd: HWND) {
    let mask = unsafe { GetLogicalDrives() };
    let sys = system_drive();
    let mut st = state().lock();
    st.released.retain(|l, t| t.elapsed() < RELEASE_GRACE && mask & (1 << (*l as u8 - b'A')) != 0);
    st.refused.retain(|l| mask & (1 << (*l as u8 - b'A')) != 0);
    let gone: Vec<char> = st.regs.keys().copied().filter(|l| mask & (1 << (*l as u8 - b'A')) == 0).collect();
    for l in gone {
        if let Some(r) = st.regs.remove(&l) {
            unregister(r);
        }
    }
    for i in 0..26u8 {
        let l = (b'A' + i) as char;
        if mask & (1 << i) == 0 || l == sys || st.regs.contains_key(&l) || st.released.contains_key(&l) || st.refused.contains(&l) {
            continue;
        }
        match register(hwnd, l) {
            Ok(Some(r)) => {
                st.regs.insert(l, r);
            }
            Ok(None) => {}
            Err(()) => {
                st.refused.insert(l);
            }
        }
    }
}

/// `GetDriveTypeW`: 2 removable, 3 fixed, 5 optical.
fn drive_type(letter: char) -> u32 {
    let root = wide(&format!("{letter}:\\"));
    unsafe { GetDriveTypeW(PCWSTR(root.as_ptr())) }
}

/// `Ok(None)`: nothing to watch now (not a local disk, an empty card reader: try again later);
/// `Err`: the volume refuses to be watched.
fn register(hwnd: HWND, letter: char) -> Result<Option<isize>, ()> {
    let root = format!("{letter}:\\");
    let rw = wide(&root);
    // removable, fixed (USB disks report as fixed), optical; not network/RAM/unknown
    if !matches!(drive_type(letter), 2 | 3 | 5) {
        return Ok(None);
    }
    unsafe {
        let h = CreateFileW(
            PCWSTR(rw.as_ptr()),
            0,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            None,
            OPEN_EXISTING,
            FILE_FLAG_BACKUP_SEMANTICS,
            None,
        );
        // empty card reader / no disc: try again on the next sync
        let Ok(h) = h else { return Ok(None) };
        let mut filter = DEV_BROADCAST_HANDLE {
            dbch_size: std::mem::size_of::<DEV_BROADCAST_HANDLE>() as u32,
            dbch_devicetype: DBT_DEVTYP_HANDLE.0,
            dbch_handle: h,
            ..Default::default()
        };
        let notify = RegisterDeviceNotificationW(HANDLE(hwnd.0), &mut filter as *mut _ as *const _, DEVICE_NOTIFY_WINDOW_HANDLE);
        // (the notification outlives the handle)
        let _ = CloseHandle(h);
        match notify {
            Ok(n) => Ok(Some(n.0 as isize)),
            Err(e) => {
                log::info!("{letter}: can't watch for removal ({e}), not trying again");
                Err(())
            }
        }
    }
}

fn unregister(notify: isize) {
    unsafe {
        let _ = UnregisterDeviceNotification(HDEVNOTIFY(notify as *mut _));
    }
}

fn letter_for(notify: isize) -> Option<char> {
    state().lock().regs.iter().find(|(_, n)| **n == notify).map(|(l, _)| *l)
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_TIMER => {
            sync(hwnd);
            LRESULT(0)
        }
        WM_DEVICECHANGE => on_device_change(hwnd, wp.0 as u32, lp),
        _ => unsafe { DefWindowProcW(hwnd, msg, wp, lp) },
    }
}

/// Drops our notification for the drive and keeps `sync` off it for the grace period.
fn let_go(letter: char) {
    let mut st = state().lock();
    if let Some(n) = st.regs.remove(&letter) {
        unregister(n);
    }
    st.released.insert(letter, Instant::now());
}

/// Has the app let go of the drive, and waits (bounded) until it did.
fn ask_app(letter: char) {
    let (tx, rx) = std::sync::mpsc::channel();
    if let Some(cb) = CALLBACK.get().and_then(|c| c.lock().as_ref().map(|f| f as *const OnQuery)) {
        // SAFETY: the callback is never replaced or dropped once set
        unsafe { (*cb)(letter, tx) };
        if rx.recv_timeout(APP_WAIT).is_ok() {
            std::thread::sleep(SETTLE);
        }
    }
}

fn on_device_change(hwnd: HWND, event: u32, lp: LPARAM) -> LRESULT {
    // the watched drive the event is about, and the event's own id
    let about = || -> Option<(char, GUID)> {
        if lp.0 == 0 {
            return None;
        }
        let hdr = unsafe { &*(lp.0 as *const DEV_BROADCAST_HDR) };
        if hdr.dbch_devicetype != DBT_DEVTYP_HANDLE {
            return None;
        }
        let h = unsafe { &*(lp.0 as *const DEV_BROADCAST_HANDLE) };
        Some((letter_for(h.dbch_hdevnotify.0 as isize)?, h.dbch_eventguid))
    };
    match event {
        DBT_DEVICEQUERYREMOVE => {
            if let Some((letter, _)) = about() {
                let_go(letter);
                ask_app(letter);
            }
            LRESULT(1) // allow
        }
        DBT_CUSTOMEVENT => {
            if let Some((letter, GUID_IO_VOLUME_LOCK)) = about() {
                let_go(letter);
                if matches!(drive_type(letter), 2 | 5) {
                    ask_app(letter);
                }
            }
            LRESULT(1)
        }
        DBT_DEVICEQUERYREMOVEFAILED => {
            // someone else still holds the drive: it stays, watch it again
            state().lock().released.clear();
            sync(hwnd);
            LRESULT(1)
        }
        DBT_DEVICEREMOVECOMPLETE | DBT_DEVICEREMOVEPENDING | DBT_DEVICEARRIVAL => {
            sync(hwnd);
            LRESULT(1)
        }
        _ => LRESULT(1),
    }
}

/// Drive letters currently registered (for tests and diagnostics).
pub fn registered() -> Vec<char> {
    let mut v: Vec<char> = state().lock().regs.keys().copied().collect();
    v.sort();
    v
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::UI::WindowsAndMessaging::SendMessageW;

    /// One test at a time: the watch is one per process.
    static ONE: Mutex<()> = Mutex::new(());
    /// The letters the app was asked to let go of.
    static SEEN: Mutex<Vec<char>> = Mutex::new(Vec::new());

    fn watch() {
        if let Some(ready) = start_inner(|l, ack| {
            SEEN.lock().push(l);
            let _ = ack.send(());
        }) {
            let _ = ready.recv_timeout(Duration::from_secs(5));
        }
    }

    fn diskpart(script: &str) -> bool {
        use std::os::windows::process::CommandExt;
        let file = std::env::temp_dir().join(format!("rf-removal-{}.txt", std::process::id()));
        std::fs::write(&file, script).unwrap();
        let out = std::process::Command::new("diskpart").arg("/s").arg(&file).creation_flags(0x0800_0000).output().unwrap();
        let _ = std::fs::remove_file(&file);
        if !out.status.success() {
            eprintln!("diskpart: {}", String::from_utf8_lossy(&out.stdout));
        }
        out.status.success()
    }

    /// Detaches and deletes the virtual disk, also when the test fails.
    struct Vhd(std::path::PathBuf);
    impl Drop for Vhd {
        fn drop(&mut self) {
            diskpart(&format!("select vdisk file=\"{}\"\r\ndetach vdisk\r\n", self.0.display()));
            let _ = std::fs::remove_file(&self.0);
        }
    }

    /// Explorer's "Eject" on a card or a camera: a real FAT32 volume we watch can be locked. Needs an
    /// administrator (a virtual disk), so it runs on the CI only.
    #[test]
    fn a_watched_volume_can_be_locked_for_eject() {
        use windows::Win32::System::IO::DeviceIoControl;
        use windows::Win32::System::Ioctl::FSCTL_LOCK_VOLUME;
        if std::env::var_os("GITHUB_ACTIONS").is_none() {
            eprintln!("needs an administrator; CI only");
            return;
        }
        let _one = ONE.lock();
        watch();
        let letter = 'R';
        let vhd = Vhd(std::env::temp_dir().join(format!("rf-removal-{}.vhd", std::process::id())));
        assert!(diskpart(&format!(
            "create vdisk file=\"{}\" maximum=100 type=expandable\r\nattach vdisk\r\ncreate partition primary\r\nformat fs=fat32 quick\r\nassign letter={letter}\r\n",
            vhd.0.display()
        )));
        let t = Instant::now();
        while !registered().contains(&letter) {
            assert!(t.elapsed() < Duration::from_secs(30), "the new volume is watched");
            std::thread::sleep(Duration::from_millis(100));
        }
        SEEN.lock().clear();
        let open = |path: String, access, flags| {
            let path = wide(&path);
            let share = FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE;
            unsafe { CreateFileW(PCWSTR(path.as_ptr()), access, share, None, OPEN_EXISTING, flags, None) }.unwrap()
        };
        let vol = open(format!("\\\\.\\{letter}:"), 0xC000_0000, Default::default());
        let lock = |vol| unsafe { DeviceIoControl(vol, FSCTL_LOCK_VOLUME, None, 0, None, 0, None, None) }.is_ok();
        // (a scanner may look at a new volume for a moment: its handle is not ours)
        let t = Instant::now();
        let mut locked = lock(vol);
        while !locked && t.elapsed() < Duration::from_secs(30) {
            std::thread::sleep(Duration::from_millis(100));
            locked = lock(vol);
        }
        // (written past the test harness' capture: how soon the lock went through matters to Explorer's own retries)
        let _ = std::io::Write::write_all(&mut std::io::stderr(), format!("volume lock: {locked} after {:?}\n", t.elapsed()).as_bytes());
        // (closing the volume's handle unlocks it)
        unsafe {
            let _ = CloseHandle(vol);
        }
        // the control: one plain handle on the root, as the one we used to keep, is enough to refuse the lock
        let root = open(format!("{letter}:\\"), 0, FILE_FLAG_BACKUP_SEMANTICS);
        let vol = open(format!("\\\\.\\{letter}:"), 0xC000_0000, Default::default());
        let locked_while_held = lock(vol);
        unsafe {
            let _ = CloseHandle(vol);
            let _ = CloseHandle(root);
        }
        assert!(locked, "the volume can be locked while we watch it");
        assert!(!SEEN.lock().contains(&letter), "a fixed disk's lock does not send the panes Home");
        assert!(!locked_while_held, "a held root refuses the lock");
        // the next test must not pick this volume: wait until the watch has forgotten it
        drop(vhd);
        let t = Instant::now();
        while registered().contains(&letter) {
            assert!(t.elapsed() < Duration::from_secs(30), "the detached volume is forgotten");
            std::thread::sleep(Duration::from_millis(100));
        }
    }

    /// Simulates the system's removal query for one registered volume: the app callback runs,
    /// our notification is dropped, and a failed removal registers the volume again.
    #[test]
    fn query_remove_releases_and_failed_removal_reregisters() {
        let _one = ONE.lock();
        watch();
        SEEN.lock().clear();
        let regs = registered();
        let Some(&letter) = regs.first() else {
            eprintln!("no non-system volume on this machine; skipped");
            return;
        };
        let (hwnd, notify) = {
            let st = state().lock();
            (st.hwnd, st.regs[&letter])
        };
        let mut msg = DEV_BROADCAST_HANDLE {
            dbch_size: std::mem::size_of::<DEV_BROADCAST_HANDLE>() as u32,
            dbch_devicetype: DBT_DEVTYP_HANDLE.0,
            dbch_hdevnotify: HDEVNOTIFY(notify as *mut _),
            ..Default::default()
        };
        let hwnd = HWND(hwnd as *mut _);
        let r = unsafe {
            SendMessageW(hwnd, WM_DEVICECHANGE, Some(WPARAM(DBT_DEVICEQUERYREMOVE as usize)), Some(LPARAM(&mut msg as *mut _ as isize)))
        };
        assert_eq!(r.0, 1, "removal allowed");
        assert_eq!(SEEN.lock().iter().filter(|l| **l == letter).count(), 1, "the app was asked once");
        assert!(!registered().contains(&letter), "notification dropped");
        // the periodic sync must not grab it again while the removal is pending
        unsafe { SendMessageW(hwnd, WM_TIMER, Some(WPARAM(1)), Some(LPARAM(0))) };
        assert!(!registered().contains(&letter));
        unsafe { SendMessageW(hwnd, WM_DEVICECHANGE, Some(WPARAM(DBT_DEVICEQUERYREMOVEFAILED as usize)), Some(LPARAM(&mut msg as *mut _ as isize))) };
        assert!(registered().contains(&letter), "watched again after a failed removal");
    }
}
