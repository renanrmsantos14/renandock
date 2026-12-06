//! Prints what the Start panel's system sources give on this PC. Read-only and windowless: no window is created, no key is sent,
//! nothing is started, no setting is changed and no power call is made. Names of apps and of the user are not printed, only counts,
//! lengths and times.
//!
//!   cargo run -p rf-win --example start_probe --offline

use std::time::{Duration, Instant};

use rf_win::apps::App;
use rf_win::dock::{power, startapps};

fn main() {
    println!("user locale is Turkish: {}", rf_win::encoding::user_locale_is_turkish());

    // the app list, on the shell thread like the dock does it
    let t = Instant::now();
    let listed = rf_win::sta::call(Duration::from_secs(20), rf_win::apps::list);
    let apps: Vec<App> = match listed {
        Some(Ok(a)) => a,
        Some(Err(e)) => {
            println!("apps::list failed: {e:#}");
            return;
        }
        None => {
            println!("apps::list: no answer from the shell thread in 20 s");
            return;
        }
    };
    println!("installed apps: {} (cold list on the shell thread: {} ms)", apps.len(), t.elapsed().as_millis());
    let t = Instant::now();
    let again = rf_win::sta::call(Duration::from_secs(20), rf_win::apps::list);
    println!("  the same list again: {} apps, {} ms", again.and_then(|r| r.ok()).map_or(0, |a| a.len()), t.elapsed().as_millis());

    // where a few apps live (the "Dosya konumunu aç" item)
    let t = Instant::now();
    let sample: Vec<&App> = apps.iter().take(30).collect();
    let found = sample.iter().filter(|a| startapps::location(a).is_some()).count();
    println!("program found for {found} of the first {} apps ({} ms for all)", sample.len(), t.elapsed().as_millis());

    // the name of the user, length only
    let n = power::display_name();
    println!("display name: {} characters", n.chars().count());
}
