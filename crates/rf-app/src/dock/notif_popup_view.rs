//! The dock's own notification pop-ups (the cards above the dock). The logic that decides WHAT is shown is `notif_popups.rs`
//! ([`PopupQueue`]); this file is the window and the cards.
//!
//! THE CARDS: separate glass cards 360 px wide, each in its own window with the islands' own glass ([`IslandGlass`]: the dock's
//! radius, its shadow, the tone that follows what is behind it, no wash over it), [`GAP`] apart, centred on the dock's middle island
//! and sitting just above it, or in a corner (`Settings::dock_popup_place`). At most [`MAX_SHOWN`], the newest nearest the dock (on
//! top in the top corner). Each card shows the app's picture (a letter box until it arrives), the title with "now" and a round x, the
//! app's name, the body (two lines at most) and a thin line with the time that is left of [`LIFETIME`]. A card goes by itself when its time is up; the pointer on any card pauses the time of ALL cards
//! ([`remaining`]) and shows, in the top right corner of the card under it, a strip of small buttons: copy, snooze (a clock: the card
//! goes and comes back in 1 h), "more" and the x. The strip is laid OVER the title row, with a fill of its own, so it covers the time
//! (and the arrow and the `+N` pill of a conversation, which it carries itself, in that order, to its left) while the pointer is on
//! the card and takes no room from the title otherwise: the card's height and the text's place never change. Without the pointer
//! the corner is empty. The "more" menu ("Mute <app> for 1 h", "Bell only for this app", "Ignore this app", "Dismiss
//! all") opens only when that button was pressed, below the card's own text (the card's window is taller by [`MENU_H`] while it is
//! open), and goes again when the pointer leaves the card ([`menu_after`]): shown on hover alone, the entries lay right where a click
//! to open the app lands, and were pressed by mistake.
//!
//! A CONVERSATION IS ONE CARD (`notif_popups::Card`): the newest notification, a `+N` pill with how many came before and, only then, an
//! arrow in the title row. The arrow opens the earlier ones ([`MAX_EARLIER`] at most, the oldest on top, the newest of them just above
//! the card's own text) and closes them again; it is the arrow's own click, not the card's (which opens the app). An open card does not
//! go by the clock; closing it starts its time again, as does every notification that joins the card. The card's window is taller by
//! the rows ([`card_height`]) and the stack is laid out again. The x hides the whole card.
//!
//! RICH CONTENT: a notification whose picture is a local file (see [`local_image_path`]; the web, packages and shares give none) shows
//! it as a [`THUMB`] px square beside the body, which is as tall, so the card does not change. A `<progress>` with a number is a 4 px bar
//! on its own track under the text (the window is taller by [`PROGRESS_H`], see [`card_height_with`]) that follows the app's updates;
//! it is not the 2 px time line at the card's foot, which has no track.
//!
//! WHAT THE USER CHOSE (Settings → Notifications, [`PopupLook`]): how long a card stays (or until it is closed), how many show at
//! once, the cards' size and their colours (the glass, or a solid light or dark card).
//!
//! WHAT A CLICK DOES: the card starts the app by its AUMID (as the bell's panel does) and leaves; the x only leaves (it hides the whole
//! card, a conversation included); copy puts the code of the newest notification (or its text, see [`text_to_copy`]) on the clipboard,
//! shows a check for [`COPIED_FOR`] and leaves the card as it is; the clock button snoozes the card (`notif_popups::snooze_card`: the
//! whole card leaves and comes back after [`notif_popups::snooze_secs`]; the app is not opened); "Bell only" and "Ignore" save the program's rule in `notif_rules`
//! (`settings::update`, which writes `settings.toml`) and drop every card of that program; "Mute for 1 h" saves the silence in
//! `notif_muted_until` (a layer over the rule, see `settings::is_muted`) and drops them too; "Dismiss all" empties the queue. A card
//! that leaves is still in the bell (the pop-up never removes the notification from Windows' list). Nothing of a notification's text is
//! logged or saved: the clipboard is the only place the copied text goes.
//!
//! THE WINDOWS: one per card, made when a card needs one ([`popup_win::open_hidden`]) and kept hidden while free; each is exactly as
//! big as its card (a transparent window bigger than its card would take the clicks of what is under it), shown and moved with
//! `geo::show_at` (never activated: `island::make_popup`, `SWP_NOACTIVATE`, `focus: false`) and hidden when its card has left. The
//! stack is placed from `popup_win::anchor_basis`, i.e. against the dock of the ACTIVE monitor, and laid out again when the cards'
//! number changes. On a vertical dock the cards stand to the side of it.
//!
//! ESCAPE: the window never takes the keyboard (the program in front keeps it, as with the hover preview), so Escape does not reach
//! it while the user types elsewhere. The handler is there for the moments the window does have the focus; the x and the timeout are
//! the ways out otherwise.
//!
//! MOTION: a card's content comes in with [`ENTER_MS`] of fade and an 8 px rise and leaves with [`LEAVE_MS`] of fade and an 8 px drop
//! (the glass cannot fade: a card that goes gives it up for the islands' own fill, which fades with it); with
//! animations off (`settings::animations`) it just appears and disappears.
//!
//! THE POINTER is read in the 16 ms tick against the cards' places ([`pointer_on`]), not taken from the windows' own hover: Windows
//! sends a window no last move when the pointer leaves it, so a window went on thinking the pointer was still on it, and coming back
//! to that card from another one was never seen (the buttons stayed on the other card). The gaps between the cards count as the
//! stack, so going from one card to the next neither restarts the clock nor makes the buttons blink.
//!
//! WITH A FULL-SCREEN PROGRAM in front the queue is emptied instead of drawn (the notifications are in the bell).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use gpui_kit::assets::IconName as L;
use gpui_kit::component::Icon;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use rf_win::apps::App as AppEntry;
use rf_win::dock::IconSource;
use rf_win::dock::island;
use rf_win::dock::layout::Rect;
use rf_win::dock::panel as geo;
use rf_win::dock::preview;
use rf_win::toasts::Toast;
use rf_win::toasts::activate::{self, Button};

use rf_win::dock::layout::px as dpx;

use super::backdrop::{self, IslandGlass};
use super::cc_model::Words;
use super::icons::{self, IconCache};
use super::look::{Env, Palette, Tint};
use super::notif_popups::{self, Card, PopupQueue};
use super::popup_win;
use crate::settings::{self, NotifRule, Settings};

/// How long a card stays when nothing pauses it.
pub const LIFETIME: Duration = Duration::from_secs(5);
/// The most cards on the screen.
pub const MAX_SHOWN: usize = 3;
/// A card's width and height, logical px.
const CARD_W: f32 = 360.0;
const CARD_H: f32 = 92.0;
/// The space between two cards.
const GAP: f32 = 10.0;
/// The card's inner margin, left and right.
const PAD: f32 = 14.0;
/// How far a card's content moves while it comes in or goes (inside its own window, which clips it).
const SHIFT: f32 = 8.0;
const ENTER_MS: u64 = 160;
const LEAVE_MS: u64 = 120;
const APP_ICON: f32 = 34.0;
/// How many earlier notifications an open card shows.
pub const MAX_EARLIER: usize = 5;
/// The height one earlier notification adds to an open card: a 16 px line and the 1 px gap of the text column.
const ROW_H: f32 = 17.0;
/// What a card with a progress bar adds to its height: a 4 px bar and the 4 px above it.
const PROGRESS_H: f32 = 8.0;
/// The thumbnail of a notification's picture: a square at the right of the body (the body's two lines are 32 px, so the card's height
/// does not change).
const THUMB: f32 = 32.0;
/// The biggest picture file a card loads (a bigger one is left out: the card is drawn often and the pop-up must stay light).
const THUMB_MAX_BYTES: u64 = 8 * 1024 * 1024;
/// The biggest side, in pixels, of a picture a card loads: a small file can still decode to a huge bitmap (a 30000 x 30000 PNG).
const THUMB_MAX_PX: u32 = 4096;
/// The corner strip's buttons: how wide each is, the gap between them and the strip's own inner margin, logical px.
const CORNER_BTN: f32 = 18.0;
const CORNER_GAP: f32 = 4.0;
const CORNER_PAD: f32 = 3.0;
/// The least opacity of the strip's fill, so the title under it does not show through.
const CORNER_OPAQUE: f32 = 0.96;
/// What the "more" menu adds to the card's window height: four entries of 24 px, the separator (1 px and 3 px each side), the menu's
/// 4 px inner margin and the 8 px under it.
const MENU_H: f32 = 4.0 * 24.0 + 7.0 + 8.0 + 8.0 + 1.0;
/// What the row of the app's buttons adds to an open card's window: a 24 px row and the 8 px under it.
const BUTTONS_H: f32 = 24.0 + 8.0;
/// How long the copy button shows its check.
const COPIED_FOR: Duration = Duration::from_millis(1000);
const TICK: Duration = Duration::from_millis(16);
/// How often a card's glass is looked at (the engine's state, the brightness behind it).
const GLASS_TICK: Duration = Duration::from_millis(100);

/// The cards' colours (`Settings::dock_popup_theme`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PopupTheme {
    /// The islands' glass, whose tone follows what is behind it.
    #[default]
    Glass,
    /// A solid light card, whatever is behind it.
    Light,
    /// A solid dark card, whatever is behind it.
    Dark,
}

/// What the user chose for the pop-ups on Settings → Notifications: how long a card stays (`None`: until it is closed), how many show
/// at once, how big they are (`k`, a factor on every size of the card) and their colours.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PopupLook {
    pub lifetime: Option<Duration>,
    pub max_shown: usize,
    pub k: f32,
    pub theme: PopupTheme,
}

impl Default for PopupLook {
    fn default() -> Self {
        PopupLook { lifetime: Some(LIFETIME), max_shown: MAX_SHOWN, k: 1.0, theme: PopupTheme::Glass }
    }
}

impl PopupLook {
    /// From the settings' numbers; a number this version does not know is the default.
    pub fn from_values(secs: u8, size: u8, theme: u8, max: u8) -> Self {
        PopupLook {
            lifetime: match secs {
                0 => None,
                3 | 5 | 8 | 10 => Some(Duration::from_secs(u64::from(secs))),
                _ => Some(LIFETIME),
            },
            max_shown: if (1..=5).contains(&max) { usize::from(max) } else { MAX_SHOWN },
            k: match size {
                85 => 0.85,
                120 => 1.2,
                _ => 1.0,
            },
            theme: match theme {
                1 => PopupTheme::Light,
                2 => PopupTheme::Dark,
                _ => PopupTheme::Glass,
            },
        }
    }

    /// The current settings' look (the default without settings).
    pub fn of(cx: &App) -> Self {
        cx.try_global::<Settings>()
            .map(|s| Self::from_values(s.dock_popup_secs, s.dock_popup_size, s.dock_popup_theme, s.dock_popup_max))
            .unwrap_or_default()
    }

    pub fn card_w(&self) -> f32 {
        CARD_W * self.k
    }

    pub fn card_h(&self) -> f32 {
        CARD_H * self.k
    }

    /// The time a card may stay, as [`remaining`] counts it (a card kept until it is closed never runs out).
    fn life(&self) -> Duration {
        self.lifetime.unwrap_or(Duration::MAX)
    }
}

// ---------------------------------------------------------------- the pure parts

/// Where the pointer `at` is on the stack of cards (`rects`, device px): the card under it, or the one it came from, `current`, while it
/// crosses a gap between two cards; and whether it is on the stack at all (the cards and the gaps between them), which pauses the clock.
pub fn pointer_on(rects: &[(u32, Rect)], at: Option<(i32, i32)>, current: Option<u32>) -> (Option<u32>, bool) {
    let Some((x, y)) = at else { return (None, false) };
    if let Some(&(id, _)) = rects.iter().find(|(_, r)| r.contains(x, y)) {
        return (Some(id), true);
    }
    let mut all = rects.iter().map(|(_, r)| *r);
    let Some(first) = all.next() else { return (None, false) };
    let stack = all.fold(first, |a, r| Rect { left: a.left.min(r.left), top: a.top.min(r.top), right: a.right.max(r.right), bottom: a.bottom.max(r.bottom) });
    if stack.contains(x, y) { (current.filter(|c| rects.iter().any(|(id, _)| id == c)), true) } else { (None, false) }
}

