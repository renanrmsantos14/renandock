//! Drag and drop in the Start panel, and an app of the panel as a pin of the dock: the rules. Pure, except the few functions that say
//! they read the disk or ask the shell (and they are for a worker thread). The view that reads the mouse is
//! `rf-app/src/dock/start_drag.rs`.
//!
//! * CLICK OR DRAG ([`moved_enough`], [`ClickGate`]): a press that does not move more than the system's drag distance stays a click, and
//!   the release that ends a drag is not one. The only thing the panel lets go out is a recent file (a real file drag, so that it can be
//!   dropped into any program, a folder window or the desktop; the target decides what a drop means and nothing here moves a file).
//! * AN APP AS A PIN OF THE DOCK ([`dock_pin_of`], [`add_to_dock`], [`localized`]): "Dock'a sabitle" in the detail pane. A packaged app
//!   is its AppUserModelID; a classic app is its Start-menu shortcut ([`shortcut_of`]) when it has one.

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use super::model::{DockApp, IconSource, Launch, PinnedApp, looks_packaged};
use super::ownpins::{OwnPin, PinFile};
use crate::apps::App;

// ---------------------------------------------------------------- click or drag

/// How far the pointer must move from the press before it is a drag: Windows' own drag distance (`SM_CXDRAG`, `SM_CYDRAG`, 4 px by
/// default, in device px), at least 1.
pub fn drag_distance() -> (i32, i32) {
    use windows::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, SM_CXDRAG, SM_CYDRAG};
    let (x, y) = unsafe { (GetSystemMetrics(SM_CXDRAG), GetSystemMetrics(SM_CYDRAG)) };
    (x.max(1), y.max(1))
}

/// Whether a press that has moved by (`dx`, `dy`) is a drag and not a click. `limit` is the drag distance in the same unit as the
/// movement. MORE than the distance in either direction, as Windows' own rectangle around the press is meant.
pub fn moved_enough(dx: f32, dy: f32, limit: (f32, f32)) -> bool {
    dx.abs() > limit.0 || dy.abs() > limit.1
}

/// Whether the click that follows a press may do its work. The release that ends a drag is also a click on whatever lies under it and
/// must do nothing; a new press forgets the last drag's silenced click, so that the next real click works.
#[derive(Clone, Copy, Debug, Default)]
pub struct ClickGate {
    silenced: bool,
}

impl ClickGate {
    /// A drag ended (dropped, cancelled or handed over): the release that comes is not a click.
    pub fn drag_ended(&mut self) {
        self.silenced = true;
    }

    /// A new primary press.
    pub fn pressed(&mut self) {
        self.silenced = false;
    }

    /// A click arrived: whether it may act. A silenced click is used up by this call.
    pub fn allow(&mut self) -> bool {
        !std::mem::take(&mut self.silenced)
    }
}

// ---------------------------------------------------------------- the app's shortcut file in the Start menu

/// The folders of the Start menu's programs: the all-users one and the user's own.
pub fn start_menu_dirs() -> Vec<PathBuf> {
    ["ProgramData", "APPDATA"].iter().filter_map(std::env::var_os).map(|d| PathBuf::from(d).join(r"Microsoft\Windows\Start Menu\Programs")).collect()
}

/// A shortcut file of the Start menu and the name Windows shows for it when that is not its file name (a folder's `desktop.ini` can give
/// its shortcuts other names, in the user's language: the file `Notepad.lnk` is shown as "Not Defteri").
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Listed {
    pub path: PathBuf,
    pub shown: Option<String>,
}

fn fold(s: &str) -> String {
    s.trim().to_lowercase()
}

/// The shortcut that stands for the app named `name`: the file name without `.lnk`, or the name Windows shows for it, compared without
/// regard to case; the last one of `files` that has that name (the user's own folder is listed after the all-users one and wins). `None`
/// when there is none.
pub fn pick_shortcut(files: &[Listed], name: &str) -> Option<PathBuf> {
    let want = fold(name);
    if want.is_empty() {
        return None;
    }
    files
        .iter()
        .rev()
        .find(|f| f.path.file_stem().is_some_and(|s| fold(&s.to_string_lossy()) == want) || f.shown.as_deref().is_some_and(|n| fold(n) == want))
        .map(|f| f.path.clone())
}

