//! The logic of the dock's own pop-ups (no window: the window is drawn from [`PopupQueue`]).
//!
//! The fast path of `rf_win::toasts::hint` (on while `dock_own_notifications` and `dock_own_popups` are both on) reads the whole list
//! soon after Windows' notification folder changes and hands over a [`FullRead`]: the notifications that are NEW, and the program of
//! each notification of the list. [`handle`] then, for every new one:
//! 1. `banner_life::silence_new`: a program seen for the first time is silenced at once (the registry work and the "already
//!    silenced" check are there), so Windows' banner does not show next to ours;
//! 2. looks up the program's rule ([`rule_for`]) and [`route`]s it: `Show` goes to the [`PopupQueue`]; `Bell`, `Ignore` and `Windows`
//!    do nothing here (the bell and Windows' own banner take care of them);
//! 3. logs, once per pop-up and without any text, how long after the notification was created it reached the queue.
//!
//! It also keeps the bell's dot: the count is the list minus the programs whose rule is `Ignore` ([`counted`]).
//!
//! THE QUEUE is a [`Global`]: the window (task 4) draws `cx.global::<PopupQueue>().items()` and redraws from
//! `cx.observe_global::<PopupQueue>(..)`, which fires on every change made through this module's functions. It takes what it shows
//! with [`dismiss`] / [`clear`]. The texts live here only while queued (at most [`QUEUE_CAP`] cards); they are never logged.
//!
//! THE CARDS: the queue holds [`Card`]s, not notifications. A conversation is one card ([`group_key`]: the program plus the
//! notification's group when the app gave one, else its title): a notification that arrives for a key that already has a card joins it
//! (the card shows the newest and counts the earlier ones, and its time on the screen starts again, see [`Card::rev`]); one that the
//! app swapped (same tag and group, which Windows stores as a row with a new `Id`) takes the place of the old one, so the count does
//! not rise; one that has left Windows' list (taken back by the app, read elsewhere) leaves its card ([`prune`]), and a card with
//! nothing left goes. The limits ([`QUEUE_CAP`], the user's maximum) count cards.
//!
//! SNOOZE: the clock button of a card takes the whole card off the screen and brings its notifications back as a card after
//! [`snooze_secs`] (1 h; `RENANDOCK_SNOOZE_SECS`, 1..=86400, changes it for tests and proofs), if they are still in Windows' list. It lives
//! only in this process's memory ([`SnoozeState`]: the ids with their time, plus the notifications themselves, which are the user's
//! texts and are never logged or saved): closing the dock loses it, and the notifications stay in the bell. What brings them back is
//! every full read ([`handle`]) and, for a quiet list, one timer that wakes at the next time due ([`arm`]) and asks Windows for the
//! ids it lists then. The bell's panel shows "snoozed until HH:MM" from [`snoozed_until`].

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::OnceLock;
use std::time::Duration;

use gpui_kit::*;
use rf_win::toasts::hint::FullRead;
use rf_win::toasts::{self, Toast};

use crate::settings::{self, NotifRule, Settings, is_muted, rule_for};

/// The most cards waiting to be drawn; the oldest are dropped (they are still in the bell).
pub const QUEUE_CAP: usize = 20;

/// What a rule means for the pop-up.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Route {
    /// Draw the dock's pop-up.
    Popup,
    /// Nothing from here.
    Quiet,
}

pub fn route(rule: NotifRule) -> Route {
    match rule {
        NotifRule::Show => Route::Popup,
        NotifRule::Bell | NotifRule::Ignore | NotifRule::Windows => Route::Quiet,
    }
}

/// What a program's notification gets: its rule's route, unless the program is silenced at `now` (`Settings::notif_muted_until`):
/// that is a layer over the rule and sends it to the bell alone, as the "Bell only" rule does (no pop-up from the dock; Windows'
/// own banner is kept silenced as for every program the dock has taken over).
pub fn route_of(rules: &BTreeMap<String, NotifRule>, muted: &BTreeMap<String, i64>, now: i64, aumid: &str) -> Route {
    if is_muted(muted, aumid, now) { Route::Quiet } else { route(rule_for(rules, aumid)) }
}

/// The notifications that get a pop-up, in the order given.
pub fn popups_for(rules: &BTreeMap<String, NotifRule>, muted: &BTreeMap<String, i64>, now: i64, fresh: Vec<Toast>) -> Vec<Toast> {
    fresh.into_iter().filter(|t| route_of(rules, muted, now, &t.app_id) == Route::Popup).collect()
}

/// The count for the bell's dot: every notification of the list except those of programs the user told to ignore.
pub fn counted(rules: &BTreeMap<String, NotifRule>, apps: &[String]) -> usize {
    apps.iter().filter(|a| rule_for(rules, a) != NotifRule::Ignore).count()
}

/// Some program has the `Ignore` rule saved (the dot's count then needs the full reads even with the pop-ups off).
pub fn any_ignored(rules: &BTreeMap<String, NotifRule>) -> bool {
    rules.values().any(|r| *r == NotifRule::Ignore)
}

