//! Global keyboard shortcuts (RegisterHotKey), one per slot: the quick search's (slot 0, what `set` and `set_handler` are about), the
//! notification pop-ups' two, and a probe slot. They work whichever app is in front. It lives on a thread of its own with a hidden window, because a hotkey belongs to
//! the thread that registered it and arrives as WM_HOTKEY in that thread's queue.

use std::sync::OnceLock;
use std::sync::mpsc::{Sender, channel};

use parking_lot::Mutex;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    HOT_KEY_MODIFIERS, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT, MOD_WIN, RegisterHotKey, UnregisterHotKey, VkKeyScanW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DispatchMessageW, GetMessageW, MSG, PostMessageW, RegisterClassW, TranslateMessage, WINDOW_EX_STYLE,
    WM_APP, WM_HOTKEY, WNDCLASSW, WS_EX_TOOLWINDOW, WS_POPUP,
};
use windows::core::w;

const ID: i32 = 0x5251; // "RQ": the id of slot 0; slot n is registered under ID + n
/// The quick search's shortcut.
pub const SLOT_QUICK: usize = 0;
/// The notification pop-ups': open the newest card, and (with Shift) dismiss it.
pub const SLOT_NOTIF_OPEN: usize = 1;
pub const SLOT_NOTIF_DISMISS: usize = 2;
/// Only to ask whether a shortcut is free (`probe`): registered and given back at once.
const SLOT_PROBE: usize = 3;
const SLOTS: usize = 4;
const WM_SET: u32 = WM_APP + 31;

/// Why a shortcut can't be the hotkey.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HotkeyError {
    /// Not a shortcut we can register (no modifier, unknown key).
    Invalid,
    /// Another app (or Windows) has it.
    Taken,
}

/// A command for the hotkey thread: the slot, the shortcut it is to hold (None: none) and where to answer.
type Command = (usize, Option<(HOT_KEY_MODIFIERS, u32)>, Sender<Result<(), HotkeyError>>);

struct Hotkey {
    hwnd: isize,
    pending: Mutex<Vec<Command>>,
    /// What a press does, by slot.
    on_press: Mutex<[Option<Box<dyn Fn() + Send>>; SLOTS]>,
}

fn hotkey() -> &'static Hotkey {
    static H: OnceLock<Hotkey> = OnceLock::new();
    H.get_or_init(|| {
        let (tx, rx) = channel::<isize>();
        std::thread::Builder::new()
            .name("rf-hotkey".into())
            .spawn(move || unsafe {
                let inst = GetModuleHandleW(None).unwrap_or_default();
                let class = w!("renandock.Hotkey");
                let wc = WNDCLASSW { lpfnWndProc: Some(wndproc), hInstance: inst.into(), lpszClassName: class, ..Default::default() };
                RegisterClassW(&wc);
                let hwnd = CreateWindowExW(WINDOW_EX_STYLE(WS_EX_TOOLWINDOW.0), class, w!(""), WS_POPUP, 0, 0, 0, 0, None, None, Some(inst.into()), None)
                    .map(|h| h.0 as isize)
                    .unwrap_or(0);
                let _ = tx.send(hwnd);
                let mut msg = MSG::default();
                while GetMessageW(&mut msg, None, 0, 0).as_bool() {
                    let _ = TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            })
            .expect("spawn hotkey thread");
        Hotkey { hwnd: rx.recv().unwrap_or(0), pending: Mutex::new(Vec::new()), on_press: Mutex::new(Default::default()) }
    })
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_HOTKEY if (ID..ID + SLOTS as i32).contains(&(wp.0 as i32)) => {
            if let Some(f) = hotkey().on_press.lock()[(wp.0 as i32 - ID) as usize].as_ref() {
                f();
            }
            LRESULT(0)
        }
        WM_SET => {
            // (taken out first: the lock is not held while the keys are registered)
            let commands = std::mem::take(&mut *hotkey().pending.lock());
            for (slot, keys, reply) in commands {
                let id = ID + slot as i32;
                unsafe {
                    let _ = UnregisterHotKey(Some(hwnd), id);
                }
                let r = match keys {
                    None => Ok(()),
                    Some((mods, vk)) => unsafe { RegisterHotKey(Some(hwnd), id, mods | MOD_NOREPEAT, vk) }.map_err(|_| HotkeyError::Taken),
                };
                let _ = reply.send(r);
            }
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wp, lp) },
    }
}

/// Where a press of the quick search's shortcut goes (called on the hotkey thread; the newest caller wins).
pub fn set_handler(f: impl Fn() + Send + 'static) {
    set_handler_for(SLOT_QUICK, f);
}

/// [`set_handler`] for another slot. A slot that does not exist is ignored. The handler runs with the handlers' lock held: it must not
/// call `set_handler*`.
pub fn set_handler_for(slot: usize, f: impl Fn() + Send + 'static) {
    if let Some(h) = hotkey().on_press.lock().get_mut(slot) {
        *h = Some(Box::new(f));
    }
}

/// Makes `keys` (GPUI's syntax, as the shortcut editor records it: "alt-space",
/// "ctrl-shift-k") the hotkey, or drops it (`None`). Waits for the answer: `Taken` when another
/// app holds the shortcut.
pub fn set(keys: Option<&str>) -> Result<(), HotkeyError> {
    set_for(SLOT_QUICK, keys)
}

