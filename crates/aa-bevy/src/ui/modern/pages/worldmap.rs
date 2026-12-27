//! The World War II campaign's map: what stands over it. The turn and the money
//! top left with what happens under them, the small world map bottom left, what
//! is chosen bottom middle, the orders bottom right; and the panels and boxes
//! they open.
//!
//! The original's widgets stay behind it, unseen: they know which orders can be
//! given now, and what each command does. Here everything is only drawn from
//! them and from the campaign, and the same commands are sent.

use super::super::hud::fetch_ui_icon;
use super::super::kit::{BRIGHT, ROW};
use super::super::settings::SettingsTab;
use super::super::theme::{InlineGlyph, interactive_btn, parse_inline_glyph_spans, strip_legacy_markup};
use super::super::{ModernUiBlocksWorld, UI_SFX_BUTTON, UI_SFX_TOGGLE, look, play_ui_sound, update_pointer_isolation};
use super::*;
use crate::campaign::interface::Dialog;
use crate::campaign::map::MapCamera;
use crate::campaign::{Game, Screen, metagame_hotkeys};
use crate::ui::render::UiDraw;
use aa_metagame::battle::{KingdomRelations, Side as BattleSide};
use aa_metagame::data::TerritoryKind;
use aa_metagame::state::{ArmyId, MgArmy};
use aa_ui::state::widget_flag;
use aa_ui::ui::Ui;
use aa_ui::ve::{VeKind, ViewElement};
use aa_ui::widget::Widget;
use bevy::text::{LineBreak, Underline};
use bevy::ui::FocusPolicy;

const EDGE: f32 = 12.0;
const LEFT_W: f32 = 396.0;
const RIGHT_W: f32 = 332.0;
const MID_W: f32 = 880.0;
const PLATE_H: f32 = 168.0;
/// Where a panel over the plates ends, from the bottom.
const OVER: f32 = 236.0;
/// Quiet words, on the dark ground.
const PALE: Color = Color::srgb_u8(0xDD, 0xD3, 0xBF);
const ALARM: Color = Color::srgb_u8(0xFF, 0xDC, 0xCD);
const FOE: Color = Color::srgb_u8(0xF0, 0x8A, 0x74);
/// How far the map's ground lies above zero, in the world's own measure.
const GROUND_HEIGHT: f32 = 2.0;
const HINT_W: f32 = 386.0;
const BUTTONS: &str = "Root/MetaGame/MetaGameControlPanel/MetaGameCommandButtons";
const HELP: &str = "MetaGameHelpPopup";

/// The campaign's map is what the player sees now.
pub fn shown(front: &Front) -> bool {
    front.page == FrontPage::Campaign && front.campaign.screen == Screen::Map && front.campaign.game.is_some()
}

// ---------- what is there to show ----------

/// Whose something is, as the player sees it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Bond {
    Own,
    Ally,
    Enemy,
    Nobody,
}

impl Bond {
    fn ink(self) -> Color {
        match self {
            Bond::Own => look::GOOD,
            Bond::Ally => look::MORAL,
            Bond::Enemy => FOE,
            Bond::Nobody => look::LINEN,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct Nation {
    /// "rus"
    code: String,
    name: String,
    bond: Bond,
}

/// The card that explains what is under the pointer.
#[derive(Component, Clone, Debug, Default, PartialEq, Eq, Hash)]
struct Hint {
    title: String,
    key: String,
    body: String,
}

impl Hint {
    fn new(title: &str, key: &str, body: impl Into<String>) -> Self {
        Self { title: title.into(), key: key.into(), body: body.into() }
    }
}

/// An army, or several alike.
#[derive(Clone, Debug, Hash)]
struct Unit {
    sign: &'static str,
    cloth: [u8; 3],
    name: String,
    hint: Hint,
    count: usize,
    on: bool,
    army: Option<u32>,
}

#[derive(Hash)]
struct Report {
    sign: &'static str,
    words: String,
    alarm: bool,
}

#[derive(Hash)]
enum Chosen {
    Nothing,
    Territory { name: String, owner: Option<Nation>, income: i32, units: Vec<Unit>, note: String },
    Army { name: String, owner: Option<Nation>, divisions: Vec<(&'static str, Hint)>, place: String, units: Vec<Unit>, note: String },
}

/// One of the twelve places for an order.
#[derive(Hash)]
struct Order {
    at: (usize, usize),
    sign: &'static str,
    words: &'static str,
    hint: Hint,
    enabled: bool,
    on: bool,
    action: MapAction,
}

/// Something to buy.
struct Ware {
    sign: &'static str,
    picture: Option<Handle<Image>>,
    name: String,
    cost: i32,
    /// Bought already.
    owned: bool,
    /// More than there is.
    dear: bool,
    hint: Hint,
    command: String,
}

impl Hash for Ware {
    fn hash<H: Hasher>(&self, h: &mut H) {
        (self.sign, self.picture.is_some(), &self.name, self.cost, self.owned, self.dear, &self.hint, &self.command).hash(h);
    }
}

#[derive(Hash)]
struct Power {
    nation: Nation,
    territories: usize,
    armies: usize,
    money: i32,
    income: i32,
}

#[derive(Hash)]
enum Panel {
    Purchase { money: i32, armies: Vec<Ware>, technologies: Vec<Ware> },
    History(Vec<(String, String)>),
    Politics(Vec<Power>),
}

#[derive(Hash)]
struct Camp {
    nation: Option<Nation>,
    units: Vec<Unit>,
}

#[derive(Hash)]
enum Box_ {
    Menu,
    Battle { place: String, camps: [Camp; 2], chance: Option<u32>, chance_words: String, involved: bool, can_cancel: bool, quick: Hint, play: Hint },
    Upgrades { army: String, money: i32, wares: Vec<Ware> },
}

#[derive(Hash)]
struct Help {
    title: String,
    message: String,
    /// Whether more of them shall come.
    more: bool,
}

/// What a button over the map does.
#[derive(Component, Clone, Debug, PartialEq, Eq, Hash)]
pub enum MapAction {
    /// A command of the campaign's interface. An open panel is put away first.
    Order(String),
    /// A command for the open panel itself.
    Command(String),
    Politics,
    Upgrades(bool),
    /// Buys a division for the chosen army.
    Upgrade(String),
    /// Chooses this army.
    Army(u32),
    /// Whether the game's explanations shall go on.
    MoreHelp,
    Options,
}

fn bond(game: &Game, k: usize) -> Bond {
    match (game.campaign.local_actor(), game.campaign.actor(k)) {
        (Some(l), Some(o)) if game.campaign.relations.enemy(o, l) => Bond::Enemy,
        (Some(l), Some(o)) if o == l => Bond::Own,
        (Some(_), Some(_)) => Bond::Ally,
        _ => Bond::Nobody,
    }
}

fn nation(front: &Front, game: &Game, k: usize) -> Nation {
    let state = &game.campaign.state;
    let kingdom = &game.campaign.data.campaigns[state.campaign].kingdoms[state.kingdoms[k].data];
    let code = kingdom.nation_ids.to_ascii_lowercase().trim_start_matches("nation_").to_string();
    Nation { name: front.nation_name(&code), code, bond: bond(game, k) }
}

/// The cloth of a nation's flags.
fn cloth(game: &Game, k: Option<usize>) -> [u8; 3] {
    let Some(k) = k else { return [0x6A, 0x60, 0x50] };
    let state = &game.campaign.state;
    let kingdom = &game.campaign.data.campaigns[state.campaign].kingdoms[state.kingdoms[k].data];
    match kingdom.nation_ids.to_ascii_lowercase().trim_start_matches("nation_") {
        "rus" => [0x8A, 0x4A, 0x2C],
        "gbr" => [0x2C, 0x60, 0xDC],
        "usa" => [0x2E, 0x91, 0x50],
        "ger" => [0xC2, 0x2B, 0x22],
        "jpn" => [0xC2, 0x92, 0x1A],
        _ => game.data.color(&kingdom.color_ids).map(|c| (c * 200.0).clamp(0.0, 255.0) as u8),
    }
}

fn territory_name(ui: &Ui, game: &Game, t: usize) -> String {
    let state = &game.campaign.state;
    let map = game.campaign.data.campaigns[state.campaign].map.unwrap_or(0);
    ui.strings.resolve(&game.campaign.data.maps[map].territories[state.territories[t].definition].name)
}

fn production(game: &Game, t: usize) -> i32 {
    let state = &game.campaign.state;
    let map = game.campaign.data.campaigns[state.campaign].map.unwrap_or(0);
    game.campaign.data.maps[map].territories[state.territories[t].definition].production
}

fn income(game: &Game, k: usize) -> i32 {
    game.campaign.state.kingdoms[k].territories.iter().map(|t| production(game, *t)).sum()
}

/// "December 1941": a round is a month.
fn date(game: &Game) -> String {
    let c = &game.campaign.data.campaigns[game.campaign.state.campaign];
    month(c.initial_month_index + game.campaign.state.round - 1, c.initial_year)
}

fn month(months: i32, year: i32) -> String {
    const NAMES: [&str; 12] = ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];
    format!("{} {}", NAMES[months.rem_euclid(12) as usize], year + months.div_euclid(12))
}

fn army_name(ui: &Ui, game: &Game, definition: usize) -> String {
    let ids = &game.campaign.data.armies[definition].ids;
    game.data.thing_name(ids).map(|key| ui.strings.resolve(key)).unwrap_or_else(|| ids.clone())
}

/// An army's silhouette by its name in the data.
fn army_sign(ids: &str) -> &'static str {
    let ids = ids.to_ascii_lowercase();
    let has = |w: &str| ids.contains(w);
    if has("capital") {
        "s_hq"
    } else if has("defensive") || has("garrison") {
        "s_gun"
    } else if has("armor") {
        "s_medium"
    } else if has("mobile") {
        "s_half"
    } else if has("division_air") {
        "s_para"
    } else {
        "s_rifle"
    }
}

fn moves_left(game: &Game, a: &MgArmy) -> i32 {
    if a.fought > 0 { 0 } else { (game.campaign.data.armies[a.definition].movement - a.path.len().saturating_sub(1) as i32).max(0) }
}

fn army<'a>(game: &'a Game, id: ArmyId) -> Option<&'a MgArmy> {
    game.campaign.state.armies.get(id.0 as usize)?.as_ref()
}

/// An army's name, what it is made of, and what it is good for.
fn army_hint(ui: &Ui, game: &Game, a: &MgArmy) -> Hint {
    let data = &game.campaign.data;
    let mut body: Vec<String> = a.divisions.iter().filter_map(|d| data.divisions.get(d.0 as usize)).map(|d| ui.strings.resolve(&d.name)).collect();
    let words = ui.strings.resolve(&data.armies[a.definition].tooltip);
    if !words.is_empty() {
        if !body.is_empty() {
            body.push(String::new());
        }
        body.push(words);
    }
    Hint::new(&army_name(ui, game, a.definition), "", body.join("\n"))
}

/// The armies of a territory. A crowd is put together by kind.
fn garrison(ui: &Ui, game: &Game, t: usize, chosen: Option<ArmyId>) -> Vec<Unit> {
    let list: Vec<(ArmyId, &MgArmy)> = game.campaign.state.territories[t].armies.iter().filter_map(|r| Some((r.army, army(game, r.army)?))).collect();
    let crowd = list.len() > 5;
    let mut kinds: Vec<(usize, Vec<u32>, i32)> = Vec::new();
    let mut out: Vec<Unit> = Vec::new();
    for (id, a) in list {
        let mut divisions: Vec<u32> = a.divisions.iter().map(|d| d.0).collect();
        divisions.sort_unstable();
        let kind = (a.definition, divisions, moves_left(game, a));
        if crowd && let Some(i) = kinds.iter().position(|k| *k == kind) {
            out[i].count += 1;
            if chosen == Some(id) {
                (out[i].on, out[i].army) = (true, Some(id.0));
            }
            continue;
        }
        kinds.push(kind);
        out.push(Unit {
            sign: army_sign(&game.campaign.data.armies[a.definition].ids),
            cloth: cloth(game, game.campaign.kingdom_of_actor(a.owner)),
            name: army_name(ui, game, a.definition),
            hint: army_hint(ui, game, a),
            count: 1,
            on: chosen == Some(id),
            army: Some(id.0),
        });
    }
    out
}

fn chosen(front: &Front, game: &Game) -> Chosen {
    let ui = &front.ui;
    if let Some((id, a)) = game.selected_army.and_then(|id| Some((id, army(game, id)?))) {
        let data = &game.campaign.data;
        let divisions = a
            .divisions
            .iter()
            .filter_map(|d| data.divisions.get(d.0 as usize))
            .map(|d| (army_sign(&d.ids), Hint::new(&ui.strings.resolve(&d.name), "", ui.strings.resolve(&d.tooltip))))
            .collect();
        let note = match (data.armies[a.definition].movement, moves_left(game, a)) {
            (..=0, _) => "Cannot move".to_string(),
            (_, 0) => "No moves left".into(),
            (_, 1) => "1 move left".into(),
            (_, n) => format!("{n} moves left"),
        };
        return Chosen::Army {
            name: army_name(ui, game, a.definition),
            owner: game.campaign.kingdom_of_actor(a.owner).map(|k| nation(front, game, k)),
            divisions,
            place: a.territory.map(|t| territory_name(ui, game, t)).unwrap_or_default(),
            units: a.territory.map(|t| garrison(ui, game, t, Some(id))).unwrap_or_default(),
            note,
        };
    }
    let Some(t) = game.selected_territory else { return Chosen::Nothing };
    let territory = &game.campaign.state.territories[t];
    let local = game.campaign.local_actor();
    let ready = territory.armies.iter().filter_map(|r| army(game, r.army)).filter(|a| Some(a.owner) == local && moves_left(game, a) > 0).count();
    Chosen::Territory {
        name: territory_name(ui, game, t),
        owner: territory.owner.map(|k| nation(front, game, k)),
        income: production(game, t),
        units: garrison(ui, game, t, None),
        note: match ready {
            _ if !game.campaign.local_turn() => String::new(),
            0 => String::new(),
            1 => "1 army can move".into(),
            n => format!("{n} armies can move"),
        },
    }
}

fn button<'a>(front: &'a Front, name: &str) -> Option<&'a Widget> {
    front.ui.widget(&format!("{BUTTONS}/MetaGameButton{name}")).filter(|w| w.flags & widget_flag::SHOWN != 0)
}

