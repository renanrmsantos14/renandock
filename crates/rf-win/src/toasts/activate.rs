//! Opening a notification where it points (its conversation, its mail) and pressing its buttons, as Windows' own pop-up would.
//!
//! WHAT IS TRIED, in order, each falling to the next on any failure ([`steps`]):
//! 1. `activationType="protocol"`: the `launch` is a URI, opened with `ShellExecuteEx` when [`safe_uri`] lets it through.
//! 2. The app's COM activator (desktop apps that register one): its `ToastActivatorCLSID` ([`find_activator`]) and
//!    `INotificationActivationCallback::Activate(aumid, launch, no input, 0)` on a local server, exactly what Windows calls.
//! 3. The app started by its AUMID, as before (`startapps::launch`).
//!
//! The buttons a card may show are [`buttons`]: a protocol button, or a foreground/background one when the app has an activator; never
//! a reply (an `<input>` or `hint-inputId`), a `system` action (Windows' own snooze and dismiss) or a button without a label.
//!
//! UNTRUSTED INPUT: the `launch`, the buttons' `arguments` and even the AUMID come from another program. A URI must name its scheme and
//! cannot be a file, a drive path, a share or a script ([`safe_uri`]); a CLSID must be a well-formed GUID ([`parse_guid`]) and is only
//! given to `CoCreateInstance` (no path from the registry is ever run); an AUMID with a backslash never reaches a registry path.
//! Nothing of a notification (`launch`, `arguments`, URI) is logged: only the AUMID, the step and the error code.
//!
//! THREADS: [`open`] and [`press`] return at once; the work runs on a thread of its own (a slow `Activate` holds that thread only).
//! The CLSID found for an AUMID is kept in memory ([`known_activator`] reads it without blocking).

use std::collections::HashMap;
use std::sync::OnceLock;

use parking_lot::Mutex;

use super::store::Rich;
use crate::apps::App;

/// The longest URI opened.
pub const MAX_URI: usize = 2048;
/// The longest argument handed to an activator.
const MAX_ARGS: usize = 16 * 1024;
/// The most buttons a card shows.
pub const MAX_BUTTONS: usize = 3;

/// Schemes never opened, whatever the rest of the URI: files, scripts, inline data, shell namespaces.
const REFUSED: &[&str] = &["file", "javascript", "vbscript", "data", "shell", "about", "res", "mk", "its", "ms-its", "hcp", "search-ms", "ms-msdt", "ms-officecmd", "jar"];

/// The URI when it may be opened: an explicit scheme of 2 to 32 characters (`^[a-zA-Z][a-zA-Z0-9+.-]{1,31}:`, so a drive letter `C:` is
/// not one), at most [`MAX_URI`] bytes, no control characters, no backslash at the start (a share) and none of the [`REFUSED`] schemes.
pub fn safe_uri(s: &str) -> Option<&str> {
    let s = s.trim();
    if s.is_empty() || s.len() > MAX_URI || s.chars().any(char::is_control) || s.starts_with('\\') || s.starts_with('/') {
        return None;
    }
    let (scheme, rest) = s.split_once(':')?;
    let mut chars = scheme.chars();
    let first_ok = chars.next().is_some_and(|c| c.is_ascii_alphabetic());
    if !first_ok || scheme.len() < 2 || scheme.len() > 32 || !chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '.' | '-')) {
        return None;
    }
    let lower = scheme.to_ascii_lowercase();
    if REFUSED.contains(&lower.as_str()) || rest.starts_with('\\') {
        return None;
    }
    Some(s)
}

/// A GUID written as `{xxxxxxxx-xxxx-xxxx-xxxx-xxxxxxxxxxxx}` (braces optional), as a number; `None` for anything else and for the
/// all-zero GUID.
pub fn parse_guid(s: &str) -> Option<u128> {
    let s = s.trim();
    let s = s.strip_prefix('{').and_then(|t| t.strip_suffix('}')).unwrap_or(s);
    let groups: Vec<&str> = s.split('-').collect();
    if groups.len() != 5 || groups.iter().zip([8, 4, 4, 4, 12]).any(|(g, n)| g.len() != n || !g.chars().all(|c| c.is_ascii_hexdigit())) {
        return None;
    }
    u128::from_str_radix(&groups.concat(), 16).ok().filter(|v| *v != 0)
}

