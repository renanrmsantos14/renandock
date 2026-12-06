//! The global shortcut of the pop-ups (`notif_hotkey` setting, empty = off): the shortcut opens the newest card on the screen (what a
//! click on it does), the same shortcut with Shift dismisses it (what the X does; the notification stays in the bell). No card on the
//! screen: nothing happens.
//!
//! It is registered in the dock's own process (the cards live there), through two slots of `rf_win::hotkey` next to the quick search's:
//! `sync` runs at the dock's start and every time the settings are read again (`host::apply_reloaded`), so a change made in the Settings
//! window is followed without a restart. The key arrives on the hotkey thread and is handed to the UI thread over a channel, the way the
//! quick search does it, so no GPUI entity is touched from there.
//!
//! The Settings window is another process: it cannot ask the dock whether the registration worked. When a shortcut is chosen there,
//! [`chosen`] only tries it (`rf_win::hotkey::probe`) for the message under the field.
//!
//! The logic that decides is plain functions ([`combos`], [`target`]) with tests. Nothing here logs or keeps a notification's text.

use std::sync::Mutex;

use gpui_kit::*;
use rf_win::hotkey::{self, HotkeyError, SLOT_NOTIF_DISMISS, SLOT_NOTIF_OPEN};

use super::notif_popups::{Card, PopupQueue};
use crate::settings::{self, Settings};

/// The shortcut editor records into the pop-ups' shortcut under this name (keymap_editor).
pub const CAPTURE_ACTION: &str = "@notif-hotkey";

/// What a press asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Press {
    Open,
    Dismiss,
}

/// The two shortcuts to register for a configured one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Combos {
    /// The configured shortcut: opens.
    pub open: String,
    /// The same with Shift: dismisses. `None` when the shortcut has Shift already (the two would be one).
    pub dismiss: Option<String>,
}

/// The shortcuts to register for `keys` (GPUI's syntax: "ctrl-alt-n"); `None` for an empty one (nothing is registered).
pub fn combos(keys: &str) -> Option<Combos> {
    let open = keys.trim().to_ascii_lowercase();
    if open.is_empty() {
        return None;
    }
    // where the key starts: after the last '-', or at the trailing '-' of a "ctrl--" (Ctrl and minus)
    let key_at = if open.ends_with("--") { open.len() - 1 } else { open.rfind('-').map_or(0, |i| i + 1) };
    let has_shift = open[..key_at].split('-').any(|m| m == "shift");
    let dismiss = (!has_shift).then(|| format!("{}shift-{}", &open[..key_at], &open[key_at..]));
    Some(Combos { open, dismiss })
}

/// Whether two shortcuts, as the settings hold them, are the same: compared as the registration reads them ("alt-ctrl-n" is
/// "ctrl-alt-n"). An empty or invalid one is the same as nothing.
pub fn same_keys(a: &str, b: &str) -> bool {
    match (hotkey::parse(a), hotkey::parse(b)) {
        (Some((ma, ka)), Some((mb, kb))) => ma.0 == mb.0 && ka == kb,
        _ => false,
    }
}

/// The shortcuts the dock holds for the saved `keys` (the open one and its Shift one): what a probe would find taken.
fn held_by_dock(keys: &str) -> Vec<String> {
    combos(keys).map(|c| std::iter::once(c.open).chain(c.dismiss).collect()).unwrap_or_default()
}

/// The card a press acts on: the newest of the queue (oldest first) that is not on its way out. `leaving` are the ids of the cards
/// whose window is fading away.
pub fn target(cards: &[Card], leaving: &[u32]) -> Option<u32> {
    cards.iter().rev().find(|c| !leaving.contains(&c.id)).map(|c| c.id)
}

/// The shortcut the dock should hold for these settings: only while the dock's own pop-ups are on (there are no cards otherwise, and the
/// shortcut would be taken from the other programs for nothing).
fn wanted(s: &Settings) -> Option<String> {
    // (this runs in the dock process: the dock is on by being here, whatever the switch says)
    keys_if(s.dock_own_notifications && s.dock_own_popups, &s.notif_hotkey)
}

/// The quick search's shortcut while it is on.
fn quick_keys(s: &Settings) -> Option<String> {
    keys_if(s.quick_search, &s.quick_search_keys)
}

/// `keys` trimmed and in lower case while `on`; `None` when off or empty.
fn keys_if(on: bool, keys: &str) -> Option<String> {
    on.then(|| keys.trim().to_ascii_lowercase()).filter(|k| !k.is_empty())
}

/// The shortcut held now (`None`: none) and why it does not work, if it doesn't.
struct State {
    /// The notification shortcut and the quick search's one it was registered against (the clash check depends on both).
    held: Option<(Option<String>, Option<String>)>,
    problem: Option<HotkeyError>,
}

static STATE: Mutex<State> = Mutex::new(State { held: None, problem: None });

fn state() -> std::sync::MutexGuard<'static, State> {
    STATE.lock().unwrap_or_else(|p| p.into_inner())
}

