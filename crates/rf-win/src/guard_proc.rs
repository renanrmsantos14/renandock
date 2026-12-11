//! Starting the taskbar guard where the host's end cannot take it along.
//!
//! The guard exists to show the Windows taskbar again when the dock host dies. A guard started as the host's child dies together
//! with it in two common ways: a job object closed with kill-on-close (left by the breakaway flag only when the job allows it),
//! and a "kill the process tree" (`taskkill /T`, a tool ending everything it started), which follows the parent process id and
//! does not care about jobs. Seen on 11/12/2026: both ended at once, nobody showed the taskbar, and the screen was left with no
//! dock and no taskbar.
//!
//! So the guard is first started with the shell (Explorer) as its parent (`PROC_THREAD_ATTRIBUTE_PARENT_PROCESS`): it is then
//! not in the host's tree, and it takes the job of Explorer, not the host's. When that cannot be done (no shell, an elevated
//! host whose guard would get Explorer's lower token, access refused) the caller falls back to an ordinary child.

use std::ffi::{OsStr, c_void};
use std::os::windows::ffi::OsStrExt;
use std::os::windows::io::IntoRawHandle;
use std::path::Path;
use std::process::Child;

use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::Security::{GetTokenInformation, TOKEN_ELEVATION, TOKEN_QUERY, TokenElevation};
use windows::Win32::System::Threading::{
    CreateProcessW, DeleteProcThreadAttributeList, EXTENDED_STARTUPINFO_PRESENT, GetCurrentProcess, InitializeProcThreadAttributeList,
    LPPROC_THREAD_ATTRIBUTE_LIST, OpenProcess, OpenProcessToken, PROC_THREAD_ATTRIBUTE_PARENT_PROCESS, PROCESS_CREATE_PROCESS,
    PROCESS_CREATION_FLAGS, PROCESS_INFORMATION, STARTUPINFOEXW, TerminateProcess, UpdateProcThreadAttribute, WaitForSingleObject,
};
use windows::Win32::UI::WindowsAndMessaging::{GetShellWindow, GetWindowThreadProcessId};
use windows::core::{PCWSTR, PWSTR};

const WAIT_TIMEOUT: u32 = 0x102;

/// A started guard: the process handle, ours alone, closed when dropped (which does not end the process). Kept as a number so the
/// owner stays `Send` (the hiding world moves to its own thread).
pub(crate) struct GuardProc(isize);

impl GuardProc {
    fn h(&self) -> HANDLE {
        HANDLE(self.0 as *mut c_void)
    }

    pub(crate) fn running(&self) -> bool {
        // SAFETY: the handle is ours and open.
        unsafe { WaitForSingleObject(self.h(), 0) }.0 == WAIT_TIMEOUT
    }

    /// Ends the guard and waits (a short while) for it to be gone.
    pub(crate) fn kill(self) {
        // SAFETY: as above; a process that ended already makes TerminateProcess fail, which is fine.
        unsafe {
            let _ = TerminateProcess(self.h(), 1);
            let _ = WaitForSingleObject(self.h(), 5_000);
        }
    }
}

impl From<Child> for GuardProc {
    fn from(c: Child) -> GuardProc {
        GuardProc(c.into_raw_handle() as isize)
    }
}

impl Drop for GuardProc {
    fn drop(&mut self) {
        // SAFETY: the handle is ours and closed only here.
        unsafe {
            let _ = CloseHandle(self.h());
        }
    }
}

struct Owned(HANDLE);

