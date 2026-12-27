//! What the menus are made of: straps of webbing for the one main action, plain
//! words for the rest, rows that light up, switches, frames, bars and dialogs.
//!
//! Each piece lights itself; a screen adds only its action component, which its
//! own handler reads together with `Interaction`. Sizes are design pixels at
//! 1920x1080 (see [`look::Scale`]).

use super::ModernUiBlocksWorld;
use super::look::{self, FieldArt, Scale};
use super::theme::{self, ModernFonts};
use bevy::prelude::*;
use bevy::text::LineBreak;
use bevy::ui::FocusPolicy;
use bevy::ui::widget::NodeImageMode;

/// The dark words on a strap.
pub const STRAP_INK: Color = Color::srgb_u8(0x1C, 0x18, 0x12);
/// Running text on a menu.
pub const PROSE: Color = Color::srgb_u8(0xE0, 0xD6, 0xC3);
/// A row's words before it is chosen, and a chosen or hovered row's.
pub const ROW: Color = Color::srgb_u8(0xCF, 0xC4, 0xAF);
pub const BRIGHT: Color = Color::srgb_u8(0xFF, 0xF6, 0xE6);
/// The header's and the footer's height, and the page's side margin.
pub const TOP: f32 = 84.0;
pub const FOOT: f32 = 108.0;
pub const SIDE: f32 = 96.0;

/// A row that lights up from the left: half under the pointer, whole when chosen.
#[derive(Component, Clone, Copy, Debug)]
pub struct Band {
    pub on: bool,
}

/// The lamp of a button, as its own child.
#[derive(Component, Clone, Copy, Debug)]
pub struct Glow {
    pub on: bool,
}

/// A scene picture that moves slowly closer.
#[derive(Component, Clone, Copy, Debug)]
pub struct Drift;

/// A strap of webbing: a button's main action.
#[derive(Component, Clone, Copy, Debug)]
pub struct Strap;

/// Words or an icon that brighten with the button they lie on.
#[derive(Component, Clone, Copy, Debug)]
pub struct Warm {
    pub rest: Color,
    pub hot: Color,
}

/// The handle of a switch, and how far it goes from one end to the other.
#[derive(Component, Clone, Copy, Debug)]
pub struct Knob {
    pub on: bool,
    pub travel: f32,
}

#[derive(Clone, Copy)]
pub struct Kit<'a> {
    pub s: Scale,
    /// What the interface has to lay out in, in its own pixels.
    pub window: Vec2,
    pub fonts: &'a ModernFonts,
    pub art: &'a FieldArt,
}

impl<'a> Kit<'a> {
    /// For what lies over a page or a battle (dialogs, lists): readable on a
    /// small screen, and larger with the player's interface size while it fits.
    /// `window` is the window divided by that size.
    pub fn new(window: Vec2, ui_scale: f32, fonts: &'a ModernFonts, art: &'a FieldArt) -> Self {
        Self { s: Scale::of(window * ui_scale).within(window), window, fonts, art }
    }

    /// For a whole page: the 1920x1080 design, as large as fits the window.
    pub fn page(window: Vec2, fonts: &'a ModernFonts, art: &'a FieldArt) -> Self {
        Self { s: Scale((window.x / 1920.0).min(window.y / 1080.0).clamp(0.3, 4.0)), window, fonts, art }
    }

    /// The page's side margin: on a wide screen the 1920 middle keeps the
    /// words together.
    pub fn side(&self) -> f32 {
        SIDE + ((self.window.x / self.s.0 - 1920.0) * 0.5).max(0.0)
    }

