//! The page to set up a battle: alone, or the room where the players of a
//! network battle wait for each other. The game's own setup screen lies behind
//! it and keeps the state; a choice here goes to it as its own controls' would.
use super::super::kit::PROSE;
use super::super::look::{self, DIM, GOOD, LINEN, OFF, WARN, WEB};
use super::super::menus::staging_slot_control_path;
use super::super::settings::SettingsTab;
use super::super::theme::{interactive_btn, strip_legacy_markup};
use super::super::{UI_SFX_DROPDOWN, play_ui_sound};
use super::parts::PageAction;
use super::*;
use crate::net::STAGING_EDIT;
use crate::ui::custom::NetSource;
use crate::ui::custom::page::{rule_name, rule_values, rule_words, sentence};
use aa_ui::staging::{KingdomSlot, LaunchType, Occupant, StagingState};
use bevy::ui::FocusPolicy;

/// Whether this page is drawn here; the old one shows until it is.
pub const READY: bool = true;

const CHAT: usize = 0;
const RULES: usize = 1;
/// Where the sides begin.
const HIGH: f32 = 110.0;
const HEAD: f32 = 27.0;
const HEADS_APART: f32 = 18.0;

// ---------- what may be done ----------

/// A place in the battle. They are numbered as they are listed, and the squares
/// on the map bear the same numbers.
#[derive(Clone, Copy)]
struct Seat<'a> {
    at: usize,
    slot: &'a KingdomSlot,
}

fn is_film(st: &StagingState) -> bool {
    st.launch_type == LaunchType::LoadFilm
}

/// Nothing may be changed any more.
fn settled(st: &StagingState) -> bool {
    st.locked || st.countdown
}

fn own(o: &Occupant) -> bool {
    matches!(o, Occupant::Human { local: true, .. } | Occupant::Ai { local: true, .. })
}

fn empty(s: &KingdomSlot) -> bool {
    matches!(s.occupant, Occupant::None)
}

/// An open seat has no nation unless the map gives it one.
fn has_nation(s: &KingdomSlot) -> bool {
    !empty(s) || s.required || s.fixed_nation.is_some() || s.fixed_faction.is_some()
}

/// This player may pick the seat's nation, general and level.
fn may_choose(st: &StagingState, s: &KingdomSlot) -> bool {
    !settled(st) && has_nation(s) && (!st.networked || (!empty(s) && (st.local_is_host || own(&s.occupant))))
}

/// This player may give the seat to the computer, or take it from it.
fn may_seat(st: &StagingState, s: &KingdomSlot) -> bool {
    !settled(st)
        && match &s.occupant {
            Occupant::None => !s.closed,
            Occupant::Ai { local, .. } => *local || st.local_is_host,
            Occupant::Human { .. } => false,
        }
}

/// The host sets what the battle is about.
fn may_rule(st: &StagingState) -> bool {
    st.local_is_host && !settled(st)
}

/// Those the battle waits for, and whether they still get the map.
fn awaited(st: &StagingState) -> Vec<(&str, bool)> {
    st.teams
        .iter()
        .flat_map(|t| &t.kingdoms)
        .filter_map(|k| match &k.occupant {
            Occupant::Human { name, on_host: false, ready, download, .. } if !ready || download.is_some() => Some((name.as_str(), download.is_some())),
            _ => None,
        })
        .collect()
}

// ---------- words ----------

/// `2v2` is "2 against 2", and "4 Free For All" names every side.
fn format_words(label: &str) -> String {
    let counts: Vec<&str> = label.split(['v', 'V']).map(str::trim).collect();
    if counts.len() > 1 && counts.iter().all(|c| !c.is_empty() && c.bytes().all(|b| b.is_ascii_digit())) {
        return counts.join(" against ");
    }
    match label.split_whitespace().next().and_then(|n| n.parse::<u32>().ok()) {
        Some(2) => "1 against 1".into(),
        Some(n) => format!("Free for all, {n} sides"),
        None => sentence(label),
    }
}

/// A map's name without the sides at its front: the page says those itself.
fn map_title(name: &str) -> String {
    let name = strip_legacy_markup(name);
    let name = name.trim();
    let bare = name.strip_prefix('(').and_then(|n| n.split_once(')')).filter(|(n, _)| n.bytes().all(|b| b.is_ascii_digit() || b == b'v' || b == b'V'));
    bare.map_or(name, |(_, rest)| rest.trim()).to_string()
}

fn short(nation: &str) -> String {
    nation.strip_prefix("nation_").unwrap_or(nation).to_ascii_lowercase()
}

fn capital(words: &str) -> String {
    let mut c = words.chars();
    c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
}

fn colour(s: &KingdomSlot) -> Color {
    Color::srgb(s.color[0], s.color[1], s.color[2])
}

/// A side's colour as the colour of a name on the dark ground.
fn ink(c: Color) -> Color {
    c.mix(&Color::WHITE, 0.38)
}

fn names(list: &[&str]) -> String {
    match list {
        [] => String::new(),
        [one] => (*one).to_string(),
        [one, two] => format!("{one} and {two}"),
        more => format!("{} commanders", more.len()),
    }
}

/// A computer player's name is its general's; the game writes "Rommel AI".
fn computer_name(name: &str) -> String {
    let name = strip_legacy_markup(name);
    name.trim().trim_end_matches(" AI").to_string()
}

/// How many fight in a format, and in how many teams, to list the small ones first.
fn format_size(label: &str) -> (u32, usize) {
    let counts: Vec<u32> = label.split(|c: char| !c.is_ascii_digit()).filter_map(|n| n.parse().ok()).collect();
    (counts.iter().sum(), if counts.len() > 1 { counts.len() } else { 99 })
}

/// The seat's level: which of the game's it is, and its word.
fn level(front: &Front, st: &StagingState, s: &KingdomSlot) -> (usize, String) {
    let i = s.handicap.as_ref().and_then(|h| st.handicaps.iter().position(|(id, _)| id == h)).unwrap_or(st.handicaps.len() / 2);
    (i, capital(&front.computer_level(i as u8)))
}

/// A line of the room's log: who says it and in which colour, or none for the
/// game itself.
struct Said {
    who: Option<(String, Color)>,
    words: String,
}

fn said(st: &StagingState, line: &str) -> Said {
    let line = strip_legacy_markup(line);
    let (team, rest) = match line.strip_prefix('[').and_then(|l| l.split_once("] ")) {
        Some((_, rest)) => (true, rest),
        None => (false, line.as_str()),
    };
    let sides = st.teams.iter().flat_map(|t| &t.kingdoms).map(|k| (&k.occupant, ink(colour(k))));
    let who = sides.chain(st.observers.iter().map(|o| (o, WEB))).find_map(|(o, c)| {
        let (Occupant::Human { name, .. } | Occupant::Ai { name, .. }) = o else { return None };
        let words = rest.strip_prefix(name.as_str())?.strip_prefix(": ")?;
        Some((name.clone(), c, words.to_string()))
    });
    match who {
        Some((name, c, words)) => Said { who: Some((name, c)), words: if team { format!("(to the team) {words}") } else { words } },
        None => Said { who: None, words: line },
    }
}