/// Why the configured shortcut does not work, if it doesn't (in the dock: what registering said; in the Settings window: what trying
/// it said when it was chosen, or that it is no shortcut at all).
pub fn problem(s: &Settings) -> Option<HotkeyError> {
    let keys = s.notif_hotkey.trim();
    if keys.is_empty() {
        return None;
    }
    if hotkey::parse(keys).is_none() {
        return Some(HotkeyError::Invalid);
    }
    state().problem.clone()
}

/// Registers what `want` says (and gives the old ones back). `Taken` for the quick search's own shortcut: it is in use.
fn register(want: Option<&str>, quick: Option<&str>) -> Result<(), HotkeyError> {
    let _ = hotkey::set_for(SLOT_NOTIF_DISMISS, None);
    let Some(keys) = want else {
        return hotkey::set_for(SLOT_NOTIF_OPEN, None);
    };
    if quick.is_some_and(|q| same_keys(q, keys)) {
        let _ = hotkey::set_for(SLOT_NOTIF_OPEN, None);
        return Err(HotkeyError::Taken);
    }
    let Some(c) = combos(keys) else { return hotkey::set_for(SLOT_NOTIF_OPEN, None) };
    hotkey::set_for(SLOT_NOTIF_OPEN, Some(&c.open))?;
    // (the open shortcut stays when the Shift one is not free: it is the one the user asked for)
    match c.dismiss.as_deref() {
        Some(d) => hotkey::set_for(SLOT_NOTIF_DISMISS, Some(d)),
        None => Ok(()),
    }
}

/// The settings were read: holds the configured shortcut (or none). Waits for the hotkey thread, a few microseconds.
pub fn sync(s: &Settings) {
    let want = wanted(s);
    let quick = quick_keys(s);
    let mut st = state();
    // (a shortcut another program held is tried again: it may have let it go; the quick search taking the same keys is a change too)
    let now = (want, quick);
    if st.held.as_ref() == Some(&now) && st.problem.is_none() {
        return;
    }
    let (want, quick) = now;
    let r = register(want.as_deref(), quick.as_deref());
    if let Err(e) = &r {
        // (the shortcut is the user's own setting, not a notification's text: it may be named)
        log::warn!("notification shortcut {want:?}: {e:?}");
    }
    st.problem = r.err();
    st.held = Some((want, quick));
}

/// Gives the shortcuts back (the dock ends).
pub fn stop() {
    let mut st = state();
    let _ = hotkey::set_for(SLOT_NOTIF_OPEN, None);
    let _ = hotkey::set_for(SLOT_NOTIF_DISMISS, None);
    st.held = Some((None, None));
    st.problem = None;
}

/// Routes the presses to the pop-ups and registers the configured shortcut (the dock's start).
pub fn init(cx: &mut App) {
    let (tx, mut rx) = futures::channel::mpsc::unbounded::<Press>();
    let tx_open = tx.clone();
    hotkey::set_handler_for(SLOT_NOTIF_OPEN, move || {
        let _ = tx_open.unbounded_send(Press::Open);
    });
    hotkey::set_handler_for(SLOT_NOTIF_DISMISS, move || {
        let _ = tx.unbounded_send(Press::Dismiss);
    });
    cx.spawn(async move |cx| {
        use futures::StreamExt;
        while let Some(press) = rx.next().await {
            cx.update(|cx| super::notif_popup_view::hotkey_press(press == Press::Dismiss, cx));
        }
    })
    .detach();
    if let Some(s) = cx.try_global::<Settings>() {
        sync(s);
    }
}

/// The Settings window recorded `keys` for the shortcut (empty: off): it is tried for the message under the field, then saved; the dock
/// takes it when it reads the settings again.
pub fn chosen(keys: String, cx: &mut App) {
    let keys = keys.trim().to_ascii_lowercase();
    let s = cx.global::<Settings>();
    // (the same shortcut as the one saved is the dock's own: trying it here would only find it taken)
    if !same_keys(&keys, &s.notif_hotkey) {
        let quick = quick_keys(s);
        let held = held_by_dock(&s.notif_hotkey);
        state().problem = try_keys(&keys, quick.as_deref(), &held).err();
    }
    settings::update(cx, |s| s.notif_hotkey = keys);
}

/// Whether `keys` could be registered now, without keeping it. A shortcut in `held` (the dock's own, from the saved setting) is not
/// probed: the dock holds it, so the probe would find it taken.
fn try_keys(keys: &str, quick: Option<&str>, held: &[String]) -> Result<(), HotkeyError> {
    let Some(c) = combos(keys) else { return Ok(()) };
    if quick.is_some_and(|q| same_keys(q, keys)) {
        return Err(HotkeyError::Taken);
    }
    let free = |k: &str| if held.iter().any(|h| same_keys(h, k)) { Ok(()) } else { hotkey::probe(k) };
    free(&c.open)?;
    match c.dismiss.as_deref() {
        Some(d) => free(d),
        None => Ok(()),
    }
}

