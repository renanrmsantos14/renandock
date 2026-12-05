//! The Start panel's home, drawn: the search field (a pill at the top), the SECTIONS stacked under it in the order of the screen (the
//! strip of the most used apps and the quick folders, which are slots the next tasks fill; "Önerilenler", the documents opened most
//! recently) and the bottom row (the account picture and name at the left, the gear and four power buttons at the right). A child module
//! of `start.rs`: it draws that view's own state and shares its private parts. The numbers are `rf_win::dock::startpage`, the choice of
//! the recommended entries is `rf_win::dock::startrecent`, the account picture is `rf_win::dock::startuser`; none of them is repeated
//! here.
//!
//! WHAT IT COSTS. Nothing runs while the panel is hidden. An opening reads the recent-file shortcuts and (once for each size) the
//! account picture on worker threads and builds at most 6 recommended entries. There is no list of apps and no grid to build.

use std::time::{SystemTime, UNIX_EPOCH};

use rf_win::dock::clock;
use rf_win::dock::startrecent::{self, Pick, Source, When};
use rf_win::dock::startused;
use rf_win::known::KnownFolder;
use rf_win::toasts::{self, Ago};

use super::*;
use crate::dock::cc_model::Words;

/// Where the app menu opens for the keyboard on tile `index` of the strip of the most used apps, in the panel's coordinates: under the
/// tile's middle.
pub(super) fn used_menu_point(index: usize) -> Point<Pixels> {
    let tile_w = (page::PANEL_W - 2.0 * PAD) / page::USED_COLS as f32;
    point(px(PAD + (index as f32 + 0.5) * tile_w), px(page::TOP_PAD + page::SEARCH_H + page::SECTION_GAP + page::HEAD_H + page::USED_TILE_H))
}

/// Reads what the strip of the most used apps shows: the use counts of `quick_search` (the apps opened from the panel, the search and
/// the dock), "All apps" and the dock's pins, put in order by `startused::rank`. Blocks (the file, the shell's list of apps on the first
/// reading, the known folders): a worker thread.
fn read_used() -> Vec<AppEntry> {
    let apps = quick_search::apps();
    let dock = startused::dock_ids(&crate::dock::own_pins::effective_pins(), &apps);
    startused::rank(&quick_search::app_usage(), &apps, &dock).into_iter().filter_map(|id| apps.iter().find(|a| a.id == id).cloned()).collect()
}

/// The quick folders, in the order of the chips.
const QUICK_FOLDERS: [KnownFolder; 4] = [KnownFolder::Downloads, KnownFolder::Documents, KnownFolder::Desktop, KnownFolder::Pictures];

/// A quick folder as the home draws it: which of the known folders it is and where it is on this PC.
#[derive(Clone)]
pub(super) struct FolderEntry {
    pub kind: KnownFolder,
    pub path: PathBuf,
}

/// The chip's text: the folder's name in the app's language (the Turkish texts are the keys of the translation table).
fn folder_label(kind: KnownFolder) -> &'static str {
    match kind {
        KnownFolder::Downloads => t!("İndirilenler"),
        KnownFolder::Documents => t!("Belgeler"),
        KnownFolder::Desktop => t!("Masaüstü"),
        KnownFolder::Pictures => t!("Resimler"),
        // (not a quick folder: the chips are `QUICK_FOLDERS`)
        other => other.title(),
    }
}

/// Where the quick folders are now (the shell's known folders, `rf_win::known`), those that exist only: a folder that was removed or
/// moved to a drive that is gone has no chip. Blocks (the shell, the disk): a worker thread.
fn read_folders() -> Vec<FolderEntry> {
    QUICK_FOLDERS.iter().filter_map(|&kind| kind.path().filter(|p| p.is_dir()).map(|path| FolderEntry { kind, path })).collect()
}

/// The account picture's size on the screen.
const AVATAR: f32 = 28.0;

/// A recommended entry as the panel draws it: what it opens and its second line, worked out when the reading came.
#[derive(Clone)]
pub(super) struct RecEntry {
    pub pick: Pick,
    pub line: SharedString,
}

/// The picture cache's key of a recommended document.
pub(super) fn rec_key(path: &std::path::Path) -> String {
    format!("rec:{}", path.to_string_lossy().to_lowercase())
}

