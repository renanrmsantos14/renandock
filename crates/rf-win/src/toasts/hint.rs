//! The bell's dot while the panel is closed: the number of notifications, kept fresh by ONE cheap signal.
//!
//! THE SIGNAL is a plain directory-change wait (`ReadDirectoryChangesW`, through `crate::watch`) on Windows' notification folder,
//! `%LOCALAPPDATA%\Microsoft\Windows\Notifications`, where the notification database lives. A change there is only a HINT that the
//! list may have changed: the worker then waits for the folder to settle ([`super::HINT_SETTLE`]), keeps at least
//! [`super::HINT_MIN_GAP`] between two reads (the rule is [`super::read_at`], kept by [`HintTimer`]), and counts the list once. Nothing polls: with no change in the folder the thread
//! sleeps in a channel and the only other wake-up is the panel closing. While the bell's panel is open the worker is paused ([`Dot::pause`]): the
//! panel reads the list itself every 2 s, and a second read of the same list for a hint would only be waste. That every new notification touches the folder is an
//! observation of the research and is not guaranteed by Windows; if the folder cannot be watched ([`Dot::hinted`] is false) the dot is only as
//! fresh as the last time the panel was open, and the panel says what it saw when it closes ([`Dot::set`]).
//!
//! THE FAST PATH (`dock_own_popups`): the same worker, the same signal, but with [`Dot::full`] on it reads the WHOLE list instead of
//! counting it, paced by [`Pacing::FAST`] (settle 150 ms, at most one read per 250 ms, and a read every 2 s when the folder says nothing:
//! on some Windows a new notification never touches it) and hands the app a [`FullRead`]. The folder's signal is not enough for a
//! person waiting: measured on the notebook (04/12/2026), `wpndatabase.db-wal` grows 2 to 4 ms after a toast is shown, but Windows keeps
//! it open and the folder reports nothing until someone else opens the file, so every pop-up waited for the 2 s read. So the fast path
//! also looks at that file every [`super::FAST_PROBE`] through a handle of its own ([`wal_stamp`]: open, size and time, close; no
//! read of the database) and takes a change as a hint. A read of a list that holds the ids of the read before asks Windows for
//! nothing but those ids ([`super::listener::read_changed`]) and is told again as it was, with nothing new: the app still hears
//! of every read, since its pop-ups and its queue also go by the clock. And once the log has proven itself ([`LogTrust`]), a read
//! that only the 2 s ask for is told from the read before without asking Windows; see [`super::FAST_QUIET_READ`]. A [`FullRead`]
//! holds only the notifications that are new ([`super::fresh`]) plus the program of every notification of the list (for the count, which the app
//! filters by its rules). One worker rather than a sibling because the folder watch, the pause while the panel is open and the
//! channel already exist here, and two workers would watch the same folder and read the same list twice.
//!
//! Only a COUNT is kept (fast path off): the notifications read for it are dropped on the spot, with their texts.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{RecvTimeoutError, Sender, channel};
use std::time::{Duration, Instant, SystemTime};

use super::listener::Reading;
use super::{Access, HintTimer, LogTrust, Pacing, SeenSet, Toast};
use crate::sysstatus::{Subscription, init_mta};
use crate::watch::DirWatch;

/// What the dot knows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DotCount {
    pub access: Access,
    pub count: usize,
}

/// What the fast path hands the app after one read of the list.
#[derive(Debug)]
pub struct FullRead {
    pub access: Access,
    /// The program (AUMID) of every notification in the list, so the app can count them by its rules. No texts.
    pub apps: Vec<String>,
    /// The id ([`Toast::id`]) of every notification in the list: one that is no longer here was taken back (by the app, or read on
    /// another device), and its pop-up goes. Meaningful only when `access` may read (an unreadable list is empty, not gone).
    pub ids: Vec<u32>,
    /// The notifications that are new since the last read, in order of arrival. Their texts live only as long as the app keeps them.
    pub fresh: Vec<Toast>,
}

