//! The battle screen in the OpenAllies look, laid out as the original's:
//! experience, control groups and special operations top left, the map with its
//! four corner buttons bottom left, resources over the selection bottom middle,
//! four panels over the 4 x 3 orders bottom right.
//!
//! Only drawing lives here. What a button does, and every value that moves,
//! stays with the parent module.
use super::super::look::{self, FieldArt, Scale};
use super::*;
use bevy::text::{LineBreak, Underline};

pub(super) const EDGE: f32 = 12.0;
pub(super) const MAP: f32 = 268.0;
pub(super) const RIGHT_W: f32 = 332.0;
pub(super) const MID_W: f32 = 880.0;
pub(super) const MID_H: f32 = 168.0;
/// Where the strip over the bottom panels stands, and what floats over that.
pub(super) const STRIP: f32 = 184.0;
pub(super) const OVER: f32 = 238.0;

/// Words that change without a new layout.
#[derive(Component, Clone, Copy, Debug)]
pub enum LiveFigure {
    Experience,
    Resource(usize),
    MoneyRate,
    Clock,
    State,
    Health,
    Morale,
    AbilityWait(usize),
    Preview(usize),
    Counter,
    Banner,
    Chat,
    ChatScope,
}

/// Bars that change without a new layout.
#[derive(Component, Clone, Copy, Debug)]
pub enum LiveStrip {
    Experience,
    ControlGroup(usize),
    AbilityCharge(usize),
    Health,
    Morale,
    Man(usize),
    Attached(usize),
    Coming(usize),
    Making,
    CardLead(usize),
    CardMan(usize, usize),
    CardMorale(usize),
    Fixed,
}

/// Pieces that come and go without a new layout.
#[derive(Component, Clone, Copy, Debug)]
pub enum LivePiece {
    Preview,
    Counter,
    Banner,
}

#[derive(Component, Clone, Copy, Debug)]
pub struct PreviewCell(usize);

pub(super) struct Hud<'a> {
    pub s: Scale,
    pub window: Vec2,
    pub fonts: &'a ModernFonts,
    pub art: &'a FieldArt,
    pub crests: &'a ModernArt,
    pub b: &'a Battle,
    pub front: &'a Front,
    pub draw: &'a UiDraw,
    pub panel: Option<Panel>,
    pub econ: &'a EconomyReadout,
    pub groups_open: bool,
    pub abilities_open: bool,
    pub chat_open: bool,
    pub idle_trucks: usize,
    pub idle_regs: usize,
    pub action_slots: &'a [Option<ModernActionSlot>],
    pub action_handles: &'a [Option<Handle<Image>>],
    pub ability_handles: &'a [Option<Handle<Image>>],
    pub member_handles: &'a [Option<Handle<Image>>],
    pub hq_handles: &'a [Option<Handle<Image>>],
    pub queue_handles: &'a [Option<Handle<Image>>],
    pub stat_handles: &'a [Option<Handle<Image>>],
    pub mini_handles: &'a [Option<Handle<Image>>],
    pub prop_handles: &'a [Option<Handle<Image>>],
    /// Newest first, only those still fresh.
    pub messages: &'a [u32],
    /// When each report came, on the battle's clock; none for those a loaded
    /// game brought along.
    pub times: &'a [(u32, Option<u32>)],
    /// The technology panel's lists, the place and the technology chosen.
    pub techs: &'a [side::TechGroup],
    pub tech: (usize, usize),
    pub tech_handles: &'a [Option<Handle<Image>>],
}

/// The scale and the map's side in interface pixels.
pub(super) fn map_side(s: Scale) -> f32 {
    s.f(MAP) * std::f32::consts::FRAC_1_SQRT_2
}

/// A living unit's kind in the game data and its owner.
fn unit_def(b: &Battle, unit: Unit) -> Option<(&aa_play::data::Def, Option<aa_play::KingdomId>)> {
    let w = &b.world;
    let (def, kingdom) = match unit {
        Unit::Org(o) => w.orgs.get(o as usize).filter(|x| x.alive).map(|x| (x.def, Some(x.kingdom)))?,
        Unit::Actor(a) => w.actor(a).filter(|x| x.alive).map(|x| (x.def, x.kingdom))?,
    };
    Some((w.data.def(def), kingdom))
}

/// What stands for a unit on a flag: its silhouette and its owner's colour.
pub(crate) fn unit_look(b: &Battle, unit: Unit) -> Option<(&'static str, Color)> {
    let w = &b.world;
    let (d, kingdom) = unit_def(b, unit)?;
    let hq = matches!(unit, Unit::Actor(a) if aa_play::production::hq_org(w, a).is_some()) || d.id.contains("corps") || d.id.contains("_hq");
    let kind = if hq { "s_hq" } else { look::silhouette(d.icon.as_deref().unwrap_or(&d.id)) };
    let color = kingdom.and_then(|k| w.kingdoms.iter().find(|x| x.id == k)).map_or(look::OFF, |k| look::rgb(k.color));
    Some((kind, color))
}

fn unit_health(b: &Battle, unit: Unit) -> Option<f32> {
    let w = &b.world;
    match unit {
        Unit::Org(o) => {
            let org = w.orgs.get(o as usize).filter(|x| x.alive)?;
            let (mut sum, mut n) = (0.0, 0.0f32);
            for a in org.members.iter().filter_map(|&m| w.actor(m)).filter(|a| a.alive && !a.removed) {
                sum += (a.health / w.data.def(a.def).health.max(1.0)).clamp(0.0, 1.0);
                n += 1.0;
            }
            Some(sum / n.max(1.0))
        }
        Unit::Actor(a) => {
            let a = w.actor(a).filter(|x| x.alive)?;
            Some((a.health / w.data.def(a.def).health.max(1.0)).clamp(0.0, 1.0))
        }
    }
}

fn group_health(b: &Battle, members: &[Unit]) -> f32 {
    let (mut sum, mut n) = (0.0, 0.0f32);
    for h in members.iter().filter_map(|&u| unit_health(b, u)) {
        sum += h;
        n += 1.0;
    }
    if n > 0.0 { sum / n } else { 0.0 }
}

/// A name without the words that say only what sort of thing it is.
fn plain_name(name: &str) -> String {
    let out: Vec<&str> = name.split_whitespace().filter(|w| !matches!(*w, "Regiment" | "Division" | "HQ" | "Headquarters" | "Company")).collect();
    if out.is_empty() { name.to_string() } else { out.join(" ") }
}

/// "Behavior<setx=100>Aggressive" as "Behavior: Aggressive", without empty lines.
fn formation_words(tip: &str) -> String {
    let line = |l: &str| match l.split_once("<setx=").and_then(|(a, b)| Some((a, b.split_once('>')?.1))) {
        Some((what, how)) => format!("{what}: {how}"),
        None => l.to_string(),
    };
    tip.split('\n').filter(|l| !l.is_empty()).map(line).collect::<Vec<_>>().join("\n")
}

/// A name for the head of the panel: "Regiment" goes before anything else does.
fn title_for(name: &str, room: usize) -> String {
    let short = name.split_whitespace().filter(|w| !matches!(*w, "Regiment" | "Division")).collect::<Vec<_>>().join(" ");
    let fits = |n: &str| !n.is_empty() && n.chars().count() <= room;
    if fits(name) { name.to_string() } else if fits(&short) { short } else { name_for(name, room) }
}

/// The longest form of a name that fits `room` letters.
fn name_for(name: &str, room: usize) -> String {
    let fits = |n: &String| n.chars().count() <= room;
    Some(name.to_string()).filter(fits).or_else(|| Some(plain_name(name)).filter(fits)).unwrap_or_else(|| shortened(name, room.max(14)))
}

/// Long unit names, short enough for an order cell.
fn short_name(name: &str) -> String {
    shortened(name, 14)
}

fn shortened(name: &str, most: usize) -> String {
    let full = plain_name(name);
    if full.chars().count() <= 10 {
        return full;
    }
    let mut t = full
        .replace("Mechanized", "Mech.")
        .replace("Artillery", "Art.")
        .replace("Anti-Tank", "AT")
        .replace("Anti-Aircraft", "AA")
        .replace("Antitank", "AT")
        .replace("Paratroopers", "Paras")
        .replace("Paratrooper", "Para");
    if t.chars().count() > 12 {
        t = t.replace("Infantry", "Inf.").replace("Engineers", "Eng.").replace("Engineer", "Eng.");
    }
    if t.chars().count() > most {
        t = t.chars().take(most - 1).collect::<String>().trim_end().to_string() + ".";
    }
    t
}

/// The building a deploy command goes to, and what it makes there.
fn made_by(command: &str) -> Option<(Option<aa_play::world::ActorId>, aa_play::DefId)> {
    let mut words = command.strip_prefix("AAPlay ")?.split_whitespace();
    match words.next()? {
        "recruit" | "recruit_at" => {
            let at = words.next()?.parse().ok()?;
            Some((Some(at), words.next()?.parse().ok()?))
        }
        "construct" => Some((None, words.next()?.parse().ok()?)),
        _ => None,
    }
}

pub(super) fn message_look(kind: &str) -> (&'static str, Color, Color) {
    let k = kind.to_ascii_uppercase();
    let pale = Color::srgb_u8(0xDD, 0xD3, 0xBF);
    let alarm = Color::srgb_u8(0xFF, 0xDC, 0xCD);
    if k.contains("DESTROYED") || k.contains("KILLED") {
        ("c_nocrate", look::BAD, alarm)
    } else if k.contains("BUILDING_NEGATIVE") || k.contains("ERROR") {
        ("c_house", look::BAD, alarm)
    } else if k.contains("NEGATIVE") || k.contains("ROUTED") || k.contains("WARNING") {
        ("c_helmet", look::WARN, alarm)
    } else if k.contains("RESEARCH") {
        ("c_research", look::WEB, pale)
    } else if k.contains("CAPTURED") {
        ("c_rally", look::WEB, pale)
    } else if k.contains("BUILDING") {
        ("c_house", look::WEB, pale)
    } else if k.contains("COMPANY") || k.contains("REGIMENT") {
        ("c_helmet", look::WEB, pale)
    } else if k.contains("QUEST") {
        ("f_objectives", look::WEB, pale)
    } else {
        ("c_rally", look::WEB, pale)
    }
}

