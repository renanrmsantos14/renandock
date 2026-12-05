//! The RICH reading of the notification list: Windows' own notification database (`wpndatabase.db`, in the folder of
//! [`super::hint::notifications_dir`]), which keeps the whole XML of every toast (its opening argument, pictures, progress bar,
//! quick-reply box and buttons) and its tag, group and arrival time to the 100 ns. The listener ([`super::listener`]) gives only the
//! program, a time to the second and the texts; this module adds the rest to the toasts the listener read ([`enrich`]).
//!
//! READ ONLY. The file is opened with the URI `mode=ro` and the read-only flag, through the SQLite that ships with Windows
//! (`winsqlite3.dll`, loaded from System32 at the first reading), so the dock carries no SQLite of its own and never writes the
//! file. NOT `immutable=1`: that flag skips the write-ahead log, where the newest toasts are until Windows checkpoints it, so the
//! newest notification (the one a pop-up is for) would be missing. A plain read-only connection reads the log (checked with
//! Python's SQLite on the CI's runner, run 47563472664). Busy timeout [`BUSY_MS`]; the reading runs on the listener's thread,
//! never on the UI's.
//!
//! THE FORMAT IS NOT DOCUMENTED. Whatever goes wrong (no library, no file, a table or column that is not there, a payload that is
//! not XML) is an `Err` or a `None`, the toasts keep what the listener gave them, and the log says so once, without any text of a
//! notification (scenario 14 of `docs/features/notificacoes-ux/spec.md`).
//!
//! MATCHING. Whether the database's `Id` is the listener's id was not known when this was written. A row is taken by id only when
//! its program and title agree too; otherwise by program + title + body + a time within [`MATCH_SECS`]. [`Rich::matched`] says which
//! one it was, and `toasts_probe` prints both answers for every notification, so a run on Windows tells which one holds.
//!
//! PRIVACY. As for [`Toast`]: the payload is parsed in memory and dropped; [`Rich`] has no `Debug` that prints its texts; the log
//! gets counts, ids and SQLite's error numbers only.

use std::fmt;

use super::{MAX_BODY, MAX_TITLE, Toast, unix_from_ticks};

/// How long a reading waits for Windows' own writer before it gives up (milliseconds).
pub const BUSY_MS: i32 = 200;
/// How far apart (seconds) the listener's time and the database's arrival may be for the two to be the same notification.
pub const MATCH_SECS: i64 = 2;
/// A payload longer than this is not parsed (a toast's XML is a few kilobytes; Windows caps it at 5 KB for most programs).
pub const MAX_PAYLOAD: usize = 256 * 1024;
/// The most pictures, inputs and buttons kept of one toast (Windows draws at most 5 buttons).
pub const MAX_PARTS: usize = 16;
/// `RENANDOCK_TOASTS_STORE=0` (or `false`, `no`, `off`) leaves the database alone: the toasts are the listener's only.
pub const STORE_ENV: &str = "RENANDOCK_TOASTS_STORE";

// ------------------------------------------------------------------ what a toast's XML says

/// A picture of the toast.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Image {
    pub src: String,
    /// `appLogoOverride`, `hero`, or empty (inline).
    pub placement: String,
    /// `circle` or empty.
    pub crop: String,
}

/// The progress bar of the toast. Every field as written: a program may bind them to values it updates later.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Progress {
    pub title: String,
    pub value: String,
    /// `value` as thousandths (0 to 1000) when it is a number; `indeterminate` and bound values are `None`.
    pub permille: Option<u16>,
    pub value_text: String,
    pub status: String,
}

/// A box the user types or picks in (the quick reply).
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Input {
    pub id: String,
    /// `text` or `selection`.
    pub kind: String,
    pub placeholder: String,
}

/// A button of the toast.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Action {
    pub content: String,
    pub arguments: String,
    /// `foreground` (the default), `background`, `protocol` or `system` (snooze/dismiss).
    pub activation: String,
    /// The id of the [`Input`] whose value the button sends.
    pub input_id: String,
}

/// A toast's XML, parsed. Empty strings are attributes the toast did not have.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct ToastXml {
    pub launch: String,
    pub activation: String,
    pub scenario: String,
    /// The texts of the visual binding in order, without the attribution.
    pub texts: Vec<String>,
    /// The `placement="attribution"` text.
    pub attribution: String,
    pub images: Vec<Image>,
    pub progress: Option<Progress>,
    pub inputs: Vec<Input>,
    pub actions: Vec<Action>,
}

impl fmt::Debug for ToastXml {
    /// Counts only: the texts are the user's.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "ToastXml ({} texts, {} images, {} inputs, {} actions, progress {})", self.texts.len(), self.images.len(), self.inputs.len(), self.actions.len(), self.progress.is_some())
    }
}