/// Whether `keys` could be a hotkey now: registered and given back at once, so it tells `Taken` for a shortcut another app (or another
/// slot of this process) holds. A shortcut a slot of this very process holds is `Taken` too.
pub fn probe(keys: &str) -> Result<(), HotkeyError> {
    let r = set_for(SLOT_PROBE, Some(keys));
    let _ = set_for(SLOT_PROBE, None);
    r
}

/// [`set`] for another slot (`SLOT_*`); each slot holds one shortcut. A slot that does not exist is `Invalid`.
pub fn set_for(slot: usize, keys: Option<&str>) -> Result<(), HotkeyError> {
    if slot >= SLOTS {
        return Err(HotkeyError::Invalid);
    }
    let parsed = match keys {
        None => None,
        Some(k) => Some(parse(k).ok_or(HotkeyError::Invalid)?),
    };
    let h = hotkey();
    if h.hwnd == 0 {
        return Err(HotkeyError::Taken);
    }
    let (tx, rx) = channel();
    h.pending.lock().push((slot, parsed, tx));
    unsafe {
        let _ = PostMessageW(Some(HWND(h.hwnd as *mut _)), WM_SET, WPARAM(0), LPARAM(0));
    }
    rx.recv_timeout(std::time::Duration::from_secs(2)).unwrap_or(Err(HotkeyError::Taken))
}

/// "alt-space" → (MOD_ALT, VK_SPACE). A modifier is required (a bare key would be taken from
/// every app).
pub fn parse(keys: &str) -> Option<(HOT_KEY_MODIFIERS, u32)> {
    let keys = keys.trim().to_ascii_lowercase();
    let (mods_part, key) = match keys.strip_suffix("--") {
        Some(m) => (m.to_string(), "-".to_string()),
        None => match keys.rsplit_once('-') {
            Some((m, k)) => (m.to_string(), k.to_string()),
            None => (String::new(), keys.clone()),
        },
    };
    let mut mods = HOT_KEY_MODIFIERS(0);
    for m in mods_part.split('-').filter(|m| !m.is_empty()) {
        mods |= match m {
            "ctrl" => MOD_CONTROL,
            "alt" => MOD_ALT,
            "shift" => MOD_SHIFT,
            "win" => MOD_WIN,
            _ => return None,
        };
    }
    if mods.0 == 0 {
        return None;
    }
    let vk = match key.as_str() {
        "space" => 0x20,
        "enter" => 0x0D,
        "tab" => 0x09,
        "backspace" => 0x08,
        "escape" => return None,
        "home" => 0x24,
        "end" => 0x23,
        "pageup" => 0x21,
        "pagedown" => 0x22,
        "insert" => 0x2D,
        "delete" => 0x2E,
        "left" => 0x25,
        "up" => 0x26,
        "right" => 0x27,
        "down" => 0x28,
        k if k.len() >= 2 && k.starts_with('f') && k[1..].parse::<u32>().is_ok_and(|n| (1..=24).contains(&n)) => 0x6F + k[1..].parse::<u32>().ok()?,
        k if k.chars().count() == 1 => {
            let c = k.chars().next()?;
            if c.is_ascii_alphanumeric() {
                c.to_ascii_uppercase() as u32
            } else {
                // a punctuation key: where it sits on the current keyboard layout
                let r = unsafe { VkKeyScanW(c as u16) };
                if r == -1 {
                    return None;
                }
                (r & 0xFF) as u32
            }
        }
        _ => return None,
    };
    Some((mods, vk))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_shortcuts() {
        assert_eq!(parse("alt-space"), Some((MOD_ALT, 0x20)));
        assert_eq!(parse("ctrl-shift-k"), Some((MOD_CONTROL | MOD_SHIFT, 0x4B)));
        assert_eq!(parse("win-alt-f5"), Some((MOD_WIN | MOD_ALT, 0x74)));
        assert_eq!(parse("ctrl-1"), Some((MOD_CONTROL, 0x31)));
        // no modifier, or not a key
        assert_eq!(parse("space"), None);
        assert_eq!(parse("ctrl-nothing"), None);
        assert_eq!(parse("ctrl-escape"), None);
    }

    /// Registers a shortcut nobody uses, then takes it back (no key is pressed).
    #[test]
    fn registers_and_drops() {
        assert_eq!(set(Some("ctrl-alt-shift-f23")), Ok(()));
        assert_eq!(set(None), Ok(()));
        assert_eq!(set(Some("space")), Err(HotkeyError::Invalid));
    }

    /// Two slots hold two shortcuts; one that is held is taken for the other slots and the probe, and is free once let go.
    #[test]
    fn slots_are_independent() {
        assert_eq!(set_for(SLOT_NOTIF_OPEN, Some("ctrl-alt-shift-f22")), Ok(()));
        assert_eq!(set_for(SLOT_NOTIF_DISMISS, Some("ctrl-alt-shift-f21")), Ok(()));
        assert_eq!(set_for(SLOT_NOTIF_DISMISS, Some("ctrl-alt-shift-f22")), Err(HotkeyError::Taken));
        assert_eq!(probe("ctrl-alt-shift-f22"), Err(HotkeyError::Taken));
        assert_eq!(probe("ctrl-alt-shift-f20"), Ok(()));
        assert_eq!(probe("f20"), Err(HotkeyError::Invalid));
        assert_eq!(set_for(SLOT_NOTIF_OPEN, None), Ok(()));
        assert_eq!(set_for(SLOT_NOTIF_DISMISS, None), Ok(()));
        assert_eq!(set_for(SLOTS, None), Err(HotkeyError::Invalid));
    }
}
