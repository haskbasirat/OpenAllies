//! The battles to join on the own network or the Internet, and the boxes to
//! host one or to join by address. The list, the fields and what they do are the
//! front end's (`net`); this page shows them.
use super::super::kit::{BRIGHT, FOOT, ROW, TOP};
use super::super::lobby::{LobbyAction, editbox_is_focused};
use super::parts::{PageAction, drop_list, scroll};
use super::*;
use crate::net::LobbyBrowserRow;
use crate::ui::gamedata;
use crate::ui::modern::look;
use crate::ui::modern::settings::SettingsTab;
use bevy::ui::FocusPolicy;
use bevy::ui::widget::NodeImageMode;
use std::collections::BTreeMap;
use std::sync::Mutex;

/// Whether this page is drawn here; the old one shows until it is.
pub const READY: bool = true;

const CREATE: &str = "CreateGameDialog";
const JOIN: &str = "JoinDirectDialog";
const MAX_PLAYERS: &str = "Root/CreateGameDialog/MaxPlayersDropDown";
/// The page's words for "still looking", kept with its open tabs.
const LOOKING: &str = "lobby-looking";
/// The rows' height, and the line over them.
pub(super) const TALL: f32 = 56.0;
pub(super) const HEAD: f32 = 40.0;
/// How far a list reaches down.
pub(super) const LIST: f32 = 1080.0 - FOOT - TOP - 32.0 - HEAD - 12.0;

// ---- What a battle is fought on -------------------------------------------

/// A battle's ground, as a host's list or a film names it.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Ground {
    pub title: String,
    /// "2 against 2", from the front of the file's name.
    pub sides: String,
    pub view: View,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(super) enum View {
    /// A mission's painted picture, such as `Allies/Allies10`.
    Painting(String),
    /// The map from above.
    Above(String),
    /// Made anew for every battle.
    #[default]
    Chance,
}

/// `(2v2)Berlin` is "2 against 2" and `Berlin`.
fn sides_of(name: &str) -> (String, &str) {
    let split = || {
        let (inner, rest) = name.trim().strip_prefix('(')?.split_once(')')?;
        let teams: Vec<&str> = inner.split(['v', 'V']).map(str::trim).collect();
        let counts = teams.len() > 1 && teams.iter().all(|t| !t.is_empty() && t.bytes().all(|b| b.is_ascii_digit()));
        counts.then(|| (teams.join(" against "), rest.trim_start_matches([' ', '_'])))
    };
    split().unwrap_or((String::new(), name.trim()))
}

/// `allies10_berlin` is the picture `Allies/Allies10` and `berlin`.
fn mission(stem: &str) -> Option<(String, String)> {
    let low = stem.to_ascii_lowercase();
    ["Allies", "Axis", "Tutorial"].iter().find_map(|side| {
        let rest = low.strip_prefix(&side.to_ascii_lowercase())?;
        let number = rest.get(..2).filter(|n| n.bytes().all(|b| b.is_ascii_digit()))?;
        Some((format!("{side}/{side}{number}"), rest[2..].trim_start_matches('_').to_string()))
    })
}

/// A file's name as words.
fn spoken(name: &str) -> String {
    let words = name.replace('_', " ").split_whitespace().collect::<Vec<_>>().join(" ");
    let mut c = words.chars();
    c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
}

/// "Battle of El Alamein" as "El Alamein": a list has room for the place.
fn short(name: &str) -> String {
    let place = name.strip_prefix("Battle of ").filter(|p| p.starts_with(char::is_uppercase));
    place.unwrap_or(name).to_string()
}

/// The file's name without folder and ending.
fn stem_of(path: &str) -> &str {
    let name = path.rsplit(['/', '\\']).next().unwrap_or(path);
    match name.rsplit_once('.') {
        Some((stem, end)) if ["rmp", "rfm", "sav", "map"].iter().any(|e| end.eq_ignore_ascii_case(e)) => stem,
        _ => name,
    }
}