/// The list of the bell's panel: the notifications of programs the user told to ignore are not in it. Applied before grouping.
pub fn without_ignored(rules: &BTreeMap<String, NotifRule>, toasts: Vec<Toast>) -> Vec<Toast> {
    if !any_ignored(rules) {
        return toasts;
    }
    toasts.into_iter().filter(|t| rule_for(rules, &t.app_id) != NotifRule::Ignore).collect()
}

/// The most notifications one card keeps (the older ones are let go; the count stops there).
pub const CARD_KEEP: usize = 99;

/// One pop-up card: a conversation. `toasts` are its notifications, oldest first; the card is never empty.
#[derive(Clone)]
pub struct Card {
    /// Stable for the card's life (the id of the notification that made it): what the window and the clock are tied to.
    pub id: u32,
    key: String,
    pub toasts: Vec<Toast>,
    /// Goes up at every change of what the card holds (one more, one swapped, one gone): the window starts its time again.
    pub rev: u32,
}

impl std::fmt::Debug for Card {
    /// Ids and counts only (the key holds a title).
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Card #{} ({} notifications, rev {})", self.id, self.toasts.len(), self.rev)
    }
}

impl Card {
    fn new(t: Toast, key: String) -> Card {
        Card { id: t.id, key, toasts: vec![t], rev: 0 }
    }

    /// The notification the card shows.
    pub fn newest(&self) -> &Toast {
        self.toasts.last().expect("a card is never empty")
    }

    /// How many notifications came before the newest (the `+N` of the card).
    pub fn earlier(&self) -> usize {
        self.toasts.len().saturating_sub(1)
    }

    fn touch(&mut self) {
        self.rev = self.rev.wrapping_add(1);
    }
}

/// What makes two notifications one conversation: the program (whatever the letter case) and the notification's group when the app
/// gave one (a tag alone names one message, not a conversation), else its title.
pub fn group_key(t: &Toast) -> String {
    let which = match t.rich.as_deref() {
        Some(r) if !r.group.trim().is_empty() => format!("g:{}", r.group),
        _ => format!("t:{}", t.title),
    };
    format!("{}\u{1}{which}", t.app_id.to_lowercase())
}

/// `a` is the app swapping its own notification `b`: the same program, tag and group (the tag is not empty). Without the database's
/// fields there is no way to know, and a notification is then a new one.
fn same_slot(a: &Toast, b: &Toast) -> bool {
    match (a.rich.as_deref(), b.rich.as_deref()) {
        (Some(x), Some(y)) => !x.tag.is_empty() && x.tag == y.tag && x.group == y.group && a.app_id.eq_ignore_ascii_case(&b.app_id),
        _ => false,
    }
}

/// Whether `a` arrived after `b`: by the time, and by Windows' number (which grows) within a second or when a time is missing.
fn arrived_after(a: &Toast, b: &Toast) -> bool {
    if a.created == 0 || b.created == 0 || a.created == b.created {
        return a.id > b.id;
    }
    a.created > b.created
}

/// Puts `new` (in order of arrival) in the cards, then drops the oldest cards above `cap`.
pub fn add(cards: &mut Vec<Card>, new: Vec<Toast>, cap: usize) {
    for t in new {
        let swapped = cards.iter().enumerate().find_map(|(ci, c)| c.toasts.iter().position(|old| same_slot(old, &t)).map(|ti| (ci, ti)));
        if let Some((ci, ti)) = swapped {
            // (in the old one's place: a progress bar that goes on updating does not move the stack)
            cards[ci].toasts[ti] = t;
            cards[ci].touch();
            continue;
        }
        let key = group_key(&t);
        // (a read the database was busy for has no group: the notification then joins the card of its program that has its title,
        // not a second card of the same conversation)
        let by_title = || {
            cards.iter().position(|c| t.rich.is_none() && c.newest().app_id.eq_ignore_ascii_case(&t.app_id) && c.toasts.iter().any(|o| o.title == t.title))
        };
        match cards.iter().position(|c| c.key == key).or_else(by_title) {
            Some(ci) => {
                // (the card that has just heard something is the newest one)
                let mut c = cards.remove(ci);
                // (in order of arrival: one that comes back from a snooze goes before what arrived meanwhile, so the card's newest is
                // still the newest)
                let at = c.toasts.iter().position(|old| arrived_after(old, &t)).unwrap_or(c.toasts.len());
                c.toasts.insert(at, t);
                if c.toasts.len() > CARD_KEEP {
                    c.toasts.remove(0);
                }
                c.touch();
                cards.push(c);
            }
            None => cards.push(Card::new(t, key)),
        }
    }
    if cards.len() > cap {
        cards.drain(..cards.len() - cap);
    }
}

