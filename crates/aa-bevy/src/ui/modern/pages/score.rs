//! How a battle went: who won, the numbers of every side, and their course
//! over the battle as lines.
use super::super::kit::{BRIGHT, SIDE};
use super::loading::tidy;
use super::*;
use crate::session::{Battle, NO_KINGDOM};
use crate::ui::modern::{look, theme};
use crate::ui::scoring::{Defs, Display, StatDef};
use bevy::asset::RenderAssetUsages;
use bevy::image::ImageSampler;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
use bevy::text::{LetterSpacing, LineBreak, LineHeight};
use bevy::ui::FocusPolicy;
use bevy::ui::widget::NodeImageMode;
use std::sync::Arc;

/// Whether this page is drawn here; the old one shows until it is.
pub const READY: bool = true;

/// How a battle ended for the player at this computer.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum End {
    Victory,
    Defeat,
    /// Every side fell together.
    Draw,
    /// It was a film.
    Film,
    /// Left before it was decided, or only watched.
    Open,
}

/// A side of the battle, beyond what the statistics keep.
#[derive(Clone, Debug, PartialEq, Hash)]
pub struct Side {
    pub nation: String,
    pub general: Option<String>,
    pub team: u32,
}

/// The running or the last battle, kept for this page: the world itself is gone
/// by the time it opens.
#[derive(Clone, Debug, PartialEq, Hash)]
pub struct Aftermath {
    pub map: String,
    pub end: End,
    /// The player's own side, none in a film.
    pub own: Option<usize>,
    pub minutes: u32,
    pub networked: bool,
    /// The team that won; `u32::MAX` for none of them.
    pub winner: Option<u32>,
    /// By the world's number of the side, none for the independent ones.
    pub sides: Vec<Option<Side>>,
    tick: u64,
}

/// Follow the battle while its world exists.
fn watch(mut front: ResMut<Front>, battle: Option<Res<Battle>>) {
    let Some(b) = battle else { return };
    let front = front.bypass_change_detection();
    let w = &b.world;
    let fresh = b.is_added() || front.aftermath.as_ref().is_none_or(|a| w.tick < a.tick);
    if fresh {
        let named = super::loading::titled(&front.loading_display_info().0);
        let map = if named.is_empty() { tidy(&front.ui.strings.resolve(&w.map.name)) } else { named };
        front.aftermath = Some(Aftermath { map, end: End::Open, own: None, minutes: 0, networked: false, winner: None, sides: Vec::new(), tick: 0 });
    }
    let Some(a) = front.aftermath.as_mut() else { return };
    a.tick = w.tick;
    a.minutes = (w.time.max(0.0) / 60.0) as u32;
    a.networked = b.lan.is_some();
    a.winner = w.winner;
    // Who watches on after a defeat still lost.
    if b.in_film() {
        a.own = None;
    } else if let Some(k) = b.local_kingdom().filter(|&k| k != NO_KINGDOM && (k as usize) < w.kingdoms.len()) {
        a.own = Some(k as usize);
    }
    a.end = if b.in_film() {
        End::Film
    } else if w.winner == Some(u32::MAX) {
        End::Draw
    } else {
        match a.own.map(|k| (aa_play::triggers::mission_result(w, k as aa_play::KingdomId), w.kingdoms[k].team)) {
            Some((1, _)) => End::Victory,
            Some((2, _)) => End::Defeat,
            Some((_, team)) if w.winner.is_some() => {
                if w.winner == Some(team) {
                    End::Victory
                } else {
                    End::Defeat
                }
            }
            _ => End::Open,
        }
    };
    if fresh || w.tick % 16 == 0 {
        a.sides = w
            .kingdoms
            .iter()
            .map(|k| {
                (!k.independent).then(|| Side {
                    nation: k.nation.clone(),
                    general: aa_play::special_ops::general(w, k.id).map(|g| g.id.clone()),
                    team: k.team,
                })
            })
            .collect();
    }
}

/// The page opens with the first tab and its first column.
fn reset(front: Res<Front>, mut state: ResMut<ModernUiState>) {
    if front.page != FrontPage::Scoring && (state.scoring_tab, state.scoring_stat_col) != (0, 0) {
        state.scoring_tab = 0;
        state.scoring_stat_col = 0;
    }
}

fn film_waits(front: &Front) -> bool {
    front.ui.widget("Root/Scoring/SaveFilm").is_some_and(|w| w.flags & 1 != 0)
}

fn world_war(front: &Front) -> bool {
    front.campaign.battle == Some(crate::campaign::BattleOrigin::MetaGame)
}

pub fn sig(cx: &mut Cx, h: &mut impl Hasher) {
    let s = cx.state;
    (s.scoring_tab, s.scoring_stat_col, s.scoring_kingdom_mask).hash(h);
    cx.front.scoring_defs().is_some().hash(h);
    cx.front.aftermath.hash(h);
    (film_waits(cx.front), cx.front.can_replay(), world_war(cx.front)).hash(h);
    if let Some(d) = cx.front.score_data() {
        d.kind.hash(h);
        for k in d.kingdoms.iter().flatten() {
            (&k.name, k.snapshots.len()).hash(h);
            for v in k.snapshots.last().into_iter().flatten() {
                v.to_bits().hash(h);
            }
        }
    }
}

/// One side as the page shows it.
struct Row {
    kingdom: usize,
    name: String,
    nation: Option<String>,
    general: Option<String>,
    /// Its colour in the battle, and the same light enough for a thin line.
    colour: Color,
    line: Color,
    own: bool,
    shown: bool,
}

/// A side's colour for thin lines on the dark ground. Dark colours are raised
/// the most, so black, brown and dark red can be seen and still told apart.
fn bright(c: [f32; 3]) -> Color {
    let mut o = Oklcha::from(Color::srgb(c[0], c[1], c[2]));
    o.lightness = 0.42 + 0.42 * o.lightness;
    o.chroma = o.chroma.min(0.17);
    let s = Srgba::from(o);
    Color::srgb(s.red.clamp(0.0, 1.0), s.green.clamp(0.0, 1.0), s.blue.clamp(0.0, 1.0))
}

/// `c` laid over the page's ground with the share `a`, as it looks in the design.
fn toned(c: Color, a: f32) -> Color {
    let (c, g) = (c.to_srgba(), look::SOOT.to_srgba());
    let m = |c: f32, g: f32| g + (c - g) * a;
    Color::srgb(m(c.red, g.red), m(c.green, g.green), m(c.blue, g.blue))
}

