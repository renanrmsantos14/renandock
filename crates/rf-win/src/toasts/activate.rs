//! Opening a notification where it points (its conversation, its mail) and pressing its buttons, as Windows' own pop-up would.
//!
//! WHAT IS TRIED, in order, each falling to the next on any failure ([`steps`]):
//! 1. `activationType="protocol"`: the `launch` is a URI, opened with `ShellExecuteEx` when [`allowed_uri`] lets it through.
//! 2. The app's COM activator (desktop apps that register one): its `ToastActivatorCLSID` ([`find`]) and
//!    `INotificationActivationCallback::Activate(aumid, launch, no input, 0)` on a local server, exactly what Windows calls.
//! 3. The app started by its AUMID, as before (`startapps::launch`).
//!
//! The buttons a card may show are [`buttons`]: a protocol button, or a foreground/background one when the app has an activator; never
//! a reply (an `<input>` or `hint-inputId`), a `system` action (Windows' own snooze and dismiss) or a button without a label.
//!
//! UNTRUSTED INPUT: the `launch`, the buttons' `arguments` and even the AUMID come from another program. A URI is opened only for an
//! allowed scheme: the web, mail, Windows' settings, or one the app's own package declares ([`allowed_uri`], [`manifest_protocols`]); a CLSID must be a well-formed GUID ([`parse_guid`]) and is only
//! given to `CoCreateInstance` (no path from the registry is ever run); an AUMID with a backslash never reaches a registry path.
//! Nothing of a notification (`launch`, `arguments`, URI) is logged: only the AUMID, the step and the error code.
//!
//! THREADS: [`open`] and [`press`] return at once; the work runs on a thread of its own (a slow `Activate` holds that thread only).
//! What is found for an AUMID (activator, package schemes) is kept in memory ([`known`] reads it without blocking; "none found"
//! expires after [`MISS_TTL`]); at most [`MAX_IN_FLIGHT`] openings wait at once.

use std::collections::{HashMap, HashSet};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use parking_lot::Mutex;

use super::store::Rich;
use crate::apps::App;

/// The longest URI opened.
pub const MAX_URI: usize = 2048;
/// The longest argument handed to an activator.
const MAX_ARGS: usize = 16 * 1024;
/// The most buttons a card shows.
pub const MAX_BUTTONS: usize = 3;
/// The most openings at once (each holds a thread while the app answers); above it a click only starts the app, a button is ignored.
const MAX_IN_FLIGHT: usize = 4;
/// How long "this app has no activator" is believed (an app installed or updated meanwhile gets its buttons back).
pub const MISS_TTL: Duration = Duration::from_secs(5 * 60);

/// The schemes always opened: the web, mail and Windows' settings. Any other scheme only when the app's own package declares it
/// ([`manifest_protocols`]) or the proofs ask for it ([`PROOF_SCHEME_ENV`]); everything else falls to starting the app.
const ALWAYS: &[&str] = &["https", "http", "mailto", "ms-settings"];

/// A scheme added to [`ALWAYS`] for the UI proofs (`renandock-prova`), read once, as `RENANDOCK_SNOOZE_SECS` is.
pub const PROOF_SCHEME_ENV: &str = "RENANDOCK_PROOF_SCHEME";

/// A scheme as written before the `:` of a URI: `^[a-zA-Z][a-zA-Z0-9+.-]{1,31}$` (a drive letter `C` is not one), lower-cased.
pub fn scheme_ok(s: &str) -> Option<String> {
    let mut chars = s.chars();
    let first_ok = chars.next().is_some_and(|c| c.is_ascii_alphabetic());
    (first_ok && (2..=32).contains(&s.len()) && chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '.' | '-'))).then(|| s.to_ascii_lowercase())
}

/// The URI when it may be opened: at most [`MAX_URI`] bytes, no control character or white space anywhere, a well-formed scheme
/// ([`scheme_ok`]) that is one of [`ALWAYS`] or of `extra` (lower case: the package's own schemes, the proofs' one).
pub fn allowed_uri<'a>(s: &'a str, extra: &[String]) -> Option<&'a str> {
    let s = s.trim();
    if s.is_empty() || s.len() > MAX_URI || s.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return None;
    }
    let scheme = scheme_ok(s.split_once(':')?.0)?;
    (ALWAYS.contains(&scheme.as_str()) || extra.iter().any(|e| *e == scheme)).then_some(s)
}

