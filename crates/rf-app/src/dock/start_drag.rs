//! Drag in the Start panel, driven. A child module of `start.rs`: it works on that view's own state. The rules (click or drag, the click
//! that a drag silences) are `rf_win::dock::startdrag`, pure and tested; this file is the part that reads the mouse.
//!
//! The only thing that can be picked up is a RECENT FILE (an entry of "Önerilenler"): a press on it is remembered (`drag_press`). If the
//! pointer moves more than the system's drag distance the press becomes a real file drag at once (the system's own, the one the file list
//! uses: `rf_win::dnd`, copy or link only), so it can be dropped into any program, a folder window or the desktop; the target decides what
//! a drop means and nothing here moves a file. If the pointer does not move that far nothing was done and the click opens the file.
//!
//! THE MOUSE. GPUI holds the mouse for the window from the press on, so the moves and the release keep coming while the pointer is
//! outside the panel; they are heard with window-level listeners (`drag_listeners`, the desktop's way), not element ones. At rest they
//! return at once. After a drag the release is not a click (`ClickGate`).
//!
//! The panel closes when something took the drop, and stays when the drag came to nothing or came back over the panel itself.

use std::path::PathBuf;

use rf_win::dock::startdrag::{self as rules, ClickGate};

use super::*;

/// A button went down on a recent file; it is a click until the pointer has moved far enough.
struct Press {
    path: PathBuf,
    at: Point<Pixels>,
}

/// Everything the drag keeps. `Default` is "no drag".
#[derive(Default)]
pub(super) struct DragState {
    press: Option<Press>,
    /// The system's file drag is running (its own loop owns the mouse).
    handed_over: bool,
    /// A drag ended, so the release that follows is not a click.
    click: ClickGate,
}

impl DragState {
    /// The system's loop is over (or never answered): the panel's own drag state is free again.
    fn end_hand_over(&mut self) {
        self.handed_over = false;
    }

    /// Puts a press back. True when there was one. A drag that is in the SYSTEM's loop is not touched: the loop's end clears it,
    /// whatever closed the panel meanwhile.
    fn cancel(&mut self) -> bool {
        if self.handed_over {
            return false;
        }
        let was = self.press.take().is_some();
        if was {
            self.click.drag_ended();
        }
        was
    }

    /// A new opening of the panel: nothing from before survives, not even a hand-over whose end never came.
    fn reset_open(&mut self) {
        self.handed_over = false;
        self.cancel();
        self.click = ClickGate::default();
    }
}

/// A window's outer rectangle, screen device px.
fn window_rect(hwnd: isize) -> Option<rf_win::dock::layout::Rect> {
    use windows::Win32::Foundation::{HWND, RECT};
    use windows::Win32::UI::WindowsAndMessaging::GetWindowRect;
    let mut r = RECT::default();
    unsafe { GetWindowRect(HWND(hwnd as *mut _), &mut r).ok()? };
    Some(rf_win::dock::layout::Rect::new(r.left, r.top, r.right, r.bottom))
}

impl StartView {
    // ------------------------------------------------------------------ the state

    /// A drag is going on (in the system's loop).
    pub(super) fn drag_active(&self) -> bool {
        self.drag.handed_over
    }

    /// Whether a click may do its work: a click that ends a drag does not (the first call after a drag says no, once).
    pub(super) fn click_allowed(&mut self) -> bool {
        self.drag.click.allow()
    }

    // ------------------------------------------------------------------ the listeners

    /// The window-level listeners: the moves, the release and the presses, in the capture phase, so that they are heard wherever the
    /// pointer is while the window holds the mouse. Each returns at once when no press is going on.
    pub(super) fn drag_listeners(&self, cx: &mut Context<Self>) -> AnyElement {
        let this = cx.entity();
        canvas(
            |_, _, _| (),
            move |_, _, window, _| {
                let t = this.clone();
                window.on_mouse_event(move |ev: &MouseMoveEvent, phase, window, cx| {
                    if phase == DispatchPhase::Capture {
                        t.update(cx, |v, cx| v.drag_move(ev, window, cx));
                    }
                });
                let t = this.clone();
                window.on_mouse_event(move |ev: &MouseUpEvent, phase, _, cx| {
                    if phase == DispatchPhase::Capture {
                        t.update(cx, |v, _| v.drag_up(ev));
                    }
                });
                let t = this.clone();
                window.on_mouse_event(move |ev: &MouseDownEvent, phase, _, cx| {
                    if phase == DispatchPhase::Capture {
                        t.update(cx, |v, _| v.drag_down(ev));
                    }
                });
            },
        )
        .absolute()
        .size_full()
        .into_any_element()
    }

    // ------------------------------------------------------------------ the press

    /// The primary button went down on a recent file.
    pub(super) fn drag_press(&mut self, path: PathBuf, at: Point<Pixels>) {
        let ready = self.live() && !self.drag_active() && self.app_menu.is_none() && self.power == PowerMenu::Closed;
        self.drag.press = ready.then_some(Press { path, at });
    }

    /// The window-level listener for a press: a new primary press forgets the last drag's silenced click.
    fn drag_down(&mut self, ev: &MouseDownEvent) {
        if ev.button == MouseButton::Left {
            self.drag.click.pressed();
            self.drag.press = None;
        }
    }

    /// The release of a press that never moved far enough: it is a click (or it was put back already).
    fn drag_up(&mut self, ev: &MouseUpEvent) {
        if ev.button == MouseButton::Left {
            self.drag.press = None;
        }
    }