fn rows(cx: &Cx) -> Vec<Row> {
    let front = cx.front;
    let Some(data) = front.score_data() else { return Vec::new() };
    let after = front.aftermath.as_ref();
    data.kingdoms
        .iter()
        .enumerate()
        .filter_map(|(i, k)| {
            let k = k.as_ref()?;
            let side = after.and_then(|a| a.sides.get(i)?.as_ref());
            let name = tidy(&k.name);
            // Mission maps give their sides no names.
            let unnamed = super::super::theme::is_map_word(&name);
            let name = match side.and_then(|s| s.general.as_deref()).filter(|_| unnamed) {
                Some(g) => front.general_name(g),
                None if unnamed => side.map_or(name, |s| front.nation_name(&s.nation)),
                None => name,
            };
            let general = side.and_then(|s| s.general.as_deref()).map(|g| front.general_name(g)).filter(|g| !name.to_lowercase().contains(&g.to_lowercase()));
            let raw = k.color.map(|c| c.clamp(0.0, 1.0));
            Some(Row {
                kingdom: i,
                nation: side.map(|s| s.nation.clone()),
                general,
                colour: Color::srgb(raw[0], raw[1], raw[2]),
                line: bright(raw),
                own: after.is_some_and(|a| a.own == Some(i)),
                shown: i >= 32 || cx.state.scoring_kingdom_mask & (1 << i) != 0,
                name,
            })
        })
        .collect()
}

fn figure(v: f32, display: Display) -> String {
    if display == Display::Fixed { format!("{v:.0}") } else { format!("{}", v.floor() as i64) }
}

/// "Anna", "Anna and Tom", "Anna, Tom and Player".
fn listed(names: &[String]) -> String {
    match names {
        [] => String::new(),
        [one] => one.clone(),
        [first @ .., last] => format!("{} and {last}", first.join(", ")),
    }
}

/// Who fought and for how long, and who won where the headline does not say it.
fn summary(a: &Aftermath, name_of: impl Fn(usize) -> String) -> String {
    let mut teams: Vec<(u32, usize)> = Vec::new();
    let own = a.own.and_then(|i| a.sides.get(i)?.as_ref()).map(|s| s.team);
    teams.extend(own.map(|t| (t, 0)));
    for s in a.sides.iter().flatten() {
        match teams.iter_mut().find(|t| t.0 == s.team) {
            Some(t) => t.1 += 1,
            None => teams.push((s.team, 1)),
        }
    }
    let against = match teams.len() {
        0 | 1 => String::new(),
        n if n > 2 && teams.iter().all(|t| t.1 == 1) => format!("Free for all, {n} sides, "),
        _ => teams.iter().map(|t| t.1.to_string()).collect::<Vec<_>>().join(" against ") + ", ",
    };
    let time = match a.minutes {
        0 if against.is_empty() => "Less than a minute".to_string(),
        0 => "less than a minute".to_string(),
        1 => "1 minute".to_string(),
        n => format!("{n} minutes"),
    };
    let won = match a.winner {
        Some(u32::MAX) if a.end == End::Film => ". Nobody won".to_string(),
        Some(team) if matches!(a.end, End::Film | End::Open) => {
            let names: Vec<String> = a.sides.iter().enumerate().filter(|(_, s)| s.as_ref().is_some_and(|s| s.team == team)).map(|(i, _)| name_of(i)).filter(|n| !n.is_empty()).collect();
            if names.is_empty() { String::new() } else { format!(". {} won", listed(&names)) }
        }
        _ => String::new(),
    };
    format!("{against}{time}{won}")
}

/// What the lines show, from the names of the tab and the column.
fn chart_title(tab: &str, column: &str) -> String {
    match tab.to_lowercase().as_str() {
        "scores" => format!("{column} score"),
        "production" => format!("{column} produced"),
        "rate" => format!("{column} rate"),
        _ => format!("{tab} {}", column.to_lowercase()),
    }
}

/// The scale beside the lines: its step, and how many steps lie below and above
/// zero. The least empty space wins, then a count close to four.
fn scale_of(lo: f32, hi: f32, most: i64) -> (i64, i64, i64) {
    let (lo, hi) = (f64::from(lo.min(0.0)), f64::from(hi.max(if lo < 0.0 { 0.0 } else { 1.0 })));
    let mut best = (i64::MAX, i64::MAX, (1, 0, 1));
    for power in 0..14u32 {
        for tenths in [10i64, 20, 25, 30, 40, 50] {
            let step = tenths * 10i64.pow(power);
            if step % 10 != 0 {
                continue;
            }
            let step = step / 10;
            let count = |v: f64| (v / step as f64).ceil().max(0.0) as i64;
            let (below, above) = (count(-lo), count(hi));
            let n = below + above;
            if n > most || n < 1 || (n < 2 && step > 1) {
                continue;
            }
            let key = (n * step, (n - 4).abs());
            if key < (best.0, best.1) {
                best = (key.0, key.1, (step, below, above));
            }
        }
    }
    best.2
}

/// The minutes written under the lines; the last one always is.
fn minutes(last: usize, width: f32) -> Vec<usize> {
    let step = [1, 2, 5, 10, 15, 30, 60, 120, 300, 600].into_iter().find(|s| last / s <= 8).unwrap_or(1200);
    let mut out: Vec<usize> = (0..last).step_by(step).filter(|&m| (last - m) as f32 / last as f32 * width >= 80.0).collect();
    out.push(last);
    out
}

/// Places for labels that belong at `want`: in the same order, `gap` apart,
/// between `lo` and `hi`, and as close to their own height as that allows.
fn spread(want: &[f32], gap: f32, lo: f32, hi: f32) -> Vec<f32> {
    let mut order: Vec<usize> = (0..want.len()).collect();
    order.sort_by(|&a, &b| want[a].total_cmp(&want[b]));
    // Labels that push each other move as one group, to their middle.
    let mut groups: Vec<(f32, usize)> = Vec::new();
    for (n, &i) in order.iter().enumerate() {
        let mut last = (want[i] - n as f32 * gap, 1);
        while let Some(before) = groups.pop_if(|g| g.0 > last.0) {
            let n = before.1 + last.1;
            last = ((before.0 * before.1 as f32 + last.0 * last.1 as f32) / n as f32, n);
        }
        groups.push(last);
    }
    let mut out = vec![0.0; want.len()];
    let places = groups.into_iter().flat_map(|(at, n)| std::iter::repeat_n(at, n));
    let room = (hi - lo - gap * (want.len().max(1) - 1) as f32).max(0.0);
    for ((n, &i), at) in order.iter().enumerate().zip(places) {
        out[i] = at.clamp(lo, lo + room) + n as f32 * gap;
    }
    out
}