    /// The page's middle, 1920 wide and as high as the window: place its
    /// contents with [`Kit::at`].
    pub fn stage(&self, p: &mut ChildSpawnerCommands, fill: impl FnOnce(&mut ChildSpawnerCommands)) {
        p.spawn((
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(((self.window.x - 1920.0 * self.s.0) * 0.5).max(0.0)),
                top: Val::Px(0.0),
                width: self.px(1920.0),
                height: Val::Percent(100.0),
                ..default()
            },
            FocusPolicy::Pass,
        ))
        .with_children(fill);
    }

    /// The page's scene picture over the whole window, never stretched.
    /// `drift` moves slowly closer, for the menus one stays on.
    pub fn scene(&self, p: &mut ChildSpawnerCommands, name: &str, drift: bool) -> Entity {
        let (w, h) = (self.window.x, self.window.y);
        let k = (w / 16.0).max(h / 9.0);
        let (iw, ih) = (k * 16.0, k * 9.0);
        let mut e = p.spawn((
            ImageNode { image: self.art.scene(name), image_mode: NodeImageMode::Stretch, ..default() },
            Node { position_type: PositionType::Absolute, left: Val::Px((w - iw) * 0.5), top: Val::Px((h - ih) * 0.5), width: Val::Px(iw), height: Val::Px(ih), ..default() },
            FocusPolicy::Pass,
        ));
        if drift {
            e.insert(Drift);
        }
        e.id()
    }

    /// The lamp behind the button `p` belongs to, reaching past its edges.
    /// Spawn it before the button's words.
    pub fn glow(&self, p: &mut ChildSpawnerCommands, on: bool, past_x: f32, past_y: f32) {
        p.spawn((
            ImageNode { image: self.art.glow.clone(), color: Color::WHITE.with_alpha(if on { 1.0 } else { 0.0 }), image_mode: NodeImageMode::Stretch, ..default() },
            Node { position_type: PositionType::Absolute, left: self.px(-past_x), right: self.px(-past_x), top: self.px(-past_y), bottom: self.px(-past_y), ..default() },
            Glow { on },
            FocusPolicy::Pass,
        ));
    }

    pub fn px(&self, v: f32) -> Val {
        self.s.px(v)
    }

    pub fn disp(&self, px: f32) -> TextFont {
        look::disp(self.fonts, self.s, px)
    }

    pub fn text(&self, px: f32) -> TextFont {
        look::text(self.fonts, self.s, px)
    }

    pub fn bold(&self, px: f32) -> TextFont {
        look::bold(self.fonts, self.s, px)
    }

    /// A place on the page, from its left and top.
    pub fn at(&self, l: f32, t: f32, w: f32, h: f32) -> Node {
        Node { position_type: PositionType::Absolute, left: self.px(l), top: self.px(t), width: self.px(w), height: self.px(h), ..default() }
    }

    pub fn row(&self, gap: f32) -> Node {
        Node { flex_direction: FlexDirection::Row, align_items: AlignItems::Center, column_gap: self.px(gap), ..default() }
    }

    pub fn column(&self, gap: f32) -> Node {
        Node { flex_direction: FlexDirection::Column, row_gap: self.px(gap), ..default() }
    }

    /// One line of words.
    pub fn say(&self, p: &mut ChildSpawnerCommands, words: impl Into<String>, font: TextFont, color: Color) -> Entity {
        let node = look::level();
        p.spawn((Text::new(words), font, TextColor(color), TextLayout::new(Justify::Left, LineBreak::NoWrap), node, FocusPolicy::Pass)).id()
    }

    /// Words that wrap at `width`.
    pub fn prose(&self, p: &mut ChildSpawnerCommands, words: impl Into<String>, px: f32, color: Color, width: f32) -> Entity {
        p.spawn((Text::new(words), self.text(px), TextColor(color), Node { max_width: self.px(width), ..default() }, FocusPolicy::Pass)).id()
    }

    /// Words that brighten with the button around them.
    pub fn warm(&self, p: &mut ChildSpawnerCommands, words: impl Into<String>, font: TextFont, rest: Color, hot: Color) -> Entity {
        let e = self.say(p, words, font, rest);
        p.commands().entity(e).insert(Warm { rest, hot });
        e
    }

    pub fn icon(&self, p: &mut ChildSpawnerCommands, name: &str, px: f32, color: Color) {
        p.spawn(look::icon(self.art, self.s, name, px, color));
    }

    /// The page's main action.
    pub fn strap(&self, p: &mut ChildSpawnerCommands, words: &str, width: f32, enabled: bool, action: impl Bundle) -> Entity {
        self.strap_sized(p, words, width, 64.0, 30.0, enabled, action)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn strap_sized(&self, p: &mut ChildSpawnerCommands, words: &str, width: f32, height: f32, px: f32, enabled: bool, action: impl Bundle) -> Entity {
        let node = Node {
            width: self.px(width),
            height: self.px(height),
            flex_shrink: 0.0,
            align_items: AlignItems::Center,
            justify_content: JustifyContent::Center,
            ..default()
        };
        let mut e = p.spawn(node);
        if enabled {
            e.insert((
                theme::interactive_btn(),
                ImageNode { image: self.art.strap.clone(), image_mode: NodeImageMode::Stretch, ..default() },
                Strap,
                BoxShadow::new(look::shade(0.45), Val::Px(0.0), self.px(6.0), Val::Px(0.0), self.px(18.0)),
                action,
            ));
        } else {
            e.insert(BackgroundColor(look::TROUGH));
        }
        e.with_children(|b| {
            self.say(b, words, self.disp(px), if enabled { STRAP_INK } else { look::OFF });
        });
        e.id()
    }

    /// A lesser action: only words.
    pub fn words(&self, p: &mut ChildSpawnerCommands, words: &str, px: f32, enabled: bool, action: impl Bundle) -> Entity {
        let mut e = p.spawn(Node { padding: UiRect::axes(self.px(18.0), self.px(12.0)), flex_shrink: 0.0, align_items: AlignItems::Center, ..default() });
        if enabled {
            e.insert((theme::interactive_btn(), action));
        }
        e.with_children(|b| {
            if enabled {
                self.warm(b, words, self.disp(px), look::LINEN.with_alpha(0.84), BRIGHT);
            } else {
                self.say(b, words, self.disp(px), look::OFF);
            }
        });
        e.id()
    }

    /// One of several pages or choices: the lamp stands behind the open one.
    pub fn tab(&self, p: &mut ChildSpawnerCommands, words: &str, px: f32, on: bool, action: impl Bundle) -> Entity {
        p.spawn((look::lamp(self.art, on), Node { padding: UiRect::axes(self.px(20.0), self.px(10.0)), flex_shrink: 0.0, ..default() }, action))
            .with_children(|b| {
                let rest = if on { look::LINEN } else { look::DIM };
                self.warm(b, words, self.disp(px), rest, look::LINEN);
            })
            .id()
    }

    /// An icon button, `side` wide.
    pub fn button(&self, p: &mut ChildSpawnerCommands, icon: &str, side: f32, px: f32, on: bool, action: impl Bundle) -> Entity {
        p.spawn((
            look::lamp(self.art, on),
            Node { width: self.px(side), height: self.px(side), flex_shrink: 0.0, align_items: AlignItems::Center, justify_content: JustifyContent::Center, ..default() },
            action,
        ))
        .with_children(|b| self.icon(b, icon, px, look::LINEN))
        .id()
    }

    /// A list's row, lit when chosen. Its words come from `fill`.
    pub fn line(&self, p: &mut ChildSpawnerCommands, height: f32, on: bool, action: impl Bundle, fill: impl FnOnce(&mut ChildSpawnerCommands)) -> Entity {
        p.spawn((
            theme::interactive_btn(),
            ImageNode {
                image: self.art.band.clone(),
                color: Color::WHITE.with_alpha(if on { 1.0 } else { 0.0 }),
                image_mode: NodeImageMode::Stretch,
                ..default()
            },
            Band { on },
            Node { width: Val::Percent(100.0), height: self.px(height), flex_shrink: 0.0, padding: UiRect::horizontal(self.px(18.0)), ..self.row(16.0) },
            action,
        ))
        .with_children(fill)
        .id()
    }

    /// A row's words.
    pub fn line_words(&self, p: &mut ChildSpawnerCommands, words: impl Into<String>, on: bool) -> Entity {
        let (font, rest) = if on { (self.bold(20.5), BRIGHT) } else { (self.text(20.5), ROW) };
        self.warm(p, words, font, rest, BRIGHT)
    }

    /// A value to choose from a list: the words and a small arrow.
    pub fn choice(&self, p: &mut ChildSpawnerCommands, words: impl Into<String>, font: TextFont, arrow: f32, action: impl Bundle) -> Entity {
        p.spawn((theme::interactive_btn(), Node { flex_shrink: 0.0, ..self.row(10.0) }, action))
            .with_children(|b| {
                self.warm(b, words, font, look::LINEN, Color::WHITE);
                self.icon(b, "f_down", arrow, look::WEB);
            })
            .id()
    }

    /// A switch, with its word before it.
    pub fn switch(&self, p: &mut ChildSpawnerCommands, on: bool, action: impl Bundle) -> Entity {
        p.spawn((theme::interactive_btn(), Node { flex_shrink: 0.0, ..self.row(14.0) }, action))
            .with_children(|b| {
                self.warm(b, if on { "On" } else { "Off" }, self.bold(20.0), if on { look::LINEN } else { look::DIM }, Color::WHITE);
                let mut track = b.spawn((
                    Node {
                        width: self.px(52.0),
                        height: self.px(30.0),
                        justify_content: if on { JustifyContent::FlexEnd } else { JustifyContent::FlexStart },
                        ..default()
                    },
                    FocusPolicy::Pass,
                ));
                if on {
                    track.insert(ImageNode { image: self.art.strap.clone(), color: Color::srgb(0.80, 0.78, 0.74), image_mode: NodeImageMode::Stretch, ..default() });
                } else {
                    track.insert(BackgroundColor(look::TROUGH));
                }
                track.with_children(|t| {
                    t.spawn((
                        Node { width: self.px(26.0), height: self.px(30.0), ..default() },
                        BackgroundColor(if on { look::LINEN } else { Color::srgb_u8(0x9A, 0x8F, 0x7D) }),
                        BoxShadow::new(look::shade(0.45), Val::Px(0.0), self.px(1.0), Val::Px(0.0), self.px(5.0)),
                        Knob { on, travel: self.s.f(26.0) },
                        FocusPolicy::Pass,
                    ));
                });
            })
            .id()
    }

    /// A setting: its name left, its value right.
    pub fn rule(&self, p: &mut ChildSpawnerCommands, name: &str, height: f32, value: impl FnOnce(&mut ChildSpawnerCommands)) {
        p.spawn(Node { width: Val::Percent(100.0), height: self.px(height), justify_content: JustifyContent::SpaceBetween, ..self.row(12.0) }).with_children(|r| {
            self.say(r, name, self.text(20.0), look::DIM);
            value(r);
        });
    }

    /// The words a player types into: a dark well with a line under it.
    pub fn field(&self, p: &mut ChildSpawnerCommands, words: &str, hint: &str, focused: bool, width: Val, action: impl Bundle) -> Entity {
        p.spawn((
            theme::interactive_btn(),
            Node {
                width,
                height: self.px(46.0),
                padding: UiRect::horizontal(self.px(16.0)),
                border: UiRect::bottom(self.px(2.0)),
                overflow: Overflow::clip(),
                ..self.row(0.0)
            },
            BackgroundColor(look::shade(0.62)),
            BorderColor::all(if focused { Color::srgb_u8(0xFF, 0xE6, 0xB4) } else { look::WEB.with_alpha(0.22) }),
            action,
        ))
        .with_children(|f| {
            if words.is_empty() && !focused {
                self.say(f, hint, self.text(20.0), Color::srgb_u8(0x97, 0x8B, 0x78));
            } else {
                self.say(f, if focused { format!("{words}|") } else { words.to_string() }, self.text(20.0), look::LINEN);
            }
        })
        .id()
    }

    /// A portrait in its frame, the owner's colour along its lower edge.
    pub fn frame(&self, p: &mut ChildSpawnerCommands, picture: Option<Handle<Image>>, w: f32, h: f32, colour: Option<Color>) -> Entity {
        p.spawn((
            Node { width: self.px(w), height: self.px(h), flex_shrink: 0.0, overflow: Overflow::clip(), ..default() },
            BackgroundColor(Color::srgb_u8(0x1B, 0x17, 0x13)),
            Outline { width: Val::Px(1.0), offset: self.px(6.0), color: look::light(0.15) },
            BoxShadow(vec![
                ShadowStyle { color: Color::srgb_u8(0x1A, 0x16, 0x12), x_offset: Val::Px(0.0), y_offset: Val::Px(0.0), spread_radius: self.px(6.0), blur_radius: Val::Px(0.0) },
                ShadowStyle { color: look::shade(0.5), x_offset: Val::Px(0.0), y_offset: self.px(14.0), spread_radius: Val::Px(0.0), blur_radius: self.px(30.0) },
            ]),
            FocusPolicy::Pass,
        ))
        .with_children(|f| {
            if let Some(img) = picture {
                f.spawn(look::picture(img, Val::Percent(100.0), Val::Percent(100.0), Color::WHITE));
            }
            if let Some(c) = colour {
                f.spawn((
                    Node { position_type: PositionType::Absolute, left: Val::Px(0.0), right: Val::Px(0.0), bottom: Val::Px(0.0), height: self.px(5.0), ..default() },
                    BackgroundColor(c),
                    FocusPolicy::Pass,
                ));
            }
        })
        .id()
    }

    /// The page's title bar. `right` stands at its other end.
    pub fn top_bar(&self, p: &mut ChildSpawnerCommands, title: &str, right: impl FnOnce(&mut ChildSpawnerCommands)) {
        p.spawn((
            Node { position_type: PositionType::Absolute, left: Val::Px(0.0), right: Val::Px(0.0), top: Val::Px(0.0), height: self.px(TOP), padding: UiRect::horizontal(self.px(self.side())), ..self.row(26.0) },
            BackgroundGradient::from(LinearGradient::to_bottom(vec![ColorStop::percent(Color::srgb_u8(0x13, 0x10, 0x0D), 0.0), ColorStop::percent(Color::srgb_u8(0x19, 0x16, 0x11), 100.0)])),
        ))
        .with_children(|b| {
            self.say(b, title, self.disp(34.0), look::LINEN);
            self.spring(b);
            right(b);
        });
    }

    /// The bar along the bottom, its pieces from left to right. Put
    /// [`Kit::spring`] between what stands left and what stands right.
    pub fn foot(&self, p: &mut ChildSpawnerCommands, height: f32, fill: impl FnOnce(&mut ChildSpawnerCommands)) {
        p.spawn((
            Node { position_type: PositionType::Absolute, left: Val::Px(0.0), right: Val::Px(0.0), bottom: Val::Px(0.0), height: self.px(height), padding: UiRect::horizontal(self.px(self.side())), border: UiRect::top(Val::Px(1.0)), ..self.row(10.0) },
            BackgroundGradient::from(LinearGradient::to_bottom(vec![
                ColorStop::percent(Color::srgb_u8(0x25, 0x20, 0x1A), 0.0),
                ColorStop::percent(Color::srgb_u8(0x19, 0x16, 0x11), 34.0),
                ColorStop::percent(Color::srgb_u8(0x13, 0x10, 0x0D), 100.0),
            ])),
            BorderColor::all(look::HAIR),
            ModernUiBlocksWorld,
        ))
        .with_children(fill);
    }

    pub fn spring(&self, p: &mut ChildSpawnerCommands) {
        p.spawn(Node { flex_grow: 1.0, ..default() });
    }

    /// The whole page: dark ground, and over it `picture` darkened by `veil`
    /// (0 clear, 1 black). Give the root its own marker components.
    pub fn root(&self, commands: &mut Commands, z: i32, marker: impl Bundle) -> Entity {
        commands
            .spawn((
                Node { position_type: PositionType::Absolute, width: Val::Percent(100.0), height: Val::Percent(100.0), overflow: Overflow::clip(), ..default() },
                BackgroundColor(Color::srgb_u8(0x14, 0x11, 0x0D)),
                GlobalZIndex(z),
                ModernUiBlocksWorld,
                marker,
            ))
            .id()
    }

    /// A shade from the left, for words over a picture: `full` and `gone` are
    /// shares of the width.
    pub fn shade_left(&self, p: &mut ChildSpawnerCommands, alpha: f32, full: f32, gone: f32) {
        let c = look::shade;
        p.spawn((
            Node { position_type: PositionType::Absolute, width: Val::Percent(100.0), height: Val::Percent(100.0), ..default() },
            BackgroundGradient::from(LinearGradient::to_right(vec![ColorStop::percent(c(alpha), full * 100.0), ColorStop::percent(c(0.0), gone * 100.0)])),
            FocusPolicy::Pass,
        ));
    }

    /// A box over the darkened screen: a title, its body, and its buttons at
    /// the lower right.
    #[allow(clippy::too_many_arguments)]
    pub fn dialog(&self, commands: &mut Commands, z: i32, marker: impl Bundle, title: &str, width: f32, body: impl FnOnce(&mut ChildSpawnerCommands), buttons: impl FnOnce(&mut ChildSpawnerCommands)) -> Entity {
        let root = commands
            .spawn((
                Node { position_type: PositionType::Absolute, width: Val::Percent(100.0), height: Val::Percent(100.0), align_items: AlignItems::Center, justify_content: JustifyContent::Center, ..default() },
                BackgroundColor(look::shade(0.68)),
                GlobalZIndex(z),
                // What lies under the box does not take the clicks that miss it.
                FocusPolicy::Block,
                ModernUiBlocksWorld,
                marker,
            ))
            .id();
        commands.entity(root).with_children(|p| {
            p.spawn(self.sheet(width)).with_children(|d| {
                if !title.is_empty() {
                    d.spawn((Text::new(title), self.disp(36.0), TextColor(BRIGHT), Node { margin: UiRect::bottom(self.px(14.0)), ..default() }));
                }
                body(d);
                d.spawn(Node { width: Val::Percent(100.0), justify_content: JustifyContent::FlexEnd, margin: UiRect::top(self.px(26.0)), ..self.row(8.0) }).with_children(buttons);
            });
        });
        root
    }

    /// The ground of a dialog or an open list.
    pub fn sheet(&self, width: f32) -> impl Bundle {
        (
            Node {
                width: self.px(width),
                padding: UiRect::new(self.px(40.0), self.px(40.0), self.px(32.0), self.px(28.0)),
                border_radius: BorderRadius::all(self.px(3.0)),
                ..self.column(0.0)
            },
            BackgroundGradient::from(LinearGradient::to_bottom(vec![
                ColorStop::percent(Color::srgb_u8(0x28, 0x22, 0x1B), 0.0),
                ColorStop::percent(Color::srgb_u8(0x1C, 0x18, 0x13), 46.0),
                ColorStop::percent(Color::srgb_u8(0x15, 0x12, 0x0E), 100.0),
            ])),
            BackgroundColor(Color::srgb_u8(0x1C, 0x18, 0x13)),
            Outline { width: Val::Px(1.0), offset: Val::Px(0.0), color: look::light(0.13) },
            BoxShadow::new(look::shade(0.7), Val::Px(0.0), self.px(24.0), Val::Px(0.0), self.px(70.0)),
            ModernUiBlocksWorld,
        )
    }

    /// A slider's track with its filling and handle. The parent node is the one
    /// to drag; it is `width` wide and 30 high.
    pub fn slider(&self, p: &mut ChildSpawnerCommands, frac: f32, width: f32, track: impl Bundle) -> Entity {
        let frac = frac.clamp(0.0, 1.0);
        p.spawn((theme::interactive_btn(), Node { width: self.px(width), height: self.px(30.0), flex_shrink: 0.0, ..default() }, track))
            .with_children(|t| {
                let bar = |w: Val, c: Color| {
                    (Node { position_type: PositionType::Absolute, left: Val::Px(0.0), top: self.px(12.0), width: w, height: self.px(6.0), ..default() }, BackgroundColor(c), FocusPolicy::Pass)
                };
                t.spawn(bar(Val::Percent(100.0), look::TROUGH));
                t.spawn(bar(Val::Percent(frac * 100.0), look::WEB));
                t.spawn((
                    Node {
                        position_type: PositionType::Absolute,
                        left: Val::Percent(frac * 100.0),
                        top: Val::Px(0.0),
                        width: self.px(14.0),
                        height: self.px(30.0),
                        margin: UiRect::left(Val::Px(-self.s.f(7.0))),
                        ..default()
                    },
                    BackgroundColor(look::LINEN),
                    BoxShadow::new(look::shade(0.5), Val::Px(0.0), self.px(2.0), Val::Px(0.0), self.px(6.0)),
                    FocusPolicy::Pass,
                ));
            })
            .id()
    }
}

