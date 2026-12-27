//! The menus' pages. Each page draws itself from what the front end holds and
//! says in [`Page::sig`] what it depends on; it is built anew only when that
//! changes. What a button does is a [`MenuAction`], handled in `menus`.

pub mod boxes;
pub mod campaign;
pub mod credits;
pub mod editor;
pub mod films;
pub mod loading;
pub mod lobby;
pub mod parts;
pub mod score;
pub mod setup;
pub mod start;
pub mod worldmap;

use super::atlas::Atlas;
use super::kit::Kit;
use super::look::FieldArt;
use super::menus::{MenuAction, ModernMenuRoot, ModernModalRoot};
use super::motion::{self, How};
use super::theme::ModernFonts;
use parts::PageUi;
use super::{ModernUiState, modern_replaces_legacy};
use crate::ui::front::{Front, Page as FrontPage};
use crate::ui::portrait::gallery::{Gallery, general_model};
use crate::ui::render::UiRenderer;
use crate::ui::tex::Finish;
use crate::visual_settings::VisualSettings;
use bevy::prelude::*;
use bevy::window::PrimaryWindow;
use std::hash::{DefaultHasher, Hash, Hasher};

/// Everything a page draws with.
pub struct Cx<'a> {
    pub kit: Kit<'a>,
    pub front: &'a Front,
    pub state: &'a ModernUiState,
    pub atlas: &'a mut Atlas,
    pub gallery: &'a mut Gallery,
    pub images: &'a mut Assets<Image>,
    pub renderer: &'a mut UiRenderer,
    pub ui: &'a PageUi,
    /// The original's film plays behind the main menu.
    pub film: bool,
    /// How often the pages have changed: picks a loading page's advice.
    pub turn: u32,
}

impl Cx<'_> {
    /// A picture of the player's own game, none until it has been read. A page
    /// that shows one asks for it in its signature too, so it is built again
    /// when the picture comes.
    pub fn original(&mut self, path: &str) -> Option<Handle<Image>> {
        super::hud::fetch_ui_icon(self.renderer, &self.front.ui.store.root, None, path, Finish::Smooth)
    }

    /// A general's portrait, none when nobody has been chosen.
    pub fn general(&mut self, nation: &str, faction: Option<&str>) -> Option<Handle<Image>> {
        let model = general_model(nation, faction.filter(|f| !f.is_empty())?)?;
        Some(self.gallery.picture(self.images, &model))
    }

    /// A text of the game by its key, without the marks for colours.
    pub fn words(&self, key: &str) -> String {
        let t = if key.starts_with('#') { self.front.ui.strings.resolve(key) } else { key.to_string() };
        super::theme::strip_legacy_markup(&t)
    }
}

/// The pages drawn here.
pub fn covers(page: &FrontPage) -> bool {
    match page {
        FrontPage::MainMenu | FrontPage::SinglePlayer | FrontPage::Multiplayer | FrontPage::Loading => true,
        FrontPage::Staging => setup::READY,
        FrontPage::Lobby => lobby::READY,
        FrontPage::Campaign => campaign::READY,
        FrontPage::Credits => credits::READY,
        FrontPage::ChooseFilm => films::READY,
        FrontPage::Scoring => score::READY,
        _ => false,
    }
}

fn page_sig(cx: &mut Cx) -> u64 {
    let mut h = DefaultHasher::new();
    ((cx.kit.window.x * 0.25) as u32, (cx.kit.window.y * 0.25) as u32).hash(&mut h);
    cx.ui.sign(&mut h);
    match cx.front.page {
        FrontPage::MainMenu | FrontPage::SinglePlayer | FrontPage::Multiplayer => start::sig(cx, &mut h),
        FrontPage::Loading => loading::sig(cx, &mut h),
        FrontPage::Staging => setup::sig(cx, &mut h),
        FrontPage::Lobby => lobby::sig(cx, &mut h),
        FrontPage::Campaign => campaign::sig(cx, &mut h),
        FrontPage::Credits => credits::sig(cx, &mut h),
        FrontPage::ChooseFilm => films::sig(cx, &mut h),
        FrontPage::Scoring => score::sig(cx, &mut h),
        _ => {}
    }
    h.finish()
}

