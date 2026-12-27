//! The player's films: what was fought, how long it went, and who took part.
//! The list and what the buttons do are the film dialog's (`ui::dialogs`); this
//! page shows it and reads the rest from the films themselves.
use super::super::dialogs::DialogAction;
use super::super::kit::{FOOT, TOP};
use super::lobby::{HEAD, Head, LIST, cell, column, count, ground, nothing, pictures, row, show, title};
use super::parts::{PageAction, scroll};
use super::*;
use crate::ui::datafile;
use crate::ui::modern::look;
use aa_parity::film::{Film, read_header, split_orders};
use bevy::ui::FocusPolicy;
use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicU32, Ordering as Memory};
use std::sync::{Arc, Mutex};

/// Whether this page is drawn here; the old one shows until it is.
pub const READY: bool = true;

const LIST_BOX: &str = "Root/StagingFileLoadSavedDialog/SelectPanel/SelectListBox";
const EDIT_BOX: &str = "Root/StagingFileLoadSavedDialog/DescriptionEditBox";
const DELETE: &str = "Root/StagingFileLoadSavedDialog/DeleteButton";
/// How the list runs, kept with the page's open tabs: the column times two, and
/// one more when it runs the other way.
const SORT: &str = "films-sort";
const SAVED: usize = 0;
const NAME: usize = 1;
const MAP: usize = 2;
const LENGTH: usize = 3;

// ---- What the films hold ----------------------------------------------------

#[derive(Clone, Debug, Default, PartialEq)]
struct Side {
    /// As the film names it: words, or the key of a text.
    name: String,
    nation: String,
    team: String,
    color: [f32; 3],
}

#[derive(Clone, Debug, Default, PartialEq)]
struct Note {
    /// The map's file, or a random map's id.
    map: String,
    size: (u32, u32),
    seconds: Option<u32>,
    /// When it was saved, as the film holds it: 100 ns steps since 1601.
    time: u64,
    sides: Vec<Side>,
}

/// The films read so far, by their path. They are read beside the game, for a
/// long battle's film is large.
static NOTES: Mutex<BTreeMap<String, Arc<Note>>> = Mutex::new(BTreeMap::new());
/// Goes up with every film read.
static READ: AtomicU32 = AtomicU32::new(0);

fn note(path: &str) -> Option<Arc<Note>> {
    NOTES.lock().ok()?.get(path).cloned()
}

fn read_note(bytes: Vec<u8>, color: impl Fn(&str) -> [f32; 3]) -> Option<Note> {
    let words = |v: &[u16]| String::from_utf16_lossy(v);
    let seconds = Film::orders_chunk(bytes.clone()).ok().and_then(|o| Some(split_orders(&o).ok()?.len() as u32 / aa_play::TICKS_PER_SECOND as u32));
    let head = read_header(bytes).ok()?;
    let map = &head.header.map_header;
    let [w, h] = map.creator.world_extents_bits.map(|b| f32::from_bits(b).max(0.0) as u32);
    Some(Note {
        map: words(&map.string_38).replace('\\', "/"),
        size: (w, h),
        seconds,
        time: u64::from(map.words_18_1c[0]) | u64::from(map.words_18_1c[1]) << 32,
        // The sides somebody played, not the map's own cities.
        sides: map
            .parameters
            .kingdoms
            .iter()
            .filter(|k| k.byte_10 == 0 && k.byte_28 != 0 && (k.byte_29 != 0 || !k.color.is_empty()))
            .map(|k| Side { name: head.map_string(&words(&k.display_key)), nation: words(&k.nation).to_ascii_lowercase().trim_start_matches("nation_").to_string(), team: words(&k.string_14), color: color(&words(&k.color)) })
            .collect(),
    })
}