/// The lines, in design pixels from the plot's upper left corner.
struct Plot {
    size: Vec2,
    /// Design pixels to interface pixels.
    s: f32,
    /// Snapshots: one for each minute, the first at the start.
    count: usize,
    lo: f32,
    hi: f32,
    display: Display,
    traces: Vec<Trace>,
}

struct Trace {
    name: String,
    colour: Color,
    own: bool,
    /// One for each minute, never empty.
    values: Vec<f32>,
    /// Where its name stands.
    label: f32,
}

impl Trace {
    fn last(&self) -> f32 {
        self.values.last().copied().unwrap_or(0.0)
    }
}

impl Plot {
    fn x(&self, minute: usize) -> f32 {
        minute as f32 / (self.count.max(2) - 1) as f32 * self.size.x
    }

    fn y(&self, v: f32) -> f32 {
        self.size.y * (1.0 - (v - self.lo) / (self.hi - self.lo))
    }
}

const TABLE_TOP: f32 = 300.0;
const HEAD: f32 = 36.0;
const NAMES: f32 = 548.0;
const PLOT_LEFT: f32 = 156.0;
const PLOT_WIDE: f32 = 1500.0;
const FOOT: f32 = 108.0;

fn resolved(cx: &Cx, key: &str) -> String {
    tidy(&cx.front.ui.strings.resolve(key))
}

pub fn spawn(commands: &mut Commands, cx: &mut Cx) -> Entity {
    let cx: &Cx = cx;
    let k = cx.kit;
    let front = cx.front;
    let rows = rows(cx);
    let kind = front.score_data().map_or(1, |d| d.kind);
    let root = k.root(commands, 45, ModernMenuRoot);
    commands.entity(root).with_children(|p| {
        k.scene(p, "score", false);
        k.stage(p, |p| {
            headline(cx, p, &rows, kind == 0);
            let Some(defs) = front.scoring_defs().filter(|d| !d.tabs.is_empty()) else { return };
            let tab = cx.state.scoring_tab.min(defs.tabs.len() - 1);
            p.spawn(Node { position_type: PositionType::Absolute, left: k.px(SIDE - 20.0), top: k.px(222.0), height: k.px(51.0), ..k.row(0.0) }).with_children(|r| {
                for (i, t) in defs.tabs.iter().enumerate() {
                    k.tab(r, &resolved(cx, &t.name), 25.0, i == tab, MenuAction::SelectScoreTab(i));
                }
            });
            let columns: Vec<&StatDef> = defs.tabs[tab].stats.iter().filter_map(|&s| defs.stats.get(s)).collect();
            let column = cx.state.scoring_stat_col.min(columns.len().saturating_sub(1));
            let end = table(cx, p, &rows, &columns, column, tab);
            let whole = Node { position_type: PositionType::Absolute, width: Val::Percent(100.0), height: Val::Percent(100.0), ..default() };
            p.spawn((whole, k.part("chart", (tab, column), (tab * 32 + column, 0), How::Slide).after(0.05), FocusPolicy::Pass)).with_children(|p| {
                chart(cx, p, defs, tab, column, &rows, end + if rows.len() > 4 { 46.0 } else { 54.0 });
            });
        });
        k.foot(p, FOOT, |f| {
            let go = |c: &str| MenuAction::FrontCommand(c.into());
            let mut left = Vec::new();
            if front.can_replay() {
                let film = front.custom.film().is_some();
                left.push(k.words(f, if film { "Watch again" } else { "Play again" }, 26.0, true, go("ScoringReplay")));
            }
            if film_waits(front) {
                left.push(k.words(f, "Save film", 26.0, true, go("ScoringSaveFilm")));
            }
            // The first of them stands on the page's margin.
            if let Some(&first) = left.first() {
                let out = k.px(-18.0);
                f.commands().entity(first).entry::<Node>().and_modify(move |mut n| n.margin.left = out);
            }
            k.spring(f);
            if kind == 0 {
                k.strap(f, "Debriefing", 280.0, true, go("ScoringDebriefing"));
            } else {
                k.strap(f, if world_war(front) { "Continue" } else { "Exit" }, 280.0, true, go("ScoringExit"));
            }
        });
    });
    root
}

/// The result in large words, beside it where, who and how long.
fn headline(cx: &Cx, p: &mut ChildSpawnerCommands, rows: &[Row], mission: bool) {
    let k = cx.kit;
    let Some(a) = &cx.front.aftermath else { return };
    let words = match a.end {
        End::Victory => "Victory",
        End::Defeat => "Defeat",
        End::Draw => "Draw",
        End::Film => "End of film",
        End::Open if mission => "Mission over",
        End::Open => "Battle over",
    };
    p.spawn((Node { position_type: PositionType::Absolute, left: k.px(SIDE - 10.0), top: k.px(68.0), ..k.row(80.0) }, FocusPolicy::Pass)).with_children(|r| {
        r.spawn((
            Text::new(words),
            k.disp(132.0),
            TextColor(BRIGHT),
            LineHeight::RelativeToFont(1.0),
            LetterSpacing::Px(-1.5 * k.s.0),
            TextLayout::new(Justify::Left, LineBreak::NoWrap),
            Node { flex_shrink: 0.0, ..default() },
            FocusPolicy::Pass,
        ));
        r.spawn((Node { margin: UiRect::top(k.px(34.0)), ..k.column(8.0) }, FocusPolicy::Pass)).with_children(|c| {
            let name_of = |i: usize| rows.iter().find(|r| r.kingdom == i).map(|r| r.name.clone()).unwrap_or_default();
            if !a.map.is_empty() {
                k.say(c, a.map.clone(), k.disp(30.0), look::LINEN);
            }
            k.say(c, summary(a, name_of), k.text(23.0), look::DIM);
        });
    });
}