impl Hud<'_> {
    fn unit(&self) -> Option<&ModernUnitSnapshot> {
        self.front.hud.as_ref().and_then(|h| h.modern_unit.as_ref())
    }

    /// The design's width of this window.
    fn wide(&self) -> f32 {
        self.window.x / self.s.0
    }

    fn mid(&self) -> (f32, f32) {
        let free = self.wide() - (EDGE + MAP + 10.0) - (EDGE + RIGHT_W + 10.0);
        let w = MID_W.min(free);
        let x = ((self.wide() - w) * 0.5).clamp(EDGE + MAP + 10.0, self.wide() - EDGE - RIGHT_W - 10.0 - w);
        (x, w)
    }

    fn at(&self, l: f32, t: f32, w: f32, h: f32) -> Node {
        let s = self.s;
        Node { position_type: PositionType::Absolute, left: s.px(l), top: s.px(t), width: s.px(w), height: s.px(h), ..default() }
    }

    pub(super) fn row(&self, gap: f32) -> Node {
        Node { flex_direction: FlexDirection::Row, align_items: AlignItems::Center, column_gap: self.s.px(gap), ..default() }
    }

    pub(super) fn say(&self, p: &mut ChildSpawnerCommands, t: impl Into<String>, font: TextFont, color: Color) -> Entity {
        let node = look::level();
        p.spawn((Text::new(t), font, TextColor(color), TextLayout::new(Justify::Left, LineBreak::NoWrap), node, bevy::ui::FocusPolicy::Pass)).id()
    }

    pub(super) fn text(&self, px: f32) -> TextFont {
        look::text(self.fonts, self.s, px)
    }

    pub(super) fn bold(&self, px: f32) -> TextFont {
        look::bold(self.fonts, self.s, px)
    }

    pub(super) fn disp(&self, px: f32) -> TextFont {
        look::disp(self.fonts, self.s, px)
    }

    pub(super) fn icon(&self, p: &mut ChildSpawnerCommands, name: &str, px: f32, color: Color) {
        p.spawn(look::icon(self.art, self.s, name, px, color));
    }

    /// A trough with its filling; the caller names what moves it.
    fn bar(&self, p: &mut ChildSpawnerCommands, node: Node, frac: f32, color: Color, live: LiveStrip) {
        p.spawn((node, BackgroundColor(look::TROUGH))).with_children(|t| {
            t.spawn((
                Node { width: Val::Percent(frac.clamp(0.0, 1.0) * 100.0), height: Val::Percent(100.0), ..default() },
                BackgroundColor(color),
                live,
            ));
        });
    }

    /// Everything, back to front.
    pub fn spawn(&self, commands: &mut Commands) -> (Entity, [Option<Entity>; 4]) {
        let mut frustum = [None; 4];
        let root = commands
            .spawn((
                Node { position_type: PositionType::Absolute, width: Val::Percent(100.0), height: Val::Percent(100.0), ..default() },
                GlobalZIndex(50),
                ModernHudRoot,
            ))
            .id();
        commands.entity(root).with_children(|p| {
            let s = self.s;
            p.spawn((
                Node { position_type: PositionType::Absolute, left: Val::Px(0.0), right: Val::Px(0.0), bottom: Val::Px(0.0), height: s.px(250.0), ..default() },
                BackgroundGradient::from(LinearGradient::to_bottom(vec![
                    ColorStop::auto(look::shade(0.0)),
                    ColorStop::auto(look::shade(0.34)),
                ])),
                bevy::ui::FocusPolicy::Pass,
            ));
            self.experience(p);
            self.control_groups(p);
            self.operations(p);
            self.feed(p);
            self.overlays(p);
            frustum = self.map(p);
            self.idle(p);
            self.resources(p);
            self.selection(p);
            self.menu_row(p);
            self.orders(p);
            if let Some(panel) = self.panel {
                self.side_panel(p, panel);
            }
            if self.chat_open {
                self.chat(p);
            }
        });
        (root, frustum)
    }

    // --- top left -----------------------------------------------------------

    fn experience(&self, p: &mut ChildSpawnerCommands) {
        let s = self.s;
        let (words, frac) = experience_readout(self.b);
        p.spawn((
            look::plate(s),
            Node { overflow: Overflow::clip(), ..self.at(EDGE, EDGE, 184.0, 44.0) },
            HudTooltipSource {
                title: "Command experience".into(),
                body: "You earn it in battle. It pays for special operations.".into(),
            },
        ))
        .with_children(|x| {
            x.spawn(Node { height: s.px(41.0), padding: UiRect::left(s.px(7.0)), ..self.row(7.0) }).with_children(|r| {
                self.icon(r, "c_exp", 31.0, Color::WHITE);
                let (now, most) = words.split_once('/').map_or((words.clone(), None), |(a, b)| (a.to_string(), Some(b.to_string())));
                let t = self.say(r, now, self.disp(24.0), look::LINEN);
                r.commands().entity(t).insert(LiveFigure::Experience);
                if let Some(most) = most {
                    self.say(r, format!("/ {most}"), self.disp(19.0), look::DIM);
                }
            });
            x.spawn((
                Node { position_type: PositionType::Absolute, left: Val::Px(0.0), bottom: Val::Px(0.0), height: s.px(3.0), width: Val::Percent(frac * 100.0), ..default() },
                BackgroundColor(look::WEB),
                LiveStrip::Experience,
            ));
        });
    }

    fn corner(&self, p: &mut ChildSpawnerCommands, node: Node, icon: (&str, f32), on: bool, action: HudButtonAction, title: &str, body: &str) {
        p.spawn((look::plate(self.s), node)).with_children(|x| {
            x.spawn((
                look::lamp(self.art, on),
                Node { width: self.s.px(44.0), height: self.s.px(44.0), align_items: AlignItems::Center, justify_content: JustifyContent::Center, ..default() },
                action,
                HudTooltipSource { title: title.into(), body: body.into() },
            ))
            .with_children(|b| self.icon(b, icon.0, icon.1, look::LINEN));
        });
    }

    fn control_groups(&self, p: &mut ChildSpawnerCommands) {
        let s = self.s;
        self.corner(
            p,
            self.at(202.0, EDGE, 44.0, 44.0),
            ("f_men", 24.0),
            self.groups_open,
            HudButtonAction::FrontCommand("ShowFloater 1".into()),
            "Control groups",
            "Show or hide your control groups.",
        );
        if !self.groups_open {
            return;
        }
        let groups = self.front.hud.as_ref().map(|h| h.groups()).unwrap_or(&[]);
        p.spawn((look::plate(s), Node { flex_direction: FlexDirection::Row, ..self.at(252.0, EDGE, 610.0, 44.0) })).with_children(|bar| {
            for i in 0..10usize {
                let members = groups.get(i).map(Vec::as_slice).unwrap_or(&[]);
                let on = !members.is_empty() && !self.b.selection.is_empty() && members.iter().all(|u| self.b.selection.contains(u));
                let key = if i == 9 { 0 } else { i + 1 };
                let first = members.iter().find_map(|&u| unit_look(self.b, u));
                bar.spawn((
                    look::lamp(self.art, on),
                    Node { width: s.px(61.0), height: s.px(44.0), align_items: AlignItems::Center, justify_content: JustifyContent::Center, ..default() },
                    HudButtonAction::GameAction(GameAction::SelectGroup(i)),
                    HudTooltipSource {
                        title: format!("Control group {}", i + 1),
                        body: match members.len() {
                            0 => format!("Empty. Ctrl+{key} saves your selection here."),
                            1 => format!("1 unit. Press {key} to select it."),
                            n => format!("{n} units. Press {key} to select them."),
                        },
                    },
                ))
                .with_children(|g| {
                    let Some((kind, cloth)) = first else {
                        self.say(g, format!("{}", i + 1), self.bold(17.0), Color::srgb_u8(0x8D, 0x82, 0x6F));
                        return;
                    };
                    look::flag(g, self.art, s, 38.0, kind, cloth, UiRect::new(s.px(13.0), Val::Px(0.0), Val::Px(0.0), s.px(3.0)));
                    let n = self.say(g, format!("{}", i + 1), self.bold(16.0), look::LINEN);
                    g.commands().entity(n).insert((
                        Node { position_type: PositionType::Absolute, left: s.px(6.0), top: s.px(3.0), ..default() },
                        TextShadow { offset: Vec2::splat(1.0), color: Color::srgba(0.08, 0.065, 0.05, 0.95) },
                    ));
                    let hp = group_health(self.b, members);
                    self.bar(
                        g,
                        Node { position_type: PositionType::Absolute, left: s.px(6.0), right: s.px(6.0), bottom: s.px(3.0), height: s.px(4.0), ..default() },
                        hp,
                        look::health(hp),
                        LiveStrip::ControlGroup(i),
                    );
                });
            }
        });
    }

    fn operations(&self, p: &mut ChildSpawnerCommands) {
        let s = self.s;
        let Some(hud) = &self.front.hud else { return };
        let ops = hud.abilities();
        if ops.is_empty() {
            return;
        }
        let ops = &ops[..ops.len().min(5)];
        p.spawn((
            look::plate(s),
            Node { position_type: PositionType::Absolute, left: s.px(EDGE), top: s.px(64.0), width: s.px(84.0), flex_direction: FlexDirection::Column, ..default() },
        ))
        .with_children(|col| {
            col.spawn((
                look::lamp(self.art, false),
                Node { width: s.px(84.0), height: s.px(38.0), align_items: AlignItems::Center, justify_content: JustifyContent::Center, ..default() },
                HudButtonAction::FrontCommand("ShowFloater 2".into()),
                HudTooltipSource { title: "Special operations".into(), body: "Show or hide your general's special operations.".into() },
            ))
            .with_children(|b| self.icon(b, "f_star", 23.0, look::WEB));
            if !self.abilities_open {
                return;
            }
            for (i, op) in ops.iter().enumerate() {
                let waiting = op.remaining > 0.1;
                let (title, body) = hud.ability_tips().get(i).cloned().unwrap_or_else(|| (self.front.ui.strings.resolve(&op.name), String::new()));
                col.spawn((
                    look::lamp(self.art, false),
                    Node { width: s.px(84.0), height: s.px(70.0), flex_direction: FlexDirection::Column, align_items: AlignItems::Center, justify_content: JustifyContent::Center, row_gap: s.px(4.0), ..default() },
                    HudButtonAction::AbilitySlot { index: op.index },
                    HudTooltipSource { title: format!("{}  Ctrl+F{}", theme::strip_legacy_markup(&title), i + 1), body },
                ))
                .with_children(|c| {
                    c.spawn((
                        Node { position_type: PositionType::Absolute, left: Val::Px(0.0), right: Val::Px(0.0), top: Val::Px(0.0), height: Val::Px(1.0), ..default() },
                        BackgroundColor(look::light(0.09)),
                    ));
                    let ours = op.icon.as_deref().and_then(look::op_picture);
                    let theirs = self.ability_handles.get(i).cloned().flatten();
                    c.spawn(Node { width: s.px(68.0), height: s.px(43.5), flex_shrink: 0.0, justify_content: JustifyContent::Center, ..default() }).with_children(|pic| {
                        match (ours, theirs) {
                            (Some(n), _) => {
                                let img = if op.usable { self.art.get(n) } else { self.art.off(n) };
                                pic.spawn(look::picture(img, Val::Percent(100.0), Val::Percent(100.0), Color::WHITE));
                            }
                            (None, Some(img)) => {
                                let c = if op.usable { Color::WHITE } else { Color::srgb(0.45, 0.45, 0.45) };
                                pic.spawn(look::picture(img, s.px(43.5), Val::Percent(100.0), c));
                            }
                            _ => self.icon(pic, "f_star", 38.0, look::OFF),
                        }
                        if waiting {
                            let ready = if op.recharge > 0.0 { 1.0 - op.remaining / op.recharge } else { 1.0 };
                            pic.spawn((
                                Node { position_type: PositionType::Absolute, left: Val::Px(0.0), right: Val::Px(0.0), bottom: Val::Px(0.0), height: s.px(5.0), ..default() },
                                BackgroundColor(look::SOOT),
                            ))
                            .with_children(|t| {
                                t.spawn((
                                    Node { width: Val::Percent(ready.clamp(0.0, 1.0) * 100.0), height: Val::Percent(100.0), ..default() },
                                    BackgroundColor(look::WEB),
                                    LiveStrip::AbilityCharge(i),
                                ));
                            });
                        }
                    });
                    if waiting {
                        let t = self.say(c, look::wait(op.remaining), self.text(17.0), look::DIM);
                        c.commands().entity(t).insert(LiveFigure::AbilityWait(i));
                    } else {
                        let c_ = if op.affordable { look::LINEN } else { look::OFF };
                        self.say(c, format!("{:.0}", op.cost), self.text(17.0), c_);
                    }
                });
            }
        });
    }

    /// New reports, beside the operations. They leave after a while; the log keeps them.
    fn feed(&self, p: &mut ChildSpawnerCommands) {
        let s = self.s;
        p.spawn(Node {
            position_type: PositionType::Absolute,
            left: s.px(108.0),
            top: s.px(66.0),
            flex_direction: FlexDirection::Column,
            align_items: AlignItems::FlexStart,
            row_gap: s.px(6.0),
            ..default()
        })
        .with_children(|col| {
            for m in self.messages.iter().filter_map(|id| self.front.ui.messages.messages.iter().find(|m| m.id == *id)) {
                let words = sides_in_words(&m.text, self.b, self.front);
                let (icon, tint, ink) = message_look(&m.kind);
                let mut e = col.spawn((
                    Node { padding: UiRect::new(s.px(12.0), s.px(16.0), s.px(6.0), s.px(6.0)), border_radius: BorderRadius::all(s.px(3.0)), max_width: s.px(620.0), ..self.row(10.0) },
                    BackgroundColor(look::shade(0.88)),
                    Outline { width: Val::Px(1.0), offset: Val::Px(0.0), color: look::light(0.07) },
                    ModernUiBlocksWorld,
                ));
                if let Some((x, y)) = m.location {
                    e.insert((
                        theme::interactive_btn(),
                        HudButtonAction::GameAction(GameAction::LookAt(Vec2::new(x, y))),
                        HudTooltipSource { title: String::new(), body: "Click to look there.".into() },
                    ));
                }
                e.with_children(|r| {
                    self.icon(r, icon, 23.0, tint);
                    r.spawn((Text::new(words), self.bold(18.5), TextColor(ink), bevy::ui::FocusPolicy::Pass));
                });
            }
        });
    }

    /// A mission's countdown and its announcements, top middle.
    fn overlays(&self, p: &mut ChildSpawnerCommands) {
        let s = self.s;
        let middle = |top: f32| Node {
            position_type: PositionType::Absolute,
            left: Val::Px(0.0),
            right: Val::Px(0.0),
            top: s.px(top),
            justify_content: JustifyContent::Center,
            ..default()
        };
        p.spawn(middle(EDGE)).with_children(|r| {
            r.spawn((
                Node { display: Display::None, padding: UiRect::axes(s.px(20.0), s.px(7.0)), border_radius: BorderRadius::all(s.px(3.0)), ..default() },
                BackgroundColor(look::GROUND),
                Outline { width: Val::Px(1.0), offset: Val::Px(0.0), color: look::HAIR },
                LivePiece::Counter,
            ))
            .with_children(|c| {
                c.spawn((Text::new("0:00:00"), self.disp(26.0), TextColor(look::LINEN), LiveFigure::Counter));
            });
        });
        p.spawn(middle(150.0)).with_children(|r| {
            r.spawn((
                Node { display: Display::None, max_width: s.px(900.0), padding: UiRect::axes(s.px(34.0), s.px(12.0)), border_radius: BorderRadius::all(s.px(3.0)), ..default() },
                BackgroundColor(look::GROUND),
                LivePiece::Banner,
            ))
            .with_children(|c| {
                c.spawn((
                    Text::new(""),
                    self.disp(26.0),
                    TextLayout::new(Justify::Center, LineBreak::WordBoundary),
                    TextColor(look::LINEN),
                    TextShadow { offset: Vec2::splat(1.0), color: Color::BLACK },
                    LiveFigure::Banner,
                ));
            });
        });
    }

    // --- bottom left --------------------------------------------------------

    fn map(&self, p: &mut ChildSpawnerCommands) -> [Option<Entity>; 4] {
        let s = self.s;
        let mut frustum = [None; 4];
        let side = map_side(s);
        p.spawn(Node { position_type: PositionType::Absolute, left: s.px(EDGE), bottom: s.px(EDGE), width: s.px(MAP), height: s.px(MAP), ..default() }).with_children(|m| {
            let off = (s.f(MAP) - side) * 0.5;
            m.spawn((
                Node { position_type: PositionType::Absolute, left: Val::Px(off), top: Val::Px(off), width: Val::Px(side), height: Val::Px(side), overflow: Overflow::clip(), ..default() },
                BackgroundColor(look::SOOT),
                UiTransform::from_rotation(Rot2::degrees(MINIMAP_DIAMOND_ROTATION_DEG)),
                BoxShadow::new(look::shade(0.6), Val::Px(0.0), Val::Px(0.0), s.px(2.0), s.px(20.0)),
                Outline { width: s.px(2.0), offset: Val::Px(0.0), color: Color::srgb_u8(0x4A, 0x40, 0x32) },
                ModernMinimapInteractive,
                ModernUiBlocksWorld,
            ))
            .with_children(|map| {
                if let Some(img) = &self.draw.minimap_image {
                    map.spawn((ImageNode::new(img.clone()), Node { width: Val::Percent(100.0), height: Val::Percent(100.0), ..default() }));
                }
                for slot in &mut frustum {
                    *slot = Some(
                        map.spawn((
                            Node { position_type: PositionType::Absolute, width: Val::Px(1.0), height: s.px(2.0), ..default() },
                            BackgroundColor(Color::srgb_u8(0xFF, 0xF6, 0xE2)),
                            Visibility::Hidden,
                        ))
                        .id(),
                    );
                }
            });
            let far = MAP - 44.0;
            let supply = self.front.ui.uvars.get_bool("ViewShowZoneFriendlySupply");
            let cmd = |c: &str| HudButtonAction::FrontCommand(c.into());
            self.corner(m, self.at(0.0, 0.0, 44.0, 44.0), ("f_supply", 25.0), supply, cmd("ToggleShowZoneSupply"), "Supply zones  Ctrl+S", "Show or hide the borders of your supply zones.");
            self.corner(m, self.at(far, 0.0, 44.0, 44.0), ("f_chat", 25.0), self.chat_open, cmd("ChatActivate"), "Chat  Enter", "Write to the other players.");
            self.corner(m, self.at(0.0, far, 44.0, 44.0), ("f_wrench", 25.0), false, cmd("OpenGameMenuDialog"), "Menu  Esc", "Save, load, change options or leave the battle.");
            self.corner(m, self.at(far, far, 44.0, 44.0), ("f_pause", 25.0), self.b.paused, cmd("GamePause"), "Pause", "Stop or continue the battle.");
        });
        frustum
    }

    fn idle(&self, p: &mut ChildSpawnerCommands) {
        let s = self.s;
        let (regiments, trucks) = visible_idle_buttons(self.idle_regs, self.idle_trucks);
        if !regiments && !trucks {
            return;
        }
        p.spawn(Node { position_type: PositionType::Absolute, left: s.px(EDGE), bottom: s.px(EDGE + MAP + 10.0), ..self.row(8.0) }).with_children(|r| {
            let mut one = |icon: &str, n: usize, kind: u8, title: &str, body: &str| {
                r.spawn((look::plate(s), Node { ..default() })).with_children(|x| {
                    x.spawn((look::lamp(self.art, false), Node { height: s.px(44.0), ..default() }, HudButtonAction::GameAction(GameAction::CycleIdle(kind.into())), HudTooltipSource { title: title.into(), body: body.into() }))
                        .with_children(|b| {
                            b.spawn((Node { margin: UiRect::new(s.px(11.0), s.px(14.0), Val::Px(0.0), Val::Px(0.0)), ..self.row(9.0) }, bevy::ui::FocusPolicy::Pass)).with_children(|c| {
                                self.icon(c, icon, 29.0, Color::WHITE);
                                self.say(c, format!("{n}"), self.bold(18.0), look::LINEN);
                                self.say(c, "idle", self.text(18.0), look::LINEN);
                            });
                        });
                });
            };
            if regiments {
                one("c_helmet", self.idle_regs, 2, "Idle regiments  F6", "Select the next regiment with no orders.");
            }
            if trucks {
                one("c_pack", self.idle_trucks, 1, "Idle HQ trucks  F5", "Select the next headquarters truck that is not set up.");
            }
        });
    }

    // --- bottom middle ------------------------------------------------------

    fn resources(&self, p: &mut ChildSpawnerCommands) {
        let s = self.s;
        let (x, w) = self.mid();
        let k = w / MID_W;
        let e = self.econ;
        const KINDS: [(&str, f32, &str, &str); 5] = [
            ("c_money", 206.0, "Money", "What you have, and what you earn a minute."),
            ("c_ammo", 140.0, "Ammunition", "Made and used a minute. Below zero your men fight worse."),
            ("c_oil", 140.0, "Oil", "Made and used a minute. Below zero your vehicles slow down."),
            ("c_house", 150.0, "Buildings", "How many you have, and how many you may have."),
            ("c_helmet", 132.0, "Regiments", "How many you have, and how many your headquarters can lead."),
        ];
        // What an order under the pointer would cost: slides out over the strip.
        p.spawn((
            look::plate(s),
            LivePiece::Preview,
            Node {
                display: Display::None,
                position_type: PositionType::Absolute,
                left: s.px(x),
                bottom: s.px(STRIP + 48.0),
                width: s.px(w),
                height: s.px(36.0),
                align_items: AlignItems::Center,
                ..default()
            },
        ))
        .with_children(|r| {
            for (i, (icon, wide, ..)) in KINDS.iter().enumerate() {
                r.spawn((
                    Node { width: s.px(wide * k), padding: UiRect::left(s.px(if i > 0 { 10.0 } else { 18.0 })), ..self.row(9.0) },
                    Visibility::Hidden,
                    PreviewCell(i),
                ))
                .with_children(|c| {
                    self.icon(c, icon, 22.0, Color::WHITE);
                    c.spawn((Text::new(""), self.bold(19.0), TextColor(look::KEY), LiveFigure::Preview(i)));
                });
            }
        });
        p.spawn((look::plate(s), Node { position_type: PositionType::Absolute, left: s.px(x), bottom: s.px(STRIP), width: s.px(w), height: s.px(42.0), align_items: AlignItems::Center, ..default() })).with_children(|r| {
            for (i, (icon, wide, title, body)) in KINDS.iter().enumerate() {
                r.spawn((
                    theme::interactive_btn(),
                    HudTooltipSource { title: (*title).into(), body: (*body).into() },
                    Node { width: s.px(wide * k), height: Val::Percent(100.0), padding: UiRect::left(s.px(if i > 0 { 10.0 } else { 18.0 })), ..self.row(10.0) },
                ))
                .with_children(|c| {
                    self.icon(c, icon, 28.0, Color::WHITE);
                    let (words, ink) = resource(e, i);
                    let t = self.say(c, words, self.disp(if i > 2 { 21.0 } else { 24.0 }), ink);
                    c.commands().entity(t).insert(LiveFigure::Resource(i));
                    if i == 0 {
                        let t = self.say(c, format_signed_rate(e.money_inc), self.bold(18.0), look::GOOD);
                        c.commands().entity(t).insert(LiveFigure::MoneyRate);
                    }
                });
            }
            r.spawn((Node { ..self.row(9.0) }, theme::interactive_btn(), HudTooltipSource { title: String::new(), body: "How long this battle has lasted.".into() })).with_children(|c| {
                self.icon(c, "f_clock", 24.0, look::WEB);
                let secs = self.b.world.time.max(0.0) as u32;
                let t = self.say(c, format!("{:02}:{:02}", secs / 60, secs % 60), self.disp(21.0), look::LINEN);
                c.commands().entity(t).insert(LiveFigure::Clock);
            });
        });
    }

    fn selection(&self, p: &mut ChildSpawnerCommands) {
        let s = self.s;
        let (x, w) = self.mid();
        p.spawn((
            look::plate(s),
            Node { position_type: PositionType::Absolute, left: s.px(x), bottom: s.px(EDGE), width: s.px(w), height: s.px(MID_H), overflow: Overflow::clip(), ..default() },
        ))
        .with_children(|m| {
            let Some(u) = self.unit().filter(|_| !self.b.selection.is_empty()) else {
                self.nothing(m);
                return;
            };
            let formations = self.front.hud.as_ref().map(|h| h.modern_formations.as_slice()).unwrap_or(&[]);
            let edge = if formations.is_empty() { w - 14.0 } else { w - 84.0 };
            if u.is_group && !u.group_minis.is_empty() {
                self.group(m, u, edge);
            } else {
                match classify_selection_body(u, self.b.selection.len()) {
                    SelectionBodyKind::MultiSelection => self.several(m, edge),
                    kind => self.one(m, u, kind, edge),
                }
            }
            self.formations(m, formations);
        });
    }

    fn nothing(&self, m: &mut ChildSpawnerCommands) {
        let s = self.s;
        let nation = crate::ui::hud::local_nation(self.b).unwrap_or_default();
        m.spawn(Node { width: Val::Percent(100.0), height: Val::Percent(100.0), align_items: AlignItems::Center, justify_content: JustifyContent::Center, ..default() }).with_children(|c| {
            if nation.eq_ignore_ascii_case("RUS") {
                self.icon(c, "f_star", 92.0, Color::srgb_u8(0xA5, 0x34, 0x2B));
            } else {
                c.spawn(look::picture(self.crests.faction_crest(&nation), s.px(104.0), s.px(104.0), Color::WHITE.with_alpha(0.9)));
            }
        });
    }

    /// The name, whose it is, what it is doing, and its rank.
    fn title(&self, c: &mut ChildSpawnerCommands, u: &ModernUnitSnapshot, wide: f32) {
        let s = self.s;
        let (name, owner, ink) = resolve_unit_header(self.b, self.front, Some(u));
        let kingdom = self.b.selection.first().and_then(|&u| match u {
            Unit::Org(o) => self.b.world.orgs.get(o as usize).map(|x| x.kingdom),
            Unit::Actor(a) => self.b.world.actor(a).and_then(|x| x.kingdom),
        });
        let Telling { rank, hungry: oos, state: status, .. } = tell(self.b, Some(u));
        c.spawn(Node { height: s.px(34.0), width: Val::Percent(100.0), overflow: Overflow::clip_x(), ..self.row(12.0) }).with_children(|r| {
            // What it is doing and its rank keep their places beside a long name.
            let foreign = kingdom != Some(self.b.local);
            let rest = 150.0 + if foreign { owner.chars().count() as f32 * 9.5 + 12.0 } else { 0.0 };
            self.say(r, title_for(&name, ((wide - rest) / 13.0) as usize), self.disp(27.0), look::LINEN);
            if foreign {
                self.say(r, owner, self.bold(17.0), ink);
            }
            r.spawn(Node { flex_grow: 1.0, ..default() });
            let t = self.say(r, status, self.text(17.0), if oos { look::WARN } else { look::DIM });
            r.commands().entity(t).insert(LiveFigure::State);
            if matches!(self.b.selection.first(), Some(Unit::Org(_))) {
                r.spawn((theme::interactive_btn(), Node::default(), HudTooltipSource { title: format!("Rank {} of 4", rank + 1), body: "A regiment rises in rank as it fights.".into() }))
                    .with_children(|x| self.icon(x, ["c_rank1", "c_rank2", "c_rank3", "c_rank4"][usize::from(rank.min(3))], 31.0, Color::WHITE));
            }
        });
    }

    fn face(&self, m: &mut ChildSpawnerCommands) {
        let s = self.s;
        m.spawn((
            theme::interactive_btn(),
            Node { overflow: Overflow::clip(), align_items: AlignItems::Center, justify_content: JustifyContent::Center, ..self.at(12.0, 12.0, 144.0, 144.0) },
            BackgroundColor(Color::srgb_u8(0x10, 0x0E, 0x0B)),
            Outline { width: Val::Px(1.0), offset: Val::Px(0.0), color: look::light(0.16) },
            HudButtonAction::GameAction(GameAction::CenterOnSelection),
            HudTooltipSource { title: String::new(), body: "Click to look at it on the battlefield.".into() },
        ))
        .with_children(|f| {
            if let Some(img) = &self.draw.portrait {
                f.spawn(look::picture(img.clone(), Val::Percent(100.0), Val::Percent(100.0), Color::WHITE));
            } else if let Some((kind, cloth)) = self.b.selection.first().and_then(|&u| unit_look(self.b, u)) {
                look::flag(f, self.art, s, 112.0, kind, cloth, UiRect::default());
            }
        });
    }

    fn gauge(&self, c: &mut ChildSpawnerCommands, name: &str, frac: f32, color: Color, figure: LiveFigure, fill: LiveStrip) {
        let s = self.s;
        c.spawn(Node { width: Val::Percent(100.0), justify_content: JustifyContent::SpaceBetween, ..self.row(0.0) }).with_children(|r| {
            self.say(r, name, self.text(16.0), look::DIM);
            let t = self.say(r, format!("{:.0}", frac * 100.0), self.bold(16.0), look::LINEN);
            r.commands().entity(t).insert(figure);
        });
        self.bar(c, Node { width: Val::Percent(100.0), height: s.px(7.0), margin: UiRect::bottom(s.px(6.0)), ..default() }, frac, color, fill);
    }

    /// One regiment, headquarters or building.
    fn one(&self, m: &mut ChildSpawnerCommands, u: &ModernUnitSnapshot, kind: SelectionBodyKind, edge: f32) {
        let s = self.s;
        self.face(m);
        let side = 120.0;
        let left = 174.0;
        let wide = edge - side - 26.0 - left;
        m.spawn(Node { flex_direction: FlexDirection::Column, ..self.at(left, 12.0, wide, 146.0) }).with_children(|c| {
            self.title(c, u, wide);
            c.spawn(Node { width: Val::Percent(100.0), height: s.px(74.0), margin: UiRect::top(s.px(3.0)), ..default() }).with_children(|b| match kind {
                SelectionBodyKind::RegimentSquad => self.men(b, u, wide),
                SelectionBodyKind::DivisionHqGrid => self.attached(b, u, wide),
                SelectionBodyKind::BuildingQueue => self.queue(b, u, wide),
                _ => {}
            });
            self.facts(c, u);
        });
        let Telling { health: hp, morale, .. } = tell(self.b, Some(u));
        m.spawn(Node { flex_direction: FlexDirection::Column, align_items: AlignItems::Center, ..self.at(edge - side, 14.0, side, 146.0) }).with_children(|c| {
            if let Some((kind, cloth)) = self.b.selection.first().and_then(|&u| unit_look(self.b, u)) {
                look::flag(c, self.art, s, 96.0, kind, cloth, UiRect::bottom(s.px(8.0)));
            }
            self.gauge(c, "Health", hp, look::health(hp), LiveFigure::Health, LiveStrip::Health);
            if u.morale_max > 0.0 {
                self.gauge(c, "Morale", morale, look::morale(morale), LiveFigure::Morale, LiveStrip::Morale);
            }
        });
    }

    fn men(&self, b: &mut ChildSpawnerCommands, u: &ModernUnitSnapshot, wide: f32) {
        let s = self.s;
        let n = u.slots.len().max(1);
        let rows = if n > 12 { 2 } else { 1 };
        let cols = n.div_ceil(rows);
        let gap = 6.0;
        // A little less than the room: rounding never sends the last man to a new row.
        let each = ((wide - gap * (cols as f32 - 1.0)) / cols as f32 - 0.6).min(115.0);
        let pic = each.min(if rows == 1 { 60.0 } else { 28.0 });
        b.spawn(Node { flex_direction: FlexDirection::Row, flex_wrap: if rows == 1 { FlexWrap::NoWrap } else { FlexWrap::Wrap }, column_gap: s.px(gap), row_gap: s.px(3.0), align_content: AlignContent::FlexEnd, width: Val::Percent(100.0), ..default() }).with_children(|r| {
            for (i, slot) in u.slots.iter().enumerate() {
                let gone = slot.replenishing || slot.health_frac <= 0.01;
                r.spawn((
                    theme::interactive_btn(),
                    Node { width: s.px(each), flex_direction: FlexDirection::Column, align_items: AlignItems::Center, row_gap: s.px(4.0), ..default() },
                    HudTooltipSource {
                        title: theme::strip_legacy_markup(&slot.name),
                        body: if gone { "Lost. A replacement comes while the regiment is in supply.".into() } else { format!("{:.0}% health", slot.health_frac * 100.0) },
                    },
                ))
                .with_children(|c| {
                    let tint = if gone { Color::srgba(0.22, 0.21, 0.19, 0.9) } else { Color::WHITE };
                    match self.member_handles.get(i).cloned().flatten() {
                        Some(img) => {
                            c.spawn(look::picture(img, s.px(pic), s.px(pic), tint));
                        }
                        None => self.icon(c, "c_helmet", pic, tint),
                    }
                    let frac = if slot.replenishing { 0.0 } else { slot.health_frac };
                    self.bar(c, Node { width: Val::Percent(100.0), height: s.px(7.0), ..default() }, frac, look::health(frac), LiveStrip::Man(i));
                });
            }
        });
    }

    /// A headquarters' regiments, and those on their way.
    fn attached(&self, b: &mut ChildSpawnerCommands, u: &ModernUnitSnapshot, wide: f32) {
        let s = self.s;
        let n = u.hq_entries.len().clamp(1, 6);
        let gap = 7.0;
        let each = ((wide - gap * (n as f32 - 1.0)) / n as f32).min(84.0);
        b.spawn(Node { align_items: AlignItems::Center, ..self.row(gap) }).with_children(|r| {
            for (i, entry) in u.hq_entries.iter().take(6).enumerate() {
                let cell = Node { width: s.px(each), height: s.px(64.0), flex_direction: FlexDirection::Column, align_items: AlignItems::Center, justify_content: JustifyContent::Center, row_gap: s.px(5.0), border_radius: BorderRadius::all(s.px(2.0)), ..default() };
                let Some(e) = entry else {
                    r.spawn((cell, BackgroundColor(look::light(0.035))));
                    continue;
                };
                let mut x = r.spawn((look::lamp(self.art, false), cell, HudTooltipSource { title: String::new(), body: e.tooltip.clone() }));
                if let Some(cmd) = &e.command {
                    x.insert(HudButtonAction::FrontCommand(cmd.clone()));
                } else if let Some(o) = e.banner_org {
                    x.insert(HudButtonAction::SelectUnit(Unit::Org(o)));
                }
                x.with_children(|c| {
                    match e.banner_org.and_then(|o| unit_look(self.b, Unit::Org(o))) {
                        Some((kind, cloth)) => look::flag(c, self.art, s, (each - 12.0).min(66.0), kind, cloth, UiRect::default()),
                        None => {
                            let ours = e.texture.as_deref().and_then(look::order_icon);
                            match (ours, self.hq_handles.get(i).cloned().flatten()) {
                                (Some((n, _)), _) => self.icon(c, n, 40.0, Color::WHITE),
                                (None, Some(img)) => {
                                    c.spawn(look::picture(img, s.px(42.0), s.px(42.0), Color::WHITE));
                                }
                                _ => self.icon(c, "c_helmet", 38.0, Color::WHITE),
                            }
                        }
                    }
                    let track = Node { width: s.px(each - 12.0), height: s.px(6.0), ..default() };
                    match e.progress {
                        Some(f) => self.bar(c, track, f, look::WEB, LiveStrip::Coming(i)),
                        None => self.bar(c, track, e.health_frac, look::health(e.health_frac), LiveStrip::Attached(i)),
                    }
                });
            }
        });
    }

    fn queue_icon(&self, c: &mut ChildSpawnerCommands, u: &ModernUnitSnapshot, i: usize, px: f32) {
        let ours = u.queue_items.get(i).and_then(|q| q.texture.as_deref()).and_then(look::order_icon);
        match (ours, self.queue_handles.get(i).cloned().flatten()) {
            (Some((n, _)), _) => self.icon(c, n, px, Color::WHITE),
            (None, Some(img)) => {
                c.spawn(look::picture(img, self.s.px(px), self.s.px(px), Color::WHITE));
            }
            _ => self.icon(c, "c_deploy", px, Color::WHITE),
        }
    }

    /// What a building is making, and what comes after it.
    fn queue(&self, b: &mut ChildSpawnerCommands, u: &ModernUnitSnapshot, wide: f32) {
        let s = self.s;
        let Some(head) = u.queue_items.first() else { return };
        let click = |e: &mut EntityCommands, cmd: &Option<String>| {
            if let Some(c) = cmd {
                e.insert(HudButtonAction::FrontCommand(c.clone()));
            }
        };
        b.spawn(Node { flex_direction: FlexDirection::Column, row_gap: s.px(4.0), width: Val::Percent(100.0), ..default() }).with_children(|col| {
            let mut e = col.spawn((
                look::lamp(self.art, false),
                Node { width: Val::Percent(100.0), height: s.px(40.0), ..self.row(12.0) },
                HudTooltipSource { title: String::new(), body: if head.command.is_some() { "Click to cancel it.".into() } else { String::new() } },
            ));
            click(&mut e, &head.command);
            e.with_children(|r| {
                self.queue_icon(r, u, 0, 38.0);
                r.spawn((Node { flex_direction: FlexDirection::Column, row_gap: s.px(5.0), width: s.px(wide - 52.0), ..default() }, bevy::ui::FocusPolicy::Pass)).with_children(|t| {
                    self.say(t, theme::strip_legacy_markup(&head.name), self.text(18.0), look::LINEN);
                    self.bar(t, Node { width: Val::Percent(100.0), height: s.px(7.0), ..default() }, head.progress, look::WEB, LiveStrip::Making);
                });
            });
            if u.queue_items.len() > 1 {
                col.spawn(Node { height: s.px(30.0), ..self.row(8.0) }).with_children(|r| {
                    self.say(r, "Next", self.text(17.0), look::DIM);
                    for (i, q) in u.queue_items.iter().enumerate().skip(1).take(6) {
                        let mut e = r.spawn((
                            look::lamp(self.art, false),
                            Node { width: s.px(36.0), height: s.px(30.0), align_items: AlignItems::Center, justify_content: JustifyContent::Center, ..default() },
                            HudTooltipSource { title: theme::strip_legacy_markup(&q.name), body: if q.command.is_some() { "Click to cancel it.".into() } else { String::new() } },
                        ));
                        click(&mut e, &q.command);
                        e.with_children(|c| self.queue_icon(c, u, i, 28.0));
                    }
                    if u.queue_has_more {
                        self.say(r, format!("+{}", u.queue_items.len().saturating_sub(7).max(1)), self.bold(17.0), look::DIM);
                    }
                });
            }
        });
    }

    /// The line under the men: strength, attack and defence, supply, upkeep.
    fn facts(&self, c: &mut ChildSpawnerCommands, u: &ModernUnitSnapshot) {
        let s = self.s;
        let oos = tell(self.b, Some(u)).hungry;
        // An enemy's supply stays their secret.
        let known = self.b.selection.first().is_some_and(|&u| match u {
            Unit::Org(o) => self.b.world.orgs.get(o as usize).is_some_and(|x| self.b.knows_supply(Some(x.kingdom))),
            Unit::Actor(a) => self.b.world.actor(a).is_some_and(|x| self.b.knows_supply(x.kingdom)),
        });
        c.spawn(Node { height: s.px(30.0), width: Val::Percent(100.0), margin: UiRect::top(s.px(5.0)), overflow: Overflow::clip_x(), ..self.row(14.0) }).with_children(|r| {
            let pair = |r: &mut ChildSpawnerCommands, title: &str, body: String, draw: &mut dyn FnMut(&mut ChildSpawnerCommands)| {
                r.spawn((theme::interactive_btn(), Node { flex_shrink: 0.0, ..self.row(6.0) }, HudTooltipSource { title: title.into(), body })).with_children(|x| draw(x));
            };
            if !u.slots.is_empty() {
                let lost = u.slots.iter().filter(|x| x.replenishing || x.health_frac <= 0.01).count();
                let what = self.b.selection.first().and_then(|&u| unit_def(self.b, u)).map_or("strong", |(d, _)| look::counted(d.icon.as_deref().unwrap_or(&d.id)));
                pair(r, "", "How many are still fighting.".into(), &mut |x| {
                    self.say(x, format!("{}/{}", u.slots.len() - lost, u.slots.len()), self.bold(17.5), if lost > 0 { look::WARN } else { look::LINEN });
                    self.say(x, what, self.text(17.5), look::DIM);
                });
            }
            let stats = u.attack_stats.iter().take(3).chain(u.defense_stat.iter());
            for (i, st) in stats.enumerate() {
                pair(r, "", st.tooltip.clone(), &mut |x| {
                    if let Some(img) = self.stat_handles.get(i).cloned().flatten() {
                        x.spawn(look::picture(img, s.px(24.0), s.px(24.0), Color::WHITE));
                    }
                    self.say(x, format!("{}", st.value), self.bold(17.0), look::LINEN);
                });
            }
            r.spawn(Node { flex_grow: 1.0, ..default() });
            for img in self.prop_handles.iter().take(4).flatten() {
                r.spawn(look::picture(img.clone(), s.px(26.0), s.px(26.0), Color::WHITE));
            }
            if oos {
                pair(r, "Out of supply", "It fights worse and gets no replacements. Bring it back to one of your supply zones.".into(), &mut |x| {
                    self.icon(x, "c_nocrate", 25.0, Color::WHITE);
                    self.say(x, "Out of supply", self.bold(17.0), look::WARN);
                });
            } else if !u.slots.is_empty() && known {
                pair(r, "In supply", "It gets ammunition, fuel and replacements.".into(), &mut |x| {
                    self.icon(x, "c_crate", 24.0, Color::WHITE);
                    if u.attack_stats.len() + self.prop_handles.iter().take(4).flatten().count() < 3 {
                        self.say(x, "In supply", self.text(17.0), look::LINEN);
                    }
                });
            }
            let list = self.front.hud.as_ref().map(|h| h.resources()).unwrap_or(&[]);
            let mut shown = 0;
            for (i, res) in list.iter().enumerate() {
                let v = u.economy.get(i).copied().unwrap_or(0.0);
                if v.abs() < 0.01 || res.limit_provider || shown == 4 {
                    continue;
                }
                let id = res.ids.to_ascii_lowercase();
                // Every regiment takes up one regiment: no news, and no room.
                if !u.slots.is_empty() && (id.contains("unit") || id.contains("regiment")) {
                    continue;
                }
                shown += 1;
                let icon = if id.contains("ammo") {
                    "c_ammo"
                } else if id.contains("oil") || id.contains("fuel") {
                    "c_oil"
                } else if id.contains("building") {
                    "c_house"
                } else if id.contains("unit") || id.contains("regiment") {
                    "c_helmet"
                } else {
                    "c_money"
                };
                let words = if res.kind == 2 { format!("{:.0}", v.abs()) } else { format_signed_rate(v) };
                pair(r, "", if v < 0.0 { "What it uses a minute.".into() } else { "What it makes a minute, or takes up.".into() }, &mut |x| {
                    self.icon(x, icon, 23.0, Color::WHITE);
                    self.say(x, words.clone(), self.text(17.0), look::LINEN);
                });
            }
        });
    }

    /// Several regiments: a card for each.
    fn group(&self, m: &mut ChildSpawnerCommands, u: &ModernUnitSnapshot, edge: f32) {
        let s = self.s;
        let minis = &u.group_minis[..u.group_minis.len().min(6)];
        let total = u.group_count.max(minis.len());
        m.spawn(Node { flex_direction: FlexDirection::Column, ..self.at(20.0, 11.0, edge - 20.0, 150.0) }).with_children(|c| {
            c.spawn(Node { height: s.px(32.0), width: Val::Percent(100.0), ..self.row(12.0) }).with_children(|r| {
                let what = if minis.iter().all(|g| g.org_id.is_some()) { "regiments" } else { "selected" };
                self.say(r, format!("{total} {what}"), self.disp(27.0), look::LINEN);
                r.spawn(Node { flex_grow: 1.0, ..default() });
                let hungry = minis.iter().filter_map(|g| self.b.world.orgs.get(g.org_id? as usize)).filter(|o| self.b.knows_supply(Some(o.kingdom)) && self.b.world.books.org(o.id).is_some_and(|x| x.out_of_supply)).count();
                if hungry > 0 {
                    self.icon(r, "c_nocrate", 25.0, Color::WHITE);
                    self.say(r, format!("{hungry} out of supply"), self.bold(17.0), look::WARN);
                }
                if total > minis.len() {
                    self.say(r, format!("{} more", total - minis.len()), self.text(17.0), look::DIM);
                }
            });
            let n = minis.len() as f32;
            let gap = 16.0;
            let each = ((edge - 20.0 - gap * (n - 1.0)) / n).min(178.0);
            c.spawn(Node { margin: UiRect::top(s.px(6.0)), ..self.row(gap) }).with_children(|r| {
                for (i, g) in minis.iter().enumerate() {
                    self.card(r, g, i, each);
                }
            });
        });
    }

    fn card(&self, r: &mut ChildSpawnerCommands, g: &ModernGroupMini, i: usize, each: f32) {
        let s = self.s;
        let name = theme::strip_legacy_markup(&g.name);
        let men = g.member_bars.len() + usize::from(g.primary_health.is_some());
        let left = g.member_bars.iter().filter(|h| **h > 0.01).count() + usize::from(g.primary_health.is_some_and(|h| h > 0.01));
        r.spawn(Node { width: s.px(each), height: s.px(106.0), ..default() }).with_children(|slot| {
            slot.spawn((
                look::lamp(self.art, false),
                Node { width: Val::Percent(100.0), height: Val::Percent(100.0), flex_direction: FlexDirection::Column, row_gap: s.px(4.0), ..default() },
                HudButtonAction::GameAction(GameAction::SelectThing(g.gtid)),
                HudTooltipSource { title: name.clone(), body: format!("Morale {:.0}, attack {:.0}%. Click to select only this one.", g.morale * 100.0, g.attack_efficiency * 100.0) },
            ))
            .with_children(|c| {
                c.spawn((Node { height: s.px(52.0), ..self.row(if each < 130.0 { 6.0 } else { 10.0 }) }, bevy::ui::FocusPolicy::Pass)).with_children(|t| {
                    let fw = if each < 130.0 { 46.0 } else { (each * 0.5).clamp(48.0, 80.0) };
                    match g.org_id.and_then(|o| unit_look(self.b, Unit::Org(o))) {
                        Some((kind, cloth)) => look::flag(t, self.art, s, fw, kind, cloth, UiRect::default()),
                        None => {
                            if let Some(img) = self.mini_handles.get(i).cloned().flatten() {
                                t.spawn(look::picture(img, s.px(50.0), s.px(50.0), Color::WHITE));
                            }
                        }
                    }
                    if men > 1 {
                        self.say(t, format!("{left}/{men}"), self.bold(19.0), look::LINEN);
                    }
                });
                c.spawn(Node { width: Val::Percent(100.0), column_gap: s.px(2.0), ..default() }).with_children(|bars| {
                    let grow = Node { flex_grow: 1.0, flex_basis: Val::Px(0.0), height: s.px(7.0), ..default() };
                    if let Some(h) = g.primary_health {
                        self.bar(bars, grow.clone(), h, look::health(h), LiveStrip::CardLead(i));
                    }
                    for (k, &h) in g.member_bars.iter().enumerate() {
                        self.bar(bars, grow.clone(), h, look::health(h), LiveStrip::CardMan(i, k));
                    }
                });
                if g.org_id.is_some() {
                    self.bar(c, Node { width: Val::Percent(100.0), height: s.px(4.0), ..default() }, g.morale, look::morale(g.morale), LiveStrip::CardMorale(i));
                }
                c.spawn((Node { width: Val::Percent(100.0), overflow: Overflow::clip_x(), ..default() }, bevy::ui::FocusPolicy::Pass)).with_children(|t| {
                    let words = name_for(&name, (each / 9.0) as usize);
                    self.say(t, words, self.text(16.5), look::LINEN);
                });
            });
            if let Some(cmd) = &g.retreat_cmd {
                let rout = cmd.to_ascii_lowercase().contains("rout");
                slot.spawn((
                    look::lamp(self.art, false),
                    Node { position_type: PositionType::Absolute, right: Val::Px(0.0), top: Val::Px(0.0), width: s.px(28.0), height: s.px(28.0), align_items: AlignItems::Center, justify_content: JustifyContent::Center, ..default() },
                    ZIndex(3),
                    HudButtonAction::FrontCommand(cmd.clone()),
                    HudTooltipSource {
                        title: if rout { "Break off".into() } else { "Retreat".into() },
                        body: if rout { "This regiment leaves the fight at once.".into() } else { "This regiment runs to where you click, without fighting.".into() },
                    },
                ))
                .with_children(|b| self.icon(b, "c_retreat", 24.0, Color::WHITE));
            }
        });
    }

    /// Several things that have no cards of their own.
    fn several(&self, m: &mut ChildSpawnerCommands, edge: f32) {
        let s = self.s;
        let all = &self.b.selection;
        m.spawn(Node { flex_direction: FlexDirection::Column, ..self.at(20.0, 11.0, edge - 20.0, 150.0) }).with_children(|c| {
            self.say(c, format!("{} selected", all.len()), self.disp(27.0), look::LINEN);
            c.spawn(Node { margin: UiRect::top(s.px(10.0)), ..self.row(10.0) }).with_children(|r| {
                for &u in all.iter().take(8) {
                    let hp = unit_health(self.b, u).unwrap_or(0.0);
                    let Some((kind, cloth)) = unit_look(self.b, u) else { continue };
                    r.spawn((
                        look::lamp(self.art, false),
                        Node { width: s.px(82.0), height: s.px(76.0), flex_direction: FlexDirection::Column, align_items: AlignItems::Center, justify_content: JustifyContent::Center, row_gap: s.px(6.0), ..default() },
                        HudButtonAction::SelectUnit(u),
                    ))
                    .with_children(|x| {
                        look::flag(x, self.art, s, 70.0, kind, cloth, UiRect::default());
                        self.bar(x, Node { width: s.px(70.0), height: s.px(6.0), ..default() }, hp, look::health(hp), LiveStrip::Fixed);
                    });
                }
            });
        });
    }

    fn formations(&self, m: &mut ChildSpawnerCommands, list: &[crate::ui::hud::ModernFormationSlot]) {
        if list.is_empty() {
            return;
        }
        let s = self.s;
        let kinds = distinct_formation_kinds(list);
        m.spawn(Node { position_type: PositionType::Absolute, right: s.px(10.0), top: s.px(5.0), width: s.px(64.0), flex_direction: FlexDirection::Column, ..default() }).with_children(|c| {
            for (f, kind) in list.iter().take(3).zip(kinds) {
                c.spawn((
                    look::lamp(self.art, f.selected),
                    Node { width: s.px(64.0), height: s.px(52.0), align_items: AlignItems::Center, justify_content: JustifyContent::Center, ..default() },
                    HudButtonAction::GameAction(GameAction::SetFormation(f.id)),
                    HudTooltipSource { title: theme::strip_legacy_markup(&f.name), body: formation_words(&f.tip) },
                ))
                .with_children(|b| self.icon(b, ["f_form_line", "f_form_wedge", "f_form_column"][kind], 33.0, if f.selected { look::LINEN } else { look::DIM }));
            }
        });
    }

    // --- bottom right -------------------------------------------------------

    fn menu_row(&self, p: &mut ChildSpawnerCommands) {
        let s = self.s;
        let ink = Color::srgb_u8(0xE3, 0xD8, 0xC2);
        p.spawn((look::plate(s), Node { position_type: PositionType::Absolute, right: s.px(EDGE), bottom: s.px(STRIP), width: s.px(RIGHT_W), height: s.px(42.0), ..default() })).with_children(|r| {
            for (panel, icon, title, body) in [
                (Panel::Objectives, "f_objectives", "Objectives", "What you have to do here."),
                (Panel::Technology, "f_gear", "Technology", "What your army has researched."),
                (Panel::Log, "f_book", "Message log", "Every report of this battle."),
                (Panel::Politics, "f_politics", "Politics", "Who fights with you and against you."),
            ] {
                r.spawn((
                    look::lamp(self.art, self.panel == Some(panel)),
                    Node { width: s.px(RIGHT_W / 4.0), height: s.px(42.0), align_items: AlignItems::Center, justify_content: JustifyContent::Center, ..default() },
                    HudButtonAction::TogglePanel(panel),
                    HudTooltipSource { title: title.into(), body: body.into() },
                ))
                .with_children(|b| self.icon(b, icon, 27.0, ink));
            }
        });
    }

    fn orders(&self, p: &mut ChildSpawnerCommands) {
        let s = self.s;
        p.spawn((look::plate(s), Node { position_type: PositionType::Absolute, right: s.px(EDGE), bottom: s.px(EDGE), width: s.px(RIGHT_W), height: s.px(MID_H), ..default() })).with_children(|g| {
            for i in 0..12usize {
                let node = Node { border_radius: BorderRadius::all(s.px(2.0)), ..self.at(5.0 + (i % 4) as f32 * 81.0, 4.0 + (i / 4) as f32 * 54.0, 79.0, 52.0) };
                match self.action_slots.get(i).and_then(Option::as_ref) {
                    Some(slot) => self.order(g, node, i, slot),
                    None => {
                        g.spawn((node, BackgroundColor(look::CELL_EMPTY)));
                    }
                }
            }
        });
    }

    fn order(&self, g: &mut ChildSpawnerCommands, node: Node, i: usize, slot: &ModernActionSlot) {
        let s = self.s;
        let name = theme::strip_legacy_markup(&slot.name);
        let ours = look::order_icon(&slot.texture);
        let label = match ours {
            Some((_, short)) if name.is_empty() || name.chars().count() > 10 => short.to_string(),
            None if name.chars().count() > 10 => short_name(&name),
            _ => name.clone(),
        };
        let world = &self.b.world;
        let price = made_by(&slot.command)
            .and_then(|(at, d)| match at {
                Some(at) => {
                    let money = world.data.resources.iter().position(|r| r.id.eq_ignore_ascii_case("money"))?;
                    aa_play::production::recruit_cost(world, at, d).get(money).copied()
                }
                None => Some(world.data.def(d).cost[aa_play::data::MONEY]),
            })
            .filter(|c| *c > 0.0);
        let key = slot.hotkey.trim();
        let ink = if slot.enabled { look::LINEN } else { Color::srgb_u8(0x78, 0x6E, 0x5E) };
        g.spawn((node.clone(), BackgroundColor(look::CELL)));
        g.spawn((
            look::lamp(self.art, slot.selected),
            Node { flex_direction: FlexDirection::Column, align_items: AlignItems::Center, justify_content: JustifyContent::Center, row_gap: s.px(1.0), ..node },
            HudActionSlotIndex(i),
            HudButtonAction::ActionSlot { command: slot.command.clone(), enabled: slot.enabled },
            HudTooltipSource { title: if key.is_empty() { name } else { format!("{name}  {}", key_words(key)) }, body: slot.tooltip.clone() },
        ))
        .with_children(|c| {
            c.spawn((Node { height: s.px(32.0), ..self.row(3.0) }, bevy::ui::FocusPolicy::Pass)).with_children(|r| {
                match (ours.map(|o| o.0).or_else(|| look::drawn(&slot.texture)), self.action_handles.get(i).cloned().flatten()) {
                    (Some(n), _) => {
                        if slot.enabled {
                            self.icon(r, n, 32.0, Color::WHITE);
                        } else {
                            r.spawn(look::icon_off(self.art, s, n, 32.0));
                        }
                    }
                    (None, Some(img)) => {
                        r.spawn(look::picture(img, s.px(33.0), s.px(33.0), if slot.enabled { Color::WHITE } else { Color::srgb(0.38, 0.37, 0.35) }));
                    }
                    _ => self.icon(r, "f_star", 26.0, if slot.enabled { look::WEB } else { look::OFF }),
                }
                if let Some(cost) = price {
                    self.say(r, format!("{cost:.0}"), self.text(15.5), if slot.enabled { Color::srgb_u8(0xD8, 0xCD, 0xB6) } else { ink });
                }
            });
            let n = label.chars().count();
            let px = if n > 11 { 12.5 } else if n > 8 { 14.0 } else { 16.0 };
            let (held, letter) = match key.split_once('+') {
                Some(("A", l)) => ("Alt", l),
                Some(("S", l)) => ("Shift", l),
                _ => key.strip_prefix('^').map_or(("", key), |l| ("Ctrl", l)),
            };
            let one = (letter.chars().count() == 1).then(|| letter.to_lowercase());
            let hit = one.and_then(|k| label.to_lowercase().find(&k)).filter(|&at| label.is_char_boundary(at) && label.is_char_boundary(at + 1));
            let font = self.text(px);
            c.spawn((
                Text::new(hit.map_or(label.as_str(), |at| &label[..at])),
                font.clone(),
                TextColor(ink),
                TextLayout::new(Justify::Center, LineBreak::NoWrap),
                bevy::ui::FocusPolicy::Pass,
            ))
            .with_children(|t| {
                if let Some(at) = hit {
                    let gold = if slot.enabled { look::KEY } else { ink };
                    t.spawn((TextSpan::new(&label[at..=at]), self.bold(px), TextColor(gold), Underline));
                    t.spawn((TextSpan::new(&label[at + 1..]), font, TextColor(ink)));
                }
            });
            let corner = if hit.is_some() { held.to_string() } else { key_words(key) };
            if !corner.is_empty() && price.is_none() {
                let t = self.say(c, corner, self.bold(13.0), Color::srgb_u8(0xD8, 0xBC, 0x82));
                c.commands().entity(t).insert(Node { position_type: PositionType::Absolute, right: s.px(4.0), top: s.px(2.0), ..default() });
            }
        });
    }

    fn chat(&self, p: &mut ChildSpawnerCommands) {
        let s = self.s;
        let (x, w) = self.mid();
        let wide = 700.0f32.min(w);
        let (words, ink) = battle_chat_display_text(self.front);
        p.spawn((look::plate(s), Node { position_type: PositionType::Absolute, left: s.px(x + (w - wide) * 0.5), bottom: s.px(OVER + 40.0), width: s.px(wide), height: s.px(44.0), ..self.row(0.0) })).with_children(|r| {
            let button = |r: &mut ChildSpawnerCommands, wide: f32, action: HudButtonAction, f: &mut dyn FnMut(&mut ChildSpawnerCommands)| {
                r.spawn((look::lamp(self.art, false), Node { width: s.px(wide), height: Val::Percent(100.0), align_items: AlignItems::Center, justify_content: JustifyContent::Center, ..default() }, action)).with_children(|b| f(b));
            };
            button(r, 110.0, HudButtonAction::ToggleBattleChatScope, &mut |b| {
                let t = self.say(b, battle_chat_scope_label(self.front), self.bold(17.0), look::KEY);
                b.commands().entity(t).insert(LiveFigure::ChatScope);
            });
            r.spawn((
                theme::interactive_btn(),
                Node { flex_grow: 1.0, height: s.px(32.0), padding: UiRect::horizontal(s.px(12.0)), overflow: Overflow::clip(), ..self.row(0.0) },
                BackgroundColor(look::shade(0.35)),
                HudButtonAction::FocusBattleChat,
            ))
            .with_children(|f| {
                let t = self.say(f, words, self.text(17.5), ink);
                f.commands().entity(t).insert(LiveFigure::Chat);
            });
            button(r, 84.0, HudButtonAction::FrontCommand("ChatSend".into()), &mut |b| {
                self.say(b, "Send", self.bold(17.5), look::LINEN);
            });
        });
    }
}