/// The `file=value` lines of the `[LocalizedFileNames]` section of a folder's `desktop.ini`: the shortcut's file name (as written) and
/// the name it is shown as, either plain text or a resource reference (`@%SystemRoot%\system32\shell32.dll,-22042`) that `resolve` turns
/// into text. Names `resolve` cannot give are left out.
pub fn localized_names(ini: &str, resolve: impl Fn(&str) -> Option<String>) -> Vec<(String, String)> {
    let mut in_section = false;
    let mut out = Vec::new();
    for line in ini.lines().map(str::trim) {
        if line.starts_with('[') {
            in_section = line.eq_ignore_ascii_case("[LocalizedFileNames]");
            continue;
        }
        if !in_section {
            continue;
        }
        let Some((file, value)) = line.split_once('=') else { continue };
        let (file, value) = (file.trim(), value.trim());
        if file.is_empty() || value.is_empty() {
            continue;
        }
        let shown = if value.starts_with('@') { resolve(value) } else { Some(value.to_string()) };
        if let Some(shown) = shown.filter(|s| !s.trim().is_empty()) {
            out.push((file.to_string(), shown));
        }
    }
    out
}

/// A `desktop.ini` as text: Windows writes them in UTF-16 with a byte order mark, older ones in an ANSI code page (read as UTF-8, which is
/// right for the section names and the plain ASCII file names the names are looked up by).
fn ini_text(bytes: &[u8]) -> String {
    if let [0xFF, 0xFE, rest @ ..] = bytes {
        let units: Vec<u16> = rest.as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes(*c)).collect();
        return String::from_utf16_lossy(&units);
    }
    String::from_utf8_lossy(bytes).into_owned()
}

/// A resource string reference (`@file,-id`) as text, by the shell's own loader. No COM, any thread.
fn resolve_resource(reference: &str) -> Option<String> {
    use windows::Win32::UI::Shell::SHLoadIndirectString;
    use windows::core::PCWSTR;
    let from = crate::wide::wide(reference);
    let mut buf = [0u16; 260];
    unsafe { SHLoadIndirectString(PCWSTR(from.as_ptr()), &mut buf, None).ok()? };
    Some(crate::wide::from_wide(&buf)).filter(|s| !s.is_empty())
}

fn collect_shortcuts(dir: &Path, depth: u32, out: &mut Vec<Listed>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    let mut here: Vec<Listed> = Vec::new();
    for e in rd.flatten() {
        let p = e.path();
        match e.file_type() {
            Ok(t) if t.is_dir() && depth > 0 => collect_shortcuts(&p, depth - 1, out),
            Ok(t) if t.is_file() && p.extension().is_some_and(|x| x.eq_ignore_ascii_case("lnk")) => here.push(Listed { path: p, shown: None }),
            _ => {}
        }
    }
    // the names this folder's desktop.ini gives its shortcuts (read only when the folder has shortcuts)
    if !here.is_empty()
        && let Ok(bytes) = std::fs::read(dir.join("desktop.ini"))
    {
        let names = localized_names(&ini_text(&bytes), resolve_resource);
        for l in &mut here {
            let file = l.path.file_name().map(|n| n.to_string_lossy().to_lowercase());
            l.shown = names.iter().find(|(f, _)| Some(f.to_lowercase()) == file).map(|(_, s)| s.clone());
        }
    }
    out.extend(here);
}

/// How long the list of the Start menu's shortcuts is kept: it changes only when something is installed.
const SHORTCUTS_KEPT: Duration = Duration::from_secs(60);