/// Every side with its numbers and a bar beside each. Gives the table's end.
fn table(cx: &Cx, p: &mut ChildSpawnerCommands, rows: &[Row], columns: &[&StatDef], selected: usize, tab: usize) -> f32 {
    let k = cx.kit;
    let front = cx.front;
    let height = match rows.len() {
        0..=4 => 54.0,
        5 => 50.0,
        6 => 44.0,
        7 => 39.0,
        n => (280.0 / n as f32).max(24.0),
    };
    let tight = (height / 44.0f32).min(1.0);
    let wide = 1180.0 / columns.len().max(1) as f32;
    let data = front.score_data();
    let of = |r: &Row, s: &StatDef| data.and_then(|d| d.kingdoms.get(r.kingdom)?.as_ref()?.snapshots.last()?.get(s.index).copied()).unwrap_or(0.0);

    p.spawn(Node { position_type: PositionType::Absolute, left: k.px(SIDE), top: k.px(TABLE_TOP), width: k.px(1728.0), height: k.px(HEAD), ..k.row(0.0) }).with_children(|h| {
        h.spawn(Node { width: k.px(NAMES), flex_shrink: 0.0, padding: UiRect::left(k.px(18.0)), ..default() }).with_children(|c| {
            k.say(c, "Commander", k.text(19.0), look::DIM);
        });
        h.spawn((Node { height: Val::Percent(100.0), flex_shrink: 0.0, ..k.row(0.0) }, k.part("heads", tab, (tab, 0), How::Slide), FocusPolicy::Pass)).with_children(|h| for (i, s) in columns.iter().enumerate() {
            let name = resolved(cx, &s.name);
            h.spawn(Node { width: k.px(wide), height: Val::Percent(100.0), flex_shrink: 0.0, ..k.row(0.0) }).with_children(|c| {
                if s.display == Display::Str {
                    k.say(c, name, k.text(19.0), look::DIM);
                    return;
                }
                // Only the word is the button: the space beside it does nothing.
                c.spawn((theme::interactive_btn(), Node { height: Val::Percent(100.0), flex_shrink: 0.0, padding: UiRect::right(k.px(24.0)), ..k.row(0.0) }, MenuAction::SelectScoreStatCol(i))).with_children(|b| {
                    if i == selected {
                        k.say(b, name, k.bold(19.0), look::LINEN);
                    } else {
                        k.warm(b, name, k.text(19.0), look::DIM, look::LINEN);
                    }
                });
            });
        });
    });

    let longest = rows.iter().map(|r| r.name.chars().count()).max().unwrap_or(0) as f32;
    let name_wide = (longest * 12.0 + 6.0).clamp(138.0, 300.0);
    // Every number of a column takes the same room, so the bars start together.
    let figures: Vec<(f32, f32)> = columns
        .iter()
        .enumerate()
        .map(|(i, s)| {
            let digits = rows.iter().map(|r| figure(of(r, s), s.display).chars().count()).max().unwrap_or(1) as f32;
            let most = rows.iter().map(|r| of(r, s)).fold(0.0, f32::max);
            (if i == selected { (digits * 15.8 + 15.0).max(78.0) } else { (digits * 13.8 + 11.0).max(66.0) }, most)
        })
        .collect();
    p.spawn(Node { position_type: PositionType::Absolute, left: k.px(SIDE), top: k.px(TABLE_TOP + HEAD), width: k.px(1728.0), ..k.column(0.0) }).with_children(|t| {
        for (n, r) in rows.iter().enumerate() {
            let e = k.line(t, height, false, MenuAction::ToggleScoreKingdom(r.kingdom), |l| {
                l.spawn((Node { width: k.px(NAMES - 18.0), flex_shrink: 0.0, ..k.row(16.0) }, FocusPolicy::Pass)).with_children(|n| {
                    let swatch = |edge: f32| (Node { width: k.px(16.0), height: k.px(30.0 * tight), flex_shrink: 0.0, border: UiRect::all(k.px(edge)), ..default() }, FocusPolicy::Pass);
                    if r.shown {
                        n.spawn((swatch(0.0), BackgroundColor(r.colour)));
                    } else {
                        n.spawn((swatch(2.0), BorderColor::all(r.line)));
                    }
                    n.spawn((Node { width: k.px(name_wide), flex_shrink: 0.0, overflow: Overflow::clip_x(), ..default() }, FocusPolicy::Pass)).with_children(|c| {
                        let (rest, hot) = if r.shown { (look::LINEN, look::LINEN) } else { (look::OFF, look::DIM) };
                        k.warm(c, r.name.clone(), k.bold(if tight < 1.0 { 21.0 } else { 23.0 }), rest, hot);
                    });
                    let Some(nation) = &r.nation else { return };
                    ribbon(&k, n, nation);
                    let mut words = front.nation_name(nation);
                    // A side called by its nation: its general alone.
                    let said = words == r.name;
                    let room = NAMES - 18.0 - 16.0 - 46.0 - 48.0 - name_wide - 12.0;
                    if let Some(g) = r.general.as_ref().filter(|_| said) {
                        words = g.clone();
                    } else if let Some(g) = &r.general
                        && (words.chars().count() + g.chars().count() + 2) as f32 * 10.2 <= room
                    {
                        words = format!("{words}, {g}");
                    }
                    k.say(n, words, k.text(20.0 * tight.max(0.9)), if r.shown { look::DIM } else { look::OFF });
                });
                let part = k.part(format!("numbers {}", r.kingdom), tab, (tab, 0), How::Slide).after(n as f32 * 0.018);
                l.spawn((Node { flex_shrink: 0.0, ..k.row(0.0) }, part, FocusPolicy::Pass)).with_children(|l| for (i, s) in columns.iter().enumerate() {
                    let on = i == selected;
                    let ink = |on: bool| {
                        if !r.shown {
                            look::OFF
                        } else if on {
                            look::LINEN
                        } else {
                            Color::srgb_u8(0xDD, 0xD3, 0xBF)
                        }
                    };
                    l.spawn((Node { width: k.px(wide), flex_shrink: 0.0, ..k.row(18.0) }, FocusPolicy::Pass)).with_children(|c| {
                        if s.display == Display::Str {
                            let favourite = data.and_then(|d| d.kingdoms.get(r.kingdom)?.as_ref()?.favorites.get(&s.index)).map(|w| tidy(w));
                            let words = favourite.unwrap_or_else(|| resolved(cx, "#score_graph_none"));
                            let px = (wide * 1.9 / words.chars().count().max(1) as f32).clamp(16.0, 21.0);
                            k.say(c, words, k.bold(px), ink(true));
                            return;
                        }
                        let v = of(r, s);
                        let (room, most) = figures[i];
                        c.spawn((Node { width: k.px(room), flex_shrink: 0.0, ..default() }, FocusPolicy::Pass)).with_children(|n| {
                            k.say(n, figure(v, s.display), if on { k.disp(26.0) } else { k.text(22.0) }, ink(on));
                        });
                        let bar = wide - room.max(78.0) - 72.0;
                        if bar < 40.0 {
                            return;
                        }
                        let share = if most > 0.0 { (v / most).clamp(0.0, 1.0) } else { 0.0 };
                        c.spawn((Node { width: k.px(bar), height: k.px(8.0), flex_shrink: 0.0, ..default() }, BackgroundColor(if r.own { Color::srgb_u8(0x40, 0x38, 0x2E) } else { Color::srgb_u8(0x2D, 0x27, 0x20) }), FocusPolicy::Pass)).with_children(|b| {
                            let strength = if !r.shown {
                                0.35
                            } else if on {
                                1.0
                            } else {
                                0.72
                            };
                            b.spawn((Node { width: Val::Percent(share * 100.0), height: Val::Percent(100.0), ..default() }, BackgroundColor(toned(r.line, strength)), FocusPolicy::Pass));
                        });
                    });
                });
            });
            let mut commands = t.commands();
            let mut row = commands.entity(e);
            row.insert(RowHint(if r.shown { format!("Click to hide {} in the chart", r.name) } else { format!("Click to show {} in the chart", r.name) }));
            row.entry::<Node>().and_modify(|mut n| n.column_gap = Val::Px(0.0));
            if r.own {
                // A dim colour laid on strongly: a faint light would show its steps.
                let dim = |r, g, b| Color::srgba_u8(r, g, b, 210);
                row.insert(BackgroundGradient::from(LinearGradient::to_right(vec![ColorStop::percent(dim(0x38, 0x31, 0x27), 0.0), ColorStop::percent(dim(0x24, 0x20, 0x1A), 100.0)])));
            }
        }
    });
    TABLE_TOP + HEAD + height * rows.len() as f32
}

