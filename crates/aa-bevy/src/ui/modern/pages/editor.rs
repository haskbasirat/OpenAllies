//! The map editor. The editor lays its page out itself and tests the pointer
//! against it (`ui/editor/modern_ui.rs`); here its written pieces become the
//! interface's nodes. The map lies below, in the legacy layer.
use super::super::kit::{BRIGHT, PROSE, ROW, STRAP_INK, TOP};
use super::super::look;
use super::*;
use crate::ui::editor::{Brush, Face, Ink, Piece, Sheet, Side};
use aa_ui::layout::Rect;
use bevy::ui::FocusPolicy;
use bevy::ui::widget::NodeImageMode;

const FOOT: f32 = 108.0;
/// The ground's pictures repeat after so many design pixels.
const TILE: f32 = 104.0;

/// The page's nodes, and what they were built from.
#[derive(Resource, Default)]
struct EditorPage {
    built: Option<Built>,
}

struct Built {
    root: Entity,
    stage: Entity,
    /// Where the map lies; nothing on it reaches past its edge.
    map: Entity,
    marks: Entity,
    brush: Entity,
    line: Entity,
    page: Entity,
    window: Vec2,
    page_turn: u32,
    marks_turn: u32,
    /// Pictures that were not read yet when the page was built.
    waiting: Vec<String>,
}

fn colour(ink: Ink) -> Color {
    match ink {
        Ink::Bright => BRIGHT,
        Ink::Linen => look::LINEN,
        Ink::Quiet => look::LINEN.with_alpha(0.84),
        Ink::Row => ROW,
        Ink::Prose => PROSE,
        Ink::Dim => look::DIM,
        Ink::Off => look::OFF,
        Ink::Web => look::WEB,
        Ink::Warn => look::WARN,
        Ink::Strap => STRAP_INK,
        Ink::Light(a) => look::light(a),
        Ink::Shade(a) => look::shade(a),
        Ink::Rgb(r, g, b) => Color::srgb_u8(r, g, b),
    }
}

fn place(k: &Kit, r: Rect) -> Node {
    k.at(r.l, r.t, r.width(), r.height())
}

/// One layer over the whole of its parent.
fn layer() -> Node {
    Node { position_type: PositionType::Absolute, width: Val::Percent(100.0), height: Val::Percent(100.0), ..default() }
}

fn stretched(image: Handle<Image>, color: Color) -> ImageNode {
    ImageNode { image, color, image_mode: NodeImageMode::Stretch, ..default() }
}

/// One line of words in its place.
fn words(k: &Kit, p: &mut ChildSpawnerCommands, at: Rect, side: Side, words: &str, font: TextFont, color: Color) {
    let justify = match side {
        Side::Left => JustifyContent::FlexStart,
        Side::Middle => JustifyContent::Center,
        Side::Right => JustifyContent::FlexEnd,
    };
    p.spawn((Node { align_items: AlignItems::Center, justify_content: justify, ..place(k, at) }, FocusPolicy::Pass)).with_children(|w| {
        k.say(w, words, font, color);
    });
}