/// Whether an AUMID may be used in a registry path and handed to an activator.
fn aumid_ok(aumid: &str) -> bool {
    !aumid.trim().is_empty() && aumid.len() <= 512 && !aumid.contains('\\') && !aumid.chars().any(char::is_control)
}

/// One way of opening a notification.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    /// Open the `launch` as a URI.
    Protocol,
    /// Hand the `launch` to the app's COM activator.
    Activator,
    /// Start the app by its AUMID.
    App,
}

/// What is tried for a click on a notification, in order: the URI of a protocol notification (when it is safe), else the activator
/// for an argument the app gave (an empty one would bring nothing up), and always the app at the end. A `system` notification and the
/// old reader (no `launch`) only start the app.
pub fn steps(activation: &str, launch: &str) -> Vec<Step> {
    let launch = launch.trim();
    let mut out = Vec::with_capacity(2);
    if activation.eq_ignore_ascii_case("protocol") {
        if safe_uri(launch).is_some() {
            out.push(Step::Protocol);
        }
    } else if !activation.eq_ignore_ascii_case("system") && !launch.is_empty() && launch.len() <= MAX_ARGS {
        out.push(Step::Activator);
    }
    out.push(Step::App);
    out
}

/// How a button is pressed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ButtonKind {
    Protocol,
    Activator,
}

/// A button the dock can press: its label and what it hands on (never logged).
#[derive(Clone, PartialEq, Eq)]
pub struct Button {
    pub label: String,
    pub arguments: String,
    pub kind: ButtonKind,
}

impl std::fmt::Debug for Button {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Button ({:?}, label {} chars)", self.kind, self.label.chars().count())
    }
}

/// The buttons of a notification the dock can press, at most [`MAX_BUTTONS`]: none when it asks for a reply (an `<input>`); a
/// `protocol` button whose `arguments` is a [`safe_uri`]; a `foreground`/`background` one (no type is foreground) only when the app has
/// an activator (`has_activator`). Not shown: a reply button (`hint-inputId`), a `system` one, one without a label.
pub fn buttons(rich: Option<&Rich>, has_activator: bool) -> Vec<Button> {
    let Some(r) = rich else { return Vec::new() };
    if !r.inputs.is_empty() {
        return Vec::new();
    }
    r.actions
        .iter()
        .filter(|a| !a.content.trim().is_empty() && a.input_id.trim().is_empty())
        .filter_map(|a| {
            let kind = match a.activation.trim().to_ascii_lowercase().as_str() {
                "protocol" => safe_uri(&a.arguments).map(|_| ButtonKind::Protocol)?,
                "" | "foreground" | "background" if has_activator && a.arguments.len() <= MAX_ARGS => ButtonKind::Activator,
                _ => return None,
            };
            Some(Button { label: a.content.trim().to_string(), arguments: a.arguments.trim().to_string(), kind })
        })
        .take(MAX_BUTTONS)
        .collect()
}

/// Whether any of a notification's buttons would need the app's activator (so it is worth looking for one).
pub fn wants_activator(rich: Option<&Rich>) -> bool {
    rich.is_some_and(|r| r.inputs.is_empty() && r.actions.iter().any(|a| matches!(a.activation.trim().to_ascii_lowercase().as_str(), "" | "foreground" | "background")))
}

// ------------------------------------------------------------------ the activator's CLSID

fn cache() -> &'static Mutex<HashMap<String, Option<u128>>> {
    static CACHE: OnceLock<Mutex<HashMap<String, Option<u128>>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// What is known of an app's activator without looking: `None` not looked for yet, `Some(found)` after [`find_activator`].