fn page_spawn(commands: &mut Commands, cx: &mut Cx) -> Entity {
    match cx.front.page {
        FrontPage::Loading => loading::spawn(commands, cx),
        FrontPage::Staging => setup::spawn(commands, cx),
        FrontPage::Lobby => lobby::spawn(commands, cx),
        FrontPage::Campaign => campaign::spawn(commands, cx),
        FrontPage::Credits => credits::spawn(commands, cx),
        FrontPage::ChooseFilm => films::spawn(commands, cx),
        FrontPage::Scoring => score::spawn(commands, cx),
        _ => start::spawn(commands, cx),
    }
}

/// One page and the next are two, though the game keeps both under one name.
fn face(front: &Front) -> u8 {
    use crate::campaign::Screen;
    match front.page {
        FrontPage::Loading => 1,
        FrontPage::Staging => 2,
        FrontPage::Lobby => 3,
        FrontPage::Credits => 4,
        FrontPage::ChooseFilm => 5,
        FrontPage::Scoring => 6,
        FrontPage::Campaign => match front.campaign.screen {
            Screen::Missions => 7,
            Screen::Choose => 8,
            Screen::Debriefing => 9,
            _ => 10,
        },
        _ => 0,
    }
}

#[derive(Resource, Default)]
pub struct PageRefs {
    root: Option<Entity>,
    sig: Option<u64>,
    page: Option<std::mem::Discriminant<FrontPage>>,
    turn: u32,
    /// Which page it is, whatever it shows.
    face: u8,
    modal: Option<Entity>,
    modal_sig: Option<u64>,
    modal_kind: u64,
    /// The options lay over it all.
    covered: bool,
}

#[allow(clippy::too_many_arguments)]
pub fn sync_pages(
    mut commands: Commands,
    mut refs: ResMut<PageRefs>,
    front: Res<Front>,
    state: Res<ModernUiState>,
    (settings, fonts, art): (Option<Res<VisualSettings>>, Option<Res<ModernFonts>>, Option<Res<FieldArt>>),
    (mut atlas, mut gallery, mut renderer, mut page_ui): (ResMut<Atlas>, ResMut<Gallery>, ResMut<UiRenderer>, ResMut<PageUi>),
    mut images: ResMut<Assets<Image>>,
    ui_scale: Res<UiScale>,
    windows: Query<&Window, With<PrimaryWindow>>,
) {
    let (Some(settings), Some(fonts), Some(art)) = (settings, fonts, art) else { return };
    let active = modern_replaces_legacy(&settings, &front, &state);
    let scale = ui_scale.0.max(0.25);
    let window = windows.single().map(|w| Vec2::new(w.width().max(1.0), w.height().max(1.0)) / scale).unwrap_or(Vec2::new(1920.0, 1080.0));

    let page = std::mem::discriminant(&front.page);
    if refs.page != Some(page) {
        refs.page = Some(page);
        refs.turn = refs.turn.wrapping_add(1);
        page_ui.leave_page();
    }
    let mut cx = Cx {
        kit: Kit::page(window, &fonts, &art),
        front: &front,
        state: &state,
        atlas: atlas.bypass_change_detection(),
        gallery: &mut gallery,
        images: images.bypass_change_detection(),
        renderer: &mut renderer,
        ui: &page_ui,
        film: settings.menu_film,
        turn: refs.turn,
    };

    // The options lie over a page and need no words behind them.
    if active && covers(&front.page) && !worldmap::shown(&front) && !state.settings_open {
        let sig = page_sig(&mut cx);
        if refs.root.is_none() || refs.sig != Some(sig) {
            let (new, face) = (page_spawn(&mut commands, &mut cx), face(&front));
            if let Some(old) = refs.root.replace(new) {
                if refs.face == face {
                    motion::redraw(&mut commands, old, new);
                } else {
                    motion::turn(&mut commands, old, new);
                }
            } else if refs.covered {
                motion::show(&mut commands, new);
            }
            (refs.sig, refs.face) = (Some(sig), face);
        }
    } else if let Some(old) = refs.root.take() {
        if state.settings_open {
            motion::stay(&mut commands, old, 0.25);
        } else {
            motion::close(&mut commands, old, if front.page == FrontPage::Game { 0.4 } else { 0.24 });
        }
        refs.sig = None;
    }
    let uncovered = std::mem::replace(&mut refs.covered, state.settings_open) && !state.settings_open;

    cx.kit = Kit::new(window, scale, &fonts, &art);
    let sig = (active && !state.settings_open).then(|| boxes::sig(&cx)).flatten();
    match sig {
        Some(sig) if refs.modal.is_none() || refs.modal_sig != Some(sig) => {
            let (old, kind) = (refs.modal.take(), boxes::kind(&cx));
            refs.modal = boxes::spawn(&mut commands, &cx);
            match (old, refs.modal) {
                (Some(old), Some(new)) if refs.modal_kind == kind => motion::redraw(&mut commands, old, new),
                (old, new) => {
                    if let Some(old) = old {
                        motion::leave(&mut commands, old, 0.12);
                    }
                    match new {
                        Some(new) if uncovered => motion::show(&mut commands, new),
                        Some(new) => motion::open(&mut commands, new, 0.0, 14.0),
                        None => {}
                    }
                }
            }
            (refs.modal_sig, refs.modal_kind) = (Some(sig), kind);
        }
        Some(_) => {}
        None => {
            if let Some(old) = refs.modal.take() {
                if state.settings_open {
                    motion::stay(&mut commands, old, 0.25);
                } else {
                    motion::leave(&mut commands, old, 0.12);
                }
            }
            refs.modal_sig = None;
        }
    }
}

