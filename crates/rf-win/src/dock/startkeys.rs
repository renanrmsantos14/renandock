//! Where the keys go in the Start panel, for each place its search field can be. Pure: the view (`rf-app`'s `dock/start.rs`) asks and
//! obeys.
//!
//! WHY THIS EXISTS. With the field at the TOP (the panel's own place) "Down from the field" enters the home at its first thing and "Up" on
//! the first row goes back to the field. With the field at the BOTTOM (the panel has grown out of the left island: the field stands in the
//! island's row, under the content, and the account's row is a header at the top) the content is ABOVE the field, so the key that points
//! at the content is Up, and the way back to the field is Down from the content's bottom edge. Left and Right belong to the text field
//! unless the cursor is on the home; Enter starts what the cursor or the selection is on.
//!
//! * THE HOME ([`home_step`]). The arrows walk the sections in the order they are on the screen and reach the bottom row
//!   (`startpage::step_home`; the order follows the field, `startpage::order`). From the field (no cursor): Down, Right and Page Down
//!   land on the first thing there is; with the field below, Up and Page Up land on the thing NEAREST to it (the first tile of the last
//!   row that is drawn). Past the end that is next to the field, the cursor leaves the home: the keyboard is back in the field.
//! * RESULTS. The selection is always on a row (the best match is the first row and is what Enter starts); Up and Down move it and wrap,
//!   so there is no step "to the field" to route: the arrows never leave the list, Left, Right, Home and End stay the field's.
//!   [`results_step`] is `startlist::step_results` under the name the rule has.
//! * TAB ([`tab_stop`]). Tab visits the stops in the order they are on the screen: with the field on top the field, then the gear and the
//!   four power buttons; with the field at the bottom the header's gear and power buttons come first, then the field.

use super::startlist::{self, Move};
use super::startpage::{self, Counts, Spot, TabStop};

/// Where the panel's search field is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FieldAt {
    /// At the top of the panel (the panel's own place; the panel is not grown out of its island).
    Top,
    /// In the island's row at the bottom of the grown glass.
    Bottom,
}

/// Where the search field is, from whether it stands in the island's row (`grow_host::field_in_row`).
pub fn field_at(in_row: bool) -> FieldAt {
    if in_row { FieldAt::Bottom } else { FieldAt::Top }
}

/// The zones top to bottom for a field at `field` (`startpage::order`).
pub fn zones(field: FieldAt) -> [startpage::Zone; 4] {
    startpage::order(field == FieldAt::Top)
}

/// The home's cursor after an arrow or page key, for a field at `field`. The other arguments are `startpage::step_home`'s. `None` is
/// "the keyboard is in the field".
pub fn home_step(field: FieldAt, counts: Counts, cur: Option<Spot>, mv: Move) -> Option<Spot> {
    let order = zones(field);
    let next = startpage::step_home(&order, counts, cur, mv);
    match (field, cur, mv) {
        // from the field, towards the content that lies above it
        (FieldAt::Bottom, None, Move::Up | Move::PageUp) => startpage::last_row_spot(&order, counts),
        // down on the bottom row: nothing below it but the field
        (FieldAt::Bottom, Some(c), Move::Down) if next == Some(c) => None,
        // up on the top row: nothing above it but the field
        (FieldAt::Top, Some(c), Move::Up) if next == Some(c) => None,
        _ => next,
    }
}

/// The result list's selection after an up or down arrow: wraps at both ends, whatever the field's place.
pub fn results_step(selected: usize, up: bool, n: usize) -> usize {
    startlist::step_results(selected, up, n)
}

/// The stops in the order they are on the screen for a field at `field`.
pub fn tab_order(field: FieldAt) -> [TabStop; 6] {
    let [field_stop, gear, p0, p1, p2, p3] = startpage::TAB_ORDER;
    match field {
        FieldAt::Top => [field_stop, gear, p0, p1, p2, p3],
        // the header's gear and power buttons, then the field under the content
        FieldAt::Bottom => [gear, p0, p1, p2, p3, field_stop],
    }
}