fn attr(n: roxmltree::Node<'_, '_>, name: &str) -> String {
    n.attributes().find(|a| a.name().eq_ignore_ascii_case(name)).map(|a| a.value().to_string()).unwrap_or_default()
}

fn is(n: &roxmltree::Node<'_, '_>, name: &str) -> bool {
    n.is_element() && n.tag_name().name().eq_ignore_ascii_case(name)
}

fn all_text(n: roxmltree::Node<'_, '_>) -> String {
    n.descendants().filter(|d| d.is_text()).filter_map(|d| d.text()).collect()
}

fn permille(value: &str) -> Option<u16> {
    let v: f64 = value.trim().parse().ok()?;
    v.is_finite().then(|| (v.clamp(0.0, 1.0) * 1000.0).round() as u16)
}

/// Parses a toast's XML. Pure (no I/O). `None` when it is not XML or its root is not `<toast>`; never panics. Entities are decoded.
/// The visual part is read from the `ToastGeneric` binding, or the first binding when there is none of that template.
pub fn parse_toast_xml(xml: &str) -> Option<ToastXml> {
    let doc = roxmltree::Document::parse(xml.trim_start_matches('\u{feff}')).ok()?;
    let root = doc.root_element();
    if !is(&root, "toast") {
        return None;
    }
    let mut out = ToastXml { launch: attr(root, "launch"), activation: attr(root, "activationType"), scenario: attr(root, "scenario"), ..ToastXml::default() };
    let bindings: Vec<_> = root.children().filter(|n| is(n, "visual")).flat_map(|v| v.children().filter(|n| is(n, "binding"))).collect();
    let binding = bindings.iter().find(|b| attr(**b, "template").eq_ignore_ascii_case("ToastGeneric")).or(bindings.first()).copied();
    if let Some(b) = binding {
        for n in b.descendants().filter(|n| n.is_element()) {
            if is(&n, "text") {
                let t = all_text(n);
                if attr(n, "placement").eq_ignore_ascii_case("attribution") {
                    out.attribution = t;
                } else {
                    out.texts.push(t);
                }
            } else if is(&n, "image") && out.images.len() < MAX_PARTS {
                out.images.push(Image { src: attr(n, "src"), placement: attr(n, "placement"), crop: attr(n, "hint-crop") });
            } else if is(&n, "progress") && out.progress.is_none() {
                let value = attr(n, "value");
                out.progress = Some(Progress { title: attr(n, "title"), permille: permille(&value), value, value_text: attr(n, "valueStringOverride"), status: attr(n, "status") });
            }
        }
    }
    for n in root.children().filter(|n| is(n, "actions")).flat_map(|a| a.children()) {
        if is(&n, "input") && out.inputs.len() < MAX_PARTS {
            out.inputs.push(Input { id: attr(n, "id"), kind: attr(n, "type"), placeholder: attr(n, "placeHolderContent") });
        } else if is(&n, "action") && out.actions.len() < MAX_PARTS {
            out.actions.push(Action { content: attr(n, "content"), arguments: attr(n, "arguments"), activation: attr(n, "activationType"), input_id: attr(n, "hint-inputId") });
        }
    }
    Some(out)
}

// ------------------------------------------------------------------ what a toast gains from the database

/// How a database row was found for a toast.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Matched {
    /// The database's `Id` is the listener's id (and the program and title agree).
    #[default]
    Id,
    /// Program, title, body and a time within [`MATCH_SECS`].
    Content,
}

/// What the database adds to a [`Toast`]. Empty strings are what the toast did not have.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Rich {
    /// The database's `Id` of the row.
    pub store_id: i64,
    pub matched: Matched,
    pub tag: String,
    pub group: String,
    /// The opening argument (`launch`).
    pub launch: String,
    pub activation: String,
    pub scenario: String,
    pub attribution: String,
    pub images: Vec<Image>,
    pub progress: Option<Progress>,
    pub inputs: Vec<Input>,
    pub actions: Vec<Action>,
    /// When it arrived, to the 100 ns: Windows ticks (100 ns since 1601), as [`super::unix_from_ticks`] takes them. 0 = not known.
    pub arrival_ticks: i64,
}

impl fmt::Debug for Rich {
    /// Ids and counts only: the texts, arguments and pictures are the user's.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Rich (row {}, by {:?}, {} images, {} inputs, {} actions, progress {})", self.store_id, self.matched, self.images.len(), self.inputs.len(), self.actions.len(), self.progress.is_some())
    }
}