/// The game's last word on what went wrong, and what stands in the way.
fn note(front: &Front, st: &StagingState, seats: &[Seat]) -> (String, Color) {
    if st.countdown {
        let left = front.ui.messages.messages.front().and_then(|m| m.text.trim().parse::<u32>().ok());
        return (left.map_or("The battle is about to start.".into(), |n| format!("The battle starts in {n}.")), LINEN);
    }
    if st.networked {
        let of = |map: bool| awaited(st).into_iter().filter(|w| w.1 == map).map(|w| w.0).collect::<Vec<&str>>();
        let (getting, late) = (of(true), of(false));
        let words = if !st.local_is_host && !st.local_has_kingdom {
            "You watch this battle. Take an open seat to fight in it.".into()
        } else if !st.local_is_host && !st.local_ready {
            "Press Ready when your side is set.".into()
        } else if !getting.is_empty() {
            format!("Waiting until {} {} the map.", names(&getting), if getting.len() == 1 { "has" } else { "have" })
        } else if !late.is_empty() {
            format!("Waiting for {}.", names(&late))
        } else if !st.local_is_host {
            "Everyone is ready. The host starts the battle.".into()
        } else if seats.iter().any(|s| matches!(s.slot.occupant, Occupant::Human { local: false, .. })) {
            "Everyone is ready.".into()
        } else {
            String::new()
        };
        return (words, DIM);
    }
    if let Some((low, high)) = front.custom.good_for_sides() {
        let sides = seats.iter().filter(|s| !empty(s.slot)).count() as i32;
        if sides > high {
            let good = if low == high { high.to_string() } else { format!("{low} to {high}") };
            return (format!("This map is small for {sides} sides. It is good for {good}."), WARN);
        }
    }
    (String::new(), DIM)
}

// ---------- what the page's buttons do ----------

