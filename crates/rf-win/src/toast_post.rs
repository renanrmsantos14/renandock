//! Our own toast notifications (Ferry's questions and arrivals). `toasts` reads other programs' notifications; this module posts ours.
//!
//! Windows shows a toast only for an AppUserModelID that a Start menu shortcut carries: the installed app has one (Velopack's
//! shortcut, `velopack.renandock`), a build run from the source tree has none, and then [`show`] fails and the caller asks in a
//! window of its own instead. It fails too when the user turned notifications off for us or altogether.
//!
//! The buttons' answers come back through the toast's Activated event while this process runs. There is no COM activator, so a
//! click after the process ended does nothing (Ferry's questions live only while it runs anyway).
//!
//! Every text that goes into the toast is escaped: device and file names come from other machines and must never be read as XML.

use std::sync::Mutex;

use windows::Data::Xml::Dom::XmlDocument;
use windows::Foundation::TypedEventHandler;
use windows::UI::Notifications::{NotificationSetting, ToastActivatedEventArgs, ToastNotification, ToastNotificationManager};
use windows::core::{HSTRING, IInspectable, Interface};

const GROUP: &str = "renandock";

/// The toasts shown and not yet taken away (app id, tag, toast), oldest first: kept so their Activated handlers stay alive.
static LIVE: Mutex<Vec<(String, String, ToastNotification)>> = Mutex::new(Vec::new());

/// At most this many toasts of one app keep their click alive: a notice program that posts all day must not grow the list for ever.
/// The oldest lose their handler (they stay in the notification list, and a click on them does nothing).
const LIVE_PER_APP: usize = 50;

/// Adds `item` to `live` (replacing the one with the same tag) and lets go of the oldest of `app_id` beyond `cap`.
fn keep<T>(live: &mut Vec<(String, String, T)>, app_id: &str, tag: &str, item: T, cap: usize) {
    live.retain(|(_, t, _)| t != tag);
    live.push((app_id.to_string(), tag.to_string(), item));
    let of_app = live.iter().filter(|(a, _, _)| a == app_id).count();
    let mut extra = of_app.saturating_sub(cap);
    live.retain(|(a, _, _)| {
        let drop = extra > 0 && a == app_id;
        extra -= usize::from(drop);
        !drop
    });
}

pub struct Button {
    pub label: String,
    /// What `on_activate` gets when it is pressed.
    pub argument: String,
}

/// What a toast says and offers.
pub struct Toast<'a> {
    /// Names it: a later toast with the same tag replaces it, [`remove`] takes it away.
    pub tag: &'a str,
    pub title: &'a str,
    pub lines: &'a [&'a str],
    /// What `on_activate` gets for a click on the toast itself.
    pub launch: &'a str,
    pub buttons: &'a [Button],
    /// Stays on screen until it is answered (a question), instead of going to the notification list after a few seconds.
    pub stays: bool,
}

/// Shows a toast. `on_activate` (called on a thread of Windows') gets the argument of the button pressed, or `launch`.
pub fn show(app_id: &str, toast: &Toast, on_activate: impl Fn(String) + Send + Sync + 'static) -> windows::core::Result<()> {
    let notifier = ToastNotificationManager::CreateToastNotifierWithId(&HSTRING::from(app_id))?;
    if notifier.Setting()? != NotificationSetting::Enabled {
        return Err(windows::core::Error::from_hresult(windows::Win32::Foundation::E_ACCESSDENIED));
    }
    let doc = XmlDocument::new()?;
    doc.LoadXml(&HSTRING::from(xml(toast)))?;
    let n = ToastNotification::CreateToastNotification(&doc)?;
    n.SetTag(&HSTRING::from(toast.tag))?;
    n.SetGroup(&HSTRING::from(GROUP))?;
    n.Activated(&TypedEventHandler::<ToastNotification, IInspectable>::new(move |_, args| {
        if let Some(args) = args.as_ref()
            && let Ok(args) = args.cast::<ToastActivatedEventArgs>()
            && let Ok(a) = args.Arguments()
        {
            on_activate(a.to_string());
        }
        Ok(())
    }))?;
    notifier.Show(&n)?;
    keep(&mut LIVE.lock().unwrap_or_else(|e| e.into_inner()), app_id, toast.tag, n, LIVE_PER_APP);
    Ok(())
}

/// Registers an AppUserModelID of ours in `HKCU\Software\Classes\AppUserModelId\<app_id>` with the name Windows shows for it
/// (the notification list, Settings > Notifications): toasts posted under it need no Start menu shortcut. Idempotent. `icon` is
/// the path of an image file, left out when there is none.
pub fn register_app_id(app_id: &str, display_name: &str, icon: Option<&str>) -> windows::core::Result<()> {
    let key = windows_registry::CURRENT_USER.create(format!(r"Software\Classes\AppUserModelId\{app_id}"))?;
    key.set_string("DisplayName", display_name)?;
    if let Some(icon) = icon {
        key.set_string("IconUri", icon)?;
    }
    Ok(())
}