/// Some notification of the cards is not in `present` (the ids Windows' list has now).
pub fn is_stale(cards: &[Card], present: &HashSet<u32>) -> bool {
    cards.iter().flat_map(|c| c.toasts.iter()).any(|t| !present.contains(&t.id))
}

/// Takes out of the cards the notifications that are not in `present`; a card left empty goes. Returns whether anything changed.
pub fn prune(cards: &mut Vec<Card>, present: &HashSet<u32>) -> bool {
    let mut changed = false;
    for c in cards.iter_mut() {
        let before = c.toasts.len();
        c.toasts.retain(|t| present.contains(&t.id));
        if c.toasts.len() != before {
            c.touch();
            changed = true;
        }
    }
    cards.retain(|c| !c.toasts.is_empty());
    changed
}

/// The cards waiting to be drawn, oldest first. Observe it with `cx.observe_global::<PopupQueue>`.
#[derive(Default)]
pub struct PopupQueue {
    items: Vec<Card>,
}

impl Global for PopupQueue {}

impl PopupQueue {
    pub fn items(&self) -> &[Card] {
        &self.items
    }
}

/// Puts the queue in place (idempotent). Called when the fast path starts; the window may call it too.
pub fn init(cx: &mut App) {
    if !cx.has_global::<PopupQueue>() {
        cx.set_global(PopupQueue::default());
    }
}

/// The window drew this card away (time out, X, click): it leaves the queue, with everything it held.
pub fn dismiss(id: u32, cx: &mut App) {
    if cx.has_global::<PopupQueue>() && cx.global::<PopupQueue>().items.iter().any(|c| c.id == id) {
        cx.global_mut::<PopupQueue>().items.retain(|c| c.id != id);
    }
}

/// Empties the queue (the feature went off).
pub fn clear(cx: &mut App) {
    if cx.has_global::<PopupQueue>() && !cx.global::<PopupQueue>().items.is_empty() {
        cx.global_mut::<PopupQueue>().items.clear();
    }
}

/// What one read does to the cards, in the order [`handle`] needs it: the new notifications go in first, then the ones that are not
/// in the list any more (`present`: the ids Windows' list holds now, `None` when the list could not be read) go out. In that order an
/// app swapping its notification (same tag and group, a new id; the old id is already off the list in the same read) finds the old one
/// in its card and takes its place: the card keeps its id and its count.
pub fn apply_read(cards: &mut Vec<Card>, new: Vec<Toast>, present: Option<&HashSet<u32>>, cap: usize) {
    add(cards, new, cap);
    if let Some(present) = present {
        prune(cards, present);
    }
}

/// Whether [`apply_read`] would change anything (the global is touched only then: touching it tells the window, which should hear
/// only of a real change).
fn read_changes(cards: &[Card], new: &[Toast], present: Option<&HashSet<u32>>) -> bool {
    !new.is_empty() || present.is_some_and(|p| is_stale(cards, p))
}

/// [`apply_read`] on the queue.
fn update_queue(new: Vec<Toast>, present: Option<&HashSet<u32>>, cx: &mut App) {
    if !new.is_empty() {
        init(cx);
    }
    if !cx.has_global::<PopupQueue>() || !read_changes(&cx.global::<PopupQueue>().items, &new, present) {
        return;
    }
    apply_read(&mut cx.global_mut::<PopupQueue>().items, new, present, QUEUE_CAP);
}

// ---------------------------------------------------------------- snooze

/// How long a snoozed card stays away.
pub const SNOOZE_SECS: i64 = 3600;
/// Changes the snooze for a test or a proof: whole seconds, 1 to 86400 (anything else is ignored). Read once.
pub const SNOOZE_ENV: &str = "RENANDOCK_SNOOZE_SECS";
/// When Windows' list could not be had at the time due, it is asked again after this many seconds.
const SNOOZE_RETRY_SECS: u64 = 10;

/// The snooze's length from the value of [`SNOOZE_ENV`].
pub fn snooze_secs_from(value: Option<&str>) -> i64 {
    value.and_then(|v| v.trim().parse::<i64>().ok()).filter(|n| (1..=86_400).contains(n)).unwrap_or(SNOOZE_SECS)
}

/// How long a snooze lasts in this process.
pub fn snooze_secs() -> i64 {
    static SECS: OnceLock<i64> = OnceLock::new();
    *SECS.get_or_init(|| snooze_secs_from(std::env::var(SNOOZE_ENV).ok().as_deref()))
}

/// The snoozed notifications' ids and the Unix second each comes back at. Pure: the clock is passed in.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Snoozed {
    until: Vec<(u32, i64)>,
}

impl Snoozed {
    /// Puts `ids` away until `until` (one already snoozed gets the new time).
    pub fn snooze(&mut self, ids: &[u32], until: i64) {
        for &id in ids {
            match self.until.iter_mut().find(|(i, _)| *i == id) {
                Some(e) => e.1 = until,
                None => self.until.push((id, until)),
            }
        }
    }

