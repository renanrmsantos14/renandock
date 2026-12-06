//! The Start panel's shape and the arithmetic of its home. Pure: numbers and decisions in, numbers and decisions out (the view in
//! `rf-app/src/dock/start.rs` puts them on the screen).
//!
//! * THE HOME. The panel has one page: a big search field on top, the SECTIONS under it stacked in the order of the screen (the strip of
//!   the most used apps, the quick folders, the recent files: [`Zone`]) and a slim bottom row with the account on the left and, on the
//!   right, the gear and four power buttons ([`FOOTER_ITEMS`]). There is no list of all apps and no pinned grid any more: every app is
//!   reached through the search. A typed query is shown over the sections as the result list.
//! * THE KEYBOARD. The arrows walk the sections in the order they are on the screen and reach the bottom row ([`step_home`]); the order
//!   follows where the search field is ([`order`]: with the field in the island's row under the content the account's row is a header
//!   at the TOP, so it comes first). Tab visits the fixed stops ([`next_tab_stop`]). Escape empties the search, and only then closes
//!   ([`escape`]).
//! * THE PANEL'S SIZE. 642 x 720 logical px at most; [`panel_height`] never lets it be taller than the room above the island.

use super::startlist::Move;

// ---------------------------------------------------------------- measures (logical px)

/// The panel's width.
pub const PANEL_W: f32 = 642.0;
/// The panel's height when the screen has the room for it.
pub const PANEL_MAX_H: f32 = 720.0;
/// Space left and right of everything.
pub const SIDE_PAD: f32 = 28.0;
/// Space above the search field.
pub const TOP_PAD: f32 = 24.0;
/// The search field: a big pill.
pub const SEARCH_H: f32 = 44.0;
/// Its corner radius (a pill).
pub const SEARCH_RADIUS: f32 = 22.0;
/// Between the search field and the first heading, and between two sections.
pub const SECTION_GAP: f32 = 24.0;
/// A section's heading row ("Önerilenler").
pub const HEAD_H: f32 = 28.0;
/// A recent entry.
pub const REC_ROW_H: f32 = 52.0;
/// A tile of the strip of the most used apps: the picture, the name under it and the room around them.
pub const USED_TILE_H: f32 = 76.0;
/// The picture of a tile of the strip.
pub const USED_ICON: f32 = 36.0;
/// The one line that stands in the strip while no app was used yet.
pub const USED_EMPTY_H: f32 = 32.0;
/// The row of the quick folders: a chip is 34 px high, with a little room under it.
pub const FOLDER_ROW_H: f32 = 36.0;
/// Room left under the last section, above the line over the bottom row.
pub const BODY_BOTTOM: f32 = 12.0;
/// The bottom row (the account, the gear, the power buttons), without the line above it.
pub const FOOTER_H: f32 = 48.0;
/// The room the island's row takes while the island's glass has grown into the panel (`grow.rs`): the line over it and the row of the
/// old 64 px footer. The geometry of the grown glass keeps this length: the content between the header and the island's row is flexible.
pub const GROWN_ROW_H: f32 = 64.0;
/// The one-line notice ("Başlatılamadı…") between the page and the line above the bottom row, while there is one.
pub const NOTICE_H: f32 = 28.0;
/// The line between the content and the bottom row.
pub const DIVIDER_H: f32 = 1.0;
/// A button of the bottom row (the gear, the power buttons) and its picture.
pub const FOOT_BUTTON: f32 = 32.0;
pub const FOOT_ICON: f32 = 16.0;

/// The recent entries are two columns of entries, filled across.
pub const REC_COLS: usize = 2;
/// At most this many recent entries.
pub const REC_MAX: usize = 6;
/// The strip of the most used apps is one row of this many slots.
pub const USED_COLS: usize = 8;
/// The quick folders are one row of this many slots.
pub const FOLDER_COLS: usize = 4;
/// The bottom row's keyboard stops: the gear, then the four power buttons (`power::DIRECT`).
pub const FOOTER_ITEMS: usize = 5;
/// The power buttons of the bottom row (the gear is the stop before them).
pub const POWER_BUTTONS: usize = FOOTER_ITEMS - 1;

