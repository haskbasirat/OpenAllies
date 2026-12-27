//! The campaigns' pages: choose a mission, begin the World War II campaign, and
//! how a mission went.
use super::super::campaign::CampaignAction;
use super::super::kit::{BRIGHT, PROSE, ROW};
use super::loading::{in_order, tidy};
use super::*;
use crate::campaign::missions::{Chooser, Mission};
use crate::campaign::{CampaignUi, Screen};
use crate::ui::modern::look;
use aa_metagame::data::TerritoryKind;
use bevy::ui::FocusPolicy;
use bevy::ui::widget::NodeImageMode;
use std::collections::HashMap;
use std::sync::{Mutex, mpsc};

/// Whether this page is drawn here; the old one shows until it is.
pub const READY: bool = true;

const FOOT: f32 = super::super::kit::FOOT;
const NOTE: Color = Color::srgb_u8(0xE4, 0xDA, 0xC7);

pub fn sig(cx: &mut Cx, h: &mut impl Hasher) {
    "campaign".hash(h);
    let front = cx.front;
    let ch = &front.campaign.missions;
    match front.campaign.screen {
        Screen::Missions => {
            0u8.hash(h);
            (ch.campaign, ch.mission).hash(h);
            for c in &ch.campaigns {
                (&c.state.states, c.state.difficulty).hash(h);
            }
            if let Some(m) = ch.campaigns.get(ch.campaign).and_then(|c| c.missions.get(ch.mission)) {
                sheet(cx, m).is_some().hash(h);
            }
            painting(cx, ch.campaign, ch.mission).map(|p| p.map(|i| i.is_some())).hash(h);
        }
        Screen::Choose => {
            1u8.hash(h);
            CampaignUi::ready_data().is_some().hash(h);
            let c = &front.campaign.choose;
            (c.campaign, c.faction, c.factions.len()).hash(h);
        }
        Screen::Debriefing => {
            2u8.hash(h);
            let shown = &front.campaign.debriefed;
            (&shown.campaign_name, &shown.text, shown.play_next, shown.result.won, shown.result.film).hash(h);
            for o in &shown.result.objectives {
                (&o.text, o.primary, o.state).hash(h);
            }
            let (campaign, mission) = ended(front);
            painting(cx, campaign, mission).map(|p| p.map(|i| i.is_some())).hash(h);
        }
        Screen::Map | Screen::Cinematic => {}
    }
}

pub fn spawn(commands: &mut Commands, cx: &mut Cx) -> Entity {
    match cx.front.campaign.screen {
        Screen::Missions => missions(commands, cx),
        Screen::Choose => war(commands, cx),
        Screen::Debriefing => debriefing(commands, cx),
        Screen::Map | Screen::Cinematic => cx.kit.root(commands, 45, ModernMenuRoot),
    }
}

// ---------- what the pages tell ----------

fn command(line: impl Into<String>) -> MenuAction {
    MenuAction::FrontCommand(line.into())
}

/// The map of a mission as the menus know it, none for a film.
fn sheet(cx: &mut Cx, mission: &Mission) -> Option<super::super::atlas::Sheet> {
    let map = mission.map.as_ref()?;
    let front = cx.front;
    cx.atlas.sheet(front, &format!("Maps/{map}.RMP"))
}

/// The two halves of a mission's painted picture. A film between two missions
/// shows that of the next one.
fn painting(cx: &mut Cx, campaign: usize, mission: usize) -> Option<[Option<Handle<Image>>; 2]> {
    let front = cx.front;
    let missions = &front.campaign.missions.campaigns.get(campaign)?.missions;
    let painted = |m: &Mission| {
        let of = |p: &Option<String>| p.clone().filter(|p| !p.is_empty());
        Some([of(&m.loading_left)?, of(&m.loading_right)?])
    };
    let from = mission.min(missions.len());
    let halves = missions[from..].iter().find_map(painted).or_else(|| missions[..from].iter().rev().find_map(painted))?;
    Some(halves.map(|p| cx.original(&if p.starts_with('/') { p } else { format!("/Campaign/{p}") })))
}

/// "Allies" of the Allies Campaign.
fn side(cx: &Cx, campaign: usize) -> String {
    let name = cx.front.campaign.missions.campaigns.get(campaign).map(|c| cx.words(&c.name)).unwrap_or_default();
    name.strip_suffix(" Campaign").map(str::to_string).unwrap_or(name)
}

/// A mission's name, without its campaign's before it.
fn title(cx: &Cx, side: &str, mission: &Mission) -> String {
    bare(&tidy(&cx.words(&mission.name)), side, mission.map.is_some())
}

/// The game's names say what stands beside them here already: "Tutorial:",
/// the mission's number, "Cinematic:".
fn bare(name: &str, side: &str, battle: bool) -> String {
    let after = |n: &str, before: &str| n.strip_prefix(before).and_then(|n| n.trim_start().strip_prefix(':')).map(|n| n.trim().to_string());
    let mut own = after(name, side).unwrap_or_else(|| name.to_string());
    if battle {
        let digits = own.chars().take_while(|c| c.is_ascii_digit()).count();
        if let Some(rest) = (digits > 0).then(|| own[digits..].strip_prefix(". ")).flatten() {
            own = rest.trim().to_string();
        }
    } else if let Some(rest) = after(&own, "Cinematic") {
        own = rest;
    }
    if own.is_empty() { name.to_string() } else { own }
}