/// What `raw` stands for: a map's file, with or without its folder and ending,
/// or the id of a random map. `raw` comes from other players' computers.
pub(super) fn ground(cx: &Cx, raw: &str) -> Ground {
    static KNOWN: Mutex<BTreeMap<String, Ground>> = Mutex::new(BTreeMap::new());
    if let Some(g) = KNOWN.lock().ok().and_then(|k| k.get(raw).cloned()) {
        return g;
    }
    let g = read_ground(cx, raw);
    if let Ok(mut known) = KNOWN.lock() {
        // The list holds what other computers send: it must not grow for ever.
        if known.len() > 400 {
            known.clear();
        }
        known.insert(raw.to_string(), g.clone());
    }
    g
}

fn read_ground(cx: &Cx, raw: &str) -> Ground {
    let stem = stem_of(raw);
    if stem.trim().is_empty() {
        return Ground::default();
    }
    if stem.to_ascii_lowercase().starts_with("rmc_") {
        let name = cx.words(&format!("#{}_name", stem.to_ascii_lowercase()));
        let title = if name.is_empty() || name.starts_with('#') { spoken(&stem[4..]) } else { name };
        return Ground { title, sides: String::new(), view: View::Chance };
    }
    let data = &cx.front.ui.store.root;
    let own_name = |file: &str| {
        let words = gamedata::map_strings(data, file).get("map_name").cloned().unwrap_or_default();
        Some(cx.words(&words)).filter(|n| !n.is_empty() && !n.starts_with('#'))
    };
    if raw.to_ascii_lowercase().contains("campaign") && let Some((picture, tail)) = mission(stem) {
        let title = own_name(&format!("Maps/Campaign/{stem}.RMP")).map(|n| short(&n)).unwrap_or_else(|| spoken(&tail));
        return Ground { title, sides: String::new(), view: View::Painting(picture) };
    }
    let (sides, name) = sides_of(stem);
    let place = name.replace(' ', "_").to_ascii_lowercase();
    // The missions fought at the same place have a painted picture.
    let mut missions = gamedata::files_with(data, "Maps/Campaign", ".rmp", false);
    missions.sort_by_key(|m| m.to_ascii_lowercase());
    if let Some((picture, _)) = missions.iter().filter_map(|m| mission(stem_of(m))).find(|(_, tail)| *tail == place) {
        let title = if place == "saint_lo" { "Saint-L\u{f4}".to_string() } else { spoken(name) };
        return Ground { title, sides, view: View::Painting(picture) };
    }
    let file = format!("Maps/{stem}.RMP");
    Ground { title: own_name(&file).unwrap_or_else(|| spoken(name)), sides, view: View::Above(file) }
}

impl Ground {
    /// "Berlin, 2 against 2".
    pub(super) fn line(&self, sides: &str) -> String {
        [self.title.as_str(), sides].iter().filter(|w| !w.is_empty()).copied().collect::<Vec<_>>().join(", ")
    }
}

/// A ground's pictures, as far as they have been read.
#[derive(Default)]
pub(super) struct Pictures {
    halves: [Option<Handle<Image>>; 2],
    above: Option<Handle<Image>>,
}

impl Pictures {
    pub(super) fn read(&self) -> (bool, bool, bool) {
        (self.halves[0].is_some(), self.halves[1].is_some(), self.above.is_some())
    }
}

pub(super) fn pictures(cx: &mut Cx, g: &Ground) -> Pictures {
    match &g.view {
        View::Painting(p) => Pictures { halves: ["Left", "Right"].map(|half| cx.original(&format!("/Campaign/{p}{half}.png"))), above: None },
        View::Above(file) => {
            let front = cx.front;
            Pictures { above: cx.atlas.sheet(front, file).and_then(|s| s.picture), ..default() }
        }
        View::Chance => Pictures::default(),
    }
}

