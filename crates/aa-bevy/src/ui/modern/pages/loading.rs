//! The page a battle loads behind: what the map is, who fights there, or what
//! the mission asks for.
use super::super::kit::{BRIGHT, PROSE, SIDE};
use super::*;
use crate::ui::front::Seat;
use crate::ui::modern::look;
use bevy::ui::FocusPolicy;
use bevy::ui::widget::NodeImageMode;

/// The bar under the words, and how full it stands.
#[derive(Component)]
pub struct LoadingBar(f32);

#[derive(Component)]
pub struct LoadingWords;

const FOOT: f32 = 132.0;
const TIPS: [&str; 7] = [
    "Regiments heal only while they are in supply.",
    "Cities you hold pay you money.",
    "Experience from battle pays for special operations.",
    "F6 finds a regiment that has nothing to do, F5 a truck.",
    "Space takes you to where the last report came from.",
    "Hold Alt and right-click to run past the enemy instead of fighting.",
    "Ctrl and a number makes a group of the selection. The number selects it again.",
];

/// The game's texts without their colour marks and double spaces.
pub fn tidy(t: &str) -> String {
    let t = super::super::theme::strip_legacy_markup(t);
    t.lines().map(|l| l.split_whitespace().collect::<Vec<_>>().join(" ")).collect::<Vec<_>>().join("\n").trim().to_string()
}

/// A map's or a mission's title: "3. Battle of Stalingrad" without its number,
/// which the campaign's list has.
pub fn titled(t: &str) -> String {
    let t = tidy(t);
    match t.split_once(". ") {
        Some((n, rest)) if !n.is_empty() && !rest.is_empty() && n.bytes().all(|b| b.is_ascii_digit()) => rest.to_string(),
        _ => t,
    }
}

/// A mission's objectives one after the other. The tutorial numbers its own, and
/// keeps them in another order.
pub fn in_order(goals: &[String]) -> Vec<String> {
    let mut out: Vec<(usize, String)> = goals
        .iter()
        .map(|g| {
            let g = tidy(g);
            let g = g.strip_suffix("..").map_or(g.clone(), |s| format!("{s}."));
            match g.split_once(". ").and_then(|(n, rest)| Some((n.parse().ok()?, rest.to_string()))) {
                Some(numbered) => numbered,
                None => (usize::MAX, g),
            }
        })
        .collect();
    out.sort_by_key(|(n, _)| *n);
    out.into_iter().map(|(_, g)| g).collect()
}

/// "Loading Data" as a sentence.
fn status(cx: &Front) -> String {
    let t = cx.loading_status_text();
    let mut c = t.chars();
    c.next().map(|f| f.to_uppercase().collect::<String>() + &c.as_str().to_lowercase()).unwrap_or_default()
}

/// The map being loaded, as a file of the game's data.
fn map_file(cx: &Cx) -> Option<String> {
    cx.front.loading_map.clone()
}

/// The two halves of a mission's painted picture.
fn painting(cx: &mut Cx) -> Option<(Option<Handle<Image>>, Option<Handle<Image>>)> {
    let (l, r) = cx.front.loading_display_info().3?;
    let mut of = |p: &str| cx.original(&if p.starts_with('/') { p.to_string() } else { format!("/Campaign/{p}") });
    Some((of(&l), of(&r)))
}

pub fn sig(cx: &mut Cx, h: &mut impl Hasher) {
    "loading".hash(h);
    cx.front.loading_finished().hash(h);
    let (name, about, nation, _) = cx.front.loading_display_info();
    (name, about, nation).hash(h);
    for s in &cx.front.seats {
        (&s.name, &s.nation, s.team, s.color, s.computer, &s.faction, s.start).hash(h);
    }
    if let Some((l, r)) = painting(cx) {
        (l.is_some(), r.is_some()).hash(h);
    }
    if let Some(map) = map_file(cx) {
        let front = cx.front;
        cx.atlas.sheet(front, &map).is_some().hash(h);
    }
}