/// The time a card has left: `shown_at` is when it appeared, `paused_total` the time it spent paused before, `paused_since` when the
/// current pause began (`None` when not paused), `now` the moment asked. A pause counts from `paused_since` to `now` without being
/// added up yet, so the answer does not move while paused.
pub fn remaining(shown_at: Instant, paused_total: Duration, paused_since: Option<Instant>, now: Instant, life: Duration) -> Duration {
    let until = paused_since.unwrap_or(now);
    let running = until.saturating_duration_since(shown_at).saturating_sub(paused_total);
    life.saturating_sub(running)
}

/// How far an animation of `total_ms` has got after `elapsed_ms`, eased out (0.0 to 1.0). With animations off it is done at once.
pub fn progress(elapsed_ms: u64, total_ms: u64, animate: bool) -> f32 {
    if !animate || total_ms == 0 || elapsed_ms >= total_ms {
        return 1.0;
    }
    let t = elapsed_ms as f32 / total_ms as f32;
    1.0 - (1.0 - t) * (1.0 - t)
}

/// `rules` with `aumid` set to `rule`, replacing an entry of the same program written with other letter case (AUMIDs compare
/// without regard to case, see `settings::rule_for`).
pub fn with_rule(rules: &mut BTreeMap<String, NotifRule>, aumid: &str, rule: NotifRule) {
    rules.retain(|k, _| !k.eq_ignore_ascii_case(aumid));
    rules.insert(aumid.to_string(), rule);
}

/// The open "more" menu after the pointer moved to `hover`: it stays only while the pointer is on its own card, so the rule buttons are
/// never under a pointer that came there for something else.
pub fn menu_after(menu: Option<u32>, hover: Option<u32>) -> Option<u32> {
    menu.filter(|m| hover == Some(*m))
}

/// Opens a notification as a click on its card does (and the bell, and the global shortcut): its conversation when the app says how
/// (a protocol URI, the app's COM activator), else the app, as before (`activate::open`; returns at once, the work is on a thread of
/// its own).
pub(super) fn open_toast(t: &Toast) {
    let app = AppEntry { name: t.app.clone(), id: t.app_id.clone() };
    let (activation, launch) = t.rich.as_deref().map_or((String::new(), String::new()), |r| (r.activation.clone(), r.launch.clone()));
    activate::open(app, activation, launch);
}

/// The app's buttons a card shows when it is open (`activate::buttons`): those needing the app's activator or a scheme of its package
/// count only once the look-up found them (memory only, never the disk).
pub fn buttons_of(t: &Toast) -> Vec<Button> {
    activate::buttons(t.rich.as_deref(), &activate::known(&t.app_id))
}

/// Whether a card can be opened: it holds earlier notifications or buttons of the app.
pub fn expandable(earlier: usize, buttons: usize) -> bool {
    earlier > 0 || buttons > 0
}

/// The ids of the queued cards of one program.
pub fn ids_of_app(items: &[Card], aumid: &str) -> Vec<u32> {
    items.iter().filter(|c| c.newest().app_id.eq_ignore_ascii_case(aumid)).map(|c| c.id).collect()
}

/// How many earlier notifications a card shows: none while it is closed or when it holds one; else the earlier ones, up to
/// [`MAX_EARLIER`].
pub fn expanded_rows(earlier: usize, open: bool) -> usize {
    if open { earlier.min(MAX_EARLIER) } else { 0 }
}

/// A card's height, logical px: its own, plus [`ROW_H`] for each earlier notification it shows.
pub fn card_height(look: &PopupLook, rows: usize) -> f32 {
    look.card_h() + rows as f32 * ROW_H * look.k
}

/// A card's height with a progress bar (`bar`) under its text: [`card_height`] plus [`PROGRESS_H`].
pub fn card_height_with(look: &PopupLook, rows: usize, bar: bool) -> f32 {
    card_height(look, rows) + if bar { PROGRESS_H * look.k } else { 0.0 }
}

/// How much of the progress bar to draw, 0 to 1, from the database's thousandths. `None` (the bar is not drawn) when the value is not
/// a number: `indeterminate` or a value the app binds to later.
pub fn progress_fill(t: &Toast) -> Option<f32> {
    t.rich.as_deref()?.progress.as_ref()?.permille.map(permille_fill)
}

/// Thousandths as a fraction, kept between 0 and 1.
fn permille_fill(m: u16) -> f32 {
    (f32::from(m) / 1000.0).clamp(0.0, 1.0)
}

/// The local file an image `src` of a toast names, or `None` for anything else (no file is looked at here). Only a Windows path with a
/// drive: `file:///C:/a%20b/p.png` or `C:\a b\p.png`, with the extension of a picture. A share (`\\server\x`, `file://server/x`), a web
/// address, `ms-appx:`, `ms-appdata:` and the rest give `None`: drawing a card must never reach for the network.
pub fn local_image_path(src: &str) -> Option<PathBuf> {
    let src = src.trim();
    let drive = |s: &str| {
        let b = s.as_bytes();
        b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && (b[2] == b'\\' || b[2] == b'/')
    };
    let path = if src.get(..5).is_some_and(|p| p.eq_ignore_ascii_case("file:")) {
        // (`file:///` and then the drive; `file://server/...` is a share and `file:////server/...` too)
        let rest = src[5..].strip_prefix("///")?;
        percent_decode(rest)?
    } else {
        src.to_string()
    };
    if !drive(&path) || path[2..].contains(':') {
        return None;
    }
    let path = path.replace('/', "\\");
    let ext = Path::new(&path).extension()?.to_str()?.to_ascii_lowercase();
    ["png", "jpg", "jpeg", "gif", "bmp", "webp"].contains(&ext.as_str()).then(|| PathBuf::from(path))
}

/// `%XX` escapes decoded as UTF-8; `None` for a malformed escape or bytes that are not UTF-8.
fn percent_decode(s: &str) -> Option<String> {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' {
            let hex = s.get(i + 1..i + 3)?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

/// The local pictures a notification names, in order (a few at most): candidates only, nothing is looked at on the disk here.
fn thumb_candidates(t: &Toast) -> Vec<PathBuf> {
    t.rich.as_deref().map(|r| r.images.iter().filter_map(|i| local_image_path(&i.src)).take(4).collect()).unwrap_or_default()
}

/// Whether a picture of these dimensions and file size is light enough to be a thumbnail (the decoded bitmap is what costs memory).
fn thumb_size_ok(width: u32, height: u32, bytes: u64) -> bool {
    width > 0 && height > 0 && width <= THUMB_MAX_PX && height <= THUMB_MAX_PX && bytes <= THUMB_MAX_BYTES
}

/// Whether `p` (from [`local_image_path`]: it starts with a drive letter) is a picture the card may load: on a fixed local disk, a file,
/// small, and with dimensions read from its header only. Touches the disk: call it off the UI thread.
fn thumb_ok(p: &Path) -> bool {
    // (`GetDriveTypeW` does not reach the network, so a mapped drive is refused before any file call)
    let Some(letter) = p.to_str().and_then(|s| s.chars().next()) else { return false };
    if !rf_win::drives::is_fixed_drive(letter) {
        return false;
    }
    let Ok(meta) = std::fs::metadata(p) else { return false };
    if !meta.is_file() || meta.len() > THUMB_MAX_BYTES {
        return false;
    }
    let Ok((w, h)) = image::image_dimensions(p) else { return false };
    thumb_size_ok(w, h, meta.len())
}

/// The line an earlier notification takes in an open card: its body, led by its title when that is not the title of the card (a
/// conversation grouped by the app's own group can have more than one); the title alone when there is no body.
pub fn earlier_line(t: &Toast, card_title: &str) -> String {
    let body = t.body.trim();
    if t.title == card_title {
        return if body.is_empty() { t.title.clone() } else { body.to_string() };
    }
    if body.is_empty() { t.title.clone() } else { format!("{}: {}", t.title, body) }
}

/// The height the open "more" menu adds to a card's window, logical px.
pub fn menu_height(look: &PopupLook) -> f32 {
    MENU_H * look.k
}

/// The only run of 4 to 8 digits of `text` (a run is the digits between two characters that are not digits, so a longer number
/// has none), or `None` when there is none or there are two.
fn single_code(text: &str) -> Option<&str> {
    let b = text.as_bytes();
    let (mut found, mut i) = (None, 0);
    while i < b.len() {
        if !b[i].is_ascii_digit() {
            i += 1;
            continue;
        }
        let start = i;
        while i < b.len() && b[i].is_ascii_digit() {
            i += 1;
        }
        if !(4..=8).contains(&(i - start)) || part_of_number(text, start, i) {
            continue;
        }
        if found.is_some() {
            return None;
        }
        // (an ASCII digit is never inside a UTF-8 sequence: both ends are char boundaries)
        found = Some(&text[start..i]);
    }
    found
}

/// Whether the digits at `start..end` are a piece of a date, a time, a price or a postal code rather than a code to type in: joined
/// to more digits by `/ . , : -` ("05/12/2026", "1.500,00", "01310-100"), or after a currency sign ("R$ 1500").
fn part_of_number(text: &str, start: usize, end: usize) -> bool {
    let b = text.as_bytes();
    let joins = |c: u8| b"/.,:-".contains(&c);
    let before = start >= 2 && joins(b[start - 1]) && b[start - 2].is_ascii_digit();
    let after = end + 1 < b.len() && joins(b[end]) && b[end + 1].is_ascii_digit();
    before || after || text[..start].trim_end().ends_with('$')
}

/// What the copy button puts on the clipboard: the code when the text has exactly one (a code to type in: 4 to 8 digits not part of a
/// bigger number), else the whole text. The text is the body, or the title when there is no body.
pub fn text_to_copy(title: &str, body: &str) -> String {
    let text = if body.trim().is_empty() { title.trim() } else { body.trim() };
    single_code(text).unwrap_or(text).to_string()
}

/// The distance of a corner pop-up from the screen's edges, logical px.
const EDGE: f32 = 12.0;

/// Where the cards show (`Settings::dock_popup_place`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PopupPlace {
    /// Above the dock's middle island (beside a vertical dock): the newest card nearest the dock.
    #[default]
    Dock,
    /// The bottom right corner of the dock's monitor, kept off the dock.
    BottomRight,
    /// The top right corner: the newest card on top, the older ones under it.
    TopRight,
}

impl PopupPlace {
    /// The setting's number; one this version does not know is the default.
    pub fn from_setting(v: u8) -> Self {
        match v {
            1 => PopupPlace::BottomRight,
            2 => PopupPlace::TopRight,
            _ => PopupPlace::Dock,
        }
    }

    /// The newest card is the top one and a card comes in from above (else it is the bottom one and comes in from below).
    fn newest_on_top(self) -> bool {
        self == PopupPlace::TopRight
    }
}

/// The top of the card in slot `i` of the cards of `heights` (oldest first), logical px from the stack's top: the newest card is the
/// bottom one, or the top one in the top corner.
fn card_top(place: PopupPlace, i: usize, heights: &[f32]) -> f32 {
    let before = if place.newest_on_top() { &heights[i + 1..] } else { &heights[..i] };
    before.iter().map(|h| h + GAP).sum()
}

/// How far a card's content is from its place while it comes in or goes (`shift` from 0 to [`SHIFT`]): from below at the dock, from
/// above in the top corner.
fn content_shift(place: PopupPlace, shift: f32) -> f32 {
    if place.newest_on_top() { -shift } else { shift }
}