/// The ground in a frame: its painted picture, the map from above, or a die.
pub(super) fn show(k: &Kit, p: &mut ChildSpawnerCommands, g: &Ground, pictures: &Pictures, w: f32, h: f32) {
    let frame = k.frame(p, None, w, h, None);
    p.commands().entity(frame).entry::<Node>().and_modify(|mut n| {
        n.align_items = AlignItems::Center;
        n.justify_content = JustifyContent::Center;
    });
    p.commands().entity(frame).with_children(|f| match (&g.view, &pictures.above) {
        (View::Painting(_), _) => {
            // The two halves together are 4 to 3.
            let tall = w * 0.75;
            for (i, half) in pictures.halves.iter().enumerate() {
                let Some(image) = half.clone() else { continue };
                f.spawn((
                    ImageNode { image, image_mode: NodeImageMode::Stretch, ..default() },
                    k.at(i as f32 * w * 0.5, (h - tall) * 0.5, w * 0.5, tall),
                    FocusPolicy::Pass,
                ));
            }
        }
        (View::Above(_), Some(map)) => map_diamond(k, f, Node::default(), Some(map.clone()), h - 28.0, &[]),
        (View::Above(_), None) => k.icon(f, "f_map", 58.0, look::OFF),
        (View::Chance, _) => {
            map_diamond(k, f, Node::default(), None, h - 28.0, &[]);
            f.spawn((Node { position_type: PositionType::Absolute, width: Val::Percent(100.0), height: Val::Percent(100.0), align_items: AlignItems::Center, justify_content: JustifyContent::Center, ..default() }, FocusPolicy::Pass))
                .with_children(|d| k.icon(d, "f_dice", 66.0, look::WEB));
        }
    });
}

// ---- Lists ------------------------------------------------------------------

/// A row of a list with its words in columns.
pub(super) fn row(k: &Kit, l: &mut ChildSpawnerCommands, on: bool, action: impl Bundle, fill: impl FnOnce(&mut ChildSpawnerCommands)) {
    let e = k.line(l, TALL, on, action, fill);
    l.commands().entity(e).entry::<Node>().and_modify(|mut n| n.column_gap = Val::Px(0.0));
}

pub(super) fn cell(k: &Kit, r: &mut ChildSpawnerCommands, wide: f32, words: &str, on: bool) {
    r.spawn((Node { width: k.px(wide - 14.0), margin: UiRect::right(k.px(14.0)), flex_shrink: 0.0, overflow: Overflow::clip(), ..default() }, FocusPolicy::Pass)).with_children(|c| {
        let (font, rest) = if on { (k.bold(22.0), BRIGHT) } else { (k.text(22.0), ROW) };
        k.warm(c, words, font, rest, BRIGHT);
    });
}