/// The shortcut files of the Start menu (nothing is opened or resolved), kept for a minute. Reads the disk: a worker thread.
fn shortcut_files() -> Vec<Listed> {
    static CACHE: Mutex<Option<(Instant, Vec<Listed>)>> = Mutex::new(None);
    let mut c = CACHE.lock().unwrap_or_else(|p| p.into_inner());
    if let Some((at, v)) = c.as_ref()
        && at.elapsed() < SHORTCUTS_KEPT
    {
        return v.clone();
    }
    let mut out = Vec::new();
    for d in start_menu_dirs() {
        collect_shortcuts(&d, 4, &mut out);
    }
    *c = Some((Instant::now(), out.clone()));
    out
}

/// The Start-menu shortcut of an app, if it has one. A packaged app has none (it is started by its AppUserModelID, there is no file to
/// hand to a folder or the desktop), and a classic app whose shortcut cannot be found by its name has none either: such an app can be
/// dropped on the dock only. Reads the disk: a worker thread.
pub fn shortcut_of(app: &App) -> Option<PathBuf> {
    if looks_packaged(&app.id) {
        return None;
    }
    pick_shortcut(&shortcut_files(), &app.name)
}

// ---------------------------------------------------------------- an app on the dock

/// What the dock keeps for an app of the Start panel that is dropped on it. A packaged app is its AppUserModelID; a classic app is its
/// Start-menu shortcut when it has one (read on the shell thread), else its program as the shell names it. `None` when nothing can start
/// it again (a pin that does nothing is no pin). Blocks (COM, the shell): a worker thread.
pub fn dock_pin_of(app: &App, shortcut: Option<&Path>) -> Option<PinnedApp> {
    if looks_packaged(&app.id) {
        return Some(PinnedApp {
            name: app.name.clone(),
            aumid: Some(app.id.to_lowercase()),
            exe: None,
            launch: Launch::Packaged(app.id.clone()),
            icon: IconSource::Packaged(app.id.clone()),
        });
    }
    if let Some(link) = shortcut {
        let (link, name) = (link.to_path_buf(), app.name.clone());
        if let Some(p) = crate::sta::call(Duration::from_secs(15), move || super::pins::pinned_from_shortcut(&link, &name)).flatten() {
            return Some(p);
        }
    }
    let target = super::startapps::location(app).filter(|t| t.extension().is_some_and(|e| e.eq_ignore_ascii_case("exe")) && t.is_file())?;
    Some(PinnedApp {
        name: app.name.clone(),
        aumid: None,
        exe: Some(target.to_string_lossy().to_lowercase()),
        launch: Launch::Exe { path: target.clone(), args: String::new() },
        icon: IconSource::File(target),
    })
}

/// The dock app the pin file's own matching rules (`PinFile::find`: the AppUserModelID, the program, the program the pin starts) are
/// asked about, so that "already on the dock" means what it means for the dock's menu.
fn as_dock_app(p: &PinnedApp) -> DockApp {
    DockApp {
        key: p.aumid.clone().or_else(|| p.exe.clone()).unwrap_or_default(),
        name: p.name.clone(),
        pinned: false,
        launch: Some(p.launch.clone()),
        icon: p.icon.clone(),
        windows: Vec::new(),
        active: false,
    }
}

/// Whether the dock's own list has this app already.
pub fn already_on_dock(file: &PinFile, p: &PinnedApp) -> bool {
    // (an app with no identity at all cannot be told from another: it is not added)
    let app = as_dock_app(p);
    app.key.is_empty() || file.is_pinned(&app)
}

/// Adds the app to the end of the dock's list unless it is on it. `keep` is given the pin (the caller copies the shortcut into the
/// dock's own folder there, so that the pin does not depend on the Start menu's file) and returns what is stored. False: nothing changed.
pub fn add_to_dock(file: &mut PinFile, p: &PinnedApp, keep: impl FnOnce(PinnedApp) -> PinnedApp) -> bool {
    if already_on_dock(file, p) {
        return false;
    }
    file.pins.push(OwnPin::from_pinned(&keep(p.clone())));
    true
}