/// The stop Tab (or Shift+Tab with `back`) goes to from `at`, for a field at `field`.
pub fn tab_stop(field: FieldAt, at: TabStop, back: bool) -> TabStop {
    startpage::cycle(&tab_order(field), at, back)
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::startpage::Zone;

    const FULL: Counts = Counts { used: 8, folders: 4, recs: 6 };

    #[test]
    fn with_the_field_on_top_the_homes_own_rule_applies_except_up_from_the_first_row() {
        let spots = [None, Some(Spot::used(0)), Some(Spot::used(7)), Some(Spot::folder(2)), Some(Spot::rec(0)), Some(Spot::rec(5)), Some(Spot::foot(4))];
        let order = zones(FieldAt::Top);
        assert_eq!(order, [Zone::Used, Zone::Folders, Zone::Recents, Zone::Footer]);
        for cur in spots {
            for mv in [Move::Left, Move::Right, Move::Down, Move::PageUp, Move::PageDown] {
                assert_eq!(home_step(FieldAt::Top, FULL, cur, mv), startpage::step_home(&order, FULL, cur, mv), "{cur:?} {mv:?}");
            }
        }
        // Up on the top row goes back to the field
        assert_eq!(home_step(FieldAt::Top, FULL, Some(Spot::used(3)), Move::Up), None);
        // Up from the second row stays on the home
        assert_eq!(home_step(FieldAt::Top, FULL, Some(Spot::folder(1)), Move::Up), Some(Spot::used(3)), "the slot over the same place: column 1 of 4 is column 3 of 8");
        // Up from the field has nowhere to go
        assert_eq!(home_step(FieldAt::Top, FULL, None, Move::Up), None);
    }

    #[test]
    fn up_from_a_field_below_lands_on_the_thing_nearest_to_it() {
        // recent entries: the first tile of their last row (six entries, two columns: row 2 starts at 4)
        assert_eq!(home_step(FieldAt::Bottom, FULL, None, Move::Up), Some(Spot::rec(4)));
        assert_eq!(home_step(FieldAt::Bottom, Counts { recs: 5, ..FULL }, None, Move::PageUp), Some(Spot::rec(4)), "five entries: the last row has one");
        assert_eq!(home_step(FieldAt::Bottom, Counts { recs: 1, ..FULL }, None, Move::Up), Some(Spot::rec(0)));
        // no recent entries: the row of folders
        assert_eq!(home_step(FieldAt::Bottom, Counts { recs: 0, ..FULL }, None, Move::Up), Some(Spot::folder(0)));
        // nothing but the header: that
        assert_eq!(home_step(FieldAt::Bottom, Counts::default(), None, Move::Up), Some(Spot::foot(0)));
        // Left from the field is the text field's
        assert_eq!(home_step(FieldAt::Bottom, FULL, None, Move::Left), None);
    }

    #[test]
    fn the_keys_that_used_to_enter_the_content_still_do() {
        for mv in [Move::Down, Move::Right, Move::PageDown] {
            // (the header is first on the screen with the field below)
            assert_eq!(home_step(FieldAt::Bottom, FULL, None, mv), Some(Spot::foot(0)), "{mv:?}");
            assert_eq!(home_step(FieldAt::Top, FULL, None, mv), Some(Spot::used(0)), "{mv:?}");
        }
    }

    #[test]
    fn with_the_field_below_down_on_the_bottom_row_goes_back_to_the_field_and_anywhere_else_it_moves_on() {
        // the recents are the bottom row (six entries: rows at 0, 2, 4)
        assert_eq!(home_step(FieldAt::Bottom, FULL, Some(Spot::rec(4)), Move::Down), None);
        assert_eq!(home_step(FieldAt::Bottom, FULL, Some(Spot::rec(5)), Move::Down), None);
        assert_eq!(home_step(FieldAt::Bottom, FULL, Some(Spot::rec(2)), Move::Down), Some(Spot::rec(4)));
        // the folders, with recents below: on to them
        assert_eq!(home_step(FieldAt::Bottom, FULL, Some(Spot::folder(0)), Move::Down), Some(Spot::rec(0)));
        // no recents: the folders' row is the bottom
        assert_eq!(home_step(FieldAt::Bottom, Counts { recs: 0, ..FULL }, Some(Spot::folder(1)), Move::Down), None);
        // a partial last row (five entries): the entry above moves down to its last first, then the field
        assert_eq!(home_step(FieldAt::Bottom, Counts { recs: 5, ..FULL }, Some(Spot::rec(3)), Move::Down), Some(Spot::rec(4)));
        assert_eq!(home_step(FieldAt::Bottom, Counts { recs: 5, ..FULL }, Some(Spot::rec(4)), Move::Down), None);
        // up never leaves the content (the header is the top of it, not a stop of the field)
        assert_eq!(home_step(FieldAt::Bottom, FULL, Some(Spot::foot(1)), Move::Up), Some(Spot::foot(1)));
        // pages and sideways moves are the content's own
        assert_eq!(home_step(FieldAt::Bottom, FULL, Some(Spot::foot(1)), Move::PageDown), Some(Spot::rec(0)));
        assert_eq!(home_step(FieldAt::Bottom, FULL, Some(Spot::foot(1)), Move::Right), Some(Spot::foot(2)));
    }

    #[test]
    fn the_field_is_below_exactly_when_it_stands_in_the_islands_row() {
        assert_eq!(field_at(true), FieldAt::Bottom);
        assert_eq!(field_at(false), FieldAt::Top);
    }

    #[test]
    fn the_results_selection_wraps_and_never_leaves_the_list() {
        // the best match is the first row; up from it wraps to the last, down from the last to the first
        assert_eq!(results_step(0, true, 5), 4);
        assert_eq!(results_step(4, false, 5), 0);
        assert_eq!(results_step(1, false, 5), 2);
        assert_eq!(results_step(0, false, 0), 0);
    }

    #[test]
    fn tab_follows_the_order_on_the_screen() {
        let walk = |field: FieldAt, start: TabStop, back: bool, n: usize| {
            let mut at = start;
            (0..n)
                .map(|_| {
                    at = tab_stop(field, at, back);
                    at
                })
                .collect::<Vec<_>>()
        };
        // field on top: the field, the gear, the four power buttons
        assert_eq!(walk(FieldAt::Top, TabStop::Field, false, 6), [TabStop::Gear, TabStop::Power(0), TabStop::Power(1), TabStop::Power(2), TabStop::Power(3), TabStop::Field]);
        // field below: the header's gear and power buttons come first, the field is last
        assert_eq!(walk(FieldAt::Bottom, TabStop::Field, false, 6), [TabStop::Gear, TabStop::Power(0), TabStop::Power(1), TabStop::Power(2), TabStop::Power(3), TabStop::Field]);
        assert_eq!(walk(FieldAt::Bottom, TabStop::Field, true, 2), [TabStop::Power(3), TabStop::Power(2)]);
        assert_eq!(tab_stop(FieldAt::Bottom, TabStop::Power(3), false), TabStop::Field);
        assert_eq!(tab_stop(FieldAt::Top, TabStop::Field, true), TabStop::Power(3));
    }
}
