//! What several pages need: lists that drop down, parts that scroll, tabs, and
//! a general's portrait.
use super::super::kit::{BRIGHT, Kit};
use super::super::look;
use super::super::motion::How;
use super::super::theme::interactive_btn;
use super::super::{ModernUiState, UI_SFX_DROPDOWN, play_ui_sound};
use crate::ui::front::Front;
use bevy::input::mouse::{MouseScrollUnit, MouseWheel};
use bevy::prelude::*;
use bevy::ui::FocusPolicy;
use bevy::window::PrimaryWindow;
use std::collections::{BTreeMap, HashMap};
use std::hash::{Hash, Hasher};

/// What a player has open on the page shown now. A change draws the page anew.
#[derive(Resource, Default)]
pub struct PageUi {
    /// The one list that is open: its id, and the button it belongs to.
    pub open: Option<(String, Rect)>,
    tabs: BTreeMap<&'static str, usize>,
    scrolls: HashMap<String, f32>,
}

impl PageUi {
    /// The open one of the tabs called `key`.
    pub fn tab(&self, key: &'static str) -> usize {
        self.tabs.get(key).copied().unwrap_or(0)
    }

    pub fn set_tab(&mut self, key: &'static str, i: usize) {
        self.tabs.insert(key, i);
    }

    /// Where the button of the list `id` stands, while that list is open.
    pub fn opened(&self, id: &str) -> Option<Rect> {
        self.open.as_ref().filter(|(o, _)| o == id).map(|(_, at)| *at)
    }

    /// Back to the top, for a list whose rows are others now.
    pub fn rewind(&mut self, key: &str) {
        self.scrolls.remove(key);
    }

    pub(super) fn sign(&self, h: &mut impl Hasher) {
        self.open.as_ref().map(|(id, at)| (id, at.min.x as i32, at.min.y as i32)).hash(h);
        self.tabs.hash(h);
    }

    pub(super) fn leave_page(&mut self) {
        self.open = None;
        self.scrolls.clear();
    }
}