    /// When the notification comes back, if it is snoozed.
    pub fn until_of(&self, id: u32) -> Option<i64> {
        self.until.iter().find(|(i, _)| *i == id).map(|(_, u)| *u)
    }

    pub fn is_empty(&self) -> bool {
        self.until.is_empty()
    }

    /// The earliest time something comes back.
    pub fn next_due(&self) -> Option<i64> {
        self.until.iter().map(|(_, u)| *u).min()
    }

    /// At `now`: forgets the notifications that are not in `present` (they left Windows' list while snoozed) and returns those whose
    /// time has come (and are still listed), which are no longer snoozed. Each comes back once, in the order of their times.
    pub fn due(&mut self, now: i64, present: &HashSet<u32>) -> Vec<u32> {
        self.until.retain(|(id, _)| present.contains(id));
        let mut back: Vec<(u32, i64)> = self.until.iter().copied().filter(|(_, u)| *u <= now).collect();
        self.until.retain(|(_, u)| *u > now);
        back.sort_by_key(|(_, u)| *u);
        back.into_iter().map(|(id, _)| id).collect()
    }

    /// Forgets everything.
    pub fn clear(&mut self) {
        self.until.clear();
    }
}

/// What the dock keeps of the snoozed cards, in memory only: the model, the notifications themselves (to draw the card again) and the
/// number of the last timer set (an older timer that wakes does nothing) and the time it was set for (one timer per time due).
#[derive(Default)]
pub struct SnoozeState {
    model: Snoozed,
    held: HashMap<u32, Toast>,
    timer: u64,
    armed: Option<i64>,
}

impl Global for SnoozeState {}

impl SnoozeState {
    fn put_away(&mut self, toasts: Vec<Toast>, until: i64) {
        let ids: Vec<u32> = toasts.iter().map(|t| t.id).collect();
        self.model.snooze(&ids, until);
        for t in toasts {
            self.held.insert(t.id, t);
        }
    }

    /// The notifications that come back at `now`, in order of arrival; the ones that left Windows' list are let go.
    fn take_back(&mut self, now: i64, present: &HashSet<u32>) -> Vec<Toast> {
        let ids = self.model.due(now, present);
        let model = &self.model;
        self.held.retain(|id, _| model.until_of(*id).is_some() || ids.contains(id));
        let mut back: Vec<Toast> = ids.iter().filter_map(|id| self.held.remove(id)).collect();
        back.sort_by_key(|t| (t.created, t.id));
        back
    }
}

/// When the notification comes back, if it is snoozed (for the bell's panel).
pub fn snoozed_until(id: u32, cx: &App) -> Option<i64> {
    cx.try_global::<SnoozeState>().and_then(|s| s.model.until_of(id))
}

/// The clock button of a card: the whole card leaves the screen and its notifications come back after [`snooze_secs`].
pub fn snooze_card(id: u32, cx: &mut App) {
    if !cx.has_global::<PopupQueue>() {
        return;
    }
    let Some(card) = cx.global::<PopupQueue>().items.iter().find(|c| c.id == id).cloned() else { return };
    if !cx.has_global::<SnoozeState>() {
        cx.set_global(SnoozeState::default());
    }
    let until = settings::now_unix() + snooze_secs();
    cx.global_mut::<SnoozeState>().put_away(card.toasts, until);
    dismiss(id, cx);
    arm(cx);
}

/// Sets the one timer that wakes at the next time due (an older one is made void). Nothing runs while nothing is snoozed.
fn arm(cx: &mut App) {
    let Some((next, armed)) = cx.try_global::<SnoozeState>().and_then(|s| s.model.next_due().map(|n| (n, s.armed))) else { return };
    if armed == Some(next) {
        return;
    }
    let wait = u64::try_from(next - settings::now_unix()).unwrap_or(0);
    schedule(wait, Some(next), cx);
}

fn schedule(wait_secs: u64, for_time: Option<i64>, cx: &mut App) {
    let me = {
        let s = cx.global_mut::<SnoozeState>();
        s.timer = s.timer.wrapping_add(1);
        s.armed = for_time;
        s.timer
    };
    cx.spawn(async move |cx| {
        cx.background_executor().timer(Duration::from_secs(wait_secs)).await;
        // (what is still in Windows' list is asked once, when the time has come)
        let listed = cx.background_executor().spawn(async { toasts::listener::ids_now() }).await;
        cx.update(|cx| wake(me, listed, cx));
    })
    .detach();
}

fn wake(me: u64, listed: Option<(toasts::Access, Vec<u32>)>, cx: &mut App) {
    if cx.try_global::<SnoozeState>().is_none_or(|s| s.timer != me) {
        return;
    }
    cx.global_mut::<SnoozeState>().armed = None;
    match listed {
        Some((access, ids)) if access.may_read() => {
            let present: HashSet<u32> = ids.into_iter().collect();
            release_due(&present, cx);
            arm(cx);
        }
        // (the list could not be had: nothing is forgotten, it is asked again)
        _ if cx.global::<SnoozeState>().model.is_empty() => {}
        _ => schedule(SNOOZE_RETRY_SECS, None, cx),
    }
}