/// Rows, straps and the words on them follow their button.
#[allow(deprecated, clippy::type_complexity)]
pub fn light_kit(
    time: Res<Time>,
    mut bands: Query<(&Interaction, &Band, &mut ImageNode), (Without<Strap>, Without<Glow>)>,
    mut straps: Query<(&Interaction, &mut ImageNode), (With<Strap>, Without<Band>, Without<Glow>)>,
    mut glows: Query<(&Glow, &ChildOf, &mut ImageNode)>,
    mut drifts: Query<&mut UiTransform, With<Drift>>,
    mut drifting: Local<f32>,
    mut words: Query<(Entity, &Warm, &mut TextColor)>,
    parents: Query<&ChildOf>,
    buttons: Query<&Interaction>,
) {
    let step = look::ease(time.delta_secs());
    // The menus share one slow move, whichever of them is open.
    if drifts.is_empty() {
        *drifting = 0.0;
    } else {
        *drifting = (*drifting + time.delta_secs() / 60.0).min(1.0);
    }
    let k = 1.0 + 0.07 * (1.0 - (1.0 - *drifting).powi(2));
    for mut t in &mut drifts {
        t.scale = Vec2::splat(k);
    }
    for (glow, up, mut img) in &mut glows {
        let want = match buttons.get(up.parent()) {
            Ok(Interaction::Pressed) => 0.45,
            _ if glow.on => 1.0,
            Ok(Interaction::Hovered) => 0.75,
            _ => 0.0,
        };
        let now = img.color.alpha();
        if (now - want).abs() > 0.004 {
            img.color.set_alpha(if (now - want).abs() < 0.02 { want } else { now + (want - now) * step });
        }
    }
    for (at, band, mut img) in &mut bands {
        let want = match at {
            _ if band.on => 1.0,
            Interaction::None => 0.0,
            _ => 0.5,
        };
        let now = img.color.alpha();
        if (now - want).abs() > 0.004 {
            img.color.set_alpha(if (now - want).abs() < 0.02 { want } else { now + (want - now) * step });
        }
    }
    for (at, mut img) in &mut straps {
        let k = match at {
            Interaction::None => 1.0,
            Interaction::Hovered => 1.13,
            Interaction::Pressed => 0.82,
        };
        let want = Color::srgb(k, k, k);
        if img.color != want {
            img.color = want;
        }
    }
    for (e, warm, mut color) in &mut words {
        let mut at = e;
        let mut lit = false;
        for _ in 0..4 {
            let Ok(up) = parents.get(at) else { break };
            at = up.parent();
            if let Ok(i) = buttons.get(at) {
                lit = *i != Interaction::None;
                break;
            }
        }
        let want = if lit { warm.hot } else { warm.rest };
        if color.0 != want {
            let (now, end) = (color.0.to_srgba(), want.to_srgba());
            let far = (now.red - end.red).abs() + (now.green - end.green).abs() + (now.blue - end.blue).abs() + (now.alpha - end.alpha).abs();
            color.0 = if far < 0.03 { want } else { now.mix(&end, step).into() };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_lit_row_never_reaches_for_a_strap() {
        let mut world = World::new();
        let mut schedule = Schedule::default();
        schedule.add_systems((light_kit, look::light_lamps));
        schedule.initialize(&mut world).expect("the lights' queries must be disjoint");
    }
}