/// What a click on this row of the table does, said while the pointer is on it.
#[derive(Component)]
struct RowHint(String);

#[derive(Component)]
struct Hint;

/// The lines' picture, painted at the size it is shown.
#[derive(Component)]
struct Picture {
    plot: Arc<Plot>,
    painted: Option<u32>,
}

/// The ground that feels the pointer, a little larger than the plot.
#[derive(Component)]
struct Reach(Arc<Plot>);
const REACH: f32 = 14.0;

/// What shows the minute under the pointer.
#[derive(Component)]
enum Mark {
    Line,
    Dot(usize),
    Card { wide: f32, tall: f32 },
}

#[derive(Component)]
enum CardWords {
    Time,
    Name(usize),
    Value(usize),
}

#[derive(Component)]
struct CardSwatch(usize);

fn chart(cx: &Cx, p: &mut ChildSpawnerCommands, defs: &Defs, tab: usize, column: usize, rows: &[Row], top: f32) {
    let k = cx.kit;
    // The favourites are names: the lines stay with the first number there is.
    let stats = |t: usize| defs.tabs[t].stats.iter().filter_map(|&s| defs.stats.get(s));
    let is_number = |s: &&StatDef| s.display != Display::Str;
    let chosen = stats(tab).nth(column).filter(is_number).map(|s| (tab, s));
    let Some((tab, stat)) = chosen.or_else(|| (0..defs.tabs.len()).find_map(|t| Some((t, stats(t).find(is_number)?)))) else { return };
    let Some(data) = cx.front.score_data() else { return };
    let bottom = (k.window.y / k.s.0 - FOOT - 76.0).min(top + 560.0);
    let tall = (bottom - top).max(120.0);
    let series = |r: &Row| -> Vec<f32> { data.kingdoms.get(r.kingdom).and_then(Option::as_ref).map(|d| d.snapshots.iter().map(|s| s.get(stat.index).copied().unwrap_or(0.0)).collect()).unwrap_or_default() };
    let count = data.kingdoms.iter().flatten().map(|d| d.snapshots.len()).max().unwrap_or(0);
    // One line of words around the height `t`.
    let words = |p: &mut ChildSpawnerCommands, l: f32, t: f32, w: f32, side: JustifyContent, words: String, font: TextFont, colour: Color| {
        p.spawn((Node { justify_content: side, align_items: AlignItems::Center, ..k.at(l, t - 13.0, w, 26.0) }, FocusPolicy::Pass)).with_children(|c| {
            k.say(c, words, font, colour);
        });
    };
    if count < 2 {
        words(p, PLOT_LEFT, top + 12.0, 900.0, JustifyContent::FlexStart, "The chart starts after the first minute of a battle.".into(), k.text(21.0), look::DIM);
        return;
    }
    words(p, PLOT_LEFT, top - 23.0, 700.0, JustifyContent::FlexStart, chart_title(&resolved(cx, &defs.tabs[tab].name), &resolved(cx, &stat.name)), k.text(19.0), look::LINEN);
    p.spawn((Node { justify_content: JustifyContent::FlexEnd, align_items: AlignItems::Center, ..k.at(PLOT_LEFT + 700.0, top - 36.0, PLOT_WIDE - 700.0, 26.0) }, FocusPolicy::Pass)).with_children(|c| {
        let e = k.say(c, "", k.text(19.0), look::DIM);
        c.commands().entity(e).insert(Hint);
    });

    // The player's own line lies lowest and is the widest.
    let mut shown: Vec<&Row> = rows.iter().filter(|r| r.shown).collect();
    shown.sort_by_key(|r| !r.own);
    let traces: Vec<Trace> = shown.iter().map(|r| Trace { name: r.name.clone(), colour: r.line, own: r.own, values: series(r), label: 0.0 }).filter(|t| !t.values.is_empty()).collect();
    let all = || traces.iter().flat_map(|t| t.values.iter().copied());
    let (step, below, above) = scale_of(all().fold(0.0, f32::min), all().fold(0.0, f32::max), if tall < 200.0 { 3 } else { 5 });
    let mut plot = Plot { size: Vec2::new(PLOT_WIDE, tall), s: k.s.0, count, lo: (-below * step) as f32, hi: (above * step) as f32, display: stat.display, traces };
    let ends: Vec<f32> = plot.traces.iter().map(|t| plot.y(t.last())).collect();
    for (t, at) in plot.traces.iter_mut().zip(spread(&ends, 24.0, 2.0, tall - 2.0)) {
        t.label = at;
    }
    let plot = Arc::new(plot);

    for i in -below..=above {
        let y = top + plot.y((i * step) as f32);
        p.spawn((Node { height: Val::Px(1.0), ..k.at(PLOT_LEFT, y, PLOT_WIDE, 1.0) }, BackgroundColor(look::light(if i == 0 { 0.3 } else { 0.1 })), FocusPolicy::Pass));
        if !plot.traces.is_empty() {
            words(p, 0.0, y, PLOT_LEFT - 16.0, JustifyContent::FlexEnd, (i * step).to_string(), k.text(18.0), look::DIM);
        }
    }
    let last = count - 1;
    for m in minutes(last, PLOT_WIDE) {
        let said = if m == last { format!("{m} min") } else { m.to_string() };
        words(p, PLOT_LEFT + plot.x(m) - 80.0, bottom + 24.0, 160.0, JustifyContent::Center, said, k.text(18.0), look::DIM);
    }
    if plot.traces.is_empty() {
        words(p, PLOT_LEFT, top + tall * 0.5, PLOT_WIDE, JustifyContent::Center, "Every line is hidden. Click a commander to show it.".into(), k.text(21.0), look::DIM);
        return;
    }

    let longest = plot.traces.iter().map(|t| t.name.chars().count()).max().unwrap_or(0) as f32;
    p.spawn((k.at(PLOT_LEFT, top, PLOT_WIDE, tall), FocusPolicy::Pass)).with_children(|c| {
        c.spawn((ImageNode { image_mode: NodeImageMode::Stretch, ..default() }, Node { position_type: PositionType::Absolute, ..default() }, Picture { plot: plot.clone(), painted: None }, FocusPolicy::Pass));
        for t in &plot.traces {
            words(c, PLOT_WIDE + 18.0, t.label, 300.0, JustifyContent::FlexStart, t.name.clone(), if t.own { k.bold(19.0) } else { k.text(19.0) }, look::LINEN);
        }
        c.spawn((k.at(-REACH, -REACH, PLOT_WIDE + REACH * 2.0, tall + REACH * 2.0), theme::interactive_btn(), Reach(plot.clone())));
        c.spawn((Node { width: Val::Px(1.0), ..k.at(0.0, 0.0, 1.0, tall) }, BackgroundColor(look::light(0.5)), Visibility::Hidden, Mark::Line, FocusPolicy::Pass));
        for (i, t) in plot.traces.iter().enumerate() {
            c.spawn((
                Node { border: UiRect::all(k.px(2.0)), border_radius: BorderRadius::MAX, ..k.at(0.0, 0.0, 14.0, 14.0) },
                BackgroundColor(t.colour),
                BorderColor::all(look::SOOT),
                Visibility::Hidden,
                Mark::Dot(i),
                FocusPolicy::Pass,
            ));
        }
        let (wide, tall) = ((longest * 10.5 + 150.0).clamp(230.0, 420.0), 56.0 + plot.traces.len() as f32 * 28.0);
        c.spawn((k.sheet(wide), Visibility::Hidden, Mark::Card { wide, tall }, FocusPolicy::Pass))
            .insert(Node { padding: UiRect::new(k.px(18.0), k.px(18.0), k.px(12.0), k.px(10.0)), border_radius: BorderRadius::all(k.px(3.0)), flex_direction: FlexDirection::Column, ..k.at(0.0, 0.0, wide, tall) })
            .with_children(|card| {
                let line = |h: f32| (Node { width: Val::Percent(100.0), height: k.px(h), flex_shrink: 0.0, ..k.row(12.0) }, FocusPolicy::Pass);
                card.spawn(line(34.0)).with_children(|r| {
                    let e = k.say(r, "", k.text(19.0), look::DIM);
                    r.commands().entity(e).insert(CardWords::Time);
                });
                for i in 0..plot.traces.len() {
                    card.spawn(line(28.0)).with_children(|r| {
                        r.spawn((Node { width: k.px(10.0), height: k.px(18.0), flex_shrink: 0.0, ..default() }, BackgroundColor(look::DIM), CardSwatch(i), FocusPolicy::Pass));
                        let e = k.say(r, "", k.text(19.5), look::LINEN);
                        r.commands().entity(e).insert(CardWords::Name(i));
                        k.spring(r);
                        let e = k.say(r, "", k.bold(19.5), look::LINEN);
                        r.commands().entity(e).insert(CardWords::Value(i));
                    });
                }
            });
    });
}

