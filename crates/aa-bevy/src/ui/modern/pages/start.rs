//! The main menu: one list that opens in place, over the original's film of the
//! five nations or a scene of the game.
use super::*;
use crate::ui::modern::kit::{BRIGHT, Warm};
use crate::ui::modern::look;
use crate::ui::modern::settings::SettingsTab;

/// Which of the menu's two lists is open: single player or multiplayer.
fn open(front: &Front) -> usize {
    usize::from(front.page == FrontPage::Multiplayer)
}

/// The page stays while one list closes and the other opens ([`unfold`]).
pub fn sig(_: &Cx, h: &mut impl Hasher) {
    "start".hash(h);
}

/// How long a list takes to open, in seconds.
const UNFOLD: f32 = 0.34;

/// A list under one of the menu's words that opens and closes in place.
#[derive(Component)]
pub struct Fold {
    list: usize,
    /// Its height when open.
    tall: f32,
    /// From 0, closed, to 1, open.
    t: f32,
    head: Entity,
    rows: Entity,
    /// The words in it: the row, the word and how it looks when open.
    words: Vec<(usize, Entity, Warm)>,
}

/// Does what is right for the list that is open now.
#[derive(Component)]
pub struct Turns;

fn multiplayer_does(open: usize) -> MenuAction {
    MenuAction::FrontCommand(if open == 1 { "RequestMainMenu" } else { "RequestMultiplayer" }.into())
}

/// Closes one list while the other opens; the words below slide along.
pub fn unfold(
    time: Res<Time>,
    front: Res<Front>,
    mut folds: Query<(&mut Fold, &mut Node)>,
    mut turns: Query<&mut MenuAction, With<Turns>>,
    mut warms: Query<&mut Warm>,
    mut moved: Query<&mut UiTransform>,
    children: Query<&Children>,
    mut was: Local<usize>,
) {
    let open = open(&front);
    if folds.is_empty() {
        return;
    }
    if *was != open {
        *was = open;
        for mut action in &mut turns {
            *action = multiplayer_does(open);
        }
    }
    for (mut fold, mut node) in &mut folds {
        let want = if fold.list == open { 1.0 } else { 0.0 };
        if fold.words.is_empty() {
            for (row, e) in children.get(fold.rows).into_iter().flatten().enumerate() {
                for w in children.iter_descendants(*e) {
                    if let Ok(warm) = warms.get(w) {
                        fold.words.push((row, w, *warm));
                    }
                }
            }
        } else if fold.t == want {
            continue;
        } else {
            // A slow frame, as when the menu has just come, skips nothing.
            let step = time.delta_secs().min(0.05) / UNFOLD;
            fold.t = if want > fold.t { (fold.t + step).min(1.0) } else { (fold.t - step).max(0.0) };
        }
        let t = fold.t;
        let at = t * t * (3.0 - 2.0 * t);
        node.height = Val::Px(fold.tall * at);
        // The lamp behind a word may reach past an open list.
        node.overflow = if t >= 1.0 { Overflow::visible() } else { Overflow::clip_y() };
        node.display = if t > 0.0 { Display::Flex } else { Display::None };
        if let Ok(mut head) = warms.get_mut(fold.head) {
            head.rest = look::LINEN.with_alpha(0.60).mix(&BRIGHT, at);
        }
        // The rows come one after the other, and go in turn.
        let shown = |row: usize| ((t - 0.22 - 0.13 * row as f32) / 0.42).clamp(0.0, 1.0);
        for &(row, e, open) in &fold.words {
            if let Ok(mut w) = warms.get_mut(e) {
                let a = shown(row);
                w.rest = open.rest.with_alpha(open.rest.alpha() * a);
                w.hot = open.hot.with_alpha(open.hot.alpha() * a);
            }
        }
        for (row, e) in children.get(fold.rows).into_iter().flatten().enumerate() {
            if let Ok(mut m) = moved.get_mut(*e) {
                m.translation = Val2::px(-fold.tall * 0.14 * (1.0 - shown(row)), 0.0);
            }
        }
    }
}