// ---------------------------------------------------------------- the size

/// The room above the island, logical px: from the work area's top edge down to the panel's gap above the island's glass.
pub fn room_above(glass_top: i32, work_top: i32, scale: f32, gap: f32) -> f32 {
    let scale = if scale > 0.0 { scale } else { 1.0 };
    ((glass_top - work_top) as f32 / scale - gap).max(0.0)
}

/// The panel's height for `room` logical px above the island: 720 where there is room, else all the room (never more: a panel that is
/// taller than the room above the island would cover it, or leave the screen). At least 1.
pub fn panel_height(room: f32) -> f32 {
    if room.is_nan() { PANEL_MAX_H } else { room.clamp(1.0, PANEL_MAX_H) }
}

/// The height of the strip of the most used apps with `n` apps in it: the heading and the tiles, or the one line of text.
pub fn used_height(n: usize) -> f32 {
    HEAD_H + if n > 0 { USED_TILE_H } else { USED_EMPTY_H }
}

/// The height the home needs: the search field, each section with its gap above it (the strip of the most used apps is always there,
/// `used` is how many apps it has; the quick folders when `folders`; the recent files in `rec_rows` rows, none when 0), the room under
/// them, the notice when there is one, the line and the bottom row.
pub fn home_height(used: usize, folders: bool, rec_rows: usize, notice: bool) -> f32 {
    let mut h = TOP_PAD + SEARCH_H + SECTION_GAP + used_height(used);
    if folders {
        h += SECTION_GAP + HEAD_H + FOLDER_ROW_H;
    }
    if rec_rows > 0 {
        h += SECTION_GAP + HEAD_H + rec_rows as f32 * REC_ROW_H;
    }
    h + BODY_BOTTOM + if notice { NOTICE_H } else { 0.0 } + DIVIDER_H + FOOTER_H
}

/// The panel's height for a content `wanted` px tall and `room` px above the island: the content's height, never more than
/// [`panel_height`] allows (720, or the room), and at least 1.
pub fn height_for(wanted: f32, room: f32) -> f32 {
    let most = panel_height(room);
    if wanted.is_nan() { most } else { wanted.clamp(1.0, most) }
}

// ---------------------------------------------------------------- Escape

/// What Escape does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Escape {
    /// There is a query: it is emptied (the sections show again).
    ClearQuery,
    /// Nothing typed: the panel closes.
    Close,
}

pub fn escape(query_empty: bool) -> Escape {
    if query_empty { Escape::Close } else { Escape::ClearQuery }
}

// ---------------------------------------------------------------- Tab

/// A keyboard stop of the panel, in the order Tab visits them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TabStop {
    Field,
    Gear,
    /// One of the four power buttons, 0 to [`POWER_BUTTONS`] - 1, in the order of `power::DIRECT`.
    Power(usize),
}

/// The stops in the order they are on the screen, for a field at the top of the panel: the field, the gear, the power buttons.
pub const TAB_ORDER: [TabStop; 1 + FOOTER_ITEMS] = [TabStop::Field, TabStop::Gear, TabStop::Power(0), TabStop::Power(1), TabStop::Power(2), TabStop::Power(3)];

/// The stop Tab (or Shift+Tab with `back`) goes to from `at`, with the search field at the top. A `at` that is not a stop counts as the
/// field.
pub fn next_tab_stop(at: TabStop, back: bool) -> TabStop {
    cycle(&TAB_ORDER, at, back)
}

/// The stop after (or before) `at` in `stops`, wrapping; an `at` that is not in the list counts as the first.
pub fn cycle(stops: &[TabStop], at: TabStop, back: bool) -> TabStop {
    let i = stops.iter().position(|s| *s == at).unwrap_or(0);
    stops[if back { (i + stops.len() - 1) % stops.len() } else { (i + 1) % stops.len() }]
}

// ---------------------------------------------------------------- the keyboard on the home

/// A part of the home the keyboard cursor can stand in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Zone {
    /// The strip of the most used apps (one row).
    Used,
    /// The quick folders (one row).
    Folders,
    /// The recent files (two columns).
    Recents,
    /// The bottom row's buttons: the gear, then the power buttons (one row; the account is not a stop).
    Footer,
}