#[derive(Component, Clone, Debug)]
pub enum SetupAction {
    /// A seat's `Nation`, `Faction` (its general) or `Handicap` (its level).
    Choose { seat: usize, what: &'static str, value: String },
    /// Who plays there: `_open`, `_random` or one of the computer's generals.
    Player { seat: usize, value: String },
    /// A command about the seat, or about the one who sits on it.
    Seat { seat: usize, command: &'static str },
    Observer { at: usize, command: &'static str },
    Run(String),
}

/// The row of an observer in the game's own list.
fn observer_row(front: &Front, at: usize) -> Option<String> {
    const LIST: &str = "Root/StagingMenu/WorldParamsPanel/Slots/ItemPanel";
    let list = front.ui.widget(LIST)?;
    let rows = list.children.iter().zip(aa_ui::ui::child_segments(list)).filter(|(c, _)| c.name == "ObserverSlot");
    rows.map(|(_, seg)| format!("{LIST}/{seg}")).nth(at)
}

/// The commands about a seat are for the row that is chosen.
fn with_row(front: &mut Front, row: Option<String>, command: &str) {
    let Some(row) = row else { return };
    let Some(tag) = front.ui.widget(&row).map(|w| w.tag) else { return };
    let Front { custom, ui, .. } = front;
    custom.event(ui, &aa_ui::ui::UiEvent::Selected { widget: row.clone(), tag });
    front.queued_widget_commands.push((format!("{row}/MoveHere"), command.to_string()));
}

fn setup_actions(mut front: ResMut<Front>, q: Query<(&Interaction, &SetupAction), Changed<Interaction>>) {
    for (at, action) in &q {
        if *at != Interaction::Pressed || !matches!(front.page, FrontPage::Staging) {
            continue;
        }
        play_ui_sound(&mut front, UI_SFX_DROPDOWN);
        let front = &mut *front;
        match action {
            SetupAction::Choose { seat, what, value } => {
                let Some(path) = staging_slot_control_path(front, *seat, what) else { continue };
                let Front { custom, ui, lan, .. } = front;
                if lan.active() {
                    lan.staging_select(ui, custom, &path, value);
                } else {
                    custom.select(ui, &path, 0, value);
                }
            }
            SetupAction::Player { seat, value } => {
                if let Some(path) = staging_slot_control_path(front, *seat, "AISelector") {
                    front.queued_widget_commands.push((path, format!("StagingSelectSAI {value}")));
                }
            }
            SetupAction::Seat { seat, command } => {
                let row = staging_slot_control_path(front, *seat, "").map(|p| p.trim_end_matches('/').to_string());
                with_row(front, row, command);
            }
            SetupAction::Observer { at, command } => {
                let row = observer_row(front, *at);
                with_row(front, row, command);
            }
            SetupAction::Run(command) => front.queued_commands.push(command.clone()),
        }
    }
}

pub fn plugin(app: &mut App) {
    app.add_systems(Update, setup_actions.before(super::sync_pages));
}

// ---------- where the sides stand ----------

/// How large a side is drawn: as large as lets all of them fit.
struct Size {
    row: f32,
    face: (f32, f32),
    general: f32,
    nation: f32,
    gaps: [f32; 3],
}

const LARGE: Size = Size { row: 190.0, face: (154.0, 162.0), general: 36.0, nation: 20.0, gaps: [4.0, 10.0, 12.0] };
const MEDIUM: Size = Size { row: 142.0, face: (118.0, 118.0), general: 30.0, nation: 18.0, gaps: [5.0, 9.0, 9.0] };
const SMALL: Size = Size { row: 112.0, face: (94.0, 92.0), general: 26.0, nation: 18.0, gaps: [4.0, 9.0, 0.0] };

enum Line<'a> {
    /// The teams' names, with the number of each team.
    Heads([Option<(usize, String)>; 2]),
    Seats([Option<Seat<'a>>; 2]),
}

/// Two teams beside each other; sides without a team fill both halves.
fn lines(st: &StagingState) -> Vec<Line<'_>> {
    let mut at = 0;
    let teams: Vec<(usize, Option<String>, Vec<Seat>)> = st
        .teams
        .iter()
        .enumerate()
        .map(|(t, team)| {
            let seats = team.kingdoms.iter().map(|slot| {
                at += 1;
                Seat { at: at - 1, slot }
            });
            (t, team.name.as_deref().map(|n| sentence(&strip_legacy_markup(n))), seats.collect())
        })
        .collect();
    let (named, alone): (Vec<_>, Vec<_>) = teams.iter().partition(|(_, name, _)| name.is_some());
    let mut out = Vec::new();
    for pair in named.chunks(2) {
        let side = |i: usize| pair.get(i).map(|(t, name, _)| (*t, name.clone().unwrap_or_default()));
        out.push(Line::Heads([side(0), side(1)]));
        for row in 0..pair.iter().map(|(_, _, s)| s.len()).max().unwrap_or(0) {
            let seat = |i: usize| pair.get(i).and_then(|(_, _, s)| s.get(row).copied());
            out.push(Line::Seats([seat(0), seat(1)]));
        }
    }
    for (t, _, seats) in alone {
        out.push(Line::Heads([Some((*t, match (named.is_empty(), seats.len()) {
            (true, 2) => "Both sides",
            (true, _) => "Every side for itself",
            _ => "On their own",
        }.into())), None]));
        out.extend(seats.chunks(2).map(|c| Line::Seats([c.first().copied(), c.get(1).copied()])));
    }
    out
}

fn tall(lines: &[Line], size: &Size) -> f32 {
    let heads = lines.iter().filter(|l| matches!(l, Line::Heads(_))).count() as f32;
    heads * HEAD + (heads - 1.0).max(0.0) * HEADS_APART + (lines.len() as f32 - heads) * size.row
}

/// The size, and whether even the smallest needs to scroll.
fn fit(lines: &[Line], room: f32) -> (&'static Size, bool) {
    // Two rows look best large; from three on the lower half needs the room.
    if tall(lines, &LARGE) <= room.min(460.0) {
        (&LARGE, false)
    } else if tall(lines, &MEDIUM) <= room {
        (&MEDIUM, false)
    } else {
        (&SMALL, tall(lines, &SMALL) > room)
    }
}

// ---------- the page ----------

struct View<'a> {
    k: Kit<'a>,
    front: &'a Front,
    st: &'a StagingState,
    ui: &'a PageUi,
    seats: Vec<Seat<'a>>,
    /// Each side's general, as far as one is chosen.
    faces: Vec<Option<Handle<Image>>>,
    map: Option<super::super::atlas::Sheet>,
}

fn all_seats(st: &StagingState) -> Vec<Seat<'_>> {
    if is_film(st) {
        return Vec::new();
    }
    st.teams.iter().flat_map(|t| &t.kingdoms).enumerate().map(|(at, slot)| Seat { at, slot }).collect()
}

/// The map's file, when it is one that lies there already.
fn map_file(front: &Front) -> Option<String> {
    match front.custom.net_source()? {
        NetSource::Map { path, .. } => Some(path),
        NetSource::Random { .. } => None,
    }
}

/// Where the seats start on the map: their record's id in it.
fn starts(front: &Front, seats: &[Seat], map: &super::super::atlas::Sheet) -> Vec<(Vec2, Color, String)> {
    seats
        .iter()
        .filter_map(|s| {
            let id = front.custom.net_slot_ids(&front.ui, &staging_slot_control_path(front, s.at, "Name")?)?;
            let (_, at) = map.starts.iter().find(|(m, _)| m.eq_ignore_ascii_case(&id))?;
            Some((*at, colour(s.slot), (s.at + 1).to_string()))
        })
        .collect()
}

pub fn sig(cx: &mut Cx, h: &mut impl Hasher) {
    let st = &cx.front.custom.state;
    (st.networked, st.local_is_host, st.locked, st.countdown, st.local_has_kingdom, st.local_ready, st.scoring_available, st.observers_allowed).hash(h);
    (&st.game_name, &st.team_format, &st.map_name, st.map_size, st.players, &st.can_join_team, st.team_formats.len()).hash(h);
    format!("{:?}{:?}{:?}", st.launch_type, st.teams, st.observers).hash(h);
    for (rule, value) in cx.front.custom.open_rules() {
        (&rule.ids, value).hash(h);
    }
    saved_games(cx.front).hash(h);
    if st.networked {
        cx.front.lan.is_internet().hash(h);
        cx.front.ui.editbox_text(STAGING_EDIT).hash(h);
        super::super::lobby::editbox_is_focused(cx.front, STAGING_EDIT).hash(h);
        crate::net::staging_chat_to_team(&cx.front.ui).hash(h);
        cx.front.ui.messages.messages.iter().take(14).for_each(|m| m.id.hash(h));
    }
    if let Some(path) = map_file(cx.front) {
        cx.atlas.sheet(cx.front, &path).is_some().hash(h);
    }
}

/// The list of saved games can be opened.
fn saved_games(front: &Front) -> bool {
    let st = &front.custom.state;
    !st.networked && may_rule(st) && front.ui.widget("Root/StagingMenu/SaveButton").is_some_and(|w| w.flags & aa_ui::state::widget_flag::ENABLED != 0)
}

pub fn spawn(commands: &mut Commands, cx: &mut Cx) -> Entity {
    let front = cx.front;
    let st = &front.custom.state;
    let seats = all_seats(st);
    let faces = seats
        .iter()
        .map(|s| {
            let nation = s.slot.fixed_nation.as_ref().or(s.slot.nation.as_ref())?;
            let general = s.slot.fixed_faction.as_ref().or(s.slot.faction.as_ref())?;
            has_nation(s.slot).then(|| cx.general(&short(nation), Some(general)))?
        })
        .collect();
    let map = map_file(front).and_then(|p| cx.atlas.sheet(front, &p));
    let v = View { k: cx.kit, front, st, ui: cx.ui, seats, faces, map };
    let k = v.k;

    let root = k.root(commands, 45, ModernMenuRoot);
    commands.entity(root).with_children(|p| {
        k.scene(p, "setup", true);
        v.top(p);
        k.stage(p, |p| {
            // The rules or the talk take what the sides leave them.
            let floor = k.window.y / k.s.0 - super::super::kit::FOOT - 16.0;
            let rules = v.front.custom.open_rules().len() + if st.networked { 2 } else { 0 };
            let least = if is_film(st) {
                0.0
            } else if st.networked {
                65.0 + 96.0 + 58.0
            } else {
                65.0 + 46.0 * rules.div_ceil(2).min(3) as f32
            };
            let used = v.sides(p, floor - least - 22.0 - HIGH);
            let top = (HIGH + used + 22.0).max(562.0);
            if !is_film(st) {
                v.lower(p, top, floor - top);
            }
            v.right(p);
        });
        v.foot(p);
        v.open_list(p);
    });
    root
}

/// A value to choose, `rest` its colour while the pointer is elsewhere.
fn pick(k: &Kit, p: &mut ChildSpawnerCommands, words: impl Into<String>, font: TextFont, arrow: f32, rest: Color, id: String) {
    p.spawn((interactive_btn(), Node { flex_shrink: 0.0, ..k.row(10.0) }, PageAction::Open(id))).with_children(|b| {
        k.warm(b, words, font, rest, Color::WHITE);
        k.icon(b, "f_down", arrow, WEB);
    });
}

/// Room before the next piece of a row.
fn gap(k: &Kit, p: &mut ChildSpawnerCommands, wide: f32) {
    p.spawn(Node { width: k.px(wide), flex_shrink: 0.0, ..default() });
}

impl View<'_> {
    fn top(&self, p: &mut ChildSpawnerCommands) {
        let (k, st) = (self.k, self.st);
        p.spawn((
            Node { position_type: PositionType::Absolute, left: Val::Px(0.0), right: Val::Px(0.0), top: Val::Px(0.0), height: k.px(super::super::kit::TOP), padding: UiRect::horizontal(k.px(k.side())), ..k.row(26.0) },
            BackgroundGradient::from(LinearGradient::to_bottom(vec![ColorStop::percent(Color::srgb_u8(0x13, 0x10, 0x0D), 0.0), ColorStop::percent(Color::srgb_u8(0x19, 0x16, 0x11), 100.0)])),
        ))
        .with_children(|b| {
            let title = if is_film(st) {
                "Film".to_string()
            } else if st.networked && !st.game_name.trim().is_empty() {
                st.game_name.trim().chars().take(36).collect()
            } else {
                "Custom battle".to_string()
            };
            let title = k.say(b, title, k.disp(34.0), LINEN);
            if !is_film(st) {
                let after = k.px(18.0);
                b.commands().entity(title).entry::<Node>().and_modify(move |mut n| n.margin.right = after);
                let now = st.team_formats.iter().find(|(id, _)| Some(id) == st.team_format.as_ref()).map_or("Own sides".into(), |(_, label)| format_words(label));
                let ink = Color::srgb_u8(0xDD, 0xD3, 0xBF);
                if may_rule(st) && !st.team_formats.is_empty() {
                    pick(&k, b, now, k.disp(26.0), 18.0, ink, "format".into());
                } else {
                    k.say(b, now, k.disp(26.0), ink);
                }
            }
            k.spring(b);
            if st.networked && (st.observers_allowed || !st.observers.is_empty()) {
                let words = match st.observers.len() {
                    0 => "Nobody watches".to_string(),
                    1 => "1 watches".to_string(),
                    n => format!("{n} watch"),
                };
                if self.observer_rows().is_empty() {
                    k.say(b, words, k.text(20.0), DIM);
                } else {
                    pick(&k, b, words, k.text(20.0), 14.0, DIM, "observers".into());
                }
            }
            if !is_film(st) {
                let open = self.seats.iter().filter(|s| !s.slot.closed || !empty(s.slot)).count();
                let taken = self.seats.iter().filter(|s| !empty(s.slot)).count();
                k.say(b, format!("{taken} of {open} commanders"), k.text(20.0), DIM);
            }
        });
    }