/// The queue the presses read.
pub(super) fn queue_cards(cx: &App) -> Vec<Card> {
    cx.try_global::<PopupQueue>().map(|q| q.items().to_vec()).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use rf_win::toasts::Toast;
    // (the glob above brings gpui's `test`: the tests here are plain ones)
    use std::prelude::v1::test;

    fn toast(id: u32, app_id: &str, title: &str) -> Toast {
        Toast { id, app_id: app_id.into(), app: "App".into(), title: title.into(), body: String::new(), created: 0, rich: None }
    }

    fn cards(of: &[(u32, &str)]) -> Vec<Card> {
        let mut cards = Vec::new();
        super::super::notif_popups::add(&mut cards, of.iter().map(|(id, app)| toast(*id, app, &format!("t{id}"))).collect(), 20);
        cards
    }

    #[test]
    fn the_shortcut_registers_with_and_without_shift() {
        assert_eq!(combos("ctrl-alt-n"), Some(Combos { open: "ctrl-alt-n".into(), dismiss: Some("ctrl-alt-shift-n".into()) }));
        assert_eq!(combos("  Alt-F5 "), Some(Combos { open: "alt-f5".into(), dismiss: Some("alt-shift-f5".into()) }));
        assert_eq!(combos("ctrl--"), Some(Combos { open: "ctrl--".into(), dismiss: Some("ctrl-shift--".into()) }));
        assert_eq!(combos("win-space").and_then(|c| c.dismiss), Some("win-shift-space".into()));
        // Shift already in it: the Shift one would be the same shortcut, so only the base is registered
        assert_eq!(combos("ctrl-shift-k"), Some(Combos { open: "ctrl-shift-k".into(), dismiss: None }));
        assert_eq!(combos("shift-alt-k").and_then(|c| c.dismiss), None);
        // a key that is only named "shift"-like is not a modifier
        assert!(combos("ctrl-f1").and_then(|c| c.dismiss).is_some());
        // off
        assert_eq!(combos(""), None);
        assert_eq!(combos("   "), None);
    }

    #[test]
    fn the_quick_search_shortcut_is_in_use() {
        assert!(same_keys("alt-space", "Alt-Space "));
        assert!(!same_keys("alt-space", "alt-n"));
        assert!(!same_keys("", ""), "two empty shortcuts are not a clash");
        assert_eq!(try_keys("alt-space", Some("alt-space"), &[]), Err(HotkeyError::Taken));
        assert_eq!(try_keys("", Some("alt-space"), &[]), Ok(()));
        assert_eq!(try_keys("n", None, &[]), Err(HotkeyError::Invalid));
    }

    #[test]
    fn the_same_keys_in_another_order_are_the_same_shortcut() {
        assert!(same_keys("alt-ctrl-n", "ctrl-alt-n"));
        assert!(same_keys("Shift-Ctrl-K", " ctrl-shift-k "));
        assert!(!same_keys("ctrl-alt-n", "ctrl-alt-m"));
        assert!(!same_keys("ctrl-n", "ctrl-alt-n"));
        assert!(!same_keys("n", "n"), "no modifier: not a shortcut");
        assert!(!same_keys("", ""));
    }

    #[test]
    fn the_dismiss_variant_of_the_saved_shortcut_is_not_probed() {
        let held = held_by_dock("ctrl-alt-n");
        assert_eq!(held, vec!["ctrl-alt-n".to_string(), "ctrl-alt-shift-n".to_string()]);
        // choosing the Shift variant: both of its keys are the dock's own (nothing to probe)
        assert_eq!(try_keys("ctrl-alt-shift-n", None, &held), Ok(()));
        // and the order of the modifiers does not matter
        assert_eq!(try_keys("shift-alt-ctrl-n", None, &held), Ok(()));
        assert!(held_by_dock("").is_empty());
    }

    #[test]
    fn a_press_acts_on_the_newest_card_that_is_not_leaving() {
        assert_eq!(target(&[], &[]), None);
        let c = cards(&[(1, "a"), (2, "b"), (3, "c")]);
        assert_eq!(target(&c, &[]), Some(3));
        // the newest is fading away: the one before it
        assert_eq!(target(&c, &[3]), Some(2));
        assert_eq!(target(&c, &[3, 2, 1]), None);
        // a card that heard something again is the newest (it goes to the end of the queue)
        let mut c = cards(&[(1, "a"), (2, "b")]);
        super::super::notif_popups::add(&mut c, vec![toast(3, "a", "t1")], 20);
        assert_eq!(target(&c, &[]), Some(1));
    }

    #[test]
    fn the_dock_holds_the_shortcut_only_with_its_own_pop_ups() {
        let mut s = Settings { dock_own_notifications: true, dock_own_popups: true, notif_hotkey: " Ctrl-Alt-N ".into(), ..Default::default() };
        assert_eq!(wanted(&s), Some("ctrl-alt-n".into()));
        s.dock_own_popups = false;
        assert_eq!(wanted(&s), None);
        s.dock_own_popups = true;
        s.notif_hotkey = String::new();
        assert_eq!(wanted(&s), None, "empty: nothing registered");
        s.notif_hotkey = "ctrl-alt-n".into();
        s.dock_own_notifications = false;
        assert_eq!(wanted(&s), None);
    }
}
