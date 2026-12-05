//! The Start panel's strip of the most used apps: which apps, in which order. Pure: what was counted, what is installed and what is
//! pinned on the dock in, the ids out (the view in `rf-app/src/dock/start_home.rs` draws them; the counting is `quick_search`'s).
//!
//! * The order is the weight of use (grows with how often, fades over weeks), the one opened last first among equals.
//! * Only apps that are still installed (an app that was removed is not offered; its count stays in the file and it is back if the
//!   app is installed again).
//! * With fewer than [`MAX`] apps used the strip is completed with the apps pinned on the dock, in the dock's order.
//! * Each app once.

use super::model::{DockApp, PinnedApp};
use super::startpins::{app_for_dock, same_id};
use crate::apps::App;

/// The strip holds at most this many apps (`startpage::USED_COLS` is its width).
pub const MAX: usize = 8;

/// The ids of the apps to show, at most [`MAX`]. `used` is (id, weight of use, when last used in seconds); `installed` is "All apps";
/// `dock` is the ids of the apps pinned on the dock, in the dock's order. An id is returned as `installed` spells it.
pub fn rank(used: &[(String, i32, u64)], installed: &[App], dock: &[String]) -> Vec<String> {
    let mut by_use: Vec<&(String, i32, u64)> = used.iter().collect();
    // heaviest first; among equals the latest; the id last so that the order never depends on how the file was read
    by_use.sort_by(|a, b| b.1.cmp(&a.1).then(b.2.cmp(&a.2)).then_with(|| a.0.cmp(&b.0)));
    let mut out: Vec<String> = Vec::new();
    let take = |id: &str, out: &mut Vec<String>| {
        if out.len() < MAX
            && let Some(app) = installed.iter().find(|a| same_id(&a.id, id))
            && !out.iter().any(|o| same_id(o, &app.id))
        {
            out.push(app.id.clone());
        }
    };
    for (id, _, _) in by_use {
        take(id, &mut out);
    }
    for id in dock {
        take(id, &mut out);
    }
    out
}

/// The ids (as "All apps" spells them) of the apps the dock has pinned, in the dock's order; a pin that is not in "All apps" is left
/// out. Asks the shell for the known folders' places (quick): any thread.
pub fn dock_ids(pins: &[PinnedApp], installed: &[App]) -> Vec<String> {
    pins.iter()
        .filter_map(|p| {
            let app = DockApp {
                key: p.aumid.clone().or_else(|| p.exe.clone()).unwrap_or_default(),
                name: p.name.clone(),
                pinned: false,
                launch: Some(p.launch.clone()),
                icon: p.icon.clone(),
                windows: Vec::new(),
                active: false,
            };
            app_for_dock(&app, installed).map(|i| installed[i].id.clone())
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app(id: &str) -> App {
        App { name: id.to_uppercase(), id: id.to_string() }
    }

    fn used(id: &str, boost: i32, last: u64) -> (String, i32, u64) {
        (id.to_string(), boost, last)
    }

    fn ids(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    fn installed(names: &[&str]) -> Vec<App> {
        names.iter().map(|n| app(n)).collect()
    }

    #[test]
    fn the_heaviest_use_comes_first_and_the_latest_wins_a_tie() {
        let all = installed(&["a", "b", "c", "d"]);
        let u = [used("a", 50, 100), used("b", 120, 10), used("c", 50, 300), used("d", 10, 999)];
        assert_eq!(rank(&u, &all, &[]), ids(&["b", "c", "a", "d"]));
    }

    #[test]
    fn at_most_eight_and_the_weakest_are_cut() {
        let names: Vec<String> = (0..12).map(|i| format!("app{i:02}")).collect();
        let all: Vec<App> = names.iter().map(|n| app(n)).collect();
        let u: Vec<_> = names.iter().enumerate().map(|(i, n)| used(n, i as i32 * 10, 5)).collect();
        let r = rank(&u, &all, &[]);
        assert_eq!(r.len(), MAX);
        assert_eq!(r[0], "app11");
        assert_eq!(r[7], "app04");
    }

    #[test]
    fn an_app_that_is_no_longer_installed_is_not_offered() {
        let all = installed(&["a", "c"]);
        let u = [used("a", 10, 1), used("gone", 200, 9), used("c", 5, 1)];
        assert_eq!(rank(&u, &all, &[]), ids(&["a", "c"]));
        // not even from the dock
        assert_eq!(rank(&[], &all, &ids(&["gone", "c"])), ids(&["c"]));
    }

    #[test]
    fn fewer_than_eight_are_completed_with_the_docks_pins_in_the_docks_order() {
        let all = installed(&["a", "b", "c", "d", "e"]);
        let u = [used("c", 40, 1)];
        // the dock has c too: it stays where use put it, once
        assert_eq!(rank(&u, &all, &ids(&["e", "c", "a"])), ids(&["c", "e", "a"]));
    }

    #[test]
    fn no_use_at_all_is_the_docks_pins_and_nothing_at_all_is_empty() {
        let all = installed(&["a", "b", "c"]);
        assert_eq!(rank(&[], &all, &ids(&["b", "a"])), ids(&["b", "a"]));
        assert!(rank(&[], &all, &[]).is_empty());
        assert!(rank(&[], &[], &ids(&["a"])).is_empty());
    }

    #[test]
    fn the_dock_only_fills_what_use_left_free() {
        let names: Vec<String> = (0..10).map(|i| format!("app{i}")).collect();
        let all: Vec<App> = names.iter().map(|n| app(n)).collect();
        let u: Vec<_> = names.iter().take(6).enumerate().map(|(i, n)| used(n, 100 - i as i32, 1)).collect();
        let dock = ids(&["app9", "app8", "app7"]);
        let r = rank(&u, &all, &dock);
        assert_eq!(r.len(), MAX);
        assert_eq!(&r[6..], &["app9".to_string(), "app8".to_string()]);
    }

    #[test]
    fn ids_match_without_regard_to_case_and_come_back_as_installed_spells_them() {
        let all = installed(&["Microsoft.Edge_8wekyb3d8bbwe!App"]);
        let u = [used("microsoft.edge_8wekyb3d8bbwe!app", 30, 1)];
        assert_eq!(rank(&u, &all, &[]), ids(&["Microsoft.Edge_8wekyb3d8bbwe!App"]));
        // the same app twice (two spellings) is one
        let twice = [used("microsoft.edge_8wekyb3d8bbwe!app", 30, 1), used("MICROSOFT.EDGE_8WEKYB3D8BBWE!APP", 20, 1)];
        assert_eq!(rank(&twice, &all, &[]).len(), 1);
    }
}