/// Takes back [`register_app_id`] (the key and its name). One that is not there is no error.
pub fn unregister_app_id(app_id: &str) -> windows::core::Result<()> {
    match windows_registry::CURRENT_USER.remove_tree(format!(r"Software\Classes\AppUserModelId\{app_id}")) {
        Err(e) if e.code() == windows::Win32::Foundation::ERROR_FILE_NOT_FOUND.to_hresult() => Ok(()),
        r => r,
    }
}

/// Joins the calling thread (a worker of ours that posts toasts) to the multithreaded apartment, so the Activated handlers of its
/// toasts are delivered without a message loop. Harmless if the thread already has an apartment.
pub fn join_mta() {
    // SAFETY: plain COM initialisation of the calling thread.
    unsafe {
        let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED);
    }
}

/// Takes a toast away (answered elsewhere, or no longer asked).
pub fn remove(app_id: &str, tag: &str) {
    LIVE.lock().unwrap_or_else(|e| e.into_inner()).retain(|(_, t, _)| t != tag);
    if let Ok(history) = ToastNotificationManager::History() {
        let _ = history.RemoveGroupedTagWithId(&HSTRING::from(tag), &HSTRING::from(GROUP), &HSTRING::from(app_id));
    }
}

/// The toast's XML (`ToastGeneric`). Pure, for the tests.
pub fn xml(t: &Toast) -> String {
    let mut s = String::new();
    s.push_str(&format!(r#"<toast launch="{}""#, escape(t.launch)));
    if t.stays {
        s.push_str(r#" scenario="reminder""#);
    }
    s.push_str(r#"><visual><binding template="ToastGeneric">"#);
    s.push_str(&format!("<text>{}</text>", escape(t.title)));
    for line in t.lines.iter().take(2) {
        s.push_str(&format!("<text>{}</text>", escape(line)));
    }
    s.push_str("</binding></visual>");
    if !t.buttons.is_empty() {
        s.push_str("<actions>");
        for b in t.buttons.iter().take(5) {
            s.push_str(&format!(r#"<action content="{}" arguments="{}" activationType="foreground"/>"#, escape(&b.label), escape(&b.argument)));
        }
        s.push_str("</actions>");
    }
    s.push_str("</toast>");
    s
}

/// XML text and attribute escaping. Control characters (other than tab) are dropped: XML 1.0 has no place for them.
pub fn escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            '\t' => out.push(c),
            c if c.is_control() => {}
            c => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_app_keeps_at_most_its_cap_of_live_toasts_and_loses_the_oldest() {
        let mut live = Vec::new();
        keep(&mut live, "ferry", "q1", (), 2);
        for tag in ["a", "b", "c"] {
            keep(&mut live, "betinhos", tag, (), 2);
        }
        let tags: Vec<&str> = live.iter().map(|(_, t, _)| t.as_str()).collect();
        assert_eq!(tags, ["q1", "b", "c"], "the other app's toast stays");
        keep(&mut live, "betinhos", "b", (), 2);
        let tags: Vec<&str> = live.iter().map(|(_, t, _)| t.as_str()).collect();
        assert_eq!(tags, ["q1", "c", "b"], "the same tag replaces, and counts once");
    }

    #[test]
    fn names_from_other_machines_cannot_break_out_of_the_xml() {
        let evil = r#"Mac"/><action content="x" arguments="ferry:yes:1"/><text>"#;
        let t = Toast {
            tag: "q",
            title: evil,
            lines: &["a & b <c>", "it's"],
            launch: "ferry:open:q",
            buttons: &[Button { label: "Kabul et".into(), argument: "ferry:yes:q".into() }],
            stays: true,
        };
        let x = xml(&t);
        assert_eq!(x.matches("<action ").count(), 1, "{x}");
        assert!(x.contains("Mac&quot;/&gt;&lt;action"), "{x}");
        assert!(x.contains("a &amp; b &lt;c&gt;") && x.contains("it&apos;s"), "{x}");
        assert!(x.contains(r#"scenario="reminder""#));
        // and Windows' own parser takes it
        let doc = XmlDocument::new().unwrap();
        doc.LoadXml(&HSTRING::from(x)).unwrap();
    }

    #[test]
    fn control_characters_are_dropped() {
        assert_eq!(escape("a\u{0}b\u{1b}c\td"), "abc\td");
    }
}