/// Whether a picture stays in the cache when the panel is hidden: the apps' own pictures, and the pictures of the entries that are
/// recommended now (the next opening shows them at once). The pictures of documents that were recommended before are let go, so that
/// the cache does not grow with every document the user has opened over weeks.
pub(super) fn keep_icon_on_hide(key: &str, now_recommended: &std::collections::HashSet<String>) -> bool {
    key.starts_with("app:") || now_recommended.contains(key)
}

/// The device pixels the account picture is asked for at.
pub(super) fn avatar_px(scale: f32) -> u32 {
    (AVATAR * scale.max(1.0)).ceil() as u32
}

/// The second line of a recommended entry: how long ago a document was opened ("5 dk önce", "dün", the date), "Son eklenen" for an
/// app. `date` is the date already written in the user's own format.
pub(super) fn rec_line(when: When, date: &str, w: Words) -> String {
    let tr = w.tr;
    match when {
        When::Added => tr("Son eklenen").to_string(),
        When::Ago(Ago::Now) => tr("Az önce").to_string(),
        When::Ago(Ago::Minutes(n)) => format!("{n} {} {}", tr("dk"), tr("önce")),
        When::Ago(Ago::Hours(n)) => format!("{n} {} {}", tr("sa"), tr("önce")),
        When::Ago(Ago::Yesterday) => tr("dün").to_string(),
        When::Ago(Ago::Date) => date.to_string(),
    }
}

/// Reads the recent documents and chooses the entries: the newest first, each once, only those still there. Each comes with its date
/// written in the user's format (for an old one). Blocks (the disk, the shell thread): a worker thread.
fn read_recs() -> Vec<(Pick, String)> {
    let now_ms = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64);
    let picks = startrecent::choose(startrecent::recent_candidates(), now_ms, startrecent::LIMIT, |ms| toasts::local_day(ms.div_euclid(1000)), startrecent::still_there);
    if picks.is_empty() {
        return Vec::new();
    }
    let f = clock::system_formats();
    picks
        .into_iter()
        .map(|p| {
            let date = toasts::local_clock(p.at_ms.div_euclid(1000)).map(|t| clock::format_pattern(&f.date, &t, &f.am, &f.pm)).unwrap_or_default();
            (p, date)
        })
        .collect()
}

fn heading(text: &'static str, color: Hsla) -> Div {
    div().text_size(px(14.)).font_weight(FontWeight::SEMIBOLD).text_color(color).child(text)
}

impl StartView {
    // ------------------------------------------------------------------ "Önerilenler": reading and using

    /// When the panel is hidden: the pictures that stay in the cache (see [`keep_icon_on_hide`]).
    pub(super) fn trim_icons_on_hide(&mut self) {
        let now: std::collections::HashSet<String> = self.recs.iter().filter_map(|e| if let Source::File(p) = &e.pick.source { Some(rec_key(p)) } else { None }).collect();
        self.icons.retain(|k| keep_icon_on_hide(k, &now));
    }

    /// Starts reading the recommended entries for this opening (the setting is read now). The entries of the last opening are put away
    /// first: a file that was deleted since must not be shown, not even for the moment the reading takes.
    pub(super) fn load_recs(&mut self, cx: &mut Context<Self>) {
        self.recs_wanted = cx.global::<Settings>().dock_start_recommended;
        self.recs.clear();
        self._recs_task = None;
        if !self.recs_wanted {
            self.recs_loaded = true;
            return;
        }
        self.recs_loaded = false;
        let work = cx.background_spawn(async move { read_recs() });
        self._recs_task = Some(cx.spawn(async move |this, cx| {
            let read = work.await;
            let _ = this.update(cx, |me, cx| {
                if !me.shown {
                    return;
                }
                let words = Words::current();
                me.recs = read.into_iter().map(|(pick, date)| RecEntry { line: rec_line(pick.when, &date, words).into(), pick }).collect();
                me.recs_loaded = true;
                me.refit(cx);
                cx.notify();
            });
        }));
    }