pub fn known_activator(aumid: &str) -> Option<bool> {
    cache().lock().get(&aumid.to_ascii_lowercase()).map(Option::is_some)
}

/// The app's `ToastActivatorCLSID`, looked for once per AUMID (then from memory). Blocks: call it off the interface's thread.
/// Sources, in order: `Software\Classes\AppUserModelId\<AUMID>\CustomActivator` in HKCU, then HKLM; the
/// `System.AppUserModel.ToastActivatorCLSID` of the app's item in "All apps" (its Start menu shortcut); for a packaged app
/// (`Family!AppId`), the `ToastActivatorCLSID` its `AppxManifest.xml` declares for that Application ([`manifest_activator`]).
pub fn find_activator(aumid: &str) -> Option<u128> {
    let key = aumid.to_ascii_lowercase();
    if let Some(v) = cache().lock().get(&key) {
        return *v;
    }
    let found = if aumid_ok(aumid) { look_up(aumid) } else { None };
    cache().lock().insert(key, found);
    found
}

#[cfg(windows)]
fn look_up(aumid: &str) -> Option<u128> {
    let path = format!(r"Software\Classes\AppUserModelId\{aumid}");
    for root in [windows_registry::CURRENT_USER, windows_registry::LOCAL_MACHINE] {
        if let Some(g) = root.open(&path).and_then(|k| k.get_string("CustomActivator")).ok().and_then(|s| parse_guid(&s)) {
            return Some(g);
        }
    }
    let parsing = App { name: String::new(), id: aumid.to_string() }.parsing();
    if let Some(g) = crate::sta::call(std::time::Duration::from_secs(4), move || shortcut_clsid(&parsing)).flatten() {
        return Some(g);
    }
    package_clsid(aumid)
}

/// The most of a package's `AppxManifest.xml` that is read.
const MAX_MANIFEST: u64 = 2 * 1024 * 1024;

/// `<PackageFamilyName>!<AppId>` of a packaged app's AUMID, when both parts are plain names (no path separator, no `..`, short):
/// only then is the family handed to the package API.
pub fn package_parts(aumid: &str) -> Option<(&str, &str)> {
    if !aumid_ok(aumid) || aumid.contains('/') || aumid.contains("..") {
        return None;
    }
    let (family, app) = aumid.split_once('!')?;
    let plain = |s: &str, max: usize| !s.is_empty() && s.len() <= max && s.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'));
    (plain(family, 128) && plain(app, 128)).then_some((family, app))
}

/// The `ToastActivatorCLSID` of the `windows.toastNotificationActivation` extension inside the `<Application Id="app_id">` of a
/// package manifest (the Id compared without letter case; the prefixes `desktop:`/`uap:` are ignored). `None` when that Application
/// has none, the GUID is malformed or the XML does not parse. Nothing else of the manifest (`Executable`, `Arguments`) is used.
pub fn manifest_activator(xml: &str, app_id: &str) -> Option<u128> {
    let doc = roxmltree::Document::parse(xml).ok()?;
    let app = doc.descendants().find(|n| n.is_element() && n.tag_name().name() == "Application" && n.attribute("Id").is_some_and(|id| id.eq_ignore_ascii_case(app_id)))?;
    app.descendants()
        .filter(|n| n.is_element() && n.tag_name().name() == "Extension" && n.attribute("Category") == Some("windows.toastNotificationActivation"))
        .flat_map(|e| e.descendants())
        .find(|n| n.is_element() && n.tag_name().name() == "ToastNotificationActivation")
        .and_then(|n| n.attribute("ToastActivatorCLSID"))
        .and_then(parse_guid)
}

