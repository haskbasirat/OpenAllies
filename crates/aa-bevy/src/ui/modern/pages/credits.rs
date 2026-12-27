//! The credits: OpenAllies first, then the people of the original game, as its
//! own file names them.
use super::super::kit::{BRIGHT, TOP};
use super::*;
use crate::ui::modern::look;
use aa_ui::credits::CreditNode;
use bevy::input::mouse::{MouseScrollUnit, MouseWheel};
use bevy::text::LineHeight;
use bevy::ui::FocusPolicy;

/// Whether this page is drawn here; the old one shows until it is.
pub const READY: bool = true;

const FOOT: f32 = super::super::kit::FOOT;
/// Design pixels a second. The game leaves the page by itself when its own roll
/// ends; this one is through before that.
const PACE: f32 = 56.0;
/// Seconds it stands still at first, and after a turn of the wheel.
const REST: f32 = 4.0;
const WIDE: f32 = 1728.0;

pub fn sig(cx: &mut Cx, h: &mut impl Hasher) {
    "credits".hash(h);
    cx.front.credits_snapshot().map(|c| c.nodes.len()).hash(h);
}

/// What the credits say, piece by piece.
#[derive(Debug, PartialEq, Eq)]
enum Piece {
    /// The people that follow worked together.
    Group(String),
    /// What they did, and their names.
    People(String, Vec<String>),
    /// A line on somebody else's work.
    Note(String),
}

/// The lines of the game's credits in pieces. It writes a group's name between
/// dashes; whose company it was does not stand over the names here.
fn pieces<'a>(lines: impl IntoIterator<Item = (&'a str, &'a str)>) -> Vec<Piece> {
    let mut out: Vec<Piece> = Vec::new();
    for (kind, words) in lines {
        let words = super::loading::tidy(words);
        let words = words.trim();
        if words.is_empty() {
            continue;
        }
        let kind = kind.to_ascii_lowercase();
        if let Some(group) = words.strip_prefix("--").and_then(|w| w.strip_suffix("--")) {
            let small = group.trim().to_lowercase();
            let name = if small.contains("timegate") || small.contains("axis & allies") {
                continue;
            } else if small.contains("atari") {
                if small.contains("europe") { "Publisher, Europe".to_string() } else { "Publisher".to_string() }
            } else {
                let mut c = small.chars();
                c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
            };
            out.push(Piece::Group(name));
        } else if kind.contains("header") {
            out.push(Piece::People(words.trim_end_matches(':').to_string(), Vec::new()));
        } else if kind.contains("namesleft") || kind.contains("copyright") {
            out.push(Piece::Note(words.to_string()));
        } else {
            let name = words.trim_matches(|c: char| c == '-' || c.is_whitespace()).to_string();
            match out.last_mut() {
                Some(Piece::People(_, names)) => names.push(name),
                _ => out.push(Piece::People(String::new(), vec![name])),
            }
        }
    }
    out
}

/// How far the credits have rolled, in design pixels.
#[derive(Resource)]
struct Roll {
    at: f32,
    rest: f32,
    ended: bool,
}

impl Default for Roll {
    fn default() -> Self {
        Self { at: 0.0, rest: REST, ended: false }
    }
}

/// The long page that rolls, and its scale.
#[derive(Component)]
struct Rolling(f32);

fn roll(
    mut front: ResMut<Front>,
    mut roll: ResMut<Roll>,
    time: Res<Time<Real>>,
    mut wheel: MessageReader<MouseWheel>,
    mut pages: Query<(&Rolling, &ComputedNode, &mut UiTransform)>,
) {
    let turned: f32 = wheel
        .read()
        .map(|e| match e.unit {
            MouseScrollUnit::Line => e.y * 80.0,
            MouseScrollUnit::Pixel => e.y,
        })
        .sum();
    if front.page != FrontPage::Credits {
        if roll.at != 0.0 || roll.ended {
            *roll = Roll::default();
        }
        return;
    }
    let Ok((page, node, mut place)) = pages.single_mut() else { return };
    let tall = node.size().y * node.inverse_scale_factor() / page.0;
    if tall < 100.0 {
        return;
    }
    let dt = time.delta_secs().min(0.1);
    if turned != 0.0 {
        roll.at -= turned;
        roll.rest = REST * 0.5;
    } else if roll.rest > 0.0 {
        roll.rest -= dt;
    } else {
        roll.at += PACE * dt;
    }
    roll.at = roll.at.clamp(0.0, tall);
    if roll.at >= tall && !roll.ended {
        roll.ended = true;
        front.queued_commands.push("CreditsEndCredits".into());
    }
    let to = Val2::px(0.0, -roll.at * page.0);
    if place.translation != to {
        place.translation = to;
    }
}