    /// The sides, in no more than `room`; says how much they took.
    fn sides(&self, p: &mut ChildSpawnerCommands, room: f32) -> f32 {
        let (k, st) = (self.k, self.st);
        if is_film(st) {
            self.film_sides(p, room);
            return room;
        }
        let lines = lines(st);
        let (size, scrolls) = fit(&lines, room);
        let high = tall(&lines, size).min(room);
        // The frames reach a little past their pictures.
        const EDGE: f32 = 10.0;
        let fill = |p: &mut ChildSpawnerCommands| {
            for (i, line) in lines.iter().enumerate() {
                let mut node = Node { width: k.px(1090.0), margin: UiRect::left(k.px(EDGE)), flex_shrink: 0.0, column_gap: k.px(50.0), ..default() };
                if matches!(line, Line::Heads(_)) {
                    node.height = k.px(HEAD);
                    node.align_items = AlignItems::Center;
                    node.margin.top = if i > 0 { k.px(HEADS_APART) } else { Val::Px(0.0) };
                }
                p.spawn(node).with_children(|r| {
                    for half in 0..2 {
                        r.spawn(Node { width: k.px(520.0), flex_shrink: 0.0, ..k.row(18.0) }).with_children(|r| match line {
                            Line::Heads(names) => {
                                if let Some((team, words)) = &names[half] {
                                    parts::head(&k, r, words, 27.0);
                                    if !settled(st) && st.can_join_team.get(*team).copied().unwrap_or(false) {
                                        r.spawn((interactive_btn(), Node { padding: UiRect::axes(k.px(8.0), k.px(6.0)), ..default() }, MenuAction::FrontCommand(format!("StagingMoveToTeam {team}"))))
                                            .with_children(|b| {
                                                k.warm(b, "Join this team", k.text(20.0), DIM, LINEN);
                                            });
                                    }
                                }
                            }
                            Line::Seats(pair) => {
                                if let Some(seat) = pair[half] {
                                    self.seat(r, seat, size);
                                }
                            }
                        });
                    }
                });
            }
        };
        let node = k.at(SIDE_AT - EDGE, HIGH, 1090.0 + 2.0 * EDGE + 20.0, high);
        if scrolls {
            parts::scroll(&k, p, self.ui, "sides", node, fill);
        } else {
            p.spawn(Node { flex_direction: FlexDirection::Column, ..node }).with_children(fill);
        }
        high
    }

    fn seat(&self, r: &mut ChildSpawnerCommands, seat: Seat, size: &Size) {
        let (k, st) = (self.k, self.st);
        let Seat { at, slot } = seat;
        let small = size.row < 120.0;
        let choose = may_choose(st, slot);
        let nation_id = slot.fixed_nation.as_ref().or(slot.nation.as_ref());
        let nation = nation_id.and_then(|id| st.nations.iter().find(|n| &n.id == id));
        let who_px = if small { 18.0 } else { 20.0 };

        let general_id = slot.fixed_faction.as_ref().or(slot.faction.as_ref());
        let seen = self.faces.get(at).is_some_and(Option::is_some);
        let part = k.part(format!("seat {at}"), (nation_id, general_id, seen, size.row as i32), (0, 0), How::Blend);
        r.spawn((Node { height: k.px(size.row), ..k.row(26.0) }, part)).with_children(|r| {
            let face = k.frame(r, self.faces.get(at).cloned().flatten(), size.face.0, size.face.1, Some(if slot.closed && empty(slot) { look::TROUGH } else { colour(slot) }));
            if self.faces.get(at).is_none_or(Option::is_none) {
                r.commands().entity(face).entry::<Node>().and_modify(|mut n| {
                    n.align_items = AlignItems::Center;
                    n.justify_content = JustifyContent::Center;
                });
                let icon = if slot.closed && empty(slot) {
                    "f_lock"
                } else if has_nation(slot) {
                    "f_dice"
                } else {
                    "f_men"
                };
                r.commands().entity(face).with_children(|f| k.icon(f, icon, size.face.1 * 0.34, OFF));
            }
            r.spawn(k.column(0.0)).with_children(|c| {
                c.spawn(Node { min_height: k.px(24.0), ..k.row(0.0) }).with_children(|l| {
                    self.who(l, seat, who_px);
                    if small {
                        gap(&k, l, 18.0);
                        self.readiness(l, slot);
                    }
                });

                let line = |gap: f32| Node { margin: UiRect::top(k.px(gap)), ..k.row(12.0) };
                let general = slot.fixed_faction.as_ref().or(slot.faction.as_ref()).and_then(|id| nation.and_then(|n| n.factions.iter().find(|f| &f.id == id)));
                c.spawn(Node { min_height: k.px(size.general * 1.12), ..line(size.gaps[0]) }).with_children(|l| {
                    if has_nation(slot) {
                        let words = general.map_or("Any general".to_string(), |f| strip_legacy_markup(&f.text));
                        if choose && slot.fixed_faction.is_none() && nation.is_some() {
                            pick(&k, l, words, k.disp(size.general), size.general * 0.55, LINEN, format!("general:{at}"));
                        } else {
                            k.say(l, words, k.disp(size.general), LINEN);
                        }
                    } else if !slot.closed && !settled(st) {
                        l.spawn((interactive_btn(), Node { padding: UiRect::vertical(k.px(4.0)), ..default() }, SetupAction::Seat { seat: at, command: "StagingMoveHere" })).with_children(|b| {
                            k.warm(b, "Take this seat", k.disp(size.general * 0.8), LINEN.with_alpha(0.84), Color::WHITE);
                        });
                    }
                });

                let nation_line = |l: &mut ChildSpawnerCommands| {
                    if !has_nation(slot) {
                        return;
                    }
                    ribbon(&k, l, &nation_id.map(|n| short(n)).unwrap_or_default());
                    let words = nation.map_or("Any nation".to_string(), |n| strip_legacy_markup(&n.text));
                    if choose && slot.fixed_nation.is_none() {
                        pick(&k, l, words, k.text(size.nation), 14.0, LINEN, format!("nation:{at}"));
                    } else {
                        k.say(l, words, k.text(size.nation), LINEN);
                    }
                };
                let start_line = |l: &mut ChildSpawnerCommands| {
                    let c = if slot.closed && empty(slot) { look::TROUGH } else { colour(slot) };
                    l.spawn((Node { width: k.px(46.0), height: k.px(18.0), flex_shrink: 0.0, ..default() }, BackgroundColor(c), Outline { width: Val::Px(1.0), offset: Val::Px(0.0), color: look::shade(0.5) }, FocusPolicy::Pass));
                    k.say(l, format!("Start {}", at + 1), k.text(18.0), DIM);
                };
                if small {
                    c.spawn(line(size.gaps[1])).with_children(|l| {
                        start_line(l);
                        gap(&k, l, 4.0);
                        nation_line(l);
                    });
                } else {
                    if has_nation(slot) {
                        c.spawn(line(size.gaps[1])).with_children(nation_line);
                    }
                    c.spawn(line(size.gaps[2])).with_children(|l| {
                        start_line(l);
                        gap(&k, l, 0.0);
                        self.readiness(l, slot);
                    });
                }
            });
        });
    }