/// What can be added to the chosen army now: the original's upgrade buttons.
fn upgrades(front: &Front, game: &Game) -> Vec<Ware> {
    let Some(l) = game.campaign.local else { return Vec::new() };
    let state = &game.campaign.state;
    let shop = &game.campaign.data.campaigns[state.campaign].kingdoms[state.kingdoms[l].data].shop;
    (0..4)
        .filter_map(|i| {
            let w = button(front, &format!("Upgrade{i}"))?;
            let command = w.command.clone()?;
            let ids = command.split_whitespace().last()?.to_string();
            let cost = shop.divisions.iter().find(|r| r.ids.as_deref() == Some(ids.as_str()))?.cost;
            Some(Ware {
                sign: army_sign(&ids),
                picture: None,
                name: w.tooltip_name.clone(),
                cost,
                owned: false,
                dear: cost > state.kingdoms[l].resources,
                hint: Hint::new(&w.tooltip_name, "", w.tooltip.split_once("\n\n").map_or(w.tooltip.as_str(), |t| t.1)),
                command,
            })
        })
        .collect()
}

/// The key that gives a command, as it is written on a keyboard.
fn key(keys: &[(String, String)], command: &str) -> String {
    let Some((k, _)) = keys.iter().find(|(_, c)| c.eq_ignore_ascii_case(command)) else { return String::new() };
    let mut c = k.chars();
    c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
}

fn orders(front: &Front, game: &Game, keys: &[(String, String)], politics: bool) -> Vec<Order> {
    let ui = &front.ui;
    let local_turn = game.campaign.local_turn();
    let chosen = game.selected_army.and_then(|id| army(game, id));
    let own = chosen.filter(|a| Some(a.owner) == game.campaign.local_actor());
    let targeting = game.targeting.as_ref().and_then(|c| c.data).map(|d| d.index);
    let pending = game.campaign.pending_battle().ok().flatten().is_some();
    let fought = game.campaign.local.is_some_and(|l| game.campaign.state.kingdoms[l].battles > 0);
    let dialog = front.campaign.iface.dialog;
    // Why an army's order cannot be given now.
    let idle = || match own {
        _ if !local_turn => "It is not your turn.",
        None => "Choose one of your armies first.",
        Some(a) if game.campaign.data.armies[a.definition].movement <= 0 => "This army cannot move.",
        Some(_) => "This army has no moves left.",
    };
    let hint = |title: &str, command: &str, body: &str, why: Option<&str>| {
        let body = ui.strings.resolve(body);
        Hint::new(title, &key(keys, command), why.map_or(body.clone(), |w| format!("{body}\n\n{w}")))
    };
    let order = |at, sign, words, hint, enabled, on, action| Order { at, sign, words, hint, enabled, on, action };
    let give = |c: &str| MapAction::Order(c.to_string());

    let (can_move, can_attack) = (button(front, "Move").is_some(), button(front, "Attack").is_some());
    let more = upgrades(front, game);
    let purchase = button(front, "Purchase").is_some();
    let end = button(front, "EndTurn").is_some();
    let mut out = vec![
        order((0, 0), "c_move", "Move", hint("Move", "MGCommand move", "#mg_command_move_tooltip", (!can_move).then(&idle)), can_move, targeting == Some(0), give("MGCommand move")),
        order(
            (1, 0),
            "c_pistol",
            "Attack",
            hint("Attack", "MGCommand attack", "#mg_command_attack_tooltip", (!can_attack).then(|| if can_move && fought { "You have fought your battle this turn." } else { idle() })),
            can_attack,
            targeting == Some(1),
            give("MGCommand attack"),
        ),
        order(
            (3, 0),
            "c_upgrade",
            "Upgrade",
            Hint::new(
                "Upgrade",
                "",
                match own {
                    _ if !more.is_empty() => "Add a division to the chosen army.".to_string(),
                    _ if !local_turn => "Add a division to the chosen army.\n\nIt is not your turn.".into(),
                    None => "Add a division to the chosen army.\n\nChoose one of your armies first.".into(),
                    Some(_) => "Add a division to the chosen army.\n\nThere is nothing more to add to this one.".into(),
                },
            ),
            !more.is_empty(),
            front.campaign.cover.upgrades,
            MapAction::Upgrades(true),
        ),
    ];
    let open = |d| dialog == Some(d);
    let toggle = |d, c: &str| if open(d) { MapAction::Command("Close".into()) } else { give(c) };
    let tip = |b: &str| ui.widget(&format!("{BUTTONS}/MetaGameButton{b}")).map(|w| strip_legacy_markup(&w.tooltip)).unwrap_or_default();
    out.push(order((0, 2), "c_money", "Purchase", hint("Purchase", "Purchase", &tip("Purchase"), (!purchase).then_some("It is not your turn.")), purchase, open(Dialog::Purchase), toggle(Dialog::Purchase, "Purchase")));
    out.push(order((1, 2), "f_book", "History", hint("History", "History", &tip("History"), None), true, open(Dialog::History), toggle(Dialog::History, "History")));
    out.push(order((2, 2), "f_politics", "Politics", hint("Politics", "", &tip("Politics"), None), true, politics, MapAction::Politics));
    out.push(order(
        (3, 2),
        "f_turn",
        "End turn",
        hint("End turn", "MGCommand endturn", "#mg_command_endturn_tooltip", (!end).then_some(if local_turn && pending { "Your battle has to be decided first." } else { "It is not your turn." })),
        end,
        false,
        give("MGCommand endturn"),
    ));
    out
}

/// What the game waits for now.
fn status(front: &Front, game: &Game) -> Option<Report> {
    let state = &game.campaign.state;
    if state.game_over {
        return None;
    }
    let say = |sign, words: &str| Some(Report { sign, words: words.into(), alarm: false });
    if let Some(d) = game.targeting.as_ref().and_then(|c| c.data) {
        return if d.index == 1 { say("c_attack", "Choose the territory to attack") } else { say("c_move", "Choose where to move") };
    }
    if !game.campaign.local_turn() {
        let name = nation(front, game, state.current?).name;
        return say("f_clock", &strip_legacy_markup(&front.ui.strings.format("metagame_turn_status_label|s", &[&name])));
    }
    match game.campaign.pending_battle().ok().flatten() {
        Some(t) => say("c_attack", &format!("Your turn. The battle for {} is waiting", territory_name(&front.ui, game, t))),
        None => say("c_rally", "Your turn"),
    }
}

/// A message's words on one line, without the marks for colours.
fn plain(text: &str) -> String {
    strip_legacy_markup(text).split_whitespace().collect::<Vec<_>>().join(" ")
}

/// A message with the nations' names as they stand elsewhere on this page.
/// Territories may have the same names, so only the places of a nation count.
fn told(front: &Front, game: &Game, text: &str) -> String {
    let kingdoms = &game.campaign.data.campaigns[game.campaign.state.campaign].kingdoms;
    kingdoms.iter().fold(plain(text), |words, k| {
        let code = k.nation_ids.to_ascii_lowercase();
        renamed(&words, &front.ui.strings.resolve(&k.name), &front.nation_name(code.trim_start_matches("nation_")))
    })
}

/// The log still holds what was said in a battle that was fought from here.
fn of_the_campaign(m: &aa_ui::message_log::Message) -> bool {
    m.kind.starts_with("METAGAME") && !m.text.trim().is_empty()
}

fn renamed(words: &str, from: &str, to: &str) -> String {
    if from.is_empty() || from == to {
        return words.into();
    }
    if let Some(rest) = words.strip_prefix(from).filter(|r| r.starts_with(' ')) {
        return format!("{to}{rest}");
    }
    match words.strip_suffix(from) {
        Some(first) if first.ends_with("the capital of ") || first.ends_with(" from ") => format!("{first}{to}"),
        _ => words.into(),
    }
}

fn message_sign(kind: &str) -> (&'static str, bool) {
    let k = kind.to_ascii_uppercase();
    if k.contains("ERROR") {
        ("c_stop", true)
    } else if k.contains("BATTLE") {
        ("c_attack", false)
    } else if k.contains("MOVEMENT") {
        ("c_move", false)
    } else if k.contains("PURCHASE") {
        ("c_money", false)
    } else if k.contains("EVENT") {
        ("f_turn", false)
    } else {
        ("c_rally", false)
    }
}

fn decal(ve: &ViewElement) -> Option<String> {
    if let VeKind::Decal(d) = &ve.kind
        && let Some(t) = &d.texture
    {
        return Some(t.clone());
    }
    ve.children.iter().find_map(decal)
}

fn label(w: &Widget) -> Option<String> {
    let own = w.sub_ve.iter().chain(w.view.iter()).find_map(|ve| match &ve.kind {
        VeKind::Label(l) if !l.text.trim().is_empty() => Some(l.text.clone()),
        _ => None,
    });
    own.or_else(|| w.children.iter().find_map(label))
}