    // ------------------------------------------------------------------ the moves

    fn drag_move(&mut self, ev: &MouseMoveEvent, window: &mut Window, cx: &mut Context<Self>) {
        if !self.shown || self.drag.handed_over {
            return;
        }
        let Some(press) = &self.drag.press else { return };
        if ev.pressed_button != Some(MouseButton::Left) {
            // (the button is up and no release came: the press is over)
            self.drag.press = None;
            return;
        }
        let scale = window.scale_factor().max(0.5);
        let (dx, dy) = rules::drag_distance();
        let d = ev.position - press.at;
        if !rules::moved_enough(f32::from(d.x), f32::from(d.y), (dx as f32 / scale, dy as f32 / scale)) {
            return;
        }
        let Some(Press { path, .. }) = self.drag.press.take() else { return };
        // whatever happens now, the release is not a click
        self.drag.click.drag_ended();
        // a file is a real drag at once: the target decides what a drop means
        self.hand_to_system(vec![path], cx);
    }

    // ------------------------------------------------------------------ putting everything back

    /// The panel closing (or a menu opening): a press is put back. The release that may still come is not a click.
    pub(super) fn cancel_drag(&mut self, cx: &mut Context<Self>) {
        if self.drag.cancel() {
            cx.notify();
        }
    }

    /// A new opening of the panel: no press and no silenced click, and no hand-over to the system whose end was never heard.
    pub(super) fn reset_drag(&mut self) {
        self.drag.reset_open();
    }

    // ------------------------------------------------------------------ the system's file drag

    /// The system's own file drag takes over (the one the file list uses, `rf_win::dnd`; a copy or a link only, so nothing is MOVED out
    /// of the user's folders by a drop on a program that moves by default). It runs on the shell thread and owns the mouse until the drop.
    /// The panel closes when something was dropped, and stays when the drag came to nothing or came back over the panel itself.
    fn hand_to_system(&mut self, files: Vec<PathBuf>, cx: &mut Context<Self>) {
        self.drag.handed_over = true;
        self.drag.press = None;
        self.drag.click.drag_ended();
        let ui_thread = unsafe { windows::Win32::System::Threading::GetCurrentThreadId() };
        unsafe {
            // (the window holds the mouse from the press; the system's loop takes it itself)
            let _ = windows::Win32::UI::Input::KeyboardAndMouse::ReleaseCapture();
        }
        // (the pointer is read on the shell thread the moment the loop ends: it is where the drop was)
        let (tx, rx) = futures::channel::oneshot::channel::<(Result<u32, String>, Option<(i32, i32)>)>();
        rf_win::sta::run_drag(move |owner| {
            let done = rf_win::dnd::drag_out_copy_only(owner, ui_thread, &files).map(|effect| effect.0).map_err(|e| format!("{e:#}"));
            let _ = tx.send((done, geo::cursor()));
        });
        let hwnd = self.hwnd;
        cx.spawn(async move |this, cx| {
            let answer = rx.await;
            let _ = this.update(cx, |me, cx| {
                // (also when the shell thread's job was dropped without an answer: a hand-over that never ends would leave the panel with a
                // dead keyboard and no drag)
                me.drag.end_hand_over();
                let Ok((done, at)) = answer else {
                    log::warn!("start drag: the shell thread gave no answer to the file drag");
                    cx.notify();
                    return;
                };
                match done {
                    Ok(effect) => {
                        let over_panel = window_rect(hwnd).zip(at).is_some_and(|(r, (x, y))| r.contains(x, y));
                        // 0: nothing took it (Escape, or no target): nothing happened
                        if effect != 0 && !over_panel {
                            me.finish(cx);
                        }
                    }
                    Err(e) => log::warn!("start drag: the file drag failed: {e}"),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::{DragState, Press, point, px};

    #[test]
    fn a_hand_over_whose_end_never_came_is_forgotten_when_the_panel_opens_again() {
        let mut d = DragState { handed_over: true, ..Default::default() };
        // (the keyboard and new drags are refused while a hand-over is going; it was the bug that nothing ever cleared it)
        d.click.drag_ended();
        d.reset_open();
        assert!(!d.handed_over);
        assert!(d.click.allow(), "and the silenced click of the last drag is forgotten too");
    }

    #[test]
    fn the_end_of_the_systems_loop_frees_the_state_even_when_it_gave_no_answer() {
        let mut d = DragState { handed_over: true, ..Default::default() };
        d.end_hand_over();
        assert!(!d.handed_over);
    }

    #[test]
    fn closing_the_panel_does_not_cancel_a_drag_that_is_in_the_systems_loop() {
        let mut d = DragState { handed_over: true, ..Default::default() };
        assert!(!d.cancel());
        assert!(d.handed_over);
        // with no hand-over and nothing going on, nothing was cancelled either, and no click is silenced
        d.end_hand_over();
        assert!(!d.cancel());
        assert!(d.click.allow());
    }

    #[test]
    fn a_press_that_is_put_back_silences_the_release_that_follows() {
        let mut d = DragState { press: Some(Press { path: "x".into(), at: point(px(0.), px(0.)) }), ..Default::default() };
        assert!(d.cancel());
        assert!(d.press.is_none());
        assert!(!d.click.allow(), "the release is not a click");
        assert!(d.click.allow());
    }
}