fn proof_scheme() -> Option<&'static str> {
    static SCHEME: OnceLock<Option<String>> = OnceLock::new();
    SCHEME.get_or_init(|| std::env::var(PROOF_SCHEME_ENV).ok().and_then(|v| scheme_ok(v.trim()))).as_deref()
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

/// What is tried for a click on a notification, in order: the URI of a protocol notification (when [`allowed_uri`] with the app's
/// schemes `extra`), else the activator for an argument the app gave (an empty one would bring nothing up), and always the app at the
/// end. A `system` notification and the old reader (no `launch`) only start the app.
pub fn steps(activation: &str, launch: &str, extra: &[String]) -> Vec<Step> {
    let launch = launch.trim();
    let mut out = Vec::with_capacity(2);
    if activation.eq_ignore_ascii_case("protocol") {
        if allowed_uri(launch, extra).is_some() {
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
    /// The app's activator; `background` buttons do not start the app when that fails (the user asked for no window).
    Activator { background: bool },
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

/// What is known of an app without looking (from memory): whether it has an activator and the URI schemes its package declares (with
/// the proofs' scheme).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Known {
    pub activator: bool,
    pub schemes: Vec<String>,
}

/// The buttons of a notification the dock can press, at most [`MAX_BUTTONS`]: none when it asks for a reply (an `<input>`); a
/// `protocol` button whose `arguments` is an [`allowed_uri`] for the app's `known` schemes; a `foreground`/`background` one (no type is
/// foreground) only when the app has an activator. Not shown: a reply button (`hint-inputId`), a `system` one, one without a label.
pub fn buttons(rich: Option<&Rich>, known: &Known) -> Vec<Button> {
    let Some(r) = rich else { return Vec::new() };
    if !r.inputs.is_empty() {
        return Vec::new();
    }
    r.actions
        .iter()
        .filter(|a| !a.content.trim().is_empty() && a.input_id.trim().is_empty())
        .filter_map(|a| {
            let kind = match a.activation.trim().to_ascii_lowercase().as_str() {
                "protocol" => allowed_uri(&a.arguments, &known.schemes).map(|_| ButtonKind::Protocol)?,
                t @ ("" | "foreground" | "background") if known.activator && a.arguments.len() <= MAX_ARGS => ButtonKind::Activator { background: t == "background" },
                _ => return None,
            };
            Some(Button { label: a.content.trim().to_string(), arguments: a.arguments.trim().to_string(), kind })
        })
        .take(MAX_BUTTONS)
        .collect()
}

/// Whether a notification has buttons whose showing depends on the app (an activator, or a scheme of its package): worth looking.
pub fn wants_lookup(rich: Option<&Rich>) -> bool {
    rich.is_some_and(|r| r.inputs.is_empty() && r.actions.iter().any(|a| matches!(a.activation.trim().to_ascii_lowercase().as_str(), "" | "foreground" | "background" | "protocol")))
}

// ------------------------------------------------------------------ what is known of an app (activator, schemes)

/// One app's look-up.
#[derive(Clone, Debug)]
struct Info {
    clsid: Option<u128>,
    schemes: Vec<String>,
    at: Instant,
}

#[derive(Default)]
struct State {
    known: HashMap<String, Info>,
    /// The AUMIDs being looked up now (a second look-up of the same app waits for the first's result instead).
    pending: HashSet<String>,
}

fn state() -> &'static Mutex<State> {
    static STATE: OnceLock<Mutex<State>> = OnceLock::new();
    STATE.get_or_init(|| Mutex::new(State::default()))
}

/// Whether a look-up is still believed: an activator found stays; "none" is looked for again after [`MISS_TTL`].
pub fn still_valid(found: bool, age: Duration) -> bool {
    found || age < MISS_TTL
}

fn valid(info: &Info) -> bool {
    still_valid(info.clsid.is_some(), info.at.elapsed())
}

fn with_proof(mut schemes: Vec<String>) -> Vec<String> {
    if let Some(p) = proof_scheme() {
        schemes.push(p.to_string());
    }
    schemes
}

/// What memory holds of the app (never blocks on the disk): nothing found yet is no activator and only the proofs' scheme.
pub fn known(aumid: &str) -> Known {
    let s = state().lock();
    let info = s.known.get(&aumid.to_ascii_lowercase()).filter(|i| valid(i));
    Known { activator: info.is_some_and(|i| i.clsid.is_some()), schemes: with_proof(info.map(|i| i.schemes.clone()).unwrap_or_default()) }
}

/// Claims the look-up of an app for the caller: `false` when it is known (and still valid) or already being looked up. A `true`
/// must be followed by [`find`], which ends the claim.
pub fn claim_lookup(aumid: &str) -> bool {
    let key = aumid.to_ascii_lowercase();
    let mut s = state().lock();
    if s.known.get(&key).is_some_and(valid) || s.pending.contains(&key) {
        return false;
    }
    s.pending.insert(key);
    true
}

/// Looks the app up (the registry, its shortcut, its package's manifest) unless memory already knows it; blocks: off the interface's
/// thread. Ends a [`claim_lookup`]. A look-up the shell thread did not answer in time is used but not kept.
pub fn find(aumid: &str) -> Known {
    let info = find_info(aumid);
    Known { activator: info.clsid.is_some(), schemes: with_proof(info.schemes) }
}

fn find_info(aumid: &str) -> Info {
    let key = aumid.to_ascii_lowercase();
    {
        // (one lock for both: a second `lock()` while the first guard lives would never return)
        let mut s = state().lock();
        if let Some(i) = s.known.get(&key).filter(|i| valid(i)).cloned() {
            s.pending.remove(&key);
            return i;
        }
    }
    let (info, complete) = if aumid_ok(aumid) { look_up(aumid) } else { (Info { clsid: None, schemes: Vec::new(), at: Instant::now() }, true) };
    let mut s = state().lock();
    if complete {
        s.known.insert(key.clone(), info.clone());
    }
    s.pending.remove(&key);
    info
}

/// Sources of the activator, in order: `Software\Classes\AppUserModelId\<AUMID>\CustomActivator` in HKCU, then HKLM; the
/// `System.AppUserModel.ToastActivatorCLSID` of the app's item in "All apps" (its Start menu shortcut); for a packaged app
/// (`Family!AppId`), the `ToastActivatorCLSID` its `AppxManifest.xml` declares for that Application ([`manifest_activator`]). The
/// manifest also gives the schemes ([`manifest_protocols`]). Returns whether the look-up was complete (the shell thread answered).
#[cfg(windows)]
fn look_up(aumid: &str) -> (Info, bool) {
    let (pkg_clsid, schemes) = package_manifest(aumid).unwrap_or_default();
    let path = format!(r"Software\Classes\AppUserModelId\{aumid}");
    let mut clsid = [windows_registry::CURRENT_USER, windows_registry::LOCAL_MACHINE]
        .into_iter()
        .find_map(|root| root.open(&path).and_then(|k| k.get_string("CustomActivator")).ok().and_then(|s| parse_guid(&s)));
    let mut complete = true;
    if clsid.is_none() {
        let parsing = App { name: String::new(), id: aumid.to_string() }.parsing();
        match crate::sta::call(std::time::Duration::from_secs(4), move || shortcut_clsid(&parsing)) {
            Some(g) => clsid = g,
            None => complete = false,
        }
    }
    let clsid = clsid.or(pkg_clsid);
    // (an activator found is final even if the shell did not answer)
    (Info { clsid, schemes, at: Instant::now() }, complete || clsid.is_some())
}

#[cfg(not(windows))]
fn look_up(_aumid: &str) -> (Info, bool) {
    (Info { clsid: None, schemes: Vec::new(), at: Instant::now() }, true)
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

fn manifest_app<'a, 'i>(doc: &'a roxmltree::Document<'i>, app_id: &str) -> Option<roxmltree::Node<'a, 'i>> {
    doc.descendants().find(|n| n.is_element() && n.tag_name().name() == "Application" && n.attribute("Id").is_some_and(|id| id.eq_ignore_ascii_case(app_id)))
}

fn extensions<'a, 'i>(app: roxmltree::Node<'a, 'i>, category: &'static str) -> impl Iterator<Item = roxmltree::Node<'a, 'i>> {
    app.descendants().filter(move |n| n.is_element() && n.tag_name().name() == "Extension" && n.attribute("Category") == Some(category)).flat_map(|e| e.descendants())
}

/// The `ToastActivatorCLSID` of the `windows.toastNotificationActivation` extension inside the `<Application Id="app_id">` of a
/// package manifest (the Id compared without letter case; the prefixes `desktop:`/`uap:` are ignored). `None` when that Application
/// has none, the GUID is malformed or the XML does not parse. Nothing else of the manifest (`Executable`, `Arguments`) is used.
pub fn manifest_activator(xml: &str, app_id: &str) -> Option<u128> {
    let doc = roxmltree::Document::parse(xml).ok()?;
    let app = manifest_app(&doc, app_id)?;
    extensions(app, "windows.toastNotificationActivation")
        .find(|n| n.is_element() && n.tag_name().name() == "ToastNotificationActivation")
        .and_then(|n| n.attribute("ToastActivatorCLSID"))
        .and_then(parse_guid)
}

/// The URI schemes the `<Application Id="app_id">` of a package manifest declares (`uap:Protocol Name="msteams"` of its
/// `windows.protocol` extensions), lower-cased and well-formed ([`scheme_ok`]), without [`ALWAYS`]'s and the never-safe `file`.
/// Empty when the Application is not there or the XML does not parse.
pub fn manifest_protocols(xml: &str, app_id: &str) -> Vec<String> {
    let Ok(doc) = roxmltree::Document::parse(xml) else { return Vec::new() };
    let Some(app) = manifest_app(&doc, app_id) else { return Vec::new() };
    let mut out: Vec<String> = Vec::new();
    for n in extensions(app, "windows.protocol").filter(|n| n.is_element() && n.tag_name().name() == "Protocol") {
        if let Some(s) = n.attribute("Name").and_then(scheme_ok).filter(|s| !ALWAYS.contains(&s.as_str()) && !matches!(s.as_str(), "file" | "javascript" | "vbscript" | "data" | "shell")) {
            if !out.contains(&s) && out.len() < 16 {
                out.push(s);
            }
        }
    }
    out
}

/// The activator and the schemes a packaged app declares in its manifest, read once (`package_dir` of the dock's icons finds the
/// installed folder).
#[cfg(windows)]
fn package_manifest(aumid: &str) -> Option<(Option<u128>, Vec<String>)> {
    use std::io::Read;
    let (family, app) = package_parts(aumid)?;
    let dir = crate::dock::iconload::package_dir(family)?;
    let mut xml = String::new();
    let read = std::fs::File::open(dir.join("AppxManifest.xml")).and_then(|f| f.take(MAX_MANIFEST + 1).read_to_string(&mut xml));
    match read {
        Ok(n) if n as u64 <= MAX_MANIFEST => Some((manifest_activator(&xml, app), manifest_protocols(&xml, app))),
        Ok(_) => None,
        Err(e) => {
            log::debug!("notification open: app {aumid}: manifest unreadable ({:?})", e.raw_os_error());
            None
        }
    }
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

static IN_FLIGHT: AtomicUsize = AtomicUsize::new(0);

/// Takes one of the [`MAX_IN_FLIGHT`] places; `false` when all are taken.
fn take_place() -> bool {
    IN_FLIGHT.try_update(Ordering::AcqRel, Ordering::Acquire, |n| (n < MAX_IN_FLIGHT).then_some(n + 1)).is_ok()
}

struct Place;

impl Drop for Place {
    fn drop(&mut self) {
        IN_FLIGHT.fetch_sub(1, Ordering::AcqRel);
    }
}

/// Opens a notification (a click on its card, Enter in the bell, the global shortcut): [`steps`] in order, on a thread of its own.
/// Returns at once. With [`MAX_IN_FLIGHT`] openings already waiting, only the app is started.
pub fn open(app: App, activation: String, launch: String) {
    if !take_place() {
        spawn(move || {
            start_app(&app);
        });
        return;
    }
    spawn(move || {
        let _place = Place;
        // (the app's schemes come from its package's manifest: read here, never on the interface's thread)
        let extra = if activation.eq_ignore_ascii_case("protocol") { find(&app.id).schemes } else { Vec::new() };
        for step in steps(&activation, &launch, &extra) {
            let done = match step {
                Step::Protocol => open_uri(&app.id, launch.trim(), &extra),
                Step::Activator => activate(&app.id, launch.trim()),
                Step::App => start_app(&app),
            };
            if done {
                return;
            }
        }
    });
}

/// Presses a button of [`buttons`] on a thread of its own; if it fails, the app is started (not for a `background` button). Returns
/// at once; ignored with [`MAX_IN_FLIGHT`] openings already waiting.
pub fn press(app: App, button: Button) {
    if !take_place() {
        log::debug!("notification open: app {}: too many openings, button ignored", app.id);
        return;
    }
    spawn(move || {
        let _place = Place;
        let (done, fall_back) = match button.kind {
            ButtonKind::Protocol => (open_uri(&app.id, &button.arguments, &find(&app.id).schemes), true),
            ButtonKind::Activator { background } => (activate(&app.id, &button.arguments), !background),
        };
        if !done && fall_back {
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
fn open_uri(aumid: &str, uri: &str, extra: &[String]) -> bool {
    use windows::Win32::UI::Shell::{SEE_MASK_FLAG_NO_UI, SEE_MASK_NOASYNC, SHELLEXECUTEINFOW, ShellExecuteExW};
    use windows::Win32::UI::WindowsAndMessaging::{ASFW_ANY, AllowSetForegroundWindow, SW_SHOWNORMAL};
    use windows::core::PCWSTR;
    let Some(uri) = allowed_uri(uri, extra) else {
        log::debug!("notification open: app {aumid}: protocol refused");
        return false;
    };
    crate::shell::ensure_com();
    // (the dock was just clicked, so it may hand the foreground on: the app the URI opens comes to the front)
    let _ = unsafe { AllowSetForegroundWindow(ASFW_ANY) };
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
    use windows::Win32::System::Com::{CLSCTX_LOCAL_SERVER, CoAllowSetForegroundWindow, CoCreateInstance};
    use windows::Win32::UI::Notifications::INotificationActivationCallback;
    use windows::core::{GUID, PCWSTR};
    if args.len() > MAX_ARGS {
        return false;
    }
    let Some(clsid) = find_info(aumid).clsid else {
        log::debug!("notification open: app {aumid}: no activator");
        return false;
    };
    crate::shell::ensure_com();
    let (id_w, args_w) = (crate::wide::wide(aumid), crate::wide::wide(args));
    let r = unsafe {
        CoCreateInstance::<_, INotificationActivationCallback>(&GUID::from_u128(clsid), None, CLSCTX_LOCAL_SERVER).and_then(|cb| {
            // (the app's server may take the foreground: without it, its window opens behind the one in front)
            if let Err(e) = CoAllowSetForegroundWindow(&cb, None) {
                log::debug!("notification open: app {aumid}: foreground not handed 0x{:08X}", e.code().0);
            }
            cb.Activate(PCWSTR(id_w.as_ptr()), PCWSTR(args_w.as_ptr()), &[])
        })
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
fn open_uri(_aumid: &str, _uri: &str, _extra: &[String]) -> bool {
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

    /// A second `find` of an app memory already knows used to lock the state twice and never return (the button did nothing and the
    /// cards froze).
    #[test]
    fn an_app_already_known_is_found_again() {
        let aumid = r"test\known-twice"; // (refused by `aumid_ok`: no look-up, remembered at once)
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let first = find(aumid);
            let _ = tx.send((first, find(aumid), claim_lookup(aumid)));
        });
        let (first, second, claimed) = rx.recv_timeout(Duration::from_secs(10)).expect("find returned");
        assert_eq!(first, second);
        assert!(!first.activator);
        assert!(!claimed, "known: nothing to look up");
    }

    #[test]
    fn only_an_allowed_scheme_is_opened() {
        for ok in ["https://example.com/x", "HTTPS://EXAMPLE.COM", "http://x", "mailto:a@b.c", "ms-settings:notifications", "Ms-Settings:x"] {
            assert_eq!(allowed_uri(ok, &[]), Some(ok), "{ok}");
        }
        for bad in [
            "",
            "search:query=x",
            "ms-word:ofe|u|https://x",
            "mhtml:https://x/y.mht",
            "microsoft-edge:file:///c:/x",
            "vscode://x",
            "msteams:/l/chat/0/0",
            "renandock-prova:conversa-42",
            "C:\\Windows\\notepad.exe",
            "c:/x",
            "\\\\server\\share\\x",
            "//server/x",
            "file:///C:/x.exe",
            "javascript:alert(1)",
            "data:text/html,x",
            "shell:startup",
            "conversa=42&mensagem=7",
            "https://a b",
            "https://a\tb",
            "https://a\nb",
            "https://a\u{7}b",
            "https://a\u{a0}b",
        ] {
            assert_eq!(allowed_uri(bad, &[]), None, "{bad:?}");
        }
        assert_eq!(allowed_uri(&format!("https://{}", "a".repeat(MAX_URI)), &[]), None, "too long");
        let extra = vec!["msteams".to_string(), "renandock-prova".to_string()];
        assert_eq!(allowed_uri("msteams:/l/chat/0/0", &extra), Some("msteams:/l/chat/0/0"), "the package's own scheme");
        assert_eq!(allowed_uri("RenanDock-Prova:conversa-42", &extra), Some("RenanDock-Prova:conversa-42"));
        assert_eq!(allowed_uri("vscode://x", &extra), None, "another app's scheme");
        assert_eq!(allowed_uri("msteams:a b", &extra), None);
    }

    #[test]
    fn a_scheme_is_letters_digits_and_plus_dot_dash() {
        assert_eq!(scheme_ok("RenanDock-Prova").as_deref(), Some("renandock-prova"));
        for bad in ["", "c", "1abc", "a b", "a:b", "a/b", "ação", &"a".repeat(33)] {
            assert_eq!(scheme_ok(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn none_found_is_looked_for_again_after_five_minutes() {
        assert!(still_valid(true, Duration::from_secs(24 * 3600)), "an activator found stays");
        assert!(still_valid(false, Duration::from_secs(60)));
        assert!(!still_valid(false, MISS_TTL));
        assert!(!still_valid(false, Duration::from_secs(301)));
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
        <uap:Extension Category="windows.protocol"><uap:Protocol Name="msteams"/></uap:Extension>
        <uap:Extension Category="windows.protocol"><uap:Protocol Name="MS-Teams"/></uap:Extension>
        <uap:Extension Category="windows.protocol"><uap:Protocol Name="file"/></uap:Extension>
        <uap:Extension Category="windows.protocol"><uap:Protocol Name="https"/></uap:Extension>
        <uap:Extension Category="windows.protocol"><uap:Protocol Name="bad scheme"/></uap:Extension>
        <uap:Extension Category="windows.fileTypeAssociation"><uap:Protocol Name="notaprotocol"/></uap:Extension>
      </Extensions>
    </Application>
    <Application Id="Other" Executable="o.exe" EntryPoint="Windows.FullTrustApplication">
      <Extensions>
        <desktop:Extension Category="windows.toastNotificationActivation"><desktop:ToastNotificationActivation ToastActivatorCLSID="cf57ab46-9d90-5e9d-b5ec-b13a74e5b68f"/></desktop:Extension>
        <uap:Extension Category="windows.protocol"><uap:Protocol Name="other-app"/></uap:Extension>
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
    fn the_manifest_gives_the_schemes_of_its_own_application() {
        assert_eq!(manifest_protocols(TEAMS, "msteams"), vec!["msteams".to_string(), "ms-teams".to_string()], "no file/https/malformed/other category");
        assert_eq!(manifest_protocols(TEAMS, "Other"), vec!["other-app".to_string()]);
        assert!(manifest_protocols(TEAMS, "Plain").is_empty());
        assert!(manifest_protocols(TEAMS, "Missing").is_empty());
        assert!(manifest_protocols("<Package><Applications>", "MSTeams").is_empty(), "broken XML");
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
        let proof = vec!["renandock-prova".to_string()];
        assert_eq!(steps("protocol", "renandock-prova:conversa-42", &proof), vec![Step::Protocol, Step::App]);
        assert_eq!(steps("protocol", "renandock-prova:conversa-42", &[]), vec![Step::App], "a scheme not of the app falls to the app");
        assert_eq!(steps("protocol", "https://example.com", &[]), vec![Step::Protocol, Step::App]);
        assert_eq!(steps("protocol", "file:///C:/x.exe", &proof), vec![Step::App], "an unsafe URI falls to the app");
        assert_eq!(steps("foreground", "conversa=42", &[]), vec![Step::Activator, Step::App]);
        assert_eq!(steps("", "conversa=42", &[]), vec![Step::Activator, Step::App]);
        assert_eq!(steps("background", "x", &[]), vec![Step::Activator, Step::App]);
        assert_eq!(steps("foreground", "", &[]), vec![Step::App], "no argument: just the app");
        assert_eq!(steps("system", "x", &[]), vec![Step::App]);
        assert_eq!(steps("", "", &[]), vec![Step::App], "the old reader: the app as before");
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
        let without: Vec<(String, ButtonKind)> = buttons(Some(&r), &Known::default()).into_iter().map(|b| (b.label, b.kind)).collect();
        assert_eq!(without, vec![("Abrir site".into(), ButtonKind::Protocol)]);
        let with: Vec<(String, ButtonKind)> = buttons(Some(&r), &Known { activator: true, schemes: Vec::new() }).into_iter().map(|b| (b.label, b.kind)).collect();
        assert_eq!(
            with,
            vec![
                ("Abrir site".into(), ButtonKind::Protocol),
                ("Arquivar".into(), ButtonKind::Activator { background: true }),
                ("Abrir".into(), ButtonKind::Activator { background: false })
            ]
        );
    }

    #[test]
    fn a_button_of_another_scheme_shows_only_when_the_package_declares_it() {
        let r = rich(vec![action("Abrir no Teams", "msteams:/l/chat/0/0", "protocol", "")]);
        assert!(buttons(Some(&r), &Known::default()).is_empty(), "not known yet: hidden");
        let k = Known { activator: false, schemes: vec!["msteams".into()] };
        assert_eq!(buttons(Some(&r), &k).len(), 1);
        assert!(wants_lookup(Some(&r)), "a protocol button is worth a look-up");
    }

    #[test]
    fn a_reply_hides_every_button_and_the_old_reader_has_none() {
        let mut r = rich(vec![action("Abrir site", "https://example.com/x", "protocol", "")]);
        r.inputs.push(Input { id: "resposta".into(), kind: "text".into(), placeholder: String::new() });
        assert!(buttons(Some(&r), &Known { activator: true, schemes: Vec::new() }).is_empty());
        assert!(!wants_lookup(Some(&r)));
        assert!(buttons(None, &Known::default()).is_empty());
    }

    #[test]
    fn at_most_three_buttons() {
        let r = rich((0..5).map(|i| action(&format!("B{i}"), "https://example.com", "protocol", "")).collect());
        assert_eq!(buttons(Some(&r), &Known::default()).len(), MAX_BUTTONS);
    }

    #[test]
    fn the_app_is_looked_up_only_for_buttons_that_depend_on_it() {
        assert!(wants_lookup(Some(&rich(vec![action("Arquivar", "x", "background", "")]))));
        assert!(!wants_lookup(Some(&rich(vec![action("Adiar", "snooze", "system", "")]))));
        assert!(!wants_lookup(None));
    }
}