pub fn spawn(commands: &mut Commands, cx: &mut Cx) -> Entity {
    let front = cx.front;
    let map = map_file(cx).and_then(|m| cx.atlas.sheet(front, &m)).unwrap_or_default();
    let (name, about, ..) = front.loading_display_info();
    let mut name = titled(&name);
    if name.is_empty() && front.campaign.battle == Some(crate::campaign::BattleOrigin::MetaGame) && !front.campaign.battle_place.is_empty() {
        name = format!("Battle for {}", front.campaign.battle_place);
    }
    if front.campaign.in_mission() {
        mission(commands, cx, &name, &map)
    } else {
        let about = if about.trim().is_empty() { map.text.clone() } else { about };
        battle(commands, cx, &name, &tidy(&about), &map)
    }
}

/// The bar along the bottom: how far it is, and the button that starts it.
fn foot(cx: &Cx, p: &mut ChildSpawnerCommands, start: &str) {
    let k = cx.kit;
    let ready = cx.front.loading_finished();
    k.foot(p, FOOT, |f| {
        f.spawn(k.column(12.0)).with_children(|c| {
            let e = k.say(c, status(cx.front), k.text(20.0), look::LINEN);
            c.commands().entity(e).insert(LoadingWords);
            c.spawn((Node { width: k.px(620.0), height: k.px(6.0), ..default() }, BackgroundColor(look::TROUGH))).with_children(|t| {
                t.spawn((
                    Node { width: Val::Percent(if ready { 100.0 } else { 0.0 }), height: Val::Percent(100.0), ..default() },
                    BackgroundColor(Color::srgb_u8(0xFF, 0xE9, 0xBF)),
                    BoxShadow::new(Color::srgba(1.0, 0.87, 0.64, 0.10), Val::Px(0.0), Val::Px(0.0), Val::Px(0.0), k.px(9.0)),
                    LoadingBar(if ready { 1.0 } else { 0.0 }),
                ));
            });
        });
        k.spring(f);
        k.strap(f, start, 300.0, ready, MenuAction::FrontCommand("UserReady".into()));
    });
}

/// The page's name, however many lines it takes, with `below` before what follows.
fn heading(k: &Kit, p: &mut ChildSpawnerCommands, words: &str, px: f32, left: f32, below: f32, wide: f32) {
    p.spawn((
        Text::new(words),
        k.disp(px),
        TextColor(BRIGHT),
        bevy::text::LineHeight::RelativeToFont(1.0),
        Node { max_width: k.px(wide), flex_shrink: 0.0, margin: UiRect { left: k.px(left), bottom: k.px(below), ..default() }, ..default() },
        FocusPolicy::Pass,
    ));
}

/// As large as `most`, and no wider than `wide`.
fn title_size(words: &str, most: f32, wide: f32) -> f32 {
    most.min(wide / (words.chars().count().max(1) as f32 * 0.54)).max(56.0)
}