/// The rectangle (device px) of a pop-up of `size` logical px in a right corner (`top`, else the bottom one) of the monitor's `work`
/// area, [`EDGE`] from its edges and off the dock's `glass`: a bottom dock's top edge is the lowest it goes, a right (vertical) dock's
/// left edge the furthest right. Too big for the room, it is narrowed and shortened to it.
pub fn corner_rect(top: bool, size: (f32, f32), scale: f32, work: Rect, glass: Rect, vertical: bool, dock: f32) -> Rect {
    let gap = dpx(preview::icon_gap(dock), scale);
    let edge = dpx(EDGE, scale);
    let right = if vertical { (glass.left - gap).min(work.right - edge) } else { work.right - edge };
    let bottom = if vertical { work.bottom - edge } else { (glass.top - gap).min(work.bottom - edge) };
    let w = dpx(size.0, scale).clamp(1, (right - work.left).max(1));
    let h = dpx(size.1, scale).clamp(1, (bottom - work.top - edge).max(1));
    let y = if top { work.top + edge } else { bottom - h };
    Rect::from_xywh(right - w, y, w, h)
}

/// The size of the stack of the cards of `heights` (see [`card_height`]), logical px (each card's window is its part of it).
pub fn window_size(heights: &[f32], look: &PopupLook) -> (f32, f32) {
    if heights.is_empty() {
        return (look.card_w(), look.card_h());
    }
    (look.card_w(), heights.iter().sum::<f32>() + (heights.len() - 1) as f32 * GAP)
}

// ---------------------------------------------------------------- the host side

/// One card's window. A window is not tied to a card for good: when its card has gone it is hidden and the next card takes it.
struct Win {
    handle: WindowHandle<CardView>,
    hwnd: isize,
    /// The card it shows; `None` while it is free (and hidden).
    id: Option<u32>,
    /// Whether it has been made a frameless pop-up yet (`island::make_popup`, done once, before it is first shown).
    styled: bool,
}

#[derive(Default)]
struct PopupHost {
    /// The cards' state, shared by the windows; made with the first card.
    cards: Option<Entity<Cards>>,
    wins: Vec<Win>,
    /// Keeps the queue's observer alive.
    observer: Option<Subscription>,
}

impl Global for PopupHost {}

fn host_g(cx: &mut App) -> &mut PopupHost {
    if !cx.has_global::<PopupHost>() {
        cx.set_global(PopupHost::default());
    }
    cx.global_mut::<PopupHost>()
}

/// Starts following the queue (the dock's start, with the other notification parts). Nothing is made until a pop-up arrives.
pub fn start(cx: &mut App) {
    notif_popups::init(cx);
    if host_g(cx).observer.is_some() {
        return;
    }
    let sub = cx.observe_global::<PopupQueue>(sync);
    host_g(cx).observer = Some(sub);
}

/// The dock ends: the windows go with it.
pub fn shutdown(cx: &mut App) {
    if !cx.has_global::<PopupHost>() {
        return;
    }
    let host = cx.remove_global::<PopupHost>();
    for w in host.wins {
        let _ = w.handle.update(cx, |v, window, _| {
            v.glass_off();
            window.remove_window();
        });
    }
}

/// The toolkit's ids of the windows made so far.
pub fn window_ids(cx: &App) -> Vec<WindowId> {
    cx.try_global::<PopupHost>().map(|h| h.wins.iter().map(|w| w.handle.window_id()).collect()).unwrap_or_default()
}

/// The queue changed. The work is done from the message loop (a window is made and shown from there, not from the effect that asked).
fn sync(cx: &mut App) {
    cx.spawn(async move |cx| {
        cx.update(sync_now);
    })
    .detach();
}

/// The pop-ups' global shortcut was pressed (`notif_hotkey`): the newest card on the screen is opened (as a click on it does) or, with
/// Shift (`dismiss`), dismissed (as the X does). No card on the screen: nothing. Called from the message loop, never from inside an
/// update of the cards.
pub fn hotkey_press(dismiss: bool, cx: &mut App) {
    let Some(cards) = cx.try_global::<PopupHost>().and_then(|h| h.cards.clone()) else { return };
    let leaving = cards.read(cx).leaving_ids();
    let Some(id) = super::notif_hotkey::target(&super::notif_hotkey::queue_cards(cx), &leaving) else { return };
    if dismiss {
        notif_popups::dismiss(id, cx);
    } else {
        cards.update(cx, |c, cx| c.open(id, cx));
    }
}

/// The settings were read again: the cards on the screen are laid out anew (size, place, how many).
pub fn refresh(cx: &mut App) {
    sync(cx);
}

fn on_window_close(cx: &mut App) {
    notif_popups::clear(cx);
}

fn sync_now(cx: &mut App) {
    if !cx.has_global::<PopupQueue>() {
        return;
    }
    if super::host::is_fullscreen(cx) {
        notif_popups::clear(cx);
    }
    let items: Vec<Card> = cx.global::<PopupQueue>().items().to_vec();
    let max = PopupLook::of(cx).max_shown;
    // only the newest are drawn; an older one that is pushed out is not drawn later either (it is in the bell)
    if items.len() > max {
        for c in &items[..items.len() - max] {
            notif_popups::dismiss(c.id, cx);
        }
        // (the dismissal changes the queue again, which brings this function back with the trimmed list)
        return;
    }
    let cards = match host_g(cx).cards.clone() {
        Some(c) => c,
        None if items.is_empty() => return,
        None => {
            let c = cx.new(|_| Cards::new());
            host_g(cx).cards = Some(c.clone());
            c
        }
    };
    cards.update(cx, |c, cx| c.set_items(&items, cx));
    place(cx);
}

/// A new card window, hidden. `None` when it cannot be made.
fn make_window(cards: Entity<Cards>, cx: &mut App) -> Option<Win> {
    let (scale, _, glass) = popup_win::anchor_basis(cx)?;
    let display = cx.primary_display().map(|d| d.id());
    let look = PopupLook::of(cx);
    let handle = popup_win::open_hidden((look.card_w(), look.card_h()), display, glass, scale, on_window_close, move |_, cx| CardView::new(cards, cx), cx)?;
    let hwnd = handle.update(cx, |_, window, _| crate::look::window::hwnd_of(window)).ok().filter(|h| *h != 0)?;
    // (styled when first shown, outside any update: see `place`)
    let _ = handle.update(cx, |v, _, _| v.hwnd = hwnd);
    Some(Win { handle, hwnd, id: None, styled: false })
}

/// Puts every card in its own window: the stack is laid out as one block (above the dock's middle island, beside a vertical dock or in
/// a corner, on the dock's own monitor) and each card's window is its part of it. A window whose card has gone is hidden and freed.
fn place(cx: &mut App) {
    let Some(cards) = cx.try_global::<PopupHost>().and_then(|h| h.cards.clone()) else { return };
    let ids: Vec<u32> = cards.read(cx).slots.iter().map(|s| s.card.id).collect();
    let mut gone = Vec::new();
    for w in &mut host_g(cx).wins {
        if w.id.is_some_and(|id| !ids.contains(&id)) {
            w.id = None;
            gone.push((w.handle, w.hwnd));
        }
    }
    for (handle, hwnd) in gone {
        let _ = handle.update(cx, |v, _, _| {
            v.id = None;
            v.glass_off();
        });
        // (hiding makes Windows send the window messages at once: outside any update, as the hover preview does)
        cx.spawn(async move |_| geo::hide(hwnd)).detach();
    }
    if ids.is_empty() {
        cards.update(cx, |c, _| c.rects.clear());
        return;
    }
    let Some((scale, work, glass)) = popup_win::anchor_basis(cx) else { return };
    let dock = super::host::size_on(super::host::active(cx), cx);
    let n = ids.len();
    let look = PopupLook::of(cx);
    let heights: Vec<f32> = {
        let c = cards.read(cx);
        c.slots.iter().map(|s| c.height_of(s, &look)).collect()
    };
    let size = window_size(&heights, &look);
    let at = cx.try_global::<Settings>().map(|s| PopupPlace::from_setting(s.dock_popup_place)).unwrap_or_default();
    let vertical = super::host::vertical(cx);
    let stack = match at {
        PopupPlace::Dock if vertical => preview::beside_icon((glass.top + glass.bottom) / 2, glass.left, size, scale, dock, work),
        PopupPlace::Dock => preview::above_icon((glass.left + glass.right) / 2, glass.top, size, scale, dock, work),
        corner => corner_rect(corner == PopupPlace::TopRight, size, scale, work, glass, vertical, dock),
    };
    // More cards than the room has (a low screen, a big size): the oldest go, as above the most shown. Without this the last rows
    // fell below the room and were cut to nothing, and at the dock the last row is the newest card.
    let (row, gap) = (dpx(look.card_h(), scale).max(1), dpx(GAP, scale));
    // (a fifth of a row of slack: the block's height is rounded once and the rows one by one, a few pixels apart at 125 % or 175 %)
    let fit = (((stack.bottom - stack.top + gap) as f32 / (row + gap) as f32 + 0.2).floor() as usize).max(1);
    if n > fit {
        for &id in &ids[..n - fit] {
            notif_popups::dismiss(id, cx);
        }
        // (the dismissal changes the queue, which lays the rest out)
        return;
    }
    let mut rects = Vec::with_capacity(n);
    for (i, &id) in ids.iter().enumerate() {
        let top = stack.top + dpx(card_top(at, i, &heights), scale);
        let rect = Rect::from_xywh(stack.left, top, stack.width(), dpx(heights[i], scale).min(stack.bottom - top).max(1));
        let wins = &host_g(cx).wins;
        let k = match wins.iter().position(|w| w.id == Some(id)).or_else(|| wins.iter().position(|w| w.id.is_none())) {
            Some(k) => k,
            None => match make_window(cards.clone(), cx) {
                Some(w) => {
                    host_g(cx).wins.push(w);
                    host_g(cx).wins.len() - 1
                }
                None => continue,
            },
        };
        let w = &mut host_g(cx).wins[k];
        w.id = Some(id);
        let style = !std::mem::replace(&mut w.styled, true);
        let (handle, hwnd) = (w.handle, w.hwnd);
        let _ = handle.update(cx, |v, _, cx| {
            if v.id != Some(id) {
                v.id = Some(id);
                cx.notify();
            }
        });
        rects.push((id, rect));
        cx.spawn(async move |cx| {
            // never activated, no frame: what is drawn is all there is (the same styling as the hover preview). Outside any update: the
            // frame change makes Windows send the window a move and a resize at once, and inside one GPUI could not take them ("RefCell
            // already borrowed" in the log, once for each new window)
            if style && let Err(e) = island::make_popup(hwnd) {
                log::warn!("dock: a notification pop-up window could not be styled: {e:#}");
            }
            geo::show_at(hwnd, rect);
            // the glass goes on once the window is on the screen (as the islands' and the hover preview's)
            cx.update(|cx| {
                let _ = handle.update(cx, |v, _, cx| v.glass_on(rect, scale, cx));
            });
        })
        .detach();
    }
    cards.update(cx, |c, cx| {
        c.rects = rects;
        c.place = at;
        cx.notify();
    });
}

/// Every card of a program leaves the screen (its notifications stay in the bell).
fn dismiss_app(aumid: &str, cx: &mut App) {
    if cx.has_global::<PopupQueue>() {
        let ids = ids_of_app(cx.global::<PopupQueue>().items(), aumid);
        for id in ids {
            notif_popups::dismiss(id, cx);
        }
    }
}

/// A rule was chosen on a card: saved with the other settings, and every card of that program goes.
fn choose_rule(aumid: String, rule: NotifRule, cx: &mut App) {
    if !aumid.is_empty() && cx.has_global::<Settings>() {
        let key = aumid.clone();
        settings::update(cx, move |s| with_rule(&mut s.notif_rules, &key, rule));
    }
    dismiss_app(&aumid, cx);
}

/// "Mute for 1 h" was chosen on a card: the program's silence (its AUMID and the time it ends, nothing else) is saved with the other
/// settings, and every card of that program goes.
fn choose_mute(aumid: String, cx: &mut App) {
    if !aumid.is_empty() && cx.has_global::<Settings>() {
        let key = aumid.clone();
        let until = settings::now_unix() + settings::MUTE_SECS;
        settings::update(cx, move |s| settings::with_mute(&mut s.notif_muted_until, &key, until));
    }
    dismiss_app(&aumid, cx);
}