/// Which of the campaign's battles this one is; its films are not counted.
fn number(missions: &[Mission], at: usize) -> usize {
    missions.iter().take(at + 1).filter(|m| m.map.is_some()).count()
}

/// The campaign and the mission the debriefing is about.
fn ended(front: &Front) -> (usize, usize) {
    let ch: &Chooser = &front.campaign.missions;
    let name = &front.campaign.debriefed.campaign_name;
    let at = ch.campaigns.iter().position(|c| c.name == *name).unwrap_or(ch.campaign);
    (at, ch.campaigns.get(at).map_or(0, |c| c.state.current))
}

// ---------- the picture behind ----------

/// The dark ground laid over a picture so that `a` of it covers the picture as
/// the eye sees it; the interface is blended in linear light.
fn dark(a: f32) -> Color {
    let lin = |c: f32| c.powf(2.2);
    let (ground, picture) = (0.055f32, 0.40f32);
    let want = lin(picture + (ground - picture) * a.clamp(0.0, 1.0));
    let cover = 1.0 - (want - lin(ground)) / (lin(picture) - lin(ground));
    Color::srgba_u8(0x12, 0x0F, 0x0B, (cover.clamp(0.0, 1.0) * 255.0).round() as u8)
}

/// Stops between `(place, cover)` pairs, close enough for the curve of [`dark`].
fn stops(points: &[(f32, f32)]) -> Vec<ColorStop> {
    let mut out = Vec::new();
    for pair in points.windows(2) {
        let ((from, a), (to, b)) = (pair[0], pair[1]);
        for i in 0..6 {
            let t = i as f32 / 6.0;
            out.push(ColorStop::percent(dark(a + (b - a) * t), from + (to - from) * t));
        }
    }
    if let Some((at, a)) = points.last() {
        out.push(ColorStop::percent(dark(*a), *at));
    }
    out
}

fn veil(p: &mut ChildSpawnerCommands, gradient: LinearGradient) {
    p.spawn((
        Node { position_type: PositionType::Absolute, width: Val::Percent(100.0), height: Val::Percent(100.0), ..default() },
        BackgroundGradient::from(gradient),
        FocusPolicy::Pass,
    ));
}

/// The mission's painting at the right, 4 by 3 as the game shows it, and dark
/// ground for the words at the left: whole until `full`, gone at `gone`
/// (shares of the width in percent).
fn table(k: &Kit, p: &mut ChildSpawnerCommands, halves: Option<[Option<Handle<Image>>; 2]>, full: f32, most: f32, gone: f32) {
    let wide = (k.window.y * 4.0 / 3.0).max(k.window.x * 0.66);
    let tall = wide * 0.75;
    let ids = halves.as_ref().map(|h| h.each_ref().map(|i| i.as_ref().map(|i| i.id())));
    let read = ids.is_none_or(|h| h.iter().all(Option::is_some));
    let whole = Node { position_type: PositionType::Absolute, width: Val::Percent(100.0), height: Val::Percent(100.0), ..default() };
    let table = p.spawn((whole, k.part("painting", ids, (0, 0), How::Over).ready(read), FocusPolicy::Pass)).id();
    for (i, img) in halves.into_iter().flatten().enumerate() {
        let Some(img) = img else { continue };
        p.commands_mut().spawn((
            ImageNode { image: img, image_mode: NodeImageMode::Stretch, ..default() },
            Node {
                position_type: PositionType::Absolute,
                right: Val::Px(wide * 0.5 * (1 - i) as f32),
                top: Val::Px((k.window.y - tall) * 0.5),
                width: Val::Px((wide * 0.5).ceil()),
                height: Val::Px(tall),
                ..default()
            },
            FocusPolicy::Pass,
            ChildOf(table),
        ));
    }
    veil(p, LinearGradient::to_top(stops(&[(0.0, 0.60), (26.0, 0.0)])));
    veil(p, LinearGradient::to_right(stops(&[(0.0, 0.975), (full, 0.975), (most, 0.90), (gone, 0.0)])));
}

/// A line of words with room before and after it.
fn apart(p: &mut ChildSpawnerCommands, e: Entity, k: &Kit, before: f32, after: f32) {
    let (before, after) = (k.px(before), k.px(after));
    p.commands().entity(e).entry::<Node>().and_modify(move |mut n| {
        n.margin.top = before;
        n.margin.bottom = after;
    });
}

/// A foot's first words begin where the page's words do.
fn flush(f: &mut ChildSpawnerCommands, e: Entity, k: &Kit) {
    let back = Val::Px(-k.s.f(18.0));
    f.commands().entity(e).entry::<Node>().and_modify(move |mut n| n.margin.left = back);
}