    /// Starts reading the apps of the strip for this opening. The last opening's apps stay on the screen until the reading comes (an
    /// app that was uninstalled since goes then); the window is placed again if the strip changed its height.
    pub(super) fn load_used(&mut self, cx: &mut Context<Self>) {
        let work = cx.background_spawn(async move { read_used() });
        self._used_task = Some(cx.spawn(async move |this, cx| {
            let read = work.await;
            let _ = this.update(cx, |me, cx| {
                if !me.shown {
                    return;
                }
                me.used = read;
                me.refit(cx);
                cx.notify();
            });
        }));
    }

    /// Starts reading the quick folders for this opening; the chips of the last opening stay until the reading comes.
    pub(super) fn load_folders(&mut self, cx: &mut Context<Self>) {
        let work = cx.background_spawn(async move { read_folders() });
        self._folders_task = Some(cx.spawn(async move |this, cx| {
            let read = work.await;
            let _ = this.update(cx, |me, cx| {
                if !me.shown {
                    return;
                }
                me.folders = read;
                me.refit(cx);
                cx.notify();
            });
        }));
    }

    /// The height the content needs now (`startpage::home_height`), or the full height while something is typed (the results need the
    /// room). The window is given it by `panel::start_height`, which also holds it to the room above the island.
    pub fn content_height(&self) -> f32 {
        if !self.query.trim().is_empty() {
            return page::PANEL_MAX_H;
        }
        page::home_height(self.used.len(), !self.folders.is_empty(), self.rec_shown().div_ceil(page::REC_COLS), self.notice.is_some())
    }

    /// Places the window again when the content's height is no longer the one it was given. Not while the panel is hidden.
    pub(super) fn refit(&mut self, cx: &mut Context<Self>) {
        if !self.shown {
            return;
        }
        let h = crate::dock::panel::start_height(self.content_height(), cx);
        if (h - self.sized_h).abs() > 0.5 {
            self.sized_h = h;
            crate::dock::panel::relayout_sized(PanelId::START, (PANEL_W, h), cx);
        }
    }

    /// How many recommended entries are on the screen.
    pub(super) fn rec_shown(&self) -> usize {
        if self.recs_wanted && self.recs_loaded { self.recs.len().min(page::REC_MAX) } else { 0 }
    }

    /// How many things each section of the home has, for the keyboard (`startpage::Counts`).
    pub(super) fn home_counts(&self) -> page::Counts {
        page::Counts { used: self.used.len().min(page::USED_COLS), folders: self.folders.len().min(page::FOLDER_COLS), recs: self.rec_shown() }
    }

    /// Enter or a click on a thing of a strip: an app of the most used (opens it, or shows its folder with Ctrl), or a quick folder
    /// (opens it in renandock; Ctrl makes no difference).
    pub(super) fn activate_slot(&mut self, spot: Spot, how: How, cx: &mut Context<Self>) {
        match spot {
            Spot { zone: page::Zone::Used, index } => {
                if let Some(app) = self.used.get(index).cloned() {
                    self.activate_app(app, how, cx);
                }
            }
            Spot { zone: page::Zone::Folders, index } => self.open_quick_folder(index, cx),
            _ => {}
        }
    }

    /// A quick folder was chosen: renandock shows it (a new tab in the one that runs, or it starts) and the panel closes.
    pub(super) fn open_quick_folder(&mut self, index: usize, cx: &mut Context<Self>) {
        if !self.live() {
            return;
        }
        let Some(folder) = self.folders.get(index) else { return };
        let path = folder.path.to_string_lossy().into_owned();
        Self::let_it_come_forward();
        crate::dock::actions::run_renandock(vec![path]);
        self.finish(cx);
    }

    /// Enter, Ctrl+Enter or a click on a recommended entry: open the document, or show it in its folder.
    pub(super) fn activate_rec(&mut self, j: usize, how: How, cx: &mut Context<Self>) {
        if !self.live() {
            return;
        }
        let Some(entry) = self.recs.get(j).cloned() else { return };
        match (entry.pick.source, how) {
            (Source::File(path), How::Open) => {
                Self::open_in_shell(path);
                self.finish(cx);
            }
            (Source::File(path), How::ShowInFolder) => self.show_app_location(path, cx),
            (Source::App(id), how) => self.activate_app(AppEntry { id, name: entry.pick.name }, how, cx),
        }
    }

