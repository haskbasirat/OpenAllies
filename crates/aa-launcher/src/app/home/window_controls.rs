//! The launcher header doubles as a title bar. Leave moving, resizing and
//! maximizing to the desktop so monitor boundaries and snapping still apply.
use super::*;
use egui::viewport::ResizeDirection;
use egui::{CursorIcon, PointerButton, Sense, ViewportCommand};

const BORDER: f32 = 5.;

pub(super) struct Header {
    pub compact: bool,
    pub avatar: Pos2,
    pub bell: Pos2,
    area: Rect,
    divider: f32,
    buttons: [Rect; 3],
}

impl Header {
    pub fn new(area: Rect) -> Self {
        // Keep the selector centered until its right edge would meet the bell.
        let compact = area.width() < 920.;
        let (pad, width, gap, inset, spacing) = if area.width() < 966. {
            (12., 34., 11., 32., 49.)
        } else {
            (14., 38., 14., 34., 54.)
        };
        let y = area.center().y;
        let right = area.right() - pad;
        let buttons = std::array::from_fn(|i| {
            let x = right - width * 0.5 - (2 - i) as f32 * (width + 2.);
            Rect::from_center_size(pos2(x, y), vec2(width, 34.))
        });
        let divider = buttons[0].left() - gap;
        let avatar = pos2(divider - inset, y);
        Self {
            compact,
            avatar,
            bell: avatar - vec2(spacing, 0.),
            area,
            divider,
            buttons,
        }
    }

    // Keep drag targets disjoint from the draggable selector, account controls
    // and window buttons. The topmost strip belongs to the resize handle.
    fn drag_regions(&self, track: Rect, maximized: bool) -> [Rect; 4] {
        let row = track;
        let edge = if maximized { 0. } else { BORDER };
        let area = self
            .area
            .with_min_x(self.area.left() + 1.)
            .with_max_x(self.area.right() - edge);
        let middle = area.with_min_y(row.top()).with_max_y(row.bottom());
        [
            area.with_min_y(area.top() + edge).with_max_y(row.top()),
            middle.with_max_x(row.left()),
            middle.with_min_x(row.right()).with_max_x(self.bell.x - 23.),
            area.with_min_y(row.bottom()),
        ]
    }

    pub fn show(&self, ui: &Ui, track: Rect) {
        let maximized = ui.input(|i| i.viewport().maximized.unwrap_or(false));
        for (i, rect) in self.drag_regions(track, maximized).into_iter().enumerate() {
            if !rect.is_positive() {
                continue;
            }
            let id = ui.id().with(("move-window", i));
            let r = ui.interact(rect, id, Sense::CLICK | Sense::DRAG);
            if r.double_clicked() {
                ui.ctx()
                    .send_viewport_cmd(ViewportCommand::Maximized(!maximized));
            } else if r.drag_started_by(PointerButton::Primary)
                && ui.input(|i| i.pointer.press_origin().is_some_and(|p| rect.contains(p)))
            {
                ui.ctx().send_viewport_cmd(ViewportCommand::StartDrag);
            }
        }
        let y = self.area.center().y;
        ui.painter()
            .vline(self.divider, y - 12.0..=y + 12.0, Stroke::new(1.0_f32, RULE));
        let actions = [
            ("Minimize", ViewportCommand::Minimized(true)),
            (
                if maximized { "Restore" } else { "Maximize" },
                ViewportCommand::Maximized(!maximized),
            ),
            ("Close", ViewportCommand::Close),
        ];
        for (index, (label, command)) in actions.into_iter().enumerate() {
            let rect = self.buttons[index];
            let response = interact(ui, ("window", index), rect, label, true).on_hover_text(label);
            let t = hover(ui, &response);
            let close = command == ViewportCommand::Close;
            let active = if close {
                Color32::from_rgb(196, 52, 66)
            } else {
                SELECTED
            };
            let fill = if response.is_pointer_button_down_on() {
                active.gamma_multiply(0.73)
            } else {
                GROUND.lerp_to_gamma(active, t)
            };
            let ink = PAPER_2.lerp_to_gamma(if close { Color32::WHITE } else { GOLD }, t);
            let stroke = Stroke::new(1.4_f32, ink);
            let p = ui.painter();
            let c = rect.center();
            p.rect_filled(rect, 9, fill);
            match command {
                ViewportCommand::Minimized(_) => {
                    p.hline(c.x - 6.0..=c.x + 6.0, c.y, stroke);
                }
                ViewportCommand::Maximized(true) => {
                    p.rect_stroke(square(c, 11.), 2, stroke, StrokeKind::Middle);
                }
                ViewportCommand::Maximized(false) => {
                    let offset = vec2(1.5, -1.5);
                    p.rect_stroke(square(c + offset, 9.), 1, stroke, StrokeKind::Middle);
                    p.rect(square(c - offset, 9.), 1, fill, stroke, StrokeKind::Middle);
                }
                ViewportCommand::Close => {
                    for delta in [vec2(5.5, 5.5), vec2(5.5, -5.5)] {
                        p.line_segment([c - delta, c + delta], stroke);
                    }
                }
                _ => unreachable!(),
            }
            focus(ui, &response, 10);
            if response.clicked() {
                ui.ctx().send_viewport_cmd(command);
            }
        }
    }
}

fn resize_at(bounds: Rect, pos: Pos2) -> Option<ResizeDirection> {
    use ResizeDirection::*;
    if !bounds.contains(pos) || bounds.shrink(BORDER).contains(pos) {
        return None;
    }
    let inner = bounds.shrink(13.);
    Some(if pos.x < inner.left() {
        if pos.y < inner.top() {
            NorthWest
        } else if pos.y > inner.bottom() {
            SouthWest
        } else {
            West
        }
    } else if pos.x > inner.right() {
        if pos.y < inner.top() {
            NorthEast
        } else if pos.y > inner.bottom() {
            SouthEast
        } else {
            East
        }
    } else if pos.y < inner.top() {
        North
    } else {
        South
    })
}

pub(in crate::app) fn window_resize(ctx: &egui::Context) {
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