/// Copies a shortcut into `dir` under its own name, or under a free one (`Name (2).lnk`) when that name is taken: a copy never replaces
/// a file that is there (it may be another pin's own shortcut). `None` when it cannot be copied.
pub fn copy_link_unique(from: &Path, dir: &Path) -> Option<PathBuf> {
    let stem = from.file_stem()?.to_string_lossy().into_owned();
    let ext = from.extension().map(|e| e.to_string_lossy().into_owned()).unwrap_or_else(|| "lnk".into());
    std::fs::create_dir_all(dir).ok()?;
    for n in 1..100 {
        let name = if n == 1 { format!("{stem}.{ext}") } else { format!("{stem} ({n}).{ext}") };
        let to = dir.join(name);
        if to.exists() {
            continue;
        }
        return std::fs::copy(from, &to).ok().map(|_| to);
    }
    None
}

/// The pin with its shortcut copied into `dir` (the dock's own folder), so that the dock's pin does not depend on a file the Start menu
/// owns. A pin that is not a shortcut, or whose copy fails, is returned as it was (it still works, it stays tied to the original).
pub fn localized(p: PinnedApp, dir: &Path) -> PinnedApp {
    match &p.launch {
        Launch::Link(original) => match copy_link_unique(original, dir) {
            Some(own) => PinnedApp { launch: Launch::Link(own), ..p },
            None => p,
        },
        _ => p,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn listed(path: &str, shown: Option<&str>) -> Listed {
        Listed { path: PathBuf::from(path), shown: shown.map(str::to_string) }
    }

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("rf-startdrag-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn pinned(name: &str, aumid: Option<&str>, exe: Option<&str>, launch: Launch) -> PinnedApp {
        PinnedApp { name: name.into(), aumid: aumid.map(str::to_lowercase), exe: exe.map(str::to_lowercase), launch, icon: IconSource::File(PathBuf::from("x.exe")) }
    }

    #[test]
    fn a_press_is_a_click_until_it_has_moved_more_than_the_drag_distance() {
        let limit = (4.0, 4.0);
        assert!(!moved_enough(0.0, 0.0, limit));
        assert!(!moved_enough(4.0, -4.0, limit), "exactly the distance is still a click");
        assert!(moved_enough(4.5, 0.0, limit));
        assert!(moved_enough(0.0, -5.0, limit));
        assert!(moved_enough(-9.0, 9.0, limit));
        // the system's own distance is a few pixels, never 0
        let (x, y) = drag_distance();
        assert!(x >= 1 && y >= 1 && x < 100 && y < 100);
    }


    #[test]
    fn the_click_that_ends_a_drag_does_nothing_and_the_next_one_works() {
        let mut g = ClickGate::default();
        assert!(g.allow(), "an ordinary click");
        g.drag_ended();
        assert!(!g.allow(), "the release of a drag");
        assert!(g.allow(), "the silence is used up by one click");
        // a drag ends, then a new press comes before any click was asked: the new press's click works
        g.drag_ended();
        g.pressed();
        assert!(g.allow());
    }


    #[test]
    fn a_shortcut_is_found_by_the_apps_name_without_regard_to_case_and_the_users_own_wins() {
        let files = vec![
            listed(r"C:\ProgramData\Microsoft\Windows\Start Menu\Programs\Paint.lnk", None),
            listed(r"C:\ProgramData\Microsoft\Windows\Start Menu\Programs\Accessories\Notepad.lnk", Some("Not Defteri")),
            listed(r"C:\Users\u\AppData\Roaming\Microsoft\Windows\Start Menu\Programs\PAINT.LNK", None),
            listed(r"C:\ProgramData\Microsoft\Windows\Start Menu\Programs\Işık Ayarları.lnk", None),
        ];
        let at = |i: usize| Some(files[i].path.clone());
        assert_eq!(pick_shortcut(&files, "paint"), at(2), "the later (the user's own) folder wins");
        assert_eq!(pick_shortcut(&files, "Notepad"), at(1), "by the file name");
        assert_eq!(pick_shortcut(&files, "Not Defteri"), at(1), "by the name Windows shows for it");
        assert_eq!(pick_shortcut(&files, "  not defteri "), at(1));
        assert_eq!(pick_shortcut(&files, "Işık Ayarları"), at(3));
        assert_eq!(pick_shortcut(&files, "Calculator"), None);
        assert_eq!(pick_shortcut(&files, ""), None);
        assert_eq!(pick_shortcut(&[], "Paint"), None);
    }


    #[test]
    fn the_names_a_folder_gives_its_shortcuts_are_read_from_its_desktop_ini() {
        let ini = "[.ShellClassInfo]\r\nLocalizedResourceName=@x.dll,-1\r\n\r\n[LocalizedFileNames]\r\nNotepad.lnk=@%SystemRoot%\\system32\\shell32.dll,-22042\r\nPaint.lnk=Boyama\r\nBroken.lnk=@nothing,-1\r\n=empty\r\nNoValue.lnk=\r\n\r\n[Other]\r\nX.lnk=Not this one\r\n";
        let resolve = |r: &str| (r == "@%SystemRoot%\\system32\\shell32.dll,-22042").then(|| "Not Defteri".to_string());
        let got = localized_names(ini, resolve);
        assert_eq!(got, vec![("Notepad.lnk".to_string(), "Not Defteri".to_string()), ("Paint.lnk".to_string(), "Boyama".to_string())]);
        assert!(localized_names("no sections at all", resolve).is_empty());
        // Windows writes the file in UTF-16 with a byte order mark
        let mut bytes = vec![0xFF, 0xFE];
        for u in "[LocalizedFileNames]\r\nA.lnk=Işık\r\n".encode_utf16() {
            bytes.extend(u.to_le_bytes());
        }
        assert_eq!(localized_names(&ini_text(&bytes), resolve), vec![("A.lnk".to_string(), "Işık".to_string())]);
        assert_eq!(ini_text(b"[LocalizedFileNames]"), "[LocalizedFileNames]");
    }


    #[test]
    fn a_resource_name_is_loaded_from_windows_own_files() {
        // a reference into Windows' own resources gives some text; a reference to nothing gives none
        assert!(resolve_resource("@%SystemRoot%\\system32\\shell32.dll,-22042").is_some());
        assert!(resolve_resource("@nothing-here.dll,-1").is_none());
    }


    #[test]
    fn a_packaged_app_has_no_shortcut_to_drag_and_a_classic_one_may() {
        let store = App { name: "Calculator".into(), id: "Microsoft.WindowsCalculator_8wekyb3d8bbwe!App".into() };
        assert_eq!(shortcut_of(&store), None, "no folder is even looked at for a package");
        let classic = App { name: "Zzz-no-such-app-1f3a9".into(), id: r"{1AC14E77-02E7-4E5D-B744-2EB1AE5198B7}\notepad.exe".into() };
        assert_eq!(shortcut_of(&classic), None, "nothing in the Start menu has this name");
    }


    #[test]
    fn an_app_already_on_the_dock_is_not_added_again_and_a_new_one_goes_to_the_end() {
        let chrome_from_taskbar = pinned("Chrome", None, Some(r"C:\a\chrome.exe"), Launch::Link(PathBuf::from(r"C:\cfg\dock-pins\Chrome.lnk")));
        let store = pinned("Hesap", Some("Microsoft.WindowsCalculator_8wekyb3d8bbwe!App"), None, Launch::Packaged("Microsoft.WindowsCalculator_8wekyb3d8bbwe!App".into()));
        let mut file = PinFile::default();
        file.seed(&[chrome_from_taskbar, store]);
        // the same program through the Start menu's shortcut: found by the program
        let chrome_start = pinned("Google Chrome", None, Some(r"C:\a\Chrome.exe"), Launch::Link(PathBuf::from(r"C:\ProgramData\Start Menu\Programs\Google Chrome.lnk")));
        assert!(already_on_dock(&file, &chrome_start));
        assert!(!add_to_dock(&mut file, &chrome_start, |p| p));
        // the same package, other letter case
        let store_again = pinned("Calculator", Some("microsoft.windowscalculator_8wekyb3d8bbwe!app"), None, Launch::Packaged("microsoft.windowscalculator_8wekyb3d8bbwe!app".into()));
        assert!(!add_to_dock(&mut file, &store_again, |p| p));
        assert_eq!(file.pins.len(), 2);
        // something new goes to the end, through `keep`
        let paint = pinned("Paint", None, Some(r"C:\w\mspaint.exe"), Launch::Link(PathBuf::from(r"C:\ProgramData\Start Menu\Programs\Paint.lnk")));
        assert!(add_to_dock(&mut file, &paint, |mut p| {
            p.launch = Launch::Link(PathBuf::from(r"C:\cfg\dock-pins\Paint.lnk"));
            p
        }));
        assert_eq!(file.pins.len(), 3);
        assert_eq!(file.pins[2].name, "Paint");
        assert_eq!(file.pins[2].exe.as_deref(), Some(r"c:\w\mspaint.exe"));
        assert_eq!(file.pins[2].to_pinned().launch, Launch::Link(PathBuf::from(r"C:\cfg\dock-pins\Paint.lnk")), "the stored pin is what `keep` made");
        // and once it is there it is there
        assert!(!add_to_dock(&mut file, &paint, |p| p));
        assert_eq!(file.pins.len(), 3);
    }


    #[test]
    fn a_pin_with_no_identity_is_not_added() {
        let nameless = pinned("???", None, None, Launch::Exe { path: PathBuf::new(), args: String::new() });
        let mut file = PinFile::default();
        assert!(!add_to_dock(&mut file, &nameless, |p| p));
        assert!(file.pins.is_empty());
    }


    #[test]
    fn a_packaged_app_becomes_a_package_pin_without_asking_the_shell() {
        let app = App { name: "Hesap Makinesi".into(), id: "Microsoft.WindowsCalculator_8wekyb3d8bbwe!App".into() };
        let p = dock_pin_of(&app, None).unwrap();
        assert_eq!(p.aumid.as_deref(), Some("microsoft.windowscalculator_8wekyb3d8bbwe!app"));
        assert_eq!(p.launch, Launch::Packaged(app.id.clone()));
        assert_eq!(p.icon, IconSource::Packaged(app.id));
        assert!(p.exe.is_none());
    }


    #[test]
    fn a_copy_for_the_dock_never_takes_the_place_of_a_file_that_is_there() {
        let dir = tmp("unique");
        let from = dir.join("Start Paint.lnk");
        std::fs::write(&from, b"new").unwrap();
        let own = dir.join("dock-pins");
        std::fs::create_dir_all(&own).unwrap();
        std::fs::write(own.join("Start Paint.lnk"), b"taskbar's own copy").unwrap();
        let got = copy_link_unique(&from, &own).unwrap();
        assert_eq!(got.file_name().unwrap(), "Start Paint (2).lnk");
        assert_eq!(std::fs::read(own.join("Start Paint.lnk")).unwrap(), b"taskbar's own copy", "the one that was there is untouched");
        assert_eq!(std::fs::read(&got).unwrap(), b"new");
        let again = copy_link_unique(&from, &own).unwrap();
        assert_eq!(again.file_name().unwrap(), "Start Paint (3).lnk");
        assert!(copy_link_unique(&dir.join("missing.lnk"), &own).is_none());
        // the pin follows its copy; a program pin, a package pin and a pin whose copy fails are left as they are
        let link_pin = pinned("Paint", None, Some("c:\\w\\mspaint.exe"), Launch::Link(from.clone()));
        let kept = localized(link_pin.clone(), &own);
        assert_eq!(kept.launch, Launch::Link(own.join("Start Paint (4).lnk")));
        assert_eq!(kept.exe, link_pin.exe);
        let exe_pin = pinned("Exe", None, Some("c:\\w\\x.exe"), Launch::Exe { path: PathBuf::from("c:\\w\\x.exe"), args: String::new() });
        assert_eq!(localized(exe_pin.clone(), &own), exe_pin);
        let gone = pinned("Gone", None, Some("c:\\w\\g.exe"), Launch::Link(dir.join("missing.lnk")));
        assert_eq!(localized(gone.clone(), &own), gone);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
}