fn paragraph(k: &Kit, p: &mut ChildSpawnerCommands, words: String, px: f32, leading: f32, wide: f32) {
    p.spawn((
        Text::new(words),
        k.text(px),
        TextColor(PROSE),
        bevy::text::LineHeight::RelativeToFont(leading / 0.95),
        Node { max_width: k.px(wide), flex_shrink: 0.0, ..default() },
        FocusPolicy::Pass,
    ));
}

// ---------- choose a mission ----------

fn missions(commands: &mut Commands, cx: &mut Cx) -> Entity {
    let k = cx.kit;
    let front = cx.front;
    let ch = &front.campaign.missions;
    let halves = painting(cx, ch.campaign, ch.mission);
    let chosen = ch.campaigns.get(ch.campaign).and_then(|c| c.missions.get(ch.mission));
    let map = chosen.and_then(|m| sheet(cx, m));
    let done = |states: &[u32]| states.iter().filter(|s| **s == 2).count();
    let (won, all) = ch.campaigns.iter().fold((0, 0), |(w, a), c| (w + done(&c.state.states), a + c.missions.len()));
    let ui = cx.ui;
    let cx = &*cx;

    let root = k.root(commands, 45, ModernMenuRoot);
    commands.entity(root).with_children(|p| {
        table(&k, p, halves, 40.0, 64.0, 82.0);
        k.top_bar(p, "Campaign", |b| {
            k.say(b, format!("{won} of {all} complete"), k.text(20.0), look::DIM);
        });
        k.stage(p, |p| {
            p.spawn(Node { position_type: PositionType::Absolute, left: k.px(76.0), top: k.px(100.0), ..k.row(0.0) }).with_children(|r| {
                for (i, c) in ch.campaigns.iter().enumerate() {
                    let on = i == ch.campaign;
                    r.spawn((
                        super::super::theme::interactive_btn(),
                        Node { height: k.px(56.0), padding: UiRect::horizontal(k.px(20.0)), flex_shrink: 0.0, ..k.row(9.0) },
                        command(format!("CampaignSelectCampaign {}", c.ids)),
                    ))
                    .with_children(|b| {
                        k.glow(b, on, 18.0, 8.0);
                        k.warm(b, side(cx, i), k.disp(27.0), if on { look::LINEN } else { look::DIM }, look::LINEN);
                        let e = k.say(b, format!("{}/{}", done(&c.state.states), c.missions.len()), k.text(17.0), look::DIM);
                        apart(b, e, &k, 6.0, 0.0);
                    });
                }
            });
            let Some(c) = ch.campaigns.get(ch.campaign) else { return };
            let its_side = side(cx, ch.campaign);
            let high = k.window.y / k.s.0;
            let list = parts::scroll(&k, p, ui, &format!("missions {}", c.ids), k.at(78.0, 172.0, 452.0, high - FOOT - 172.0 - 14.0), |l| {
                for (i, m) in c.missions.iter().enumerate() {
                    // Only what has been reached is told.
                    let state = c.state.states.get(i).copied().unwrap_or(1);
                    if state == 1 {
                        continue;
                    }
                    let on = i == ch.mission;
                    k.line(l, 46.0, on, CampaignAction::SelectMission { index: i, param: i.to_string() }, |r| {
                        r.spawn((Node { width: k.px(26.0), flex_shrink: 0.0, justify_content: JustifyContent::Center, align_items: AlignItems::Center, ..default() }, FocusPolicy::Pass)).with_children(|n| {
                            if m.map.is_some() {
                                k.say(n, number(&c.missions, i).to_string(), k.disp(21.0), look::WEB);
                            } else {
                                k.icon(n, "f_film", 20.0, look::WEB);
                            }
                        });
                        let px = if m.map.is_some() { 21.0 } else { 19.0 };
                        k.warm(r, title(cx, &its_side, m), if on { k.bold(px) } else { k.text(px) }, if on { BRIGHT } else { ROW }, BRIGHT);
                        if state == 2 {
                            k.spring(r);
                            k.icon(r, "f_check", 18.0, look::GOOD);
                        }
                    });
                }
            });
            p.commands().entity(list).insert(k.part("missions", &c.ids, (ch.campaign, 0), How::Rows));
            if let Some(m) = chosen {
                // Its own part of the page, for the longest briefing on a low window.
                let told = parts::scroll(&k, p, ui, &format!("briefing {} {}", c.ids, ch.mission), k.at(620.0, 108.0, 600.0, high - FOOT - 108.0 - 12.0), |d| {
                    briefing(&k, d, &its_side, &title(cx, &its_side, m), &c.missions, ch.mission, map.as_ref());
                });
                p.commands().entity(told).insert(k.part("briefing", (&c.ids, ch.mission), (ch.campaign, ch.mission), How::Slide));
            }
        });
        k.foot(p, FOOT, |f| {
            if let Some(c) = ch.campaigns.get(ch.campaign) {
                k.say(f, "Difficulty", k.text(20.0), look::DIM);
                for (i, (ids, name)) in ch.difficulty_levels().iter().enumerate() {
                    k.tab(f, &cx.words(name), 25.0, i == c.state.difficulty as usize, command(format!("CampaignDifficulty {ids}")));
                }
            }
            k.spring(f);
            k.words(f, "Back", 25.0, true, command("CampaignExit"));
            // What has been won is played again without the question about the
            // campaign that should come first.
            let again = ch.campaigns.get(ch.campaign).is_some_and(|c| c.state.states.get(ch.mission) == Some(&2));
            let (words, line) = match (chosen.is_some_and(|m| m.map.is_none()), again) {
                (true, false) => ("Watch", "CampaignConfirmPlay"),
                (true, true) => ("Watch again", "CampaignPlay"),
                (false, false) => ("Start mission", "CampaignConfirmPlay"),
                (false, true) => ("Play again", "CampaignPlay"),
            };
            k.strap(f, words, 300.0, chosen.is_some(), command(line));
        });
    });
    root
}