/// What stands at the head of a column.
pub(super) enum Head {
    Words(&'static str),
    Icon(&'static str),
}

/// The head of a column, which sorts the list by it. `sorted` is the way the
/// list runs now, if it runs by this column: smallest first or last.
pub(super) fn column(k: &Kit, r: &mut ChildSpawnerCommands, wide: f32, head: Head, sorted: Option<bool>, action: impl Bundle) {
    r.spawn(Node { width: k.px(wide), height: k.px(HEAD), flex_shrink: 0.0, ..default() }).with_children(|c| {
        c.spawn((super::super::theme::interactive_btn(), Node { width: k.px(wide - 12.0), height: k.px(HEAD), flex_shrink: 0.0, ..k.row(8.0) }, action)).with_children(|b| {
            match head {
                Head::Words(words) => {
                    let (font, rest) = if sorted.is_some() { (k.bold(18.0), look::LINEN) } else { (k.text(18.0), look::DIM) };
                    k.warm(b, words, font, rest, BRIGHT);
                }
                Head::Icon(icon) => k.icon(b, icon, 18.0, if sorted.is_some() { look::LINEN } else { look::OFF }),
            }
            if let Some(up) = sorted {
                b.spawn(look::icon(k.art, k.s, "f_down", 11.0, look::DIM)).insert(UiTransform::from_rotation(Rot2::degrees(if up { 180.0 } else { 0.0 })));
            }
        });
    });
}

/// The name over the details, on as many lines as it needs.
pub(super) fn title(k: &Kit, p: &mut ChildSpawnerCommands, words: &str, wide: f32, above: f32, below: f32) {
    let font = k.disp(40.0);
    let node = look::level();
    p.spawn((
        Text::new(words),
        font,
        TextColor(BRIGHT),
        bevy::text::LineHeight::RelativeToFont(1.12),
        Node { max_width: k.px(wide), margin: UiRect::new(Val::Px(0.0), Val::Px(0.0), k.px(above), k.px(below)), ..node },
        FocusPolicy::Pass,
    ));
}

/// Where a list has nothing to show: what that means, and what to do.
pub(super) fn nothing(k: &Kit, p: &mut ChildSpawnerCommands, words: &str, more: &[String]) {
    p.spawn(Node { position_type: PositionType::Absolute, left: k.px(96.0), top: k.px(138.0), width: k.px(1060.0), ..k.column(10.0) }).with_children(|c| {
        k.say(c, words, k.disp(27.0), look::LINEN);
        for line in more {
            k.prose(c, line.clone(), 21.0, look::DIM, 1060.0);
        }
    });
}

pub(super) fn count(n: usize, one: &str, many: &str, none: &str) -> String {
    match n {
        0 => none.to_string(),
        1 => format!("1 {one}"),
        _ => format!("{n} {many}"),
    }
}

/// "3/4" as "3 of 4".
fn players(p: &str) -> String {
    p.split_once('/').map_or_else(|| p.to_string(), |(a, b)| format!("{} of {}", a.trim(), b.trim()))
}

/// The battles found. While a battle is being joined nobody listens for the
/// others, and the list only has the original's own lines, with their marks for
/// the columns: these are taken apart again.
fn battles(front: &Front) -> Vec<LobbyBrowserRow> {
    front.lan.lobby_rows(&front.ui).into_iter().map(apart).collect()
}

fn apart(r: LobbyBrowserRow) -> LobbyBrowserRow {
    let parts: Vec<String> = r.name.split("<SetX=").map(|p| p.split_once('>').map_or(p, |(_, words)| words).to_string()).collect();
    match &parts[..] {
        [lock, name, players, ping, map] if r.players.is_empty() => {
            LobbyBrowserRow { locked: lock == "*", name: name.clone(), players: players.clone(), ping: ping.clone(), map: map.clone(), ..r }
        }
        _ => r,
    }
}

// ---- The page ---------------------------------------------------------------

pub fn sig(cx: &mut Cx, h: &mut impl Hasher) {
    let front = cx.front;
    ("lobby", front.lan.is_internet(), front.lan.lobby_sort(), front.lan_nickname()).hash(h);
    for r in battles(front) {
        (r.index, r.locked, &r.name, &r.players, &r.ping, &r.map, r.selected).hash(h);
        if r.selected {
            let g = ground(cx, &r.map);
            pictures(cx, &g).read().hash(h);
        }
    }
}

pub fn spawn(commands: &mut Commands, cx: &mut Cx) -> Entity {
    let k = cx.kit;
    let front = cx.front;
    let internet = front.lan.is_internet();
    let (by, up) = front.lan.lobby_sort();
    let rows: Vec<_> = battles(front).into_iter().map(|r| (ground(cx, &r.map), r)).collect();
    let chosen = rows.iter().find(|(_, r)| r.selected).map(|(g, r)| (g.clone(), r));
    let seen = chosen.as_ref().map(|(g, _)| pictures(cx, g)).unwrap_or_default();
    let looking = cx.ui.tab(LOOKING) == 1;
    let ui = cx.ui;
    let go = |c: &str| MenuAction::FrontCommand(c.into());
    let root = k.root(commands, 45, ModernMenuRoot);
    commands.entity(root).with_children(|p| {
        k.scene(p, "lan", false);
        k.stage(p, |p| {
            if rows.is_empty() {
                if looking {
                    nothing(&k, p, if internet { "Looking for battles on the Internet." } else { "Looking for battles on your network." }, &[]);
                } else if internet {
                    nothing(&k, p, "Nobody is hosting a battle on the Internet right now.", &["Create hosts one that other players can join. Refresh looks again.".into()]);
                } else {
                    nothing(
                        &k,
                        p,
                        "Nobody is hosting a battle on your network right now.",
                        &["Create hosts one that others on your network can join. Refresh looks again.".into(), "If a battle does not show here, Join direct joins it by the address of the computer that hosts it.".into()],
                    );
                }
            } else {
                p.spawn(Node { padding: UiRect::horizontal(k.px(18.0)), align_items: AlignItems::Center, ..k.at(78.0, TOP + 32.0, 1160.0, HEAD) }).with_children(|r| {
                    let mut head = |wide: f32, words: Head, i: usize| column(&k, r, wide, words, (by == i).then_some(up), go(&format!("LobbySort {i}")));
                    head(44.0, Head::Icon("f_lock"), 0);
                    head(610.0, Head::Words("Game name"), 1);
                    head(210.0, Head::Words("Map"), 4);
                    head(120.0, Head::Words("Players"), 2);
                    // Nobody measures the way to a host on the Internet.
                    if !internet {
                        head(110.0, Head::Words("Ping"), 3);
                    }
                });
                scroll(&k, p, ui, "battles", k.at(78.0, TOP + 32.0 + HEAD, 1160.0, LIST), |l| {
                    for (g, r) in &rows {
                        let on = r.selected;
                        row(&k, l, on, LobbyAction::SelectRow(r.index), |c| {
                            c.spawn((Node { width: k.px(44.0), flex_shrink: 0.0, ..default() }, FocusPolicy::Pass)).with_children(|c| {
                                if r.locked {
                                    k.icon(c, "f_lock", 20.0, look::WEB);
                                }
                            });
                            cell(&k, c, 610.0, &r.name, on);
                            cell(&k, c, 210.0, &g.title, on);
                            cell(&k, c, 120.0, &players(&r.players), on);
                            if !internet {
                                cell(&k, c, 110.0, &if r.ping.is_empty() { String::new() } else { format!("{} ms", r.ping) }, on);
                            }
                        });
                    }
                });
                let row = rows.iter().position(|(_, r)| r.selected);
                let part = k.part("battle", chosen.as_ref().map(|(_, r)| (&r.name, &r.map)), (0, row.map_or(0, |r| r + 1)), How::Slide);
                p.spawn((Node { align_items: AlignItems::FlexStart, ..k.at(1300.0, 128.0, 524.0, 820.0) }, part)).with_children(|d| {
                    d.spawn(k.column(0.0)).with_children(|d| {
                        let Some((g, r)) = &chosen else {
                            k.prose(d, "Choose a battle from the list.", 21.0, look::DIM, 524.0);
                            return;
                        };
                        show(&k, d, g, &seen, 524.0, 290.0);
                        title(&k, d, &r.name, 524.0, 32.0, 12.0);
                        let mut fact = |name: &str, words: String| {
                            if words.is_empty() {
                                return;
                            }
                            d.spawn(Node { min_height: k.px(37.0), ..k.row(0.0) }).with_children(|f| {
                                f.spawn(Node { width: k.px(120.0), flex_shrink: 0.0, ..default() }).with_children(|n| {
                                    k.say(n, name, k.text(20.0), look::DIM);
                                });
                                k.prose(f, words, 20.0, look::LINEN, 400.0);
                            });
                        };
                        fact("Map", g.line(&g.sides));
                        fact("Players", players(&r.players));
                        fact("Password", if r.locked { "Needed".into() } else { String::new() });
                    });
                });
            }
        });
        let found = if rows.is_empty() && looking { "Looking for battles".to_string() } else { count(rows.len(), "battle found", "battles found", "No battles found") };
        k.top_bar(p, if internet { "Internet" } else { "LAN" }, |b| {
            k.say(b, found, k.text(20.0), look::DIM);
        });
        k.foot(p, FOOT, |f| {
            let first = k.words(f, "Refresh", 26.0, true, (go("LobbyRefreshServerList"), Looks));
            let out = k.px(-18.0);
            f.commands().entity(first).entry::<Node>().and_modify(move |mut n| n.margin.left = out);
            if !internet {
                k.words(f, "Join direct", 26.0, true, go("LobbyJoinDirect"));
            }
            k.words(f, "Options", 26.0, true, MenuAction::OpenSettings(SettingsTab::Network));
            f.spawn((super::super::theme::interactive_btn(), Node { margin: UiRect::left(k.px(20.0)), padding: UiRect::vertical(k.px(12.0)), max_width: k.px(520.0), overflow: Overflow::clip_x(), ..default() }, Rename))
                .with_children(|n| {
                    k.warm(n, format!("You play as {}", front.lan_nickname()), k.text(20.0), look::DIM, BRIGHT);
                });
            k.spring(f);
            k.words(f, "Exit", 26.0, true, go("LobbyConfirmExit"));
            k.words(f, "Create", 26.0, true, go("LobbyHost"));
            k.strap(f, "Join", 240.0, chosen.is_some(), go("LobbyJoin"));
        });
    });
    root
}

// ---- The boxes over the page ------------------------------------------------

/// The box to host a battle or to join by address, drawn by itself so that the
/// page stays as it is while a player types.
#[derive(Resource, Default)]
struct Boxes {
    root: Option<Entity>,
    sig: Option<u64>,
}

/// So many players at most: the entry of the list.
#[derive(Component, Clone, Copy)]
struct MaxPlayers(usize);

fn field_path(which: &str, field: &str) -> String {
    format!("Root/{which}/{field}")
}

fn observers(front: &Front) -> bool {
    front.ui.widget("Root/CreateGameDialog/AllowObserversToggle").is_some_and(|w| w.flags & aa_ui::state::widget_flag::SELECTED != 0)
}

fn box_sig(front: &Front, ui: &PageUi, window: Vec2, which: &str) -> u64 {
    let mut h = DefaultHasher::new();
    ((window.x * 0.25) as u32, (window.y * 0.25) as u32, which).hash(&mut h);
    ui.sign(&mut h);
    for field in ["GameNameEditbox", "PasswordEditbox", "IPEditbox", "PortEditbox"] {
        let path = field_path(which, field);
        (front.ui.editbox_text(&path), editbox_is_focused(front, &path)).hash(&mut h);
    }
    if which == CREATE {
        let list = format!("{MAX_PLAYERS}/Listbox");
        (observers(front), front.ui.listbox_selected(&list), front.ui.listbox_entries(&list).len()).hash(&mut h);
    }
    h.finish()
}

fn box_spawn(commands: &mut Commands, k: &Kit, front: &Front, ui: &PageUi, which: &'static str) -> Entity {
    let go = |c: &str| MenuAction::FrontCommand(c.into());
    let entry = |d: &mut ChildSpawnerCommands, name: &str, value: &dyn Fn(&mut ChildSpawnerCommands)| {
        d.spawn(Node { width: Val::Percent(100.0), height: k.px(46.0), flex_shrink: 0.0, margin: UiRect::bottom(k.px(12.0)), ..k.row(0.0) }).with_children(|r| {
            r.spawn(Node { width: k.px(210.0), flex_shrink: 0.0, ..default() }).with_children(|n| {
                k.say(n, name, k.text(20.0), look::DIM);
            });
            r.spawn(Node { flex_grow: 1.0, flex_basis: Val::Px(0.0), min_width: Val::Px(0.0), justify_content: JustifyContent::FlexEnd, ..k.row(0.0) }).with_children(value);
        });
    };
    let field = |d: &mut ChildSpawnerCommands, name: &str, field: &str, hint: &str| {
        let path = field_path(which, field);
        let mut words = front.ui.editbox_text(&path).unwrap_or_default();
        if field == "PasswordEditbox" {
            words = "\u{2022}".repeat(words.chars().count());
        }
        entry(d, name, &|r| {
            k.field(r, &words, hint, editbox_is_focused(front, &path), Val::Percent(100.0), LobbyAction::FocusEditbox(path.clone()));
        });
    };
    if which == JOIN {
        return k.dialog(
            commands,
            110,
            ModernModalRoot,
            "Join direct",
            620.0,
            |d| {
                field(d, "Address", "IPEditbox", "192.168.0.12");
                field(d, "Port", "PortEditbox", "");
            },
            |b| {
                k.words(b, "Cancel", 26.0, true, go("JoinDirectCancel"));
                k.strap_sized(b, "Join", 170.0, 56.0, 26.0, true, go("JoinDirectJoin"));
            },
        );
    }
    let list = format!("{MAX_PLAYERS}/Listbox");
    let entries = front.ui.listbox_entries(&list);
    let at = front.ui.listbox_selected(&list);
    let most = at.and_then(|i| entries.get(i)).map(|e| e.text.clone()).unwrap_or_default();
    let root = k.dialog(
        commands,
        110,
        ModernModalRoot,
        "Host a battle",
        620.0,
        |d| {
            field(d, "Game name", "GameNameEditbox", "");
            field(d, "Password", "PasswordEditbox", "None");
            entry(d, "Max players", &|r| {
                k.choice(r, most.clone(), k.bold(20.0), 14.0, PageAction::Open("max-players".into()));
            });
            entry(d, "Allow observers", &|r| {
                k.switch(r, observers(front), LobbyAction::ToggleObservers);
            });
        },
        |b| {
            k.words(b, "Cancel", 26.0, true, go("CreateGameCancel"));
            k.strap_sized(b, "Create", 190.0, 56.0, 26.0, true, go("CreateGameCreate"));
        },
    );
    commands.entity(root).with_children(|p| {
        let rows = entries.iter().enumerate().map(|(i, e)| (e.text.clone(), at == Some(i), MaxPlayers(i))).collect();
        drop_list(k, p, ui, "max-players", 120.0, rows);
    });
    root
}

#[allow(clippy::too_many_arguments)]
fn sync_box(
    mut commands: Commands,
    mut boxes: ResMut<Boxes>,
    front: Res<Front>,
    state: Res<ModernUiState>,
    page_ui: Res<PageUi>,
    (settings, fonts, art): (Option<Res<VisualSettings>>, Option<Res<ModernFonts>>, Option<Res<FieldArt>>),
    ui_scale: Res<UiScale>,
    windows: Query<&Window, With<PrimaryWindow>>,
) {
    let (Some(settings), Some(fonts), Some(art)) = (settings, fonts, art) else { return };
    let here = READY && front.page == FrontPage::Lobby && !state.settings_open && modern_replaces_legacy(&settings, &front, &state);
    let Some(which) = here.then(|| front.lan.active_dialog()).flatten().and_then(|d| [CREATE, JOIN].into_iter().find(|w| *w == d)) else {
        if let Some(old) = boxes.root.take() {
            motion::leave(&mut commands, old, 0.12);
        }
        boxes.sig = None;
        return;
    };
    let scale = ui_scale.0.max(0.25);
    let window = windows.single().map(|w| Vec2::new(w.width().max(1.0), w.height().max(1.0)) / scale).unwrap_or(Vec2::new(1920.0, 1080.0));
    let sig = box_sig(&front, &page_ui, window, which);
    if boxes.root.is_some() && boxes.sig == Some(sig) {
        return;
    }
    let old = boxes.root.take();
    let kit = Kit::new(window, scale, &fonts, &art);
    let new = box_spawn(&mut commands, &kit, &front, &page_ui, which);
    match old {
        Some(old) => motion::redraw(&mut commands, old, new),
        None => motion::open(&mut commands, new, 0.0, 14.0),
    }
    boxes.root = Some(new);
    boxes.sig = Some(sig);
}

/// The player's name, which asks for another one.
#[derive(Component)]
struct Rename;

/// The box that asks for the name on the first visit, asked again.
fn rename(mut front: ResMut<Front>, q: Query<&Interaction, (With<Rename>, Changed<Interaction>)>) {
    if !q.iter().any(|i| *i == Interaction::Pressed) {
        return;
    }
    super::super::play_ui_sound(&mut front, super::super::UI_SFX_BUTTON);
    let name = front.lan_nickname();
    let word = |k: &str| front.ui.strings.resolve(k);
    let (text, ok, cancel) = (word("#ui_lobby_prompt_lan_nickname"), word("#button_ok"), word("#button_cancel"));
    let buttons = vec![(ok, "LobbySetLANNickname \"%s\"".to_string()), (cancel, String::new())];
    front.ui.show_prompt_box(aa_ui::message_box::SHARED, aa_ui::message_box::MessageBoxRequest { text, buttons }, &name);
}

/// The box to join by address opens with its empty field ready to type in.
fn first_field(mut front: ResMut<Front>, mut last: Local<Option<&'static str>>) {
    let now = front.lan.active_dialog();
    if *last != now {
        *last = now;
        if READY && now == Some(JOIN) {
            front.ui.focus_editbox("Root/JoinDirectDialog/IPEditbox");
        }
    }
}

fn choose_players(mut front: ResMut<Front>, q: Query<(&Interaction, &MaxPlayers), Changed<Interaction>>) {
    for (at, MaxPlayers(i)) in &q {
        if *at == Interaction::Pressed {
            super::super::play_ui_sound(&mut front, super::super::UI_SFX_DROPDOWN);
            front.ui.dropdown_select(MAX_PLAYERS, *i);
            front.ui.layout();
        }
    }
}

// ---- Looking ------------------------------------------------------------------

/// The button that asks the network again.
#[derive(Component)]
struct Looks;

/// Until when the page says that it still looks: the answers come within a
/// second or two, and an empty list means nothing before that.
#[derive(Default)]
struct Search {
    here: Option<bool>,
    joining: bool,
    until: f64,
}

fn search(time: Res<Time<Real>>, mut front: ResMut<Front>, mut ui: ResMut<PageUi>, mut search: Local<Search>, asks: Query<&Interaction, (With<Looks>, Changed<Interaction>)>) {
    let here = (front.page == FrontPage::Lobby).then(|| front.lan.is_internet());
    let now = time.elapsed_secs_f64();
    // Joining a battle ends the search for others. When it did not work out the
    // page is still here, and looks again.
    let joining = here == Some(false) && front.lan.active();
    let back = search.joining && !joining && here == Some(false);
    search.joining = joining;
    let asked = asks.iter().any(|i| *i == Interaction::Pressed);
    if READY && here == Some(false) && !joining && (back || asked) {
        let Front { lan, ui, .. } = &mut *front;
        lan.lobby_shown(ui, false);
    }
    if here != search.here || back || asked {
        search.here = here;
        search.until = now + if here == Some(true) { 4.0 } else { 2.0 };
    }
    let looking = usize::from(here.is_some() && now < search.until);
    if ui.tab(LOOKING) != looking {
        ui.set_tab(LOOKING, looking);
    }
}

pub fn plugin(app: &mut App) {
    app.init_resource::<Boxes>()
        .add_systems(Update, (search, choose_players, rename, first_field).after(crate::ui::front::frame).before(sync_pages))
        .add_systems(Update, sync_box.after(sync_pages).before(motion::take_over));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_maps_file_name_becomes_words() {
        assert_eq!(sides_of("(2v2)Berlin"), ("2 against 2".to_string(), "Berlin"));
        assert_eq!(sides_of("(1v1v1) My_map"), ("1 against 1 against 1".to_string(), "My_map"));
        assert_eq!(sides_of("(old)Berlin"), (String::new(), "(old)Berlin"));
        assert_eq!(sides_of("("), (String::new(), "("));
        assert_eq!(stem_of("Maps/(3v3)Saint_lo.RMP"), "(3v3)Saint_lo");
        assert_eq!(stem_of("Maps\\v1.2 final"), "v1.2 final");
        assert_eq!(spoken("Market_Garden"), "Market Garden");
        assert_eq!(spoken(""), "");
        assert_eq!(short("Battle of El Alamein"), "El Alamein");
        assert_eq!(short("Battle of the Bulge"), "Battle of the Bulge");
    }

    #[test]
    fn a_missions_file_names_its_picture() {
        assert_eq!(mission("allies10_berlin"), Some(("Allies/Allies10".into(), "berlin".into())));
        assert_eq!(mission("tutorial01"), Some(("Tutorial/Tutorial01".into(), String::new())));
        assert_eq!(mission("Axis"), None);
        assert_eq!(mission("allies\u{e9}\u{e9}"), None);
    }

    #[test]
    fn a_line_with_marks_is_taken_apart() {
        let line = |name: &str| LobbyBrowserRow { index: 0, locked: false, name: name.into(), players: String::new(), ping: String::new(), map: String::new(), selected: true };
        let r = apart(line("*<SetX=30>Tanks only<SetX=628>1/16<SetX=771>2<SetX=900>Maps/(2v2)Berlin.RMP"));
        assert_eq!((r.locked, r.name.as_str(), r.players.as_str(), r.ping.as_str(), r.map.as_str(), r.selected), (true, "Tanks only", "1/16", "2", "Maps/(2v2)Berlin.RMP", true));
        assert_eq!(apart(line("Friday evening")), line("Friday evening"));
    }

    #[test]
    fn players_and_counts_read_as_words() {
        assert_eq!(players("3/4"), "3 of 4");
        assert_eq!(players(""), "");
        assert_eq!(count(0, "film", "films", "No films"), "No films");
        assert_eq!(count(1, "film", "films", "No films"), "1 film");
        assert_eq!(count(5, "film", "films", "No films"), "5 films");
    }
}