    /// Who plays a side, and how well the computer does.
    fn who(&self, l: &mut ChildSpawnerCommands, seat: Seat, px: f32) {
        let (k, st) = (self.k, self.st);
        let Seat { at, slot } = seat;
        let rows = !self.player_rows(seat).is_empty();
        let bold = k.bold(px);
        match &slot.occupant {
            Occupant::None if slot.closed => {
                k.say(l, "Closed", bold, OFF);
            }
            Occupant::None => {
                let words = if slot.required { "Open seat, must be filled" } else { "Open seat" };
                if rows {
                    pick(&k, l, words, bold, 14.0, LINEN, format!("player:{at}"));
                } else {
                    k.say(l, words, bold, LINEN);
                }
            }
            Occupant::Ai { name, client, sai, local } => {
                let general = slot.fixed_faction.as_ref().or(slot.faction.as_ref()).and_then(|id| st.nations.iter().flat_map(|n| &n.factions).find(|f| &f.id == id));
                let like = sai.is_some() && general.is_none_or(|g| !strip_legacy_markup(&g.text).eq_ignore_ascii_case(&computer_name(name)));
                let words = match (like, !local && !client.is_empty()) {
                    (_, true) => format!("{client}'s computer"),
                    (true, _) => format!("Computer, as {}", computer_name(name)),
                    _ => "Computer".into(),
                };
                if rows {
                    pick(&k, l, words, bold, 14.0, LINEN, format!("player:{at}"));
                } else {
                    k.say(l, words, bold, LINEN);
                }
                if !st.handicaps.is_empty() {
                    gap(&k, l, 14.0);
                    let (_, words) = level(self.front, st, slot);
                    if may_choose(st, slot) {
                        pick(&k, l, words, k.text(px), 14.0, DIM, format!("level:{at}"));
                    } else {
                        k.say(l, words, k.text(px), DIM);
                    }
                }
            }
            Occupant::Human { name, local, on_host, .. } => {
                let star = *on_host || (*local && !st.networked);
                let words = |l: &mut ChildSpawnerCommands| {
                    k.warm(l, name.clone(), bold.clone(), LINEN, Color::WHITE);
                    if star {
                        k.icon(l, "f_star", 18.0, WEB);
                    }
                };
                if rows {
                    l.spawn((interactive_btn(), Node { flex_shrink: 0.0, ..k.row(9.0) }, PageAction::Open(format!("player:{at}")))).with_children(|b| {
                        words(b);
                        k.icon(b, "f_down", 14.0, WEB);
                    });
                } else {
                    l.spawn(k.row(9.0)).with_children(words);
                }
            }
        }
    }

    fn readiness(&self, l: &mut ChildSpawnerCommands, slot: &KingdomSlot) {
        let k = self.k;
        if !self.st.networked {
            return;
        }
        let ready = match &slot.occupant {
            Occupant::None | Occupant::Human { on_host: true, .. } => return,
            Occupant::Human { download: Some(part), .. } => {
                let part = if *part > 1.0 { *part } else { *part * 100.0 };
                k.say(l, format!("Getting the map, {part:.0}%"), k.bold(18.0), WARN);
                return;
            }
            Occupant::Human { ready, .. } => *ready,
            Occupant::Ai { .. } => true,
        };
        if ready {
            l.spawn(k.row(7.0)).with_children(|r| {
                k.icon(r, "f_check", 18.0, GOOD);
                k.say(r, "Ready", k.bold(18.0), GOOD);
            });
        } else {
            k.say(l, "Not ready", k.bold(18.0), WARN);
        }
    }

    /// Who fought in the film.
    fn film_sides(&self, p: &mut ChildSpawnerCommands, room: f32) {
        let k = self.k;
        let sides: Vec<&KingdomSlot> = self.st.teams.iter().flat_map(|t| &t.kingdoms).collect();
        p.spawn(Node { flex_direction: FlexDirection::Column, overflow: Overflow::clip(), ..k.at(SIDE_AT, HIGH, 1090.0, room) }).with_children(|c| {
            parts::head(&k, c, "Who fought", 27.0);
            c.spawn(Node { height: k.px(14.0), ..default() });
            for s in sides {
                c.spawn(Node { height: k.px(46.0), flex_shrink: 0.0, ..k.row(14.0) }).with_children(|r| {
                    r.spawn((Node { width: k.px(46.0), height: k.px(18.0), flex_shrink: 0.0, ..default() }, BackgroundColor(colour(s)), Outline { width: Val::Px(1.0), offset: Val::Px(0.0), color: look::shade(0.5) }));
                    k.say(r, strip_legacy_markup(&s.record_name), k.bold(20.0), LINEN);
                });
            }
            c.spawn(Node { height: k.px(18.0), ..default() });
            k.prose(c, "Launch shows this battle again from its beginning. You watch it as an observer.", 20.0, DIM, 700.0);
        });
    }

    fn lower(&self, p: &mut ChildSpawnerCommands, top: f32, room: f32) {
        let (k, st) = (self.k, self.st);
        let net = st.networked;
        let open = if net { self.ui.tab("setup") } else { RULES };
        p.spawn(Node { flex_direction: FlexDirection::Column, ..k.at(SIDE_AT, top, 1106.0, room) }).with_children(|c| {
            if net {
                c.spawn(Node { height: k.px(51.0), flex_shrink: 0.0, margin: UiRect::left(k.px(-20.0)), ..k.row(0.0) }).with_children(|r| {
                    k.tab(r, "Chat", 27.0, open == CHAT, PageAction::Tab("setup", CHAT));
                    k.tab(r, "Rules", 27.0, open == RULES, PageAction::Tab("setup", RULES));
                });
            } else {
                c.spawn(Node { height: k.px(51.0), flex_shrink: 0.0, ..k.row(0.0) }).with_children(|r| {
                    parts::head(&k, r, "Rules", 27.0);
                });
            }
            c.spawn(Node { height: k.px(14.0), flex_shrink: 0.0, ..default() });
            let part = k.part("lower", open, (open, 0), How::Slide);
            c.spawn((Node { width: Val::Percent(100.0), flex_shrink: 0.0, ..k.column(0.0) }, part, FocusPolicy::Pass)).with_children(|c| {
                if open == RULES {
                    self.rules(c, room - 65.0);
                } else {
                    self.chat(c, room - 65.0);
                }
            });
        });
    }