// ---------------------------------------------------------------- the cards' state

struct Slot {
    card: Card,
    /// When it came in (the fade-in runs from here; unlike `shown_at` it does not start again).
    born: Instant,
    /// When its time started: it came in, something joined it, or it was closed after being open.
    shown_at: Instant,
    paused_total: Duration,
    paused_since: Option<Instant>,
    /// Set when the queue no longer has it: it fades out and is then let go.
    leaving: Option<Instant>,
    /// The newest notification's picture on disk, filled in by a background check once the card is on the screen (see [`thumb_ok`]).
    thumb: Option<PathBuf>,
}

impl Slot {
    fn left(&self, now: Instant, life: Duration) -> Duration {
        remaining(self.shown_at, self.paused_total, self.paused_since, now, life)
    }

    /// Its time starts again (`paused`: the pointer is on the cards, so the new time starts paused too).
    fn restart(&mut self, now: Instant, paused: bool) {
        self.shown_at = now;
        self.paused_total = Duration::ZERO;
        self.paused_since = paused.then_some(now);
    }

    fn resume(&mut self, now: Instant) {
        if let Some(since) = self.paused_since.take() {
            self.paused_total += now.saturating_duration_since(since.max(self.shown_at));
        }
    }
}

/// What the card windows share: the cards, their clock, the pause and the pictures.
pub struct Cards {
    slots: Vec<Slot>,
    /// Each card window's place on the screen, device px (to read the pointer against).
    rects: Vec<(u32, Rect)>,
    /// Where the stack is, which decides from which side a card comes in.
    place: PopupPlace,
    /// The pointer is on a card: every card's time is paused.
    paused: bool,
    /// The card under the pointer (highlighted, with its "more" button).
    hover: Option<u32>,
    /// The card whose "more" menu is open: its rule buttons take the place of the body. It closes when the pointer leaves that card.
    menu: Option<u32>,
    /// The card whose copy button was just pressed, and when (its icon is a check for [`COPIED_FOR`]).
    copied: Option<(u32, Instant)>,
    /// The cards that show their earlier notifications (they do not go by the clock).
    expanded: Vec<u32>,
    icons: IconCache,
    ticker: Option<Task<()>>,
}

impl Cards {
    fn new() -> Self {
        Cards { slots: Vec::new(), rects: Vec::new(), place: PopupPlace::default(), paused: false, hover: None, menu: None, copied: None, expanded: Vec::new(), icons: IconCache::default(), ticker: None }
    }

    /// Whether a card shows its earlier notifications and the app's buttons (it holds either and was opened).
    fn is_open(&self, s: &Slot) -> bool {
        self.expanded.contains(&s.card.id) && expandable(s.card.earlier(), buttons_of(s.card.newest()).len())
    }

    /// A card's window height now, logical px: its rows, and the room of the "more" menu while that is open.
    fn height_of(&self, s: &Slot, look: &PopupLook) -> f32 {
        let buttons = if self.is_open(s) && !buttons_of(s.card.newest()).is_empty() { BUTTONS_H * look.k } else { 0.0 };
        card_height_with(look, self.rows_of(s), progress_fill(s.card.newest()).is_some()) + buttons + if self.menu == Some(s.card.id) && s.leaving.is_none() { menu_height(look) } else { 0.0 }
    }

    /// How many earlier notifications a card's window has room for now.
    fn rows_of(&self, s: &Slot) -> usize {
        expanded_rows(s.card.earlier(), self.is_open(s))
    }

    /// The queue's newest cards (at most the user's maximum) are the cards: new ones come in, changed ones start their time again,
    /// ones that are gone fade out.
    fn set_items(&mut self, items: &[Card], cx: &mut Context<Self>) {
        let now = Instant::now();
        let animate = settings::animations();
        for s in self.slots.iter_mut().filter(|s| s.leaving.is_none()) {
            if !items.iter().any(|c| c.id == s.card.id) {
                s.leaving = Some(now);
            }
        }
        if !animate {
            self.slots.retain(|s| s.leaving.is_none());
        }
        let paused = self.paused;
        // (the pictures to check once the loop is done: a card is born without its thumbnail)
        let mut checks: Vec<(u32, u32, Vec<PathBuf>)> = Vec::new();
        for c in items {
            match self.slots.iter_mut().find(|s| s.card.id == c.id) {
                Some(s) if s.leaving.is_none() => {
                    if s.card.rev != c.rev {
                        s.card = c.clone();
                        s.thumb = None;
                        checks.push((c.id, c.rev, thumb_candidates(c.newest())));
                        s.restart(now, paused);
                    }
                }
                Some(_) => {}
                None => {
                    self.slots.push(Slot { card: c.clone(), born: now, shown_at: now, paused_total: Duration::ZERO, paused_since: paused.then_some(now), leaving: None, thumb: None });
                    checks.push((c.id, c.rev, thumb_candidates(c.newest())));
                }
            }
        }
        for (id, rev, paths) in checks {
            Self::check_thumb(id, rev, paths, cx);
        }
        // (the app's activator and package schemes, for the buttons that need them: one look-up per app at a time, off this thread)
        let mut wanted: Vec<String> = Vec::new();
        for s in self.slots.iter().filter(|s| s.leaving.is_none()) {
            let t = s.card.newest();
            if activate::wants_lookup(t.rich.as_deref()) && !wanted.iter().any(|a| a.eq_ignore_ascii_case(&t.app_id)) && activate::claim_lookup(&t.app_id) {
                wanted.push(t.app_id.clone());
            }
        }
        for aumid in wanted {
            Self::check_activator(aumid, cx);
        }
        // (a card back to one notification and without buttons is closed: it does not open by itself when the next one arrives)
        let live: Vec<u32> = self.slots.iter().filter(|s| expandable(s.card.earlier(), buttons_of(s.card.newest()).len())).map(|s| s.card.id).collect();
        self.expanded.retain(|id| live.contains(id));
        self.start_ticking(cx);
        cx.notify();
    }

