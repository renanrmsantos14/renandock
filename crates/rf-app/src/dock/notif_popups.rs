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

use std::collections::{BTreeMap, HashSet};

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
                c.toasts.push(t);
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

fn enqueue(new: Vec<Toast>, cx: &mut App) {
    if new.is_empty() {
        return;
    }
    init(cx);
    add(&mut cx.global_mut::<PopupQueue>().items, new, QUEUE_CAP);
}

/// The notifications that left Windows' list leave their cards (`ids`: what the list holds now).
fn prune_queue(ids: &[u32], cx: &mut App) {
    if !cx.has_global::<PopupQueue>() {
        return;
    }
    let present: HashSet<u32> = ids.iter().copied().collect();
    // (checked first: touching the global tells the window, which should hear only of a real change)
    if is_stale(&cx.global::<PopupQueue>().items, &present) {
        prune(&mut cx.global_mut::<PopupQueue>().items, &present);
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
    let present = read.access.may_read().then(|| read.ids.clone());
    let shown = popups_for(&rules, &muted, now, read.fresh);
    if !shown.is_empty() {
        let now = toasts::now_unix_ms();
        for t in &shown {
            // (no text: the id and the delay; `created` has a resolution of one second)
            if t.created > 0 {
                log::info!("notif popup: {} ms after created", now - t.created * 1000);
            }
        }
        enqueue(shown, cx);
    }
    // (after the new ones: an app swapping its notification takes the old id off the list in the same read, and the new one has
    // to find the old in its card to take its place. An unreadable list is empty, not gone: it takes nothing off the screen)
    if let Some(ids) = present {
        prune_queue(&ids, cx);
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
}
