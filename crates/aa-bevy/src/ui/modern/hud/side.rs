//! The four panels over the orders: objectives, technology, the message log and
//! politics. One is open at a time.
use super::super::kit::{BRIGHT, Band, PROSE, ROW, Warm};
use super::super::look;
use super::field::{EDGE, Hud, OVER, message_look};
use super::*;
use bevy::text::LineBreak;
use bevy::ui::FocusPolicy;
use bevy::ui::widget::NodeImageMode;

/// A headquarters and what it researches.
#[derive(Clone, Debug, PartialEq)]
pub struct TechGroup {
    pub place: String,
    pub items: Vec<Tech>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Tech {
    pub name: String,
    pub about: String,
    pub icon: String,
    /// In the order of the game's resources.
    pub cost: Vec<f32>,
    pub seconds: f32,
    pub done: bool,
    /// Being researched now.
    pub begun: bool,
}

/// What the local player's nation can research, by the building that does it.
pub fn technologies(b: &Battle, front: &Front) -> Vec<TechGroup> {
    let w = &b.world;
    let Some(me) = w.kingdoms.iter().find(|k| k.id == b.local) else { return Vec::new() };
    let done = w.books.kingdom(b.local).map(|k| k.technologies.as_slice()).unwrap_or(&[]);
    let words = |key: &str| theme::strip_legacy_markup(&front.ui.strings.resolve(key));
    let begun: Vec<&str> = w
        .actors
        .iter()
        .filter(|a| a.alive && a.kingdom == Some(b.local))
        .filter_map(|a| w.books.actor(a.id))
        .flat_map(|a| a.queue.items.iter().filter_map(|i| i.research.as_deref()))
        .collect();
    let mut out: Vec<TechGroup> = Vec::new();
    for d in w.data.defs.iter().filter(|d| !d.research.is_empty() && d.nation.as_deref().is_some_and(|n| n.eq_ignore_ascii_case(&me.nation))) {
        let place = words(&d.name);
        if out.iter().any(|g| g.place == place) {
            continue;
        }
        let items: Vec<Tech> = d
            .research
            .iter()
            .filter_map(|r| {
                let (icon, about) = front.hud.as_ref().and_then(|h| h.research_look(&r.property)).unwrap_or_default();
                let name = words(&w.data.property(&r.property)?.name);
                Some(Tech {
                    name,
                    about: if about.is_empty() { about } else { words(&about) },
                    icon,
                    cost: r.cost.clone(),
                    seconds: r.research_time,
                    done: done.iter().any(|t| t.eq_ignore_ascii_case(&r.property)),
                    begun: begun.iter().any(|t| t.eq_ignore_ascii_case(&r.property)),
                })
            })
            .collect();
        if !items.is_empty() {
            out.push(TechGroup { place, items });
        }
    }
    // As one builds them: the headquarters first, the airfield last.
    const ORDER: [&str; 8] = ["corps", "infantry", "engineer", "motor", "armor", "artillery", "airborne", "airfield"];
    out.sort_by_key(|g| {
        let place = g.place.to_lowercase();
        ORDER.iter().position(|o| place.contains(o)).unwrap_or(ORDER.len())
    });
    out
}

/// The signs of the resources, in the game's order.
fn price_signs(b: &Battle, cost: &[f32]) -> Vec<(&'static str, i32)> {
    let sign = |i: usize| match i {
        aa_play::data::MONEY => Some("c_money"),
        aa_play::data::AMMO => Some("c_ammo"),
        aa_play::data::OIL => Some("c_oil"),
        _ => None,
    };
    let _ = b;
    cost.iter().enumerate().filter(|(_, v)| **v > 0.0).filter_map(|(i, v)| Some((sign(i)?, v.round() as i32))).collect()
}

fn minutes(seconds: f32) -> String {
    let t = seconds.max(0.0).round() as u32;
    format!("{}:{:02}", t / 60, t % 60)
}

impl Hud<'_> {
    /// The panel's ground, its title and its close button.
    fn panel_box(&self, p: &mut ChildSpawnerCommands, panel: Panel, title: &str, under: &str, width: f32, fill: impl FnOnce(&mut ChildSpawnerCommands)) {
        let s = self.s;
        // The four pieces along the bottom and the strip on top leave this much.
        let tallest = (self.window.y / s.0 - OVER - 70.0).max(300.0);
        p.spawn((
            Node {
                position_type: PositionType::Absolute,
                right: s.px(EDGE),
                bottom: s.px(OVER - 4.0),
                width: s.px(width),
                max_height: s.px(tallest),
                padding: UiRect::new(s.px(26.0), s.px(26.0), s.px(18.0), s.px(22.0)),
                flex_direction: FlexDirection::Column,
                border_radius: BorderRadius::all(s.px(3.0)),
                overflow: Overflow::clip_y(),
                ..default()
            },
            BackgroundGradient::from(LinearGradient::to_bottom(vec![
                ColorStop::percent(Color::srgba_u8(0x26, 0x20, 0x19, 0xFB), 0.0),
                ColorStop::percent(Color::srgba_u8(0x16, 0x12, 0x0E, 0xFB), 100.0),
            ])),
            BoxShadow::new(look::shade(0.5), Val::Px(0.0), s.px(18.0), Val::Px(0.0), s.px(50.0)),
            Outline { width: Val::Px(1.0), offset: Val::Px(0.0), color: look::light(0.12) },
            ModernUiBlocksWorld,
        ))
        .with_children(|c| {
            c.spawn((
                look::lamp(self.art, false),
                Node { position_type: PositionType::Absolute, right: s.px(12.0), top: s.px(12.0), width: s.px(40.0), height: s.px(40.0), align_items: AlignItems::Center, justify_content: JustifyContent::Center, ..default() },
                HudButtonAction::TogglePanel(panel),
            ))
            .with_children(|b| self.icon(b, "f_close", 18.0, look::DIM));
            self.say(c, title, self.disp(36.0), look::LINEN);
            if !under.is_empty() {
                self.say(c, under, self.text(18.0), look::DIM);
            }
            c.spawn(Node { height: s.px(if under.is_empty() { 14.0 } else { 16.0 }), flex_shrink: 0.0, ..default() });
            fill(c);
        });
    }