/// Builds one piece. `picture` reads one of the game's own.
fn piece(k: &Kit, p: &mut ChildSpawnerCommands, piece: &Piece, picture: &mut dyn FnMut(&str) -> Option<Handle<Image>>) {
    match piece {
        Piece::Fill { at, ink } => {
            p.spawn((place(k, *at), BackgroundColor(colour(*ink)), FocusPolicy::Pass));
        }
        Piece::Glow { at, light } => {
            p.spawn((place(k, *at), stretched(k.art.glow.clone(), Color::WHITE.with_alpha(*light)), FocusPolicy::Pass));
        }
        Piece::Band { at, light } => {
            p.spawn((place(k, *at), stretched(k.art.band.clone(), Color::WHITE.with_alpha(*light)), FocusPolicy::Pass));
        }
        Piece::Strap { at, light } if *light > 0.0 => {
            p.spawn((
                place(k, *at),
                stretched(k.art.strap.clone(), Color::srgb(*light, *light, *light)),
                BoxShadow::new(look::shade(0.45), Val::Px(0.0), k.px(6.0), Val::Px(0.0), k.px(18.0)),
                FocusPolicy::Pass,
            ));
        }
        Piece::Strap { at, .. } => {
            p.spawn((place(k, *at), BackgroundColor(look::TROUGH), FocusPolicy::Pass));
        }
        Piece::Words { at, words: t, face, px, ink, side } => {
            let font = match face {
                Face::Show => k.disp(*px),
                Face::Text => k.text(*px),
                Face::Bold => k.bold(*px),
            };
            words(k, p, *at, *side, t, font, colour(*ink));
        }
        Piece::Icon { at, name, turn, ink } => {
            p.spawn((place(k, *at), UiTransform::from_rotation(Rot2::degrees(*turn)), FocusPolicy::Pass)).with_children(|i| k.icon(i, name, at.width(), colour(*ink)));
        }
        Piece::Ground { at, picture: path, colour: c, on } => {
            if *on {
                p.spawn((k.at(at.l - 62.0, at.t - 44.0, at.width() + 124.0, at.height() + 88.0), stretched(k.art.glow.clone(), Color::WHITE.with_alpha(0.75)), FocusPolicy::Pass));
            }
            let mut e = p.spawn((Node { overflow: Overflow::clip(), ..place(k, *at) }, BackgroundColor(Color::srgb_u8(c[0], c[1], c[2])), FocusPolicy::Pass));
            if *on {
                e.insert(Outline { width: k.px(3.0), offset: Val::Px(0.0), color: Color::srgb_u8(0xFF, 0xE9, 0xBF) });
            } else {
                e.insert(Outline { width: Val::Px(1.0), offset: Val::Px(0.0), color: look::light(0.20) });
            }
            if let Some(image) = path.as_deref().and_then(picture) {
                e.with_children(|g| {
                    for y in 0..(at.height() / TILE).ceil() as i32 {
                        for x in 0..(at.width() / TILE).ceil() as i32 {
                            // A little over its place, or a seam shows in a small window.
                            g.spawn((k.at(x as f32 * TILE, y as f32 * TILE, TILE + 1.5, TILE + 1.5), stretched(image.clone(), Color::WHITE), FocusPolicy::Pass));
                        }
                    }
                });
            }
        }
        Piece::Slider { at, share } => {
            let mid = (at.t + at.b) * 0.5;
            let knob = at.l + at.width() * share;
            p.spawn((k.at(at.l, mid - 3.0, at.width(), 6.0), BackgroundColor(look::TROUGH), FocusPolicy::Pass));
            p.spawn((k.at(at.l, mid - 3.0, knob - at.l, 6.0), BackgroundColor(look::WEB), FocusPolicy::Pass));
            p.spawn((
                k.at(knob - 7.0, mid - 15.0, 14.0, 30.0),
                BackgroundColor(look::LINEN),
                BoxShadow::new(look::shade(0.5), Val::Px(0.0), k.px(2.0), Val::Px(0.0), k.px(6.0)),
                FocusPolicy::Pass,
            ));
        }
        Piece::Switch { at, on } => {
            let mut track = p.spawn((place(k, *at), FocusPolicy::Pass));
            if *on {
                track.insert(stretched(k.art.strap.clone(), Color::srgb(0.80, 0.78, 0.74)));
            } else {
                track.insert(BackgroundColor(look::TROUGH));
            }
            let l = if *on { at.r - 26.0 } else { at.l };
            p.spawn((
                k.at(l, at.t, 26.0, at.height()),
                BackgroundColor(if *on { look::LINEN } else { Color::srgb_u8(0x9A, 0x8F, 0x7D) }),
                BoxShadow::new(look::shade(0.45), Val::Px(0.0), k.px(1.0), Val::Px(0.0), k.px(5.0)),
                FocusPolicy::Pass,
            ));
        }
        Piece::Start { at, number, colour: c, on } => {
            let mut e = p.spawn((
                Node { align_items: AlignItems::Center, justify_content: JustifyContent::Center, border: UiRect::all(k.px(2.0)), ..place(k, *at) },
                BackgroundColor(Color::srgb_u8(c[0], c[1], c[2])),
                BorderColor::all(look::LINEN),
                BoxShadow::new(look::shade(0.6), Val::Px(0.0), k.px(2.0), Val::Px(0.0), k.px(6.0)),
                FocusPolicy::Pass,
            ));
            if *on {
                e.insert(Outline { width: k.px(3.0), offset: k.px(2.0), color: Color::srgb_u8(0xFF, 0xE9, 0xBF) });
            }
            e.with_children(|b| {
                k.say(b, number.to_string(), k.bold(at.width() * 0.56), if c[0] > 0xC8 && c[1] > 0x90 { STRAP_INK } else { Color::WHITE });
            });
        }
        Piece::Card { at } => {
            p.spawn((
                Node { border_radius: BorderRadius::all(k.px(3.0)), ..place(k, *at) },
                BackgroundGradient::from(LinearGradient::to_bottom(vec![
                    ColorStop::percent(Color::srgb_u8(0x28, 0x22, 0x1B), 0.0),
                    ColorStop::percent(Color::srgb_u8(0x1C, 0x18, 0x13), 46.0),
                    ColorStop::percent(Color::srgb_u8(0x15, 0x12, 0x0E), 100.0),
                ])),
                BackgroundColor(Color::srgb_u8(0x1C, 0x18, 0x13)),
                Outline { width: Val::Px(1.0), offset: Val::Px(0.0), color: look::light(0.13) },
                BoxShadow::new(look::shade(0.7), Val::Px(0.0), k.px(24.0), Val::Px(0.0), k.px(70.0)),
                FocusPolicy::Pass,
            ));
        }
        Piece::Veil => {
            let side = ((k.window.x - 1920.0 * k.s.0) * 0.5).max(0.0);
            p.spawn((
                Node { position_type: PositionType::Absolute, left: Val::Px(-side), top: Val::Px(0.0), width: Val::Px(k.window.x), height: Val::Percent(100.0), ..default() },
                BackgroundColor(look::shade(0.68)),
                FocusPolicy::Pass,
            ));
        }
    }
}