/// The activator a packaged app declares in its manifest (`package_dir` of the dock's icons finds the installed folder).
#[cfg(windows)]
fn package_clsid(aumid: &str) -> Option<u128> {
    use std::io::Read;
    let (family, app) = package_parts(aumid)?;
    let dir = crate::dock::iconload::package_dir(family)?;
    let mut xml = String::new();
    let read = std::fs::File::open(dir.join("AppxManifest.xml")).and_then(|f| f.take(MAX_MANIFEST + 1).read_to_string(&mut xml));
    match read {
        Ok(n) if n as u64 <= MAX_MANIFEST => manifest_activator(&xml, app),
        Ok(_) => None,
        Err(e) => {
            log::debug!("notification open: app {aumid}: manifest unreadable ({:?})", e.raw_os_error());
            None
        }
    }
}

#[cfg(not(windows))]
fn look_up(_aumid: &str) -> Option<u128> {
    None
}

/// `System.AppUserModel.ToastActivatorCLSID` (`{9F4C2855-9F79-4B39-A8D0-E1D42DE1D5F3}`, 26) of the app's item in "All apps". Runs on
/// the shell thread (`crate::sta::call`).
#[cfg(windows)]
fn shortcut_clsid(parsing: &str) -> Option<u128> {
    use windows::Win32::Foundation::PROPERTYKEY;
    use windows::Win32::System::Com::StructuredStorage::PropVariantToGUID;
    use windows::Win32::UI::Shell::PropertiesSystem::{GPS_DEFAULT, IPropertyStore, SHGetPropertyStoreFromParsingName};
    crate::shell::ensure_com();
    let w = crate::wide::wide(parsing);
    unsafe {
        let store: IPropertyStore = SHGetPropertyStoreFromParsingName(windows::core::PCWSTR(w.as_ptr()), None, GPS_DEFAULT).ok()?;
        let key = PROPERTYKEY { fmtid: windows::core::GUID::from_u128(0x9F4C2855_9F79_4B39_A8D0_E1D42DE1D5F3), pid: 26 };
        let v = store.GetValue(&key).ok()?;
        let g = PropVariantToGUID(&v).ok()?;
        Some(g.to_u128()).filter(|v| *v != 0)
    }
}

// ------------------------------------------------------------------ doing it

/// Opens a notification (a click on its card, Enter in the bell, the global shortcut): [`steps`] in order, on a thread of its own.
/// Returns at once.
pub fn open(app: App, activation: String, launch: String) {
    spawn(move || {
        for step in steps(&activation, &launch) {
            let done = match step {
                Step::Protocol => open_uri(&app.id, launch.trim()),
                Step::Activator => activate(&app.id, launch.trim()),
                Step::App => start_app(&app),
            };
            if done {
                return;
            }
        }
    });
}

/// Presses a button of [`buttons`] on a thread of its own; if it fails, the app is started. Returns at once.
pub fn press(app: App, button: Button) {
    spawn(move || {
        let done = match button.kind {
            ButtonKind::Protocol => open_uri(&app.id, &button.arguments),
            ButtonKind::Activator => activate(&app.id, &button.arguments),
        };
        if !done {
            start_app(&app);
        }
    });
}

fn spawn(f: impl FnOnce() + Send + 'static) {
    if let Err(e) = std::thread::Builder::new().name("notif-open".into()).spawn(f) {
        log::debug!("notification open: no thread: {e}");
    }
}

fn start_app(app: &App) -> bool {
    if app.id.trim().is_empty() {
        return false;
    }
    match crate::dock::startapps::launch(app) {
        Ok(()) => true,
        Err(_) => {
            log::debug!("notification open: app {}: start failed", app.id);
            false
        }
    }
}

#[cfg(windows)]
fn open_uri(aumid: &str, uri: &str) -> bool {
    use windows::Win32::UI::Shell::{SEE_MASK_FLAG_NO_UI, SEE_MASK_NOASYNC, SHELLEXECUTEINFOW, ShellExecuteExW};
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    use windows::core::PCWSTR;
    let Some(uri) = safe_uri(uri) else {
        log::debug!("notification open: app {aumid}: protocol refused");
        return false;
    };
    crate::shell::ensure_com();
    let file = crate::wide::wide(uri);
    let mut info = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOASYNC | SEE_MASK_FLAG_NO_UI,
        lpFile: PCWSTR(file.as_ptr()),
        nShow: SW_SHOWNORMAL.0,
        ..Default::default()
    };
    match unsafe { ShellExecuteExW(&mut info) } {
        Ok(()) => true,
        Err(e) => {
            log::debug!("notification open: app {aumid}: protocol failed 0x{:08X}", e.code().0);
            false
        }
    }
}