fn briefing(k: &Kit, d: &mut ChildSpawnerCommands, side: &str, name: &str, missions: &[Mission], at: usize, map: Option<&super::super::atlas::Sheet>) {
    let film = missions.get(at).is_none_or(|m| m.map.is_none());
    let kind = if film { format!("{side}, cutscene") } else { format!("{side}, mission {}", number(missions, at)) };
    let e = k.say(d, kind, k.text(20.0), look::DIM);
    apart(d, e, k, 6.0, 5.0);
    d.spawn((
        Text::new(name),
        k.disp(58.0),
        TextColor(BRIGHT),
        bevy::text::LineHeight::RelativeToFont(1.06),
        Node { max_width: k.px(570.0), margin: UiRect::top(k.px(12.0)).with_bottom(k.px(11.0)), flex_shrink: 0.0, ..default() },
        FocusPolicy::Pass,
    ));
    if film {
        let told = match at {
            0 => "A short film that opens the campaign.",
            i if i + 1 >= missions.len() => "A short film that ends the campaign.",
            _ => "A short film between two missions.",
        };
        paragraph(k, d, told.into(), 20.0, 1.5, 570.0);
        return;
    }
    let Some(map) = map else { return };
    if !map.text.is_empty() {
        paragraph(k, d, tidy(&map.text), 20.0, 1.5, 570.0);
    }
    let goals = in_order(&map.goals);
    if goals.is_empty() {
        return;
    }
    let e = k.say(d, if goals.len() == 1 { "Objective" } else { "Objectives" }, k.disp(25.0), look::LINEN);
    apart(d, e, k, 21.0, 8.0);
    for (i, goal) in goals.iter().enumerate() {
        d.spawn(Node { min_height: k.px(35.0), flex_shrink: 0.0, padding: UiRect::vertical(k.px(4.0)), align_items: AlignItems::FlexStart, ..k.row(0.0) }).with_children(|r| {
            if goals.len() > 1 {
                r.spawn(Node { width: k.px(if goals.len() > 9 { 34.0 } else { 28.0 }), flex_shrink: 0.0, ..default() }).with_children(|n| {
                    k.say(n, (i + 1).to_string(), k.text(20.0), look::WEB);
                });
            }
            r.spawn((Text::new(goal.clone()), k.text(20.0), TextColor(look::LINEN), Node { max_width: k.px(540.0), ..default() }, FocusPolicy::Pass));
        });
    }
}

// ---------- the World War II campaign ----------

/// The order the nations stand in.
const NATIONS: [&str; 5] = ["rus", "usa", "gbr", "ger", "jpn"];

/// One of the nations that can be played.
struct Nation {
    /// The command's own name for its campaign, and its place in the game's list.
    ids: String,
    at: usize,
    /// "rus"
    code: String,
    capital: String,
    captures: i32,
    territories: usize,
    armies: usize,
    money: i32,
    income: i32,
}

fn nations(front: &Front) -> Option<Vec<Nation>> {
    let data = CampaignUi::ready_data()?;
    let mut out: Vec<Nation> = data
        .meta
        .campaigns
        .iter()
        .enumerate()
        .filter_map(|(at, c)| {
            let k = c.kingdoms.get(c.default_kingdom)?;
            let lands = &data.meta.maps.get(c.map?)?.territories;
            let own = || k.territories.iter().filter_map(|t| Some((lands.get(t.territory)?, t)));
            Some(Nation {
                ids: c.ids.clone(),
                at,
                code: k.nation_ids.to_ascii_lowercase().trim_start_matches("nation_").to_string(),
                capital: lands.get(k.capital).map(|t| front.ui.strings.resolve(&t.name)).unwrap_or_default(),
                captures: k.capital_captures,
                // A territory on both edges of the map has a second half that is not counted.
                territories: own().filter(|(land, _)| land.kind == TerritoryKind::Normal).count(),
                armies: own().flat_map(|(_, t)| &t.actors).filter(|a| !a.to_ascii_lowercase().ends_with("_capital")).count(),
                money: k.starting_resources,
                income: own().map(|(land, _)| land.production).sum(),
            })
        })
        .collect();
    out.sort_by_key(|n| NATIONS.iter().position(|x| *x == n.code).unwrap_or(NATIONS.len()));
    Some(out)
}