    /// Words that take what is left of their row and wrap there.
    fn wrap(&self, p: &mut ChildSpawnerCommands, words: impl Into<String>, font: TextFont, ink: Color, width: f32) -> Entity {
        p.spawn((Text::new(words), font, TextColor(ink), Node { max_width: self.s.px(width), flex_shrink: 1.0, ..default() }, FocusPolicy::Pass)).id()
    }

    pub(super) fn side_panel(&self, p: &mut ChildSpawnerCommands, panel: Panel) {
        match panel {
            Panel::Objectives => self.objectives(p),
            Panel::Technology => self.technology(p),
            Panel::Log => self.log(p),
            Panel::Politics => self.politics(p),
        }
    }

    fn objectives(&self, p: &mut ChildSpawnerCommands) {
        let s = self.s;
        let list = self.front.hud.as_ref().map(|h| h.panels().objectives()).unwrap_or(&[]);
        let place = theme::strip_legacy_markup(&self.front.ui.strings.resolve(&self.b.world.map.name));
        self.panel_box(p, Panel::Objectives, "Objectives", &place, 520.0, |c| {
            for (title, first) in [("Primary", true), ("Secondary", false)] {
                let mut any = false;
                for (words, _, state) in list.iter().filter(|o| o.1 == first).take(9) {
                    if !any {
                        any = true;
                        let t = self.say(c, title, self.disp(24.0), look::WEB);
                        c.commands().entity(t).entry::<Node>().and_modify(|mut n| n.margin.bottom = Val::Px(4.0));
                    }
                    c.spawn(Node { width: Val::Percent(100.0), min_height: s.px(42.0), padding: UiRect::vertical(s.px(4.0)), flex_shrink: 0.0, ..self.row(14.0) }).with_children(|r| {
                        r.spawn((
                            Node { width: s.px(22.0), height: s.px(22.0), flex_shrink: 0.0, align_items: AlignItems::Center, justify_content: JustifyContent::Center, border: UiRect::all(s.px(if *state == 0 { 2.0 } else { 0.0 })), ..default() },
                            BorderColor::all(look::WEB),
                        ))
                        .with_children(|b| match state {
                            1 => self.icon(b, "f_check", 22.0, look::GOOD),
                            2 => self.icon(b, "f_close", 20.0, look::BAD),
                            _ => {}
                        });
                        self.wrap(r, theme::strip_legacy_markup(words), self.text(21.0), if *state == 0 { look::LINEN } else { look::DIM }, 430.0);
                    });
                }
                if any {
                    c.spawn(Node { height: s.px(12.0), flex_shrink: 0.0, ..default() });
                }
            }
        });
    }