fn purchase(front: &Front, game: &Game, art: &FieldArt, renderer: &mut UiRenderer) -> Option<Panel> {
    let ui = &front.ui;
    let state = &game.campaign.state;
    let kingdom = &state.kingdoms[game.campaign.local?];
    let shop = &game.campaign.data.campaigns[state.campaign].kingdoms[kingdom.data].shop;
    let tip = |tag: u64| ui.find_tag(tag).and_then(|p| front.campaign.iface.tooltip(&p));
    let mut armies = Vec::new();
    for (i, r) in shop.actors.iter().enumerate() {
        let Some(ids) = r.ids.clone() else { continue };
        let name = game.data.thing_name(&ids).map(|k| ui.strings.resolve(k)).unwrap_or_else(|| ids.clone());
        let body = tip(9600 + i as u64).map(|t| t.1).unwrap_or_default();
        armies.push(Ware { sign: army_sign(&ids), picture: None, hint: Hint::new(&name, "", body), name, cost: r.cost, owned: false, dear: r.cost > kingdom.resources, command: format!("PurchaseArmy {ids}") });
    }
    let mut technologies = Vec::new();
    for (i, r) in shop.technologies.iter().enumerate() {
        let Some(ids) = r.ids.clone() else { continue };
        let tag = 9700 + i as u64;
        let (name, body) = tip(tag).unwrap_or_else(|| (ids.clone(), String::new()));
        let decal = ui.find_tag(tag).and_then(|p| ui.widget(&format!("{p}/PushItem/Decal"))).and_then(|w| w.sub_ve.iter().chain(w.view.iter()).find_map(decal));
        technologies.push(Ware {
            sign: "c_research",
            picture: decal.and_then(|a| art.drawn(&a).or_else(|| fetch_ui_icon(renderer, &ui.store.root, None, &a, Finish::Smooth))),
            hint: Hint::new(&name, "", body),
            name,
            cost: r.cost,
            owned: kingdom.technologies.iter().any(|t| t.eq_ignore_ascii_case(&ids)),
            dear: r.cost > kingdom.resources,
            command: format!("PurchaseTechnology {ids}"),
        });
    }
    Some(Panel::Purchase { money: kingdom.resources, armies, technologies })
}

fn politics(front: &Front, game: &Game) -> Panel {
    let state = &game.campaign.state;
    let map = game.campaign.data.campaigns[state.campaign].map.unwrap_or(0);
    let lands = &game.campaign.data.maps[map].territories;
    let rows = (0..state.kingdoms.len())
        .filter_map(|k| {
            let actor = game.campaign.actor(k)?;
            Some(Power {
                nation: nation(front, game, k),
                // A territory on both edges of the map has a second half that is not counted.
                territories: state.kingdoms[k].territories.iter().filter(|t| lands[state.territories[**t].definition].kind == TerritoryKind::Normal).count(),
                armies: state.armies.iter().flatten().filter(|a| a.owner == actor && !game.campaign.data.armies[a.definition].capturable).count(),
                money: state.kingdoms[k].resources,
                income: income(game, k),
            })
        })
        .collect();
    Panel::Politics(rows)
}

fn battle(front: &Front, game: &Game) -> Option<Box_> {
    let ui = &front.ui;
    let c = &game.campaign;
    let t = c.pending_battle().ok().flatten()?;
    let kingdoms = [c.side_armies(t, BattleSide::Attacker).first().and_then(|&a| c.kingdom_of_actor(c.state.army(a).owner)), c.defending_kingdom(t).ok().flatten()];
    let camp = |side: BattleSide, k: Option<usize>| {
        // One flag for each kind of army, as the original lists them.
        let mut kinds: Vec<(usize, usize)> = Vec::new();
        for a in c.side_armies(t, side) {
            let d = c.state.army(a).definition;
            match kinds.iter_mut().find(|r| r.0 == d) {
                Some(r) => r.1 += 1,
                None => kinds.push((d, 1)),
            }
        }
        let damage = |d: usize| f32::from_bits(c.data.armies[d].damage_with_divisions_bits);
        kinds.sort_by(|a, b| damage(a.0).total_cmp(&damage(b.0)));
        let first = if side == BattleSide::Attacker { 9800 } else { 9900 };
        let units = kinds
            .into_iter()
            .enumerate()
            .map(|(i, (d, count))| {
                let name = army_name(ui, game, d);
                let body = ui.find_tag(first + i as u64).and_then(|p| front.campaign.iface.tooltip(&p)).map(|t| t.1).unwrap_or_default();
                Unit { sign: army_sign(&c.data.armies[d].ids), cloth: cloth(game, k), hint: Hint::new(&name, "", body), name, count, on: false, army: None }
            })
            .collect();
        Camp { nation: k.map(|k| nation(front, game, k)), units }
    };
    let camps = [camp(BattleSide::Attacker, kingdoms[0]), camp(BattleSide::Defender, kingdoms[1])];
    let involved = c.local_involved().unwrap_or(false);
    let defending = involved && kingdoms[1].is_some() && kingdoms[1] == c.local;
    let odds = c.attack_odds_bits(t, aa_numeric::Precision::Double53).ok().map(f32::from_bits);
    let chance = odds.map(|o| ((if defending { 1.0 - o } else { o }) * 1000.0).round().clamp(0.0, 1000.0) as u32);
    let chance_words = match &camps[0].nation {
        Some(n) if !involved => format!("Win chance of {}, quick resolve", n.name),
        _ => "Win chance, quick resolve".into(),
    };
    let tip = |b: &str| front.campaign.iface.tooltip(&format!("Root/MetaGameStartBattleDialog/MetaGameButtonStartBattle{b}")).map(|(t, body)| Hint::new(&t, "", body)).unwrap_or_default();
    Some(Box_::Battle { place: territory_name(ui, game, t), camps, chance, chance_words, involved, can_cancel: c.local_turn(), quick: tip("QuickBattle"), play: tip(if involved { "Play" } else { "Watch" }) })
}

fn help(front: &Front) -> Option<Help> {
    let w = front.ui.widget(&format!("Root/{HELP}"))?;
    let title = front.ui.widget(&format!("Root/{HELP}/MetaGameLabelHelpPopupTitle")).and_then(label).unwrap_or_default();
    let message = front.ui.find_tag(9960).and_then(|p| front.ui.widget(&p).and_then(label)).unwrap_or_default();
    let more = w.children.iter().find(|c| c.name.ends_with("MetaGameButtonHelpPopupToggle")).is_some_and(|c| c.flags & widget_flag::SELECTED != 0);
    // The names of the buttons as they are written here.
    let message = [("Axis && Allies", "OpenAllies"), ("Axis & Allies", "OpenAllies"), ("PURCHASE", "Purchase"), ("START BATTLE", "Start battle"), ("END TURN", "End turn"), ("HISTORY", "History")]
        .into_iter()
        .fold(message, |m, (from, to)| m.replace(from, to));
    Some(Help { title: sentence(&plain(&title)), message, more })
}

/// "How To Play" as "How to play".
fn sentence(title: &str) -> String {
    title.split(' ').enumerate().map(|(i, w)| if i == 0 { w.to_string() } else { w.to_lowercase() }).collect::<Vec<_>>().join(" ")
}

// ---------- the pieces ----------

/// The pieces, each drawn anew only when what it shows has changed.
const VEIL: usize = 0;
const STRIP: usize = 1;
const LOG: usize = 2;
const MENU: usize = 3;
const WORLD: usize = 4;
const CHOSEN: usize = 5;
const ORDERS: usize = 6;
const PANEL: usize = 7;
const BOX: usize = 8;
const HELPS: usize = 9;

#[derive(Resource, Default)]
struct MapPieces {
    /// Each with what it shows and which of its kind it is.
    roots: [(Option<Entity>, u64, u64); 10],
    /// The options lay over the map.
    covered: bool,
    /// The campaign the notes below belong to, and the messages'.
    run: u64,
    generation: Option<u32>,
    /// When each message was first seen (on the interface's clock), and the campaign's month then.
    seen: Vec<(u32, u64, String)>,
    keys: Vec<(String, String)>,
}

impl MapPieces {
    fn put(&mut self, commands: &mut Commands, piece: usize, sig: Option<u64>, make: impl FnOnce(&mut Commands) -> Entity) {
        self.change(commands, piece, sig, 0, make);
    }

    /// `kind` tells one box from another: another one opens, the same is only drawn anew.
    fn change(&mut self, commands: &mut Commands, piece: usize, sig: Option<u64>, kind: u64, make: impl FnOnce(&mut Commands) -> Entity) {
        let covered = self.covered;
        let (root, had, was) = &mut self.roots[piece];
        if sig.is_some() && root.is_some() && sig == Some(*had) {
            return;
        }
        let old = root.take();
        if let Some(sig) = sig {
            *had = sig;
            *root = Some(make(commands));
        }
        let same = std::mem::replace(was, kind) == kind;
        match (old, *root) {
            (Some(old), Some(new)) if same => motion::redraw(commands, old, new),
            (old, new) => {
                if let Some(old) = old {
                    motion::leave(commands, old, if piece < PANEL { 0.2 } else { 0.12 });
                }
                if let Some(new) = new.filter(|_| piece >= PANEL && !covered) {
                    let (whole, last) = if piece == BOX { (0.0, 14.0) } else { (14.0, 0.0) };
                    motion::open(commands, new, whole, last);
                }
            }
        }
    }

    /// Notes the messages that are new, and gives those still to be shown, the newest first.
    fn fresh(&mut self, front: &Front, game: &Game) -> Vec<Report> {
        let log = &front.ui.messages;
        let now = front.ui.now_ms;
        if self.run != game.id || self.generation != Some(log.generation) {
            (self.run, self.generation) = (game.id, Some(log.generation));
            self.seen.clear();
        }
        self.seen.retain(|s| log.messages.iter().any(|m| m.id == s.0));
        let today = date(game);
        for m in &log.messages {
            if !self.seen.iter().any(|s| s.0 == m.id) {
                self.seen.push((m.id, now, today.clone()));
            }
        }
        let uv = &front.ui.uvars;
        let stay = uv.get_i32("UIMessageLogFadeTime").max(1000) as u64;
        let most = uv.get_i32("MetaGameUIMessageLogMaximumLines").clamp(1, 8) as usize;
        log.messages
            .iter()
            .filter(|m| of_the_campaign(m))
            .take(most)
            .filter(|m| self.seen.iter().any(|s| s.0 == m.id && now.saturating_sub(s.1) < stay))
            .map(|m| {
                let (sign, alarm) = message_sign(&m.kind);
                Report { sign, words: told(front, game, &m.text), alarm }
            })
            .collect()
    }

    fn history(&self, front: &Front, game: &Game) -> Panel {
        let rows = front.ui.messages.messages.iter().filter(|m| of_the_campaign(m));
        Panel::History(rows.map(|m| (self.seen.iter().find(|s| s.0 == m.id).map(|s| s.2.clone()).unwrap_or_default(), told(front, game, &m.text))).collect())
    }
}

#[derive(Component)]
struct WorldPicture;

/// One side of what the camera sees, on the small world map.
#[derive(Component)]
struct ViewLine(usize);

/// Tells the map under the interface what the pointer is over, before the front
/// end reads the pointer and the keys.
fn cover(mut front: ResMut<Front>, state: Res<ModernUiState>, settings: Option<Res<VisualSettings>>) {
    let on = settings.is_some_and(|s| modern_replaces_legacy(&s, &front, &state)) && shown(&front);
    let mut now = front.campaign.cover;
    if now.upgrades {
        let any = front.campaign.game.as_ref().is_some_and(|g| !upgrades(&front, g).is_empty());
        now.upgrades = on && any && front.campaign.iface.dialog.is_none();
    }
    now.whole = on && (state.settings_open || now.upgrades);
    now.pointer = on.then_some(state.pointer_over_modern_ui || now.whole);
    front.campaign.cover = now;
}

fn sign_of(size: &(u32, u32, u32), what: &impl Hash) -> u64 {
    let mut h = DefaultHasher::new();
    size.hash(&mut h);
    what.hash(&mut h);
    h.finish()
}