/// The page's own ground, `a` of it over what rolls beneath as the eye sees it.
fn ground(a: f32) -> Color {
    Color::srgba_u8(0x14, 0x11, 0x0D, ((1.0 - (1.0 - a).powf(2.2)) * 255.0).round() as u8)
}

/// What rolls comes out of the dark and goes back into it.
fn edge(p: &mut ChildSpawnerCommands, node: Node, up: bool) {
    let stops = (0..=8).map(|i| i as f32 / 8.0).map(|t| ColorStop::percent(ground(1.0 - t), t * 100.0)).collect();
    p.spawn((
        Node { position_type: PositionType::Absolute, left: Val::Px(0.0), right: Val::Px(0.0), ..node },
        BackgroundGradient::from(if up { LinearGradient::to_top(stops) } else { LinearGradient::to_bottom(stops) }),
        FocusPolicy::Pass,
    ));
}

/// What somebody did at the left of the middle, the names at its right.
fn pair(k: &Kit, p: &mut ChildSpawnerCommands, role: &str, names: &[String]) {
    let line = LineHeight::RelativeToFont(1.5 / 0.95);
    let half = || Node { width: k.px((WIDE - 36.0) * 0.5), flex_shrink: 0.0, ..default() };
    p.spawn(Node { width: k.px(WIDE), align_items: AlignItems::FlexStart, column_gap: k.px(36.0), margin: UiRect::bottom(k.px(26.0)), flex_shrink: 0.0, ..default() }).with_children(|r| {
        r.spawn(Node { justify_content: JustifyContent::FlexEnd, ..half() }).with_children(|c| {
            c.spawn((Text::new(role), k.text(22.0), TextColor(look::DIM), line, FocusPolicy::Pass));
        });
        r.spawn(half()).with_children(|c| {
            c.spawn((Text::new(names.join("\n")), k.text(22.0), TextColor(look::LINEN), line, FocusPolicy::Pass));
        });
    });
}

pub fn spawn(commands: &mut Commands, cx: &mut Cx) -> Entity {
    let k = cx.kit;
    let nodes = cx.front.credits_snapshot().map(|c| c.nodes.as_slice()).unwrap_or_default();
    let told = pieces(nodes.iter().filter_map(|n| match n {
        CreditNode::Text { label_ids, text, .. } => Some((label_ids.as_str(), text.as_str())),
        _ => None,
    }));
    let version = crate::scene::TITLE.rsplit(" - ").next().unwrap_or_default();

    let root = k.root(commands, 45, ModernMenuRoot);
    commands.entity(root).with_children(|p| {
        k.scene(p, "quiet", false);
        p.spawn((
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(0.0),
                right: Val::Px(0.0),
                top: k.px(TOP),
                bottom: k.px(FOOT),
                overflow: Overflow::clip(),
                justify_content: JustifyContent::Center,
                align_items: AlignItems::FlexStart,
                ..default()
            },
            FocusPolicy::Pass,
        ))
        .with_children(|p| {
            p.spawn((
                Node { width: k.px(WIDE), align_items: AlignItems::Center, padding: UiRect::vertical(k.px(56.0)), flex_shrink: 0.0, ..k.column(0.0) },
                Rolling(k.s.0),
                UiTransform::default(),
                FocusPolicy::Pass,
            ))
            .with_children(|c| {
                let middle = |c: &mut ChildSpawnerCommands, words: &str, font: TextFont, color: Color, above: f32, below: f32| {
                    c.spawn((Text::new(words), font, TextColor(color), LineHeight::RelativeToFont(1.0), Node { margin: UiRect::vertical(Val::Px(0.0)).with_top(k.px(above)).with_bottom(k.px(below)), flex_shrink: 0.0, ..default() }, FocusPolicy::Pass));
                };
                middle(c, "OpenAllies", k.disp(104.0), BRIGHT, 12.0, 11.0);
                middle(c, version, k.text(22.0), look::DIM, 0.0, 56.0);
                pair(&k, c, "Licence", &["Mozilla Public License 2.0".into()]);
                pair(&k, c, "Typefaces", &["Archivo".into(), "IBM Plex Sans".into()]);
                if told.is_empty() {
                    return;
                }
                middle(c, "The original game, 2004", k.disp(46.0), look::LINEN, 40.0, 39.0);
                for piece in &told {
                    match piece {
                        Piece::Group(name) => middle(c, name, k.disp(31.0), look::LINEN, 34.0, 32.0),
                        Piece::People(role, names) => pair(&k, c, role, names),
                        Piece::Note(words) => {
                            c.spawn((
                                Text::new(words.as_str()),
                                k.text(19.0),
                                TextColor(look::DIM),
                                TextLayout::justify(Justify::Center),
                                LineHeight::RelativeToFont(1.5),
                                Node { max_width: k.px(900.0), margin: UiRect::top(k.px(22.0)), flex_shrink: 0.0, ..default() },
                                FocusPolicy::Pass,
                            ));
                        }
                    }
                }
            });
        });
        edge(p, Node { top: k.px(TOP), height: k.px(70.0), ..default() }, false);
        edge(p, Node { bottom: k.px(FOOT), height: k.px(150.0), ..default() }, true);
        k.top_bar(p, "Credits", |_| {});
        k.foot(p, FOOT, |f| {
            k.spring(f);
            k.strap(f, "Exit", 220.0, true, MenuAction::FrontCommand("CreditsEndCredits".into()));
        });
    });
    root
}