    /// "Mais ›": the folder of Windows' recent items (`startrecent::recent_dir`) in renandock, and the panel closes. Nothing when the
    /// folder is not known (no `%APPDATA%`).
    fn open_recent_folder(&mut self, cx: &mut Context<Self>) {
        if !self.live() {
            return;
        }
        let Some(dir) = startrecent::recent_dir() else { return };
        Self::let_it_come_forward();
        crate::dock::actions::run_renandock(vec![dir.to_string_lossy().into_owned()]);
        self.finish(cx);
    }

    // ------------------------------------------------------------------ the search field

    /// The search field at the top of the panel: a pill, 44 px high, with the keyboard in it. (While the island's glass has grown into
    /// the panel the field stands in the island's row instead and this room holds the header: `start_row.rs`.)
    pub(super) fn render_search_field(&mut self, pal: Palette) -> impl IntoElement {
        let pill = h_flex()
            .h(px(page::SEARCH_H))
            .w_full()
            .px(px(14.))
            .gap_2()
            .items_center()
            .rounded(px(page::SEARCH_RADIUS))
            .bg(pal.field_fill().hsla())
            .border_1()
            .border_color(pal.separator().hsla())
            .child(Icon::new(L::Search).size(px(16.)).text_color(pal.text_secondary().hsla()))
            .child(div().flex_1().min_w_0().text_size(px(14.)).child(crate::text_menu::input(&self.input).appearance(false)));
        div().flex_shrink_0().px(px(page::SIDE_PAD)).pt(px(page::TOP_PAD)).child(pill)
    }

    // ------------------------------------------------------------------ the home

    /// The strip of the most used apps: the heading with its quiet note at the right, then one row of `page::USED_COLS` equal tiles (the
    /// app's picture, its name under it, cut with an ellipsis when it is long). Before any app was used, one line of text instead.
    fn render_used(&mut self, pal: Palette, theme: ThemePalette, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (text, secondary) = (pal.text().hsla(), pal.text_secondary().hsla());
        let note = div().text_size(px(11.)).text_color(secondary).child(t!("kendiliğinden öğrenir"));
        let head = h_flex().h(px(page::HEAD_H)).items_center().justify_between().child(heading(t!("En çok kullanılanlar"), text)).child(note);
        let apps: Vec<AppEntry> = self.used.iter().take(page::USED_COLS).cloned().collect();
        let body = if apps.is_empty() {
            div().h(px(page::USED_EMPTY_H)).w_full().flex().items_center().text_size(px(13.)).text_color(secondary).truncate().child(t!("En çok kullandığınız uygulamalar burada görünür.")).into_any_element()
        } else {
            let (hover, sel_fill, accent) = (pal.hover_fill().hsla(), theme.selection, theme.accent);
            let mut row = h_flex().w_full().h(px(page::USED_TILE_H));
            for (i, app) in apps.iter().enumerate() {
                let selected = self.spot == Some(Spot::used(i));
                let icon = self.app_picture(app, page::USED_ICON, pal, cx);
                let (click_app, menu_app) = (app.clone(), app.clone());
                row = row.child(
                    v_flex()
                        .id(("used", i))
                        .flex_1()
                        .min_w_0()
                        .h(px(page::USED_TILE_H))
                        .px(px(2.))
                        .gap(px(6.))
                        .items_center()
                        .justify_center()
                        .rounded(px(10.))
                        .border_1()
                        .border_color(if selected { accent } else { gpui_kit::transparent_black() })
                        .cursor_pointer()
                        .when(selected, |d| d.bg(sel_fill))
                        .when(!selected, |d| d.hover(move |s| s.bg(hover)))
                        .child(div().size(px(page::USED_ICON)).flex_shrink_0().flex().items_center().justify_center().child(icon))
                        .child(div().w_full().text_size(px(11.)).text_center().truncate().child(SharedString::from(app.name.clone())))
                        .on_click(cx.listener(move |this, ev: &ClickEvent, _, cx| {
                            if this.click_allowed() {
                                this.activate_app(click_app.clone(), if ev.modifiers().control { How::ShowInFolder } else { How::Open }, cx)
                            }
                        }))
                        .on_mouse_down(MouseButton::Right, cx.listener(move |this, ev: &MouseDownEvent, _, cx| this.open_menu(menu_app.clone(), ev.position, cx))),
                );
            }
            // (fewer than eight apps: the empty places keep the tiles as wide as in a full row)
            for _ in apps.len()..page::USED_COLS {
                row = row.child(div().flex_1().min_w_0());
            }
            row.into_any_element()
        };
        Some(v_flex().w_full().flex_shrink_0().child(head).child(body).into_any_element())
    }