enum Msg {
    /// The fast path (full reads for the pop-up) switched on or off.
    Full(bool),
    /// The folder changed.
    Hint,
    /// The panel closed and saw this many: take it as the count (no read).
    Set(DotCount),
    /// The panel opened (true) or went away (false).
    Pause(bool),
    Quit,
}

/// The folder Windows keeps the notification database in.
pub fn notifications_dir() -> Option<PathBuf> {
    let local = std::env::var_os("LOCALAPPDATA")?;
    Some(PathBuf::from(local).join(r"Microsoft\Windows\Notifications"))
}

/// Size and last write of the database's write-ahead log, read through a handle of our own: the folder's entry for a file Windows
/// keeps open is not updated until another handle is opened and closed, so `std::fs::metadata` (which reads that entry) would not see
/// a new toast either. `None` when the file is not there or cannot be opened (the backstop read still runs).
fn wal_stamp(path: &Path) -> Option<(u64, Option<SystemTime>)> {
    let f = std::fs::File::open(path).ok()?;
    let m = f.metadata().ok()?;
    Some((m.len(), m.modified().ok()))
}

/// The dot's worker. Dropping it ends the thread and the folder watch.
pub struct Dot {
    tx: Sender<Msg>,
    hinted: bool,
    _watch: Option<DirWatch>,
    _end: Subscription,
}

impl Dot {
    /// Whether the folder is being watched (else the count only changes when [`set`](Dot::set) says so).
    pub fn hinted(&self) -> bool {
        self.hinted
    }

    /// The panel opened (hint reads stop: it reads the list itself) or went away (one read, for what changed meanwhile).
    pub fn pause(&self, paused: bool) {
        let _ = self.tx.send(Msg::Pause(paused));
    }

    /// The panel closed: this is what it last saw.
    pub fn set(&self, c: DotCount) {
        let _ = self.tx.send(Msg::Set(c));
    }

    /// The fast path for the pop-ups on or off: on, every read lists the notifications in full and tells the new ones (`on_full` of
    /// [`start`]); off, only the count is read, with the slow pacing.
    pub fn full(&self, on: bool) {
        let _ = self.tx.send(Msg::Full(on));
    }
}