/// One row of the database's `Notification` table, with its program's AppUserModelID.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Row {
    pub id: i64,
    pub app_id: String,
    pub tag: String,
    pub group: String,
    pub arrival_ticks: i64,
    pub payload: String,
}

impl fmt::Debug for Row {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Row #{} (payload {} bytes)", self.id, self.payload.len())
    }
}

/// The rows' XML, parsed once (`None` for a payload that is not a toast's).
pub fn parse_rows(rows: &[Row]) -> Vec<Option<ToastXml>> {
    rows.iter().map(|r| if r.payload.len() > MAX_PAYLOAD { None } else { parse_toast_xml(&r.payload) }).collect()
}

fn cut(s: &str, max: usize) -> String {
    s.chars().take(max).collect()
}

fn same_app(t: &Toast, r: &Row) -> bool {
    t.app_id.trim().is_empty() || t.app_id.trim().eq_ignore_ascii_case(r.app_id.trim())
}

/// The title as the listener makes it (the first text, trimmed, cut).
fn title_of(x: &ToastXml) -> String {
    cut(x.texts.first().map(|s| s.trim()).unwrap_or_default(), MAX_TITLE)
}

/// Whether the body of the toast is the one of the XML: the listener's body is the texts after the first, one per line; whether
/// Windows lists the attribution among them is not known, so both are accepted.
fn same_body(t: &Toast, x: &ToastXml) -> bool {
    let rest = x.texts.iter().skip(1).cloned().collect::<Vec<_>>();
    let plain = cut(&rest.join("\n"), MAX_BODY);
    let with_attr = cut(&rest.iter().cloned().chain((!x.attribution.is_empty()).then(|| x.attribution.clone())).collect::<Vec<_>>().join("\n"), MAX_BODY);
    let b = t.body.trim();
    b == plain.trim() || b == with_attr.trim()
}

/// The row whose `Id` is the toast's id, if its program and title agree with the toast's.
pub fn id_match(t: &Toast, rows: &[Row], xmls: &[Option<ToastXml>]) -> Option<usize> {
    rows.iter().zip(xmls).position(|(r, x)| r.id == i64::from(t.id) && same_app(t, r) && x.as_ref().is_some_and(|x| title_of(x) == t.title))
}

/// The row with the toast's program, title and body that arrived within [`MATCH_SECS`] of it (the nearest one), skipping `taken`.
pub fn content_match(t: &Toast, rows: &[Row], xmls: &[Option<ToastXml>], taken: &[bool]) -> Option<usize> {
    rows.iter()
        .zip(xmls)
        .enumerate()
        .filter(|(i, _)| !taken.get(*i).copied().unwrap_or(false))
        .filter_map(|(i, (r, x))| {
            let x = x.as_ref()?;
            if !same_app(t, r) || title_of(x) != t.title || !same_body(t, x) {
                return None;
            }
            // (a toast without a time, or a row without one, is matched on the rest)
            let gap = if t.created > 0 && r.arrival_ticks > 0 { (unix_from_ticks(r.arrival_ticks) - t.created).abs() } else { 0 };
            (gap <= MATCH_SECS).then_some((gap, i))
        })
        .min()
        .map(|(_, i)| i)
}

/// What [`enrich`] did, for the log and the probe.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Stats {
    pub rows: usize,
    pub by_id: usize,
    pub by_content: usize,
    pub unmatched: usize,
}

/// Gives each toast the database row that is the same notification (see the header for how). Pure. A toast with no row keeps
/// `rich: None`; no row is given to two toasts.
pub fn enrich(toasts: &mut [Toast], rows: &[Row]) -> Stats {
    let xmls = parse_rows(rows);
    let mut taken = vec![false; rows.len()];
    let mut stats = Stats { rows: rows.len(), ..Stats::default() };
    for t in toasts.iter_mut() {
        let by_id = id_match(t, rows, &xmls).filter(|&i| !taken[i]);
        let found = by_id.map(|i| (i, Matched::Id)).or_else(|| content_match(t, rows, &xmls, &taken).map(|i| (i, Matched::Content)));
        let Some((i, matched)) = found else {
            stats.unmatched += 1;
            continue;
        };
        taken[i] = true;
        match matched {
            Matched::Id => stats.by_id += 1,
            Matched::Content => stats.by_content += 1,
        }
        let (r, x) = (&rows[i], xmls[i].clone().unwrap_or_default());
        t.rich = Some(Box::new(Rich {
            store_id: r.id,
            matched,
            tag: r.tag.clone(),
            group: r.group.clone(),
            launch: x.launch,
            activation: x.activation,
            scenario: x.scenario,
            attribution: x.attribution,
            images: x.images,
            progress: x.progress,
            inputs: x.inputs,
            actions: x.actions,
            arrival_ticks: r.arrival_ticks,
        }));
    }
    stats
}