/// The snoozed notifications whose time has come and that Windows still lists come back as a card, once, through the same entry as a
/// new one (they group as usual and the program's rule at this moment decides); the ones that left the list are forgotten.
fn release_due(present: &HashSet<u32>, cx: &mut App) {
    if cx.try_global::<SnoozeState>().is_none_or(|s| s.model.is_empty()) {
        return;
    }
    let now = settings::now_unix();
    let back = cx.global_mut::<SnoozeState>().take_back(now, present);
    if back.is_empty() {
        return;
    }
    let (own, rules, muted) = cx.try_global::<Settings>().map(|s| (s.dock_own_popups, s.notif_rules.clone(), s.notif_muted_until.clone())).unwrap_or_default();
    if own {
        update_queue(popups_for(&rules, &muted, now, back), None, cx);
    }
}

/// One read of the fast path arrived (on the UI thread, from `notif_state`).
pub fn handle(read: FullRead, cx: &mut App) {
    let (own, rules, muted) = cx.try_global::<Settings>().map(|s| (s.dock_own_popups, s.notif_rules.clone(), s.notif_muted_until.clone())).unwrap_or_default();
    let now = settings::now_unix();
    // (the silences that are over are taken out of the file when they are read: nothing but the AUMID and a time is kept)
    if muted.values().any(|until| now >= *until) {
        settings::update(cx, move |s| {
            settings::prune_muted(&mut s.notif_muted_until, now);
        });
    }
    super::notif_state::counted_by_popups(read.access, counted(&rules, &read.apps), cx);
    // (the full reads also run only for the count, while a program is ignored and the pop-ups are off: then nothing is silenced or shown)
    if !own {
        return;
    }
    for t in &read.fresh {
        if !t.app_id.is_empty() {
            super::banner_life::silence_new(&t.app_id, cx);
        }
    }
    let present: Option<HashSet<u32>> = read.access.may_read().then(|| read.ids.iter().copied().collect());
    let shown = popups_for(&rules, &muted, now, read.fresh);
    let ms = toasts::now_unix_ms();
    for t in &shown {
        // (no text: the delay; `created` has a resolution of one second)
        if t.created > 0 {
            log::info!("notif popup: {} ms after created", ms - t.created * 1000);
        }
    }
    // (after the new ones, see `apply_read`. An unreadable list is empty, not gone: it takes nothing off the screen)
    update_queue(shown, present.as_ref(), cx);
    if let Some(present) = &present {
        release_due(present, cx);
        arm(cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    // Named, so it wins over the glob: `gpui_kit::*` (through `super::*`) brings GPUI's own `test` attribute, which would take the
    // place of the built-in one (see the note in `cal_view.rs`).
    use std::prelude::v1::test;

    fn toast(id: u32, app_id: &str) -> Toast {
        Toast { id, app_id: app_id.into(), app: "App".into(), title: String::new(), body: String::new(), created: 0, rich: None }
    }

    #[test]
    fn only_show_makes_a_popup() {
        assert_eq!(route(NotifRule::Show), Route::Popup);
        for r in [NotifRule::Bell, NotifRule::Ignore, NotifRule::Windows] {
            assert_eq!(route(r), Route::Quiet, "{r:?}");
        }
    }

    #[test]
    fn popups_follow_the_rule_of_each_program_and_keep_the_order() {
        let mut rules = BTreeMap::new();
        rules.insert("Bell!A".to_string(), NotifRule::Bell);
        rules.insert("Ign!A".to_string(), NotifRule::Ignore);
        rules.insert("Win!A".to_string(), NotifRule::Windows);
        let fresh = vec![toast(1, "Bell!A"), toast(2, "New!A"), toast(3, "Ign!A"), toast(4, "Win!A"), toast(5, "Shown!A")];
        let ids: Vec<u32> = popups_for(&rules, &BTreeMap::new(), 0, fresh).iter().map(|t| t.id).collect();
        assert_eq!(ids, [2, 5], "no rule means Show");
    }

    #[test]
    fn a_silenced_program_goes_to_the_bell_until_its_time_and_then_follows_its_rule_again() {
        let mut rules = BTreeMap::new();
        rules.insert("Shown!A".to_string(), NotifRule::Show);
        let mut muted = BTreeMap::new();
        muted.insert("shown!a".to_string(), 1_000);
        let fresh = || vec![toast(1, "Shown!A"), toast(2, "Other!X"), toast(3, "SHOWN!A")];
        let ids = |now: i64| popups_for(&rules, &muted, now, fresh()).iter().map(|t| t.id).collect::<Vec<_>>();
        assert_eq!(ids(500), [2], "silenced (whatever the letter case): no pop-up, the others keep theirs");
        assert_eq!(ids(1_000), [1, 2, 3], "the time is over: back to the rule");
        assert_eq!(route_of(&rules, &muted, 500, "Shown!A"), Route::Quiet);
        assert_eq!(route_of(&rules, &muted, 1_500, "Shown!A"), Route::Popup);
        // the silence does not change what the bell counts
        let apps: Vec<String> = ["Shown!A", "Other!X"].map(String::from).to_vec();
        assert_eq!(counted(&rules, &apps), 2);
    }

    #[test]
    fn the_count_leaves_out_ignored_programs_only() {
        let mut rules = BTreeMap::new();
        rules.insert("Ign!A".to_string(), NotifRule::Ignore);
        rules.insert("Bell!A".to_string(), NotifRule::Bell);
        let apps: Vec<String> = ["Ign!A", "Bell!A", "ign!a", "Other!X", ""].map(String::from).to_vec();
        assert_eq!(counted(&rules, &apps), 3, "Bell, Other and the unnamed count; Ignore does not, whatever the case");
        assert_eq!(counted(&BTreeMap::new(), &apps), 5);
        assert_eq!(counted(&rules, &[]), 0);
    }

    #[test]
    fn the_panel_list_leaves_out_ignored_programs_before_grouping() {
        let mut rules = BTreeMap::new();
        let all = vec![toast(1, "Ign!A"), toast(2, "Other!X"), toast(3, "ign!a"), toast(4, "")];
        assert!(!any_ignored(&rules));
        assert_eq!(without_ignored(&rules, all.clone()).len(), 4, "no rule: everything");
        rules.insert("Bell!A".to_string(), NotifRule::Bell);
        assert!(!any_ignored(&rules), "only Ignore counts");
        rules.insert("Ign!A".to_string(), NotifRule::Ignore);
        assert!(any_ignored(&rules));
        let ids: Vec<u32> = without_ignored(&rules, all).iter().map(|t| t.id).collect();
        assert_eq!(ids, [2, 4], "case does not matter; the unnamed one stays");
    }

    fn rich(tag: &str, group: &str) -> Option<Box<rf_win::toasts::store::Rich>> {
        Some(Box::new(rf_win::toasts::store::Rich { tag: tag.into(), group: group.into(), ..Default::default() }))
    }

    fn titled(id: u32, app_id: &str, title: &str) -> Toast {
        Toast { title: title.into(), ..toast(id, app_id) }
    }

    fn tagged(id: u32, title: &str, body: &str, tag: &str, group: &str) -> Toast {
        Toast { title: title.into(), body: body.into(), rich: rich(tag, group), ..toast(id, "A!A") }
    }

    fn ids(cards: &[Card]) -> Vec<Vec<u32>> {
        cards.iter().map(|c| c.toasts.iter().map(|t| t.id).collect()).collect()
    }

    fn present(ids: &[u32]) -> HashSet<u32> {
        ids.iter().copied().collect()
    }

    #[test]
    fn four_of_one_title_are_one_card_that_counts_the_earlier_ones() {
        let mut cards = Vec::new();
        add(&mut cards, vec![titled(1, "A!A", "Ana"), titled(2, "A!A", "Ana"), titled(3, "a!a", "Ana")], 20);
        let rev = cards[0].rev;
        add(&mut cards, vec![titled(4, "A!A", "Ana")], 20);
        assert_eq!(ids(&cards), [[1, 2, 3, 4]]);
        assert_eq!(cards[0].id, 1, "the card keeps the id it was born with");
        assert_eq!(cards[0].newest().id, 4);
        assert_eq!(cards[0].earlier(), 3, "+3");
        assert_ne!(cards[0].rev, rev, "its time starts again");
    }

    #[test]
    fn another_title_program_or_group_is_another_card() {
        let mut cards = Vec::new();
        add(&mut cards, vec![titled(1, "A!A", "Ana"), titled(2, "A!A", "Bia"), titled(3, "B!B", "Ana")], 20);
        assert_eq!(ids(&cards), [[1], [2], [3]]);
        // the same group is one conversation whatever the title; a tag alone is not
        let mut cards = Vec::new();
        add(&mut cards, vec![tagged(1, "Ana", "a", "m1", "conversa"), tagged(2, "Ana (2)", "b", "m2", "conversa"), tagged(3, "Ana", "c", "m3", "")], 20);
        assert_eq!(ids(&cards), [vec![1, 2], vec![3]]);
        let mut cards = Vec::new();
        add(&mut cards, vec![tagged(1, "Ana", "a", "m1", ""), tagged(2, "Ana", "b", "m2", "")], 20);
        assert_eq!(ids(&cards), [[1, 2]], "no group: the title decides");
    }

    #[test]
    fn a_card_that_hears_again_goes_to_the_newest_place() {
        let mut cards = Vec::new();
        add(&mut cards, vec![titled(1, "A!A", "Ana"), titled(2, "A!A", "Bia"), titled(3, "A!A", "Ana")], 20);
        assert_eq!(ids(&cards), [vec![2], vec![1, 3]]);
    }

    #[test]
    fn the_app_swapping_its_notification_replaces_it_without_raising_the_count() {
        let mut cards = Vec::new();
        add(&mut cards, vec![tagged(1, "Ana", "um", "c1", "g1"), tagged(2, "Ana", "dois", "c2", "g1")], 20);
        let rev = cards[0].rev;
        // the database gave the swapped notification a new Id (3), same tag and group as 1
        add(&mut cards, vec![tagged(3, "Ana", "um (editado)", "c1", "g1")], 20);
        assert_eq!(cards.len(), 1);
        assert_eq!(ids(&cards), [[3, 2]], "in the old one's place");
        assert_eq!(cards[0].earlier(), 1, "the count did not rise");
        assert_eq!(cards[0].toasts[0].body, "um (editado)");
        assert_ne!(cards[0].rev, rev);
    }

    #[test]
    fn without_the_database_a_notification_is_always_a_new_one() {
        let mut cards = Vec::new();
        add(&mut cards, vec![titled(1, "A!A", "Ana")], 20);
        add(&mut cards, vec![titled(2, "A!A", "Ana")], 20);
        assert_eq!(cards[0].earlier(), 1);
        // a tag that is not the same program's: not a swap
        let mut other = tagged(9, "Ana", "x", "c1", "g1");
        other.app_id = "B!B".into();
        add(&mut cards, vec![tagged(4, "Ana", "x", "c1", "g1"), other], 20);
        assert_eq!(cards.len(), 3, "the card of 1 and 2, the one of 4 (a group), the other program's");
    }

    #[test]
    fn a_notification_taken_back_leaves_its_card_and_the_empty_card_goes() {
        let mut cards = Vec::new();
        add(&mut cards, vec![titled(1, "A!A", "Ana"), titled(2, "A!A", "Ana"), titled(3, "A!A", "Ana"), titled(7, "A!A", "Bia")], 20);
        assert!(!is_stale(&cards, &present(&[1, 2, 3, 7, 99])));
        assert!(is_stale(&cards, &present(&[1, 2, 7])));
        assert!(prune(&mut cards, &present(&[1, 2, 7])));
        assert_eq!(ids(&cards), [vec![1, 2], vec![7]]);
        assert_eq!(cards[0].earlier(), 1, "the count went down");
        assert!(prune(&mut cards, &present(&[1, 2])));
        assert_eq!(ids(&cards), [[1, 2]], "the empty card is gone");
        assert!(!prune(&mut cards, &present(&[1, 2])), "nothing to do: nothing changed");
        // the card's first notification may go: the card stays, with its id
        assert!(prune(&mut cards, &present(&[2])));
        assert_eq!((cards[0].id, cards[0].newest().id), (1, 2));
        assert!(prune(&mut cards, &present(&[])));
        assert!(cards.is_empty());
    }

    #[test]
    fn the_limits_count_cards_not_notifications() {
        let mut cards = Vec::new();
        add(&mut cards, vec![titled(1, "A!A", "a"), titled(2, "A!A", "a"), titled(3, "A!A", "a"), titled(4, "A!A", "b"), titled(5, "A!A", "c")], 2);
        assert_eq!(ids(&cards), [[4], [5]], "two cards stay: the oldest one went with everything it held");
        add(&mut cards, vec![titled(6, "A!A", "c"), titled(7, "A!A", "c")], 2);
        assert_eq!(ids(&cards), [vec![4], vec![5, 6, 7]], "more of a card on the screen is no new card");
        add(&mut cards, vec![], 2);
        assert_eq!(cards.len(), 2);
    }

    #[test]
    fn a_card_keeps_at_most_card_keep_notifications() {
        let mut cards = Vec::new();
        let many: Vec<Toast> = (1..=(CARD_KEEP as u32 + 5)).map(|i| titled(i, "A!A", "Ana")).collect();
        add(&mut cards, many, 20);
        assert_eq!(cards[0].toasts.len(), CARD_KEEP);
        assert_eq!(cards[0].newest().id, CARD_KEEP as u32 + 5);
    }

    #[test]
    fn a_read_without_the_database_joins_the_card_of_its_title() {
        let mut first = toast(1, "app");
        first.title = "Ana".into();
        first.rich = Some(Box::new(toasts::store::Rich { group: "g1".into(), ..Default::default() }));
        let mut second = toast(2, "APP");
        second.title = "Ana".into();
        let mut cards = Vec::new();
        add(&mut cards, vec![first, second], 9);
        assert_eq!(cards.len(), 1);
        assert_eq!(cards[0].earlier(), 1);
    }

    #[test]
    fn the_read_that_swaps_a_notification_keeps_the_card_and_its_count() {
        // the real order of a read (`apply_read`, as `handle` calls it): the swapped notification (a new id, same tag and group) comes in
        // first, and the list it came with no longer has the old id
        let mut cards = Vec::new();
        apply_read(&mut cards, vec![tagged(1, "Ana", "um", "c1", "g1")], Some(&present(&[1])), 20);
        let (card_id, rev) = (cards[0].id, cards[0].rev);
        apply_read(&mut cards, vec![tagged(2, "Ana", "um (editado)", "c1", "g1")], Some(&present(&[2])), 20);
        assert_eq!(cards.len(), 1);
        assert_eq!(cards[0].id, card_id, "the same card, not one that went and was born again");
        assert_eq!(ids(&cards), [[2]]);
        assert_eq!(cards[0].earlier(), 0, "no counter");
        assert_eq!(cards[0].newest().body, "um (editado)");
        assert_ne!(cards[0].rev, rev, "its time starts again");
        // an unreadable list takes nothing off
        apply_read(&mut cards, vec![], None, 20);
        assert_eq!(ids(&cards), [[2]]);
        assert!(!read_changes(&cards, &[], Some(&present(&[2]))));
        assert!(read_changes(&cards, &[], Some(&present(&[]))));
    }

    #[test]
    fn the_snooze_lasts_an_hour_unless_the_env_gives_whole_seconds_up_to_a_day() {
        assert_eq!(snooze_secs_from(None), 3600);
        assert_eq!(snooze_secs_from(Some("8")), 8);
        assert_eq!(snooze_secs_from(Some(" 86400 ")), 86_400);
        for bad in ["0", "-5", "86401", "abc", "", "1.5"] {
            assert_eq!(snooze_secs_from(Some(bad)), 3600, "{bad:?}");
        }
    }

    #[test]
    fn a_snoozed_notification_comes_back_once_when_its_time_comes_if_windows_still_lists_it() {
        let mut s = Snoozed::default();
        assert!(s.is_empty() && s.next_due().is_none());
        s.snooze(&[1, 2], 1_000);
        s.snooze(&[3], 900);
        assert_eq!((s.until_of(1), s.until_of(9)), (Some(1_000), None));
        assert_eq!(s.next_due(), Some(900));
        assert!(s.due(899, &present(&[1, 2, 3])).is_empty(), "not yet");
        assert_eq!(s.due(1_000, &present(&[1, 2, 3])), [3, 1, 2], "in the order of their times");
        assert!(s.is_empty());
        assert!(s.due(5_000, &present(&[1, 2, 3])).is_empty(), "once");
    }

    #[test]
    fn a_snoozed_notification_that_left_windows_list_is_forgotten_not_brought_back() {
        let mut s = Snoozed::default();
        s.snooze(&[1, 2], 1_000);
        assert!(s.due(500, &present(&[2])).is_empty());
        assert_eq!((s.until_of(1), s.until_of(2)), (None, Some(1_000)), "1 left while snoozed: forgotten at once");
        assert_eq!(s.due(1_000, &present(&[2])), [2]);
        // snoozing again moves the time
        s.snooze(&[7], 100);
        s.snooze(&[7], 200);
        assert_eq!(s.until_of(7), Some(200));
        s.clear();
        assert!(s.is_empty());
    }

    #[test]
    fn the_snoozed_card_returns_as_a_card_with_its_notifications_in_order_of_arrival() {
        let mut st = SnoozeState::default();
        let mut a = titled(1, "A!A", "Ana");
        a.created = 10;
        let mut b = titled(2, "A!A", "Ana");
        b.created = 20;
        let mut gone = titled(3, "A!A", "Bia");
        gone.created = 30;
        st.put_away(vec![b, a, gone], 1_000);
        assert!(st.take_back(999, &present(&[1, 2, 3])).is_empty());
        let back = st.take_back(1_000, &present(&[1, 2]));
        assert_eq!(back.iter().map(|t| t.id).collect::<Vec<_>>(), [1, 2], "3 left the list meanwhile");
        assert!(st.held.is_empty() && st.model.is_empty(), "nothing is kept after it came back");
        let mut cards = Vec::new();
        add(&mut cards, back, 20);
        assert_eq!(ids(&cards), [[1, 2]], "they group as usual: one card, +1");
    }

    #[test]
    fn a_notification_back_from_a_snooze_goes_before_what_arrived_meanwhile() {
        let at = |id: u32, created: i64| Toast { created, ..titled(id, "A!A", "Ana") };
        let mut cards = Vec::new();
        // 3 arrived while 1 and 2 were snoozed; then they come back
        add(&mut cards, vec![at(3, 30)], 20);
        add(&mut cards, vec![at(1, 10), at(2, 20)], 20);
        assert_eq!(ids(&cards), [[1, 2, 3]]);
        assert_eq!(cards[0].newest().id, 3, "the card still shows the newest");
        // within the same second, and without a time, Windows' number says the order
        add(&mut cards, vec![at(5, 30), at(4, 0)], 20);
        assert_eq!(ids(&cards), [[1, 2, 3, 4, 5]]);
    }
}