    fn rules(&self, c: &mut ChildSpawnerCommands, room: f32) {
        let (k, st) = (self.k, self.st);
        let game = &self.front.ui;
        let rules = self.front.custom.open_rules();
        let count = rules.len() + if st.networked { 2 } else { 0 };
        let high = (count.div_ceil(2) as f32 * 46.0).min(room);
        parts::scroll(&k, c, self.ui, "rules", Node { width: k.px(1026.0), height: k.px(high), flex_shrink: 0.0, ..default() }, |s| {
            s.spawn(Node { flex_wrap: FlexWrap::Wrap, column_gap: k.px(140.0), width: k.px(1002.0), flex_shrink: 0.0, ..default() }).with_children(|g| {
                let mut row = |name: &str, value: &dyn Fn(&mut ChildSpawnerCommands)| {
                    g.spawn(Node { width: k.px(430.0), flex_shrink: 0.0, ..default() }).with_children(|r| k.rule(r, name, 46.0, |r| value(r)));
                };
                for (rule, value) in &rules {
                    let words = rule_words(game, rule, value);
                    let on = value.eq_ignore_ascii_case("true");
                    row(&rule_name(game, rule), &|r| match (may_rule(st), rule.kind.as_str()) {
                        (true, "bool") => {
                            k.switch(r, on, SetupAction::Run(format!("StagingSetRule {} {}", rule.ids, !on)));
                        }
                        (true, _) => {
                            k.choice(r, words.clone(), k.bold(20.0), 14.0, PageAction::Open(format!("rule:{}", rule.ids)));
                        }
                        _ => {
                            k.say(r, words.clone(), k.bold(20.0), LINEN);
                        }
                    });
                }
                if st.networked {
                    row("Observers", &|r| {
                        k.say(r, if st.observers_allowed { "Allowed" } else { "None" }, k.bold(20.0), LINEN);
                    });
                    row("Password", &|r| {
                        k.say(r, if st.password.is_empty() { "None" } else { "Needed" }, k.bold(20.0), LINEN);
                    });
                }
            });
        });
    }

    fn chat(&self, c: &mut ChildSpawnerCommands, room: f32) {
        let (k, st, front) = (self.k, self.st, self.front);
        let log = (room - 58.0).clamp(60.0, 196.0);
        let node = Node { width: k.px(1000.0), height: k.px(log), flex_shrink: 0.0, flex_direction: FlexDirection::Column, justify_content: JustifyContent::FlexEnd, overflow: Overflow::clip(), ..default() };
        let last: Vec<Said> = front.ui.messages.messages.iter().take((log / 35.0).ceil() as usize + 1).map(|m| said(st, &m.text)).collect();
        c.spawn(node).with_children(|l| {
            for line in last.into_iter().rev() {
                l.spawn(Node { flex_shrink: 0.0, column_gap: k.px(16.0), padding: UiRect::vertical(k.px(4.0)), ..default() }).with_children(|r| {
                    let (who, c) = line.who.clone().unwrap_or((String::new(), DIM));
                    let left = r.spawn(Node { min_width: k.px(92.0), max_width: k.px(260.0), flex_shrink: 0.0, justify_content: JustifyContent::FlexEnd, overflow: Overflow::clip(), ..default() }).id();
                    let ink = if line.who.is_some() { Color::srgb_u8(0xE4, 0xDA, 0xC7) } else { DIM };
                    r.spawn((Text::new(line.words), k.text(20.0), TextColor(ink), bevy::text::LineHeight::RelativeToFont(1.35), Node { max_width: k.px(880.0), flex_shrink: 1.0, ..default() }));
                    r.commands().entity(left).with_children(|n| {
                        n.spawn((Text::new(who), k.bold(20.0), TextColor(c), TextLayout::new(Justify::Left, bevy::text::LineBreak::NoWrap), bevy::text::LineHeight::RelativeToFont(1.35)));
                    });
                });
            }
        });
        let team = crate::net::staging_chat_to_team(&front.ui);
        c.spawn(Node { width: k.px(1000.0), height: k.px(46.0), margin: UiRect::top(k.px(12.0)), flex_shrink: 0.0, ..k.row(10.0) }).with_children(|r| {
            r.spawn(Node { flex_shrink: 0.0, ..k.row(0.0) }).with_children(|t| {
                for (words, on, command) in [("All", !team, "ChatToggleAll"), ("Team", team, "ChatToggleTeam")] {
                    t.spawn((look::lamp(k.art, on), Node { padding: UiRect::axes(k.px(14.0), k.px(13.0)), flex_shrink: 0.0, ..default() }, MenuAction::FrontCommand(command.into()))).with_children(|b| {
                        k.warm(b, words, k.bold(20.0), if on { LINEN } else { PROSE }, LINEN);
                    });
                }
            });
            let words = front.ui.editbox_text(STAGING_EDIT).unwrap_or_default();
            // The end of a long line is where one writes.
            let long = words.chars().count().saturating_sub(74);
            let seen: String = words.chars().skip(long).collect();
            r.spawn(Node { flex_grow: 1.0, flex_shrink: 1.0, min_width: Val::Px(0.0), ..default() }).with_children(|f| {
                let to = if team { "Write to your team" } else { "Write to the other commanders" };
                k.field(f, &seen, to, super::super::lobby::editbox_is_focused(front, STAGING_EDIT), Val::Percent(100.0), MenuAction::FocusEditbox(STAGING_EDIT.into()));
            });
            k.words(r, "Send", 22.0, true, MenuAction::FrontCommand("ChatMessage".into()));
        });
    }