// ------------------------------------------------------------------ reading the database (Windows)

/// Why the database could not be read. SQLite's messages here are about the file and its schema, never about a notification.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StoreError {
    /// `winsqlite3.dll` (or one of its functions) is not there.
    NoLibrary,
    /// `%LOCALAPPDATA%` is not set.
    NoFolder,
    Open(i32, String),
    Query(i32, String),
}

impl fmt::Display for StoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            StoreError::NoLibrary => write!(f, "winsqlite3.dll is not available"),
            StoreError::NoFolder => write!(f, "no LOCALAPPDATA"),
            StoreError::Open(c, m) => write!(f, "open failed ({c}: {m})"),
            StoreError::Query(c, m) => write!(f, "query failed ({c}: {m})"),
        }
    }
}

/// What a reading found.
#[derive(Clone, Debug, Default)]
pub struct Rows {
    pub rows: Vec<Row>,
    /// The table has the `Type` column and only toasts were read; `false`: it has not, and every row was read.
    pub toast_only: bool,
}

mod sqlite {
    use std::ffi::{c_char, c_int, c_void};
    use std::sync::OnceLock;

    use windows::Win32::System::LibraryLoader::{GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW};
    use windows::core::{PCSTR, s, w};

    pub const OK: c_int = 0;
    pub const ROW: c_int = 100;
    pub const DONE: c_int = 101;
    pub const OPEN_READONLY: c_int = 0x0000_0001;
    pub const OPEN_URI: c_int = 0x0000_0040;

    pub type Db = *mut c_void;
    pub type Stmt = *mut c_void;

    /// The few functions of Windows' own SQLite this module calls. (`winsqlite3.dll` exports them as `__stdcall` on 32-bit
    /// Windows, which `extern "system"` is; on 64-bit there is one convention.)
    pub struct Api {
        pub open_v2: unsafe extern "system" fn(*const c_char, *mut Db, c_int, *const c_char) -> c_int,
        pub busy_timeout: unsafe extern "system" fn(Db, c_int) -> c_int,
        pub prepare_v2: unsafe extern "system" fn(Db, *const c_char, c_int, *mut Stmt, *mut *const c_char) -> c_int,
        pub step: unsafe extern "system" fn(Stmt) -> c_int,
        pub column_int64: unsafe extern "system" fn(Stmt, c_int) -> i64,
        pub column_text: unsafe extern "system" fn(Stmt, c_int) -> *const u8,
        pub column_blob: unsafe extern "system" fn(Stmt, c_int) -> *const c_void,
        pub column_bytes: unsafe extern "system" fn(Stmt, c_int) -> c_int,
        pub finalize: unsafe extern "system" fn(Stmt) -> c_int,
        pub close_v2: unsafe extern "system" fn(Db) -> c_int,
        pub errmsg: unsafe extern "system" fn(Db) -> *const c_char,
    }

    unsafe fn sym<T: Copy>(m: windows::Win32::Foundation::HMODULE, name: PCSTR) -> Option<T> {
        // SAFETY: `T` is always an `extern "system"` function pointer (same size as FARPROC's), with the signature SQLite documents
        let f = unsafe { GetProcAddress(m, name) }?;
        Some(unsafe { std::mem::transmute_copy(&f) })
    }

    /// The library, loaded from System32 only (never from the program's folder or the current one) the first time, and kept.
    pub fn api() -> Option<&'static Api> {
        static API: OnceLock<Option<Api>> = OnceLock::new();
        API.get_or_init(|| unsafe {
            let m = LoadLibraryExW(w!("winsqlite3.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32).ok()?;
            Some(Api {
                open_v2: sym(m, s!("sqlite3_open_v2"))?,
                busy_timeout: sym(m, s!("sqlite3_busy_timeout"))?,
                prepare_v2: sym(m, s!("sqlite3_prepare_v2"))?,
                step: sym(m, s!("sqlite3_step"))?,
                column_int64: sym(m, s!("sqlite3_column_int64"))?,
                column_text: sym(m, s!("sqlite3_column_text"))?,
                column_blob: sym(m, s!("sqlite3_column_blob"))?,
                column_bytes: sym(m, s!("sqlite3_column_bytes"))?,
                finalize: sym(m, s!("sqlite3_finalize"))?,
                close_v2: sym(m, s!("sqlite3_close_v2"))?,
                errmsg: sym(m, s!("sqlite3_errmsg"))?,
            })
        })
        .as_ref()
    }
}

/// An open connection; closed when dropped.
struct Conn {
    api: &'static sqlite::Api,
    db: sqlite::Db,
}

impl Drop for Conn {
    fn drop(&mut self) {
        // SAFETY: `db` came from a successful open and is closed once
        unsafe { (self.api.close_v2)(self.db) };
    }
}

impl Conn {
    fn errmsg(&self) -> String {
        // SAFETY: SQLite's message of the connection, valid until the next call on it; copied at once
        let p = unsafe { (self.api.errmsg)(self.db) };
        if p.is_null() { String::new() } else { unsafe { std::ffi::CStr::from_ptr(p) }.to_string_lossy().into_owned() }
    }
}

/// A prepared statement; finalized when dropped.
struct Stmt<'c> {
    conn: &'c Conn,
    stmt: sqlite::Stmt,
}