/// Reads the films of the list that are not known yet.
fn read_films(front: Res<Front>, mut asked: Local<BTreeSet<String>>) {
    if front.page != FrontPage::ChooseFilm {
        if !asked.is_empty() {
            // The last films are written anew after every battle.
            asked.clear();
            if let Ok(mut n) = NOTES.lock() {
                n.clear();
            }
        }
        return;
    }
    let new: Vec<String> = front.ui.listbox_entries(LIST_BOX).into_iter().map(|e| e.param).filter(|p| !asked.contains(p)).collect();
    if new.is_empty() {
        return;
    }
    asked.extend(new.iter().cloned());
    let data = front.ui.store.root.clone();
    let _ = std::thread::Builder::new().name("films".into()).spawn(move || {
        let colors = datafile::load(&data, "Game/kingdom_colors.tgi");
        let color = |id: &str| {
            let node = colors.iter().find(|n| n.get("IDS").is_some_and(|i| i.eq_ignore_ascii_case(id)));
            let parts: Vec<f32> = node.and_then(|n| n.get("color")).map(|c| c.split(',').filter_map(|x| x.trim().parse().ok()).collect()).unwrap_or_default();
            if parts.len() >= 3 { [parts[0], parts[1], parts[2]] } else { [1.0; 3] }
        };
        for path in new {
            let read = std::fs::read(&path).ok().and_then(|b| read_note(b, color));
            if let (Some(read), Ok(mut notes)) = (read, NOTES.lock()) {
                notes.insert(path, Arc::new(read));
            }
            READ.fetch_add(1, Memory::Relaxed);
        }
    });
}

/// The dialog behind the page has a field for a film's name, which would take
/// every key and then look for a film of that name. The page has no such field.
fn no_typing(mut front: ResMut<Front>) {
    let armed = |f: &Front| f.ui.widget(EDIT_BOX).and_then(|w| w.editbox()).is_some_and(|e| e.change_command.is_some());
    if READY
        && front.page == FrontPage::ChooseFilm
        && armed(&front)
        && let Some(e) = front.ui.widget_mut(EDIT_BOX).and_then(|w| w.editbox_mut())
    {
        e.change_command = None;
    }
}

// ---- Words --------------------------------------------------------------------

const MONTHS: [&str; 12] = ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];

/// "24 December 2026" and "15:39".
fn date(time: u64) -> (String, String) {
    let minutes = time / 600_000_000;
    let (days, minute) = ((minutes / 1440) as i64, minutes % 1440);
    // The civil date from the days since 1601-01-01, in years that start in March.
    let z = days + 584_694;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    (format!("{day} {} {year}", MONTHS[(month - 1).clamp(0, 11) as usize]), format!("{:02}:{:02}", minute / 60, minute % 60))
}

fn length(seconds: u32) -> String {
    match seconds {
        0..60 => format!("{seconds} s"),
        60..3600 => format!("{} min", seconds / 60),
        _ => format!("{} h {} min", seconds / 3600, seconds / 60 % 60),
    }
}

/// "2 against 2" from the sides' teams; nothing when they are not teams.
fn teams(sides: &[Side]) -> String {
    if sides.len() == 2 && sides.iter().all(|s| s.team.is_empty()) {
        return "1 against 1".to_string();
    }
    let mut count: BTreeMap<&str, usize> = BTreeMap::new();
    for s in sides {
        if s.team.is_empty() {
            return String::new();
        }
        *count.entry(s.team.as_str()).or_default() += 1;
    }
    if (2..=3).contains(&count.len()) { count.values().map(usize::to_string).collect::<Vec<_>>().join(" against ") } else { String::new() }
}

/// A film of the list.
struct Row {
    /// Its place in the dialog's own list.
    index: usize,
    path: String,
    name: String,
    /// The film the game keeps by itself of the last battles.
    kept: bool,
    note: Option<Arc<Note>>,
    chosen: bool,
}

