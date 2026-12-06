//! The Start panel's strip of the most used apps: which apps, in which order. Pure: what was counted, what is installed and what is
//! pinned on the dock in, the ids out (the view in `rf-app/src/dock/start_home.rs` draws them; the counting is `quick_search`'s).
//! Also how an app of the dock is found among the installed ones ([`app_for_dock`]): the strip's fallback and the dock's click count.
//!
//! * The order is the weight of use (grows with how often, fades over weeks), the one opened last first among equals.
//! * Only apps that are still installed (an app that was removed is not offered; its count stays in the file and it is back if the
//!   app is installed again).
//! * With fewer than [`MAX`] apps used the strip is completed with the apps pinned on the dock, in the dock's order.
//! * Each app once.

use super::model::{DockApp, Launch, PinnedApp};
use crate::apps::App;

/// Two ids name the same app (the AppUserModelIDs of packaged apps differ only in case between sources).
pub fn same_id(a: &str, b: &str) -> bool {
    a.eq_ignore_ascii_case(b)
}

/// The "All apps" entry of an app on the dock, by position in `apps`: the entry whose id is the app's AppUserModelID or program,
/// or whose id is that program under a known folder (`{GUID}\path`, as "All apps" names a program that has no AppUserModelID of
/// its own). `None`: the app is not in "All apps" (a program started from a folder of its own), so it has no entry to count or to show.
/// Asks the shell for the known folders' places (quick): any thread.
pub fn app_for_dock(dock: &super::model::DockApp, apps: &[App]) -> Option<usize> {
    dock_app_in(&dock.key, dock.launch.as_ref(), apps, known_folder_id).or_else(|| {
        // (a shortcut's app: the program its icon comes from)
        let (_, exe) = super::model::jump_identity(dock);
        dock_app_in(&exe?.to_string_lossy(), None, apps, known_folder_id)
    })
}

fn dock_app_in(key: &str, launch: Option<&super::model::Launch>, apps: &[App], expand: impl Fn(&str) -> Option<String>) -> Option<usize> {
    let mut names: Vec<String> = vec![key.to_string()];
    match launch {
        Some(Launch::Packaged(aumid)) => names.push(aumid.clone()),
        Some(Launch::Exe { path, .. }) => names.push(path.to_string_lossy().into_owned()),
        Some(Launch::Link(_)) | None => {}
    }
    names.retain(|n| !n.is_empty());
    let named = |id: &str| names.iter().any(|n| same_id(id, n));
    apps.iter().position(|a| named(&a.id)).or_else(|| apps.iter().position(|a| expand(&a.id).is_some_and(|p| named(&p))))
}

/// `{GUID}\rest` of an "All apps" id as a path: the known folder's place joined with the rest. `None` for any other id.
fn known_folder_id(id: &str) -> Option<String> {
    use windows::Win32::UI::Shell::{KF_FLAG_DEFAULT, SHGetKnownFolderPath};
    let (guid, rest) = id.strip_prefix('{')?.split_once("}\\")?;
    // (the few known folders' places are asked for once each: the dock's menu goes through every app of "All apps")
    static PLACES: std::sync::Mutex<Option<std::collections::HashMap<String, Option<String>>>> = std::sync::Mutex::new(None);
    let mut places = PLACES.lock().ok()?;
    let base = places.get_or_insert_with(Default::default).entry(guid.to_ascii_lowercase()).or_insert_with(|| {
        let guid = windows::core::GUID::try_from(guid).ok()?;
        unsafe {
            let p = SHGetKnownFolderPath(&guid, KF_FLAG_DEFAULT, None).ok()?;
            let s = p.to_string().ok();
            windows::Win32::System::Com::CoTaskMemFree(Some(p.0 as *const _));
            s
        }
    });
    let base = base.clone()?;
    Some(format!("{}\\{rest}", base.trim_end_matches('\\')))
}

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

    fn named_app(name: &str, id: &str) -> App {
        App { name: name.into(), id: id.into() }
    }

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

    #[test]
    fn a_dock_app_is_found_in_all_apps_by_its_id_or_its_program_under_a_known_folder() {
        let apps = [named_app("Paint", "Microsoft.Paint_8wekyb3d8bbwe!App"), named_app("Notepad++", r"{PF}\Notepad++\notepad++.exe"), named_app("Chrome", "Chrome")];
        let expand = |id: &str| id.strip_prefix(r"{PF}\").map(|r| format!(r"C:\Program Files\{r}"));
        let exe = Launch::Exe { path: std::path::PathBuf::from(r"C:\Program Files\Notepad++\notepad++.exe"), args: String::new() };
        assert_eq!(dock_app_in("microsoft.paint_8wekyb3d8bbwe!app", None, &apps, expand), Some(0), "the AppUserModelID, in any case");
        assert_eq!(dock_app_in(r"c:\program files\notepad++\notepad++.exe", Some(&exe), &apps, expand), Some(1), "the program under a known folder");
        assert_eq!(dock_app_in("chrome", Some(&Launch::Link(std::path::PathBuf::from(r"C:\x\Chrome.lnk"))), &apps, expand), Some(2));
        let portable = Launch::Exe { path: std::path::PathBuf::from(r"D:\tools\x.exe"), args: String::new() };
        assert_eq!(dock_app_in(r"d:\tools\x.exe", Some(&portable), &apps, expand), None, "a program not in All apps");
    }

    /// This PC's taskbar pins against its "All apps": which of them have an entry. A look, not a check.
    #[test]
    #[ignore]
    fn the_taskbars_apps_in_all_apps_on_this_pc() {
        crate::shell::ensure_com();
        let apps = crate::apps::list().unwrap();
        let items = crate::dock::model::merge(&crate::dock::pins::read_pins(), Vec::new(), 0);
        for it in items {
            if let crate::dock::model::DockItem::App(a) = it {
                let found = app_for_dock(&a, &apps).map(|i| apps[i].id.clone());
                println!("{:<40} key={:<70} -> {:?}", a.name, a.key, found);
            }
        }
    }
}