#[allow(clippy::too_many_arguments)]
fn sync(
    mut commands: Commands,
    mut pieces: ResMut<MapPieces>,
    front: Res<Front>,
    state: Res<ModernUiState>,
    draw: Res<UiDraw>,
    (settings, fonts, art): (Option<Res<VisualSettings>>, Option<Res<ModernFonts>>, Option<Res<FieldArt>>),
    mut renderer: ResMut<UiRenderer>,
    page_ui: Res<PageUi>,
    ui_scale: Res<UiScale>,
    windows: Query<&Window, With<PrimaryWindow>>,
) {
    let (Some(settings), Some(fonts), Some(art)) = (settings, fonts, art) else { return };
    let front = &*front;
    let on = modern_replaces_legacy(&settings, front, &state) && shown(front);
    let Some(game) = front.campaign.game.as_ref().filter(|_| on) else {
        for piece in 0..pieces.roots.len() {
            pieces.put(&mut commands, piece, None, |_| Entity::PLACEHOLDER);
        }
        return;
    };
    let ui = &front.ui;
    let scale = ui_scale.0.max(0.25);
    let window = windows.single().map(|w| Vec2::new(w.width().max(1.0), w.height().max(1.0)) / scale).unwrap_or(Vec2::new(1920.0, 1080.0));
    let k = Kit::new(window, scale, &fonts, &art);
    let size = (window.x as u32, window.y as u32, k.s.0.to_bits());
    if pieces.keys.is_empty() {
        let text = ui.store.root.read("Localization/Hotkeys/hotkeys_custom.txt").map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default();
        pieces.keys = metagame_hotkeys(&text);
    }
    let fresh = pieces.fresh(front, game);
    let c = &mut commands;

    pieces.put(c, VEIL, Some(sign_of(&size, &0)), |c| veil(&k, c));
    // The options lie over the map and need no words behind them.
    if state.settings_open {
        for piece in STRIP..pieces.roots.len() {
            pieces.put(c, piece, None, |_| Entity::PLACEHOLDER);
        }
        pieces.covered = true;
        return;
    }

    let turn = game.campaign.state.current.map(|cur| nation(front, game, cur));
    let money = game.campaign.local.map(|l| (game.campaign.state.kingdoms[l].resources, income(game, l)));
    let top = (date(game), turn, money);
    pieces.put(c, STRIP, Some(sign_of(&size, &top)), |c| strip(&k, c, &top.0, top.1.as_ref(), top.2));

    let mut lines: Vec<Report> = status(front, game).into_iter().collect();
    lines.extend(fresh);
    pieces.put(c, LOG, Some(sign_of(&size, &lines)), |c| log(&k, c, &lines));

    let esc = key(&pieces.keys, "OpenMetaGameMenuDialog");
    pieces.put(c, MENU, Some(sign_of(&size, &esc)), |c| menu_button(&k, c, &esc));

    let picture = draw.minimap_image.clone();
    pieces.put(c, WORLD, Some(sign_of(&size, &picture.as_ref().map(|p| p.id()))), |c| world(&k, c, picture));

    let now = chosen(front, game);
    pieces.put(c, CHOSEN, Some(sign_of(&size, &now)), |c| middle(&k, c, &now));

    let on_politics = ui.widget("Root/MetaGamePoliticsDisplay").is_some();
    let cells = orders(front, game, &pieces.keys, on_politics);
    let fight = button(front, "StartBattle").is_some();
    let place = game.campaign.pending_battle().ok().flatten().filter(|_| fight).map(|t| territory_name(ui, game, t));
    pieces.put(c, ORDERS, Some(sign_of(&size, &(&cells, &place))), |c| order_plate(&k, c, &cells, place.as_deref()));

    let panel = match front.campaign.iface.dialog {
        Some(Dialog::Purchase) => purchase(front, game, &art, &mut renderer),
        Some(Dialog::History) => Some(pieces.history(front, game)),
        Some(_) => None,
        None => on_politics.then(|| politics(front, game)),
    };
    let kind = panel.as_ref().map_or(0, |p| sign_of(&(0, 0, 0), &std::mem::discriminant(p)));
    pieces.change(c, PANEL, panel.as_ref().map(|p| sign_of(&size, p)), kind, |c| spawn_panel(&k, c, &page_ui, panel.as_ref()));

    let open = match front.campaign.iface.dialog {
        Some(Dialog::Menu) => Some(Box_::Menu),
        Some(Dialog::StartBattle) => battle(front, game),
        Some(_) => None,
        None if front.campaign.cover.upgrades => Some(Box_::Upgrades {
            army: game.selected_army.and_then(|id| army(game, id)).map(|a| army_name(ui, game, a.definition)).unwrap_or_default(),
            money: money.map_or(0, |m| m.0),
            wares: upgrades(front, game),
        }),
        None => None,
    };
    let kind = open.as_ref().map_or(0, |b| sign_of(&(0, 0, 0), &std::mem::discriminant(b)));
    pieces.change(c, BOX, open.as_ref().map(|b| sign_of(&size, b)), kind, |c| spawn_box(&k, c, open.as_ref()));

    let words = help(front);
    pieces.put(c, HELPS, words.as_ref().map(|w| sign_of(&size, w)), |c| spawn_help(&k, c, words.as_ref()));
    pieces.covered = false;
}

/// The design's width of this window.
fn wide(k: &Kit) -> f32 {
    k.window.x / k.s.0
}

/// Left edge and width of what stands between the small map and the orders.
fn middle_place(k: &Kit) -> (f32, f32) {
    let (left, right) = (EDGE + LEFT_W + 10.0, EDGE + RIGHT_W + 10.0);
    let w = MID_W.min(wide(k) - left - right);
    (((wide(k) - w) * 0.5).min(wide(k) - right - w).max(left), w)
}

fn low(k: &Kit, left: f32, bottom: f32, w: f32, h: f32) -> Node {
    Node { position_type: PositionType::Absolute, left: k.px(left), bottom: k.px(bottom), width: k.px(w), height: k.px(h), ..default() }
}

/// Words that may need a second line.
fn wrapped(p: &mut ChildSpawnerCommands, words: impl Into<String>, font: TextFont, color: Color, node: Node) -> Entity {
    p.spawn((Text::new(words), font, TextColor(color), node, FocusPolicy::Pass)).id()
}

/// Explains itself, without being a button.
fn explained(hint: Hint) -> impl Bundle {
    (Interaction::None, FocusPolicy::Pass, hint)
}

/// The map grows dark towards its corners and under the plates.
fn veil(k: &Kit, commands: &mut Commands) -> Entity {
    let root = commands
        .spawn((Node { position_type: PositionType::Absolute, width: Val::Percent(100.0), height: Val::Percent(100.0), ..default() }, GlobalZIndex(40), FocusPolicy::Pass))
        .id();
    let ground = |a: f32| Color::srgb_u8(0x14, 0x11, 0x0D).with_alpha(1.0 - (1.0 - a).powf(2.2));
    let (w, h) = (k.window.x, k.window.y);
    // The design's picture ends 210 above the lower edge.
    let floor = k.s.f(210.0);
    let tall = (h - floor).max(1.0);
    let steps = |from: f32, to: f32, points: &[(f32, f32)]| -> Vec<ColorStop> {
        // Close enough for the eye's curve between two shades.
        let mut out = Vec::new();
        for pair in points.windows(2) {
            for i in 0..6 {
                let t = i as f32 / 6.0;
                out.push(ColorStop::percent(ground(pair[0].1 + (pair[1].1 - pair[0].1) * t), from + (to - from) * (pair[0].0 + (pair[1].0 - pair[0].0) * t)));
            }
        }
        if let Some(l) = points.last() {
            out.push(ColorStop::percent(ground(l.1), from + (to - from) * l.0));
        }
        out
    };
    let full = Node { position_type: PositionType::Absolute, width: Val::Percent(100.0), height: Val::Percent(100.0), ..default() };
    commands.entity(root).with_children(|p| {
        p.spawn((
            full.clone(),
            BackgroundGradient::from(RadialGradient::new(
                UiPosition::TOP_LEFT.at(Val::Px(w * 0.5), Val::Px(tall * 0.42)),
                RadialGradientShape::Ellipse(Val::Px(w * 0.70), Val::Px(tall * 0.74)),
                steps(0.0, 100.0, &[(0.55, 0.0), (1.0, 0.55)]),
            )),
            FocusPolicy::Pass,
        ));
        let dark = floor / h * 100.0;
        let share = tall / h * 100.0;
        let mut stops = vec![ColorStop::percent(ground(1.0), 0.0)];
        stops.extend(steps(dark, dark + share, &[(0.0, 1.0), (0.10, 0.75), (0.30, 0.0)]));
        p.spawn((full, BackgroundGradient::from(LinearGradient::to_top(stops)), FocusPolicy::Pass));
        // Nobody chooses a territory in the dark between the plates; the last
        // row of the screen still moves the map.
        p.spawn((Node { position_type: PositionType::Absolute, left: Val::Px(0.0), right: Val::Px(0.0), bottom: Val::Px(2.0), height: k.px(EDGE + PLATE_H - 2.0), ..default() }, ModernUiBlocksWorld, FocusPolicy::Pass));
    });
    root
}

fn strip(k: &Kit, commands: &mut Commands, date: &str, turn: Option<&Nation>, money: Option<(i32, i32)>) -> Entity {
    let mut e = commands.spawn((
        look::plate(k.s),
        Node { position_type: PositionType::Absolute, left: k.px(EDGE), top: k.px(EDGE), height: k.px(50.0), padding: UiRect::horizontal(k.px(20.0)), ..k.row(26.0) },
        GlobalZIndex(50),
    ));
    e.with_children(|r| {
        k.say(r, date, k.disp(25.0), look::LINEN);
        if let Some(n) = turn {
            r.spawn((k.row(11.0), explained(Hint::new(&n.name, "", "The nation that is taking its turn.")))).with_children(|r| {
                ribbon(k, r, &n.code);
                k.say(r, n.name.clone(), k.bold(20.0), look::LINEN);
            });
        }
        if let Some((has, more)) = money {
            r.spawn((k.row(9.0), explained(Hint::new("Money", "", "What you have, and what your territories earn you each turn.")))).with_children(|r| {
                k.icon(r, "c_money", 28.0, Color::WHITE);
                k.say(r, has.to_string(), k.disp(24.0), look::LINEN);
                k.say(r, format!("{more:+}"), k.bold(18.0), if more < 0 { look::BAD } else { look::GOOD });
            });
        }
    });
    e.id()
}

fn log(k: &Kit, commands: &mut Commands, lines: &[Report]) -> Entity {
    let mut e = commands.spawn((
        Node { position_type: PositionType::Absolute, left: k.px(EDGE), top: k.px(74.0), align_items: AlignItems::FlexStart, ..k.column(6.0) },
        GlobalZIndex(50),
        FocusPolicy::Pass,
    ));
    e.with_children(|c| {
        for l in lines {
            c.spawn((
                Node { min_height: k.px(37.0), padding: UiRect::new(k.px(14.0), k.px(18.0), k.px(5.0), k.px(5.0)), border_radius: BorderRadius::all(k.px(2.0)), ..k.row(12.0) },
                BackgroundColor(look::shade(0.88)),
                Outline { width: Val::Px(1.0), offset: Val::Px(0.0), color: look::light(0.07) },
                ModernUiBlocksWorld,
            ))
            .with_children(|r| {
                k.icon(r, l.sign, 23.0, if l.alarm { look::BAD } else { look::WEB });
                let font = k.disp(20.0);
                let node = Node { max_width: k.px(560.0), flex_shrink: 1.0, ..look::level() };
                wrapped(r, l.words.clone(), font, if l.alarm { ALARM } else { PALE }, node);
            });
        }
    });
    e.id()
}

fn menu_button(k: &Kit, commands: &mut Commands, esc: &str) -> Entity {
    let mut e = commands.spawn((look::plate(k.s), Node { position_type: PositionType::Absolute, left: k.px(EDGE), bottom: k.px(188.0), ..default() }, GlobalZIndex(50)));
    e.with_children(|p| {
        p.spawn((
            look::lamp(k.art, false),
            Node { height: k.px(44.0), padding: UiRect::new(k.px(12.0), k.px(16.0), Val::Px(0.0), Val::Px(0.0)), ..k.row(10.0) },
            MapAction::Order("OpenMetaGameMenuDialog".into()),
            Hint::new("Menu", esc, "Save, load, change options or leave the campaign."),
        ))
        .with_children(|b| {
            k.icon(b, "f_power", 22.0, look::LINEN);
            k.say(b, "Menu", k.bold(19.0), look::LINEN);
        });
    });
    e.id()
}