/// Where the keyboard cursor is on the home: a zone and the index in it (row by row, left to right).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Spot {
    pub zone: Zone,
    pub index: usize,
}

impl Spot {
    pub fn used(index: usize) -> Spot {
        Spot { zone: Zone::Used, index }
    }
    pub fn folder(index: usize) -> Spot {
        Spot { zone: Zone::Folders, index }
    }
    pub fn rec(index: usize) -> Spot {
        Spot { zone: Zone::Recents, index }
    }
    pub fn foot(index: usize) -> Spot {
        Spot { zone: Zone::Footer, index }
    }
}

/// How many things each section has on the screen now (the footer always has [`FOOTER_ITEMS`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Counts {
    pub used: usize,
    pub folders: usize,
    pub recs: usize,
}

impl Counts {
    pub fn len(self, zone: Zone) -> usize {
        match zone {
            Zone::Used => self.used,
            Zone::Folders => self.folders,
            Zone::Recents => self.recs,
            Zone::Footer => FOOTER_ITEMS,
        }
    }
}

/// The slots in a row of a zone.
pub fn cols(zone: Zone) -> usize {
    match zone {
        Zone::Used => USED_COLS,
        Zone::Folders => FOLDER_COLS,
        Zone::Recents => REC_COLS,
        Zone::Footer => FOOTER_ITEMS,
    }
}

/// The zones top to bottom as they are on the screen. With the search field at the top the bottom row is last; with the field in the
/// island's row under the content (the grown panel) the account's row is a header at the top and comes first.
pub fn order(field_on_top: bool) -> [Zone; 4] {
    if field_on_top { [Zone::Used, Zone::Folders, Zone::Recents, Zone::Footer] } else { [Zone::Footer, Zone::Used, Zone::Folders, Zone::Recents] }
}

/// The first thing on the screen: the first item of the first zone that has any.
pub fn first_spot(order: &[Zone; 4], counts: Counts) -> Option<Spot> {
    order.iter().find(|&&z| counts.len(z) > 0).map(|&zone| Spot { zone, index: 0 })
}

/// The thing nearest to a field below the content: the first item of the last row of the last zone that has any.
pub fn last_row_spot(order: &[Zone; 4], counts: Counts) -> Option<Spot> {
    order.iter().rev().find(|&&z| counts.len(z) > 0).map(|&zone| Spot { zone, index: counts.len(zone).saturating_sub(1) / cols(zone) * cols(zone) })
}

/// The item of a zone with `n` items, entered from a row above (`from_above`) or below, from column `col` of a row of `from_cols`
/// slots: the slot under (or over) the same place across the row, held to the items there are.
/// The bottom row is always entered on the gear: an arrow followed by Enter must never lock or suspend the session.
fn land(col: usize, from_cols: usize, n: usize, to_cols: usize, from_above: bool) -> usize {
    if to_cols == FOOTER_ITEMS && n == FOOTER_ITEMS {
        return 0;
    }
    let to_col = ((col * 2 + 1) * to_cols / (from_cols * 2)).min(to_cols - 1);
    let row = if from_above { 0 } else { (n - 1) / to_cols };
    (row * to_cols + to_col).min(n - 1)
}