fn rows(cx: &Cx) -> Vec<Row> {
    let ui = &cx.front.ui;
    let last = ui.strings.resolve("#last_film_filename").to_lowercase();
    let at = ui.listbox_selected(LIST_BOX);
    ui.listbox_entries(LIST_BOX)
        .into_iter()
        .enumerate()
        .map(|(index, e)| {
            let file = std::path::Path::new(&e.param).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| e.text.clone());
            let kept = !last.is_empty() && file.to_lowercase().starts_with(&last);
            let note = note(&e.param);
            let name = match (&note, kept) {
                (Some(n), true) => format!("Last film, {}", date(n.time).1),
                (None, true) => "Last film".to_string(),
                _ => file,
            };
            Row { index, path: e.param, name, kept, note, chosen: at == Some(index) }
        })
        .collect()
}

/// Puts the films in the order the player chose; the newest first at the start.
fn arrange(cx: &Cx, rows: &mut [Row], sort: usize) {
    let (by, back) = (sort / 2, sort % 2 == 1);
    let title = |r: &Row| r.note.as_ref().map(|n| ground(cx, &n.map).title.to_lowercase()).unwrap_or_default();
    let newest = |a: &Row, b: &Row| b.note.as_ref().map_or(0, |n| n.time).cmp(&a.note.as_ref().map_or(0, |n| n.time));
    rows.sort_by(|a, b| {
        let first = match by {
            NAME => a.name.to_lowercase().cmp(&b.name.to_lowercase()),
            MAP => title(a).cmp(&title(b)),
            LENGTH => a.note.as_ref().and_then(|n| n.seconds).cmp(&b.note.as_ref().and_then(|n| n.seconds)),
            _ => newest(a, b),
        };
        let first = if back { first.reverse() } else { first };
        first.then_with(|| if by == SAVED { Ordering::Equal } else { newest(a, b) }).then_with(|| a.name.cmp(&b.name))
    });
}

// ---- The page -------------------------------------------------------------------

pub fn sig(cx: &mut Cx, h: &mut impl Hasher) {
    ("films", READ.load(Memory::Relaxed)).hash(h);
    let front = cx.front;
    for e in front.ui.listbox_entries(LIST_BOX) {
        e.param.hash(h);
    }
    front.ui.listbox_selected(LIST_BOX).hash(h);
    can_delete(front).hash(h);
    if let Some(n) = rows(cx).iter().find(|r| r.chosen).and_then(|r| r.note.clone()) {
        let g = ground(cx, &n.map);
        pictures(cx, &g).read().hash(h);
    }
}

fn can_delete(front: &Front) -> bool {
    front.ui.listbox_selected(LIST_BOX).is_some() && front.ui.widget(DELETE).is_some_and(|w| w.flags & aa_ui::state::widget_flag::ENABLED != 0)
}