fn world(k: &Kit, commands: &mut Commands, picture: Option<Handle<Image>>) -> Entity {
    let mut e = commands.spawn((look::plate(k.s), low(k, EDGE, EDGE, LEFT_W, PLATE_H), GlobalZIndex(50)));
    e.with_children(|p| {
        p.spawn((interactive_btn(), Node { overflow: Overflow::clip(), ..k.at(9.0, 9.0, LEFT_W - 18.0, PLATE_H - 18.0) }, BackgroundColor(look::TROUGH), WorldPicture)).with_children(|m| {
            if let Some(img) = picture {
                m.spawn(look::picture(img, Val::Percent(100.0), Val::Percent(100.0), Color::srgb(0.88, 0.87, 0.85)));
                // Its strong colours, a little calmer.
                m.spawn((
                    Node { position_type: PositionType::Absolute, width: Val::Percent(100.0), height: Val::Percent(100.0), ..default() },
                    BackgroundColor(Color::srgba(0.42, 0.40, 0.37, 0.16)),
                    FocusPolicy::Pass,
                ));
            }
            for i in 0..4 {
                m.spawn((
                    Node { position_type: PositionType::Absolute, width: Val::Px(0.0), height: k.px(1.6), ..default() },
                    UiTransform::IDENTITY,
                    BackgroundColor(Color::srgb_u8(0xFF, 0xF6, 0xE2)),
                    ViewLine(i),
                    FocusPolicy::Pass,
                ));
            }
        });
    });
    e.id()
}

/// A flag with the army's name under it. `each` is the room it has.
fn unit(k: &Kit, p: &mut ChildSpawnerCommands, u: &Unit, each: f32, named: bool) {
    let flag = each - 4.0;
    let mut e = p.spawn((Node { width: k.px(each), flex_shrink: 0.0, padding: UiRect::vertical(k.px(6.0)), margin: UiRect::vertical(k.px(-6.0)), align_items: AlignItems::Center, ..k.column(0.0) }, u.hint.clone()));
    match u.army {
        Some(id) => e.insert((look::lamp(k.art, u.on), MapAction::Army(id))),
        None => e.insert((Interaction::None, FocusPolicy::Pass)),
    };
    e.with_children(|c| {
        c.spawn((Node { position_type: PositionType::Relative, ..default() }, FocusPolicy::Pass)).with_children(|f| {
            look::flag(f, k.art, k.s, flag, u.sign, look::rgb(u.cloth), UiRect::ZERO);
            if u.count > 1 {
                f.spawn((
                    Node { position_type: PositionType::Absolute, right: k.px(-3.0), bottom: k.px(-3.0), min_width: k.px(24.0), height: k.px(22.0), padding: UiRect::horizontal(k.px(6.0)), align_items: AlignItems::Center, justify_content: JustifyContent::Center, border_radius: BorderRadius::all(k.px(2.0)), ..default() },
                    BackgroundColor(look::SOOT),
                    Outline { width: Val::Px(1.0), offset: Val::Px(0.0), color: look::light(0.16) },
                    FocusPolicy::Pass,
                ))
                .with_children(|b| {
                    k.say(b, u.count.to_string(), k.bold(17.0), look::LINEN);
                });
            }
        });
        // The chosen one stands on a bright line.
        if u.army.is_some() {
            c.spawn((Node { width: k.px(flag - 6.0), height: k.px(3.0), margin: UiRect::top(k.px(3.0)), ..default() }, BackgroundColor(if u.on { look::WEB } else { Color::NONE }), FocusPolicy::Pass));
        }
        if named {
            c.spawn((
                Text::new(u.name.clone()),
                k.text(16.5),
                TextColor(look::LINEN),
                TextLayout::new(Justify::Center, LineBreak::WordBoundary),
                bevy::text::LineHeight::RelativeToFont(1.15),
                Node { width: k.px(each), margin: UiRect::top(k.px(if u.army.is_some() { 2.0 } else { 8.0 })), ..default() },
                FocusPolicy::Pass,
            ));
        }
    });
}

fn owner_line(k: &Kit, p: &mut ChildSpawnerCommands, owner: Option<&Nation>) {
    p.spawn((Node { margin: UiRect::top(k.px(12.0)), height: k.px(23.0), ..k.row(12.0) }, FocusPolicy::Pass)).with_children(|r| match owner {
        Some(n) => {
            ribbon(k, r, &n.code);
            k.say(r, n.name.clone(), k.text(19.0), n.bond.ink());
        }
        None => {
            k.say(r, "Neutral", k.text(19.0), look::DIM);
        }
    });
}

fn title_line(k: &Kit, p: &mut ChildSpawnerCommands, name: &str) {
    // The preview's two sizes, and one more for the longest names.
    let px = match name.chars().count() {
        0..=14 => 36.0,
        15..=19 => 28.0,
        _ => 23.0,
    };
    p.spawn((
        interactive_btn(),
        Node { height: k.px(40.0), align_items: AlignItems::Center, ..default() },
        MapAction::Command("CenterOnSelection".into()),
        Hint::new("", "", "Click to look there."),
    ))
    .with_children(|b| {
        k.warm(b, name, k.disp(px), look::LINEN, Color::WHITE);
    });
}

fn middle(k: &Kit, commands: &mut Commands, now: &Chosen) -> Entity {
    let (x, w) = middle_place(k);
    let mut e = commands.spawn((look::plate(k.s), low(k, x, EDGE, w, PLATE_H), GlobalZIndex(50)));
    let of = match now {
        Chosen::Nothing => None,
        Chosen::Territory { name, .. } => Some((0u8, name)),
        Chosen::Army { name, .. } => Some((1, name)),
    };
    let whole = Node { position_type: PositionType::Absolute, width: Val::Percent(100.0), height: Val::Percent(100.0), ..default() };
    e.with_children(|m| { m.spawn((whole, k.part("chosen", of, (0, 0), How::Slide), FocusPolicy::Pass)).with_children(|m| {
        let (name, owner, units, heading, note) = match now {
            Chosen::Nothing => {
                m.spawn((Node { width: Val::Percent(100.0), height: Val::Percent(100.0), align_items: AlignItems::Center, justify_content: JustifyContent::Center, ..default() }, FocusPolicy::Pass)).with_children(|c| {
                    k.say(c, "Choose a territory or an army on the map.", k.text(20.0), look::DIM);
                });
                return;
            }
            Chosen::Territory { name, owner, units, note, .. } => (name, owner, units, if units.is_empty() { "No armies here".to_string() } else { "Armies".into() }, note),
            Chosen::Army { name, owner, units, note, place, .. } => (name, owner, units, if place.is_empty() { String::new() } else { format!("Armies in {place}") }, note),
        };
        m.spawn((Node { flex_direction: FlexDirection::Column, ..k.at(26.0, 18.0, 276.0, 140.0) }, FocusPolicy::Pass)).with_children(|c| {
            title_line(k, c, name);
            owner_line(k, c, owner.as_ref());
            match now {
                Chosen::Territory { income, .. } => {
                    c.spawn((Node { margin: UiRect::top(k.px(12.0)), ..k.row(9.0) }, explained(Hint::new("Money", "", "What this territory earns its owner each turn.")))).with_children(|r| {
                        k.icon(r, "c_money", 21.0, Color::WHITE);
                        k.say(r, format!("{income:+}"), k.bold(18.0), look::LINEN);
                        k.say(r, "each turn", k.text(18.0), look::DIM);
                    });
                }
                Chosen::Army { divisions, .. } => {
                    c.spawn((Node { margin: UiRect::top(k.px(12.0)), ..k.row(14.0) }, FocusPolicy::Pass)).with_children(|r| {
                        for (sign, hint) in divisions {
                            r.spawn((Node { padding: UiRect::vertical(k.px(4.0)), ..default() }, explained(hint.clone()))).with_children(|d| {
                                d.spawn(look::picture(k.art.get(sign), k.px(52.0), k.px(26.5), look::WEB));
                            });
                        }
                    });
                }
                Chosen::Nothing => {}
            }
        });
        let room = w - 318.0 - 22.0;
        m.spawn((Node { flex_direction: FlexDirection::Column, ..k.at(318.0, 18.0, room, 146.0) }, FocusPolicy::Pass)).with_children(|c| {
            c.spawn((Node { height: k.px(28.0), width: Val::Percent(100.0), justify_content: JustifyContent::SpaceBetween, ..k.row(16.0) }, FocusPolicy::Pass)).with_children(|r| {
                k.say(r, heading, k.text(18.0), look::DIM);
                k.say(r, note.clone(), k.text(18.0), look::LINEN);
            });
            let n = units.len().max(1) as f32;
            let gap = if n > 5.0 { 8.0 } else { 14.0 };
            let each = ((room + gap) / n - gap).min(96.0);
            c.spawn((Node { margin: UiRect::top(k.px(8.0)), align_items: AlignItems::FlexStart, ..k.row(gap) }, FocusPolicy::Pass)).with_children(|r| {
                for u in units {
                    unit(k, r, u, each, each > 78.0);
                }
            });
        });
    }); });
    e.id()
}

fn order_plate(k: &Kit, commands: &mut Commands, cells: &[Order], battle: Option<&str>) -> Entity {
    let left = wide(k) - EDGE - RIGHT_W;
    let mut e = commands.spawn((Node { position_type: PositionType::Absolute, right: k.px(EDGE), bottom: k.px(EDGE), width: k.px(RIGHT_W), height: k.px(178.0 + 56.0), ..default() }, GlobalZIndex(50), FocusPolicy::Pass));
    debug_assert!(left > 0.0);
    e.with_children(|p| {
        p.spawn((Node { width: k.px(RIGHT_W), height: k.px(56.0), ..default() }, ModernUiBlocksWorld, FocusPolicy::Pass)).with_children(|s| {
            let strap = k.strap_sized(s, "Start battle", RIGHT_W, 56.0, 27.0, battle.is_some(), MapAction::Order("MGCommand startbattle".into()));
            let body = match battle {
                Some(place) => format!("Decide the battle for {place}."),
                None => "Attack a territory with an army in it first.".to_string(),
            };
            let mut strap = s.commands_mut().entity(strap);
            strap.insert(Hint::new("Start battle", "", body));
            if battle.is_none() {
                strap.insert((Interaction::None, FocusPolicy::Pass));
            }
        });
        p.spawn((look::plate(k.s), low(k, 0.0, 0.0, RIGHT_W, PLATE_H))).with_children(|g| {
            for row in 0..3 {
                for col in 0..4 {
                    let node = k.at(5.0 + col as f32 * 81.0, 4.0 + row as f32 * 54.0, 79.0, 52.0);
                    match cells.iter().find(|o| o.at == (col, row)) {
                        Some(o) => order_cell(k, g, node, o),
                        None => {
                            g.spawn((node, BackgroundColor(look::CELL_EMPTY), FocusPolicy::Pass));
                        }
                    }
                }
            }
        });
    });
    e.id()
}