    /// The quick folders: the heading, then one row of chips (an amber folder and the name), `page::FOLDER_COLS` at most. Nothing
    /// while no folder exists (`Spot::folder(i)` is the keyboard cursor).
    fn render_folders(&mut self, pal: Palette, theme: ThemePalette, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.folders.is_empty() {
            return None;
        }
        let text = pal.text().hsla();
        let (fill, hover, sel_fill, accent) = (pal.field_fill().hsla(), pal.hover_fill().hsla(), theme.selection, theme.accent);
        let amber: Hsla = gpui::rgb(0xE0A92A).into();
        let mut row = h_flex().w_full().h(px(page::FOLDER_ROW_H)).items_center().gap(px(8.));
        for (i, entry) in self.folders.iter().take(page::FOLDER_COLS).enumerate() {
            let selected = self.spot == Some(Spot::folder(i));
            row = row.child(
                h_flex()
                    .id(("folder", i))
                    .h(px(34.))
                    .px(px(12.))
                    .gap(px(8.))
                    .items_center()
                    .flex_shrink_0()
                    .rounded(px(9.))
                    .border_1()
                    .border_color(if selected { accent } else { gpui_kit::transparent_black() })
                    .cursor_pointer()
                    .bg(if selected { sel_fill } else { fill })
                    .when(!selected, |d| d.hover(move |s| s.bg(hover)))
                    .child(Icon::new(L::Folder).size(px(16.)).text_color(amber))
                    .child(div().text_size(px(13.)).text_color(text).whitespace_nowrap().child(folder_label(entry.kind)))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        if this.click_allowed() {
                            this.open_quick_folder(i, cx)
                        }
                    })),
            );
        }
        Some(v_flex().w_full().flex_shrink_0().child(div().h(px(page::HEAD_H)).flex().items_center().child(heading(t!("Klasörler"), text))).child(row).into_any_element())
    }

    /// "Recentes": the documents opened most recently, two to a row (6 at most), with "Mais ›" at the heading's right.
    fn render_recents(&mut self, pal: Palette, theme: ThemePalette, cx: &mut Context<Self>) -> Option<AnyElement> {
        let shown_n = self.rec_shown();
        if shown_n == 0 {
            return None;
        }
        let secondary = pal.text_secondary().hsla();
        let text = pal.text().hsla();
        let (hover, sel_fill) = (pal.hover_fill().hsla(), theme.selection);
        let entries: Vec<RecEntry> = self.recs.iter().take(shown_n).cloned().collect();
        let mut col = v_flex().w_full();
        for (r, pair) in entries.chunks(page::REC_COLS).enumerate() {
            let mut line = h_flex().h(px(page::REC_ROW_H)).w_full();
            for (c, entry) in pair.iter().enumerate() {
                let j = r * page::REC_COLS + c;
                let selected = self.spot == Some(Spot::rec(j));
                let icon = match &entry.pick.source {
                    Source::File(path) => self.picture(rec_key(path), IconSource::File(path.clone()), &entry.pick.name, 32.0, pal, cx),
                    Source::App(id) => self.app_picture(&AppEntry { id: id.clone(), name: entry.pick.name.clone() }, 32.0, pal, cx),
                };
                line = line.child(
                    h_flex()
                        .id(("rec", j))
                        .relative()
                        .flex_1()
                        .min_w_0()
                        .h(px(page::REC_ROW_H))
                        .px(px(8.))
                        .gap(px(12.))
                        .items_center()
                        .rounded(px(8.))
                        .cursor_pointer()
                        .when(selected, |d| d.bg(sel_fill).child(theme::selection_pill(&theme)))
                        .when(!selected, |d| d.hover(move |s| s.bg(hover)))
                        .child(div().size(px(32.)).flex_shrink_0().flex().items_center().justify_center().child(icon))
                        .child(
                            v_flex()
                                .flex_1()
                                .min_w_0()
                                .child(div().text_size(px(13.)).truncate().child(entry.pick.name.clone()))
                                .child(div().text_size(px(11.)).text_color(secondary).truncate().child(entry.line.clone())),
                        )
                        .on_click(cx.listener(move |this, ev: &ClickEvent, _, cx| {
                            if this.click_allowed() {
                                this.activate_rec(j, if ev.modifiers().control { How::ShowInFolder } else { How::Open }, cx)
                            }
                        }))
                        // a press that moves is a real file drag (a file only: an app among the recommended has nothing to drop)
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                                if let Some(Source::File(path)) = this.recs.get(j).map(|e| e.pick.source.clone()) {
                                    this.drag_press(drag::Picked::Rec { path }, ev.position, None, cx);
                                }
                            }),
                        ),
                );
            }
            if pair.len() < page::REC_COLS {
                line = line.child(div().flex_1());
            }
            col = col.child(line);
        }
        // "Mais ›" at the heading's right: the folder where Windows keeps the recent shortcuts, shown in renandock
        let more = h_flex()
            .id("rec-more")
            .h(px(22.))
            .px(px(6.))
            .gap(px(2.))
            .items_center()
            .rounded(px(6.))
            .cursor_pointer()
            .text_size(px(12.))
            .text_color(secondary)
            .hover(move |s| s.bg(hover))
            .child(t!("Daha fazla"))
            .child(Icon::new(L::ChevronRight).size(px(12.)).text_color(secondary))
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                if this.click_allowed() {
                    this.open_recent_folder(cx)
                }
            }));
        let head = h_flex().h(px(page::HEAD_H)).items_center().justify_between().child(heading(t!("Son açılanlar"), text)).child(more);
        Some(v_flex().w_full().flex_shrink_0().child(head).child(col).into_any_element())
    }

    /// The home: the sections stacked under the search field, in the order of the screen (`page::order`), each with `SECTION_GAP` above it.
    /// A section with nothing to show takes no room. The bottom row is not here: the panel draws it under the content (`render_footer`).
    pub(super) fn render_home(&mut self, pal: Palette, theme: ThemePalette, cx: &mut Context<Self>) -> AnyElement {
        // (a cursor on a thing that is no longer there goes back to the field)
        if let Some(Spot { zone, index }) = self.spot
            && index >= self.home_counts().len(zone)
        {
            self.spot = None;
        }
        let sections = [self.render_used(pal, theme, cx), self.render_folders(pal, theme, cx), self.render_recents(pal, theme, cx)];
        v_flex()
            .size_full()
            .px(px(PAD))
            .overflow_hidden()
            .children(sections.into_iter().flatten().enumerate().map(|(n, section)| div().w_full().flex_shrink_0().when(n > 0, |d| d.mt(px(page::SECTION_GAP))).child(section)))
            .into_any_element()
    }

    // ------------------------------------------------------------------ the bottom row

    /// The bottom row: the account picture and name at the left, the gear (Windows' Settings), a separator and the four power buttons at
    /// the right. (While the island's glass has grown into the panel the panel has no bottom row of its own: the island's row is the
    /// glass's, and the same stand in a header at the top of the panel, `start_row.rs`.)
    pub(super) fn render_footer(&mut self, pal: Palette, theme: ThemePalette, cx: &mut Context<Self>) -> impl IntoElement {
        let buttons = self.footer_buttons(page::FOOT_BUTTON, page::FOOT_ICON, 8.0, 2.0, pal, theme, cx);
        h_flex().h(px(BOTTOM_H)).flex_shrink_0().px(px(PAD)).gap_2().items_center().child(self.account(AVATAR, 14.0, 12.0, pal)).child(buttons)
    }
}