pub fn spawn(commands: &mut Commands, cx: &mut Cx) -> Entity {
    let k = cx.kit;
    let front = cx.front;
    let sort = cx.ui.tab(SORT);
    let mut films = rows(cx);
    arrange(cx, &mut films, sort);
    let places: Vec<String> = films.iter().map(|r| r.note.as_ref().map(|n| ground(cx, &n.map).title).unwrap_or_default()).collect();
    let chosen = films.iter().find(|r| r.chosen);
    let place = chosen.and_then(|r| r.note.as_ref()).map(|n| ground(cx, &n.map));
    let seen = place.as_ref().map(|g| pictures(cx, g)).unwrap_or_default();
    let ui = cx.ui;
    let go = |c: &str| MenuAction::FrontCommand(c.into());
    let root = k.root(commands, 45, ModernMenuRoot);
    commands.entity(root).with_children(|p| {
        k.scene(p, "lobby", false);
        k.stage(p, |p| {
            if films.is_empty() {
                nothing(&k, p, "You have no films yet.", &["Save one from the score page after a battle.".into()]);
                return;
            }
            p.spawn(Node { padding: UiRect::horizontal(k.px(18.0)), align_items: AlignItems::Center, ..k.at(78.0, TOP + 32.0, 1090.0, HEAD) }).with_children(|r| {
                r.spawn(Node { width: k.px(46.0), flex_shrink: 0.0, ..default() });
                for (wide, words, by) in [(430.0, "Name", NAME), (190.0, "Map", MAP), (150.0, "Length", LENGTH), (238.0, "Saved", SAVED)] {
                    let sorted = (sort / 2 == by).then_some(sort % 2 == 1);
                    // The dates start with the newest, which is the largest.
                    let sorted = if by == SAVED { sorted } else { sorted.map(|back| !back) };
                    let next = if sort == by * 2 { by * 2 + 1 } else { by * 2 };
                    column(&k, r, wide, Head::Words(words), sorted, PageAction::Tab(SORT, next));
                }
            });
            let list = scroll(&k, p, ui, "films", k.at(78.0, TOP + 32.0 + HEAD, 1090.0, LIST), |l| {
                for (r, place) in films.iter().zip(&places) {
                    let on = r.chosen;
                    let action = DialogAction::SelectRow {
                        widget_path: LIST_BOX.into(),
                        index: r.index,
                        param: r.path.clone(),
                        select_cmd: format!("Select \"{}\"", r.path),
                        double_cmd: "Commit".into(),
                    };
                    row(&k, l, on, action, |c| {
                        c.spawn((Node { width: k.px(46.0), flex_shrink: 0.0, ..default() }, FocusPolicy::Pass)).with_children(|c| k.icon(c, "f_film", 22.0, look::WEB));
                        let n = r.note.as_deref();
                        cell(&k, c, 430.0, &r.name, on);
                        cell(&k, c, 190.0, place, on);
                        cell(&k, c, 150.0, &n.and_then(|n| n.seconds).map(length).unwrap_or_default(), on);
                        cell(&k, c, 238.0, &n.map(|n| date(n.time).0).unwrap_or_default(), on);
                    });
                }
            });
            p.commands().entity(list).insert(k.part("films", sort, (0, sort), How::Rows));
            let row = films.iter().position(|r| r.chosen);
            let part = k.part("film", chosen.map(|r| &r.path), (0, row.map_or(0, |r| r + 1)), How::Slide);
            p.spawn((Node { flex_direction: FlexDirection::Column, ..k.at(1230.0, 128.0, 594.0, 826.0) }, part)).with_children(|d| {
                let Some(r) = chosen else {
                    k.prose(d, "Choose a film from the list.", 21.0, look::DIM, 594.0);
                    return;
                };
                if let Some(g) = &place {
                    show(&k, d, g, &seen, 594.0, 334.0);
                }
                title(&k, d, &r.name, 594.0, if place.is_some() { 32.0 } else { 0.0 }, 8.0);
                let (Some(n), Some(g)) = (r.note.as_deref(), &place) else { return };
                details(&k, cx, d, r, n, g);
            });
        });
        k.top_bar(p, "Films", |b| {
            k.say(b, count(films.len(), "film", "films", "No films"), k.text(20.0), look::DIM);
        });
        k.foot(p, FOOT, |f| {
            let first = k.words(f, "Delete", 26.0, can_delete(front), go("Delete"));
            let out = k.px(-18.0);
            f.commands().entity(first).entry::<Node>().and_modify(move |mut n| n.margin.left = out);
            k.spring(f);
            k.words(f, "Exit", 26.0, true, go("Cancel"));
            k.strap(f, "Watch", 240.0, chosen.is_some(), go("Commit"));
        });
    });
    root
}