fn order_cell(k: &Kit, g: &mut ChildSpawnerCommands, node: Node, o: &Order) {
    let ink = if o.enabled { look::LINEN } else { Color::srgb_u8(0x78, 0x6E, 0x5E) };
    g.spawn((node.clone(), BackgroundColor(look::CELL), FocusPolicy::Pass));
    let node = Node { align_items: AlignItems::Center, justify_content: JustifyContent::Center, row_gap: k.px(1.0), flex_direction: FlexDirection::Column, ..node };
    let mut e = g.spawn(node);
    // An open panel needs no words over it.
    if !(o.on && o.at.1 == 2) {
        e.insert(o.hint.clone());
    }
    if o.enabled {
        e.insert((look::lamp(k.art, o.on), o.action.clone()));
    } else {
        e.insert((Interaction::None, FocusPolicy::Pass));
    }
    e.with_children(|c| {
        c.spawn((Node { height: k.px(32.0), ..k.row(0.0) }, FocusPolicy::Pass)).with_children(|r| {
            let own = o.sign.starts_with("c_");
            match (own, o.enabled) {
                (true, false) => {
                    r.spawn(look::icon_off(k.art, k.s, o.sign, 32.0));
                }
                (true, true) => k.icon(r, o.sign, 32.0, Color::WHITE),
                (false, _) => k.icon(r, o.sign, 28.0, ink),
            }
        });
        // The key that gives the order, gold in its name.
        let one = (o.hint.key.chars().count() == 1).then(|| o.hint.key.to_lowercase());
        let hit = one.and_then(|l| o.words.to_lowercase().find(&l));
        let px = if o.words.len() > 8 { 15.0 } else { 16.5 };
        let font = k.text(px);
        c.spawn((Text::new(hit.map_or(o.words, |at| &o.words[..at])), font.clone(), TextColor(ink), TextLayout::new(Justify::Center, LineBreak::NoWrap), FocusPolicy::Pass)).with_children(|t| {
            if let Some(at) = hit {
                t.spawn((TextSpan::new(&o.words[at..=at]), k.bold(px), TextColor(if o.enabled { look::KEY } else { ink }), Underline));
                t.spawn((TextSpan::new(&o.words[at + 1..]), font, TextColor(ink)));
            }
        });
    });
}

// ---------- panels over the plates ----------

/// The ground of a panel, its lower edge over the plates, with its button to shut it.
fn panel(k: &Kit, commands: &mut Commands, left: f32, width: f32, shut: MapAction, fill: impl FnOnce(&mut ChildSpawnerCommands)) -> Entity {
    // Above the main strap too, when it reaches that far.
    let bottom = if left + width > wide(k) - EDGE - RIGHT_W - 4.0 { 258.0 } else { OVER };
    let c = |r: u8, g: u8, b: u8| Color::srgba_u8(r, g, b, 252);
    let mut e = commands.spawn((
        Node {
            position_type: PositionType::Absolute,
            left: k.px(left),
            bottom: k.px(bottom),
            width: k.px(width),
            padding: UiRect::axes(k.px(34.0), k.px(26.0)),
            border_radius: BorderRadius::all(k.px(3.0)),
            ..k.column(0.0)
        },
        BackgroundGradient::from(LinearGradient::to_bottom(vec![ColorStop::percent(c(38, 32, 25), 0.0), ColorStop::percent(c(22, 18, 14), 100.0)])),
        Outline { width: Val::Px(1.0), offset: Val::Px(0.0), color: look::light(0.12) },
        BoxShadow::new(look::shade(0.6), Val::Px(0.0), k.px(16.0), Val::Px(0.0), k.px(46.0)),
        GlobalZIndex(60),
        ModernUiBlocksWorld,
        FocusPolicy::Block,
    ));
    e.with_children(|p| {
        fill(p);
        p.spawn((Node { position_type: PositionType::Absolute, right: k.px(14.0), top: k.px(14.0), ..default() }, FocusPolicy::Pass)).with_children(|x| {
            k.button(x, "f_close", 40.0, 18.0, false, shut);
        });
    });
    e.id()
}

fn spawn_panel(k: &Kit, commands: &mut Commands, page_ui: &PageUi, what: Option<&Panel>) -> Entity {
    let (x, w) = middle_place(k);
    let title = |p: &mut ChildSpawnerCommands, words: &str| {
        p.spawn((Node { margin: UiRect::bottom(k.px(14.0)), height: k.px(43.0), ..k.row(0.0) }, FocusPolicy::Pass)).with_children(|t| {
            k.say(t, words, k.disp(36.0), look::LINEN);
        });
    };
    let close = MapAction::Command("Close".into());
    match what {
        Some(Panel::Purchase { money, armies, technologies }) => {
            let w = 1364f32.min(wide(k) - 2.0 * EDGE);
            let x = ((wide(k) - w) * 0.5).min(wide(k) - EDGE - RIGHT_W - 16.0 - w).max(EDGE);
            panel(k, commands, x, w, close, |p| purchase_body(k, p, w - 68.0, *money, armies, technologies))
        }
        Some(Panel::History(rows)) => panel(k, commands, x, w, close, |p| {
            title(p, "History");
            if rows.is_empty() {
                k.say(p, "Nothing has happened yet.", k.text(20.0), look::DIM);
                return;
            }
            let tall = (rows.len() as f32 * 42.0).min(462.0);
            parts::scroll(k, p, page_ui, "ww2-history", Node { width: Val::Percent(100.0), height: k.px(tall), ..default() }, |l| {
                for (when, what) in rows {
                    l.spawn((Node { min_height: k.px(42.0), flex_shrink: 0.0, padding: UiRect::right(k.px(26.0)), ..k.row(0.0) }, FocusPolicy::Pass)).with_children(|r| {
                        r.spawn((Node { width: k.px(190.0), flex_shrink: 0.0, ..default() }, FocusPolicy::Pass)).with_children(|d| {
                            k.say(d, when.clone(), k.text(20.0), look::DIM);
                        });
                        wrapped(r, what.clone(), k.text(20.0), look::LINEN, Node { max_width: k.px(w - 68.0 - 190.0 - 26.0), ..default() });
                    });
                }
            });
        }),
        Some(Panel::Politics(rows)) => panel(k, commands, x, w, MapAction::Politics, |p| {
            title(p, "Politics");
            // Shares of the width, for a narrow window.
            let columns = [250.0, 110.0, 122.0, 100.0, 110.0, 120.0].map(|c: f32| c * (w - 68.0) / 812.0);
            let cell = |r: &mut ChildSpawnerCommands, i: usize, fill: &mut dyn FnMut(&mut ChildSpawnerCommands)| {
                r.spawn((Node { width: k.px(columns[i]), flex_shrink: 0.0, ..k.row(14.0) }, FocusPolicy::Pass)).with_children(|c| fill(c));
            };
            p.spawn((Node { height: k.px(32.0), ..k.row(0.0) }, FocusPolicy::Pass)).with_children(|r| {
                for (i, words) in ["Nation", "Relation", "Territories", "Armies", "Money", "Each turn"].into_iter().enumerate() {
                    cell(r, i, &mut |c| {
                        k.say(c, words, k.text(18.0), look::DIM);
                    });
                }
            });
            for row in rows {
                p.spawn((Node { height: k.px(50.0), ..k.row(0.0) }, FocusPolicy::Pass)).with_children(|r| {
                    cell(r, 0, &mut |c| {
                        ribbon(k, c, &row.nation.code);
                        k.say(c, row.nation.name.clone(), k.bold(21.0), look::LINEN);
                    });
                    cell(r, 1, &mut |c| {
                        let (words, ink) = match row.nation.bond {
                            Bond::Own => ("You", look::LINEN),
                            Bond::Ally => ("Ally", look::MORAL),
                            Bond::Enemy => ("Enemy", FOE),
                            Bond::Nobody => ("", look::DIM),
                        };
                        k.say(c, words, k.text(21.0), ink);
                    });
                    for (i, figure) in [row.territories.to_string(), row.armies.to_string(), row.money.to_string(), format!("{:+}", row.income)].into_iter().enumerate() {
                        cell(r, i + 2, &mut |c| {
                            k.say(c, figure.clone(), k.text(21.0), look::LINEN);
                        });
                    }
                });
            }
        }),
        None => commands.spawn_empty().id(),
    }
}

/// What it costs, dim when that is too much.
fn price(k: &Kit, p: &mut ChildSpawnerCommands, cost: i32, dear: bool) {
    p.spawn((Node { width: k.px(70.0), flex_shrink: 0.0, ..k.row(7.0) }, FocusPolicy::Pass)).with_children(|r| {
        if dear {
            r.spawn(look::icon_off(k.art, k.s, "c_money", 19.0));
        } else {
            k.icon(r, "c_money", 19.0, Color::WHITE);
        }
        k.say(r, cost.to_string(), k.bold(19.0), if dear { look::OFF } else { look::LINEN });
    });
}

/// A row's own small button.
fn small(k: &Kit, p: &mut ChildSpawnerCommands, words: &str, width: f32, enabled: bool, action: MapAction) {
    let mut e = p.spawn(Node { width: k.px(width), height: k.px(38.0), flex_shrink: 0.0, align_items: AlignItems::Center, justify_content: JustifyContent::Center, ..default() });
    if enabled {
        e.insert((interactive_btn(), action));
    } else {
        e.insert(FocusPolicy::Pass);
    }
    e.with_children(|b| {
        if enabled {
            k.glow(b, false, 8.0, 6.0);
            k.warm(b, words, k.disp(21.0), look::LINEN.with_alpha(0.84), BRIGHT);
        } else {
            k.say(b, words, k.disp(21.0), look::OFF);
        }
    });
}

fn ware(k: &Kit, p: &mut ChildSpawnerCommands, w: &Ware, height: f32, buy: &str, action: MapAction) {
    p.spawn((Node { height: k.px(height), width: Val::Percent(100.0), flex_shrink: 0.0, ..k.row(12.0) }, explained(w.hint.clone()))).with_children(|r| {
        r.spawn((Node { width: k.px(48.0), flex_shrink: 0.0, align_items: AlignItems::Center, justify_content: JustifyContent::Center, ..default() }, FocusPolicy::Pass)).with_children(|i| {
            let faint = if w.owned { 0.45 } else { 1.0 };
            match &w.picture {
                Some(img) => {
                    i.spawn(look::picture(img.clone(), k.px(36.0), k.px(36.0), Color::srgba(0.90, 0.89, 0.87, faint)));
                }
                None if w.sign.starts_with("c_") => k.icon(i, w.sign, 32.0, Color::WHITE.with_alpha(faint)),
                None => {
                    i.spawn(look::picture(k.art.get(w.sign), k.px(46.0), k.px(23.5), look::LINEN));
                }
            }
        });
        r.spawn((Node { flex_grow: 1.0, flex_basis: Val::Px(0.0), min_width: Val::Px(0.0), overflow: Overflow::clip_x(), ..default() }, FocusPolicy::Pass)).with_children(|n| {
            k.say(n, w.name.clone(), k.text(if w.name.chars().count() > 25 { 17.0 } else { 19.0 }), if w.owned { look::DIM } else { look::LINEN });
        });
        if w.owned {
            r.spawn((Node { width: k.px(70.0 + 12.0 + 58.0), flex_shrink: 0.0, justify_content: JustifyContent::FlexEnd, padding: UiRect::right(k.px(8.0)), ..k.row(8.0) }, FocusPolicy::Pass)).with_children(|o| {
                k.icon(o, "f_check", 18.0, look::GOOD);
                k.say(o, "Owned", k.text(18.0), look::DIM);
            });
        } else {
            price(k, r, w.cost, w.dear);
            small(k, r, buy, 58.0, !w.dear, action);
        }
    });
}

fn you_have(k: &Kit, p: &mut ChildSpawnerCommands, money: i32) {
    p.spawn((k.row(10.0), FocusPolicy::Pass)).with_children(|r| {
        k.say(r, "You have", k.text(20.0), look::DIM);
        k.icon(r, "c_money", 24.0, Color::WHITE);
        k.say(r, money.to_string(), k.disp(28.0), look::LINEN);
    });
}