fn hints(rows: Query<(&Interaction, &RowHint)>, mut hint: Query<&mut Text, With<Hint>>) {
    let said = rows.iter().find(|(i, _)| **i != Interaction::None).map_or("", |(_, h)| h.0.as_str());
    for mut t in &mut hint {
        if t.0 != said {
            t.0 = said.to_string();
        }
    }
}

/// The minute nearest to the pointer: a line, a dot on every side's own, and a
/// small card with the time and the values, the highest first.
fn hover(
    windows: Query<&Window, With<PrimaryWindow>>,
    reach: Query<(&Interaction, &ComputedNode, &UiGlobalTransform, &Reach)>,
    mut marks: Query<(&Mark, &mut Node, &mut Visibility)>,
    mut words: Query<(&CardWords, &mut Text)>,
    mut swatches: Query<(&CardSwatch, &mut BackgroundColor)>,
) {
    let found = reach.iter().next().filter(|(i, ..)| **i != Interaction::None).and_then(|(_, node, at, reach)| {
        let pointer = windows.single().ok()?.physical_cursor_position()?;
        let plot = &reach.0;
        let from = pointer - (at.translation - node.size() * 0.5);
        let design = from / node.size().max(Vec2::ONE) * (plot.size + REACH * 2.0) - REACH;
        let last = plot.count - 1;
        Some((plot, (design.x / plot.size.x * last as f32).round().clamp(0.0, last as f32) as usize, design.y))
    });
    let Some((plot, minute, pointer)) = found else {
        for (_, _, mut v) in &mut marks {
            v.set_if_neq(Visibility::Hidden);
        }
        return;
    };
    let x = plot.x(minute);
    let value = |i: usize| plot.traces.get(i).and_then(|t| t.values.get(minute)).copied();
    for (mark, mut node, mut v) in &mut marks {
        let place = match *mark {
            Mark::Line => Some((x, 0.0)),
            Mark::Dot(i) => value(i).map(|v| (x - 7.0, plot.y(v) - 7.0)),
            Mark::Card { wide, tall } => {
                let left = if x + 24.0 + wide > plot.size.x + 120.0 { x - 24.0 - wide } else { x + 24.0 };
                // Beside the pointer, and off the bar along the bottom.
                Some((left, (pointer - tall * 0.5).max(-30.0).min(plot.size.y + 40.0 - tall)))
            }
        };
        v.set_if_neq(if place.is_some() { Visibility::Inherited } else { Visibility::Hidden });
        let Some((left, top)) = place else { continue };
        let want = (Val::Px(left * plot.s), Val::Px(top * plot.s));
        if (node.left, node.top) != want {
            (node.left, node.top) = want;
        }
    }
    let mut order: Vec<usize> = (0..plot.traces.len()).collect();
    order.sort_by(|&a, &b| value(b).unwrap_or(f32::MIN).total_cmp(&value(a).unwrap_or(f32::MIN)));
    for (word, mut text) in &mut words {
        let said = match *word {
            CardWords::Time => match minute {
                0 => "At the start".to_string(),
                1 => "1 minute".to_string(),
                n => format!("{n} minutes"),
            },
            CardWords::Name(n) => order.get(n).map(|&i| plot.traces[i].name.clone()).unwrap_or_default(),
            CardWords::Value(n) => order.get(n).map(|&i| value(i).map_or("-".to_string(), |v| figure(v, plot.display))).unwrap_or_default(),
        };
        if text.0 != said {
            text.0 = said;
        }
    }
    for (s, mut ground) in &mut swatches {
        if let Some(&i) = order.get(s.0) {
            ground.set_if_neq(BackgroundColor(plot.traces[i].colour));
        }
    }
}