pub fn plugin(app: &mut App) {
    app.init_resource::<Roll>().add_systems(Update, roll.after(sync_pages));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_stand_with_what_they_did() {
        let told = pieces([
            ("CreditsTextLabelHeader", "      -- TimeGate Studios, Inc. --"),
            ("CreditsTextLabelHeader", "Special Thanks To:"),
            ("CreditsTextLabelNames", "- The Stratos Group -"),
            ("CreditsTextLabelNames", "Jean-Luc A"),
            ("CreditsTextLabelHeader", "   -- Quality Assurance Team --"),
            ("CreditsTextLabelHeader", "-- ATARI EUROPE --"),
            ("CreditsTextLabelHeader", "Buyer"),
            ("CreditsTextLabelNamesLeft", "Uses Bink Video."),
        ]);
        assert_eq!(
            told,
            [
                Piece::People("Special Thanks To".into(), vec!["The Stratos Group".into(), "Jean-Luc A".into()]),
                Piece::Group("Quality assurance team".into()),
                Piece::Group("Publisher, Europe".into()),
                Piece::People("Buyer".into(), Vec::new()),
                Piece::Note("Uses Bink Video.".into()),
            ]
        );
    }

    #[test]
    fn the_wheel_turns_the_credits_and_their_end_leaves_the_page() {
        let dir = std::env::temp_dir().join("openallies_credits_test");
        let _ = std::fs::create_dir_all(&dir);
        let tex = crate::ui::tex::UiTextures::new(&dir, aa_ui::fs::DataRoot::expanded(&dir));
        let mut front = Front::new(&dir, tex.prefetch.clone(), None);
        front.page = FrontPage::Credits;
        front.queued_commands.clear();
        let mut world = World::new();
        world.insert_resource(front);
        world.init_resource::<Roll>();
        world.init_resource::<Time<Real>>();
        world.init_resource::<Messages<MouseWheel>>();
        let page = world.spawn((Rolling(0.5), ComputedNode { size: Vec2::new(800.0, 2000.0), ..ComputedNode::DEFAULT }, UiTransform::default())).id();
        let mut run = Schedule::default();
        run.add_systems(roll);
        let mut turn = |world: &mut World, y: f32| {
            world.write_message(MouseWheel { unit: MouseScrollUnit::Line, x: 0.0, y, window: Entity::PLACEHOLDER, phase: bevy::input::touch::TouchPhase::Moved });
            run.run(world);
            (world.resource::<Roll>().at, world.get::<UiTransform>(page).unwrap().translation)
        };
        assert_eq!(turn(&mut world, -2.0), (160.0, Val2::px(0.0, -80.0)));
        assert_eq!(turn(&mut world, 1.0).0, 80.0);
        assert_eq!(turn(&mut world, 5.0).0, 0.0, "not above its beginning");
        assert!(world.resource::<Front>().queued_commands.is_empty());
        // 2000 on the screen at half size are 4000 of the design.
        assert_eq!(turn(&mut world, -90.0).0, 4000.0);
        turn(&mut world, 0.0);
        assert_eq!(world.resource::<Front>().queued_commands, ["CreditsEndCredits"], "it leaves once");
        world.resource_mut::<Front>().page = FrontPage::MainMenu;
        turn(&mut world, 0.0);
        assert_eq!(world.resource::<Roll>().at, 0.0, "the next visit begins at the top");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