fn war(commands: &mut Commands, cx: &mut Cx) -> Entity {
    let k = cx.kit;
    let front = cx.front;
    let choose = &front.campaign.choose;
    let all = nations(front).unwrap_or_default();
    let now = all.iter().find(|n| n.at == choose.campaign);
    let generals: Vec<(String, Option<Handle<Image>>)> = choose
        .factions
        .iter()
        .map(|f| (front.general_name(&f.ids), now.and_then(|n| cx.general(&n.code, Some(&f.ids)))))
        .collect();

    let root = k.root(commands, 45, ModernMenuRoot);
    commands.entity(root).with_children(|p| {
        if let Some(n) = now {
            let (w, h) = (k.window.x, k.window.y);
            let unit = (w / 16.0).max(h / 9.0);
            let (iw, ih) = (unit * 16.0, unit * 9.0);
            p.spawn((
                ImageNode { color: Color::WHITE.with_alpha(0.0), image_mode: NodeImageMode::Stretch, ..default() },
                Node { position_type: PositionType::Absolute, left: Val::Px((w - iw) * 0.5), top: Val::Px((h - ih) * 0.5), width: Val::Px(iw), height: Val::Px(ih), ..default() },
                Still { nation: n.code.clone(), others: all.iter().map(|n| n.code.clone()).collect(), asked: false },
                k.part("still", &n.code, (0, 0), How::Over),
                FocusPolicy::Pass,
            ));
        }
        k.top_bar(p, "World War II", |_| {});
        k.stage(p, |p| {
            let Some(now) = now else {
                k.say(p, "Loading the campaign", k.text(22.0), look::DIM);
                return;
            };
            let tall = (400.0 / all.len().max(1) as f32).min(72.0);
            let row = all.iter().position(|n| n.at == now.at).unwrap_or(0);
            p.spawn(Node { position_type: PositionType::Absolute, left: k.px(120.0), top: k.px(150.0), ..k.column(0.0) }).with_children(|m| {
                for n in &all {
                    let on = n.at == now.at;
                    m.spawn((
                        super::super::theme::interactive_btn(),
                        Node { height: k.px(tall), padding: UiRect::horizontal(k.px(30.0)), margin: UiRect::left(Val::Px(-k.s.f(30.0))), align_self: AlignSelf::FlexStart, flex_shrink: 0.0, ..k.row(24.0) },
                        command(format!("SetDynamicCampaign {}", n.ids)),
                    ))
                    .with_children(|b| {
                        k.glow(b, on, 66.0, 26.0);
                        b.spawn((Node::default(), UiTransform::from_scale(Vec2::splat(1.35)), FocusPolicy::Pass)).with_children(|r| {
                            ribbon(&k, r, &n.code);
                            if !on {
                                r.spawn((Node { position_type: PositionType::Absolute, width: Val::Percent(100.0), height: Val::Percent(100.0), ..default() }, BackgroundColor(look::shade(0.2)), FocusPolicy::Pass));
                            }
                        });
                        k.warm(b, front.nation_name(&n.code), k.disp((tall * 0.722).min(52.0)), if on { BRIGHT } else { look::LINEN.with_alpha(0.60) }, BRIGHT);
                    });
                }
            });
            p.spawn((Node { position_type: PositionType::Absolute, left: k.px(126.0), top: k.px(571.0), width: k.px(700.0), ..k.column(0.0) }, k.part("facts", &now.code, (0, row), How::Slide))).with_children(|c| {
                let goal = match now.captures {
                    1 => "Capture 1 enemy capital to win".to_string(),
                    n => format!("Capture {n} enemy capitals to win"),
                };
                let e = k.say(c, goal, k.disp(29.0), BRIGHT);
                apart(c, e, &k, 0.0, 5.0);
                for line in [
                    format!("Capital: {}", now.capital),
                    format!("{} {}, {} {}", now.territories, if now.territories == 1 { "territory" } else { "territories" }, now.armies, if now.armies == 1 { "army" } else { "armies" }),
                    format!("{} money to start, {:+} each turn", now.money, now.income),
                ] {
                    c.spawn(Node { height: k.px(38.5), align_items: AlignItems::Center, flex_shrink: 0.0, ..default() }).with_children(|r| {
                        k.say(r, line, k.text(22.0), NOTE);
                    });
                }
            });
            if generals.is_empty() {
                return;
            }
            // Four stand 46 apart; more of them closer together and smaller.
            let count = generals.len() as f32;
            let gap = if count > 4.0 { 24.0 } else { 46.0 };
            let wide = ((924.0 - gap * (count - 1.0)) / count).min(190.0);
            p.spawn((Node { position_type: PositionType::Absolute, left: k.px(900.0), top: k.px(582.0), ..k.column(0.0) }, k.part("generals", &now.code, (0, row), How::Slide).after(0.05))).with_children(|c| {
                let e = k.say(c, "Your general", k.disp(27.0), look::LINEN);
                apart(c, e, &k, 0.0, 22.0);
                c.spawn(Node { align_items: AlignItems::FlexStart, ..k.row(gap) }).with_children(|r| {
                    for (i, (name, picture)) in generals.into_iter().enumerate() {
                        let on = i == choose.faction;
                        let part = k.part(format!("general {} {i}", now.code), (on, picture.is_some()), (0, 0), How::Blend);
                        r.spawn((super::super::theme::interactive_btn(), Node { width: k.px(wide), align_items: AlignItems::Center, flex_shrink: 0.0, ..k.column(0.0) }, command(format!("SetGeneral {i}")), part)).with_children(|g| {
                            g.spawn((Node::default(), FocusPolicy::Pass)).with_children(|a| {
                                if on {
                                    k.glow(a, true, 74.0, 78.0);
                                }
                                k.frame(a, picture, wide, wide * 204.0 / 190.0, on.then_some(look::WEB));
                                if !on {
                                    a.spawn((
                                        Node { position_type: PositionType::Absolute, width: Val::Percent(100.0), height: Val::Percent(100.0), ..default() },
                                        BackgroundColor(look::shade(WAITS)),
                                        Waits,
                                        FocusPolicy::Pass,
                                    ));
                                }
                            });
                            let e = k.warm(g, name, k.disp(25.0), if on { look::LINEN } else { look::LINEN.with_alpha(0.36) }, look::LINEN);
                            apart(g, e, &k, 18.0, 0.0);
                        });
                    }
                });
            });
        });
        k.foot(p, FOOT, |f| {
            k.spring(f);
            k.words(f, "Exit", 25.0, true, command("DynamicCampaignExit"));
            k.words(f, "Load", 25.0, true, command("DynamicCampaignLoad"));
            k.strap(f, "Launch", 280.0, now.is_some(), command("DynamicCampaignNew"));
        });
    });
    root
}

