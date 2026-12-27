//! The strip at the top doubles as the title bar. Moving, resizing and
//! maximizing are left to the desktop, so screen edges and snapping still work.
use super::*;
use egui::viewport::ResizeDirection;
use egui::{CursorIcon, PointerButton, Pos2, Sense, Stroke, StrokeKind, ViewportCommand};

const BORDER: f32 = 5.;

/// How far the window's own buttons reach in from the right.
pub(super) const BUTTONS: f32 = 3. * 46.;

/// The strip itself: drag it to move the window, press it twice to fill the
/// screen. Call this before anything else is put on it. `words` is the part
/// taken by the names of the pages.
pub(super) fn title_bar(ui: &Ui, bar: Rect, words: Rect) {
    let maximized = ui.input(|i| i.viewport().maximized.unwrap_or(false));
    let edge = if maximized { 0. } else { BORDER };
    let free = |at: Pos2| {
        bar.with_min_y(bar.top() + edge).contains(at)
            && !words.contains(at)
            && at.x < bar.right() - BUTTONS
    };
    let r = ui.interact(bar, ui.id().with("title-bar"), Sense::CLICK | Sense::DRAG);
    let from = ui.input(|i| i.pointer.press_origin());
    if r.double_clicked() && r.interact_pointer_pos().is_some_and(free) {
        ui.ctx()
            .send_viewport_cmd(ViewportCommand::Maximized(!maximized));
    } else if r.drag_started_by(PointerButton::Primary) && from.is_some_and(free) {
        ui.ctx().send_viewport_cmd(ViewportCommand::StartDrag);
    }
}

pub(super) fn buttons(ui: &Ui, bar: Rect) {
    let maximized = ui.input(|i| i.viewport().maximized.unwrap_or(false));
    let actions = [
        ("Minimize", ViewportCommand::Minimized(true)),
        (
            if maximized { "Restore" } else { "Maximize" },
            ViewportCommand::Maximized(!maximized),
        ),
        ("Close", ViewportCommand::Close),
    ];
    for (i, (label, command)) in actions.into_iter().enumerate() {
        let x = bar.right() - BUTTONS + 46. * i as f32;
        let rect = Rect::from_min_size(pos2(x, bar.top()), vec2(46., bar.height()));
        let r = interact(ui, ("window", i), rect, label, true);
        let t = warmth(ui, &r);
        let p = ui.painter();
        let close = command == ViewportCommand::Close;
        let ground = if close {
            Color32::from_rgb(0x9E, 0x35, 0x24)
        } else {
            Color32::from_rgb(0x3A, 0x32, 0x28)
        };
        let press = if r.is_pointer_button_down_on() { 0.7 } else { 1. };
        p.rect_filled(
            rect.with_max_y(rect.bottom() - 1.),
            0,
            ground.gamma_multiply(t * press),
        );
        let pen = Stroke::new(1.3_f32, DIM.lerp_to_gamma(BRIGHT, t));
        let c = rect.center();
        let square = |at: Pos2, d: f32| Rect::from_center_size(at, Vec2::splat(d));
        match command {
            ViewportCommand::Minimized(_) => {
                p.hline(c.x - 5.5..=c.x + 5.5, c.y, pen);
            }
            ViewportCommand::Maximized(true) => {
                p.rect_stroke(square(c, 10.), 0, pen, StrokeKind::Middle);
            }
            ViewportCommand::Maximized(false) => {
                let o = vec2(1.5, -1.5);
                p.rect_stroke(square(c + o, 8.), 0, pen, StrokeKind::Middle);
                let front = square(c - o, 8.);
                p.rect(front, 0, SOOT.lerp_to_gamma(ground, t), pen, StrokeKind::Middle);
            }
            _ => {
                for d in [vec2(5., 5.), vec2(5., -5.)] {
                    p.line_segment([c - d, c + d], pen);
                }
            }
        }
        focus(ui, &r);
        if r.clicked() {
            ui.ctx().send_viewport_cmd(command);
        }
    }
}

fn resize_at(bounds: Rect, pos: Pos2) -> Option<ResizeDirection> {
    use ResizeDirection::*;
    if !bounds.contains(pos) || bounds.shrink(BORDER).contains(pos) {
        return None;
    }
    let inner = bounds.shrink(13.);
    let (left, right) = (pos.x < inner.left(), pos.x > inner.right());
    let (top, bottom) = (pos.y < inner.top(), pos.y > inner.bottom());
    Some(match (left, right, top, bottom) {
        (true, _, true, _) => NorthWest,
        (true, _, _, true) => SouthWest,
        (true, ..) => West,
        (_, true, true, _) => NorthEast,
        (_, true, _, true) => SouthEast,
        (_, true, ..) => East,
        (_, _, true, _) => North,
        _ => South,
    })
}

pub(super) fn resize(ctx: &egui::Context) {
    use ResizeDirection::*;
    let (pos, pressed) = ctx.input(|i| {
        let v = i.viewport();
        if v.maximized == Some(true) || v.fullscreen == Some(true) {
            return (None, false);
        }
        (i.pointer.hover_pos(), i.pointer.primary_pressed())
    });
    let Some(direction) = pos.and_then(|p| resize_at(ctx.content_rect(), p)) else {
        return;
    };
    ctx.set_cursor_icon(match direction {
        NorthWest | SouthEast => CursorIcon::ResizeNwSe,
        NorthEast | SouthWest => CursorIcon::ResizeNeSw,
        East | West => CursorIcon::ResizeHorizontal,
        North | South => CursorIcon::ResizeVertical,
    });
    if pressed {
        ctx.send_viewport_cmd(ViewportCommand::BeginResize(direction));
    }
}

#[test]
fn border_resize_covers_all_edges_and_corners_without_entering_the_content() {
    use ResizeDirection::*;
    let bounds = Rect::from_min_size(Pos2::ZERO, vec2(720., 510.));
    let edge = bounds.shrink(1.);
    for (point, expected) in [
        (edge.left_top(), NorthWest),
        (edge.center_top(), North),
        (edge.right_top(), NorthEast),
        (edge.right_center(), East),
        (edge.right_bottom(), SouthEast),
        (edge.center_bottom(), South),
        (edge.left_bottom(), SouthWest),
        (edge.left_center(), West),
    ] {
        assert_eq!(resize_at(bounds, point), Some(expected));
    }
    assert_eq!(resize_at(bounds, bounds.center()), None);
    assert_eq!(resize_at(bounds, pos2(20., 11.)), None);
}