fn purchase_body(k: &Kit, p: &mut ChildSpawnerCommands, width: f32, money: i32, armies: &[Ware], technologies: &[Ware]) {
    p.spawn((Node { width: Val::Percent(100.0), height: k.px(43.0), margin: UiRect::bottom(k.px(12.0)), padding: UiRect::right(k.px(44.0)), justify_content: JustifyContent::SpaceBetween, ..k.row(0.0) }, FocusPolicy::Pass)).with_children(|t| {
        k.say(t, "Purchase", k.disp(36.0), look::LINEN);
        you_have(k, t, money);
    });
    let heading = |p: &mut ChildSpawnerCommands, words: &str| {
        p.spawn((Node { height: k.px(30.0), margin: UiRect::bottom(k.px(10.0)), ..k.row(0.0) }, FocusPolicy::Pass)).with_children(|h| {
            k.say(h, words, k.disp(24.0), look::WEB);
        });
    };
    let first = 350.0;
    let rest = width - first - 44.0;
    p.spawn((Node { align_items: AlignItems::FlexStart, ..k.row(44.0) }, FocusPolicy::Pass)).with_children(|c| {
        c.spawn((Node { width: k.px(first), flex_shrink: 0.0, ..k.column(0.0) }, FocusPolicy::Pass)).with_children(|a| {
            heading(a, "Armies");
            for w in armies {
                ware(k, a, w, 42.0, "Buy", MapAction::Command(w.command.clone()));
            }
            wrapped(a, "New armies arrive beside your capital.", k.text(18.0), look::DIM, Node { margin: UiRect::top(k.px(16.0)), max_width: k.px(first), ..default() });
        });
        c.spawn((Node { width: k.px(rest), flex_shrink: 0.0, ..k.column(0.0) }, FocusPolicy::Pass)).with_children(|t| {
            heading(t, "Technologies");
            t.spawn((Node { align_items: AlignItems::FlexStart, ..k.row(34.0) }, FocusPolicy::Pass)).with_children(|two| {
                // The cheapest first, read across as in the preview.
                for side in 0..2 {
                    two.spawn((Node { width: k.px((rest - 34.0) * 0.5), flex_shrink: 0.0, ..k.column(0.0) }, FocusPolicy::Pass)).with_children(|col| {
                        for w in technologies.iter().skip(side).step_by(2) {
                            ware(k, col, w, 42.0, "Buy", MapAction::Command(w.command.clone()));
                        }
                    });
                }
            });
        });
    });
}

// ---------- boxes over the darkened map ----------

fn command(line: &str) -> MapAction {
    MapAction::Command(line.into())
}

fn spawn_box(k: &Kit, commands: &mut Commands, what: Option<&Box_>) -> Entity {
    match what {
        Some(Box_::Menu) => k.dialog(
            commands,
            100,
            (),
            "Menu",
            460.0,
            |d| {
                d.spawn((Node { margin: UiRect::horizontal(k.px(-18.0)), ..k.column(0.0) }, FocusPolicy::Pass)).with_children(|l| {
                    let row = |l: &mut ChildSpawnerCommands, words: &str, action: MapAction| {
                        k.line(l, 48.0, false, action, |r| {
                            k.warm(r, words, k.text(24.0), ROW, BRIGHT);
                        });
                    };
                    row(l, "Options", MapAction::Options);
                    row(l, "Load", command("MetaGameLoadDialog"));
                    row(l, "Save", command("MetaGameSaveDialog"));
                    row(l, "Leave the campaign", command("RequestFinishedConfirm"));
                    row(l, "Quit OpenAllies", command("QuitConfirm"));
                });
            },
            |b| {
                k.strap_sized(b, "Return to game", 250.0, 56.0, 26.0, true, command("ReturnToGame"));
            },
        ),
        Some(Box_::Upgrades { army, money, wares }) => k.dialog(
            commands,
            100,
            (),
            &format!("Upgrade the army: {army}"),
            700.0,
            |d| {
                for w in wares {
                    ware(k, d, w, 48.0, "Add", MapAction::Upgrade(w.command.clone()));
                }
                d.spawn((Node { margin: UiRect::top(k.px(14.0)), ..default() }, FocusPolicy::Pass)).with_children(|m| you_have(k, m, *money));
            },
            |b| {
                k.strap_sized(b, "Close", 170.0, 56.0, 26.0, true, MapAction::Upgrades(false));
            },
        ),
        Some(Box_::Battle { place, camps, chance, chance_words, involved, can_cancel, quick, play }) => k.dialog(
            commands,
            100,
            (),
            &format!("Battle for {place}"),
            860.0,
            |d| {
                d.spawn((Node { align_items: AlignItems::FlexStart, ..k.row(44.0) }, FocusPolicy::Pass)).with_children(|two| {
                    for (camp, head) in camps.iter().zip(["Attacker", "Defender"]) {
                        two.spawn((Node { width: k.px(368.0), flex_shrink: 0.0, ..k.column(0.0) }, FocusPolicy::Pass)).with_children(|c| {
                            k.say(c, head, k.text(18.0), look::DIM);
                            c.spawn((Node { margin: UiRect::new(Val::Px(0.0), Val::Px(0.0), k.px(8.0), k.px(18.0)), height: k.px(34.0), ..k.row(12.0) }, FocusPolicy::Pass)).with_children(|r| match &camp.nation {
                                Some(n) => {
                                    k.say(r, n.name.clone(), k.disp(27.0), look::LINEN);
                                    ribbon(k, r, &n.code);
                                }
                                None => {
                                    k.say(r, "Neutral", k.disp(27.0), look::LINEN);
                                }
                            });
                            c.spawn((Node { flex_wrap: FlexWrap::Wrap, align_items: AlignItems::FlexStart, row_gap: k.px(16.0), ..k.row(8.0) }, FocusPolicy::Pass)).with_children(|r| {
                                for u in &camp.units {
                                    unit(k, r, u, 84.0, true);
                                }
                                if camp.units.is_empty() {
                                    k.say(r, "No armies", k.text(18.0), look::DIM);
                                }
                            });
                        });
                    }
                });
                if let Some(chance) = chance {
                    let share = *chance as f32 / 1000.0;
                    d.spawn((Node { width: Val::Percent(100.0), margin: UiRect::top(k.px(28.0)), ..k.row(18.0) }, explained(quick.clone()))).with_children(|r| {
                        k.say(r, chance_words.clone(), k.text(20.0), look::DIM);
                        r.spawn((Node { flex_grow: 1.0, height: k.px(8.0), ..default() }, BackgroundColor(look::TROUGH), FocusPolicy::Pass)).with_children(|b| {
                            let ink = if share > 0.60 {
                                look::GOOD
                            } else if share > 0.30 {
                                look::WARN
                            } else {
                                look::BAD
                            };
                            b.spawn((Node { width: Val::Percent(share * 100.0), height: Val::Percent(100.0), ..default() }, BackgroundColor(ink), FocusPolicy::Pass));
                        });
                        k.say(r, format!("{:.0}%", share * 100.0), k.bold(20.0), look::LINEN);
                    });
                }
            },
            |b| {
                if *can_cancel {
                    k.words(b, "Cancel", 26.0, true, command("Cancel"));
                }
                k.words(b, "Quick resolve", 26.0, true, (command("QuickBattle"), quick.clone()));
                k.strap_sized(b, if *involved { "RTS battle" } else { "Watch" }, 210.0, 56.0, 26.0, true, (command("LaunchRTSGame"), play.clone()));
            },
        ),
        None => commands.spawn_empty().id(),
    }
}

fn spawn_help(k: &Kit, commands: &mut Commands, what: Option<&Help>) -> Entity {
    let Some(what) = what else { return commands.spawn_empty().id() };
    k.dialog(
        commands,
        112,
        (),
        &what.title,
        760.0,
        |d| {
            rich(k, d, &what.message, 20.5, super::super::kit::PROSE, 680.0);
        },
        |b| {
            b.spawn((k.row(16.0), FocusPolicy::Pass)).with_children(|r| {
                k.say(r, "Show these hints", k.text(19.0), look::DIM);
                k.switch(r, what.more, MapAction::MoreHelp);
            });
            k.spring(b);
            k.strap_sized(b, "Close", 170.0, 56.0, 26.0, true, command("CloseMetaGamePopupHelp"));
        },
    )
}

// ---------- the game's own texts ----------

fn glyph_sign(g: InlineGlyph) -> &'static str {
    match g {
        InlineGlyph::Money => "c_money",
        InlineGlyph::Ammo => "c_ammo",
        InlineGlyph::Fuel => "c_oil",
        InlineGlyph::UnitLimit => "c_helmet",
        InlineGlyph::Building => "c_house",
        InlineGlyph::Experience => "c_exp",
        InlineGlyph::Gem => "f_star",
    }
}

/// A line's words with the little pictures among them.
fn spans(k: &Kit, p: &mut ChildSpawnerCommands, line: &str, px: f32, ink: Color, width: f32) {
    let list = parse_inline_glyph_spans(line);
    if let [Ok(words)] = list.as_slice() {
        let words = words.split_whitespace().collect::<Vec<_>>().join(" ");
        // The width is given as soon as the words may need a second line: the
        // card is measured by it, or it would be a line too low.
        let full = words.chars().count() as f32 * px * 0.42 > width;
        wrapped(p, words, k.text(px), ink, Node { width: if full { k.px(width) } else { Val::Auto }, max_width: k.px(width), ..default() });
        return;
    }
    p.spawn((Node { flex_wrap: FlexWrap::Wrap, max_width: k.px(width), ..k.row(4.5) }, FocusPolicy::Pass)).with_children(|r| {
        for s in list {
            match s {
                Ok(words) => {
                    for w in words.split_whitespace() {
                        k.say(r, w, k.text(px), ink);
                    }
                }
                Err(g) => k.icon(r, glyph_sign(g), px * 1.08, look::WEB),
            }
        }
    });
}

/// The label and the value of a line that sets its value at a tab.
fn tabbed(line: &str) -> Option<(&str, &str)> {
    let at = line.to_ascii_lowercase().find("<setx=")?;
    let end = at + line[at..].find('>')?;
    Some((line[..at].trim(), &line[end + 1..]))
}

/// A text of the game: paragraphs, lines with a mark before them, and lines of a
/// label and its value.
fn rich(k: &Kit, p: &mut ChildSpawnerCommands, text: &str, px: f32, ink: Color, width: f32) {
    for line in text.split('\n').map(|l| l.trim_end_matches('\r')) {
        if line.trim().is_empty() {
            p.spawn((Node { height: k.px(px * 0.42), flex_shrink: 0.0, ..default() }, FocusPolicy::Pass));
            continue;
        }
        if let Some((label, value)) = tabbed(line) {
            const LABEL: f32 = 116.0;
            p.spawn((Node { align_items: AlignItems::FlexStart, ..k.row(8.0) }, FocusPolicy::Pass)).with_children(|r| {
                r.spawn((Node { width: k.px(LABEL), flex_shrink: 0.0, ..default() }, FocusPolicy::Pass)).with_children(|l| {
                    k.say(l, plain(label), k.text(px), look::DIM);
                });
                spans(k, r, value, px, look::LINEN, width - LABEL - 8.0);
            });
            continue;
        }
        let mut list = parse_inline_glyph_spans(line);
        list.retain(|s| !matches!(s, Ok(w) if w.trim().is_empty()));
        if let [Err(InlineGlyph::Gem), Ok(words)] = list.as_slice() {
            // The text writes a full stop after the mark.
            let words = words.trim_start_matches(['.', ' ']);
            p.spawn((Node { align_items: AlignItems::FlexStart, margin: UiRect::top(k.px(6.0)), ..k.row(12.0) }, FocusPolicy::Pass)).with_children(|r| {
                r.spawn((Node { height: k.px(px * 1.2), align_items: AlignItems::Center, flex_shrink: 0.0, ..default() }, FocusPolicy::Pass)).with_children(|i| k.icon(i, "f_star", 13.0, look::WEB));
                spans(k, r, words, px, ink, width - 25.0);
            });
            continue;
        }
        spans(k, p, line, px, ink, width);
    }
}

// ---------- what moves, and what the buttons do ----------

/// The size of the campaign's map, in the world's own measure.
fn map_size(game: &Game) -> Option<Vec2> {
    let c = &game.campaign.data.campaigns[game.campaign.state.campaign];
    let m = game.campaign.data.maps.get(c.map?)?;
    Some(Vec2::new(f32::from_bits(m.width_bits), f32::from_bits(m.height_bits)))
}