fn battle(commands: &mut Commands, cx: &mut Cx, name: &str, about: &str, map: &super::super::atlas::Sheet) -> Entity {
    let k = cx.kit;
    let seats = cx.front.seats.clone();
    let mut teams: Vec<Vec<Seat>> = Vec::new();
    for s in &seats {
        match teams.iter_mut().find(|t| t[0].team == s.team) {
            Some(t) => t.push(s.clone()),
            None => teams.push(vec![s.clone()]),
        }
    }
    let against = match teams.len() {
        0 => String::new(),
        n if n > 2 && teams.iter().all(|t| t.len() == 1) => format!("Free for all, {n} sides"),
        _ => teams.iter().map(|t| t.len().to_string()).collect::<Vec<_>>().join(" against "),
    };
    let pictures: Vec<Option<Handle<Image>>> = seats.iter().map(|s| cx.general(&s.nation, s.faction.as_deref())).collect();
    let picture_of = |s: &Seat| seats.iter().position(|x| x == s).and_then(|i| pictures[i].clone());
    // Where each side of this battle starts, numbered as they are listed.
    let order: Vec<&Seat> = teams.iter().flatten().collect();
    let starts: Vec<(Vec2, Color, String)> = order
        .iter()
        .enumerate()
        .filter_map(|(n, s)| Some((map.starts.get(s.start)?.1, look::rgb(s.color), (n + 1).to_string())))
        .collect();

    let root = k.root(commands, 45, ModernMenuRoot);
    commands.entity(root).with_children(|p| {
        let scene = ["loading", "loading2", "loading3", "loading4"][name.bytes().map(usize::from).sum::<usize>() % 4];
        k.scene(p, scene, true);
        k.stage(p, |p| {
            let px = title_size(name, 158.0, 1090.0);
            p.spawn(Node { position_type: PositionType::Absolute, left: k.px(SIDE), top: k.px(78.0), width: k.px(1100.0), ..k.column(0.0) }).with_children(|c| {
                heading(&k, c, name, px, -6.0, 14.0, 1100.0);
                if !against.is_empty() {
                    k.say(c, against.clone(), k.bold(24.0), look::LINEN);
                    c.spawn(Node { height: k.px(18.0), ..default() });
                }
                if !about.is_empty() {
                    let px = if about.chars().count() > 620 { 18.5 } else { 21.5 };
                    c.spawn((Text::new(about), k.text(px), TextColor(PROSE), bevy::text::LineHeight::RelativeToFont(1.5), Node { max_width: k.px(720.0), margin: UiRect::bottom(k.px(18.0)), ..default() }));
                }
                let tip = TIPS[(cx.turn as usize + name.len()) % TIPS.len()];
                c.spawn((Text::new(tip), k.text(21.5), TextColor(look::WEB), Node { max_width: k.px(720.0), ..default() }));
            });
            if map.picture.is_some() {
                map_diamond(&k, p, Node { position_type: PositionType::Absolute, left: k.px(SIDE), bottom: k.px(FOOT + 30.0), ..default() }, map.picture.clone(), 330.0, &starts);
            }
            sides(&k, p, &teams, &picture_of, cx);
        });
        foot(cx, p, "Start battle");
    });
    root
}