/// Key names as they stand on a keyboard.
fn key_words(key: &str) -> String {
    if let Some(letter) = key.strip_prefix("A+") {
        return format!("Alt+{}", key_words(letter));
    }
    if let Some(letter) = key.strip_prefix('^') {
        return format!("Ctrl+{}", key_words(letter));
    }
    if key.chars().count() == 1 {
        return key.to_uppercase();
    }
    match key.to_ascii_uppercase().as_str() {
        "DEL" | "DELETE" => "Del".into(),
        "ESC" | "ESCAPE" => "Esc".into(),
        "ALT" | "LALT" | "RALT" => "Alt".into(),
        "INS" | "INSERT" => "Ins".into(),
        "CTRL" => "Ctrl".into(),
        "SHIFT" => "Shift".into(),
        "SPACE" => "Space".into(),
        other => other.to_string(),
    }
}

/// `0 = line`, `1 = wedge`, `2 = column`, never the same twice.
fn distinct_formation_kinds(list: &[crate::ui::hud::ModernFormationSlot]) -> [usize; 3] {
    let mut out = [None::<usize>; 3];
    let mut used = [false; 3];
    for (slot, f) in out.iter_mut().zip(list) {
        if let Some(k) = preferred_formation_kind(&f.name).filter(|k| !used[*k]) {
            *slot = Some(k);
            used[k] = true;
        }
    }
    out.map(|k| {
        k.unwrap_or_else(|| {
            let free = used.iter().position(|u| !u).unwrap_or(0);
            used[free] = true;
            free
        })
    })
}