/// The small world map: the camera's view on it, and the pointer that moves it.
#[allow(deprecated, clippy::type_complexity)]
fn live_world(
    mut front: ResMut<Front>,
    windows: Query<&Window, With<PrimaryWindow>>,
    cameras: Query<(&Camera, &GlobalTransform), With<MapCamera>>,
    maps: Query<(&Interaction, &ComputedNode, &UiGlobalTransform), With<WorldPicture>>,
    mut lines: Query<(&ViewLine, &mut Node, &mut UiTransform)>,
) {
    let (Ok((held, node, tf)), Ok(window)) = (maps.single(), windows.single()) else { return };
    if node.is_empty() {
        return;
    }
    if *held == Interaction::Pressed
        && let Some(c) = window.physical_cursor_position()
    {
        let at = (c - (tf.translation - node.size() * 0.5)) / node.size();
        front.campaign.minimap_jump(at.x.clamp(0.0, 1.0), 1.0 - at.y.clamp(0.0, 1.0));
    }
    let Some(size) = front.campaign.game.as_ref().and_then(map_size) else { return };
    let Ok((camera, view)) = cameras.single() else { return };
    let paper = node.size() * node.inverse_scale_factor();
    let (w, h) = (window.width(), window.height());
    let corners: Vec<Vec2> = [(0.0, 0.0), (w, 0.0), (w, h), (0.0, h)]
        .into_iter()
        .filter_map(|(x, y)| {
            let ray = camera.viewport_to_world(view, Vec2::new(x, y)).ok()?;
            let t = (GROUND_HEIGHT - ray.origin.y) / ray.direction.y;
            let p = ray.origin + *ray.direction * t;
            // Kept on the paper, as the original's is.
            t.is_finite().then(|| Vec2::new((p.x / size.x).clamp(0.0, 1.0), 1.0 - (-p.z / size.y).clamp(0.0, 1.0)) * paper)
        })
        .collect();
    for (line, mut n, mut turn) in &mut lines {
        let (Some(a), Some(b)) = (corners.get(line.0), corners.get((line.0 + 1) % 4)) else { continue };
        let thick = match n.height {
            Val::Px(v) => v,
            _ => 1.0,
        };
        let (long, mid) = (a.distance(*b), (*a + *b) * 0.5);
        let (left, top, width) = (Val::Px(mid.x - long * 0.5), Val::Px(mid.y - thick * 0.5), Val::Px(long));
        if (n.left, n.top, n.width) != (left, top, width) {
            (n.left, n.top, n.width) = (left, top, width);
        }
        let want = Rot2::radians((b.y - a.y).atan2(b.x - a.x));
        if turn.rotation != want {
            turn.rotation = want;
        }
    }
}

type Boxes<'w, 's> = Query<'w, 's, (Entity, &'static GlobalZIndex, &'static InheritedVisibility), With<ModernUiBlocksWorld>>;

/// A box of the front end, a message or the saved games, lies over everything here.
fn under_a_box(pieces: &MapPieces, boxes: &Boxes) -> bool {
    boxes.iter().any(|(e, z, seen)| z.0 >= 100 && seen.get() && !pieces.roots.iter().any(|r| r.0 == Some(e)))
}

#[allow(deprecated)]
fn act(mut front: ResMut<Front>, mut state: ResMut<ModernUiState>, pieces: Res<MapPieces>, boxes: Boxes, buttons: Query<(&Interaction, &MapAction), Changed<Interaction>>) {
    let front = &mut *front;
    if !shown(front) || front.campaign.cover.pointer.is_none() || front.message_box().is_some() || under_a_box(&pieces, &boxes) {
        return;
    }
    let paneled = matches!(front.campaign.iface.dialog, Some(Dialog::Purchase | Dialog::History));
    let mut given = None;
    for (at, action) in &buttons {
        if *at == Interaction::Pressed {
            given = Some(action.clone());
        }
    }
    // A click beside an open panel puts it away; the map answers the next one.
    if given.is_none() && paneled && front.pointer.left_pressed && front.campaign.cover.pointer == Some(false) {
        front.queued_commands.push("Close".into());
        return;
    }
    let Some(given) = given else { return };
    play_ui_sound(front, if matches!(given, MapAction::MoreHelp | MapAction::Politics) { UI_SFX_TOGGLE } else { UI_SFX_BUTTON });
    let away = |front: &mut Front| {
        if paneled {
            front.queued_commands.push("Close".into());
        }
    };
    match given {
        MapAction::Order(c) => {
            away(front);
            front.queued_commands.push(c);
        }
        MapAction::Command(c) => front.queued_commands.push(c),
        MapAction::Politics => {
            away(front);
            // The original's button turns itself; it is not pressed here.
            front.ui.with_widget(&format!("{}/MetaGameButtonPolitics", BUTTONS.trim_start_matches("Root/")), |w| w.flags ^= widget_flag::SELECTED);
            front.queued_commands.push("PoliticsDisplayToggle".into());
        }
        MapAction::Upgrades(on) => {
            away(front);
            front.campaign.cover.upgrades = on;
        }
        MapAction::Upgrade(c) => {
            front.campaign.cover.upgrades = false;
            front.queued_commands.push(c);
        }
        MapAction::Army(id) => {
            if let Some(g) = front.campaign.game.as_mut() {
                g.targeting = None;
                g.selected_territory = None;
                g.selected_army = Some(ArmyId(id));
            }
        }
        MapAction::MoreHelp => {
            front.ui.with_widget(&format!("{HELP}/MetaGameButtonHelpPopupToggle"), |w| w.flags ^= widget_flag::SELECTED);
        }
        MapAction::Options => {
            state.settings_tab = SettingsTab::WorldWarII;
            state.settings_open = true;
        }
    }
}

#[derive(Component)]
struct HintCard;

/// The card beside the pointer that explains what is under it.
#[allow(deprecated, clippy::type_complexity, clippy::too_many_arguments)]
fn hints(
    mut commands: Commands,
    mut card: Local<Option<(Entity, Hint, u32)>>,
    (fonts, art): (Option<Res<ModernFonts>>, Option<Res<FieldArt>>),
    ui_scale: Res<UiScale>,
    windows: Query<&Window, With<PrimaryWindow>>,
    all: Query<(&Interaction, &Hint, &ComputedNode, &InheritedVisibility)>,
    mut cards: Query<&mut Node, With<HintCard>>,
    (pieces, boxes): (Res<MapPieces>, Boxes),
) {
    let (Some(fonts), Some(art), Ok(window)) = (fonts, art, windows.single()) else { return };
    // The smallest thing under the pointer is the one meant.
    let covered = under_a_box(&pieces, &boxes);
    let under = all
        .iter()
        .filter(|(at, hint, _, seen)| !covered && **at != Interaction::None && seen.get() && (!hint.title.is_empty() || !hint.body.is_empty()))
        .min_by(|a, b| (a.2.size().x * a.2.size().y).total_cmp(&(b.2.size().x * b.2.size().y)))
        .map(|x| x.1.clone());
    let (Some(hint), Some(at)) = (under, window.physical_cursor_position()) else {
        if let Some((old, ..)) = card.take() {
            commands.entity(old).despawn();
        }
        return;
    };
    let scale = ui_scale.0.max(0.25);
    let size = Vec2::new(window.width().max(1.0), window.height().max(1.0)) / scale;
    let k = Kit::new(size, scale, &fonts, &art);
    let at = at / (window.scale_factor().max(0.25) * scale);
    let f = |v: f32| k.s.f(v);
    // It grows away from the nearer sides, and never lies over the orders it explains.
    let (left, right) = if at.x < size.x * 0.5 { (Val::Px((at.x - f(40.0)).max(f(EDGE))), Val::Auto) } else { (Val::Auto, Val::Px((size.x - at.x - f(40.0)).max(f(EDGE)))) };
    let from_floor = size.y - at.y;
    let on_plates = from_floor < f(EDGE + PLATE_H);
    let (top, bottom) = if at.y < size.y * 0.42 {
        (Val::Px(at.y + f(30.0)), Val::Auto)
    } else if from_floor < f(248.0) && at.x > size.x - f(EDGE + RIGHT_W) {
        (Val::Auto, Val::Px(f(256.0)))
    } else if on_plates {
        (Val::Auto, Val::Px(f(EDGE + PLATE_H + 10.0)))
    } else {
        (Val::Auto, Val::Px(from_floor + f(22.0)))
    };
    if let Some((old, had, s)) = &*card {
        if *had == hint && *s == k.s.0.to_bits() {
            if let Ok(mut n) = cards.get_mut(*old)
                && (n.left, n.right, n.top, n.bottom) != (left, right, top, bottom)
            {
                (n.left, n.right, n.top, n.bottom) = (left, right, top, bottom);
            }
            return;
        }
        commands.entity(*old).despawn();
    }
    let e = commands
        .spawn((
            Node { position_type: PositionType::Absolute, left, right, top, bottom, padding: UiRect::axes(k.px(17.0), k.px(12.0)), border_radius: BorderRadius::all(k.px(3.0)), ..k.column(5.0) },
            BackgroundColor(look::GROUND),
            BoxShadow::new(look::shade(0.5), Val::Px(0.0), k.px(6.0), Val::Px(0.0), k.px(18.0)),
            Outline { width: Val::Px(1.0), offset: Val::Px(0.0), color: look::HAIR },
            GlobalZIndex(125),
            FocusPolicy::Pass,
            HintCard,
        ))
        .with_children(|c| {
            if !hint.title.is_empty() {
                c.spawn((k.row(12.0), FocusPolicy::Pass)).with_children(|r| {
                    k.say(r, plain(&hint.title), k.disp(20.0), look::LINEN);
                    if !hint.key.is_empty() {
                        k.say(r, hint.key.clone(), k.bold(16.0), look::KEY);
                    }
                });
            }
            if !hint.body.is_empty() {
                rich(&k, c, &hint.body, 17.5, PALE, HINT_W);
            }
        })
        .id();
    *card = Some((e, hint, k.s.0.to_bits()));
}

pub fn plugin(app: &mut App) {
    app.init_resource::<MapPieces>()
        .add_systems(Update, cover.after(update_pointer_isolation).before(crate::ui::front::frame))
        .add_systems(Update, (act, sync, live_world, hints).chain().after(crate::ui::front::frame).before(motion::take_over));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_round_is_a_month() {
        assert_eq!(month(11, 1941), "December 1941");
        assert_eq!(month(12, 1941), "January 1942");
        assert_eq!(month(11 + 25, 1941), "January 1944");
    }

    #[test]
    fn armies_and_divisions_get_their_signs() {
        for (ids, want) in [
            ("mg_rus_capital", "s_hq"),
            ("mg_rus_army_infantry_air", "s_rifle"),
            ("mg_ger_army_mobile", "s_half"),
            ("mg_usa_army_armor_air", "s_medium"),
            ("mg_gbr_army_defensive", "s_gun"),
            ("mg_usa_phillipine_garrison", "s_gun"),
            ("mg_usa_china", "s_rifle"),
            ("rus_division_air", "s_para"),
        ] {
            assert_eq!(army_sign(ids), want, "{ids}");
        }
    }

    #[test]
    fn a_line_with_a_tab_is_a_label_and_a_value() {
        assert_eq!(tabbed("Cost<SetX=140>20"), Some(("Cost", "20")));
        assert_eq!(tabbed("No tab here"), None);
    }

    #[test]
    fn messages_name_the_nations_as_the_page_does() {
        let r = |w| renamed(w, "Russia", "Soviet Union");
        assert_eq!(r("Russia purchased Entrenchment"), "Soviet Union purchased Entrenchment");
        assert_eq!(r("Germany moves into Russia"), "Germany moves into Russia");
        assert_eq!(r("Germany captures the capital of Russia"), "Germany captures the capital of Soviet Union");
        assert_eq!(r("Russian winter"), "Russian winter");
    }

    #[test]
    fn an_order_shows_the_key_that_gives_it() {
        let keys = metagame_hotkeys("map esc MetaGame OpenMetaGameMenuDialog\nmap a MetaGame MGCommand attack\n");
        assert_eq!(key(&keys, "MGCommand attack"), "A");
        assert_eq!(key(&keys, "OpenMetaGameMenuDialog"), "Esc");
        assert_eq!(key(&keys, "Purchase"), "");
    }
}