impl Drop for Stmt<'_> {
    fn drop(&mut self) {
        // SAFETY: `stmt` came from a successful prepare and is finalized once, before its connection is closed
        unsafe { (self.conn.api.finalize)(self.stmt) };
    }
}

impl Stmt<'_> {
    fn int64(&self, col: i32) -> i64 {
        unsafe { (self.conn.api.column_int64)(self.stmt, col) }
    }

    /// A column's bytes (TEXT or BLOB), copied out; empty for NULL.
    fn bytes(&self, col: i32, blob: bool) -> Vec<u8> {
        // SAFETY: as SQLite documents it: the pointer first, then the size, both valid until the next step; copied at once
        unsafe {
            let p: *const u8 = if blob { (self.conn.api.column_blob)(self.stmt, col).cast() } else { (self.conn.api.column_text)(self.stmt, col) };
            let n = (self.conn.api.column_bytes)(self.stmt, col);
            if p.is_null() || n <= 0 { Vec::new() } else { std::slice::from_raw_parts(p, n as usize).to_vec() }
        }
    }

    fn text(&self, col: i32) -> String {
        String::from_utf8_lossy(&self.bytes(col, false)).into_owned()
    }
}

/// The database's path as an SQLite URI that opens it read-only. `%`, `?`, `#` and spaces of the path are escaped (they mean
/// something in a URI); other characters, accented ones included, go as their UTF-8.
pub fn uri_of(path: &str) -> String {
    let mut out = String::from("file:///");
    for c in path.chars() {
        match c {
            '\\' => out.push('/'),
            '%' => out.push_str("%25"),
            '?' => out.push_str("%3f"),
            '#' => out.push_str("%23"),
            ' ' => out.push_str("%20"),
            c => out.push(c),
        }
    }
    out.push_str("?mode=ro");
    out
}

// (the newest 400, none above `MAX_PAYLOAD` (262144): a program's flood or a huge toast costs the reader nothing)
const QUERY_TOASTS: &str = "SELECT n.Id, h.PrimaryId, n.Tag, n.\"Group\", n.ArrivalTime, n.Payload FROM Notification n LEFT JOIN NotificationHandler h ON h.RecordId = n.HandlerId WHERE n.Type = 'toast' AND (n.Payload IS NULL OR length(n.Payload) <= 262144) ORDER BY n.Id DESC LIMIT 400";
const QUERY_ALL: &str = "SELECT n.Id, h.PrimaryId, n.Tag, n.\"Group\", n.ArrivalTime, n.Payload FROM Notification n LEFT JOIN NotificationHandler h ON h.RecordId = n.HandlerId WHERE (n.Payload IS NULL OR length(n.Payload) <= 262144) ORDER BY n.Id DESC LIMIT 400";

/// Reads the `Notification` table once, read-only. Blocks for as long as SQLite takes (a few ms; at most [`BUSY_MS`] waiting for
/// Windows' writer): call it on a worker thread.
pub fn read_rows() -> Result<Rows, StoreError> {
    let api = sqlite::api().ok_or(StoreError::NoLibrary)?;
    let dir = super::hint::notifications_dir().ok_or(StoreError::NoFolder)?;
    let uri = uri_of(&dir.join("wpndatabase.db").to_string_lossy());
    let c_uri = std::ffi::CString::new(uri).map_err(|_| StoreError::NoFolder)?;
    let mut db: sqlite::Db = std::ptr::null_mut();
    // SAFETY: a NUL-terminated URI; `db` is set even on failure (and must then be closed too)
    let rc = unsafe { (api.open_v2)(c_uri.as_ptr(), &mut db, sqlite::OPEN_READONLY | sqlite::OPEN_URI, std::ptr::null()) };
    if db.is_null() {
        return Err(StoreError::Open(rc, String::new()));
    }
    let conn = Conn { api, db };
    if rc != sqlite::OK {
        return Err(StoreError::Open(rc, conn.errmsg()));
    }
    unsafe { (api.busy_timeout)(conn.db, BUSY_MS) };
    // (the `Type` column was seen on the runner's Windows; a version without it is read whole, and non-toasts do not parse as toasts)
    let (stmt, toast_only) = match prepare(&conn, QUERY_TOASTS) {
        Ok(s) => (s, true),
        Err(_) => (prepare(&conn, QUERY_ALL)?, false),
    };
    let mut rows = Vec::new();
    loop {
        let rc = unsafe { (api.step)(stmt.stmt) };
        match rc {
            sqlite::ROW => rows.push(Row {
                id: stmt.int64(0),
                app_id: stmt.text(1),
                tag: stmt.text(2),
                group: stmt.text(3),
                arrival_ticks: stmt.int64(4),
                payload: String::from_utf8_lossy(&stmt.bytes(5, true)).into_owned(),
            }),
            sqlite::DONE => break,
            _ => return Err(StoreError::Query(rc, conn.errmsg())),
        }
    }
    Ok(Rows { rows, toast_only })
}