/// Moves every figure and bar in place.
#[allow(clippy::type_complexity, clippy::too_many_arguments)]
pub fn live_update_modern_hud(
    front: Res<Front>,
    battle: Option<Res<Battle>>,
    scenario: Option<Res<crate::ui::objectives::ScenarioUi>>,
    state: Res<ModernUiState>,
    settings: Option<Res<VisualSettings>>,
    mut figures: Query<(&LiveFigure, &mut Text, &mut TextColor, Option<&mut TextShadow>)>,
    mut strips: Query<(&LiveStrip, &mut Node, &mut BackgroundColor), Without<LivePiece>>,
    mut pieces: Query<(&LivePiece, &mut Node, &mut BackgroundColor), Without<LiveStrip>>,
    mut cells: Query<(&PreviewCell, &mut Visibility)>,
) {
    let (Some(settings), Some(b)) = (settings, battle.as_deref()) else { return };
    if front.page != Page::Game || !modern_replaces_legacy(&settings, &front, &state) || pieces.is_empty() {
        return;
    }
    let hud = front.hud.as_ref();
    let unit = hud.and_then(|h| h.modern_unit.as_ref());
    let preview = hud.and_then(|h| h.modern_impact.as_ref());
    let ops = hud.map(|h| h.abilities()).unwrap_or(&[]);
    let counter = counter_visible_text(scenario.as_deref(), front.ui.render_level);
    let banner = banner_visible_state(scenario.as_deref(), front.ui.render_level);
    let econ = read_economy(b);
    let told = tell(b, unit);
    let (xp, xp_share) = experience_readout(b);
    let secs = b.world.time.max(0.0) as u32;
    let chat = battle_chat_display_text(&front);

    for (what, mut text, mut color, shadow) in &mut figures {
        let (words, ink) = match *what {
            LiveFigure::Experience => (xp.split('/').next().unwrap_or_default().to_string(), look::LINEN),
            LiveFigure::Resource(i) => resource(&econ, i),
            LiveFigure::MoneyRate => (format_signed_rate(econ.money_inc), if econ.money_inc < 0.0 { look::BAD } else { look::GOOD }),
            LiveFigure::Clock => (format!("{:02}:{:02}", secs / 60, secs % 60), if b.paused { look::WARN } else { look::LINEN }),
            LiveFigure::State => (told.state.clone(), if told.hungry { look::WARN } else { look::DIM }),
            LiveFigure::Health => (format!("{:.0}", told.health * 100.0), look::LINEN),
            LiveFigure::Morale => (format!("{:.0}", told.morale * 100.0), look::LINEN),
            LiveFigure::AbilityWait(i) => match ops.get(i) {
                Some(op) => (look::wait(op.remaining), look::DIM),
                None => continue,
            },
            LiveFigure::Preview(i) => match preview.and_then(|p| p.cells.get(i)).and_then(Option::as_ref) {
                Some(c) => (c.text.clone(), if c.invalid { look::BAD } else { look::KEY }),
                None => continue,
            },
            LiveFigure::Counter => match counter {
                Some(t) => (t.to_string(), look::LINEN),
                None => continue,
            },
            LiveFigure::Banner => match banner {
                Some((t, alpha)) => {
                    if let Some(mut sh) = shadow {
                        sh.color = Color::srgba(0.0, 0.0, 0.0, 0.9 * alpha);
                    }
                    (t.to_string(), look::LINEN.with_alpha(alpha))
                }
                None => continue,
            },
            LiveFigure::Chat => chat.clone(),
            LiveFigure::ChatScope => (battle_chat_scope_label(&front), look::KEY),
        };
        if text.0 != words {
            text.0 = words;
        }
        if color.0 != ink {
            color.0 = ink;
        }
    }

    let card = |i: usize| unit.filter(|u| u.is_group).and_then(|u| u.group_minis.get(i));
    let hp = |f: f32| (f, look::health(f));
    for (what, mut node, mut ground) in &mut strips {
        let bar = match *what {
            LiveStrip::Experience => Some((xp_share, look::WEB)),
            LiveStrip::ControlGroup(i) => hud.and_then(|h| h.groups().get(i)).map(|g| hp(group_health(b, g))),
            LiveStrip::AbilityCharge(i) => ops.get(i).map(|op| (if op.recharge > 0.0 { 1.0 - op.remaining / op.recharge } else { 1.0 }, look::WEB)),
            LiveStrip::Health => Some(hp(told.health)),
            LiveStrip::Morale => Some((told.morale, look::morale(told.morale))),
            LiveStrip::Man(i) => unit.and_then(|u| u.slots.get(i)).map(|m| hp(if m.replenishing { 0.0 } else { m.health_frac })),
            LiveStrip::Attached(i) => unit.and_then(|u| u.hq_entries.get(i)?.as_ref()).map(|e| hp(e.health_frac)),
            LiveStrip::Coming(i) => unit.and_then(|u| u.hq_entries.get(i)?.as_ref()?.progress).map(|p| (p, look::WEB)),
            LiveStrip::Making => unit.and_then(|u| u.queue_items.first()).map(|q| (q.progress, look::WEB)),
            LiveStrip::CardLead(i) => card(i).and_then(|c| c.primary_health).map(hp),
            LiveStrip::CardMan(i, k) => card(i).and_then(|c| c.member_bars.get(k).copied()).map(hp),
            LiveStrip::CardMorale(i) => card(i).map(|c| (c.morale, look::morale(c.morale))),
            LiveStrip::Fixed => None,
        };
        let Some((frac, ink)) = bar else { continue };
        let want = Val::Percent((frac.clamp(0.0, 1.0) * 1000.0).round() / 10.0);
        if node.width != want {
            node.width = want;
        }
        if ground.0 != ink {
            ground.0 = ink;
        }
    }

    for (what, mut node, mut ground) in &mut pieces {
        let there = match what {
            LivePiece::Preview => preview.is_some(),
            LivePiece::Counter => counter.is_some(),
            LivePiece::Banner => {
                if let Some((_, alpha)) = banner {
                    ground.0 = look::GROUND.with_alpha(0.86 * alpha);
                }
                banner.is_some()
            }
        };
        let want = if there { Display::Flex } else { Display::None };
        if node.display != want {
            node.display = want;
        }
    }
    for (cell, mut vis) in &mut cells {
        let there = preview.and_then(|p| p.cells.get(cell.0)).is_some_and(Option::is_some);
        vis.set_if_neq(if there { Visibility::Inherited } else { Visibility::Hidden });
    }
}