    fn right(&self, p: &mut ChildSpawnerCommands) {
        let (k, st) = (self.k, self.st);
        p.spawn(Node { position_type: PositionType::Absolute, left: k.px(1300.0), top: k.px(98.0), width: k.px(524.0), align_items: AlignItems::Center, ..k.column(0.0) }).with_children(|c| {
            let picture = self.map.as_ref().and_then(|s| s.picture.clone());
            // A map that is chosen by its file is read first.
            let read = self.map.is_some() || matches!(st.launch_type, LaunchType::RandomMap | LaunchType::LoadFilm);
            let part = k.part("map", (&st.map_name, picture.as_ref().map(|p| p.id()), std::mem::discriminant(&st.launch_type)), (0, 0), How::Over).ready(read);
            c.spawn((Node { width: k.px(440.0), height: k.px(440.0), flex_shrink: 0.0, ..default() }, part)).with_children(|m| {
                let marks = self.map.as_ref().map(|s| starts(self.front, &self.seats, s)).unwrap_or_default();
                map_diamond(&k, m, Node::default(), picture, 440.0, &marks);
                let icon = match st.launch_type {
                    LaunchType::RandomMap => "f_dice",
                    LaunchType::LoadFilm => "f_film",
                    _ => return,
                };
                m.spawn((Node { align_items: AlignItems::Center, justify_content: JustifyContent::Center, ..k.at(0.0, 0.0, 440.0, 440.0) }, FocusPolicy::Pass)).with_children(|m| k.icon(m, icon, 120.0, WEB));
            });
            let name = map_title(&st.map_name);
            let px = (524.0 / (name.chars().count().max(1) as f32 * 0.56)).clamp(28.0, 52.0);
            let about = self.about();
            let part = k.part("map name", (&st.map_name, &about), (0, 0), How::Slide);
            c.spawn((Node { align_items: AlignItems::Center, flex_shrink: 0.0, ..k.column(0.0) }, part, FocusPolicy::Pass)).with_children(|c| {
                let title = k.say(c, name, k.disp(px), LINEN);
                let up = Val::Px(-k.s.f(5.0));
                c.commands().entity(title).entry::<Node>().and_modify(move |mut n| n.margin.top = up);
                c.spawn(Node { height: k.px(3.0), ..default() });
                k.say(c, about, k.text(19.0), DIM);
            });

            c.spawn(Node { margin: UiRect::top(k.px(16.0)), ..k.row(6.0) }).with_children(|r| {
                if st.scoring_available {
                    k.tab(r, "Scores", 25.0, false, MenuAction::FrontCommand("StagingOpenScoring".into()));
                } else {
                    r.spawn(Node { padding: UiRect::axes(k.px(20.0), k.px(10.0)), ..default() }).with_children(|b| {
                        k.say(b, "Scores", k.disp(25.0), OFF);
                    });
                }
                if !is_film(st) {
                    let open = !st.networked || self.ui.tab("setup") == RULES;
                    k.tab(r, "Rules", 25.0, open, PageAction::Tab("setup", if st.networked && open { CHAT } else { RULES }));
                }
                k.tab(r, "Options", 25.0, false, MenuAction::OpenSettings(if st.networked { SettingsTab::Network } else { SettingsTab::Gameplay }));
            });
            c.spawn(Node { width: k.px(300.0), margin: UiRect::top(k.px(12.0)), ..k.column(0.0) }).with_children(|l| {
                let host = may_rule(st);
                for (icon, words, enabled, command) in [
                    ("f_dice", "Random map", host, "RANDOM_MAP"),
                    ("f_map", "Scenario map", host, "LOAD_MAP"),
                    ("f_save", "Saved game", saved_games(self.front), "LOAD_SAVED_GAME"),
                    ("f_film", "Film", host && !st.networked, "LOAD_FILM"),
                ] {
                    if enabled {
                        k.line(l, 46.0, false, MenuAction::FrontCommand(format!("SelectLaunchType {command}")), |r| {
                            k.icon(r, icon, 24.0, WEB);
                            k.warm(r, words, k.text(20.5), LINEN, Color::WHITE);
                        });
                    } else {
                        l.spawn(Node { height: k.px(46.0), padding: UiRect::horizontal(k.px(18.0)), ..k.row(16.0) }).with_children(|r| {
                            k.icon(r, icon, 24.0, OFF);
                            k.say(r, words, k.text(20.5), OFF);
                        });
                    }
                }
            });
        });
    }

    /// The map's size and for how many it is.
    fn about(&self) -> String {
        let st = self.st;
        let size = format!("{} by {}", st.map_size.0, st.map_size.1);
        match st.launch_type {
            LaunchType::RandomMap => match self.front.custom.good_for_sides() {
                Some((low, high)) if low == high => format!("Random map, {size}, good for {high} sides"),
                Some((low, high)) => format!("Random map, {size}, good for {low} to {high} sides"),
                None => format!("Random map, {size}"),
            },
            LaunchType::LoadFilm => size,
            _ => format!("{size}, {} players", self.seats.iter().filter(|s| !s.slot.closed || !empty(s.slot)).count()),
        }
    }

    fn foot(&self, p: &mut ChildSpawnerCommands) {
        let (k, st) = (self.k, self.st);
        k.foot(p, super::super::kit::FOOT, |f| {
            let (words, color) = note(self.front, st, &self.seats);
            k.say(f, words, k.text(20.0), color);
            k.spring(f);
            k.words(f, "Exit", 25.0, true, MenuAction::FrontCommand("StagingConfirmExit".into()));
            let command = |c: &str| MenuAction::FrontCommand(c.into());
            let wide = if st.networked { 260.0 } else { 280.0 };
            if st.countdown && st.local_is_host {
                k.strap(f, "Stop", wide, true, command("StagingAbortLaunch"));
            } else if st.local_is_host {
                k.strap(f, "Launch", wide, !st.locked && awaited(st).is_empty(), command("StagingLaunch"));
            } else if st.local_ready {
                k.words(f, "Cancel ready", 25.0, !settled(st), command("StagingReady 0"));
                k.strap(f, "Ready", wide, false, ());
            } else {
                k.strap(f, "Ready", wide, !settled(st) && st.local_has_kingdom, command("StagingReady 1"));
            }
        });
    }

    // ---------- the lists ----------

    fn observer_rows(&self) -> Vec<(String, bool, SetupAction)> {
        let st = self.st;
        let mut rows = Vec::new();
        if st.local_has_kingdom && st.observers_allowed && !settled(st) {
            rows.push(("Watch, and leave my seat".to_string(), false, SetupAction::Run("StagingMoveToObserver".into())));
        }
        for (at, o) in st.observers.iter().enumerate() {
            if let Occupant::Human { name, local: false, .. } = o
                && may_rule(st)
            {
                rows.push((format!("Send {name} away"), false, SetupAction::Observer { at, command: "StagingKick" }));
            }
        }
        rows
    }

    fn player_rows(&self, seat: Seat) -> Vec<(String, bool, SetupAction)> {
        let st = self.st;
        let Seat { at, slot } = seat;
        let mut rows = Vec::new();
        match &slot.occupant {
            Occupant::Human { local: true, .. } => {
                if !settled(st) && !(st.networked && self.front.lan.is_internet()) {
                    rows.push(("Change your name".to_string(), false, SetupAction::Run("StagingChangeName".into())));
                }
                if st.networked && st.observers_allowed && !settled(st) {
                    rows.push(("Only watch".to_string(), false, SetupAction::Run("StagingMoveToObserver".into())));
                }
            }
            Occupant::Human { name, .. } => {
                if may_rule(st) {
                    rows.push((format!("Send {name} away"), false, SetupAction::Seat { seat: at, command: "StagingKick" }));
                }
            }
            other if may_seat(st, slot) => {
                let sai = match other {
                    Occupant::Ai { sai, .. } => Some(sai.as_deref()),
                    _ => None,
                };
                if matches!(other, Occupant::Ai { local: true, .. }) && st.local_has_kingdom {
                    rows.push(("Change places with me".to_string(), false, SetupAction::Seat { seat: at, command: "StagingSwapWithAI" }));
                }
                let row = |words: String, on: bool, value: &str| (words, on, SetupAction::Player { seat: at, value: value.to_string() });
                rows.push(row("Open seat".into(), sai.is_none(), "_open"));
                rows.push(row("Computer, any general".into(), sai == Some(None), "_random"));
                for (id, name, selectable) in &st.sais {
                    if *selectable {
                        rows.push(row(format!("Computer, as {}", computer_name(name)), sai.flatten().is_some_and(|s| s.eq_ignore_ascii_case(id)), id));
                    }
                }
            }
            _ => {}
        }
        rows
    }