/// Who fights here: their general, nation and who gives the orders.
fn sides(k: &Kit, p: &mut ChildSpawnerCommands, teams: &[Vec<Seat>], picture_of: &dyn Fn(&Seat) -> Option<Handle<Image>>, cx: &Cx) {
    if teams.is_empty() {
        return;
    }
    let lone = teams.len() > 2 && teams.iter().all(|t| t.len() == 1);
    let widest = if lone { 4 } else { teams.iter().map(Vec::len).max().unwrap_or(1) };
    let rows = if lone { teams.len().div_ceil(4) } else { teams.len() };
    // Portraits 224 for two a side, 160 for three, less for more; and no higher
    // than what stands over the bottom bar.
    let free = 1824.0 - 1256.0 + if widest > 3 { 160.0 } else { 0.0 };
    let gap = if widest <= 2 { 92.0 } else { 36.0 };
    let tall = (k.window.y / k.s.0 - FOOT - 110.0) / rows as f32 - 160.0;
    let side = ((free - gap * (widest as f32 - 1.0)) / widest as f32).min(224.0).min(tall).max(84.0);
    let (name_px, small) = if side > 200.0 { (31.0, 19.5) } else if side > 130.0 { (24.0, 16.5) } else { (19.0, 16.0) };
    let front = cx.front;
    let seat = |r: &mut ChildSpawnerCommands, s: &Seat| {
        let general = s.faction.as_deref().filter(|f| !f.is_empty()).map(|f| front.general_name(f));
        // The computer's armies in the World War II campaign have no general.
        let world = front.campaign.battle == Some(crate::campaign::BattleOrigin::MetaGame);
        let title = general.unwrap_or_else(|| if world { front.nation_name(&s.nation) } else { "Any general".into() });
        let who = match s.computer {
            Some(level) => format!("Computer, {}", front.computer_level(level)),
            // A mission's film: its map gives the sides no names.
            None if super::super::theme::is_map_word(&s.name) => String::new(),
            None => s.name.clone(),
        };
        r.spawn(Node { width: k.px(side), ..k.column(0.0) }).with_children(|c| {
            parts::portrait(k, c, picture_of(s), side, look::rgb(s.color));
            c.spawn(Node { height: k.px(16.0), ..default() });
            k.say(c, title, k.disp(name_px), look::LINEN);
            c.spawn(Node { margin: UiRect::top(k.px(5.0)), ..k.row(10.0) }).with_children(|n| {
                ribbon(k, n, &s.nation);
                k.say(n, front.nation_name(&s.nation), k.text(small), look::LINEN);
            });
            let e = k.say(c, who, k.text(small - 1.0), look::DIM);
            c.commands().entity(e).entry::<Node>().and_modify(|mut n| n.margin.top = Val::Px(5.0));
        });
    };
    let left = if widest > 3 { 1096.0 } else { 1256.0 };
    p.spawn(Node { position_type: PositionType::Absolute, left: k.px(left), top: k.px(92.0), ..k.column(30.0) }).with_children(|col| {
        if lone {
            for line in teams.chunks(4) {
                col.spawn(Node { align_items: AlignItems::FlexStart, ..k.row(gap) }).with_children(|r| line.iter().for_each(|t| seat(r, &t[0])));
            }
            return;
        }
        for (i, t) in teams.iter().enumerate() {
            col.spawn(k.column(20.0)).with_children(|c| {
                // A battle of World War II is one side's attack on the other.
                let world = front.campaign.battle == Some(crate::campaign::BattleOrigin::MetaGame);
                let head = match t[0].team {
                    0 if world => "Attacker".to_string(),
                    1 if world => "Defender".to_string(),
                    _ => format!("Team {}", i + 1),
                };
                k.say(c, head, k.disp(27.0), look::LINEN);
                c.spawn(Node { align_items: AlignItems::FlexStart, ..k.row(gap) }).with_children(|r| t.iter().for_each(|s| seat(r, s)));
            });
        }
    });
}

