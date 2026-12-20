//! A single draggable selector. Only the final choice opens a page.
use super::*;
use egui::{EventFilter, PointerButton, Sense};

const PAGES: [Page; 3] = [Page::Play, Page::Online, Page::Editor];
const DURATION: f64 = 0.19;

#[derive(Clone, Copy, Default)]
pub(super) struct Motion {
    start: f64,
    from: f32,
    to: Option<usize>,
    grab: Option<f32>,
    pub(super) position: f32,
}

impl Motion {
    pub(super) fn is_dragging(&self) -> bool {
        self.grab.is_some()
    }
    fn advance(&mut self, now: f64, goal: Option<usize>, animate: bool) -> bool {
        if self.to != goal {
            self.from = self.position;
            self.start = now;
            if self.to.is_none() {
                self.start -= DURATION;
            }
            self.to = goal;
        }
        let Some(target) = goal else { return false };
        let t = if animate {
            ((now - self.start) / DURATION).clamp(0., 1.) as f32
        } else {
            1.
        };
        self.position = target as f32 + (self.from - target as f32) * (1. - t).powi(3);
        t < 1. && (self.from - target as f32).abs() > 0.001
    }
}
fn selected(page: Page) -> Option<usize> {
    match page {
        Page::Play | Page::Friends => Some(0),
        Page::Online => Some(1),
        Page::Editor => Some(2),
        _ => None,
    }
}

impl LauncherApp {
    pub(super) fn page_switch(&mut self, ui: &Ui, compact: bool) -> Rect {
        let a = ui.max_rect();
        let center = pos2(
            if compact {
                a.left() + 188.
            } else {
                a.center().x
            },
            a.center().y,
        );
        let track = Rect::from_center_size(
            center,
            if compact {
                vec2(344., 42.)
            } else {
                vec2(420., 46.)
            },
        );
        let rail = track.shrink(4.);
        let step = rail.width() / 3.;
        let index = |x: f32| ((x - rail.left()) / step - 0.5).clamp(0., 2.);
        let id = egui::Id::new("primary-switch");
        let response = ui.interact(track, id, Sense::click_and_drag());
        let names = [
            "Overview",
            "Multiplayer",
            if compact { "Editor" } else { "Scenario editor" },
        ];
        let active = selected(self.page);
        response.widget_info(|| {
            egui::WidgetInfo::labeled(
                egui::WidgetType::Button,
                true,
                active.map_or("Select a page", |i| names[i]),
            )
        });
        let now = ui.input(|i| i.time);
        let mut choice = None;
        let focus = response.has_focus();
        if focus {
            ui.memory_mut(|m| {
                m.set_focus_lock_filter(
                    id,
                    EventFilter {
                        horizontal_arrows: true,
                        ..Default::default()
                    },
                )
            });
            choice = ui.input(|i| {
                if i.key_pressed(Key::ArrowRight) {
                    Some(active.map_or(0, |v| (v + 1).min(2)))
                } else if i.key_pressed(Key::ArrowLeft) {
                    Some(active.unwrap_or(1).saturating_sub(1))
                } else if i.key_pressed(Key::Home) {
                    Some(0)
                } else if i.key_pressed(Key::End) {
                    Some(2)
                } else {
                    None
                }
            });
        }
        let pos = response.interact_pointer_pos();
        let primary = PointerButton::Primary;
        let mut motion = self.switch_motion;
        let cancel = ui.input(|i| !i.focused || i.key_pressed(Key::Escape));
        if !cancel && response.drag_started_by(primary) {
            let origin = ui.input(|i| i.pointer.press_origin()).or(pos);
            motion.grab = origin.map(|at| {
                let raw = (at.x - rail.left()) / step - 0.5;
                if active.is_some() && (raw - motion.position).abs() <= 0.5 {
                    raw - motion.position
                } else {
                    0.
                }
            });
        }
        if let Some(grab) = motion.grab {
            if let Some(at) = pos {
                motion.position = index(at.x - grab * step);
            }
            if cancel
                || response.drag_stopped_by(primary)
                || !ui.input(|i| i.pointer.primary_down())
            {
                if !cancel && pos.is_some_and(|p| track.expand2(vec2(150., 56.)).contains(p)) {
                    choice = Some(motion.position.round() as usize);
                }
                motion.grab = None;
                motion.from = motion.position;
                motion.start = now;
            }
        } else if response.clicked() {
            choice = Some(pos.map_or(active.unwrap_or(0), |at| index(at.x).round() as usize));
        }
        if let Some(i) = choice {
            if self.page != PAGES[i] {
                self.navigate(PAGES[i]);
            }
        }
        let dragging = motion.grab.is_some();
        let target = selected(self.page);
        if !dragging && motion.advance(now, target, ui.style().animation_time > 0.) {
            ui.ctx().request_repaint();
        }
        let painter = ui.painter();
        painter.rect_filled(track, 23, Color32::from_rgb(25, 31, 40));
        if dragging || target.is_some() {
            let thumb = Rect::from_min_size(
                rail.min + vec2(motion.position * step, 0.),
                vec2(step, rail.height()),
            );
            painter.rect_filled(
                thumb.translate(vec2(0., 1.5)),
                20,
                Color32::from_black_alpha(60),
            );
            painter.rect_filled(
                thumb,
                20,
                if dragging {
                    Color32::from_rgb(55, 85, 101)
                } else {
                    Color32::from_rgb(52, 69, 85)
                },
            );
        }
        let hover = response.hover_pos().map(|p| index(p.x).round() as usize);
        for (i, name) in names.into_iter().enumerate() {
            let at = pos2(rail.left() + step * (0.5 + i as f32), rail.center().y);
            let amount = if target.is_some() || dragging {
                (1. - (motion.position - i as f32).abs()).max(0.)
            } else {
                0.
            };
            let color = if hover == Some(i) && !dragging {
                PAPER
            } else {
                PAPER_2.lerp_to_gamma(PAPER, amount)
            };
            painter.text(
                at,
                Align2::CENTER_CENTER,
                name,
                font_text_semibold(if compact { 13.5 } else { 14.5 }),
                color,
            );
        }
        if focus && !dragging && !response.is_pointer_button_down_on() {
            theme::focus(ui, &response, 24);
        }
        response.on_hover_cursor(if dragging {
            egui::CursorIcon::Grabbing
        } else {
            egui::CursorIcon::PointingHand
        });
        self.switch_motion = motion;
        track
    }
}