    fn log(&self, p: &mut ChildSpawnerCommands) {
        let s = self.s;
        self.panel_box(p, Panel::Log, "Message log", "", 620.0, |c| {
            let mut any = false;
            for m in self.front.ui.messages.messages.iter().filter(|m| !m.text.trim().is_empty()).take(12) {
                any = true;
                let (icon, tint, ink) = message_look(&m.kind);
                let mut e = c.spawn(Node { width: Val::Percent(100.0), min_height: s.px(46.0), flex_shrink: 0.0, ..self.row(14.0) });
                if let Some((x, y)) = m.location {
                    e.insert((theme::interactive_btn(), HudButtonAction::GameAction(GameAction::LookAt(Vec2::new(x, y))), HudTooltipSource { title: String::new(), body: "Click to look there.".into() }));
                }
                e.with_children(|r| {
                    let when = self.times.iter().find(|t| t.0 == m.id).and_then(|t| t.1).map(|t| minutes(t as f32)).unwrap_or_default();
                    r.spawn(Node { width: s.px(62.0), flex_shrink: 0.0, ..default() }).with_children(|t| {
                        self.say(t, when, self.text(18.0), look::DIM);
                    });
                    self.icon(r, icon, 28.0, tint);
                    let words = self.wrap(r, sides_in_words(&m.text, self.b, self.front), self.text(20.0), ink, 452.0);
                    if m.location.is_some() {
                        r.commands().entity(words).insert(Warm { rest: ink, hot: BRIGHT });
                    }
                });
            }
            if !any {
                self.say(c, "No reports yet.", self.text(20.0), look::DIM);
            }
        });
    }

    fn politics(&self, p: &mut ChildSpawnerCommands) {
        let s = self.s;
        let w = &self.b.world;
        self.panel_box(p, Panel::Politics, "Politics", "", 620.0, |c| {
            for k in w.kingdoms.iter().filter(|k| !k.independent).take(10) {
                let (words, ink) = match aa_play::setup::relation(w, Some(self.b.local), Some(k.id)) {
                    _ if k.defeated => ("Defeated", look::OFF),
                    aa_play::books::SELF => ("You", look::DIM),
                    aa_play::books::FRIEND => ("Ally", look::GOOD),
                    aa_play::books::ENEMY => ("Enemy", look::BAD),
                    _ => continue,
                };
                let name = if k.defeated { look::OFF } else { look::LINEN };
                c.spawn((
                    Node { width: Val::Percent(100.0), height: s.px(58.0), flex_shrink: 0.0, border: UiRect::top(Val::Px(1.0)), ..self.row(16.0) },
                    BorderColor::all(look::light(0.08)),
                ))
                .with_children(|r| {
                    r.spawn((Node { width: s.px(16.0), height: s.px(30.0), flex_shrink: 0.0, ..default() }, BackgroundColor(look::rgb(k.color))));
                    let mut cell = |wide: f32, words: String, font: TextFont, ink: Color| {
                        r.spawn(Node { width: s.px(wide), flex_shrink: 0.0, overflow: Overflow::clip(), ..default() }).with_children(|t| {
                            self.say(t, words, font, ink);
                        });
                    };
                    cell(210.0, sides_in_words(&self.front.ui.strings.resolve(&k.name), self.b, self.front), self.bold(20.0), name);
                    cell(180.0, title_case_nation(theme::faction_palette(&k.nation).full_name), self.text(18.0), look::DIM);
                    cell(96.0, words.to_string(), self.bold(20.0), ink);
                });
            }
        });
    }

    /// A row of the technology lists, lit when chosen.
    fn tech_row(&self, p: &mut ChildSpawnerCommands, height: f32, on: bool, pull: f32, action: HudButtonAction, fill: impl FnOnce(&mut ChildSpawnerCommands)) {
        let s = self.s;
        p.spawn((
            theme::interactive_btn(),
            ImageNode { image: self.art.band.clone(), color: Color::WHITE.with_alpha(if on { 1.0 } else { 0.0 }), image_mode: NodeImageMode::Stretch, ..default() },
            Band { on },
            Node { height: s.px(height), flex_shrink: 0.0, padding: UiRect::horizontal(s.px(pull)), margin: UiRect::left(s.px(-pull)), ..self.row(14.0) },
            action,
        ))
        .with_children(fill);
    }

    fn price(&self, p: &mut ChildSpawnerCommands, cost: &[f32], px: f32, ink: Color) {
        for (icon, much) in price_signs(self.b, cost) {
            p.spawn(Node { flex_shrink: 0.0, ..self.row(5.0) }).with_children(|r| {
                self.icon(r, icon, px * 1.1, Color::WHITE);
                self.say(r, much.to_string(), self.text(px), ink);
            });
        }
    }