/// The brush's soft light, in its place.
fn brush_node(k: &Kit, b: &Brush) -> Node {
    Node { border: UiRect::all(k.px(2.5)), border_radius: if b.round { BorderRadius::all(Val::Percent(50.0)) } else { BorderRadius::all(k.px(2.0)) }, ..place(k, b.at) }
}

/// The dark bars above and below, and the empty places for the rest.
fn build(commands: &mut Commands, k: &Kit, sheet: &Sheet) -> Built {
    let root = commands.spawn((Node { overflow: Overflow::clip(), ..layer() }, GlobalZIndex(45), FocusPolicy::Pass)).id();
    let at = |c: u32, p: f32| ColorStop::percent(Color::srgb_u8((c >> 16) as u8, (c >> 8) as u8, c as u8), p);
    let bar = |top: Val, bottom: Val, high: f32| Node { position_type: PositionType::Absolute, left: Val::Px(0.0), right: Val::Px(0.0), top, bottom, height: k.px(high), ..default() };
    let head = commands
        .spawn((bar(Val::Px(0.0), Val::Auto, TOP), BackgroundGradient::from(LinearGradient::to_bottom(vec![at(0x13_100D, 0.0), at(0x19_1611, 100.0)])), FocusPolicy::Pass))
        .id();
    let foot = commands
        .spawn((
            Node { border: UiRect::top(Val::Px(1.0)), ..bar(Val::Auto, Val::Px(0.0), FOOT) },
            BackgroundGradient::from(LinearGradient::to_bottom(vec![at(0x25_201A, 0.0), at(0x19_1611, 34.0), at(0x13_100D, 100.0)])),
            BorderColor::all(look::HAIR),
            FocusPolicy::Pass,
        ))
        .id();
    let stage = commands
        .spawn((
            Node { position_type: PositionType::Absolute, left: Val::Px(((k.window.x - 1920.0 * k.s.0) * 0.5).max(0.0)), top: Val::Px(0.0), width: k.px(1920.0), height: Val::Percent(100.0), ..default() },
            FocusPolicy::Pass,
        ))
        .id();
    let map = commands.spawn((Node { overflow: Overflow::clip(), ..place(k, sheet.map) }, FocusPolicy::Pass)).id();
    let marks = commands.spawn((layer(), FocusPolicy::Pass)).id();
    let brush = commands
        .spawn((
            Node::default(),
            Visibility::Hidden,
            BorderColor::all(Color::NONE),
            BackgroundColor(Color::srgba(1.0, 0.925, 0.745, 0.055)),
            Outline { width: k.px(1.5), offset: Val::Px(0.0), color: Color::srgba(0.157, 0.118, 0.055, 0.6) },
            FocusPolicy::Pass,
        ))
        .id();
    let font = k.text(19.0);
    let line = commands
        .spawn((
            Text::new(""),
            font,
            TextColor(look::DIM),
            TextLayout::new(Justify::Left, LineBreak::NoWrap),
            Node { position_type: PositionType::Absolute, left: k.px(305.0), bottom: k.px(FOOT * 0.5 - 13.0), ..default() },
            FocusPolicy::Pass,
        ))
        .id();
    let page = commands.spawn((layer(), FocusPolicy::Pass)).id();
    commands.entity(map).add_children(&[marks, brush]);
    commands.entity(stage).add_children(&[map, line, page]);
    commands.entity(root).add_children(&[head, foot, stage]);
    Built { root, stage, map, marks, brush, line, page, window: k.window, page_turn: 0, marks_turn: 0, waiting: Vec::new() }
}