/// The original's film behind the menu, and how much of it is seen.
#[derive(Component)]
pub struct MenuFilm {
    seen: f32,
    waited: f32,
    shade: Entity,
    painting: Entity,
}

fn film_shade(a: f32) -> BackgroundGradient {
    use bevy::ui::{ColorStop, LinearGradient};
    let c = |x: f32, at: f32| ColorStop::percent(look::shade(x * a), at);
    BackgroundGradient(vec![
        LinearGradient::to_right(vec![c(0.80, 0.0), c(0.70, 24.0), c(0.30, 58.0), c(0.12, 100.0)]).into(),
        LinearGradient::to_bottom(vec![c(0.42, 0.0), c(0.0, 26.0), c(0.0, 66.0), c(0.62, 100.0)]).into(),
    ])
}

/// Shows the film from its first picture on. A computer without the films gets
/// the painting.
pub fn play_film(
    time: Res<Time>,
    draw: Res<crate::ui::render::UiDraw>,
    images: Res<Assets<Image>>,
    ui_scale: Res<UiScale>,
    windows: Query<&Window, With<PrimaryWindow>>,
    mut films: Query<(&mut MenuFilm, &mut ImageNode, &mut Node)>,
    mut shades: Query<&mut BackgroundGradient>,
    mut seen: Query<&mut Visibility>,
) {
    for (mut film, mut picture, mut node) in &mut films {
        let dt = time.delta_secs().min(0.05);
        let Some(frame) = draw.menu_video.as_ref() else {
            film.waited += dt;
            if film.waited > 1.5 && let Ok(mut v) = seen.get_mut(film.painting) {
                v.set_if_neq(Visibility::Inherited);
            }
            continue;
        };
        if picture.image != *frame {
            picture.image = frame.clone();
        }
        // Over the whole window, never stretched: more of its foot is cut than
        // of its head, where the faces are.
        if let (Some(size), Ok(w)) = (images.get(frame).map(|i| i.size_f32()), windows.single()) {
            let window = Vec2::new(w.width(), w.height()) / ui_scale.0.max(0.25);
            let k = (window / size).max_element();
            let (left, top) = ((window.x - size.x * k) * 0.5, (window.y - size.y * k) * 0.42);
            let want = (Val::Px(left), Val::Px(top), Val::Px(size.x * k), Val::Px(size.y * k));
            if (node.left, node.top, node.width, node.height) != want {
                (node.left, node.top, node.width, node.height) = want;
            }
        }
        if film.seen < 1.0 {
            film.seen = (film.seen + dt / 0.7).min(1.0);
            let a = film.seen;
            picture.color = Color::WHITE.with_alpha(a);
            if let Ok(mut g) = shades.get_mut(film.shade) {
                *g = film_shade(a);
            }
            if a >= 1.0 && let Ok(mut v) = seen.get_mut(film.painting) {
                v.set_if_neq(Visibility::Hidden);
            }
        }
    }
}