/// Paint the lines anew when the page is built or shown at another size.
fn paint(mut pictures: Query<(&mut Picture, &mut ImageNode, &mut Node)>, mut images: ResMut<Assets<Image>>, ui_scale: Res<UiScale>, windows: Query<&Window, With<PrimaryWindow>>) {
    let Ok(window) = windows.single() else { return };
    let screen = ui_scale.0.max(0.25) * window.scale_factor();
    for (mut picture, mut image, mut node) in &mut pictures {
        let size = picture.plot.s * screen;
        if picture.painted == Some(size.to_bits()) {
            continue;
        }
        picture.painted = Some(size.to_bits());
        let (data, [w, h], out) = lines(&picture.plot, size);
        let mut img = Image::new(Extent3d { width: w, height: h, depth_or_array_layers: 1 }, TextureDimension::D2, data, TextureFormat::Rgba8UnormSrgb, RenderAssetUsages::RENDER_WORLD);
        img.sampler = ImageSampler::nearest();
        image.image = images.add(img);
        // One pixel of the picture is one of the screen.
        node.left = Val::Px(-(out as f32) / screen);
        node.top = Val::Px(-(out as f32) / screen);
        node.width = Val::Px(w as f32 / screen);
        node.height = Val::Px(h as f32 / screen);
    }
}

/// The lines as a picture: its bytes, its size, and how far it reaches past the
/// plot's upper left corner. `k` is screen pixels for one of the design.
fn lines(plot: &Plot, k: f32) -> (Vec<u8>, [u32; 2], u32) {
    let out = (12.0 * k).ceil() as u32;
    let size = [(plot.size.x * k).ceil() as u32 + out * 2, (plot.size.y * k).ceil() as u32 + out * 2];
    let mut c = Canvas::new(size[0] as usize, size[1] as usize);
    let at = |x: f32, y: f32| Vec2::new(x, y) * k + out as f32;
    let half = |px: f32| (px * k).max(1.2) * 0.5;
    for t in &plot.traces {
        let colour = LinearRgba::from(t.colour);
        let points: Vec<Vec2> = t.values.iter().enumerate().map(|(i, v)| at(plot.x(i), plot.y(*v))).collect();
        let Some(&end) = points.last() else { continue };
        // Its name stands beside its end, or a thin line leads there.
        let edge = at(plot.size.x, plot.y(t.last()));
        if edge.x - end.x > 1.0 {
            c.stroke(end, edge, half(1.2));
            c.lay(colour.with_alpha(0.5));
        }
        let name = at(plot.size.x + 11.0, t.label);
        if (name.y - edge.y).abs() > 3.0 * k {
            c.stroke(edge, name, half(1.2));
            c.lay(colour.with_alpha(0.7));
        }
        for pair in points.windows(2) {
            c.stroke(pair[0], pair[1], half(if t.own { 4.5 } else { 3.0 }));
        }
        c.lay(colour);
        c.stroke(end, end, 6.0 * k);
        c.lay(colour);
    }
    (c.bytes(), size, out)
}

/// A clear picture to draw smooth lines on, in linear light.
struct Canvas {
    w: usize,
    h: usize,
    /// Colour times its share, and the share.
    ink: Vec<[f32; 4]>,
    /// How much of each pixel the strokes since the last [`Canvas::lay`] cover,
    /// and the columns and rows they touch.
    cover: Vec<f32>,
    touched: [usize; 4],
}

impl Canvas {
    fn new(w: usize, h: usize) -> Self {
        Self { w, h, ink: vec![[0.0; 4]; w * h], cover: vec![0.0; w * h], touched: [w, 0, h, 0] }
    }

    /// A line with round ends, `half` its width.
    fn stroke(&mut self, a: Vec2, b: Vec2, half: f32) {
        let d = b - a;
        let len = d.length_squared();
        let past = half + 1.0;
        let span = |lo: f32, hi: f32, most: usize| ((lo - past).floor().max(0.0) as usize, ((hi + past).ceil().max(0.0) as usize).min(most));
        let (x0, x1) = span(a.x.min(b.x), a.x.max(b.x), self.w);
        for x in x0..x1 {
            let cx = x as f32 + 0.5;
            // The piece of the line this column can touch.
            let (from, to) = if d.x.abs() > 1e-4 {
                let y = |x: f32| a.y + d.y * ((x - a.x) / d.x).clamp(0.0, 1.0);
                (y(cx - past), y(cx + past))
            } else {
                (a.y, b.y)
            };
            let (y0, y1) = span(from.min(to), from.max(to), self.h);
            for y in y0..y1 {
                let p = Vec2::new(cx, y as f32 + 0.5) - a;
                let t = if len > 0.0 { (p.dot(d) / len).clamp(0.0, 1.0) } else { 0.0 };
                let share = (half + 0.5 - (p - d * t).length()).clamp(0.0, 1.0);
                let c = &mut self.cover[y * self.w + x];
                *c = c.max(share);
            }
            if y0 < y1 {
                let t = self.touched;
                self.touched = [t[0].min(x), t[1].max(x + 1), t[2].min(y0), t[3].max(y1)];
            }
        }
    }