/// How dark a general stands who has not been chosen.
const WAITS: f32 = 0.38;

/// The veil over a general who has not been chosen: thinner under the pointer.
#[derive(Component)]
struct Waits;

#[allow(deprecated)]
fn light_generals(mut veils: Query<(&ChildOf, &mut BackgroundColor), With<Waits>>, parents: Query<&ChildOf>, buttons: Query<&Interaction>) {
    for (up, mut color) in &mut veils {
        let lit = parents.get(up.parent()).ok().and_then(|b| buttons.get(b.parent()).ok()).is_some_and(|i| *i != Interaction::None);
        let want = look::shade(if lit { 0.10 } else { WAITS });
        if color.0 != want {
            color.0 = want;
        }
    }
}

// ---------- a nation's film, standing still ----------

/// The nation whose film stands behind the page, and the others to have ready.
#[derive(Component)]
struct Still {
    nation: String,
    others: Vec<String>,
    /// The picture was not there yet when the page was drawn.
    asked: bool,
}

type Shot = (String, Option<image::RgbaImage>);

#[derive(Resource, Default)]
struct Stills {
    kept: HashMap<String, Handle<Image>>,
    door: Option<Mutex<mpsc::Receiver<Shot>>>,
}

/// The picture nine seconds into the film the game's own menu shows for a
/// nation, cut to 16 by 9 and shaded for the words on it.
fn still(nation: &str) -> Option<image::RgbaImage> {
    let file = format!("Video/MainMenu/{}IntroMovie.bik", nation.to_ascii_uppercase());
    let path = crate::preload::resolve_original(crate::ui::reconstruction_root().as_deref(), "Video", &file)?;
    let mut film = aa_bink::BinkStream::open(&path).ok()?;
    let at = ((film.fps() * 9.0) as usize).min(film.frame_count().checked_sub(1)?);
    let mut pixels = Vec::new();
    let (w, h) = film.decode_frame_at(at, &mut pixels).ok()?;
    shaded(image::RgbaImage::from_raw(w, h, pixels)?)
}

/// Dimmed, less colourful, and dark at the left and the lower edge. Worked out
/// here and not by the screen, with a trace of noise, so the long dark slopes
/// show no steps.
fn shaded(film: image::RgbaImage) -> Option<image::RgbaImage> {
    const SIZE: (u32, u32) = (1280, 720);
    let (w, h) = film.dimensions();
    let cut = (w * 9 / 16).clamp(1, h.max(1));
    if w == 0 || h == 0 {
        return None;
    }
    let part = image::imageops::crop_imm(&film, 0, ((h - cut) as f32 * 0.62) as u32, w, cut).to_image();
    let mut out = image::imageops::resize(&part, SIZE.0, SIZE.1, image::imageops::FilterType::CatmullRom);
    let along = |points: &[(f32, f32)], at: f32| -> f32 {
        let i = points.iter().position(|(x, _)| at < *x).unwrap_or(points.len());
        match i {
            0 => points[0].1,
            i if i == points.len() => points[i - 1].1,
            i => {
                let ((x0, a), (x1, b)) = (points[i - 1], points[i]);
                a + (b - a) * (at - x0) / (x1 - x0)
            }
        }
    };
    let ground = [18.0f32, 15.0, 11.0];
    let mut seed = 0x2F6E_2B1Du32;
    for (x, y, px) in out.enumerate_pixels_mut() {
        let [r, g, b, _] = px.0.map(|c| f32::from(c) * 0.86);
        let grey = 0.213 * r + 0.715 * g + 0.072 * b;
        let [r, g, b] = [r, g, b].map(|c| grey + (c - grey) * 0.8);
        let sepia = [0.393 * r + 0.769 * g + 0.189 * b, 0.349 * r + 0.686 * g + 0.168 * b, 0.272 * r + 0.534 * g + 0.131 * b];
        let (fx, fy) = (x as f32 / (SIZE.0 - 1) as f32, 1.0 - y as f32 / (SIZE.1 - 1) as f32);
        let low = along(&[(0.12, 0.94), (0.46, 0.42), (0.70, 0.12)], fy);
        let left = along(&[(0.0, 0.93), (0.30, 0.74), (0.60, 0.28), (1.0, 0.40)], fx);
        for c in 0..3 {
            let v = [r, g, b][c] * 0.88 + sepia[c] * 0.12;
            let v = v + (ground[c] - v) * low;
            let v = v + (ground[c] - v) * left;
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            px.0[c] = (v + (seed >> 16) as f32 / 65535.0).clamp(0.0, 255.0) as u8;
        }
        px.0[3] = 255;
    }
    Some(out)
}