/// What is known of the chosen film, and who fought in it.
fn details(k: &Kit, cx: &Cx, d: &mut ChildSpawnerCommands, r: &Row, n: &Note, g: &super::lobby::Ground) {
    let line = |d: &mut ChildSpawnerCommands, words: String| {
        d.spawn(Node { min_height: k.px(32.0), align_items: AlignItems::Center, flex_shrink: 0.0, ..default() }).with_children(|l| {
            k.prose(l, words, 20.0, look::DIM, 594.0);
        });
    };
    let sides = Some(teams(&n.sides)).filter(|t| !t.is_empty()).unwrap_or_else(|| g.sides.clone());
    let mut ground = g.line(&sides);
    if n.size.0 > 0 && n.size.1 > 0 {
        ground = [ground, format!("{} by {}", n.size.0, n.size.1)].into_iter().filter(|w| !w.is_empty()).collect::<Vec<_>>().join(", ");
    }
    line(d, ground);
    let (day, clock) = date(n.time);
    let saved = if r.kept { format!("saved {day}") } else { format!("saved {day} at {clock}") };
    line(d, n.seconds.map_or_else(|| saved.replacen('s', "S", 1), |s| format!("{}, {saved}", length(s))));
    if r.kept {
        line(d, "Kept by the game until films of newer battles replace it.".into());
    }
    if n.sides.is_empty() {
        return;
    }
    // A battle of sixteen does not fit, and scrolls.
    let place = Node { width: Val::Percent(100.0), flex_grow: 1.0, flex_basis: Val::Px(0.0), min_height: Val::Px(0.0), margin: UiRect::top(k.px(20.0)), ..default() };
    scroll(k, d, cx.ui, "film-sides", place, |t| {
        for s in &n.sides {
            t.spawn(Node { height: k.px(34.0), flex_shrink: 0.0, ..k.row(0.0) }).with_children(|w| {
                let [red, green, blue] = s.color;
                w.spawn((
                    Node { width: k.px(16.0), height: k.px(16.0), margin: UiRect::right(k.px(14.0)), flex_shrink: 0.0, ..default() },
                    BackgroundColor(Color::srgb(red, green, blue)),
                    Outline { width: Val::Px(1.0), offset: Val::Px(0.0), color: look::light(0.30) },
                    FocusPolicy::Pass,
                ));
                w.spawn(Node { width: k.px(276.0), margin: UiRect::right(k.px(14.0)), flex_shrink: 0.0, overflow: Overflow::clip(), ..default() }).with_children(|c| {
                    k.say(c, cx.words(&s.name), k.text(20.0), look::LINEN);
                });
                if !s.nation.is_empty() {
                    ribbon(k, w, &s.nation);
                    w.spawn(Node { margin: UiRect::left(k.px(12.0)), ..default() }).with_children(|c| {
                        k.say(c, cx.front.nation_name(&s.nation), k.text(20.0), look::DIM);
                    });
                }
            });
        }
    });
}

pub fn plugin(app: &mut App) {
    app.add_systems(Update, (read_films, no_typing).after(crate::ui::front::frame).before(sync_pages));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_films_time_reads_as_a_date() {
        // 2026-10-24 15:39:08, days since 1601-01-01 by the usual epoch.
        let unix = 1_792_856_348u64;
        assert_eq!(date((unix + 11_644_473_600) * 10_000_000), ("24 October 2026".to_string(), "15:39".to_string()));
        assert_eq!(date(0), ("1 January 1601".to_string(), "00:00".to_string()));
        let leap = 951_782_400u64;
        assert_eq!(date((leap + 11_644_473_600) * 10_000_000).0, "29 February 2000");
    }

    #[test]
    fn a_length_reads_in_minutes() {
        assert_eq!(length(42), "42 s");
        assert_eq!(length(34 * 60 + 50), "34 min");
        assert_eq!(length(72 * 60), "1 h 12 min");
    }

    #[test]
    fn sides_count_by_team() {
        let side = |t: &str| Side { team: t.into(), ..default() };
        assert_eq!(teams(&[side("a"), side("b"), side("b"), side("a")]), "2 against 2");
        assert_eq!(teams(&[side("a"), side("b"), side("b")]), "1 against 2");
        assert_eq!(teams(&[side("a"), side("")]), "");
        assert_eq!(teams(&[side("a")]), "");
        assert_eq!(teams(&[side(""), side("")]), "1 against 1");
    }
}