/// Starts the worker: one read now, then one per hint. `callback` runs on the worker's thread, only when the count differs from the
/// one told before. `on_full` runs for each read of the fast path (see [`Dot::full`]).
pub fn start(callback: impl Fn(DotCount) + Send + 'static, on_full: impl Fn(FullRead) + Send + 'static) -> Dot {
    let (tx, rx) = channel::<Msg>();
    let hint_tx = tx.clone();
    // (the debounce here is the folder watcher's own; the worker settles again on top of it)
    let watch = notifications_dir().filter(|d| d.is_dir()).and_then(|dir| {
        crate::watch::watch_dir(&dir, Duration::from_millis(300), move || {
            let _ = hint_tx.send(Msg::Hint);
        })
        .map_err(|e| log::debug!("notifications: the folder cannot be watched ({e}); the dot is as fresh as the last opening"))
        .ok()
    });
    let hinted = watch.is_some();
    let wal = notifications_dir().map(|d| d.join("wpndatabase.db-wal"));
    let spawned = std::thread::Builder::new().name("rf-toast-dot".into()).spawn(move || {
        init_mta();
        let mut last: Option<DotCount> = None;
        let mut last_read: Option<Instant> = None;
        let tell = |c: DotCount, last: &mut Option<DotCount>| {
            if *last != Some(c) {
                callback(c);
                *last = Some(c);
            }
        };
        let read = |last_read: &mut Option<Instant>| {
            *last_read = Some(Instant::now());
            super::listener::count_now().map(|(access, count)| DotCount { access, count })
        };
        if let Some(c) = read(&mut last_read) {
            tell(c, &mut last);
        }
        // (the timer only decides WHEN; every wait below is the time it asks for, so a second hint inside the wait cannot shorten it)
        let mut timer = HintTimer::default();
        let mut full = false;
        let mut seen = SeenSet::default();
        // (the first read after the fast path began, or after a pause that skipped changes, only fills `seen`)
        let mut first_read = true;
        // (the log's last stamp; the outer `None` until the first look, which only takes note)
        let mut stamp: Option<Option<(u64, Option<SystemTime>)>> = None;
        let mut paused = false;
        // (when the bell's panel last closed, seconds since 1970: the first read after it still announces what came after it)
        let mut since: Option<i64> = None;
        // (full reads in a row that gave nothing, see below)
        let mut failed_reads = 0u8;
        // (the ids and the programs of the last full read that could be read: while Windows lists the same ids, that read is told
        // again and nothing else is asked of Windows, see `listener::read_changed`. `None` whenever the next read must announce or
        // fill `seen` by itself: `first_read`, a list that could not be read)
        let mut listed: Option<(Vec<u32>, Vec<String>)> = None;
        // (whether the log may stand in for the list, and when Windows was last asked for it)
        let mut trust = LogTrust::default();
        let mut list_read: Option<Instant> = None;
        // (a change asked for a read and the list was the same: it may not show yet what the change was, so the clock's next read
        // asks Windows too, and what it finds the log did tell of)
        let mut recheck = false;
        let mut next_probe = Instant::now();
        loop {
            let probing = full && !paused && wal.is_some();
            let wake = match (timer.due(last_read), probing.then_some(next_probe)) {
                (Some(a), Some(b)) => Some(a.min(b)),
                (a, b) => a.or(b),
            };
            let msg = match wake {
                None => match rx.recv() {
                    Ok(m) => Some(m),
                    Err(_) => break,
                },
                Some(at) => match rx.recv_timeout(at.saturating_duration_since(Instant::now())) {
                    Ok(m) => Some(m),
                    Err(RecvTimeoutError::Timeout) => None,
                    Err(RecvTimeoutError::Disconnected) => break,
                },
            };
            match msg {
                Some(Msg::Quit) => break,
                Some(Msg::Set(c)) => tell(c, &mut last),
                Some(Msg::Hint) => {
                    log::trace!("notifications: the folder changed");
                    timer.hint(Instant::now());
                }
                Some(Msg::Pause(p)) => {
                    paused = p;
                    stamp = None;
                    timer.set_paused(p, Instant::now());
                    // (while the panel is open nothing is read: what arrives meanwhile is seen in the panel, not announced after; what
                    // arrives after it closed is, see `fresh_since`)
                    if p {
                        first_read = true;
                        listed = None;
                        since = None;
                    } else if first_read {
                        since = Some(super::now_unix());
                    }
                }
                Some(Msg::Full(on)) if on != full => {
                    full = on;
                    seen = SeenSet::default();
                    first_read = true;
                    listed = None;
                    since = None;
                    // (the count told before may no longer be the one the app shows: tell the next one even when equal)
                    last = None;
                    timer.set_pacing(if on { Pacing::FAST } else { Pacing::SLOW });
                    trust = LogTrust::default();
                    stamp = None;
                    next_probe = Instant::now();
                    // (one read now: the first one of the fast path, or the count again)
                    timer.hint(Instant::now());
                }
                Some(Msg::Full(_)) => {}
                None => {
                    let now = Instant::now();
                    // (also when it is a read that woke us: what the log is about to tell of must not be found by the clock's read)
                    if probing {
                        next_probe = now + super::FAST_PROBE;
                        let s = wal.as_deref().and_then(wal_stamp);
                        if stamp.is_some_and(|old| old != s) {
                            log::trace!("notifications: the database's log changed");
                            timer.hint(now);
                        }
                        stamp = Some(s);
                    }
                    if !timer.due(last_read).is_some_and(|at| at <= now) {
                        continue;
                    }
                    let hinted = timer.hinted();
                    timer.read_done();
                    if full {
                        let now = Instant::now();
                        last_read = Some(now);
                        let asked = hinted || recheck;
                        let reading = if listed.is_some() && list_read.is_some_and(|t| trust.spares_read(asked, now.duration_since(t))) {
                            Some(Reading::Same)
                        } else {
                            list_read = Some(now);
                            let reading = super::listener::read_changed(listed.as_ref().map(|(ids, _)| ids.as_slice()));
                            recheck = hinted && matches!(reading, Some(Reading::Same));
                            if let (Some(Reading::Changed(new)), Some((old, _))) = (&reading, &listed)
                                && new.toasts.iter().any(|t| !old.contains(&t.id))
                            {
                                // (the log is looked at once more: written a moment after the notification was listed, it still told)
                                let told = asked || stamp.is_some_and(|old| old != wal.as_deref().and_then(wal_stamp));
                                let was = trust;
                                trust = trust.after_arrival(told);
                                if trust == LogTrust::Blind && was != LogTrust::Blind {
                                    log::warn!("notifications: one arrived that the database's log did not tell of; the list is read every 2 s from now on");
                                }
                            }
                            reading
                        };
                        if let (Some(Reading::Same), Some((ids, apps))) = (&reading, &listed) {
                            failed_reads = 0;
                            on_full(FullRead { access: Access::Granted, apps: apps.clone(), ids: ids.clone(), fresh: Vec::new() });
                        } else if let Some(Reading::Changed(s)) = reading {
                            // (an unreadable list is empty, not gone: it must not empty `seen`, or the notifications still there would
                            // count as new, and pop up again, when the access comes back)
                            let fresh = if s.access.may_read() {
                                let f = super::fresh_since(&mut seen, &s.toasts, first_read, since, super::now_unix());
                                first_read = false;
                                since = None;
                                f
                            } else {
                                // (`first_read` stays as it is: Windows' banners are still silenced through a passing loss of the
                                // access, so a notification that arrives before the next good read must be announced by it, not
                                // swallowed by a read that only fills `seen`; what is too old is left out by its age)
                                Vec::new()
                            };
                            failed_reads = 0;
                            log::debug!("notifications: full read, access {:?}, {} in the list, {} new", s.access, s.toasts.len(), fresh.len());
                            let apps: Vec<String> = s.toasts.iter().map(|t| t.app_id.clone()).collect();
                            let ids: Vec<u32> = s.toasts.iter().map(|t| t.id).collect();
                            listed = s.access.may_read().then(|| (ids.clone(), apps.clone()));
                            on_full(FullRead { access: s.access, apps, ids, fresh });
                        } else {
                            // the list cannot be had although the access is there (Windows' notification service is restarting, or
                            // gone): once is a passing error, twice in a row is told as "unavailable", so the app gives Windows its
                            // banners back instead of keeping them silenced with no pop-up of ours to stand in
                            listed = None;
                            failed_reads = failed_reads.saturating_add(1);
                            if failed_reads == 2 {
                                log::warn!("notifications: the list could not be read twice in a row; told as unavailable");
                                on_full(FullRead { access: Access::Unavailable, apps: Vec::new(), ids: Vec::new(), fresh: Vec::new() });
                            }
                        }
                    } else if let Some(c) = read(&mut last_read) {
                        tell(c, &mut last);
                    }
                }
            }
        }
    });
    if let Err(e) = spawned {
        log::warn!("notifications: the dot's thread did not start: {e}");
    }
    let quit = tx.clone();
    Dot {
        tx,
        hinted,
        _watch: watch,
        _end: Subscription::new(move || {
            let _ = quit.send(Msg::Quit);
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::wal_stamp;
    use std::io::Write;

    /// The writer keeps the file open, as Windows does with the database's log: the stamp must still see each write.
    #[test]
    fn the_logs_stamp_changes_with_each_write_while_the_writer_keeps_it_open() {
        let dir = std::env::temp_dir().join(format!("rf-wal-stamp-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("wpndatabase.db-wal");
        let mut w = std::fs::File::create(&path).unwrap();
        let before = wal_stamp(&path).expect("the file is there");
        w.write_all(b"a toast").unwrap();
        w.flush().unwrap();
        let after = wal_stamp(&path).expect("the file is there");
        assert_ne!(before, after);
        assert_eq!(after.0, 7);
        assert_eq!(wal_stamp(&dir.join("missing")), None);
        drop(w);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