    /// The list that is open, over everything else.
    fn open_list(&self, p: &mut ChildSpawnerCommands) {
        let (st, front) = (self.st, self.front);
        let Some((id, _)) = &self.ui.open else { return };
        let (kind, rest) = id.split_once(':').unwrap_or((id.as_str(), ""));
        let seat = rest.parse::<usize>().ok().and_then(|i| self.seats.get(i).copied());
        let mut wide = 300.0;
        let rows: Vec<(String, bool, SetupAction)> = match (kind, seat) {
            ("format", _) if may_rule(st) => {
                wide = 360.0;
                let mut formats: Vec<_> = st.team_formats.iter().collect();
                formats.sort_by_key(|(_, label)| format_size(label));
                let mut rows: Vec<_> = formats.into_iter().map(|(id, label)| (format_words(label), Some(id) == st.team_format.as_ref(), SetupAction::Run(format!("TeamFormatDropdown {id}")))).collect();
                rows.push(("Other sides…".into(), false, SetupAction::Run("TeamFormatDropdown team_format_custom".into())));
                rows
            }
            ("observers", _) => {
                wide = 340.0;
                self.observer_rows()
            }
            ("player", Some(s)) => {
                wide = 360.0;
                self.player_rows(s)
            }
            ("nation", Some(s)) if may_choose(st, s.slot) => {
                let row = |words: String, on: bool, value: &str| (words, on, SetupAction::Choose { seat: s.at, what: "Nation", value: value.to_string() });
                let any = std::iter::once(row("Any nation".into(), s.slot.nation.is_none(), "_random"));
                any.chain(st.nations.iter().filter(|n| n.playable).map(|n| row(strip_legacy_markup(&n.text), s.slot.nation.as_ref() == Some(&n.id), &n.id))).collect()
            }
            ("general", Some(s)) if may_choose(st, s.slot) => {
                let nation = s.slot.fixed_nation.as_ref().or(s.slot.nation.as_ref()).and_then(|id| st.nations.iter().find(|n| &n.id == id));
                let row = |words: String, on: bool, value: &str| (words, on, SetupAction::Choose { seat: s.at, what: "Faction", value: value.to_string() });
                let any = std::iter::once(row("Any general".into(), s.slot.faction.is_none(), "_random"));
                any.chain(nation.iter().flat_map(|n| &n.factions).filter(|f| f.selectable).map(|f| row(strip_legacy_markup(&f.text), s.slot.faction.as_ref() == Some(&f.id), &f.id))).collect()
            }
            ("level", Some(s)) if may_choose(st, s.slot) => {
                wide = 220.0;
                let now = level(front, st, s.slot).0;
                st.handicaps.iter().enumerate().map(|(i, (id, _))| (capital(&front.computer_level(i as u8)), i == now, SetupAction::Choose { seat: s.at, what: "Handicap", value: id.clone() })).collect()
            }
            ("rule", _) if may_rule(st) => {
                let rules = front.custom.open_rules();
                let Some((rule, now)) = rules.iter().find(|(r, _)| r.ids == rest) else { return };
                let (values, more) = rule_values(rule, now);
                let same = |v: &str| v.eq_ignore_ascii_case(now) || matches!((v.parse::<f32>(), now.trim().parse::<f32>()), (Ok(a), Ok(b)) if a == b);
                let mut rows: Vec<_> = values.iter().map(|v| (rule_words(&front.ui, rule, v), same(v), SetupAction::Run(format!("StagingSetRule {} {v}", rule.ids)))).collect();
                if more {
                    rows.push(("Another number…".into(), false, SetupAction::Run(format!("StagingAskRule {}", rule.ids))));
                }
                rows
            }
            _ => return,
        };
        if !rows.is_empty() {
            parts::drop_list(&self.k, p, self.ui, id, wide, rows);
        }
    }
}

/// The page's side margin on its 1920 wide stage.
const SIDE_AT: f32 = super::super::kit::SIDE;

#[cfg(test)]
mod tests {
    use super::*;
    use aa_ui::staging::TeamInfo;

    fn state(teams: &[(bool, usize)]) -> StagingState {
        let teams = teams.iter().enumerate().map(|(i, (named, n))| TeamInfo { name: named.then(|| format!("Team {}", i + 1)), kingdoms: vec![KingdomSlot::default(); *n] });
        StagingState { teams: teams.collect(), local_is_host: true, ..Default::default() }
    }

    #[test]
    fn formats_and_map_names_are_words() {
        for (label, words) in [("2v2", "2 against 2"), ("2v2v2", "2 against 2 against 2"), ("4 Free For All", "Free for all, 4 sides"), ("2 Free For All", "1 against 1")] {
            assert_eq!(format_words(label), words);
        }
        let mut labels = ["2v2", "16 Free For All", "8v8", "4 Free For All", "2 Free For All", "2v2v2"];
        labels.sort_by_key(|l| format_size(l));
        assert_eq!(labels, ["2 Free For All", "2v2", "4 Free For All", "2v2v2", "8v8", "16 Free For All"]);
        assert_eq!(computer_name("Rommel AI"), "Rommel");
        assert_eq!(map_title("(2v2)Berlin"), "Berlin");
        assert_eq!(map_title("(4) Vulcan"), "Vulcan");
        assert_eq!(map_title("Omaha (night)"), "Omaha (night)");
    }

    #[test]
    fn sides_keep_their_numbers_and_always_fit() {
        for teams in [vec![(true, 2), (true, 2)], vec![(false, 2)], vec![(true, 3), (true, 3)], vec![(true, 4), (true, 4)], vec![(false, 8)], vec![(false, 16)], vec![(true, 1), (true, 1), (true, 1), (false, 3)]] {
            let st = state(&teams);
            let lines = lines(&st);
            let mut seen: Vec<usize> = lines.iter().filter_map(|l| if let Line::Seats(p) = l { Some(p.iter().flatten().map(|s| s.at)) } else { None }).flatten().collect();
            seen.sort_unstable();
            assert_eq!(seen, (0..teams.iter().map(|t| t.1).sum()).collect::<Vec<_>>());
            let (size, scrolls) = fit(&lines, 620.0);
            assert!(scrolls || tall(&lines, size) <= 620.0);
            assert_eq!(scrolls, teams == [(false, 16)], "{teams:?}");
        }
    }

    #[test]
    fn a_line_of_talk_knows_its_speaker() {
        let mut st = state(&[(true, 1)]);
        st.teams[0].kingdoms[0].occupant = Occupant::Human { name: "Tom: 1".into(), local: false, on_host: false, ready: false, ping_ms: 0, download: None, swap_from: false, swap_to: false };
        assert_eq!(said(&st, "Tom: 1: hello: you").words, "hello: you");
        assert_eq!(said(&st, "[Allies] Tom: 1: go").words, "(to the team) go");
        assert!(said(&st, "Tom left: goodbye").who.is_none());
        assert_eq!(awaited(&st), [("Tom: 1", false)]);
    }
}