/// The cursor after an arrow or page key, the zones being in `order`. No cursor yet: Down, Right and Page Down land on the first thing
/// there is. Down from a zone's last row goes on to the next zone that has anything, to the slot under the same place; Up goes back to
/// the last row of the one before; Left and Right move along the row; Page Down jumps to the last zone, Page Up to the first. The ends
/// hold (no wrapping): an arrow with nowhere to go leaves the cursor where it is.
pub fn step_home(order: &[Zone; 4], counts: Counts, cur: Option<Spot>, mv: Move) -> Option<Spot> {
    let Some(cur) = cur else {
        return match mv {
            Move::Down | Move::Right | Move::PageDown => first_spot(order, counts),
            _ => None,
        };
    };
    let n = counts.len(cur.zone);
    if n == 0 {
        // (the zone the cursor was in is gone: the first thing there is)
        return first_spot(order, counts);
    }
    let (i, c) = (cur.index.min(n - 1), cols(cur.zone));
    let (row, col) = (i / c, i % c);
    let at = order.iter().position(|z| *z == cur.zone).unwrap_or(0);
    let stay = Spot { zone: cur.zone, index: i };
    let zone_at = |from: usize| -> Option<Zone> { order[from..].iter().copied().find(|&z| counts.len(z) > 0) };
    Some(match mv {
        Move::Left => Spot { index: if col > 0 { i - 1 } else { i }, ..stay },
        Move::Right => Spot { index: if col + 1 < c && i + 1 < n { i + 1 } else { i }, ..stay },
        Move::Down => {
            if (row + 1) * c < n {
                // (a partial last row: its last item)
                Spot { index: (i + c).min(n - 1), ..stay }
            } else if let Some(z) = zone_at(at + 1) {
                Spot { zone: z, index: land(col, c, counts.len(z), cols(z), true) }
            } else {
                stay
            }
        }
        Move::Up => {
            if row > 0 {
                Spot { index: i - c, ..stay }
            } else if let Some(z) = order[..at].iter().rev().copied().find(|&z| counts.len(z) > 0) {
                Spot { zone: z, index: land(col, c, counts.len(z), cols(z), false) }
            } else {
                stay
            }
        }
        Move::PageDown => order.iter().rev().copied().find(|&z| counts.len(z) > 0).map_or(stay, |zone| Spot { zone, index: 0 }),
        Move::PageUp => first_spot(order, counts).unwrap_or(stay),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const TOP: [Zone; 4] = [Zone::Used, Zone::Folders, Zone::Recents, Zone::Footer];
    const BELOW: [Zone; 4] = [Zone::Footer, Zone::Used, Zone::Folders, Zone::Recents];
    /// Eight used apps, four folders, six recent files.
    const FULL: Counts = Counts { used: 8, folders: 4, recs: 6 };

    fn walk(order: &[Zone; 4], counts: Counts, from: Option<Spot>, moves: &[Move]) -> Vec<Option<Spot>> {
        let mut at = from;
        moves
            .iter()
            .map(|&m| {
                at = step_home(order, counts, at, m);
                at
            })
            .collect()
    }

    #[test]
    fn escape_empties_the_search_first_and_then_closes() {
        assert_eq!(escape(false), Escape::ClearQuery);
        assert_eq!(escape(true), Escape::Close);
    }

    #[test]
    fn the_panel_is_never_taller_than_the_room_above_the_island() {
        assert_eq!(panel_height(900.0), PANEL_MAX_H);
        assert_eq!(panel_height(720.0), 720.0);
        assert_eq!(panel_height(540.0), 540.0);
        assert_eq!(panel_height(0.0), 1.0);
        assert_eq!(panel_height(-30.0), 1.0);
        assert_eq!(panel_height(f32::NAN), PANEL_MAX_H);
        // 1920 x 1080 at 100 %: the island's glass is 974 px down and the work area starts at 0: 974 - 8 = 966 px of room
        assert_eq!(room_above(974, 0, 1.0, 8.0), 966.0);
        // at 150 % the same screen is 2880 x 1620 and the numbers are device px: the room is in logical px again
        assert_eq!(room_above(1461, 0, 1.5, 8.0), 966.0);
        // a work area that starts lower (a bar on top) and a glass near it
        assert_eq!(room_above(100, 60, 1.0, 8.0), 32.0);
        assert_eq!(room_above(50, 60, 1.0, 8.0), 0.0, "no room is no negative room");
        assert_eq!(room_above(500, 0, 0.0, 8.0), 492.0, "a scale that was not read is 100 %");
    }

    #[test]
    fn the_height_follows_the_content_and_stops_at_the_room() {
        // a strip with apps, no folders, three rows of recent files: 24 + 44 + 24 + 28 + 76, 24 + 28 + 156, 12, 1 + 48
        assert_eq!(home_height(8, false, 3, false), 24.0 + 44.0 + 24.0 + 28.0 + 76.0 + 24.0 + 28.0 + 156.0 + 12.0 + 1.0 + 48.0);
        // no recent files and no apps yet: the one line instead of the tiles, and the panel is much shorter
        let bare = home_height(0, false, 0, false);
        assert_eq!(bare, 24.0 + 44.0 + 24.0 + 28.0 + 32.0 + 12.0 + 1.0 + 48.0);
        assert!(bare < home_height(8, false, 3, false));
        // each part adds its own room
        assert_eq!(home_height(8, true, 3, false) - home_height(8, false, 3, false), SECTION_GAP + HEAD_H + FOLDER_ROW_H);
        assert_eq!(home_height(8, false, 3, true) - home_height(8, false, 3, false), NOTICE_H);
        // the fullest home still fits the panel at full height
        assert!(home_height(8, true, REC_MAX / REC_COLS, true) <= PANEL_MAX_H);
        // the height is the content's, held to the room and to 720
        assert_eq!(height_for(400.0, 900.0), 400.0);
        assert_eq!(height_for(400.0, 300.0), 300.0, "the room above the island is the limit");
        assert_eq!(height_for(900.0, 2000.0), PANEL_MAX_H);
        assert_eq!(height_for(PANEL_MAX_H, 540.0), 540.0);
        assert_eq!(height_for(f32::NAN, 900.0), PANEL_MAX_H);
        assert_eq!(height_for(400.0, f32::NAN), 400.0, "a room that was not read is not a limit");
        assert_eq!(height_for(0.0, 900.0), 1.0);
    }

    #[test]
    fn the_shape_of_the_new_home() {
        // a big field and a slim bottom row; the old 64 px row stays the length of the grown glass's geometry
        assert_eq!((SEARCH_H, FOOTER_H, GROWN_ROW_H), (44.0, 48.0, 64.0));
        // the bottom row has the gear and the four power buttons of `power::DIRECT`
        assert_eq!(FOOTER_ITEMS, 1 + super::super::power::DIRECT.len());
        assert_eq!(POWER_BUTTONS, super::super::power::DIRECT.len());
        // the content (a heading, a gap, three rows of recent entries) leaves the panel room at full height
        let content = TOP_PAD + SEARCH_H + SECTION_GAP + HEAD_H + (REC_MAX / REC_COLS) as f32 * REC_ROW_H + DIVIDER_H + FOOTER_H;
        assert!(content < PANEL_MAX_H, "{content}");
    }

    #[test]
    fn the_zones_are_in_the_order_of_the_screen_and_the_bottom_row_follows_the_field() {
        assert_eq!(order(true), TOP);
        // with the field in the island's row the account's row is the header at the top
        assert_eq!(order(false), BELOW);
        for field_on_top in [true, false] {
            let o = order(field_on_top);
            for z in [Zone::Used, Zone::Folders, Zone::Recents, Zone::Footer] {
                assert_eq!(o.iter().filter(|x| **x == z).count(), 1, "{z:?} once");
            }
        }
    }

    #[test]
    fn the_arrows_walk_from_the_first_section_through_the_others_to_the_bottom_row() {
        // Down from the strip's first app: the folders, then the recents, then the bottom row, each under the same place
        let seen = walk(&TOP, FULL, Some(Spot::used(0)), &[Move::Down, Move::Down, Move::Down, Move::Down, Move::Down, Move::Down]);
        assert_eq!(seen, [Some(Spot::folder(0)), Some(Spot::rec(0)), Some(Spot::rec(2)), Some(Spot::rec(4)), Some(Spot::foot(0)), Some(Spot::foot(0))], "the bottom row is the end: it holds");
        // and Up retraces it, ending on the strip (column 1 of 4 is column 3 of 8)
        let back = walk(&TOP, FULL, Some(Spot::foot(0)), &[Move::Up, Move::Up, Move::Up, Move::Up, Move::Up, Move::Up]);
        assert_eq!(back, [Some(Spot::rec(4)), Some(Spot::rec(2)), Some(Spot::rec(0)), Some(Spot::folder(1)), Some(Spot::used(3)), Some(Spot::used(3))]);
    }

    #[test]
    fn a_move_lands_under_the_same_place_across_rows_of_different_widths() {
        // the strip's seventh app (of eight slots) is at the right edge: under it the folders' last, the recents' right column
        assert_eq!(step_home(&TOP, FULL, Some(Spot::used(7)), Move::Down), Some(Spot::folder(3)));
        assert_eq!(step_home(&TOP, FULL, Some(Spot::folder(3)), Move::Down), Some(Spot::rec(1)));
        assert_eq!(step_home(&TOP, FULL, Some(Spot::used(1)), Move::Down), Some(Spot::folder(0)));
        // the bottom row is always entered on the gear, never on a power button (Down and Enter must not lock the session)
        assert_eq!(step_home(&TOP, FULL, Some(Spot::rec(4)), Move::Down), Some(Spot::foot(0)));
        assert_eq!(step_home(&TOP, FULL, Some(Spot::rec(5)), Move::Down), Some(Spot::foot(0)));
        assert_eq!(step_home(&TOP, FULL, Some(Spot::used(7)), Move::PageDown), Some(Spot::foot(0)));
        assert_eq!(step_home(&BELOW, FULL, Some(Spot::used(7)), Move::Up), Some(Spot::foot(0)));
        // Up from the bottom row's right end enters the last row of the recents on the right
        assert_eq!(step_home(&TOP, FULL, Some(Spot::foot(4)), Move::Up), Some(Spot::rec(5)));
        // a row with fewer items than slots: held to the items there are
        let few = Counts { used: 8, folders: 4, recs: 1 };
        assert_eq!(step_home(&TOP, few, Some(Spot::folder(3)), Move::Down), Some(Spot::rec(0)));
    }

    #[test]
    fn a_section_with_nothing_in_it_is_skipped() {
        let no_files = Counts { used: 8, folders: 4, recs: 0 };
        assert_eq!(step_home(&TOP, no_files, Some(Spot::folder(3)), Move::Down), Some(Spot::foot(0)));
        assert_eq!(step_home(&TOP, no_files, Some(Spot::foot(0)), Move::Up), Some(Spot::folder(0)));
        // nothing but the bottom row: it is all there is
        let bare = Counts::default();
        assert_eq!(first_spot(&TOP, bare), Some(Spot::foot(0)));
        assert_eq!(step_home(&TOP, bare, Some(Spot::foot(2)), Move::Up), Some(Spot::foot(2)));
        assert_eq!(step_home(&TOP, bare, Some(Spot::foot(2)), Move::Down), Some(Spot::foot(2)));
        // a cursor in a section that has since emptied goes to the first thing there is
        assert_eq!(step_home(&TOP, bare, Some(Spot::rec(3)), Move::Left), Some(Spot::foot(0)));
    }

    #[test]
    fn inside_a_row_left_and_right_move_one_and_stop_at_the_ends() {
        assert_eq!(step_home(&TOP, FULL, Some(Spot::used(3)), Move::Right), Some(Spot::used(4)));
        assert_eq!(step_home(&TOP, FULL, Some(Spot::used(7)), Move::Right), Some(Spot::used(7)));
        assert_eq!(step_home(&TOP, FULL, Some(Spot::used(0)), Move::Left), Some(Spot::used(0)));
        // the recents are two columns: Left and Right swap the columns of a row, and a lone entry has no right neighbour
        assert_eq!(step_home(&TOP, FULL, Some(Spot::rec(2)), Move::Right), Some(Spot::rec(3)));
        assert_eq!(step_home(&TOP, FULL, Some(Spot::rec(3)), Move::Left), Some(Spot::rec(2)));
        assert_eq!(step_home(&TOP, FULL, Some(Spot::rec(3)), Move::Right), Some(Spot::rec(3)));
        let five = Counts { recs: 5, ..FULL };
        assert_eq!(step_home(&TOP, five, Some(Spot::rec(4)), Move::Right), Some(Spot::rec(4)));
        // Down in the recents moves a row, and onto a partial last row's last entry
        assert_eq!(step_home(&TOP, five, Some(Spot::rec(3)), Move::Down), Some(Spot::rec(4)));
        // the bottom row's buttons run along it
        assert_eq!(walk(&TOP, FULL, Some(Spot::foot(0)), &[Move::Right; 5]), [Some(Spot::foot(1)), Some(Spot::foot(2)), Some(Spot::foot(3)), Some(Spot::foot(4)), Some(Spot::foot(4))]);
    }

    #[test]
    fn no_cursor_yet_down_right_and_page_down_land_on_the_first_thing_and_the_rest_do_nothing() {
        for m in [Move::Down, Move::Right, Move::PageDown] {
            assert_eq!(step_home(&TOP, FULL, None, m), Some(Spot::used(0)), "{m:?}");
            assert_eq!(step_home(&BELOW, FULL, None, m), Some(Spot::foot(0)), "{m:?}: the header is first with the field below");
        }
        for m in [Move::Left, Move::Up, Move::PageUp] {
            assert_eq!(step_home(&TOP, FULL, None, m), None, "{m:?}");
        }
        // the first thing is the first that has any
        assert_eq!(step_home(&TOP, Counts { used: 0, folders: 0, recs: 6 }, None, Move::Down), Some(Spot::rec(0)));
    }

    #[test]
    fn page_keys_jump_to_the_ends_of_the_screen() {
        assert_eq!(step_home(&TOP, FULL, Some(Spot::folder(2)), Move::PageDown), Some(Spot::foot(0)));
        assert_eq!(step_home(&TOP, FULL, Some(Spot::rec(4)), Move::PageUp), Some(Spot::used(0)));
        assert_eq!(step_home(&BELOW, FULL, Some(Spot::foot(2)), Move::PageDown), Some(Spot::rec(0)));
        assert_eq!(step_home(&BELOW, FULL, Some(Spot::rec(5)), Move::PageUp), Some(Spot::foot(0)));
    }

    #[test]
    fn with_the_field_below_the_order_runs_header_first() {
        // the header (the account's row), the strip, the folders, the recents; the field is under all of them
        let seen = walk(&BELOW, FULL, Some(Spot::foot(0)), &[Move::Down, Move::Down, Move::Down, Move::Down]);
        assert_eq!(seen, [Some(Spot::used(0)), Some(Spot::folder(0)), Some(Spot::rec(0)), Some(Spot::rec(2))]);
        assert_eq!(step_home(&BELOW, FULL, Some(Spot::used(0)), Move::Up), Some(Spot::foot(0)));
    }

    #[test]
    fn the_thing_nearest_to_a_field_below_is_the_first_of_the_last_row() {
        assert_eq!(last_row_spot(&BELOW, FULL), Some(Spot::rec(4)));
        assert_eq!(last_row_spot(&BELOW, Counts { recs: 5, ..FULL }), Some(Spot::rec(4)), "five entries: the last row has one");
        assert_eq!(last_row_spot(&BELOW, Counts { recs: 1, ..FULL }), Some(Spot::rec(0)));
        // no recents: the folders' row, then the strip's
        assert_eq!(last_row_spot(&BELOW, Counts { used: 8, folders: 4, recs: 0 }), Some(Spot::folder(0)));
        assert_eq!(last_row_spot(&BELOW, Counts { used: 3, folders: 0, recs: 0 }), Some(Spot::used(0)));
        // nothing but the header
        assert_eq!(last_row_spot(&BELOW, Counts::default()), Some(Spot::foot(0)));
    }

    #[test]
    fn tab_goes_field_gear_then_the_four_power_buttons_and_round() {
        let mut at = TabStop::Field;
        let mut seen = Vec::new();
        for _ in 0..6 {
            at = next_tab_stop(at, false);
            seen.push(at);
        }
        assert_eq!(seen, [TabStop::Gear, TabStop::Power(0), TabStop::Power(1), TabStop::Power(2), TabStop::Power(3), TabStop::Field]);
        assert_eq!(next_tab_stop(TabStop::Field, true), TabStop::Power(3));
        assert_eq!(next_tab_stop(TabStop::Gear, true), TabStop::Field);
        // every power button is a stop of its own
        assert_eq!(TAB_ORDER.len(), 2 + POWER_BUTTONS);
    }
}