pub fn spawn(commands: &mut Commands, cx: &mut Cx) -> Entity {
    let k = cx.kit;
    let open = open(cx.front);
    let root = k.root(commands, 45, ModernMenuRoot);
    let go = |c: &str| MenuAction::FrontCommand(c.into());
    commands.entity(root).with_children(|p| {
        let painting = k.scene(p, "menu", true);
        if cx.film {
            p.commands().entity(painting).insert(Visibility::Hidden);
            let whole = Node { position_type: PositionType::Absolute, width: Val::Percent(100.0), height: Val::Percent(100.0), ..default() };
            let film = p
                .spawn((
                    ImageNode { color: Color::WHITE.with_alpha(0.0), image_mode: bevy::ui::widget::NodeImageMode::Stretch, ..default() },
                    Node { position_type: PositionType::Absolute, ..default() },
                    bevy::ui::FocusPolicy::Pass,
                ))
                .id();
            let shade = p.spawn((whole, film_shade(0.0), bevy::ui::FocusPolicy::Pass)).id();
            p.commands().entity(film).insert(MenuFilm { seen: 0.0, waited: 0.0, shade, painting });
        }
        p.spawn((
            Node { position_type: PositionType::Absolute, left: Val::Px(0.0), right: Val::Px(0.0), top: Val::Px(0.0), height: k.px(super::super::kit::TOP), ..default() },
            BackgroundColor(Color::srgb_u8(0x14, 0x11, 0x0D)),
        ));
        k.stage(p, |p| {
            p.spawn((
                ImageNode { image: k.art.halo.clone(), image_mode: bevy::ui::widget::NodeImageMode::Stretch, ..default() },
                k.at(-40.0, 60.0, 960.0, 310.0),
            ));
            p.spawn((Text::new("OpenAllies"), k.disp(124.0), TextColor(super::super::kit::BRIGHT), Node { position_type: PositionType::Absolute, left: k.px(114.0), top: k.px(140.0), ..default() }));
            p.spawn(Node { position_type: PositionType::Absolute, left: k.px(120.0), top: k.px(318.0), ..k.column(0.0) }).with_children(|l| {
                let word = |l: &mut ChildSpawnerCommands, words: &str, on: bool, action: MenuAction| menu_item(&k, l, words, 52.0, 72.0, on, None, action);
                let under = |l: &mut ChildSpawnerCommands, list: usize, head: Entity, items: &[(&str, &str, &str)]| {
                    let (on, tall) = (open == list, k.s.f(54.0) * items.len() as f32);
                    let mut rows = Entity::PLACEHOLDER;
                    let mut clip = l.spawn(Node {
                        height: Val::Px(if on { tall } else { 0.0 }),
                        display: if on { Display::Flex } else { Display::None },
                        flex_shrink: 0.0,
                        ..k.column(0.0)
                    });
                    clip.with_children(|c| {
                        rows = c
                            .spawn(Node { padding: UiRect::left(k.px(76.0)), flex_shrink: 0.0, ..k.column(0.0) })
                            .with_children(|s| {
                                for (words, hint, command) in items {
                                    menu_item(&k, s, words, 35.0, 54.0, false, Some(hint), go(command));
                                }
                            })
                            .id();
                    });
                    clip.insert(Fold { list, tall, t: if on { 1.0 } else { 0.0 }, head, rows, words: Vec::new() });
                };
                let [_, single] = word(l, "Single player", open == 0, go("RequestSinglePlayer"));
                under(
                    l,
                    0,
                    single,
                    &[
                        ("Campaign", "Allied and Axis missions, and a two-mission tutorial", "RequestCampaign"),
                        ("Custom battle", "Choose the map, the nations and the rules", "RequestCustom"),
                        ("World War II", "Fight the whole war on the strategic map", "ConfirmPlayDynamicCampaign"),
                    ],
                );
                let [button, multi] = word(l, "Multiplayer", open == 1, multiplayer_does(open));
                l.commands().entity(button).insert(Turns);
                under(l, 1, multi, &[("LAN", "Play with computers on your own network", "RequestLobbyLAN"), ("Internet", "Host a battle or join one", "RequestLobbyInternet")]);
                word(l, "Editor", false, go("RequestEditor"));
                word(l, "Films", false, go("RequestFilm"));
                word(l, "Options", false, MenuAction::OpenSettings(SettingsTab::Gameplay));
            });
        });
        k.foot(p, super::super::kit::FOOT, |f| {
            let edge = |f: &mut ChildSpawnerCommands, words: &str, action: MenuAction, margin: UiRect| {
                let e = k.words(f, words, 24.0, true, action);
                f.commands().entity(e).entry::<Node>().and_modify(move |mut n| n.margin = margin);
            };
            edge(f, "Credits", go("RequestCredits"), UiRect::left(k.px(-18.0)));
            edge(f, "Update", go("CheckForUpdates"), UiRect::default());
            f.spawn(Node { margin: UiRect::left(k.px(8.0)), ..default() }).with_children(|v| {
                let version = crate::scene::TITLE.rsplit(" - ").next().unwrap_or_default();
                k.say(v, version, k.text(19.0), look::DIM);
            });
            k.spring(f);
            edge(f, "Quit", go("QuitConfirm"), UiRect::right(k.px(-18.0)));
        });
    });
    root
}