#[cfg(windows)]
fn activate(aumid: &str, args: &str) -> bool {
    use windows::Win32::System::Com::{CLSCTX_LOCAL_SERVER, CoCreateInstance};
    use windows::Win32::UI::Notifications::INotificationActivationCallback;
    use windows::core::{GUID, PCWSTR};
    if args.len() > MAX_ARGS {
        return false;
    }
    let Some(clsid) = find_activator(aumid) else {
        log::debug!("notification open: app {aumid}: no activator");
        return false;
    };
    crate::shell::ensure_com();
    let (id_w, args_w) = (crate::wide::wide(aumid), crate::wide::wide(args));
    let r = unsafe {
        CoCreateInstance::<_, INotificationActivationCallback>(&GUID::from_u128(clsid), None, CLSCTX_LOCAL_SERVER)
            .and_then(|cb| cb.Activate(PCWSTR(id_w.as_ptr()), PCWSTR(args_w.as_ptr()), &[]))
    };
    match r {
        Ok(()) => true,
        Err(e) => {
            log::debug!("notification open: app {aumid}: activator failed 0x{:08X}", e.code().0);
            false
        }
    }
}

#[cfg(not(windows))]
fn open_uri(_aumid: &str, _uri: &str) -> bool {
    false
}

#[cfg(not(windows))]
fn activate(_aumid: &str, _args: &str) -> bool {
    false
}

#[cfg(test)]
mod tests {
    use super::super::store::{Action, Input};
    use super::*;

    #[test]
    fn only_a_uri_with_its_own_scheme_is_opened() {
        for ok in ["renandock-prova:conversa-42", "https://example.com/x", "ms-settings:notifications", "msteams:/l/chat/0/0", "mailto:a@b.c"] {
            assert_eq!(safe_uri(ok), Some(ok), "{ok}");
        }
        for bad in [
            "",
            "C:\\Windows\\notepad.exe",
            "c:/x",
            "\\\\server\\share\\x",
            "//server/x",
            "file:///C:/x.exe",
            "FILE:///C:/x.exe",
            "javascript:alert(1)",
            "VBScript:x",
            "data:text/html,x",
            "shell:startup",
            "conversa=42&mensagem=7",
            "1abc:x",
            "a b:x",
            "https://a\nb",
            "https://a\u{7}",
            "x:\\evil",
        ] {
            assert_eq!(safe_uri(bad), None, "{bad:?}");
        }
        assert_eq!(safe_uri(&format!("https://{}", "a".repeat(MAX_URI))), None, "too long");
        assert_eq!(safe_uri(&format!("{}:x", "a".repeat(33))), None, "scheme too long");
    }