impl Drop for Owned {
    fn drop(&mut self) {
        // SAFETY: the handle is ours and closed only here.
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

/// Whether this process runs elevated (as administrator). Unknown counts as elevated: then the guard is not moved under Explorer.
pub(crate) fn host_elevated() -> bool {
    // SAFETY: the pseudo handle of the current process needs no closing; the token handle is closed by `Owned`.
    unsafe {
        let mut token = HANDLE::default();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token).is_err() {
            return true;
        }
        let _token = Owned(token);
        let mut e = TOKEN_ELEVATION::default();
        let mut len = 0u32;
        let size = std::mem::size_of::<TOKEN_ELEVATION>() as u32;
        if GetTokenInformation(token, TokenElevation, Some(&mut e as *mut _ as *mut c_void), size, &mut len).is_err() {
            return true;
        }
        e.TokenIsElevated != 0
    }
}

/// Starts `exe args...` with no window, as a child of the shell's process instead of this one.
pub(crate) fn spawn_under_shell(exe: &Path, args: &[&OsStr], flags: u32) -> Result<GuardProc, String> {
    // SAFETY: every pointer handed out lives until the call that uses it returns; the attribute list is deleted on all paths.
    unsafe {
        let shell = GetShellWindow();
        if shell.0.is_null() {
            return Err("no shell window".into());
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(shell, Some(&mut pid));
        if pid == 0 {
            return Err("the shell window has no process".into());
        }
        let parent = Owned(OpenProcess(PROCESS_CREATE_PROCESS, false, pid).map_err(|e| format!("open the shell process: {e}"))?);

        let mut size = 0usize;
        // The first call only reports the size (and fails with "insufficient buffer").
        let _ = InitializeProcThreadAttributeList(None, 1, None, &mut size);
        if size == 0 {
            return Err("no size for the attribute list".into());
        }
        let mut buf = vec![0usize; size.div_ceil(std::mem::size_of::<usize>())];
        let list = LPPROC_THREAD_ATTRIBUTE_LIST(buf.as_mut_ptr() as *mut c_void);
        InitializeProcThreadAttributeList(Some(list), 1, None, &mut size).map_err(|e| format!("attribute list: {e}"))?;
        let parent_handle = parent.0;
        let set = UpdateProcThreadAttribute(
            list,
            0,
            PROC_THREAD_ATTRIBUTE_PARENT_PROCESS as usize,
            Some(&parent_handle as *const HANDLE as *const c_void),
            std::mem::size_of::<HANDLE>(),
            None,
            None,
        );
        if let Err(e) = set {
            DeleteProcThreadAttributeList(list);
            return Err(format!("parent attribute: {e}"));
        }

        let mut si = STARTUPINFOEXW::default();
        si.StartupInfo.cb = std::mem::size_of::<STARTUPINFOEXW>() as u32;
        si.lpAttributeList = list;
        let mut pi = PROCESS_INFORMATION::default();
        let app: Vec<u16> = exe.as_os_str().encode_wide().chain(std::iter::once(0)).collect();
        let mut line = command_line(exe.as_os_str(), args);
        let made = CreateProcessW(
            PCWSTR(app.as_ptr()),
            Some(PWSTR(line.as_mut_ptr())),
            None,
            None,
            false,
            PROCESS_CREATION_FLAGS(flags) | EXTENDED_STARTUPINFO_PRESENT,
            None,
            PCWSTR::null(),
            &si.StartupInfo,
            &mut pi,
        );
        DeleteProcThreadAttributeList(list);
        drop(buf);
        made.map_err(|e| format!("start under the shell: {e}"))?;
        let _ = CloseHandle(pi.hThread);
        Ok(GuardProc(pi.hProcess.0 as isize))
    }
}

/// The command line for `CreateProcessW`, NUL-terminated: each part quoted by the rules the C runtime reads it back with.
fn command_line(exe: &OsStr, args: &[&OsStr]) -> Vec<u16> {
    let mut out = Vec::new();
    for (i, part) in std::iter::once(exe).chain(args.iter().copied()).enumerate() {
        if i > 0 {
            out.push(b' ' as u16);
        }
        quote_into(&mut out, &part.encode_wide().collect::<Vec<u16>>());
    }
    out.push(0);
    out
}

fn quote_into(out: &mut Vec<u16>, arg: &[u16]) {
    const Q: u16 = b'"' as u16;
    const BS: u16 = b'\\' as u16;
    let plain = !arg.is_empty() && !arg.iter().any(|&c| c == b' ' as u16 || c == b'\t' as u16 || c == Q);
    if plain {
        out.extend_from_slice(arg);
        return;
    }
    out.push(Q);
    let mut slashes = 0usize;
    for &c in arg {
        if c == BS {
            slashes += 1;
            continue;
        }
        // backslashes before a quote are doubled, and the quote escaped; elsewhere they stand as they are
        let n = if c == Q { slashes * 2 + 1 } else { slashes };
        out.extend(std::iter::repeat_n(BS, n));
        out.push(c);
        slashes = 0;
    }
    // before the closing quote, too
    out.extend(std::iter::repeat_n(BS, slashes * 2));
    out.push(Q);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(parts: &[&str]) -> String {
        let os: Vec<&OsStr> = parts[1..].iter().map(OsStr::new).collect();
        let w = command_line(OsStr::new(parts[0]), &os);
        String::from_utf16(&w[..w.len() - 1]).unwrap()
    }

    #[test]
    fn plain_parts_are_left_alone_and_spaced() {
        assert_eq!(line(&["C:\\a\\g.exe", "--beside-guard", "42"]), "C:\\a\\g.exe --beside-guard 42");
    }

    #[test]
    fn a_path_with_spaces_is_quoted_and_a_trailing_backslash_does_not_eat_the_quote() {
        assert_eq!(line(&["C:\\Program Files\\g.exe", "C:\\Users\\Ana Paula\\"]), "\"C:\\Program Files\\g.exe\" \"C:\\Users\\Ana Paula\\\\\"");
    }

    #[test]
    fn quotes_and_empty_parts_survive() {
        assert_eq!(line(&["g", "a\"b", ""]), "g \"a\\\"b\" \"\"");
        assert_eq!(line(&["g", "x y\\\"z"]), "g \"x y\\\\\\\"z\"");
    }
}