/// One of a menu's large words, the lamp behind it when it is chosen. Gives the
/// button and the word in it.
pub fn menu_item(k: &Kit, p: &mut ChildSpawnerCommands, words: &str, px: f32, tall: f32, on: bool, hint: Option<&str>, action: MenuAction) -> [Entity; 2] {
    let mut made = [Entity::PLACEHOLDER; 2];
    let rest = if on { super::kit::BRIGHT } else { super::look::LINEN.with_alpha(0.60) };
    p.spawn(Node { height: k.px(tall), align_items: AlignItems::Center, flex_shrink: 0.0, ..default() }).with_children(|r| {
        let mut button = r.spawn((
            super::theme::interactive_btn(),
            Node { height: k.px(tall), padding: UiRect::horizontal(k.px(30.0)), margin: UiRect::left(k.px(-30.0)), align_items: AlignItems::Center, flex_shrink: 0.0, ..default() },
            action,
        ));
        made[0] = button.id();
        button.with_children(|b| {
            k.glow(b, false, px * 1.3, tall * 0.42);
            made[1] = k.warm(b, words, k.disp(px), rest, super::kit::BRIGHT);
            if let Some(hint) = hint {
                // Beside the word, seen while the pointer is on it.
                b.spawn((Node { position_type: PositionType::Absolute, left: Val::Percent(100.0), top: Val::Px(0.0), height: Val::Percent(100.0), align_items: AlignItems::Center, padding: UiRect::left(k.px(26.0)), ..default() }, bevy::ui::FocusPolicy::Pass))
                    .with_children(|h| {
                        let ink = Color::srgb_u8(0xE4, 0xDA, 0xC7);
                        k.warm(h, hint, k.text(22.0), ink.with_alpha(0.0), ink);
                    });
            }
        });
    });
    made
}