    #[test]
    fn a_clsid_is_only_a_well_formed_guid() {
        assert_eq!(parse_guid("{9F4C2855-9F79-4B39-A8D0-E1D42DE1D5F3}"), Some(0x9F4C2855_9F79_4B39_A8D0_E1D42DE1D5F3));
        assert_eq!(parse_guid("9f4c2855-9f79-4b39-a8d0-e1d42de1d5f3"), Some(0x9F4C2855_9F79_4B39_A8D0_E1D42DE1D5F3));
        for bad in ["", "{00000000-0000-0000-0000-000000000000}", "C:\\x.exe", "{9F4C2855-9F79-4B39-A8D0-E1D42DE1D5F}", "9F4C28559F794B39A8D0E1D42DE1D5F3", "{9F4C2855-9F79-4B39-A8D0-E1D42DE1D5FG}", "{+F4C2855-9F79-4B39-A8D0-E1D42DE1D5F3}"] {
            assert_eq!(parse_guid(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn an_aumid_never_walks_out_of_its_registry_key() {
        assert!(aumid_ok("Microsoft.Teams"));
        assert!(!aumid_ok("..\\..\\Classes\\CLSID"));
        assert!(!aumid_ok(""));
        assert!(!aumid_ok("a\nb"));
    }

    const TEAMS: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<Package xmlns="http://schemas.microsoft.com/appx/manifest/foundation/windows10" xmlns:uap="http://schemas.microsoft.com/appx/manifest/uap/windows10" xmlns:desktop="http://schemas.microsoft.com/appx/manifest/desktop/windows10" xmlns:com="http://schemas.microsoft.com/appx/manifest/com/windows10">
  <Applications>
    <Application Id="MSTeams" Executable="ms-teams.exe" EntryPoint="Windows.FullTrustApplication">
      <uap:VisualElements DisplayName="Microsoft Teams" Description="x" BackgroundColor="transparent" Square150x150Logo="a.png" Square44x44Logo="b.png"/>
      <Extensions>
        <com:Extension Category="windows.comServer"><com:ComServer><com:ExeServer Executable="ms-teams.exe" Arguments="-x"><com:Class Id="816EB0E0-F985-4919-BDA3-315878A4ED80"/></com:ExeServer></com:ComServer></com:Extension>
        <desktop:Extension Category="windows.toastNotificationActivation"><desktop:ToastNotificationActivation ToastActivatorCLSID="816EB0E0-F985-4919-BDA3-315878A4ED80"/></desktop:Extension>
      </Extensions>
    </Application>
    <Application Id="Other" Executable="o.exe" EntryPoint="Windows.FullTrustApplication">
      <Extensions>
        <desktop:Extension Category="windows.toastNotificationActivation"><desktop:ToastNotificationActivation ToastActivatorCLSID="cf57ab46-9d90-5e9d-b5ec-b13a74e5b68f"/></desktop:Extension>
      </Extensions>
    </Application>
    <Application Id="Plain" Executable="p.exe" EntryPoint="Windows.FullTrustApplication"/>
    <Application Id="Bad" Executable="p.exe" EntryPoint="Windows.FullTrustApplication">
      <Extensions><desktop:Extension Category="windows.toastNotificationActivation"><desktop:ToastNotificationActivation ToastActivatorCLSID="C:\evil.exe"/></desktop:Extension></Extensions>
    </Application>
  </Applications>
</Package>"#;

    #[test]
    fn the_manifest_gives_the_activator_of_its_own_application() {
        assert_eq!(manifest_activator(TEAMS, "MSTeams"), Some(0x816EB0E0_F985_4919_BDA3_315878A4ED80));
        assert_eq!(manifest_activator(TEAMS, "msteams"), Some(0x816EB0E0_F985_4919_BDA3_315878A4ED80), "the Id's letter case varies");
        assert_eq!(manifest_activator(TEAMS, "other"), Some(0xcf57ab46_9d90_5e9d_b5ec_b13a74e5b68f));
        assert_eq!(manifest_activator(TEAMS, "Plain"), None, "no extension: not another Application's");
        assert_eq!(manifest_activator(TEAMS, "Missing"), None, "no such Application: nothing, even with activators elsewhere");
        assert_eq!(manifest_activator(TEAMS, "Bad"), None, "a malformed GUID");
        assert_eq!(manifest_activator("<Package><Applications><Application Id=\"MSTeams\">", "MSTeams"), None, "broken XML");
    }

    #[test]
    fn only_a_plain_family_and_app_id_reach_the_package_api() {
        assert_eq!(package_parts("MSTeams_8wekyb3d8bbwe!MSTeams"), Some(("MSTeams_8wekyb3d8bbwe", "MSTeams")));
        assert_eq!(package_parts("Microsoft.OutlookForWindows_8wekyb3d8bbwe!Microsoft.OutlookforWindows"), Some(("Microsoft.OutlookForWindows_8wekyb3d8bbwe", "Microsoft.OutlookforWindows")));
        for bad in ["Microsoft.Teams", "..\\x!y", "a/b!c", "a..b!c", "!App", "Family!", "a!b!c", "a b!c"] {
            assert_eq!(package_parts(bad), None, "{bad:?}");
        }
        assert_eq!(package_parts(&format!("{}!x", "a".repeat(129))), None);
    }

    #[test]
    fn the_steps_go_protocol_or_activator_then_the_app() {
        assert_eq!(steps("protocol", "renandock-prova:conversa-42"), vec![Step::Protocol, Step::App]);
        assert_eq!(steps("protocol", "file:///C:/x.exe"), vec![Step::App], "an unsafe URI falls to the app");
        assert_eq!(steps("foreground", "conversa=42"), vec![Step::Activator, Step::App]);
        assert_eq!(steps("", "conversa=42"), vec![Step::Activator, Step::App]);
        assert_eq!(steps("background", "x"), vec![Step::Activator, Step::App]);
        assert_eq!(steps("foreground", ""), vec![Step::App], "no argument: just the app");
        assert_eq!(steps("system", "x"), vec![Step::App]);
        assert_eq!(steps("", ""), vec![Step::App], "the old reader: the app as before");
    }

    fn action(content: &str, arguments: &str, activation: &str, input_id: &str) -> Action {
        Action { content: content.into(), arguments: arguments.into(), activation: activation.into(), input_id: input_id.into() }
    }

    fn rich(actions: Vec<Action>) -> Rich {
        Rich { actions, ..Default::default() }
    }

    #[test]
    fn only_the_buttons_the_dock_can_press_are_shown() {
        let r = rich(vec![
            action("Abrir site", "https://example.com/x", "protocol", ""),
            action("Arquivar", "acao=arquivar", "background", ""),
            action("Enviar", "acao=responder", "background", "resposta"),
            action("", "snooze", "system", ""),
            action("Adiar", "snooze", "system", ""),
            action("   ", "x:y", "protocol", ""),
            action("Ruim", "file:///C:/x.exe", "protocol", ""),
            action("Abrir", "acao=abrir", "", ""),
        ]);
        let without: Vec<(String, ButtonKind)> = buttons(Some(&r), false).into_iter().map(|b| (b.label, b.kind)).collect();
        assert_eq!(without, vec![("Abrir site".into(), ButtonKind::Protocol)]);
        let with: Vec<(String, ButtonKind)> = buttons(Some(&r), true).into_iter().map(|b| (b.label, b.kind)).collect();
        assert_eq!(with, vec![("Abrir site".into(), ButtonKind::Protocol), ("Arquivar".into(), ButtonKind::Activator), ("Abrir".into(), ButtonKind::Activator)]);
    }

    #[test]
    fn a_reply_hides_every_button_and_the_old_reader_has_none() {
        let mut r = rich(vec![action("Abrir site", "https://example.com/x", "protocol", "")]);
        r.inputs.push(Input { id: "resposta".into(), kind: "text".into(), placeholder: String::new() });
        assert!(buttons(Some(&r), true).is_empty());
        assert!(!wants_activator(Some(&r)));
        assert!(buttons(None, true).is_empty());
    }

    #[test]
    fn at_most_three_buttons() {
        let r = rich((0..5).map(|i| action(&format!("B{i}"), "https://example.com", "protocol", "")).collect());
        assert_eq!(buttons(Some(&r), false).len(), MAX_BUTTONS);
    }

    #[test]
    fn the_activator_is_looked_for_only_for_app_buttons() {
        assert!(!wants_activator(Some(&rich(vec![action("Abrir site", "https://example.com/x", "protocol", "")]))));
        assert!(wants_activator(Some(&rich(vec![action("Arquivar", "x", "background", "")]))));
        assert!(!wants_activator(None));
    }
}