fn mission(commands: &mut Commands, cx: &mut Cx, name: &str, map: &super::super::atlas::Sheet) -> Entity {
    let k = cx.kit;
    let halves = painting(cx);
    let root = k.root(commands, 45, ModernMenuRoot);
    commands.entity(root).with_children(|p| {
        // The painting as the game shows it, 4 by 3, standing at the right.
        let tall = k.window.y - k.s.f(FOOT);
        let wide = (tall * 4.0 / 3.0).max(k.window.x * 0.70);
        let tall = wide * 0.75;
        if let Some((l, r)) = halves {
            for (i, img) in [l, r].into_iter().enumerate() {
                let Some(img) = img else { continue };
                p.spawn((
                    ImageNode { image: img, color: Color::srgb(0.86, 0.86, 0.86), image_mode: NodeImageMode::Stretch, ..default() },
                    Node { position_type: PositionType::Absolute, right: Val::Px(wide * 0.5 * (1 - i) as f32), top: Val::Px(0.0), width: Val::Px((wide * 0.5).ceil()), height: Val::Px(tall), ..default() },
                    FocusPolicy::Pass,
                ));
            }
        } else {
            k.scene(p, "loading2", true);
        }
        let dark = |a: f32| Color::srgba_u8(0x12, 0x10, 0x0B, (a * 255.0) as u8);
        p.spawn((
            Node { position_type: PositionType::Absolute, width: Val::Percent(100.0), height: Val::Percent(100.0), ..default() },
            BackgroundGradient::from(LinearGradient::to_right(vec![
                ColorStop::percent(dark(1.0), 25.0),
                ColorStop::percent(dark(0.985), 38.0),
                ColorStop::percent(dark(0.93), 50.0),
                ColorStop::percent(dark(0.60), 60.0),
                ColorStop::percent(dark(0.0), 74.0),
            ])),
            FocusPolicy::Pass,
        ));
        k.stage(p, |p| {
            p.spawn(Node { position_type: PositionType::Absolute, left: k.px(98.0), top: k.px(78.0), width: k.px(900.0), ..k.column(0.0) }).with_children(|c| {
                heading(&k, c, name, 92.0, -2.0, 36.0, 900.0);
                if !map.text.is_empty() {
                    c.spawn((
                        Text::new(tidy(&map.text)),
                        k.text(22.0),
                        TextColor(PROSE),
                        bevy::text::LineHeight::RelativeToFont(1.55),
                        Node { max_width: k.px(720.0), margin: UiRect::bottom(k.px(22.0)), ..default() },
                    ));
                }
                let goals = in_order(&map.goals);
                if goals.is_empty() {
                    return;
                }
                let t = k.say(c, if goals.len() == 1 { "Objective" } else { "Objectives" }, k.disp(25.0), look::LINEN);
                c.commands().entity(t).entry::<Node>().and_modify(|mut n| n.margin.bottom = Val::Px(10.0));
                for (i, goal) in goals.iter().enumerate() {
                    c.spawn(Node { min_height: k.px(35.0), align_items: AlignItems::FlexStart, ..k.row(0.0) }).with_children(|r| {
                        if goals.len() > 1 {
                            r.spawn(Node { width: k.px(28.0), flex_shrink: 0.0, ..default() }).with_children(|n| {
                                k.say(n, (i + 1).to_string(), k.text(20.0), look::WEB);
                            });
                        }
                        r.spawn((Text::new(goal.clone()), k.text(20.0), TextColor(look::LINEN), Node { max_width: k.px(680.0), ..default() }));
                    });
                }
            });
        });
        foot(cx, p, "Start mission");
    });
    root
}

/// The bar moves with the loader's stages, and on between them, so it never
/// stands still and never runs ahead of the end.
pub fn live_loading(time: Res<Time<Real>>, front: Res<Front>, mut bars: Query<(&mut LoadingBar, &mut Node)>, mut words: Query<&mut Text, With<LoadingWords>>, mut kept: Local<f32>) {
    if bars.is_empty() {
        *kept = 0.0;
        return;
    }
    let (from, to) = if front.loading_finished() {
        (1.0, 1.0)
    } else {
        match crate::session::load_status() {
            "app_status_loading_resources" => (0.72, 0.97),
            "app_status_loading_objects" => (0.45, 0.72),
            "app_status_verifying_map" => (0.30, 0.45),
            "app_status_generating_map" => (0.12, 0.30),
            _ => (0.03, 0.28),
        }
    };
    let dt = time.delta_secs().min(0.1);
    if *kept < from {
        *kept += (from - *kept) * (dt * 7.0).min(1.0) + 0.002;
    } else if *kept < to {
        *kept += (to - *kept) * dt * 0.35;
    }
    let share = kept.min(1.0);
    for (mut bar, mut node) in &mut bars {
        if (bar.0 - share).abs() > 0.001 || share >= 1.0 && bar.0 < 1.0 {
            bar.0 = share;
            node.width = Val::Percent(share * 100.0);
        }
    }
    let said = status(&front);
    for mut t in &mut words {
        if t.0 != said {
            t.0.clone_from(&said);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbered_objectives_come_in_their_order() {
        let g: Vec<String> = ["2. Attack.", "3. Deploy an HQ..", "1. Move.", "Complete tutorial."].map(String::from).into();
        assert_eq!(in_order(&g), ["Move.", "Attack.", "Deploy an HQ.", "Complete tutorial."]);
        let plain: Vec<String> = ["Hold Rostov", "Free St. Petersburg"].map(String::from).into();
        assert_eq!(in_order(&plain), plain);
    }
}