    fn technology(&self, p: &mut ChildSpawnerCommands) {
        let s = self.s;
        let me = self.b.world.kingdoms.iter().find(|k| k.id == self.b.local);
        let nation = me.map(|k| title_case_nation(theme::faction_palette(&k.nation).full_name)).unwrap_or_default();
        if self.techs.is_empty() {
            self.panel_box(p, Panel::Technology, "Technology", &nation, 520.0, |c| {
                self.say(c, "There is nothing to research here.", self.text(20.0), look::DIM);
            });
            return;
        }
        let at = self.tech.0.min(self.techs.len() - 1);
        let group = &self.techs[at];
        let pick = self.tech.1.min(group.items.len() - 1);
        let tech = &group.items[pick];
        self.panel_box(p, Panel::Technology, "Technology", &nation, 1010.0, |c| {
            c.spawn(Node { column_gap: s.px(28.0), min_height: s.px(372.0), align_items: AlignItems::FlexStart, ..default() }).with_children(|cols| {
                let column = |wide: f32| Node { width: s.px(wide), flex_direction: FlexDirection::Column, flex_shrink: 0.0, ..default() };
                cols.spawn(column(200.0)).with_children(|l| {
                    for (i, g) in self.techs.iter().enumerate() {
                        let on = i == at;
                        self.tech_row(l, 46.0, on, 14.0, HudButtonAction::TechPlace(i), |r| {
                            let ink = if on { BRIGHT } else { ROW };
                            let t = self.say(r, g.place.clone(), if on { self.bold(20.0) } else { self.text(20.0) }, ink);
                            r.commands().entity(t).insert(Warm { rest: ink, hot: BRIGHT });
                        });
                    }
                });
                cols.spawn(column(360.0)).with_children(|l| {
                    let tall = if group.items.len() > 7 { 48.0 } else { 60.0 };
                    for (i, t) in group.items.iter().enumerate() {
                        let on = i == pick;
                        self.tech_row(l, tall, on, 10.0, HudButtonAction::Tech(i), |r| {
                            r.spawn((Node { width: s.px(tall - 16.0), height: s.px(tall - 16.0), flex_shrink: 0.0, ..default() }, BackgroundColor(look::TROUGH))).with_children(|b| {
                                if let Some(Some(img)) = self.tech_handles.get(i) {
                                    b.spawn(look::picture(img.clone(), Val::Percent(100.0), Val::Percent(100.0), Color::WHITE));
                                }
                            });
                            let ink = if on { BRIGHT } else { ROW };
                            let words = self.wrap(r, t.name.clone(), if on { self.bold(20.0) } else { self.text(20.0) }, ink, 210.0);
                            r.commands().entity(words).insert(Warm { rest: ink, hot: BRIGHT });
                            r.spawn(Node { flex_grow: 1.0, ..default() });
                            if t.done {
                                self.icon(r, "f_check", 20.0, look::GOOD);
                            } else if t.begun {
                                self.icon(r, "f_clock", 20.0, look::WEB);
                            } else {
                                self.price(r, &t.cost[..t.cost.len().min(1)], 18.0, ink);
                            }
                        });
                    }
                });
                cols.spawn(column(340.0)).with_children(|d| {
                    d.spawn((
                        Node { width: s.px(128.0), height: s.px(128.0), flex_shrink: 0.0, margin: UiRect::bottom(s.px(18.0)), ..default() },
                        BackgroundColor(look::TROUGH),
                        Outline { width: Val::Px(1.0), offset: Val::Px(0.0), color: look::light(0.26) },
                    ))
                    .with_children(|b| {
                        if let Some(Some(img)) = self.tech_handles.get(pick) {
                            b.spawn(look::picture(img.clone(), Val::Percent(100.0), Val::Percent(100.0), Color::WHITE));
                        }
                    });
                    self.wrap(d, tech.name.clone(), self.disp(29.0), look::LINEN, 340.0);
                    d.spawn(Node { height: s.px(10.0), flex_shrink: 0.0, ..default() });
                    if !tech.about.is_empty() {
                        self.wrap(d, tech.about.clone(), self.text(19.0), PROSE, 340.0);
                    }
                    d.spawn(Node { height: s.px(8.0), flex_shrink: 0.0, ..default() });
                    let fact = |d: &mut ChildSpawnerCommands, name: &str, value: &mut dyn FnMut(&mut ChildSpawnerCommands)| {
                        d.spawn(Node { height: s.px(33.0), flex_shrink: 0.0, ..self.row(7.0) }).with_children(|r| {
                            self.say(r, name, self.text(19.0), look::DIM);
                            value(r);
                        });
                    };
                    let words = |r: &mut ChildSpawnerCommands, t: &str| {
                        r.spawn((Text::new(t), self.text(19.0), TextColor(look::LINEN), TextLayout::new(Justify::Left, LineBreak::NoWrap), FocusPolicy::Pass));
                    };
                    if tech.done || tech.begun {
                        fact(d, if tech.done { "Researched at" } else { "Under way at" }, &mut |r| words(r, &group.place));
                    } else {
                        fact(d, "Research at", &mut |r| words(r, &group.place));
                        fact(d, "Cost", &mut |r| self.price(r, &tech.cost, 19.0, look::LINEN));
                        fact(d, "Time", &mut |r| words(r, &minutes(tech.seconds)));
                    }
                });
            });
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_read_like_a_clock() {
        assert_eq!(minutes(60.0), "1:00");
        assert_eq!(minutes(766.4), "12:46");
        assert_eq!(minutes(-3.0), "0:00");
    }
}