/// The map from above, standing on its corner, with a numbered square where each
/// side starts. `starts` are shares of the picture from its top left.
pub fn map_diamond(k: &Kit, p: &mut ChildSpawnerCommands, node: Node, picture: Option<Handle<Image>>, size: f32, starts: &[(Vec2, Color, String)]) {
    let side = size * std::f32::consts::FRAC_1_SQRT_2;
    p.spawn(Node { width: k.px(size), height: k.px(size), flex_shrink: 0.0, ..node }).with_children(|m| {
        let mut square = m.spawn((
            k.at((size - side) * 0.5, (size - side) * 0.5, side, side),
            UiTransform::from_rotation(Rot2::degrees(45.0)),
            BackgroundColor(super::look::TROUGH),
            Outline { width: Val::Px(1.0), offset: Val::Px(0.0), color: Color::srgb_u8(0x14, 0x10, 0x0C) },
            BoxShadow::new(super::look::shade(0.6), Val::Px(0.0), Val::Px(0.0), Val::Px(0.0), k.px(26.0)),
            bevy::ui::FocusPolicy::Pass,
        ));
        if let Some(img) = picture {
            square.insert(ImageNode { image: img, color: Color::srgb(0.90, 0.90, 0.90), image_mode: bevy::ui::widget::NodeImageMode::Stretch, ..default() });
        }
        let mark = (size * 0.10).clamp(22.0, 34.0);
        for (at, color, words) in starts {
            let d = (*at - Vec2::splat(0.5)) * side * std::f32::consts::FRAC_1_SQRT_2;
            let c = Vec2::new(d.x - d.y, d.x + d.y) + Vec2::splat(size * 0.5) - Vec2::splat(mark * 0.5);
            m.spawn((
                Node { align_items: AlignItems::Center, justify_content: JustifyContent::Center, border: UiRect::all(k.px(2.0)), ..k.at(c.x, c.y, mark, mark) },
                BackgroundColor(*color),
                BorderColor::all(super::look::LINEN),
                BoxShadow::new(super::look::shade(0.6), Val::Px(0.0), k.px(2.0), Val::Px(0.0), k.px(6.0)),
                bevy::ui::FocusPolicy::Pass,
            ))
            .with_children(|b| {
                k.say(b, words.clone(), k.bold(mark * 0.56), Color::WHITE);
            });
        }
    });
}

/// A nation's ribbon, as worn on a uniform.
pub fn ribbon(k: &Kit, p: &mut ChildSpawnerCommands, nation: &str) {
    let c = Color::srgb_u8;
    let (ground, stripes): (Color, &[(Color, f32, f32)]) = match nation.to_ascii_lowercase().as_str() {
        "rus" => (c(0xC9, 0x32, 0x2A), &[(c(0xD9, 0xAE, 0x43), 8.0, 16.0), (c(0xD9, 0xAE, 0x43), 84.0, 92.0)]),
        "usa" => (c(0x2A, 0x4A, 0x86), &[(c(0xED, 0xE7, 0xDA), 24.0, 34.0), (c(0xB9, 0x3A, 0x32), 34.0, 66.0), (c(0xED, 0xE7, 0xDA), 66.0, 76.0)]),
        "gbr" => (c(0xB9, 0x3A, 0x32), &[(c(0xED, 0xE7, 0xDA), 22.0, 34.0), (c(0x27, 0x40, 0x7A), 34.0, 66.0), (c(0xED, 0xE7, 0xDA), 66.0, 78.0)]),
        "ger" => (c(0x15, 0x13, 0x0F), &[(c(0xED, 0xE7, 0xDA), 20.0, 32.0), (c(0xB4, 0x32, 0x2A), 32.0, 68.0), (c(0xED, 0xE7, 0xDA), 68.0, 80.0)]),
        "jpn" => (c(0xED, 0xE7, 0xDA), &[(c(0xC2, 0x2F, 0x2A), 36.0, 64.0), (c(0xC2, 0x2F, 0x2A), 6.0, 12.0), (c(0xC2, 0x2F, 0x2A), 88.0, 94.0)]),
        _ => (super::look::TROUGH, &[]),
    };
    p.spawn((
        Node { width: k.px(46.0), height: k.px(14.0), flex_shrink: 0.0, ..default() },
        BackgroundColor(ground),
        Outline { width: Val::Px(1.0), offset: Val::Px(0.0), color: super::look::light(0.34) },
        bevy::ui::FocusPolicy::Pass,
    ))
    .with_children(|r| {
        for (color, from, to) in stripes {
            r.spawn((Node { position_type: PositionType::Absolute, left: Val::Percent(*from), width: Val::Percent(to - from), top: Val::Px(0.0), bottom: Val::Px(0.0), ..default() }, BackgroundColor(*color)));
        }
    });
}

pub fn plugin(app: &mut App) {
    app.init_resource::<PageRefs>()
        .init_resource::<Atlas>()
        .init_resource::<PageUi>()
        .add_systems(Update, (super::atlas::update, parts::page_actions, parts::scroll_parts).before(sync_pages))
        .add_plugins((setup::plugin, lobby::plugin, campaign::plugin, credits::plugin, editor::plugin, films::plugin, score::plugin, worldmap::plugin));
}