/// Gives the page its nation's picture as soon as that has been read. All of
/// them are read on one thread, the one asked for first.
fn show_stills(mut stills: ResMut<Stills>, art: Option<Res<FieldArt>>, time: Res<Time<Real>>, mut images: ResMut<Assets<Image>>, mut pages: Query<(&mut Still, &mut ImageNode)>) {
    let stills = &mut *stills;
    if let Some((page, _)) = pages.iter().next()
        && stills.door.is_none()
    {
        let (tx, rx) = mpsc::channel::<Shot>();
        let mut wanted = vec![page.nation.clone()];
        wanted.extend(page.others.iter().filter(|n| **n != page.nation).cloned());
        stills.door = Some(Mutex::new(rx));
        let _ = std::thread::Builder::new().name("nation-stills".into()).spawn(move || {
            for n in wanted {
                let shot = still(&n);
                if tx.send((n, shot)).is_err() {
                    return;
                }
            }
        });
    }
    let ready: Vec<Shot> = stills.door.as_ref().and_then(|d| d.lock().ok().map(|rx| rx.try_iter().collect())).unwrap_or_default();
    for (nation, shot) in ready {
        let picture = match shot {
            Some(img) => images.add(look::with_mips(img)),
            None => {
                warn!("no still of the menu film of {nation}");
                art.as_ref().map(|a| a.scene("loading2")).unwrap_or_default()
            }
        };
        stills.kept.insert(nation, picture);
    }
    for (mut page, mut node) in &mut pages {
        let Some(picture) = stills.kept.get(&page.nation) else {
            page.asked = true;
            continue;
        };
        if node.image != *picture {
            node.image = picture.clone();
        }
        let now = node.color.alpha();
        if now < 1.0 {
            node.color.set_alpha(if page.asked { (now + time.delta_secs().min(0.05) / 0.35).min(1.0) } else { 1.0 });
        }
    }
}

// ---------- how a mission went ----------

fn debriefing(commands: &mut Commands, cx: &mut Cx) -> Entity {
    let k = cx.kit;
    let front = cx.front;
    let shown = &front.campaign.debriefed;
    let (campaign, mission) = ended(front);
    let halves = painting(cx, campaign, mission);
    let ui = cx.ui;
    let cx = &*cx;
    let its_side = side(cx, campaign);
    let missions = front.campaign.missions.campaigns.get(campaign).map(|c| c.missions.as_slice()).unwrap_or_default();
    let name = missions.get(mission).map(|m| title(cx, &its_side, m)).unwrap_or_default();

    let root = k.root(commands, 45, ModernMenuRoot);
    commands.entity(root).with_children(|p| {
        table(&k, p, halves, 26.0, 50.0, 72.0);
        k.stage(p, |p| {
            p.spawn((
                Text::new(if shown.result.won { "Victory" } else { "Defeat" }),
                k.disp(132.0),
                TextColor(BRIGHT),
                bevy::text::LineHeight::RelativeToFont(1.0),
                Node { position_type: PositionType::Absolute, left: k.px(90.0), top: k.px(52.0), ..default() },
                FocusPolicy::Pass,
            ));
            p.spawn(Node { position_type: PositionType::Absolute, left: k.px(600.0), top: k.px(112.0), width: k.px(620.0), ..k.column(3.0) }).with_children(|c| {
                k.say(c, name.clone(), k.disp(30.0), look::LINEN);
                k.say(c, format!("{its_side}, mission {}", number(missions, mission)), k.text(23.0), look::DIM);
            });
            let high = k.window.y / k.s.0;
            parts::scroll(&k, p, ui, "debriefing", k.at(98.0, 236.0, 760.0, high - FOOT - 236.0 - 14.0), |c| {
                let told = tidy(&cx.words(&shown.text));
                if !told.is_empty() {
                    paragraph(&k, c, told, 22.0, 1.55, 720.0);
                }
                let both = shown.result.objectives.iter().any(|o| o.primary) && shown.result.objectives.iter().any(|o| !o.primary);
                for primary in [true, false] {
                    let goals = goals(cx, primary);
                    if goals.is_empty() {
                        continue;
                    }
                    let words = match (both, primary) {
                        (false, _) => "Objectives",
                        (true, true) => "Primary objectives",
                        (true, false) => "Secondary objectives",
                    };
                    let e = k.say(c, words, k.disp(25.0), look::LINEN);
                    apart(c, e, &k, 26.0, 10.0);
                    for (words, reached) in goals {
                        c.spawn(Node { min_height: k.px(38.0), flex_shrink: 0.0, padding: UiRect::vertical(k.px(4.0)), align_items: AlignItems::FlexStart, ..k.row(0.0) }).with_children(|r| {
                            r.spawn(Node { width: k.px(36.0), height: k.px(26.0), flex_shrink: 0.0, align_items: AlignItems::Center, ..default() }).with_children(|n| {
                                if reached {
                                    k.icon(n, "f_check", 20.0, look::GOOD);
                                } else {
                                    k.icon(n, "f_close", 17.0, look::BAD);
                                }
                            });
                            r.spawn((Text::new(words), k.text(20.0), TextColor(if reached { look::LINEN } else { ROW }), Node { max_width: k.px(680.0), ..default() }, FocusPolicy::Pass));
                        });
                    }
                }
            });
        });
        k.foot(p, FOOT, |f| {
            let e = k.words(f, "Score", 25.0, true, command("DebriefingScoring"));
            flush(f, e, &k);
            if shown.result.film {
                k.words(f, "Save film", 25.0, true, command("DebriefingSaveFilm"));
            }
            k.words(f, "Play again", 25.0, true, command("DebriefingReplay"));
            k.spring(f);
            if shown.play_next {
                k.words(f, "Exit", 25.0, true, command("DebriefingExit"));
                k.strap(f, "Next mission", 300.0, true, command("DebriefingPlayNext"));
            } else {
                k.strap(f, "Exit", 280.0, true, command("DebriefingExit"));
            }
        });
    });
    root
}