fn prepare<'c>(conn: &'c Conn, sql: &str) -> Result<Stmt<'c>, StoreError> {
    let c_sql = std::ffi::CString::new(sql).map_err(|_| StoreError::Query(-1, String::new()))?;
    let mut stmt: sqlite::Stmt = std::ptr::null_mut();
    // SAFETY: a NUL-terminated statement on an open connection
    let rc = unsafe { (conn.api.prepare_v2)(conn.db, c_sql.as_ptr(), -1, &mut stmt, std::ptr::null_mut()) };
    if rc != sqlite::OK || stmt.is_null() {
        if !stmt.is_null() {
            drop(Stmt { conn, stmt });
        }
        return Err(StoreError::Query(rc, conn.errmsg()));
    }
    Ok(Stmt { conn, stmt })
}

/// Whether the database is read at all ([`STORE_ENV`]).
pub fn enabled(env: Option<&str>) -> bool {
    !env.is_some_and(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "0" | "false" | "no" | "off"))
}

/// The listener's reading, enriched from the database when it can be read. A failure leaves the toasts as they were and is logged
/// once per kind of failure while the program runs (no text of a notification).
pub fn enrich_from_disk(toasts: &mut [Toast]) {
    use std::sync::atomic::{AtomicBool, Ordering};
    static WARNED: AtomicBool = AtomicBool::new(false);
    static TOLD: AtomicBool = AtomicBool::new(false);
    if toasts.is_empty() || !enabled(std::env::var(STORE_ENV).ok().as_deref()) {
        return;
    }
    match read_rows() {
        Ok(r) => {
            let s = enrich(toasts, &r.rows);
            if !TOLD.swap(true, Ordering::Relaxed) {
                log::info!("notifications: database read: {} rows (toasts only: {}), {} by id, {} by content, {} without a row", s.rows, r.toast_only, s.by_id, s.by_content, s.unmatched);
            }
        }
        Err(e) => {
            if !WARNED.swap(true, Ordering::Relaxed) {
                log::warn!("notifications: the database cannot be read, plain texts only: {e}");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const IMG: &str = "file:///C:/a/_temp/foto.png";

    fn rich_xml() -> String {
        format!(
            r#"<toast launch="conversa=42&amp;mensagem=7" activationType="foreground">
  <visual><binding template="ToastGeneric">
    <text>Ana Souza</text><text>Segue a foto do carro</text><text placement="attribution">via Teste</text>
    <image placement="appLogoOverride" hint-crop="circle" src="{IMG}"/>
    <image placement="hero" src="{IMG}"/>
    <image src="{IMG}"/>
  </binding></visual>
  <actions>
    <input id="resposta" type="text" placeHolderContent="Responder"/>
    <action content="Enviar" arguments="acao=responder" activationType="background" hint-inputId="resposta"/>
    <action content="Abrir site" arguments="https://example.com/x" activationType="protocol"/>
    <action content="Arquivar" arguments="acao=arquivar" activationType="background"/>
  </actions>
</toast>"#
        )
    }

    const SAME_TAG: &str = r#"<toast launch="conversa=42&amp;mensagem=8"><visual><binding template="ToastGeneric"><text>Ana Souza</text><text>Mesma tag, texto novo</text></binding></visual></toast>"#;
    const PROGRESS: &str = r#"<toast><visual><binding template="ToastGeneric"><text>Baixando</text><progress title="arquivo.zip" value="0.4" valueStringOverride="40%" status="Baixando..."/></binding></visual></toast>"#;
    const REMINDER: &str = r#"<toast scenario="reminder"><visual><binding template="ToastGeneric"><text>Reuniao</text><text>Em 5 minutos</text></binding></visual><actions><action activationType="system" arguments="snooze" content=""/><action activationType="system" arguments="dismiss" content=""/></actions></toast>"#;

    #[test]
    fn the_rich_toast_gives_everything() {
        let x = parse_toast_xml(&rich_xml()).expect("parses");
        assert_eq!(x.launch, "conversa=42&mensagem=7", "the entity is decoded");
        assert_eq!(x.activation, "foreground");
        assert_eq!(x.scenario, "");
        assert_eq!(x.texts, ["Ana Souza", "Segue a foto do carro"]);
        assert_eq!(x.attribution, "via Teste");
        assert_eq!(x.images.len(), 3);
        assert_eq!((x.images[0].placement.as_str(), x.images[0].crop.as_str(), x.images[0].src.as_str()), ("appLogoOverride", "circle", IMG));
        assert_eq!(x.images[1].placement, "hero");
        assert_eq!(x.images[2].placement, "", "inline");
        assert_eq!(x.inputs.len(), 1);
        assert_eq!((x.inputs[0].id.as_str(), x.inputs[0].kind.as_str(), x.inputs[0].placeholder.as_str()), ("resposta", "text", "Responder"));
        assert_eq!(x.actions.len(), 3);
        assert_eq!(x.actions[0].input_id, "resposta");
        assert_eq!(x.actions[0].activation, "background");
        assert_eq!((x.actions[1].content.as_str(), x.actions[1].arguments.as_str(), x.actions[1].activation.as_str()), ("Abrir site", "https://example.com/x", "protocol"));
        assert!(x.progress.is_none());
    }

    #[test]
    fn the_replacement_with_the_same_tag_and_the_progress_and_the_reminder() {
        let x = parse_toast_xml(SAME_TAG).unwrap();
        assert_eq!(x.launch, "conversa=42&mensagem=8");
        assert_eq!(x.texts, ["Ana Souza", "Mesma tag, texto novo"]);
        assert!(x.images.is_empty() && x.actions.is_empty());

        let p = parse_toast_xml(PROGRESS).unwrap().progress.expect("a progress bar");
        assert_eq!((p.title.as_str(), p.value.as_str(), p.value_text.as_str(), p.status.as_str()), ("arquivo.zip", "0.4", "40%", "Baixando..."));
        assert_eq!(p.permille, Some(400));

        let r = parse_toast_xml(REMINDER).unwrap();
        assert_eq!(r.scenario, "reminder");
        assert_eq!(r.actions.iter().map(|a| (a.activation.as_str(), a.arguments.as_str(), a.content.as_str())).collect::<Vec<_>>(), [("system", "snooze", ""), ("system", "dismiss", "")]);
    }

    #[test]
    fn what_is_not_a_toast_is_none_and_never_panics() {
        for bad in ["", "   ", "<toast>", "<toast><visual></toast>", "não é xml", "<tile/>", "<toast attr=\"x></toast>", "<!DOCTYPE toast [<!ENTITY a \"b\">]><toast>&a;</toast>"] {
            assert!(parse_toast_xml(bad).is_none(), "{bad:?}");
        }
        assert_eq!(parse_toast_xml("<toast/>"), Some(ToastXml::default()), "an empty toast is a toast with nothing");
        assert!(parse_toast_xml("\u{feff}<toast/>").is_some(), "a byte-order mark is skipped");
    }

    #[test]
    fn entities_are_decoded() {
        let x = parse_toast_xml(r#"<toast launch="a=1&amp;b=&quot;2&quot;"><visual><binding template="ToastGeneric"><text>Tom &amp; Jerry &lt;3 &#233;&#x00E7;</text></binding></visual></toast>"#).unwrap();
        assert_eq!(x.launch, "a=1&b=\"2\"");
        assert_eq!(x.texts, ["Tom & Jerry <3 éç"]);
    }

    #[test]
    fn the_progress_value_is_read_as_thousandths_only_when_it_is_a_number() {
        assert_eq!(permille("0.4"), Some(400));
        assert_eq!(permille("1.5"), Some(1000));
        assert_eq!(permille("-1"), Some(0));
        assert_eq!(permille("indeterminate"), None);
        assert_eq!(permille("{progressValue}"), None);
        assert_eq!(permille("NaN"), None);
    }

    #[test]
    fn the_uri_is_read_only_and_escaped() {
        assert_eq!(uri_of(r"C:\Users\Zé Silva\AppData\Local\Microsoft\Windows\Notifications\wpndatabase.db"), "file:///C:/Users/Zé%20Silva/AppData/Local/Microsoft/Windows/Notifications/wpndatabase.db?mode=ro");
        assert_eq!(uri_of(r"C:\a%b?c#d"), "file:///C:/a%25b%3fc%23d?mode=ro");
        assert!(enabled(None) && enabled(Some("1")) && !enabled(Some(" OFF ")) && !enabled(Some("0")));
    }

    const T0: i64 = 1_800_000_000;

    fn ticks(unix: i64) -> i64 {
        (unix + 11_644_473_600) * 10_000_000 + 1_234_567
    }

    fn row(id: i64, app: &str, unix: i64, payload: &str) -> Row {
        Row { id, app_id: app.into(), tag: format!("t{id}"), group: "g".into(), arrival_ticks: ticks(unix), payload: payload.into() }
    }

    fn toast(id: u32, app: &str, title: &str, body: &str, created: i64) -> Toast {
        Toast { id, app_id: app.into(), app: "App".into(), title: title.into(), body: body.into(), created, ..Toast::default() }
    }

    #[test]
    fn a_row_with_the_same_id_program_and_title_is_taken_by_id() {
        let rows = [row(7, "ps", T0, &rich_xml()), row(8, "ps", T0, SAME_TAG)];
        let mut list = [toast(7, "PS", "Ana Souza", "Segue a foto do carro", T0)];
        let s = enrich(&mut list, &rows);
        assert_eq!(s, Stats { rows: 2, by_id: 1, by_content: 0, unmatched: 0 });
        let r = list[0].rich.as_ref().unwrap();
        assert_eq!((r.store_id, r.matched, r.tag.as_str(), r.images.len(), r.actions.len()), (7, Matched::Id, "t7", 3, 3));
        assert_eq!(r.launch, "conversa=42&mensagem=7");
        assert_eq!(unix_from_ticks(r.arrival_ticks), T0);
    }

    #[test]
    fn without_the_same_id_the_content_and_time_decide() {
        let rows = [row(2, "ps", T0 - 60, SAME_TAG), row(3, "ps", T0, SAME_TAG), row(4, "other", T0, SAME_TAG)];
        // the listener's id is another number; the body may carry the attribution or not
        let mut list = [toast(900, "ps", "Ana Souza", "Mesma tag, texto novo", T0 + 1)];
        assert_eq!(enrich(&mut list, &rows).by_content, 1);
        let r = list[0].rich.as_ref().unwrap();
        assert_eq!((r.store_id, r.matched), (3, Matched::Content), "the row that arrived within 2 s, of the same program");

        let rows = [row(5, "ps", T0, &rich_xml())];
        let mut list = [toast(1, "ps", "Ana Souza", "Segue a foto do carro\nvia Teste", T0)];
        assert_eq!(enrich(&mut list, &rows).by_content, 1, "the attribution among the listener's texts");
    }

    #[test]
    fn nothing_is_taken_when_program_text_or_time_differ() {
        let rows = [row(7, "ps", T0, SAME_TAG)];
        for t in [
            toast(7, "other", "Ana Souza", "Mesma tag, texto novo", T0),
            toast(7, "ps", "Outro título", "Mesma tag, texto novo", T0),
            toast(1, "ps", "Ana Souza", "Outro texto", T0),
            toast(1, "ps", "Ana Souza", "Mesma tag, texto novo", T0 + 10),
        ] {
            let mut list = [t];
            assert_eq!(enrich(&mut list, &rows).unmatched, 1);
            assert!(list[0].rich.is_none());
        }
        // a row is never given to two toasts; a payload that is not XML is never matched
        let mut list = [toast(9, "ps", "Ana Souza", "Mesma tag, texto novo", T0), toast(10, "ps", "Ana Souza", "Mesma tag, texto novo", T0)];
        assert_eq!(enrich(&mut list, &rows), Stats { rows: 1, by_id: 0, by_content: 1, unmatched: 1 });
        let mut list = [toast(7, "ps", "", "", 0)];
        assert_eq!(enrich(&mut list, &[row(7, "ps", T0, "<<<")]).unmatched, 1);
    }

    #[test]
    fn the_rich_part_never_shows_its_texts_in_debug_output() {
        let rows = [row(7, "ps", T0, &rich_xml())];
        let mut list = [toast(7, "ps", "Ana Souza", "Segue a foto do carro", T0)];
        enrich(&mut list, &rows);
        let shown = format!("{:?} {:?} {:?} {:?}", list[0], list[0].rich, rows[0], parse_toast_xml(&rich_xml()));
        for secret in ["Ana", "Segue", "conversa", "Enviar", "foto.png", "Responder"] {
            assert!(!shown.contains(secret), "{shown}");
        }
    }
}