    /// Fill what the strokes cover with a colour.
    fn lay(&mut self, colour: LinearRgba) {
        let [x0, x1, y0, y1] = std::mem::replace(&mut self.touched, [self.w, 0, self.h, 0]);
        for y in y0..y1 {
            for i in y * self.w + x0..y * self.w + x1 {
                let a = std::mem::take(&mut self.cover[i]) * colour.alpha;
                if a > 0.0 {
                    let new = [colour.red * a, colour.green * a, colour.blue * a, a];
                    for (old, new) in self.ink[i].iter_mut().zip(new) {
                        *old = new + *old * (1.0 - a);
                    }
                }
            }
        }
    }

    fn bytes(&self) -> Vec<u8> {
        let mut out = vec![0; self.ink.len() * 4];
        for (px, ink) in out.chunks_exact_mut(4).zip(&self.ink) {
            let a = ink[3];
            if a > 0.0 {
                px.copy_from_slice(&Srgba::from(LinearRgba::new(ink[0] / a, ink[1] / a, ink[2] / a, a)).to_u8_array());
            }
        }
        out
    }
}

pub fn plugin(app: &mut App) {
    app.add_systems(Update, watch.before(crate::ui::front::frame))
        .add_systems(Update, reset.after(crate::ui::front::frame).before(super::sync_pages))
        .add_systems(Update, (paint, hints, hover).after(super::sync_pages).before(crate::ui::render::paint));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn aftermath(teams: &[u32], end: End, own: Option<usize>, minutes: u32, winner: Option<u32>) -> Aftermath {
        let sides = teams.iter().map(|&team| Some(Side { nation: "rus".into(), general: None, team })).chain([None]).collect();
        Aftermath { map: "Berlin".into(), end, own, minutes, networked: false, winner, sides, tick: 0 }
    }

    #[test]
    fn score_summary_names_the_sides_the_time_and_an_unspoken_winner() {
        let name = |i: usize| format!("Side {}", i + 1);
        assert_eq!(summary(&aftermath(&[0, 0, 1, 1], End::Victory, Some(0), 34, Some(0)), name), "2 against 2, 34 minutes");
        assert_eq!(summary(&aftermath(&[0, 1, 1], End::Defeat, Some(1), 1, Some(0)), name), "2 against 1, 1 minute");
        assert_eq!(summary(&aftermath(&[0, 1, 2], End::Open, Some(0), 0, None), name), "Free for all, 3 sides, less than a minute");
        assert_eq!(summary(&aftermath(&[0, 0, 1], End::Film, None, 12, Some(0)), name), "2 against 1, 12 minutes. Side 1 and Side 2 won");
        assert_eq!(summary(&aftermath(&[0, 1], End::Film, None, 12, Some(u32::MAX)), name), "1 against 1, 12 minutes. Nobody won");
        assert_eq!(summary(&aftermath(&[0], End::Open, Some(0), 0, None), name), "Less than a minute");
    }

    #[test]
    fn score_scale_takes_round_steps_and_little_empty_space() {
        assert_eq!(scale_of(0.0, 8420.0, 5), (3000, 0, 3));
        assert_eq!(scale_of(0.0, 4000.0, 5), (1000, 0, 4));
        assert_eq!(scale_of(0.0, 0.0, 5), (1, 0, 1));
        assert_eq!(scale_of(0.0, 3.0, 5), (1, 0, 3));
        assert_eq!(scale_of(-150.0, 0.0, 5).2, 0);
        for hi in [1.0, 7.0, 19.0, 101.0, 999.0, 12345.0, 9.9e6] {
            for lo in [0.0, -3.0, -800.0] {
                let (step, below, above) = scale_of(lo, hi, 5);
                assert!((1..=5).contains(&(below + above)) && (above * step) as f32 >= hi && (below * step) as f32 >= -lo, "{lo} {hi}: {step} {below} {above}");
            }
        }
    }

    #[test]
    fn score_minutes_end_with_the_last_and_never_crowd_it() {
        assert_eq!(minutes(34, 1500.0), [0, 5, 10, 15, 20, 25, 30, 34]);
        assert_eq!(minutes(1, 1500.0), [0, 1]);
        for last in 1..900 {
            let m = minutes(last, 1500.0);
            assert!(m.len() <= 10 && m[m.len() - 1] == last, "{last}");
            assert!(m.windows(2).all(|w| (w[1] - w[0]) as f32 / last as f32 * 1500.0 >= 79.0), "{last}: {m:?}");
        }
    }

    #[test]
    fn score_labels_keep_their_order_and_their_distance() {
        assert_eq!(spread(&[10.0, 100.0], 24.0, 0.0, 200.0), [10.0, 100.0]);
        assert_eq!(spread(&[100.0, 98.0, 102.0], 24.0, 0.0, 200.0), [100.0, 76.0, 124.0]);
        assert_eq!(spread(&[200.0; 4], 24.0, 0.0, 200.0), [128.0, 152.0, 176.0, 200.0]);
        assert_eq!(spread(&[], 24.0, 0.0, 200.0), Vec::<f32>::new());
    }

    #[test]
    fn score_lines_are_solid_inside_and_soft_at_the_edge() {
        let mut c = Canvas::new(40, 20);
        c.stroke(Vec2::new(5.0, 10.25), Vec2::new(35.0, 10.25), 2.0);
        c.lay(LinearRgba::new(1.0, 0.5, 0.0, 1.0));
        let b = c.bytes();
        let alpha = |x: usize, y: usize| b[(y * 40 + x) * 4 + 3];
        assert_eq!((alpha(20, 9), alpha(20, 10), alpha(20, 4), alpha(20, 15)), (255, 255, 0, 0));
        assert!((1..255).contains(&alpha(20, 12)), "the lower edge is partly covered");
        assert_eq!(alpha(0, 10), 0);
        // A steep line has no holes.
        let mut c = Canvas::new(30, 200);
        c.stroke(Vec2::new(10.0, 10.0), Vec2::new(14.0, 190.0), 1.5);
        c.lay(LinearRgba::WHITE);
        let b = c.bytes();
        for y in 12..188 {
            assert!((0..30).any(|x| b[(y * 30 + x) * 4 + 3] == 255), "row {y}");
        }
    }

    #[test]
    fn score_colours_are_light_enough_for_a_thin_line() {
        for c in [[0.0, 0.3, 1.0], [0.85, 0.0, 0.1], [0.337; 3], [0.49, 0.09, 0.09], [0.373, 0.294, 0.0]] {
            let l = Oklcha::from(bright(c)).lightness;
            assert!(l > 0.54, "{c:?}: {l}");
        }
    }
}