/// The ended mission's objectives and whether each was reached. The tutorial
/// numbers its own.
fn goals(cx: &Cx, primary: bool) -> Vec<(String, bool)> {
    let mut out: Vec<(usize, String, bool)> = cx
        .front
        .campaign
        .debriefed
        .result
        .objectives
        .iter()
        .filter(|o| o.primary == primary)
        .map(|o| {
            let words = tidy(&cx.words(&o.text));
            let place = words.split_once(". ").and_then(|(n, _)| n.parse().ok()).unwrap_or(usize::MAX);
            (place, in_order(&[words]).pop().unwrap_or_default(), o.state == 1)
        })
        .collect();
    out.sort_by_key(|(place, ..)| *place);
    out.into_iter().map(|(_, words, reached)| (words, reached)).collect()
}

pub fn plugin(app: &mut App) {
    app.init_resource::<Stills>()
        .add_systems(Update, light_generals.after(sync_pages))
        // After the page has been drawn, so a nation's picture is there with it.
        .add_systems(PostUpdate, show_stills.before(bevy::ui::UiSystems::Layout));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_stands_without_what_is_beside_it() {
        assert_eq!(bare("1. Battle of El Alamein", "Allies", true), "Battle of El Alamein");
        assert_eq!(bare("12. Invasion of Okinawa", "Allies", true), "Invasion of Okinawa");
        assert_eq!(bare("Cinematic: Operation Overlord: D-Day", "Allies", false), "Operation Overlord: D-Day");
        assert_eq!(bare("Tutorial: Mission 1", "Tutorial", true), "Mission 1");
        assert_eq!(bare("1944", "Axis", true), "1944");
        assert_eq!(bare("3. ", "Axis", true), "3. ");
    }

    #[test]
    fn films_are_not_counted_as_missions() {
        let film = Mission::default();
        let battle = Mission { map: Some("Campaign/a".into()), ..Mission::default() };
        let all = [film.clone(), battle.clone(), battle.clone(), film, battle];
        assert_eq!([1, 2, 4].map(|i| number(&all, i)), [1, 2, 3]);
    }

    #[test]
    fn a_veil_covers_all_or_nothing_at_its_ends() {
        assert_eq!(dark(0.0).alpha(), 0.0);
        assert_eq!(dark(1.0).alpha(), 1.0);
        assert!(dark(0.9).alpha() > 0.95, "nine tenths must look like nine tenths");
        let s = stops(&[(0.0, 1.0), (40.0, 1.0), (80.0, 0.0)]);
        assert_eq!(s.len(), 13);
    }

    #[test]
    fn a_still_fills_sixteen_by_nine_and_is_dark_where_the_words_are() {
        let film = image::RgbaImage::from_pixel(512, 384, image::Rgba([200, 200, 200, 255]));
        let out = shaded(film).unwrap();
        assert_eq!(out.dimensions(), (1280, 720));
        assert!(out.get_pixel(20, 700).0[0] < 24);
        assert!(out.get_pixel(1000, 60).0[0] > 90);
        assert!(shaded(image::RgbaImage::new(0, 0)).is_none());
    }
}