    /// Looks at the pictures on a background thread (a mapped drive or a link to a share can block for the network's timeout) and gives
    /// the first good one to the card, if that card is still there and has not changed since (`rev`).
    fn check_thumb(id: u32, rev: u32, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        if paths.is_empty() {
            return;
        }
        cx.spawn(async move |this, cx| {
            let found = cx.background_executor().spawn(async move { paths.into_iter().find(|p| thumb_ok(p)) }).await;
            let Some(path) = found else { return };
            let _ = this.update(cx, |v, cx| {
                if let Some(s) = v.slots.iter_mut().find(|s| s.card.id == id && s.card.rev == rev) {
                    s.thumb = Some(path);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Looks the app up on a background thread (the registry, the app's shortcut, its package's manifest; claimed by
    /// `activate::claim_lookup`); once something is found, the cards of that app may show their app buttons, so they are drawn and laid
    /// out again.
    fn check_activator(aumid: String, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let found = cx.background_executor().spawn(async move { {
                let k = activate::find(&aumid);
                k.activator || !k.schemes.is_empty()
            }).await;
            if found {
                let _ = this.update(cx, |_, cx| {
                    cx.notify();
                    cx.defer(place);
                });
            }
        })
        .detach();
    }

    fn start_ticking(&mut self, cx: &mut Context<Self>) {
        if self.ticker.is_some() || self.slots.is_empty() {
            return;
        }
        self.ticker = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(TICK).await;
                let more = this.update(cx, |v, cx| v.tick(cx));
                if !matches!(more, Ok(true)) {
                    break;
                }
            }
        }));
    }

    /// One step of the clock: the pointer is read, cards whose time is up are dismissed, cards that finished leaving are let go.
    /// Returns whether the ticking goes on.
    fn tick(&mut self, cx: &mut Context<Self>) -> bool {
        let now = Instant::now();
        let (hover, inside) = pointer_on(&self.rects, geo::cursor(), self.hover);
        let moved = hover != self.hover || inside != self.paused;
        self.hover = hover;
        let menu_was = self.menu;
        self.menu = menu_after(self.menu, hover);
        self.set_paused(inside, now);
        let life = PopupLook::of(cx).life();
        let before = self.slots.len();
        self.slots.retain(|s| s.leaving.is_none_or(|at| now.saturating_duration_since(at).as_millis() < u128::from(LEAVE_MS)));
        // (an open card stays until it is closed)
        let due: Vec<u32> = self.slots.iter().filter(|s| s.leaving.is_none() && !self.is_open(s) && s.left(now, life).is_zero()).map(|s| s.card.id).collect();
        let changed = self.slots.len() != before;
        let empty = self.slots.is_empty();
        if empty {
            self.ticker = None;
            self.hover = None;
            self.menu = None;
            self.copied = None;
            self.paused = false;
            self.expanded.clear();
        }
        // (a redraw only when something on the cards moves: the time line runs while not paused, a card comes in or goes, the pointer
        // went to another card; three windows redrawn every 16 ms for nothing made the hover stutter)
        let moving = self.slots.iter().any(|s| s.leaving.is_some() || now.saturating_duration_since(s.born).as_millis() < u128::from(ENTER_MS));
        if !self.paused || moving || moved || changed {
            cx.notify();
        }
        if !due.is_empty() {
            cx.defer(move |cx| {
                for id in due {
                    notif_popups::dismiss(id, cx);
                }
            });
        }
        if changed || self.menu != menu_was {
            // (a card has gone: its window is hidden and the others close up, or all go when none is left; a menu that closed gives
            // its room back)
            cx.defer(place);
        }
        !empty
    }

    fn set_paused(&mut self, on: bool, now: Instant) {
        if on == self.paused {
            return;
        }
        self.paused = on;
        for s in &mut self.slots {
            if on {
                s.paused_since.get_or_insert(now);
            } else {
                s.resume(now);
            }
        }
    }

    /// The pointer came onto a card: shown at once, without waiting for the tick (which alone decides when it has left, see
    /// [`pointer_on`]).
    fn hover_card(&mut self, id: u32, on: bool, cx: &mut Context<Self>) {
        if on && self.hover != Some(id) {
            self.hover = Some(id);
            self.set_paused(true, Instant::now());
            cx.notify();
        }
    }

    /// The "more" button of a card: opens its menu (the rule buttons), or closes it again.
    fn toggle_menu(&mut self, id: u32, cx: &mut Context<Self>) {
        self.menu = if self.menu == Some(id) { None } else { Some(id) };
        cx.notify();
        // (the window is taller by the menu while it is open: the stack is laid out again)
        cx.defer(place);
    }

    /// The copy button of a card: the code of its newest notification, or its text, goes on the clipboard and the button shows a check
    /// for a moment. The card stays (and the click is not the card's, which would open the app).
    fn copy(&mut self, id: u32, cx: &mut Context<Self>) {
        let Some(text) = self.toast_of(id).map(|t| text_to_copy(&t.title, &t.body)) else { return };
        if text.is_empty() {
            return;
        }
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        let at = Instant::now();
        self.copied = Some((id, at));
        cx.notify();
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(COPIED_FOR).await;
            let _ = this.update(cx, |c, cx| {
                if c.copied == Some((id, at)) {
                    c.copied = None;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// The clock button of a card: the whole card (a conversation included) goes and comes back later. The click is not the card's.
    fn snooze(&mut self, id: u32, cx: &mut Context<Self>) {
        cx.defer(move |cx| notif_popups::snooze_card(id, cx));
    }

    /// "Mute for 1 h" of a card's menu.
    fn mute(&mut self, id: u32, cx: &mut Context<Self>) {
        let Some(aumid) = self.toast_of(id).map(|t| t.app_id.clone()) else { return };
        cx.defer(move |cx| choose_mute(aumid, cx));
    }

    /// "Dismiss all" of a card's menu: every card leaves the screen and the queue is emptied (the notifications stay in the bell).
    fn dismiss_all(&mut self, cx: &mut Context<Self>) {
        cx.defer(notif_popups::clear);
    }

    /// The arrow of a card that holds more than one notification: shows or hides the earlier ones. Closing starts the card's time again.
    fn toggle_expand(&mut self, id: u32, cx: &mut Context<Self>) {
        let paused = self.paused;
        let Some(s) = self.slots.iter_mut().find(|s| s.card.id == id && s.leaving.is_none() && expandable(s.card.earlier(), buttons_of(s.card.newest()).len())) else { return };
        if let Some(i) = self.expanded.iter().position(|e| *e == id) {
            self.expanded.remove(i);
            s.restart(Instant::now(), paused);
        } else {
            self.expanded.push(id);
        }
        cx.notify();
        // (the window is as tall as the rows it shows: the stack is laid out again)
        cx.defer(place);
    }

    /// The cards that have left the queue and are fading out.
    fn leaving_ids(&self) -> Vec<u32> {
        self.slots.iter().filter(|s| s.leaving.is_some()).map(|s| s.card.id).collect()
    }

    /// The notification a card shows (its newest).
    fn toast_of(&self, id: u32) -> Option<&Toast> {
        self.slots.iter().find(|s| s.card.id == id && s.leaving.is_none()).map(|s| s.card.newest())
    }

    /// The card was clicked: the notification is opened ([`open_toast`]: its conversation, else its app) and the card leaves.
    /// A second click on the same card is ignored: it is marked leaving here, before the deferred dismiss.
    fn open(&mut self, id: u32, cx: &mut Context<Self>) {
        let Some(t) = self.toast_of(id) else { return };
        open_toast(t);
        self.leave(id, cx);
    }

    /// One of the app's buttons of an open card was pressed (the very button drawn): it is handed to the app and the card leaves, as
    /// after a click on it.
    fn press(&mut self, id: u32, button: Button, cx: &mut Context<Self>) {
        let Some(t) = self.toast_of(id) else { return };
        activate::press(AppEntry { name: t.app.clone(), id: t.app_id.clone() }, button);
        self.leave(id, cx);
    }

    /// Marks a card leaving now (no second opening) and dismisses it from the message loop.
    fn leave(&mut self, id: u32, cx: &mut Context<Self>) {
        if let Some(s) = self.slots.iter_mut().find(|s| s.card.id == id && s.leaving.is_none()) {
            s.leaving = Some(Instant::now());
        }
        self.start_ticking(cx);
        cx.notify();
        cx.defer(move |cx| notif_popups::dismiss(id, cx));
    }

    fn rule(&mut self, id: u32, rule: NotifRule, cx: &mut Context<Self>) {
        let Some(aumid) = self.toast_of(id).map(|t| t.app_id.clone()) else { return };
        // (written from the message loop, outside this update: saving the settings refreshes the windows)
        cx.defer(move |cx| choose_rule(aumid, rule, cx));
    }

    /// A program's picture at `icon` px, a first-letter box until it has arrived.
    fn picture(&mut self, app_id: &str, name: &str, placeholder: Hsla, icon: f32, scale: f32, cx: &mut Context<Self>) -> AnyElement {
        let px_size = (icon * scale.max(1.0)).ceil() as u32;
        let key = format!("p:{app_id}@{px_size}");
        if !app_id.is_empty() {
            if let Some(img) = self.icons.get(&key) {
                return gpui_kit::img(img).size(px(icon)).flex_shrink_0().into_any_element();
            }
            if self.icons.start_loading(&key, Instant::now()) {
                let (k, src) = (key.clone(), IconSource::Packaged(app_id.to_string()));
                cx.spawn(async move |this, cx| {
                    let srcs = vec![src];
                    let bgra = cx.background_executor().spawn(async move { icons::load_bgra(&srcs, px_size) }).await;
                    let retry = this.update(cx, |me, cx| {
                        let retry = me.icons.finish(&k, bgra.and_then(icons::to_image), Instant::now());
                        cx.notify();
                        retry
                    });
                    if matches!(retry, Ok(true)) {
                        cx.background_executor().timer(icons::RETRY_AFTER).await;
                        let _ = this.update(cx, |_, cx| cx.notify());
                    }
                })
                .detach();
            }
        }
        div()
            .size(px(icon))
            .flex_shrink_0()
            .rounded(px(icon * 0.24))
            .bg(placeholder)
            .flex()
            .items_center()
            .justify_center()
            .text_size(px(icon * 0.5))
            .map(|d| match unnamed(name) {
                // (Windows gave neither the program nor its name: a bell, not a "?")
                true => d.child(Icon::new(L::Bell).size(px(icon * 0.55))),
                false => d.child(super::plan::initial(name)),
            })
            .into_any_element()
    }
}

/// A program Windows told nothing about (no AppUserModelID registered, so no name): its picture is a bell.
pub(super) fn unnamed(name: &str) -> bool {
    !name.chars().any(char::is_alphanumeric)
}

// ---------------------------------------------------------------- one card's window

pub struct CardView {
    cards: Entity<Cards>,
    /// The card shown; `None` while the window is free.
    id: Option<u32>,
    hwnd: isize,
    /// The island glass while the window is on the screen; `None` (or its fallback) paints the islands' own fill.
    glass: Option<IslandGlass>,
    /// Looks at the engine and at the brightness behind the glass a few times a second, while the glass is on.
    glass_ticker: Option<Task<()>>,
    focus: FocusHandle,
    _cards: Subscription,
}

impl CardView {
    fn new(cards: Entity<Cards>, cx: &mut Context<Self>) -> Self {
        let sub = cx.observe(&cards, |_, _, cx| cx.notify());
        CardView { cards, id: None, hwnd: 0, glass: None, glass_ticker: None, focus: cx.focus_handle(), _cards: sub }
    }

    /// The window is on the screen at `rect` (device px): the island glass fills it, with the dock's radius and shadow and the tone
    /// that follows what is behind it. Called again when the window moves: only a new size is told to the engine.
    fn glass_on(&mut self, rect: Rect, scale: f32, cx: &mut Context<Self>) {
        if self.hwnd == 0 || self.id.is_none() || PopupLook::of(cx).theme != PopupTheme::Glass {
            return;
        }
        let shape = [0.0, 0.0, rect.width() as f32, rect.height() as f32];
        if let Some(g) = self.glass.as_mut() {
            g.set_shape(shape);
            return;
        }
        let dark = cx.try_global::<Env>().is_none_or(|e| e.dark);
        let mut g = IslandGlass::new();
        g.set_shape(shape);
        g.start(self.hwnd, dark, scale, backdrop::now_ms());
        self.glass = Some(g);
        self.glass_ticker = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(GLASS_TICK).await;
                let more = this.update(cx, |v, cx| {
                    let Some(g) = v.glass.as_mut() else { return false };
                    let now = backdrop::now_ms();
                    let (a, b) = (g.tick(now), g.poll_tone(now));
                    if a || b {
                        cx.notify();
                    }
                    true
                });
                if !matches!(more, Ok(true)) {
                    break;
                }
            }
        }));
        cx.notify();
    }

    /// The window is hidden: the glass comes off (a new one goes on when it shows again).
    fn glass_off(&mut self) {
        if let Some(mut g) = self.glass.take() {
            g.release();
        }
        self.glass_ticker = None;
    }
}

impl Render for CardView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let root = div().id("notif-card").relative().size_full().track_focus(&self.focus);
        let Some(id) = self.id else { return root.into_any_element() };
        let now = Instant::now();
        let look = PopupLook::of(cx);
        let k = look.k;
        // every size of the card follows the chosen card size
        let z = move |v: f32| px(v * k);
        let (toast, thumb, earlier, earlier_lines, open, born, left, leaving, hot, menu, app_buttons) = {
            let c = self.cards.read(cx);
            let Some(s) = c.slots.iter().find(|s| s.card.id == id) else { return root.into_any_element() };
            let live = s.leaving.is_none();
            let open = c.is_open(s);
            // (the earlier ones an open card shows: the oldest of them on top, the newest just above the card's own text)
            let newest = s.card.newest();
            let shown = expanded_rows(s.card.earlier(), open);
            let before = &s.card.toasts[..s.card.toasts.len() - 1];
            let lines: Vec<SharedString> = before[before.len() - shown..].iter().map(|t| SharedString::from(earlier_line(t, &newest.title))).collect();
            (newest.clone(), s.thumb.clone(), s.card.earlier(), lines, open, s.born, s.left(now, look.life()), s.leaving, c.hover == Some(id) && live, c.menu == Some(id) && live, buttons_of(newest))
        };
        let place = self.cards.read(cx).place;
        let (env_dark, accent, scale) = cx.try_global::<Env>().map_or((true, 0x0A84FF, 1.0), |e| (e.dark, e.accent, e.scale));
        // the island's colours: those that suit what is behind the glass, eased (as `host::frame_palette` gives the islands); a fixed
        // light or dark theme is a solid card of that theme, without the glass
        let clock = backdrop::now_ms();
        let (pal, mut fallback) = match look.theme {
            PopupTheme::Light | PopupTheme::Dark => {
                self.glass_off();
                (Palette { mix: if look.theme == PopupTheme::Dark { 0.0 } else { 1.0 } }, true)
            }
            PopupTheme::Glass => match self.glass.as_ref() {
                Some(g) => {
                    if !g.tone_settled(clock) {
                        window.request_animation_frame();
                    }
                    (g.palette(clock), g.fallback() || g.plain())
                }
                None => (Palette { mix: if env_dark { 0.0 } else { 1.0 } }, true),
            },
        };
        // a card that goes: the glass cannot fade, so it gives way to the islands' own fill, which fades with the card
        if leaving.is_some() {
            if let Some(g) = self.glass.as_mut() {
                g.set_hidden(true);
            }
            fallback = true;
        }
        let animate = settings::animations();
        let (opacity, shift) = match leaving {
            Some(at) => {
                let p = progress(now.saturating_duration_since(at).as_millis() as u64, LEAVE_MS, animate);
                (1.0 - p, p * SHIFT)
            }
            None => {
                let p = progress(now.saturating_duration_since(born).as_millis() as u64, ENTER_MS, animate);
                (p, (1.0 - p) * SHIFT)
            }
        };
        let shift = content_shift(place, shift);
        let (text, secondary) = (pal.text().hsla(), pal.text_secondary().hsla());
        let placeholder = pal.placeholder_fill().hsla();
        let (button_fill, button_hot) = (pal.field_fill().hsla(), pal.pressed_fill().hsla());
        let card_hot = pal.hover_fill().hsla();
        let bar = Tint::new(accent & 0xFF_FFFF, 0.85).hsla();
        let words = Words::current();
        // (kept until closed, or open: no time line)
        let fraction = look.lifetime.filter(|_| !open && !menu).map(|l| (left.as_secs_f32() / l.as_secs_f32()).clamp(0.0, 1.0));
        let icon = APP_ICON * k;
        let picture = self.cards.update(cx, |c, cx| c.picture(&toast.app_id, &toast.app, placeholder, icon, scale, cx));
        // the progress bar of the notification (not the time line at the card's foot: that is 2 px and has no track)
        let fill = progress_fill(&toast);
        let track = pal.pressed_fill().hsla();
        let round_thumb = toast.rich.as_deref().and_then(|r| r.images.first()).is_some_and(|i| i.crop == "circle");
        let heading: SharedString = if toast.app.trim().is_empty() { super::notif_model::unknown_app(words).into() } else { toast.app.clone().into() };
        let heading_line = heading.clone();
        let when: SharedString = (words.tr)("şimdi").into();
        let copied = self.cards.read(cx).copied.is_some_and(|(i, _)| i == id);
        // a small round button of the corner (copy, "more", the x)
        let round = move |key: &'static str, icon: L, on: bool, color: Hsla| {
            div()
                .id(key)
                .size(z(CORNER_BTN))
                .flex_shrink_0()
                .flex()
                .items_center()
                .justify_center()
                .rounded_full()
                .bg(if on { button_hot } else { button_fill })
                .cursor_pointer()
                .hover(move |s| s.bg(button_hot))
                .child(Icon::new(icon).size(z(10.)).text_color(color))
        };
        let (menu_cards, expand_cards, copy_cards) = (self.cards.clone(), self.cards.clone(), self.cards.clone());
        let (snooze_cards, strip_expand_cards) = (self.cards.clone(), self.cards.clone());
        let (mute_cards, bell_cards, ignore_cards, all_cards) = (self.cards.clone(), self.cards.clone(), self.cards.clone(), self.cards.clone());
        let can_open = expandable(earlier, app_buttons.len());
        let expand_tip = (words.tr)(match (earlier > 0, open) {
            (true, true) => "Önceki bildirimleri gizle",
            (true, false) => "Önceki bildirimleri göster",
            (false, true) => "Bildirimin düğmelerini gizle",
            (false, false) => "Bildirimin düğmelerini göster",
        });
        let copy_tip = (words.tr)(if copied { "Kopyalandı" } else { "Kopyala" });
        let snooze_tip = (words.tr)("1 saat ertele");
        let more_tip = (words.tr)("Diğer işlemler");
        let x_tip = (words.tr)("Gizle");
        let pill = Tint::new(accent & 0xFF_FFFF, 0.22).hsla();
        let radius = rf_win::dock::layout::radius();
        let (hover_cards, open_cards) = (self.cards.clone(), self.cards.clone());
        // the entries of the "more" menu: a 24 px row, whose press is its own (the card under it would take it as its click and open
        // the app)
        let entry = |n: usize| div().id(("np-menu", n)).w_full().h(z(24.)).px(z(8.)).flex().items_center().gap(z(4.)).rounded(z(6.)).text_size(z(12.)).text_color(text).cursor_pointer().hover(move |s| s.bg(button_hot));
        // "Mute <app> for 1 h": the app's name is what is cut (with an ellipsis) when it is long, not the words around it
        let mute_text = (words.tr)("{app} uygulamasını 1 saat sessize al");
        let (mute_before, mute_after) = mute_text.split_once("{app}").unwrap_or((mute_text, ""));
        let (mute_before, mute_after) = (mute_before.trim(), mute_after.trim());
        // the app's buttons of an open card (only those the dock can press, see `activate::buttons`): a row under the card's own
        // part, each button as discreet as the menu's entries, its label cut with an ellipsis; a press is the button's, not the card's
        let press_cards = self.cards.clone();
        let buttons_row = move |list: Vec<Button>| {
            div().w_full().h(z(BUTTONS_H)).flex_shrink_0().px(z(PAD)).pb(z(8.)).flex().gap(z(6.)).on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation()).children(list.into_iter().enumerate().map(|(n, b)| {
                let cards = press_cards.clone();
                div()
                    .id(("np-button", n))
                    .flex_1()
                    .min_w_0()
                    .h(z(24.))
                    .px(z(8.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(z(6.))
                    .bg(button_fill)
                    .text_size(z(12.))
                    .text_color(text)
                    .cursor_pointer()
                    .hover(move |s| s.bg(button_hot))
                    .child(div().min_w_0().truncate().child(b.label.clone()))
                    .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                        cx.stop_propagation();
                        let b = b.clone();
                        cards.update(cx, |c, cx| c.press(id, b, cx));
                    })
            }))
        };
        let menu_panel = move || {
            // (a press between the entries is the menu's, not the card's)
            div().w_full().h(z(MENU_H)).flex_shrink_0().px(z(PAD)).pb(z(8.)).on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation()).child(
                div()
                    .size_full()
                    .p(z(4.))
                    .rounded(z(10.))
                    .bg(button_fill)
                    .flex()
                    .flex_col()
                    .child(
                        entry(0)
                            .child(div().flex_shrink_0().whitespace_nowrap().child(mute_before.to_string()))
                            .child(div().min_w_0().truncate().font_weight(FontWeight::SEMIBOLD).child(heading.clone()))
                            .child(div().flex_shrink_0().whitespace_nowrap().child(mute_after.to_string()))
                            .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                                cx.stop_propagation();
                                mute_cards.update(cx, |c, cx| c.mute(id, cx));
                            }),
                    )
                    .child(entry(1).child(div().flex_1().min_w_0().truncate().child((words.tr)("Bu uygulama için yalnızca zil"))).on_mouse_down(MouseButton::Left, move |_, _, cx| {
                        cx.stop_propagation();
                        bell_cards.update(cx, |c, cx| c.rule(id, NotifRule::Bell, cx));
                    }))
                    .child(entry(2).child(div().flex_1().min_w_0().truncate().child((words.tr)("Bu uygulamayı yoksay"))).on_mouse_down(MouseButton::Left, move |_, _, cx| {
                        cx.stop_propagation();
                        ignore_cards.update(cx, |c, cx| c.rule(id, NotifRule::Ignore, cx));
                    }))
                    .child(div().w_full().h(px(1.)).my(z(3.)).bg(button_hot))
                    .child(entry(3).child(div().flex_1().min_w_0().truncate().child((words.tr)("Tümünü kapat"))).on_mouse_down(MouseButton::Left, move |_, _, cx| {
                        cx.stop_propagation();
                        all_cards.update(cx, |c, cx| c.dismiss_all(cx));
                    })),
            )
        };
        // the arrow of a conversation: opens and closes the earlier notifications (its own press, not the card's). One in the title row
        // (no pointer) and one in the strip (pointer on the card): only one of them is drawn at a time
        let arrow = move |cards: Entity<Cards>| {
            round("np-expand", if open { L::ChevronUp } else { L::ChevronDown }, open, secondary)
                .tooltip(move |w, cx| gpui_kit::component::tooltip::Tooltip::new(expand_tip).build(w, cx))
                .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                    cx.stop_propagation();
                    cards.update(cx, |c, cx| c.toggle_expand(id, cx));
                })
        };
        // how many came before this one
        let earlier_pill = move || {
            div()
                .flex_shrink_0()
                .h(z(16.))
                .px(z(6.))
                .flex()
                .items_center()
                .rounded_full()
                .bg(pill)
                .text_size(z(10.5))
                .font_weight(FontWeight::SEMIBOLD)
                .child(format!("+{earlier}"))
        };
        // the corner: only under the pointer, laid over the title row's right end with a fill of its own (the card's own tone, opaque
        // enough that what is under it does not show) and the pointer's highlight over it. From the left: the `+N` pill and the arrow
        // of a conversation (the row's own are not drawn meanwhile), copy, snooze, "more" (not for a notification whose program Windows
        // did not name: there is no rule to save for it), the x
        let mut strip_fill = pal.fallback_fill().hsla();
        strip_fill.a = strip_fill.a.max(CORNER_OPAQUE);
        let corner = div()
            .absolute()
            .top(z(12. - CORNER_PAD))
            .right(z(PAD - CORNER_PAD))
            .rounded_full()
            .bg(strip_fill)
            // (a press between two buttons is the strip's, not the card's: it does not open the app)
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .h(z(CORNER_BTN + 2. * CORNER_PAD))
                    .px(z(CORNER_PAD))
                    .rounded_full()
                    .bg(card_hot)
                    .flex()
                    .items_center()
                    .gap(z(CORNER_GAP))
                    .when(earlier > 0, |d| d.child(earlier_pill()))
                    .when(can_open, |d| d.child(arrow(strip_expand_cards)))
                    .child(round("np-copy", if copied { L::Check } else { L::Copy }, copied, if copied { bar } else { secondary }).tooltip(move |w, cx| gpui_kit::component::tooltip::Tooltip::new(copy_tip).build(w, cx)).on_mouse_down(MouseButton::Left, move |_, _, cx| {
                        cx.stop_propagation();
                        copy_cards.update(cx, |c, cx| c.copy(id, cx));
                    }))
                    .child(round("np-snooze", L::Clock, false, secondary).tooltip(move |w, cx| gpui_kit::component::tooltip::Tooltip::new(snooze_tip).build(w, cx)).on_mouse_down(MouseButton::Left, move |_, _, cx| {
                        cx.stop_propagation();
                        snooze_cards.update(cx, |c, cx| c.snooze(id, cx));
                    }))
                    .when(!toast.app_id.trim().is_empty(), |d| {
                        d.child(round("np-more", L::Ellipsis, menu, secondary).tooltip(move |w, cx| gpui_kit::component::tooltip::Tooltip::new(more_tip).build(w, cx)).on_mouse_down(MouseButton::Left, move |_, _, cx| {
                            cx.stop_propagation();
                            menu_cards.update(cx, |c, cx| c.toggle_menu(id, cx));
                        }))
                    })
                    .child(round("np-x", L::X, false, secondary).tooltip(move |w, cx| gpui_kit::component::tooltip::Tooltip::new(x_tip).build(w, cx)).on_mouse_down(MouseButton::Left, move |_, _, cx| {
                        cx.stop_propagation();
                        notif_popups::dismiss(id, cx);
                    })),
            );
        root.rounded(px(radius))
            .overflow_hidden()
            .when(fallback, |d| d.bg(pal.fallback_fill().hsla()))
            .opacity(opacity)
            .text_color(text)
            .cursor_pointer()
            .on_hover(move |on: &bool, _, cx| hover_cards.update(cx, |c, cx| c.hover_card(id, *on, cx)))
            .on_click(move |_, _, cx| open_cards.update(cx, |c, cx| c.open(id, cx)))
            .on_key_down(cx.listener(move |_, ev: &KeyDownEvent, _, cx| {
                if ev.keystroke.key == "escape" {
                    cx.stop_propagation();
                    notif_popups::dismiss(id, cx);
                }
            }))
            .child(
                div()
                    .size_full()
                    .relative()
                    .top(px(shift))
                    // (rounded as the card: the clip of `overflow_hidden` is square, so a square highlight showed past the corners)
                    .rounded(px(radius))
                    .when(hot, |d| d.bg(card_hot))
                    .flex()
                    .flex_col()
                    .child(
                        // the card's own part (the window is taller than it by the earlier rows an open card shows and by the menu)
                        div()
                            .w_full()
                            .flex_1()
                            .min_h_0()
                            .relative()
                            .px(z(PAD))
                            .py(z(12.))
                            .flex()
                            .gap(z(12.))
                            .child(div().pt(z(2.)).child(picture))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .flex_col()
                                    .gap(z(1.))
                                    .child(
                                        // (the whole width: the corner's strip is laid over this row's right end while the pointer is on the card)
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(z(6.))
                                            .h(z(18.))
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .flex()
                                                    .items_center()
                                                    .gap(z(6.))
                                                    .child(div().min_w_0().truncate().text_size(z(13.)).font_weight(FontWeight::SEMIBOLD).child(toast.title.clone()))
                                                    .when(earlier > 0 && !hot, |d| d.child(earlier_pill())),
                                            )
                                            .child(div().flex_shrink_0().text_size(z(11.)).text_color(secondary).child(when))
                                            .when(can_open && !hot, |d| d.child(arrow(expand_cards))),
                                    )
                                    .child(div().h(z(15.)).truncate().text_size(z(11.)).text_color(secondary).child(heading_line))
                                    // the earlier notifications of an open card, one line each (the rows are what the window grew by: `ROW_H`)
                                    .children(earlier_lines.into_iter().map(|line| div().h(z(16.)).truncate().text_size(z(11.5)).text_color(secondary).child(line)))
                                    // two lines of the body, with the notification's picture (a local file) beside them
                                    .child(
                                        div()
                                            .w_full()
                                            .flex()
                                            .gap(z(8.))
                                            .child(div().flex_1().min_w_0().text_size(z(12.)).line_height(z(16.)).max_h(z(32.)).overflow_hidden().child(toast.body.clone()))
                                            .when_some(thumb, |d, path| {
                                                d.child(
                                                    div()
                                                        .size(z(THUMB))
                                                        .flex_shrink_0()
                                                        .overflow_hidden()
                                                        .when(round_thumb, |d| d.rounded_full())
                                                        .when(!round_thumb, |d| d.rounded(z(6.)))
                                                        .bg(placeholder)
                                                        .child(img(path).size_full().object_fit(ObjectFit::Cover)),
                                                )
                                            }),
                                    )
                                    // the progress bar: a 4 px bar on its own track, 4 px under the text (the window is taller by
                                    // `PROGRESS_H` for it)
                                    .when_some(fill, |d, fill| {
                                        d.child(
                                            div()
                                                .mt(z(4.))
                                                .w_full()
                                                .h(z(4.))
                                                .flex_shrink_0()
                                                .rounded_full()
                                                .bg(track)
                                                .overflow_hidden()
                                                .child(div().h_full().w(relative(fill)).rounded_full().bg(bar)),
                                        )
                                    }),
                            )
                            .when(hot, |d| d.child(corner)),
                    )
                    // the app's buttons of an open card, below the card's own part
                    .when(open && !app_buttons.is_empty(), |d| d.child(buttons_row(app_buttons)))
                    // the "more" menu, below the card's own part
                    .when(menu, |d| d.child(menu_panel())),
            )
            // the time that is left: a thin line inside the card's bottom edge
            .when_some(fraction, |d, fraction| {
                d.child(
                    div()
                        .absolute()
                        .left(z(PAD + APP_ICON + 12.))
                        .bottom(z(7.))
                        .h(px(2.))
                        .w(z((CARD_W - 2. * PAD - APP_ICON - 12.) * fraction))
                        .rounded_full()
                        .bg(bar),
                )
            })
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    // Named, so it wins over the glob: `gpui_kit::*` (through `super::*`) brings GPUI's own `test` attribute, which would take the
    // place of the built-in one (see the note in `cal_view.rs`).
    use std::prelude::v1::test;

    #[test]
    fn a_program_windows_names_nothing_about_gets_the_bell_and_a_named_one_its_letter() {
        assert!(unnamed(""));
        assert!(unnamed("  "));
        assert!(!unnamed("Posta"));
        assert_eq!(super::super::plan::initial("Posta"), "P");
    }

    fn at(base: Instant, ms: u64) -> Instant {
        base + Duration::from_millis(ms)
    }

    #[test]
    fn the_time_runs_down_from_five_seconds() {
        let t0 = Instant::now();
        assert_eq!(remaining(t0, Duration::ZERO, None, t0, LIFETIME), LIFETIME);
        assert_eq!(remaining(t0, Duration::ZERO, None, at(t0, 3_000), LIFETIME), Duration::from_secs(2));
        assert_eq!(remaining(t0, Duration::ZERO, None, at(t0, 5_000), LIFETIME), Duration::ZERO);
        assert_eq!(remaining(t0, Duration::ZERO, None, at(t0, 9_000), LIFETIME), Duration::ZERO, "never below zero");
    }

    #[test]
    fn a_card_kept_until_closed_never_runs_out() {
        let t0 = Instant::now();
        let look = PopupLook::from_values(0, 100, 0, 3);
        assert_eq!(look.lifetime, None);
        assert!(!remaining(t0, Duration::ZERO, None, at(t0, 86_400_000), look.life()).is_zero());
        let ten = PopupLook::from_values(10, 100, 0, 3);
        assert_eq!(remaining(t0, Duration::ZERO, None, at(t0, 8_000), ten.life()), Duration::from_secs(2));
    }

    #[test]
    fn the_look_reads_the_settings_and_falls_back_to_the_default() {
        assert_eq!(PopupLook::from_values(5, 100, 0, 3), PopupLook::default());
        let d = Settings::default();
        assert_eq!(PopupLook::from_values(d.dock_popup_secs, d.dock_popup_size, d.dock_popup_theme, d.dock_popup_max), PopupLook::default(), "the defaults are the old look");
        assert_eq!(PopupLook::from_values(7, 50, 9, 0), PopupLook::default(), "unknown numbers");
        assert_eq!(PopupLook::from_values(7, 50, 9, 9).max_shown, MAX_SHOWN);
        let l = PopupLook::from_values(3, 120, 2, 5);
        assert_eq!((l.lifetime, l.max_shown, l.theme), (Some(Duration::from_secs(3)), 5, PopupTheme::Dark));
        assert_eq!(l.card_w(), CARD_W * 1.2);
        assert_eq!(PopupLook::from_values(5, 85, 1, 1).theme, PopupTheme::Light);
    }

    #[test]
    fn the_rule_buttons_need_the_more_menu_and_go_with_the_pointer() {
        assert_eq!(menu_after(Some(1), Some(1)), Some(1), "open while the pointer is on its card");
        assert_eq!(menu_after(Some(1), Some(2)), None, "another card: closed");
        assert_eq!(menu_after(Some(1), None), None, "pointer gone: closed");
        assert_eq!(menu_after(None, Some(1)), None, "the pointer alone never opens it");
    }

    #[test]
    fn a_pause_stops_the_clock_and_its_end_gives_the_time_back() {
        let t0 = Instant::now();
        // paused at 3 s: still 2 s left however long the pointer stays
        assert_eq!(remaining(t0, Duration::ZERO, Some(at(t0, 3_000)), at(t0, 3_000), LIFETIME), Duration::from_secs(2));
        assert_eq!(remaining(t0, Duration::ZERO, Some(at(t0, 3_000)), at(t0, 60_000), LIFETIME), Duration::from_secs(2));
        // resumed at 10 s (7 s paused): at 12 s it has run 12 - 7 = 5 s
        assert_eq!(remaining(t0, Duration::from_secs(7), None, at(t0, 10_000), LIFETIME), Duration::from_secs(2));
        assert_eq!(remaining(t0, Duration::from_secs(7), None, at(t0, 12_000), LIFETIME), Duration::ZERO);
        // two pauses add up
        assert_eq!(remaining(t0, Duration::from_millis(1_500), Some(at(t0, 4_000)), at(t0, 8_000), LIFETIME), Duration::from_millis(2_500));
    }

    #[test]
    fn a_pause_that_began_before_the_card_counts_from_the_card() {
        let t0 = Instant::now();
        let mut s = Slot { card: card(toast(1, "a")), born: t0, shown_at: at(t0, 1_000), paused_total: Duration::ZERO, paused_since: Some(at(t0, 500)), leaving: None, thumb: None };
        s.resume(at(t0, 2_000));
        assert_eq!(s.paused_total, Duration::from_millis(1_000), "from 1 s (its own start), not 0.5 s");
        assert!(s.paused_since.is_none());
        s.resume(at(t0, 3_000));
        assert_eq!(s.paused_total, Duration::from_millis(1_000), "resuming twice changes nothing");
    }

    #[test]
    fn the_motion_eases_out_and_is_skipped_with_animations_off() {
        assert_eq!(progress(0, 160, true), 0.0);
        assert_eq!(progress(160, 160, true), 1.0);
        assert_eq!(progress(500, 160, true), 1.0);
        let half = progress(80, 160, true);
        assert!(half > 0.5 && half < 1.0, "eased out: more than half done at half the time ({half})");
        assert_eq!(progress(0, 160, false), 1.0, "no motion: done at once");
    }

    fn card(t: Toast) -> Card {
        let mut c = Vec::new();
        notif_popups::add(&mut c, vec![t], 1);
        c.remove(0)
    }

    fn toast(id: u32, app_id: &str) -> Toast {
        Toast { id, app_id: app_id.into(), app: "App".into(), title: String::new(), body: String::new(), created: 0, rich: None }
    }

    #[test]
    fn a_rule_replaces_the_same_program_whatever_its_letter_case() {
        let mut rules = BTreeMap::new();
        rules.insert("Contoso.App!App".to_string(), NotifRule::Windows);
        rules.insert("Other!X".to_string(), NotifRule::Ignore);
        with_rule(&mut rules, "contoso.app!app", NotifRule::Bell);
        assert_eq!(rules.len(), 2);
        assert_eq!(settings::rule_for(&rules, "Contoso.App!App"), NotifRule::Bell);
        assert_eq!(settings::rule_for(&rules, "Other!X"), NotifRule::Ignore);
    }

    #[test]
    fn the_cards_of_one_program_are_found_whatever_the_letter_case() {
        let items = vec![card(toast(1, "A!A")), card(toast(2, "B!B")), card(toast(3, "a!a"))];
        assert_eq!(ids_of_app(&items, "A!A"), [1, 3]);
        assert!(ids_of_app(&items, "C!C").is_empty());
    }

    #[test]
    fn copy_gives_the_only_code_of_the_body_else_the_body_else_the_title() {
        assert_eq!(text_to_copy("Outlook", "Seu código é 482913"), "482913");
        assert_eq!(text_to_copy("Banco", "Código: 1234. Não compartilhe."), "1234", "a code of 4 digits, with punctuation around");
        assert_eq!(text_to_copy("Banco", "Use 12345678 para entrar"), "12345678", "8 digits is the most");
        assert_eq!(text_to_copy("Banco", "(482913)"), "482913");
        assert_eq!(text_to_copy("Banco", "código-482913!"), "482913");
        assert_eq!(text_to_copy("Banco", "Seu código é 482913 e o antigo era 123456"), "Seu código é 482913 e o antigo era 123456", "two codes: the whole body");
        assert_eq!(text_to_copy("Banco", "Pedido 123456789 aprovado"), "Pedido 123456789 aprovado", "9 digits is a bigger number, not a code");
        assert_eq!(text_to_copy("Banco", "Pedido 123456789, código 4829"), "4829", "a bigger number does not count as a second code");
        assert_eq!(text_to_copy("Banco", "Chego em 10 min, 3 pessoas"), "Chego em 10 min, 3 pessoas", "short numbers are not codes");
        assert_eq!(text_to_copy("Banco", "  Sem número  "), "Sem número", "trimmed");
        assert_eq!(text_to_copy("Reunião às 14h", ""), "Reunião às 14h", "no body: the title");
        assert_eq!(text_to_copy("Código 7788", "   "), "7788", "no body: the code of the title");
        assert_eq!(text_to_copy("Código 7788", "Pauta"), "Pauta", "the body wins over the title");
        assert_eq!(text_to_copy("", ""), "");
        // a year, a price, a postal code and a time are not codes: the whole text
        for whole in ["Reunião 05/12/2026", "Total R$ 1500", "Total R$1500,00", "CEP 01310-100", "Saldo 1.500,00", "Voo 2026-12-05 14:3000"] {
            assert_eq!(text_to_copy("Banco", whole), whole);
        }
        assert_eq!(text_to_copy("Banco", "Em 05/12/2026 seu código é 482913."), "482913", "the date is not a second code");
    }

    #[test]
    fn the_menu_grows_with_the_card_size() {
        assert_eq!(menu_height(&PopupLook::default()), MENU_H);
        assert_eq!(menu_height(&PopupLook::from_values(5, 120, 0, 3)), MENU_H * 1.2);
    }

    #[test]
    fn the_pointer_is_read_against_the_cards_and_the_gaps_keep_the_card() {
        let rects = [(1, Rect::from_xywh(0, 0, 100, 50)), (2, Rect::from_xywh(0, 60, 100, 50))];
        assert_eq!(pointer_on(&rects, Some((10, 10)), None), (Some(1), true));
        assert_eq!(pointer_on(&rects, Some((10, 70)), Some(1)), (Some(2), true), "back and forth between cards is always seen");
        assert_eq!(pointer_on(&rects, Some((10, 55)), Some(1)), (Some(1), true), "in the gap: still the card it came from, still paused");
        assert_eq!(pointer_on(&rects, Some((10, 55)), Some(9)), (None, true), "a card that has gone is not kept");
        assert_eq!(pointer_on(&rects, Some((200, 55)), Some(1)), (None, false));
        assert_eq!(pointer_on(&rects, None, Some(1)), (None, false));
        assert_eq!(pointer_on(&[], Some((0, 0)), None), (None, false));
    }

    #[test]
    fn the_window_is_as_tall_as_its_cards_and_the_room_to_move() {
        let d = PopupLook::default();
        assert_eq!(window_size(&[CARD_H], &d), (CARD_W, CARD_H));
        // (the newest card, the last slot: nearest the dock at the bottom, or on top in the top corner; both fill the window exactly)
        let hs = [CARD_H; 3];
        let (n, h) = (3, window_size(&hs, &d).1);
        assert_eq!(card_top(PopupPlace::Dock, n - 1, &hs) + CARD_H, h);
        assert_eq!(card_top(PopupPlace::Dock, 0, &hs), 0.0);
        assert_eq!(card_top(PopupPlace::TopRight, n - 1, &hs), 0.0);
        assert_eq!(card_top(PopupPlace::TopRight, 0, &hs) + CARD_H, h);
        // (a row coming in starts SHIFT away from the side it comes from: below at the dock, above in the top corner)
        assert_eq!(content_shift(PopupPlace::Dock, SHIFT), SHIFT);
        assert_eq!(content_shift(PopupPlace::TopRight, SHIFT), -SHIFT);
        assert_eq!(h, 3.0 * CARD_H + 2.0 * GAP);
        // (the cards do not touch: the next one starts a GAP below)
        assert_eq!(card_top(PopupPlace::Dock, 1, &hs) - card_top(PopupPlace::Dock, 0, &hs), CARD_H + GAP);
        assert_eq!(window_size(&[], &d), window_size(&[CARD_H], &d));
        // (a bigger card: the stack grows with it, the gap stays)
        let big = PopupLook::from_values(5, 120, 0, 3);
        assert_eq!(window_size(&[big.card_h(), big.card_h()], &big), (big.card_w(), 2.0 * big.card_h() + GAP));
        assert!(big.card_h() > CARD_H);
    }

    #[test]
    fn an_open_card_is_taller_by_its_rows_and_the_stack_follows() {
        let d = PopupLook::default();
        // closed, or holding one: its own height; open: a row for each earlier one, at most MAX_EARLIER
        assert_eq!(expanded_rows(3, false), 0);
        assert_eq!(expanded_rows(0, true), 0);
        assert_eq!(expanded_rows(3, true), 3);
        assert_eq!(expanded_rows(40, true), MAX_EARLIER);
        assert_eq!(card_height(&d, 0), CARD_H);
        assert_eq!(card_height(&d, 3), CARD_H + 3.0 * ROW_H);
        // an open card in the middle of three: the ones after it (below it at the dock) move by its rows, the ones before do not
        let open = card_height(&d, 3);
        let hs = [CARD_H, open, CARD_H];
        assert_eq!(card_top(PopupPlace::Dock, 1, &hs), CARD_H + GAP);
        assert_eq!(card_top(PopupPlace::Dock, 2, &hs), CARD_H + GAP + open + GAP);
        assert_eq!(window_size(&hs, &d).1, card_top(PopupPlace::Dock, 2, &hs) + CARD_H, "the last card ends at the window's bottom");
        // the top corner: the newest (last) card is on top, and the stack ends with the oldest
        assert_eq!(card_top(PopupPlace::TopRight, 2, &hs), 0.0);
        assert_eq!(card_top(PopupPlace::TopRight, 0, &hs) + hs[0], window_size(&hs, &d).1);
        // a bigger card: the rows grow with it
        let big = PopupLook::from_values(5, 120, 0, 3);
        assert_eq!(card_height(&big, 2), big.card_h() + 2.0 * ROW_H * 1.2);
    }

    fn path_of(src: &str) -> Option<String> {
        local_image_path(src).map(|p| p.to_string_lossy().into_owned())
    }

    #[test]
    fn only_a_local_drive_path_with_a_picture_extension_is_a_thumbnail() {
        // a file address, its spaces and accents decoded, and a plain path (either slash)
        assert_eq!(path_of("file:///C:/Users/Ana/My%20Pics/foto.png").as_deref(), Some("C:\\Users\\Ana\\My Pics\\foto.png"));
        assert_eq!(path_of("file:///C:/a/caf%C3%A9.JPG").as_deref(), Some("C:\\a\\caf\u{e9}.JPG"));
        assert_eq!(path_of("FILE:///d:/x/y.webp").as_deref(), Some("d:\\x\\y.webp"));
        assert_eq!(path_of("  C:\\Temp\\a b.gif ").as_deref(), Some("C:\\Temp\\a b.gif"));
        assert_eq!(path_of("C:/Temp/a.bmp").as_deref(), Some("C:\\Temp\\a.bmp"));
        for ext in ["png", "jpg", "jpeg", "gif", "bmp", "webp"] {
            assert!(local_image_path(&format!("C:\\t\\p.{ext}")).is_some(), "{ext}");
        }
        // the web, a package, nothing: no picture (and no error)
        assert_eq!(local_image_path("http://example.com/a.png"), None);
        assert_eq!(local_image_path("https://example.com/a.png"), None);
        assert_eq!(local_image_path("ms-appx:///Assets/a.png"), None);
        assert_eq!(local_image_path("ms-appdata:///local/a.png"), None);
        assert_eq!(local_image_path(""), None);
        assert_eq!(local_image_path("   "), None);
        assert_eq!(local_image_path("a.png"), None);
        // not a picture's extension
        assert_eq!(local_image_path("C:\\t\\a.txt"), None);
        assert_eq!(local_image_path("C:\\t\\a.png.exe"), None);
        assert_eq!(local_image_path("C:\\t\\png"), None);
        // a share is never reached: the network is not opened to draw a card
        assert_eq!(local_image_path("\\\\server\\share\\a.png"), None);
        assert_eq!(local_image_path("//server/share/a.png"), None);
        assert_eq!(local_image_path("file://server/share/a.png"), None);
        assert_eq!(local_image_path("file:////server/share/a.png"), None);
        assert_eq!(local_image_path("file:///%5C%5Cserver%5Cshare%5Ca.png"), None);
        // a stream name or a broken escape
        assert_eq!(local_image_path("C:\\t\\a.txt:b.png"), None);
        assert_eq!(local_image_path("file:///C:/a%2.png"), None);
        assert_eq!(local_image_path("file:///C:/a%FF.png"), None);
    }

    #[test]
    fn device_paths_and_an_escaped_colon_are_not_thumbnails() {
        // (the verbatim and device prefixes do not start with a drive letter)
        assert_eq!(local_image_path("\\\\?\\C:\\a.png"), None);
        assert_eq!(local_image_path("\\\\.\\C:\\a.png"), None);
        // (an escaped colon is a stream name, decoded before the check)
        assert_eq!(local_image_path("file:///C:/a%3Ab.png"), None);
        // `..` is not resolved here: the path stays on its drive (Windows keeps `C:\..\..` at the root), and the drive is checked later
        assert_eq!(local_image_path("C:\\..\\..\\x.png"), Some(PathBuf::from("C:\\..\\..\\x.png")));
        // a NUL is not refused here: it comes out in the path and the file call fails on it (no file is touched by this function)
        assert_eq!(local_image_path("file:///C:/a%00.png"), Some(PathBuf::from("C:\\a\0.png")));
    }

    #[test]
    fn a_picture_is_light_by_its_pixels_and_its_bytes() {
        assert!(thumb_size_ok(64, 64, 1_000));
        assert!(thumb_size_ok(THUMB_MAX_PX, THUMB_MAX_PX, THUMB_MAX_BYTES));
        assert!(!thumb_size_ok(THUMB_MAX_PX + 1, 10, 1_000));
        assert!(!thumb_size_ok(10, THUMB_MAX_PX + 1, 1_000));
        assert!(!thumb_size_ok(30_000, 30_000, 2_000), "a small file that decodes to a huge bitmap");
        assert!(!thumb_size_ok(64, 64, THUMB_MAX_BYTES + 1));
        assert!(!thumb_size_ok(0, 64, 1_000));
        assert!(!thumb_size_ok(64, 0, 1_000));
    }

    #[test]
    fn the_progress_bar_is_drawn_for_a_number_kept_between_zero_and_one() {
        assert_eq!(permille_fill(0), 0.0);
        assert_eq!(permille_fill(300), 0.3);
        assert_eq!(permille_fill(1000), 1.0);
        assert_eq!(permille_fill(5000), 1.0, "a value past the end stays at the end");
        let with = |permille: Option<u16>| {
            let mut t = toast(1, "a");
            t.rich = Some(Box::new(rf_win::toasts::store::Rich { progress: Some(rf_win::toasts::store::Progress { permille, ..Default::default() }), ..Default::default() }));
            t
        };
        assert_eq!(progress_fill(&with(Some(800))), Some(0.8));
        // indeterminate, or a value the app binds later: no bar
        assert_eq!(progress_fill(&with(None)), None);
        // no progress, or no database row: no bar
        assert_eq!(progress_fill(&toast(1, "a")), None);
        let mut t = toast(1, "a");
        t.rich = Some(Box::default());
        assert_eq!(progress_fill(&t), None);
    }

    #[test]
    fn a_progress_bar_makes_the_card_taller_by_its_own_height_and_a_picture_does_not() {
        let d = PopupLook::default();
        assert_eq!(card_height_with(&d, 0, false), CARD_H);
        assert_eq!(card_height_with(&d, 0, true), CARD_H + PROGRESS_H);
        assert_eq!(card_height_with(&d, 3, true), CARD_H + 3.0 * ROW_H + PROGRESS_H);
        let big = PopupLook::from_values(5, 120, 0, 3);
        assert_eq!(card_height_with(&big, 2, true), card_height(&big, 2) + PROGRESS_H * 1.2);
        // (the picture sits beside the two lines of the body, which are as tall as it)
        assert_eq!(THUMB, 2.0 * 16.0);
        let hs = [card_height_with(&d, 0, true), CARD_H];
        assert_eq!(card_top(PopupPlace::Dock, 1, &hs), hs[0] + GAP);
    }

    #[test]
    fn an_earlier_line_is_the_body_and_the_title_leads_only_when_it_differs() {
        let mut t = toast(1, "a");
        t.title = "Ana".into();
        t.body = " Chego em 10 min ".into();
        assert_eq!(earlier_line(&t, "Ana"), "Chego em 10 min");
        assert_eq!(earlier_line(&t, "Grupo"), "Ana: Chego em 10 min");
        t.body = String::new();
        assert_eq!(earlier_line(&t, "Ana"), "Ana");
        assert_eq!(earlier_line(&t, "Grupo"), "Ana");
    }

    #[test]
    fn the_corners_keep_off_the_dock_and_the_edges() {
        let work = Rect::from_xywh(0, 0, 1920, 1040);
        let size = window_size(&[CARD_H], &PopupLook::default());
        let gap = rf_win::dock::layout::px(preview::icon_gap(1.0), 1.0);
        // a bottom dock: the bottom corner sits above its glass, the top one at the top edge, both EDGE from the right
        let glass = Rect::from_xywh(700, 980, 520, 56);
        let b = corner_rect(false, size, 1.0, work, glass, false, 1.0);
        assert_eq!((b.right, b.bottom), (1920 - 12, 980 - gap));
        assert_eq!(b.width(), CARD_W as i32);
        let t = corner_rect(true, size, 1.0, work, glass, false, 1.0);
        assert_eq!((t.right, t.top), (1920 - 12, 12));
        assert_eq!(t.height(), b.height());
        // a dock that reserves its room (its glass under the work area): the work area's own edge is the limit
        let under = Rect::from_xywh(700, 1046, 520, 30);
        assert_eq!(corner_rect(false, size, 1.0, work, under, false, 1.0).bottom, 1040 - 12);
        // a right (vertical) dock: the corners keep to its left
        let side = Rect::from_xywh(1850, 300, 60, 440);
        let r = corner_rect(false, size, 1.0, work, side, true, 1.0);
        assert_eq!((r.right, r.bottom), (1850 - gap, 1040 - 12));
        // at 150 %: device px
        assert_eq!(corner_rect(true, size, 1.5, work, glass, false, 1.0).width(), (CARD_W * 1.5).round() as i32);
        // an unknown number is the default place
        assert_eq!(PopupPlace::from_setting(9), PopupPlace::Dock);
    }
}