/// Money, ammunition, oil, buildings, regiments: the strip's five figures.
fn resource(e: &EconomyReadout, i: usize) -> (String, Color) {
    let (words, bad) = match i {
        0 => (format!("{}", e.money.floor() as i32), false),
        1 => (format_signed_rate(e.ammo_inc), e.ammo_inc < 0.0),
        2 => (format_signed_rate(e.oil_inc), e.oil_inc < 0.0),
        3 => (format!("{:.0}/{:.0}", e.bld_used, e.bld_cap), e.bld_cap > 0.0 && e.bld_used > e.bld_cap),
        _ => (format!("{:.0}/{:.0}", e.reg_used, e.reg_cap), e.shortage || e.reg_used > e.reg_cap),
    };
    (words, if bad { look::BAD } else { look::LINEN })
}

/// `(words, share)` of the local command experience.
pub(super) fn experience_readout(b: &Battle) -> (String, f32) {
    match aa_play::special_ops::experience(&b.world, b.local) {
        Some((xp, max)) if max > 0.5 => (format!("{}/{}", xp.floor() as i32, max.round() as i32), (xp / max).clamp(0.0, 1.0)),
        Some((xp, _)) => (format!("{}", xp.floor() as i32), 0.0),
        None => ("0".into(), 0.0),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_long_name_leaves_room_for_the_state() {
        assert_eq!(title_for("2nd Airborne Infantry Regiment", 25), "2nd Airborne Infantry");
        assert_eq!(title_for("1st Infantry Regiment", 25), "1st Infantry Regiment");
        assert_eq!(formation_words("Behavior<setx=100>Passive\n\n<Color=0,1,0>+25% to Maximum Speed<RC>"), "Behavior: Passive\n<Color=0,1,0>+25% to Maximum Speed<RC>");
    }

    #[test]
    fn names_fit_an_order_cell() {
        assert_eq!(short_name("Infantry Division HQ"), "Infantry");
        assert_eq!(short_name("Heavy Tank Regiment"), "Heavy Tank");
        assert_eq!(short_name("Mechanized Infantry Regiment"), "Mech. Inf.");
        assert!(short_name("Self Propelled Rocket Launcher Regiment").chars().count() <= 14);
        assert_eq!(short_name("HQ"), "HQ");
        // the cards of a group have more room
        assert_eq!(name_for("1st Medium Tank Regiment", 24), "1st Medium Tank Regiment");
        assert_eq!(name_for("1st Medium Tank Regiment", 23), "1st Medium Tank");
        assert_eq!(name_for("12th Mechanized Infantry Regiment", 16), "12th Mech. Inf.");
    }

    #[test]
    fn a_deploy_command_names_what_it_makes() {
        assert_eq!(made_by("AAPlay recruit 12 345"), Some((Some(12), 345)));
        assert_eq!(made_by("AAPlay recruit_at 12 7"), Some((Some(12), 7)));
        assert_eq!(made_by("AAPlay construct 9"), Some((None, 9)));
        assert_eq!(made_by("AAPlay recruit_back"), None);
        assert_eq!(made_by("AAPlay move"), None);
        assert_eq!(made_by("GamePause"), None);
    }

    #[test]
    fn three_formations_never_share_a_sign() {
        let f = |name: &str| crate::ui::hud::ModernFormationSlot { id: 0, name: name.into(), tip: String::new(), icon: String::new(), selected: false };
        assert_eq!(distinct_formation_kinds(&[f("Aggressive"), f("Defensive"), f("March Column")]), [1, 0, 2]);
        let mut same = distinct_formation_kinds(&[f("Line"), f("Line"), f("Line")]);
        same.sort();
        assert_eq!(same, [0, 1, 2]);
    }

    #[test]
    fn the_pieces_never_overlap() {
        for (w, h) in [(1280.0, 720.0), (1366.0, 768.0), (1024.0, 768.0), (1600.0, 900.0), (1920.0, 1080.0), (2560.0, 1440.0), (3440.0, 1440.0), (3840.0, 2160.0)] {
            let s = Scale::of(Vec2::new(w, h));
            let wide = w / s.0;
            let free = wide - (EDGE + MAP + 10.0) - (EDGE + RIGHT_W + 10.0);
            assert!(free > 700.0, "{w}x{h} leaves {free} for the selection");
            // Special operations end above the idle button.
            assert!(64.0 + 38.0 + 5.0 * 70.0 < h / s.0 - (EDGE + MAP + 10.0 + 44.0), "{w}x{h}");
        }
    }
}
