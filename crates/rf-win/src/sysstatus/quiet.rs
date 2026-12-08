//! Windows' "Do not disturb" (Windows 10: Focus assist), switched from the dock's own buttons without opening Settings.
//!
//! Microsoft publishes no switch a program may press for it. Windows' own Quick Settings and Settings page go through the
//! `QuietHoursSettings` class, a local service (out of process) that every Windows since 10 has; its interface is not in any header,
//! so it is declared here with only the two methods used (the profile the user chose: read and write). The profile is a string
//! the service allocates with `CoTaskMemAlloc` (not a BSTR, not an HSTRING).
//!
//! * "Unrestricted": off. "PriorityOnly": on (what Windows 11's "Do not disturb" sets). "AlarmsOnly": on too (Windows 10's
//!   strictest Focus assist), never set from here.
//! * Reading and writing are blocking calls into another process: always on a worker thread (MTA of its own), never the UI thread.
//! * The last answer is kept ([`cached`]) so the buttons draw without asking; a Windows without the class answers `None` and the
//!   callers fall back to opening Settings' page.

use std::sync::atomic::{AtomicU8, Ordering};

use windows::Win32::System::Com::{CLSCTX_LOCAL_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize};
use windows::core::{GUID, HRESULT, PCWSTR, PWSTR};

#[windows::core::interface("6bff4732-81ec-4ffb-ae67-b6c1bc29631f")]
unsafe trait IQuietHoursSettings: windows::core::IUnknown {
    fn get_UserSelectedProfile(&self, profile: *mut PWSTR) -> HRESULT;
    fn put_UserSelectedProfile(&self, profile: PCWSTR) -> HRESULT;
}

/// `QuietHoursSettings`, the service's class.
const QUIET_HOURS_SETTINGS: GUID = GUID::from_u128(0xf53321fa_34f8_4b7f_b9a3_361877cb94cf);

const OFF: &str = "Microsoft.QuietHoursProfile.Unrestricted";
const ON: &str = "Microsoft.QuietHoursProfile.PriorityOnly";

/// What the last read or write found: 0 not known (never read, or the class is missing), 1 off, 2 on.
static STATE: AtomicU8 = AtomicU8::new(0);

fn keep(v: Option<bool>) {
    STATE.store(match v {
        None => 0,
        Some(false) => 1,
        Some(true) => 2,
    }, Ordering::Relaxed);
}

/// The last known state, without asking Windows (`None`: not read yet, or Windows has no such switch for us).
pub fn cached() -> Option<bool> {
    match STATE.load(Ordering::Relaxed) {
        1 => Some(false),
        2 => Some(true),
        _ => None,
    }
}

/// Whether a profile string means "do not disturb" is on (anything but unrestricted).
pub fn profile_is_on(profile: &str) -> bool {
    !profile.eq_ignore_ascii_case(OFF)
}

/// Runs `f` on the calling thread inside an MTA of its own (the thread is a worker's: never the UI thread).
fn in_mta<T>(f: impl FnOnce() -> windows::core::Result<T>) -> windows::core::Result<T> {
    let init = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
    let out = f();
    if init.is_ok() {
        unsafe { CoUninitialize() };
    }
    out
}

fn service() -> windows::core::Result<IQuietHoursSettings> {
    unsafe { CoCreateInstance(&QUIET_HOURS_SETTINGS, None, CLSCTX_LOCAL_SERVER) }
}

/// Asks Windows now (blocking: a worker thread) and keeps the answer.
pub fn read() -> Option<bool> {
    let got = in_mta(|| unsafe {
        let s = service()?;
        let mut p = PWSTR::null();
        s.get_UserSelectedProfile(&mut p).ok()?;
        if p.is_null() {
            return Err(windows::core::Error::empty());
        }
        let text = p.to_string().unwrap_or_default();
        CoTaskMemFree(Some(p.0 as *const _));
        Ok(profile_is_on(&text))
    });
    let v = match got {
        Ok(v) => Some(v),
        Err(e) => {
            log::debug!("quiet: the state could not be read: {e}");
            None
        }
    };
    keep(v);
    v
}

/// The user pressed a button: turns "do not disturb" on or off. Blocking (a worker thread). The state is kept before the call, so a
/// button drawn meanwhile is already lit; a write that fails is logged and the state is read again. Answers what Windows has after
/// it (`None`: Windows has no such switch for us).
pub fn write(on: bool) -> Option<bool> {
    keep(Some(on));
    let wrote = in_mta(|| unsafe {
        let profile = crate::wide::wide(if on { ON } else { OFF });
        service()?.put_UserSelectedProfile(PCWSTR(profile.as_ptr())).ok()
    });
    match wrote {
        Ok(()) => Some(on),
        Err(e) => {
            log::warn!("quiet: \"do not disturb\" was not switched {}: {e}", if on { "on" } else { "off" });
            read()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_unrestricted_is_off() {
        assert!(!profile_is_on(OFF));
        assert!(profile_is_on(ON));
        assert!(profile_is_on("Microsoft.QuietHoursProfile.AlarmsOnly"));
    }
}