/// What a button does to the page itself.
#[derive(Component, Clone, Debug)]
pub enum PageAction {
    /// Opens the list of this id at the button, or shuts it.
    Open(String),
    Shut,
    Tab(&'static str, usize),
}

/// A row that shuts the open list as it does its own work.
#[derive(Component)]
pub struct Shuts;

#[allow(clippy::type_complexity)]
pub fn page_actions(
    mut front: ResMut<Front>,
    mut ui: ResMut<PageUi>,
    mut state: ResMut<ModernUiState>,
    ui_scale: Res<UiScale>,
    windows: Query<&Window, With<PrimaryWindow>>,
    q: Query<(&Interaction, &PageAction, &ComputedNode, &UiGlobalTransform), Changed<Interaction>>,
    shuts: Query<&Interaction, (With<Shuts>, Changed<Interaction>)>,
) {
    if !super::covers(&front.page) {
        return;
    }
    // Escape has taken it away (`front`).
    if ui.open.is_some() && !state.staging_dropdown_open {
        ui.open = None;
    }
    for (at, action, node, tf) in &q {
        if *at != Interaction::Pressed {
            continue;
        }
        play_ui_sound(&mut front, UI_SFX_DROPDOWN);
        match action {
            PageAction::Shut => ui.open = None,
            PageAction::Tab(key, i) => {
                ui.open = None;
                ui.set_tab(key, *i);
            }
            PageAction::Open(id) => {
                if ui.opened(id).is_some() {
                    ui.open = None;
                } else {
                    let k = 1.0 / (ui_scale.0.max(0.25) * windows.single().map_or(1.0, |w| w.scale_factor()).max(0.25));
                    ui.open = Some((id.clone(), Rect::from_center_half_size(tf.translation * k, node.size() * 0.5 * k)));
                    ui.scrolls.remove(id);
                }
            }
        }
    }
    if shuts.iter().any(|i| *i == Interaction::Pressed) {
        ui.open = None;
    }
    let open = ui.open.is_some();
    if state.staging_dropdown_open != open {
        state.staging_dropdown_open = open;
    }
}

/// The list `id`, drawn at its button while it is open. Call it last, on the
/// page's root, so it lies over everything. Each row is its words, whether it is
/// the chosen one, and what it does.
pub fn drop_list<B: Bundle>(k: &Kit, p: &mut ChildSpawnerCommands, ui: &PageUi, id: &str, width: f32, rows: Vec<(String, bool, B)>) {
    let Some(at) = ui.opened(id) else { return };
    const ROW: f32 = 46.0;
    let (scale, count) = (k.s.0, rows.len().max(1) as f32);
    // A click beside the list shuts it.
    p.spawn((interactive_btn(), Node { position_type: PositionType::Absolute, width: Val::Percent(100.0), height: Val::Percent(100.0), ..default() }, PageAction::Shut));
    let wide = (width * scale).max(at.width());
    let want = count.min(11.0) * ROW * scale + 16.0 * scale;
    let below = k.window.y - at.max.y - 14.0;
    let above = at.min.y - 14.0;
    let up = below < want && above > below;
    let tall = want.min(if up { above } else { below });
    let left = (at.min.x - 18.0 * scale).clamp(8.0, (k.window.x - wide - 8.0).max(8.0));
    let node = Node {
        position_type: PositionType::Absolute,
        left: Val::Px(left),
        top: Val::Px(if up { at.min.y - tall - 6.0 } else { at.max.y + 6.0 }),
        width: Val::Px(wide),
        height: Val::Px(tall),
        padding: UiRect::vertical(k.px(8.0)),
        border_radius: BorderRadius::all(k.px(3.0)),
        flex_direction: FlexDirection::Column,
        ..default()
    };
    let part = k.part("list", id, (0, 0), How::Drop).from(0.0, if up { 12.0 } else { -12.0 });
    p.spawn((k.sheet(width), interactive_btn())).insert((node, part)).with_children(|l| {
        scroll(k, l, ui, id, Node { width: Val::Percent(100.0), flex_grow: 1.0, min_height: Val::Px(0.0), ..default() }, |l| {
            for (words, on, action) in rows {
                k.line(l, ROW, on, (action, Shuts), |r| {
                    k.line_words(r, words, on);
                });
            }
        });
    });
}

/// A part that scrolls with the wheel or by its bar at the right, which shows
/// only when there is more than fits. `node` gives the part its place and size;
/// `key` keeps the place in the list while the page is drawn anew.
pub fn scroll(k: &Kit, p: &mut ChildSpawnerCommands, ui: &PageUi, key: &str, node: Node, fill: impl FnOnce(&mut ChildSpawnerCommands)) -> Entity {
    let mut thumb = Entity::PLACEHOLDER;
    let mut track = Entity::PLACEHOLDER;
    let mut list = Entity::PLACEHOLDER;
    let outer = p
        .spawn((node, FocusPolicy::Pass))
        .with_children(|o| {
            list = o
                .spawn((
                    Node { width: Val::Percent(100.0), height: Val::Percent(100.0), flex_direction: FlexDirection::Column, overflow: Overflow::scroll_y(), ..default() },
                    ScrollPosition(Vec2::new(0.0, ui.scrolls.get(key).copied().unwrap_or(0.0))),
                    FocusPolicy::Pass,
                ))
                .with_children(fill)
                .id();
            track = o
                .spawn((
                    interactive_btn(),
                    Node { position_type: PositionType::Absolute, right: Val::Px(0.0), top: Val::Px(0.0), bottom: Val::Px(0.0), width: k.px(16.0), justify_content: JustifyContent::Center, ..default() },
                    Visibility::Hidden,
                ))
                .with_children(|t| {
                    t.spawn((Node { position_type: PositionType::Absolute, right: k.px(5.0), top: Val::Px(0.0), bottom: Val::Px(0.0), width: k.px(6.0), ..default() }, BackgroundColor(look::TROUGH), FocusPolicy::Pass));
                    thumb = t.spawn((Node { position_type: PositionType::Absolute, right: k.px(5.0), top: Val::Px(0.0), width: k.px(6.0), height: Val::Percent(20.0), ..default() }, BackgroundColor(look::WEB), FocusPolicy::Pass)).id();
                })
                .id();
        })
        .id();
    p.commands().entity(outer).insert(Scroll { key: key.to_string(), list, track, thumb });
    outer
}

#[derive(Component)]
pub struct Scroll {
    key: String,
    list: Entity,
    track: Entity,
    thumb: Entity,
}

impl Scroll {
    /// What its rows are the children of.
    pub fn list(&self) -> Entity {
        self.list
    }
}

#[allow(clippy::type_complexity)]
pub fn scroll_parts(
    mut ui: ResMut<PageUi>,
    mut wheel: MessageReader<MouseWheel>,
    windows: Query<&Window, With<PrimaryWindow>>,
    parts: Query<(&Scroll, &ComputedNode, &UiGlobalTransform)>,
    mut lists: Query<(&ComputedNode, &mut ScrollPosition), Without<Scroll>>,
    mut tracks: Query<(&Interaction, &mut Visibility)>,
    mut thumbs: Query<&mut Node, Without<Scroll>>,
) {
    let turned: f32 = wheel
        .read()
        .map(|e| match e.unit {
            MouseScrollUnit::Line => e.y * 46.0,
            MouseScrollUnit::Pixel => e.y,
        })
        .sum();
    let pointer = windows.single().ok().and_then(|w| w.physical_cursor_position());
    // The list that is open lies over the page's own lists.
    let open = ui.open.as_ref().map(|(id, _)| id.clone());
    for (part, node, tf) in &parts {
        let Ok((list, mut pos)) = lists.get_mut(part.list) else { continue };
        let unit = list.inverse_scale_factor();
        let (seen, all) = (list.size().y * unit, list.content_size().y * unit);
        if seen <= 0.0 {
            continue;
        }
        let most = (all - seen).max(0.0);
        let mut y = pos.0.y;
        let over = pointer.is_some_and(|c| node.contains_point(*tf, c));
        if over && turned != 0.0 && open.as_ref().is_none_or(|id| *id == part.key) {
            y -= turned;
        }
        if let Ok((held, mut seen_bar)) = tracks.get_mut(part.track) {
            let want = if most > 1.0 { Visibility::Inherited } else { Visibility::Hidden };
            if *seen_bar != want {
                *seen_bar = want;
            }
            if *held == Interaction::Pressed
                && let Some(c) = pointer
            {
                let top = tf.translation.y - node.size().y * 0.5;
                let share = seen / all.max(1.0);
                y = (((c.y - top) / node.size().y - share * 0.5) / (1.0 - share).max(0.01)).clamp(0.0, 1.0) * most;
            }
        }
        let y = y.clamp(0.0, most);
        if (y - pos.0.y).abs() > 0.01 {
            pos.0.y = y;
        }
        if ui.scrolls.get(&part.key).copied().unwrap_or(0.0) != y {
            ui.bypass_change_detection().scrolls.insert(part.key.clone(), y);
        }
        if let Ok(mut t) = thumbs.get_mut(part.thumb) {
            let (tall, top) = (Val::Percent((seen / all.max(1.0) * 100.0).clamp(6.0, 100.0)), Val::Percent((y / all.max(1.0) * 100.0).clamp(0.0, 94.0)));
            if t.height != tall || t.top != top {
                (t.height, t.top) = (tall, top);
            }
        }
    }
}

/// A general in a frame with the owner's colour under it, or a die when it is
/// left to chance.
pub fn portrait(k: &Kit, p: &mut ChildSpawnerCommands, picture: Option<Handle<Image>>, side: f32, colour: Color) -> Entity {
    let none = picture.is_none();
    let e = k.frame(p, picture, side, side * 0.98, Some(colour));
    if none {
        p.commands().entity(e).entry::<Node>().and_modify(|mut n| {
            n.align_items = AlignItems::Center;
            n.justify_content = JustifyContent::Center;
        });
        p.commands().entity(e).with_children(|f| k.icon(f, "f_dice", side * 0.34, look::OFF));
    }
    e
}

/// The line over a page's part.
pub fn head(k: &Kit, p: &mut ChildSpawnerCommands, words: &str, px: f32) -> Entity {
    k.say(p, words, k.disp(px), BRIGHT)
}