#[cfg(test)]
mod tests {
    use super::{AVATAR, Words, avatar_px, keep_icon_on_hide, rec_key, rec_line};
    use rf_win::dock::startrecent::When;
    use rf_win::toasts::Ago;

    fn tr_tr(s: &'static str) -> &'static str {
        s
    }

    fn tr_en(s: &'static str) -> &'static str {
        crate::i18n_en::EN.iter().find(|(k, _)| *k == s).map(|(_, v)| *v).unwrap_or_else(|| panic!("no English pair for {s:?}"))
    }

    const TR: Words = Words { tr: tr_tr, pct: |p| format!("%{p}") };
    const EN: Words = Words { tr: tr_en, pct: |p| format!("{p}%") };

    #[test]
    fn the_second_line_of_a_recommended_entry_is_said_in_both_languages() {
        let say = |w, lang: Words| rec_line(w, "12.11.2026", lang);
        assert_eq!(say(When::Ago(Ago::Minutes(5)), TR), "5 dk önce");
        assert_eq!(say(When::Ago(Ago::Minutes(5)), EN), "5 min ago");
        assert_eq!(say(When::Ago(Ago::Hours(3)), TR), "3 sa önce");
        assert_eq!(say(When::Ago(Ago::Hours(3)), EN), "3 h ago");
        assert_eq!(say(When::Ago(Ago::Now), TR), "Az önce");
        assert_eq!(say(When::Ago(Ago::Now), EN), "Just now");
        assert_eq!(say(When::Ago(Ago::Yesterday), TR), "dün");
        assert_eq!(say(When::Ago(Ago::Yesterday), EN), "yesterday");
        assert_eq!(say(When::Ago(Ago::Date), TR), "12.11.2026");
        assert_eq!(say(When::Ago(Ago::Date), EN), "12.11.2026", "the date is already in the user's own format");
        assert_eq!(say(When::Added, TR), "Son eklenen");
        assert_eq!(say(When::Added, EN), "Recently added");
    }

    #[test]
    fn the_panels_words_have_english_pairs() {
        for key in ["Son açılanlar", "Daha fazla", "Enter kopyalar", "Kilitle", "Uyku", "Yeniden başlat", "Bilgisayarı kapat", "Ayarlar", "Emin misiniz?", "Son eklenen", "Az önce", "önce", "dk", "sa", "dün", "Başlat'ta önerilenler", "En çok kullanılanlar", "kendiliğinden öğrenir", "En çok kullandığınız uygulamalar burada görünür."] {
            assert!(crate::i18n_en::EN.iter().any(|(k, _)| *k == key), "no English pair for {key:?}");
        }
    }

    #[test]
    fn the_account_picture_is_asked_for_at_the_size_it_is_drawn() {
        assert_eq!(AVATAR, 28.0);
        assert_eq!(avatar_px(1.0), 28);
        assert_eq!(avatar_px(1.5), 42);
        assert_eq!(avatar_px(2.0), 56);
        assert_eq!(avatar_px(0.0), 28, "a scale that was not read is 100 %");
    }

    #[test]
    fn the_recommended_section_is_on_by_default_and_a_file_from_before_it_reads_as_on() {
        use crate::settings::Settings;
        assert!(Settings::default().dock_start_recommended);
        assert!(Settings::parse_lenient_pub("theme = \"dark\"\n").unwrap().dock_start_recommended);
        let off = Settings { dock_start_recommended: false, ..Default::default() };
        let back = Settings::parse_lenient_pub(&toml::to_string_pretty(&off).unwrap()).unwrap();
        assert!(!back.dock_start_recommended, "off survives a save and a load");
        assert!(Settings::parse_lenient_pub("dock_start_recommended = 3\n").unwrap().dock_start_recommended, "a wrong value falls back to the default");
    }

    #[test]
    fn a_hidden_panel_keeps_the_apps_and_the_current_recommendations_pictures_only() {
        let key = |p: &str| rec_key(std::path::Path::new(p));
        let now: std::collections::HashSet<String> = [key(r"C:\a\New.docx")].into_iter().collect();
        assert!(keep_icon_on_hide("app:x", &now));
        assert!(keep_icon_on_hide(&key(r"c:\A\new.DOCX"), &now), "the key is case-insensitive like the path");
        assert!(!keep_icon_on_hide(&key(r"C:\a\Old.docx"), &now), "a document that is no longer recommended is let go");
        assert!(!keep_icon_on_hide(r"file:c:\found.txt", &now), "a found file's picture is let go as before");
    }
}