/// Keeps the page as the editor has laid it out.
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
fn sync(
    mut commands: Commands,
    mut page: ResMut<EditorPage>,
    front: Res<Front>,
    state: Res<ModernUiState>,
    (settings, fonts, art): (Option<Res<VisualSettings>>, Option<Res<ModernFonts>>, Option<Res<FieldArt>>),
    mut renderer: ResMut<UiRenderer>,
    ui_scale: Res<UiScale>,
    windows: Query<&Window, With<PrimaryWindow>>,
    mut nodes: Query<(&mut Node, &mut Visibility, &mut BorderColor)>,
    mut lines: Query<&mut Text>,
) {
    let (Some(settings), Some(fonts), Some(art)) = (settings, fonts, art) else { return };
    let page = &mut *page;
    let sheet = front.editor_sheet().filter(|s| s.page_turn > 0 && settings.modern_ui() && !state.settings_open);
    let Some(sheet) = sheet else {
        if let Some(old) = page.built.take() {
            commands.entity(old.root).despawn();
        }
        return;
    };
    let window = windows.single().map(|w| Vec2::new(w.width().max(1.0), w.height().max(1.0))).unwrap_or(Vec2::new(1920.0, 1080.0)) / ui_scale.0.max(0.25);
    if page.built.as_ref().is_some_and(|b| b.window != window)
        && let Some(old) = page.built.take()
    {
        commands.entity(old.root).despawn();
    }
    let k = Kit::page(window, &fonts, &art);
    let b = page.built.get_or_insert_with(|| build(&mut commands, &k, sheet));

    let data = &front.ui.store.root;
    let mut read = |path: &str| super::super::hud::fetch_ui_icon(&mut renderer, data, None, path, Finish::Smooth);
    if b.page_turn != sheet.page_turn || b.waiting.iter().any(|p| read(p).is_some()) {
        b.page_turn = sheet.page_turn;
        b.waiting.clear();
        let fresh = commands.spawn((layer(), FocusPolicy::Pass)).id();
        commands.entity(fresh).with_children(|p| {
            let mut picture = |path: &str| {
                let image = read(path);
                if image.is_none() {
                    b.waiting.push(path.to_owned());
                }
                image
            };
            for one in &sheet.page {
                piece(&k, p, one, &mut picture);
            }
        });
        commands.entity(b.page).despawn();
        commands.entity(b.stage).add_child(fresh);
        b.page = fresh;
    }
    if b.marks_turn != sheet.marks_turn {
        b.marks_turn = sheet.marks_turn;
        let fresh = commands.spawn((layer(), FocusPolicy::Pass)).id();
        commands.entity(fresh).with_children(|p| {
            for one in &sheet.marks {
                piece(&k, p, one, &mut |_| None);
            }
        });
        commands.entity(b.marks).despawn();
        commands.entity(b.map).add_child(fresh).insert(Node { overflow: Overflow::clip(), ..place(&k, sheet.map) });
        b.marks = fresh;
    }
    if let Ok(mut text) = lines.get_mut(b.line)
        && text.0 != sheet.line
    {
        text.0.clone_from(&sheet.line);
    }
    if let Ok((mut node, mut seen, mut rim)) = nodes.get_mut(b.brush) {
        seen.set_if_neq(if sheet.brush.is_some() { Visibility::Inherited } else { Visibility::Hidden });
        if let Some(brush) = &sheet.brush {
            node.set_if_neq(brush_node(&k, brush));
            rim.set_if_neq(BorderColor::all(colour(brush.ink)));
        }
    }
}

pub fn plugin(app: &mut App) {
    app.init_resource::<EditorPage>().add_systems(Update, sync.after(crate::ui::front::frame).before(crate::ui::render::paint));
}
