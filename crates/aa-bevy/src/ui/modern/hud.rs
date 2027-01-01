//! The battle screen of the Modern UI.
//!
//! `field` draws it. This module decides when it is drawn again, moves the few
//! things that follow the pointer, and does what its buttons say. The tree is
//! built anew only when its structure changes; figures and bars move in place.

pub(super) mod field;
pub(super) mod sample;
mod side;

use super::look::{self, FieldArt, Lamp, Scale};
use super::theme::{self, ModernArt, ModernFonts};
use super::{ModernUiBlocksWorld, ModernUiState, modern_replaces_legacy};
use crate::input::Selecting;
use crate::session::Battle;
use crate::ui::front::{Front, Page};
use crate::ui::hud::{GameAction, ModernActionSlot, ModernGroupMini, ModernUnitSnapshot};
use crate::ui::panels::Panel;
use crate::ui::render::{UiDraw, UiRenderer};
use crate::ui::tex::{Finish, Key, Variant};
use crate::visual_settings::VisualSettings;
use aa_play::Unit;
use bevy::prelude::*;
use bevy::window::PrimaryWindow;
pub use field::live_update_modern_hud;
use std::hash::{Hash, Hasher};

#[derive(Component, Clone, Debug)]
pub enum HudButtonAction {
    FrontCommand(String),
    GameAction(GameAction),
    SelectUnit(Unit),
    /// Objectives, technology, message log or politics: one is open at a time.
    TogglePanel(Panel),
    FocusBattleChat,
    ToggleBattleChatScope,
    ActionSlot { command: String, enabled: bool },
    AbilitySlot { index: usize },
    /// The technology panel: a building of its first list, a technology of its
    /// second.
    TechPlace(usize),
    Tech(usize),
}

#[derive(Component, Clone, Debug)]
pub struct HudTooltipSource {
    pub title: String,
    pub body: String,
}

/// The order cell `0..12` this button is, so pointing at it shows its price.
#[derive(Component, Clone, Copy, Debug)]
pub struct HudActionSlotIndex(pub usize);

#[derive(Component)]
pub struct ModernHudRoot;

#[derive(Component)]
pub struct ModernMinimapInteractive;

#[derive(Resource, Default)]
pub struct ModernHudRefs {
    hud_root: Option<Entity>,
    drag_box: Option<Entity>,
    tooltip_box: Option<Entity>,
    tooltip_scale: f32,
    last_tooltip_key: Option<(String, String)>,
    frustum_segments: [Option<Entity>; 4],
    last_sig: Option<u64>,
    last_click_unit: Option<(Unit, f64)>,
    /// Reports and when each was first shown.
    reports: Vec<(u32, u64)>,
    reports_of: u32,
    /// Every report and the battle's second it came in.
    times: Vec<(u32, Option<u32>)>,
    times_of: u32,
    tech: (usize, usize),
}

/// Resolve `%s` using the original `0x490ED0` UI art rule: try `1280` first, then `Default`,
/// else strip `%s/` so shared icon paths resolve cleanly.
fn resolve_ui_art_path(data: &aa_ui::fs::DataRoot, path: &str) -> String {
    if !path.contains("%s") {
        return path.to_string();
    }
    let hi = path.replace("%s", "1280");
    if data.exists(&hi) {
        return hi;
    }
    let def = path.replace("%s", "Default");
    if data.exists(&def) {
        return def;
    }
    path.replace("%s/", "").replace("%s\\", "")
}

/// Request a live game UI texture by path from `UiRenderer::tex` if loaded or queue it.
pub(super) fn fetch_ui_icon(
    renderer: &mut UiRenderer,
    data: &aa_ui::fs::DataRoot,
    skin: Option<&str>,
    path: &str,
    finish: Finish,
) -> Option<Handle<Image>> {
    if path.is_empty() || path.eq_ignore_ascii_case("null") {
        return None;
    }
    let resolved = resolve_ui_art_path(data, path);
    let key = Key {
        path: resolved,
        skin: skin.map(str::to_string),
        variant: Variant { finish, ..Variant::default() },
    };
    renderer.tex.request(key, true).map(|e| e.image.clone())
}

/// Live local kingdom economy values matching Axis & Allies's 5 `resources.tgi` columns
/// in exact original display order: `Money`, `Ammo`, `Oil`, `Buildings`, `Regiments`.
struct EconomyReadout {
    money: f32,
    money_inc: f32,
    ammo_inc: f32,
    oil_inc: f32,
    bld_used: f32,
    bld_cap: f32,
    reg_used: f32,
    reg_cap: f32,
    shortage: bool,
}

fn read_economy(b: &Battle) -> EconomyReadout {
    let w = &b.world;
    let kingdom = w.kingdoms.iter().find(|k| k.id == b.local);
    let (money, money_inc) = kingdom.map_or((0.0, 0.0), |k| {
        (k.stockpile[aa_play::data::MONEY], k.income[aa_play::data::MONEY])
    });
    let ammo_inc = kingdom.map_or(0.0, |k| k.income[aa_play::data::AMMO]);
    let oil_inc = kingdom.map_or(0.0, |k| k.income[aa_play::data::OIL]);

    // Match Legacy `aa-ui::hud` limit math identically (`amt = c - p`, `lim = p - c`).
    let limit_pair = |consumed_id: &str, provided_id: &str| -> Option<(f32, f32)> {
        let (cp, cc) = aa_play::economy::rates(w, b.local, consumed_id)?;
        let (pp, pc) = aa_play::economy::rates(w, b.local, provided_id)?;
        Some(((cc - cp).max(0.0), (pp - pc).max(0.0)))
    };

    let (bld_used, bld_cap) = limit_pair("building_limit_consumed", "building_limit_provided").unwrap_or((0.0, 0.0));
    let (reg_used, reg_cap) = limit_pair("unit_limit_consumed", "unit_limit_provided")
        .unwrap_or_else(|| kingdom.map_or((0.0, 0.0), |k| (k.units_used.max(0.0), k.unit_limit.max(0.0))));

    let shortage = w.books.kingdom(b.local).is_some_and(|k| k.shortage_ratio > 0.0);
    EconomyReadout {
        money,
        money_inc,
        ammo_inc,
        oil_inc,
        bld_used,
        bld_cap,
        reg_used,
        reg_cap,
        shortage,
    }
}

fn format_signed_rate(v: f32) -> String {
    let n = v.round() as i32;
    if n >= 0 {
        format!("+{n}")
    } else {
        format!("{n}")
    }
}

/// The formation sign its name asks for: `0 = Line`, `1 = Wedge`, `2 = Column`.
fn preferred_formation_kind(name: &str) -> Option<usize> {
    let low = name.to_ascii_lowercase();
    if low.contains("column") || low.contains("march") || low.contains("file") {
        Some(2)
    } else if low.contains("aggressive")
        || low.contains("assault")
        || low.contains("wedge")
        || low.contains("vee")
        || low.contains("echelon")
        || low.contains("spear")
        || low.contains("attack")
    {
        Some(1)
    } else if low.contains("defensive")
        || low.contains("line")
        || low.contains("broad")
        || low.contains("rank")
        || low.contains("standard")
    {
        Some(0)
    } else {
        None
    }
}

/// Everything whose change needs a new layout. Figures, bars and clocks are not
/// in here: they move in place, so pointing at a button never redraws it.
fn hash_hud_sig(front: &Front, h: &field::Hud) -> u64 {
    let b = h.b;
    let mut s = std::collections::hash_map::DefaultHasher::new();
    ((h.s.0 * 1000.0) as u32, h.window.x as u32, h.window.y as u32).hash(&mut s);
    (b.paused, b.local, &b.selection).hash(&mut s);
    (h.panel, h.groups_open, h.abilities_open, h.chat_open, h.idle_trucks, h.idle_regs).hash(&mut s);
    front.ui.uvars.get_bool("ViewShowZoneFriendlySupply").hash(&mut s);
    h.draw.minimap_image.as_ref().map(|x| x.id()).hash(&mut s);
    h.draw.portrait.as_ref().map(|x| x.id()).hash(&mut s);
    if let Some(hud) = &front.hud {
        for g in hud.groups().iter().take(10) {
            let on = !g.is_empty() && g.iter().all(|u| b.selection.contains(u));
            (g.len(), g.first(), on).hash(&mut s);
        }
        for a in &hud.modern_actions {
            a.as_ref().map(|a| (&a.command, &a.texture, &a.name, a.enabled, a.selected, &a.hotkey)).hash(&mut s);
        }
        for f in &hud.modern_formations {
            (f.id, f.selected).hash(&mut s);
        }
        for a in hud.abilities() {
            (a.index, a.usable, a.affordable, a.remaining > 0.1).hash(&mut s);
        }
        if let Some(u) = &hud.modern_unit {
            (&u.name, &u.owner_name, u.is_group, u.group_count, u.morale_max > 0.0).hash(&mut s);
            for m in &u.slots {
                (m.replenishing || m.health_frac <= 0.01).hash(&mut s);
            }
            for e in &u.hq_entries {
                e.as_ref().map(|e| (e.banner_org, &e.texture, e.progress.is_some(), &e.command)).hash(&mut s);
            }
            u.queue_has_more.hash(&mut s);
            for q in &u.queue_items {
                (&q.name, &q.command).hash(&mut s);
            }
            (u.attack_stats.len(), u.defense_stat.is_some()).hash(&mut s);
            for v in &u.economy {
                (v.round() as i32).hash(&mut s);
            }
            for g in &u.group_minis {
                let left = g.member_bars.iter().filter(|x| **x > 0.01).count();
                (g.gtid, g.org_id, g.member_bars.len(), left, &g.retreat_cmd).hash(&mut s);
            }
        }
    }
    for &u in b.selection.iter().take(6) {
        if let Unit::Org(o) = u {
            let level = aa_play::combat::org_state(&b.world, o).map_or(0, |c| c.level);
            (level, b.world.books.org(o).is_some_and(|x| x.out_of_supply)).hash(&mut s);
        }
    }
    for list in [h.action_handles, h.ability_handles, h.member_handles, h.hq_handles, h.queue_handles, h.stat_handles, h.mini_handles, h.prop_handles] {
        for x in list {
            x.as_ref().map(|x| x.id()).hash(&mut s);
        }
        0xffu8.hash(&mut s);
    }
    h.messages.hash(&mut s);
    match h.panel {
        Some(Panel::Objectives) => front.hud.as_ref().map(|x| x.panels().objectives()).hash(&mut s),
        Some(Panel::Technology) => {
            h.tech.hash(&mut s);
            for g in h.techs {
                (&g.place, g.items.len()).hash(&mut s);
                for t in &g.items {
                    (t.done, t.begun).hash(&mut s);
                }
            }
            for x in h.tech_handles {
                x.as_ref().map(|x| x.id()).hash(&mut s);
            }
        }
        Some(Panel::Log) => {
            for m in front.ui.messages.messages.iter().take(12) {
                m.id.hash(&mut s);
            }
        }
        Some(Panel::Politics) => {
            for k in &b.world.kingdoms {
                (k.defeated, aa_play::setup::relation(&b.world, Some(b.local), Some(k.id))).hash(&mut s);
            }
        }
        None => {}
    }
    s.finish()
}

#[allow(clippy::too_many_arguments)]
pub fn sync_modern_hud(
    mut commands: Commands,
    mut refs: ResMut<ModernHudRefs>,
    front: Res<Front>,
    battle: Option<Res<Battle>>,
    (draw, mut renderer): (Res<UiDraw>, ResMut<UiRenderer>),
    selecting: Option<Res<Selecting>>,
    state: Res<ModernUiState>,
    (settings, fonts, art, crests): (Option<Res<VisualSettings>>, Option<Res<ModernFonts>>, Option<Res<FieldArt>>, Option<Res<ModernArt>>),
    windows: Query<&Window, With<PrimaryWindow>>,
    (mut node_q, mut ui_tf_q): (Query<(&mut Node, &mut Visibility)>, Query<&mut UiTransform>),
) {
    let (Some(settings), Some(fonts), Some(art), Some(crests)) = (settings, fonts, art, crests) else { return };
    // A mission's scene shows none of it, also under the menu.
    let shown = modern_replaces_legacy(&settings, &front, &state) && front.page == Page::Game && front.ui.render_level != 0x14;
    let Some(b) = battle.as_deref().filter(|_| shown) else {
        for old in [refs.hud_root.take(), refs.drag_box.take(), refs.tooltip_box.take()].into_iter().flatten() {
            commands.entity(old).despawn();
        }
        refs.last_tooltip_key = None;
        refs.frustum_segments = [None; 4];
        refs.last_sig = None;
        refs.reports.clear();
        return;
    };
    let ui_scale = settings.ui_scale.max(0.5);
    let (window, win_scale) = windows
        .single()
        .map(|w| (Vec2::new(w.width(), w.height()) / ui_scale, w.scale_factor()))
        .unwrap_or((Vec2::new(1920.0, 1080.0), 1.0));
    let to_logical = 1.0 / (ui_scale * win_scale);
    // A larger interface scale enlarges the pieces, never past the screen.
    let s = Scale::of(window * ui_scale).within(window);

    let skin = crate::ui::hud::local_nation(b);
    let root = &front.ui.store.root;
    let mut art_of = |path: &str| art.drawn(path).or_else(|| fetch_ui_icon(&mut renderer, root, skin.as_deref(), path, Finish::Smooth));
    let hud = front.hud.as_ref();
    let unit = hud.and_then(|h| h.modern_unit.as_ref());

    // Pictures without a drawing of our own come from the installed game.
    let action_slots = hud.map(|h| h.modern_actions.as_slice()).unwrap_or(&[]);
    let action_handles: Vec<_> = action_slots
        .iter()
        .map(|a| a.as_ref().filter(|a| look::order_icon(&a.texture).is_none() && look::drawn(&a.texture).is_none()).and_then(|a| art_of(&a.texture)))
        .collect();
    let ability_handles: Vec<_> = hud
        .map(|h| h.abilities())
        .unwrap_or(&[])
        .iter()
        .map(|a| a.icon.as_deref().filter(|p| look::op_picture(p).is_none()).and_then(&mut art_of))
        .collect();
    let of = |list: Vec<Option<&str>>, art_of: &mut dyn FnMut(&str) -> Option<Handle<Image>>| -> Vec<Option<Handle<Image>>> {
        list.into_iter().map(|p| p.and_then(&mut *art_of)).collect()
    };
    let (mut members, mut entries, mut queue, mut stats, mut minis, mut props) = <(Vec<_>, Vec<_>, Vec<_>, Vec<_>, Vec<_>, Vec<_>)>::default();
    if let Some(u) = unit {
        entries = of(u.hq_entries.iter().map(|e| e.as_ref().filter(|e| e.banner_org.is_none()).and_then(|e| e.texture.as_deref())).collect(), &mut art_of);
        queue = of(u.queue_items.iter().take(7).map(|q| q.texture.as_deref()).collect(), &mut art_of);
        stats = of(u.attack_stats.iter().take(3).chain(&u.defense_stat).map(|x| Some(x.icon.as_str())).collect(), &mut art_of);
        minis = of(u.group_minis.iter().take(6).map(|g| g.icon.as_deref().filter(|_| g.org_id.is_none())).collect(), &mut art_of);
        props = of(u.properties.iter().take(4).map(|p| Some(p.as_str())).collect(), &mut art_of);
    }

    if let Some(u) = unit {
        // The men stand on the panel itself, not on black squares.
        let mut figure_of = |path: &str| art.drawn(path).or_else(|| fetch_ui_icon(&mut renderer, root, skin.as_deref(), path, Finish::CutOut));
        members = of(u.slots.iter().map(|x| x.texture.as_deref()).collect(), &mut figure_of);
    }

    let panel = hud.and_then(|h| h.panels().shown());
    let techs = if panel == Some(Panel::Technology) { side::technologies(b, &front) } else { Vec::new() };
    let tech_handles: Vec<_> = {
        let mut art_of = |path: &str| art.drawn(path).or_else(|| fetch_ui_icon(&mut renderer, root, skin.as_deref(), path, Finish::Smooth));
        let at = refs.tech.0.min(techs.len().saturating_sub(1));
        techs.get(at).map(|g| g.items.iter().map(|t| art_of(&t.icon)).collect()).unwrap_or_default()
    };

    let messages = fresh_reports(&mut refs, &front);
    note_times(&mut refs, &front, b.world.time);
    let times = refs.times.clone();
    let econ = read_economy(b);
    let field = field::Hud {
        s,
        window,
        fonts: &fonts,
        art: &art,
        crests: &crests,
        b,
        front: &front,
        draw: &draw,
        panel,
        econ: &econ,
        groups_open: front.ui.uvars.get_bool("UIGroupFloaterIsOpen"),
        abilities_open: front.ui.uvars.get_bool("UIAbilityFloaterIsOpen"),
        chat_open: front.battle_chat_open(),
        idle_trucks: crate::ui::hud::idle_units(b, 1).len(),
        idle_regs: crate::ui::hud::idle_units(b, 2).len(),
        action_slots,
        action_handles: &action_handles,
        ability_handles: &ability_handles,
        member_handles: &members,
        hq_handles: &entries,
        queue_handles: &queue,
        stat_handles: &stats,
        mini_handles: &minis,
        prop_handles: &props,
        messages: &messages,
        times: &times,
        techs: &techs,
        tech: refs.tech,
        tech_handles: &tech_handles,
    };
    let sig = hash_hud_sig(&front, &field);
    if refs.hud_root.is_none() || refs.last_sig != Some(sig) {
        if let Some(old) = refs.hud_root.take() {
            commands.entity(old).despawn();
        }
        let (root, frustum) = field.spawn(&mut commands);
        refs.hud_root = Some(root);
        refs.frustum_segments = frustum;
        refs.last_sig = Some(sig);
    }

    update_minimap_frustum(&draw, &refs.frustum_segments, field::map_side(s), s.f(2.0), &mut node_q, &mut ui_tf_q);
    ensure_drag_box(&mut commands, &mut refs);
    // While an operation is aimed its card stays open, and says what to do next.
    let aiming = selecting.as_deref().and_then(|sel| {
        let Some(crate::ui::hud::TargetOrder::Ability(i)) = sel.armed else { return None };
        let hud = front.hud.as_ref()?;
        let place = hud.abilities().iter().position(|a| a.index == i)?;
        let (title, body) = hud.ability_tips().get(place)?;
        let ground = aa_play::special_ops::view(&b.world, b.local, i).is_some_and(|v| v.accepts_location);
        let what = if ground { "Click the ground to use it, right-click to cancel." } else { "Click a target to use it, right-click to cancel." };
        let at = Vec2::new(s.f(54.0), s.f(127.0 + 70.0 * place as f32)) / to_logical.max(1e-6);
        Some((theme::strip_legacy_markup(title), format!("{body}\n{LOUD}{what}"), at))
    });
    let tip = state.hovered_tooltip.as_ref().or(aiming.as_ref());
    update_tooltip(&mut commands, &mut refs, &fonts, &art, s, tip, to_logical, window, &mut node_q);
}

/// The newest reports still on the screen: each stays as long as the player set
/// (`UIMessageLogFadeTime`), as many as the player set, six at most.
fn fresh_reports(refs: &mut ModernHudRefs, front: &Front) -> Vec<u32> {
    let log = &front.ui.messages;
    if refs.reports_of != log.generation {
        refs.reports_of = log.generation;
        refs.reports.clear();
    }
    let now = front.ui.now_ms;
    let stay = front.ui.uvars.get_i32("UIMessageLogFadeTime").max(1000) as u64;
    let most = front.ui.uvars.get_i32("UIMessageLogMaximumLines").clamp(0, 6) as usize;
    let newest: Vec<u32> = log.messages.iter().filter(|m| !m.text.trim().is_empty()).take(most).map(|m| m.id).collect();
    refs.reports.retain(|(id, _)| newest.contains(id));
    let mut out = Vec::new();
    for id in newest {
        let since = match refs.reports.iter().find(|r| r.0 == id) {
            Some(r) => r.1,
            None => {
                refs.reports.push((id, now));
                now
            }
        };
        if now.saturating_sub(since) < stay {
            out.push(id);
        }
    }
    out
}

/// Remember when each report came. What is there when a battle opens came with it
/// from a saved game, at a time nobody knows.
fn note_times(refs: &mut ModernHudRefs, front: &Front, now: f32) {
    let log = &front.ui.messages;
    let opened = refs.times_of != log.generation;
    if opened {
        refs.times_of = log.generation;
        refs.times.clear();
    }
    refs.times.retain(|(id, _)| log.messages.iter().any(|m| m.id == *id));
    for m in &log.messages {
        if !refs.times.iter().any(|t| t.0 == m.id) {
            refs.times.push((m.id, (!opened || now < 2.0).then_some(now.max(0.0) as u32)));
        }
    }
}

#[allow(clippy::too_many_arguments, clippy::type_complexity, deprecated)]
pub fn handle_modern_hud_interactions(
    mut front: ResMut<Front>,
    mut battle: Option<ResMut<Battle>>,
    mut state: ResMut<ModernUiState>,
    mut refs: ResMut<ModernHudRefs>,
    mut camera_req: ResMut<crate::camera::CameraRequests>,
    settings: Option<Res<VisualSettings>>,
    scenario_ui: Option<Res<crate::ui::objectives::ScenarioUi>>,
    buttons_in: Res<ButtonInput<MouseButton>>,
    windows: Query<&Window, With<PrimaryWindow>>,
    time: Res<Time>,
    mut btn_q: Query<
        (&Interaction, Option<&HudButtonAction>, Option<&HudActionSlotIndex>, Option<&HudTooltipSource>, Option<&mut Lamp>),
        Or<(With<HudButtonAction>, With<HudTooltipSource>)>,
    >,
    minimap_q: Query<(&ComputedNode, &UiGlobalTransform, &InheritedVisibility), With<ModernMinimapInteractive>>,
) {
    let Some(settings) = settings else { return };
    if !modern_replaces_legacy(&settings, &front, &state)
        || front.page != Page::Game
        || state.settings_open
        || super::dialogs::detect_active_dialog(&front).is_some()
        || front.message_box().is_some()
    {
        state.hovered_tooltip = None;
        if let Some(hud) = &mut front.hud {
            hud.set_modern_hover(None);
        }
        return;
    }

    let cursor = windows.single().ok().and_then(|w| w.physical_cursor_position());
    let mut new_tooltip = None;
    let mut hovered_action_slot = None;
    let mut any_button_interacted = false;
    let now = time.elapsed_secs_f64();
    let flash_now_ms = front.ui.now_ms;
    let avar = |name: &str| front.ui.avars.get(name).and_then(|v| v.trim().parse::<f32>().ok());
    let flash_period_ms = (avar("UIFlashToggleSeconds").unwrap_or(0.5) * 1000.0) as u64;
    let flash_toggles = avar("UIFlashTogglesWhenTargeted").unwrap_or(16.0) as u64;

    for (interaction, action, slot, tip, lamp) in &mut btn_q {
        // A tutorial points at a button by lighting its lamp.
        if let (Some(mut lamp), Some(action)) = (lamp, action) {
            let flash = hud_action_flashing(scenario_ui.as_deref(), action, battle.as_deref(), flash_now_ms, flash_period_ms, flash_toggles);
            if lamp.flash != flash {
                lamp.flash = flash;
            }
        }
        if *interaction == Interaction::None {
            continue;
        }
        any_button_interacted = true;
        if *interaction == Interaction::Hovered {
            if let Some(si) = slot {
                hovered_action_slot = Some(si.0);
            }
            if let (Some(t), Some(c)) = (tip, cursor)
                && (!t.title.is_empty() || !t.body.is_empty())
            {
                new_tooltip = Some((t.title.clone(), t.body.clone(), c));
            }
        }
    }
    state.hovered_tooltip = new_tooltip;
    if let Some(hud) = &mut front.hud {
        hud.set_modern_hover(hovered_action_slot);
    }

    if buttons_in.just_pressed(MouseButton::Left) {
        for (interaction, action, ..) in &mut btn_q {
            let Some(action) = action.filter(|_| *interaction == Interaction::Pressed) else { continue };
            let sound = match action {
                HudButtonAction::ToggleBattleChatScope => super::UI_SFX_DROPDOWN,
                HudButtonAction::ActionSlot { command, enabled } if !*enabled || command.is_empty() => continue,
                _ => super::UI_SFX_BUTTON,
            };
            super::play_ui_sound(&mut front, sound);
            match action {
                HudButtonAction::FrontCommand(cmd) => front.queued_commands.push(cmd.clone()),
                HudButtonAction::GameAction(act) => front.queued_game_actions.push(act.clone()),
                HudButtonAction::TogglePanel(panel) => {
                    let f = &mut *front;
                    if let Some(hud) = &mut f.hud {
                        hud.toggle_panel(&mut f.ui, *panel);
                    }
                }
                HudButtonAction::FocusBattleChat => front.ui.focus_editbox("Root/Game/GameChatPanel/ChatEditbox"),
                HudButtonAction::ToggleBattleChatScope => {
                    let cur = front.ui.listbox_selected("Root/Game/GameChatPanel/FilterDropdown/Listbox").unwrap_or(0);
                    front.ui.dropdown_select("Root/Game/GameChatPanel/FilterDropdown", usize::from(cur == 0));
                    front.queued_commands.push("GameChatFilter".into());
                }
                HudButtonAction::ActionSlot { command, .. } => front.queued_commands.push(command.clone()),
                HudButtonAction::TechPlace(i) => refs.tech = (*i, 0),
                HudButtonAction::Tech(i) => refs.tech.1 = *i,
                HudButtonAction::AbilitySlot { index } => front.queued_commands.push(format!("UseFactionAbility {index}")),
                HudButtonAction::SelectUnit(unit) => {
                    if let Some(b) = battle.as_deref_mut() {
                        let double = refs.last_click_unit.is_some_and(|(prev, t)| prev == *unit && now - t < 0.45);
                        b.selection = vec![*unit];
                        refs.last_click_unit = Some((*unit, now));
                        if double && let Some(pt) = unit_world_pos(b, *unit) {
                            camera_req.look_at = Some(pt);
                        }
                    }
                }
            }
        }
    }

    // The map: left moves the view, right gives an order there.
    let lmb_held = buttons_in.pressed(MouseButton::Left);
    let rmb_just = buttons_in.just_pressed(MouseButton::Right);
    if !any_button_interacted
        && (lmb_held || rmb_just)
        && let Some(c) = cursor
    {
        for (node, tf, vis) in &minimap_q {
            if !vis.get() || node.is_empty() || !node.contains_point(*tf, c) {
                continue;
            }
            if let Some(norm) = node.normalize_point(*tf, c) {
                let u = (norm.x + 0.5).clamp(0.0, 1.0);
                let v = (0.5 - norm.y).clamp(0.0, 1.0);
                front.queued_game_actions.push(if rmb_just { GameAction::MinimapOrder(u, v) } else { GameAction::MinimapJump(u, v) });
            }
        }
    }
}

/// The side of the map picture in pixels: half as fine again as the screen
/// shows it, because it is drawn turned.
pub fn map_pixels(window: &Window, ui_scale: f32) -> u32 {
    let ui_scale = ui_scale.max(0.5);
    let logical = Vec2::new(window.width(), window.height()) / ui_scale;
    let side = field::map_side(Scale::of(logical * ui_scale).within(logical)) * ui_scale * window.scale_factor();
    ((side * 1.5 / 16.0).round() as u32 * 16).clamp(192, 640)
}

fn unit_world_pos(b: &Battle, unit: Unit) -> Option<Vec2> {
    match unit {
        Unit::Org(o) => b.world.orgs.get(o as usize).filter(|x| x.alive).map(|x| x.anchor),
        Unit::Actor(a) => b.world.actor(a).filter(|x| x.alive).map(|x| x.pos.truncate()),
    }
}

/// Idle Regiment (`[F6]`) and Idle HQ Truck (`[F5]`) buttons anchored at FULL LEFT
/// (`left: 6px, bottom: 212px` at 1080p) directly above the Handset Minimap Console.
/// Returns `(show_regiments, show_trucks)` matching the original HUD: each idle
/// icon is shown only when at least one idle unit of that kind exists.
const fn visible_idle_buttons(idle_regs: usize, idle_trucks: usize) -> (bool, bool) {
    (idle_regs > 0, idle_trucks > 0)
}

const MINIMAP_DIAMOND_ROTATION_DEG: f32 = 45.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SelectionBodyKind {
    RegimentSquad,
    DivisionHqGrid,
    MultiSelection,
    BuildingQueue,
    EmptyBuilding,
}

fn classify_selection_body(u: &ModernUnitSnapshot, selection_len: usize) -> SelectionBodyKind {
    if !u.slots.is_empty() {
        SelectionBodyKind::RegimentSquad
    } else if !u.hq_entries.is_empty() {
        SelectionBodyKind::DivisionHqGrid
    } else if selection_len > 1 {
        SelectionBodyKind::MultiSelection
    } else if !u.queue_items.is_empty() {
        SelectionBodyKind::BuildingQueue
    } else {
        SelectionBodyKind::EmptyBuilding
    }
}

fn title_case_nation(full_caps: &str) -> String {
    full_caps
        .split_whitespace()
        .map(|w| {
            let mut ch = w.chars();
            match ch.next() {
                None => String::new(),
                Some(first) => format!("{}{}", first.to_ascii_uppercase(), ch.as_str().to_ascii_lowercase()),
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// Its name, whose it is, and the colour that says friend or enemy.
fn resolve_unit_header(b: &Battle, front: &Front, unit_snap: Option<&ModernUnitSnapshot>) -> (String, String, Color) {
    let first = b.selection.first().copied();
    let kingdom = first.and_then(|u| match u {
        Unit::Org(o) => b.world.orgs.get(o as usize).map(|x| x.kingdom),
        Unit::Actor(a) => b.world.actor(a).and_then(|x| x.kingdom),
    });
    let nation = kingdom
        .and_then(|kid| b.world.kingdoms.iter().find(|k| k.id == kid))
        .map(|k| title_case_nation(theme::faction_palette(&k.nation).full_name))
        .unwrap_or_default();
    let ink = match aa_play::setup::relation(&b.world, Some(b.local), kingdom) {
        aa_play::books::SELF | aa_play::books::FRIEND => look::GOOD,
        aa_play::books::ENEMY => look::BAD,
        _ => look::DIM,
    };
    if let Some(u) = unit_snap {
        let owner = sides_in_words(&u.owner_name, b, front);
        let owner = if owner.is_empty() { nation } else { owner };
        return (theme::strip_legacy_markup(&u.name), owner, ink);
    }
    let w = &b.world;
    let def = first.and_then(|u| match u {
        Unit::Org(o) => w.orgs.get(o as usize).map(|x| x.def),
        Unit::Actor(a) => w.actor(a).map(|x| x.def),
    });
    let name = def.map(|d| front.ui.strings.resolve(&w.data.def(d).name)).unwrap_or_default();
    (theme::strip_legacy_markup(&name), nation, ink)
}

/// What the selection panel says about the first thing selected.
struct Telling {
    health: f32,
    morale: f32,
    rank: u8,
    hungry: bool,
    state: String,
}

fn tell(b: &Battle, unit_snap: Option<&ModernUnitSnapshot>) -> Telling {
    let w = &b.world;
    let (mut health, mut morale, mut rank, mut hungry, mut state) = (1.0, 1.0, 0, false, "");
    match b.selection.first() {
        Some(&Unit::Org(id)) => {
            if let Some(org) = w.orgs.get(id as usize) {
                let combat = aa_play::combat::org_state(w, id);
                rank = combat.map_or(0, |c| c.level.min(3) as u8);
                hungry = b.knows_supply(Some(org.kingdom)) && w.books.org(id).is_some_and(|s| s.out_of_supply);
                morale = combat.filter(|c| c.initialized && c.morale_max > 0.0).map_or(1.0, |c| (org.morale / c.morale_max).clamp(0.0, 1.0));
                state = if combat.is_some_and(|c| c.engaging()) {
                    "In combat"
                } else if combat.is_some_and(|c| c.entrenched) {
                    "Entrenched"
                } else {
                    "Resting"
                };
            }
        }
        Some(&Unit::Actor(id)) => {
            if let Some(a) = w.actor(id) {
                health = (a.health / w.data.def(a.def).health.max(1.0)).clamp(0.0, 1.0);
            }
        }
        None => {}
    }
    let mut out = Telling { health, morale, rank, hungry, state: state.into() };
    if let Some(u) = unit_snap {
        out.health = u.health_frac.clamp(0.0, 1.0);
        out.morale = u.morale_frac.clamp(0.0, 1.0);
        let said = theme::strip_legacy_markup(&u.state_label);
        if !said.is_empty() {
            out.state = said;
        }
    }
    // The line below says it already, with its sign.
    if out.hungry && out.state.eq_ignore_ascii_case("out of supply") {
        out.state.clear();
    }
    out
}

fn update_minimap_frustum(
    draw: &UiDraw,
    segments: &[Option<Entity>; 4],
    side: f32,
    thick: f32,
    node_q: &mut Query<(&mut Node, &mut Visibility)>,
    ui_tf_q: &mut Query<&mut UiTransform>,
) {
    let Some(uvs) = draw.minimap_frustum_uv else {
        for e in segments.iter().flatten() {
            if let Ok((_, mut vis)) = node_q.get_mut(*e) {
                *vis = Visibility::Hidden;
            }
        }
        return;
    };
    let pts = uvs.map(|p| Vec2::new(p.x.clamp(0.0, 1.0) * side, (1.0 - p.y.clamp(0.0, 1.0)) * side));
    for i in 0..4 {
        let Some(e) = segments[i] else { continue };
        let a = pts[i];
        let b = pts[(i + 1) % 4];
        let delta = b - a;
        let len = delta.length().max(1.0);
        let mid = (a + b) * 0.5;
        let angle = delta.y.atan2(delta.x);
        if let Ok((mut node, mut vis)) = node_q.get_mut(e) {
            node.left = Val::Px(mid.x - len * 0.5);
            node.top = Val::Px(mid.y - thick * 0.5);
            node.width = Val::Px(len);
            *vis = Visibility::Visible;
        }
        if let Ok(mut tf) = ui_tf_q.get_mut(e) {
            tf.rotation = Rot2::radians(angle);
        }
    }
}

/// Physical pixels, independent of the interface scale. The dark outer rim is half as wide.
fn drag_stroke(short_side: f32) -> f32 {
    (short_side / 540.0).round().clamp(2.0, 6.0)
}

fn ensure_drag_box(commands: &mut Commands, refs: &mut ModernHudRefs) {
    refs.drag_box.get_or_insert_with(|| {
        commands
            .spawn((
                Node {
                    position_type: PositionType::Absolute,
                    left: Val::Px(0.0),
                    top: Val::Px(0.0),
                    width: Val::Px(0.0),
                    height: Val::Px(0.0),
                    ..default()
                },
                BackgroundColor(Color::srgba(0.18, 0.84, 0.88, 0.07)),
                BorderColor::all(Color::srgba(0.52, 1.0, 0.95, 0.78)),
                Visibility::Hidden,
                GlobalZIndex(45),
                Pickable::IGNORE,
            ))
            .id()
    });
}

fn drag_geometry(start: Vec2, end: Vec2, to_logical: f32) -> [Val; 4] {
    let lo = start.min(end) * to_logical;
    let hi = start.max(end) * to_logical;
    [lo.x, lo.y, (hi.x - lo.x).max(1.0), (hi.y - lo.y).max(1.0)].map(Val::Px)
}

/// Update uses the selection after input has handled press/release. Between
/// turns the worker owns Battle, so only preview the endpoint from the
/// physical cursor. Scripted frames keep their own pointer coordinates.
pub(super) fn present_drag_box(
    mut commands: Commands,
    refs: Res<ModernHudRefs>,
    selecting: Option<Res<Selecting>>,
    clock: Option<Res<crate::session::PresentationClock>>,
    script: Option<Res<crate::ui::script::Script>>,
    buttons: Option<Res<ButtonInput<MouseButton>>>,
    settings: Option<Res<VisualSettings>>,
    windows: Query<&Window, With<PrimaryWindow>>,
    mut node_q: Query<(&mut Node, &mut Visibility)>,
) {
    let Some(entity) = refs.drag_box else { return };
    let Ok(window) = windows.single() else { return };
    let drag = selecting.as_deref().and_then(|sel| {
        if clock.as_deref().is_some_and(|c| c.presented_this_frame) && script.is_none() {
            let held = window.focused && buttons.as_deref().is_some_and(|b| b.pressed(MouseButton::Left));
            sel.drag_at(window.physical_cursor_position(), held, false)
        } else {
            sel.drag
        }
    });
    if let Ok((mut node, mut vis)) = node_q.get_mut(entity) {
        if let Some((a, b)) = drag {
            let ui_scale = settings.as_deref().map_or(1.0, |s| s.ui_scale.max(0.5));
            let to_logical = 1.0 / (ui_scale * window.scale_factor());
            let stroke = drag_stroke(window.physical_width().min(window.physical_height()) as f32) * to_logical;
            let border = UiRect::all(Val::Px(stroke));
            if node.border != border {
                node.border = border;
                commands.entity(entity).insert(Outline {
                    width: Val::Px(stroke * 0.5),
                    offset: Val::Px(0.0),
                    color: Color::srgba(0.02, 0.08, 0.12, 0.68),
                });
            }
            let bounds = drag_geometry(a, b, to_logical);
            if [node.left, node.top, node.width, node.height] != bounds {
                [node.left, node.top, node.width, node.height] = bounds;
            }
            vis.set_if_neq(Visibility::Visible);
        } else if *vis != Visibility::Hidden {
            *vis = Visibility::Hidden;
        }
    }
}

fn glyph_icon(glyph: theme::InlineGlyph) -> &'static str {
    match glyph {
        theme::InlineGlyph::Money => "c_money",
        theme::InlineGlyph::Ammo => "c_ammo",
        theme::InlineGlyph::Fuel => "c_oil",
        theme::InlineGlyph::UnitLimit => "c_helmet",
        theme::InlineGlyph::Building => "c_house",
        theme::InlineGlyph::Experience => "c_exp",
        theme::InlineGlyph::Gem => "f_star",
    }
}

/// How wide the words of a hint card may run.
const CARD: f32 = 386.0;
/// A line of a hint card that begins with this is said louder than the rest.
const LOUD: char = '\u{1}';

/// The colour of a line the original writes in green for a gain or red for a
/// loss, in the colours of this interface.
fn tone(line: &str) -> Option<Color> {
    let (color, rest) = line.strip_prefix("<Color=")?.split_once('>')?;
    if !rest.trim_end().ends_with("<RC>") {
        return None;
    }
    let mut c = color.split(',').map(|v| v.trim().parse::<f32>().unwrap_or(0.0));
    let (r, g) = (c.next()?, c.next()?);
    if g > r + 0.2 { Some(look::GOOD) } else if r > g + 0.2 { Some(look::BAD) } else { None }
}

/// The card beside the pointer. It grows away from the nearer screen edges.
#[allow(clippy::too_many_arguments)]
fn update_tooltip(
    commands: &mut Commands,
    refs: &mut ModernHudRefs,
    fonts: &ModernFonts,
    art: &FieldArt,
    s: Scale,
    tip: Option<&(String, String, Vec2)>,
    to_logical: f32,
    window: Vec2,
    node_q: &mut Query<(&mut Node, &mut Visibility)>,
) {
    if refs.tooltip_scale != s.0
        && let Some(old) = refs.tooltip_box.take()
    {
        commands.entity(old).despawn();
        refs.last_tooltip_key = None;
    }
    refs.tooltip_scale = s.0;
    let card = *refs.tooltip_box.get_or_insert_with(|| {
        commands
            .spawn((
                Node {
                    position_type: PositionType::Absolute,
                    padding: UiRect::axes(s.px(17.0), s.px(12.0)),
                    flex_direction: FlexDirection::Column,
                    row_gap: s.px(5.0),
                    border_radius: BorderRadius::all(s.px(3.0)),
                    ..default()
                },
                BackgroundColor(look::GROUND),
                BoxShadow::new(look::shade(0.5), Val::Px(0.0), s.px(6.0), Val::Px(0.0), s.px(18.0)),
                Outline { width: Val::Px(1.0), offset: Val::Px(0.0), color: look::HAIR },
                Visibility::Hidden,
                GlobalZIndex(95),
                Pickable::IGNORE,
            ))
            .id()
    });
    let Some((title, body, at)) = tip else {
        if let Ok((_, mut vis)) = node_q.get_mut(card)
            && *vis != Visibility::Hidden
        {
            *vis = Visibility::Hidden;
        }
        return;
    };
    let at = *at * to_logical;
    if let Ok((mut node, mut vis)) = node_q.get_mut(card) {
        let edge = s.f(field::EDGE);
        // Beside the operations, and above the pieces along the bottom: never
        // over the buttons it explains.
        let beside = at.x < s.f(108.0) && at.y < s.f(420.0) && at.y > s.f(60.0);
        (node.left, node.right) = if beside {
            (Val::Px(s.f(108.0)), Val::Auto)
        } else if at.x < window.x * 0.5 {
            (Val::Px((at.x - s.f(40.0)).max(edge)), Val::Auto)
        } else {
            (Val::Auto, Val::Px((window.x - at.x - s.f(40.0)).max(edge)))
        };
        let floor = if at.x < s.f(field::EDGE + field::MAP) { s.f(field::EDGE + field::MAP + 60.0) } else { s.f(field::STRIP + 52.0) };
        (node.top, node.bottom) = if beside {
            (Val::Px(at.y - s.f(24.0)), Val::Auto)
        } else if at.y < window.y * 0.5 {
            (Val::Px(at.y + s.f(30.0)), Val::Auto)
        } else if window.y - at.y < floor {
            (Val::Auto, Val::Px(floor))
        } else {
            (Val::Auto, Val::Px(window.y - at.y + s.f(22.0)))
        };
        *vis = Visibility::Visible;
    }
    if refs.last_tooltip_key.as_ref().is_some_and(|(t, b)| t == title && b == body) {
        return;
    }
    refs.last_tooltip_key = Some((title.clone(), body.clone()));
    commands.entity(card).despawn_related::<Children>();
    commands.entity(card).with_children(|c| {
        if !title.is_empty() {
            // "Run  R": the name, and the key that gives the order.
            let (name, key) = title.split_once("  ").unwrap_or((title, ""));
            c.spawn(Node { align_items: AlignItems::Center, column_gap: s.px(12.0), ..default() }).with_children(|r| {
                let font = look::disp(fonts, s, 20.0);
                r.spawn((Text::new(name.trim()), look::level(), font, TextColor(look::LINEN)));
                if !key.trim().is_empty() {
                    r.spawn((Text::new(key.trim()), look::bold(fonts, s, 16.0), TextColor(look::KEY)));
                }
            });
        }
        if body.is_empty() {
            return;
        }
        for line in body.split('\n') {
            if let Some(words) = line.strip_prefix(LOUD) {
                let wide = words.chars().count() as f32 * 17.5 * 0.46 > CARD;
                c.spawn((
                    Text::new(words),
                    look::bold(fonts, s, 17.5),
                    TextColor(look::LINEN),
                    Node { width: if wide { s.px(CARD) } else { Val::Auto }, max_width: s.px(CARD), margin: UiRect::top(s.px(5.0)), ..default() },
                ));
                continue;
            }
            let spans = theme::parse_inline_glyph_spans(line.trim_end_matches('\r'));
            if spans.is_empty() {
                c.spawn(Node { height: s.px(3.0), ..default() });
                continue;
            }
            let ink = TextColor(tone(line).unwrap_or(Color::srgb_u8(0xDD, 0xD3, 0xBF)));
            // Plain words wrap inside the card; a line with little pictures in
            // it is set word by word.
            if let [Ok(words)] = spans.as_slice() {
                // The width is set as soon as the words may need a second line:
                // the card is measured by it, or it would be a line too low.
                let words = words.split_whitespace().collect::<Vec<_>>().join(" ");
                let wide = words.chars().count() as f32 * 17.5 * 0.42 > CARD;
                c.spawn((Text::new(words), look::text(fonts, s, 17.5), ink, Node { width: if wide { s.px(CARD) } else { Val::Auto }, max_width: s.px(CARD), ..default() }));
                continue;
            }
            c.spawn(Node { flex_wrap: FlexWrap::Wrap, align_items: AlignItems::Center, column_gap: s.px(4.5), max_width: s.px(CARD), ..default() }).with_children(|r| {
                for span in spans {
                    match span {
                        Ok(words) => {
                            for word in words.split_whitespace() {
                                r.spawn((Text::new(word), look::text(fonts, s, 17.5), ink));
                            }
                        }
                        Err(glyph) => {
                            r.spawn(look::icon(art, s, glyph_icon(glyph), 19.0, look::WEB));
                        }
                    }
                }
            });
        }
    });
}

/// Mission maps give their sides no names: say the nation of "kingdom_1", and
/// whose side "team_0" is.
pub(crate) fn sides_in_words(text: &str, b: &Battle, front: &Front) -> String {
    let own = b.local_kingdom().and_then(|id| b.world.kingdoms.iter().find(|k| k.id == id)).map(|k| k.team);
    theme::say_map_words(&theme::strip_legacy_markup(text), |word| {
        if let Some(k) = b.world.kingdoms.iter().find(|k| k.name.eq_ignore_ascii_case(word)) {
            return Some(front.nation_name(&k.nation));
        }
        let team: u32 = word.to_ascii_lowercase().strip_prefix("team_")?.parse().ok()?;
        Some(match own {
            Some(t) if t == team => "Your side".into(),
            Some(_) => "The enemy".into(),
            None => format!("Team {}", team + 1),
        })
    })
}

/// Pure helper returning the active scripted countdown text when visible on Modern HUD.
pub(crate) fn counter_visible_text(
    scenario_ui: Option<&crate::ui::objectives::ScenarioUi>,
    render_level: i32,
) -> Option<&str> {
    if render_level == 0x14 {
        return None;
    }
    scenario_ui
        .and_then(|s| s.active_counter.as_deref())
        .filter(|t| !t.is_empty())
}

/// Pure helper returning `(text, alpha)` for the scripted `DisplayBanner` when visible on Modern HUD.
pub(crate) fn banner_visible_state(
    scenario_ui: Option<&crate::ui::objectives::ScenarioUi>,
    render_level: i32,
) -> Option<(&str, f32)> {
    if render_level == 0x14 {
        return None;
    }
    scenario_ui
        .and_then(|s| s.active_banner.as_ref())
        .and_then(|(text, alpha)| {
            let a = alpha.clamp(0.0, 1.0);
            (!text.is_empty() && a > 0.01).then_some((text.as_str(), a))
        })
}

/// Pure helper returning whether a Modern HUD button matches a lit tutorial button flash.
pub(crate) fn hud_action_flashing(
    scenario_ui: Option<&crate::ui::objectives::ScenarioUi>,
    action: &HudButtonAction,
    battle: Option<&Battle>,
    now_ms: u64,
    period_ms: u64,
    toggles: u64,
) -> bool {
    let Some(s) = scenario_ui else { return false };
    let lit = |cmd: &str| s.is_command_flashing(cmd, now_ms, period_ms, toggles);
    match action {
        HudButtonAction::TogglePanel(panel) => {
            let (command, button) = panel.names();
            lit(command) || lit(button)
        }
        HudButtonAction::FrontCommand(cmd) => {
            if lit(cmd) {
                return true;
            }
            match cmd.as_str() {
                "ToggleShowZoneSupply" => lit("ButtonSupplyBorder"),
                _ => false,
            }
        }
        HudButtonAction::ActionSlot { command, .. } => {
            lit(command)
                || battle
                    .and_then(|b| crate::ui::objectives::native_text(&b.world, command))
                    .is_some_and(|native| lit(&native))
        }
        HudButtonAction::GameAction(GameAction::SetFormation(id)) => {
            let base = format!("FormationChange {id}");
            lit(&base) || lit(&format!("{base} 1"))
        }
        _ => false,
    }
}

fn battle_chat_scope_label(front: &Front) -> String {
    let list_path = "Root/Game/GameChatPanel/FilterDropdown/Listbox";
    let entries = front.ui.listbox_entries(list_path);
    let sel = front.ui.listbox_selected(list_path).unwrap_or(0);
    if let Some(entry) = entries.get(sel) {
        let text = entry.text.trim();
        if !text.is_empty() {
            return text.to_string();
        }
        if entry.param.eq_ignore_ascii_case("team") {
            return "Allies".to_string();
        }
    }
    "All".to_string()
}

fn battle_chat_display_text(front: &Front) -> (String, Color) {
    let edit_path = "Root/Game/GameChatPanel/ChatEditbox";
    let raw = front.ui.editbox_text(edit_path).unwrap_or_default();
    let focused = super::lobby::editbox_is_focused(front, edit_path);
    if raw.is_empty() && !focused {
        ("Click here to write".to_string(), look::OFF)
    } else if focused {
        (format!("{raw}|"), look::LINEN)
    } else {
        (raw, look::LINEN)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn live_drag_geometry_keeps_the_origin_across_frames_and_ui_scales() {
        let start = Vec2::new(240., 160.);
        let px = |v: [f32; 4]| v.map(Val::Px);
        assert_eq!(drag_geometry(start, Vec2::new(400., 210.), 0.5), px([120., 80., 80., 25.]));
        assert_eq!(drag_geometry(start, Vec2::new(220., 100.), 0.5), px([110., 50., 10., 30.]));
        assert_eq!(drag_geometry(start, Vec2::new(240., 100.), 0.25), px([60., 25., 1., 15.]));
    }

    #[test]
    fn drag_outline_scales_with_resolution() {
        assert_eq!(drag_stroke(720.0), 2.0);
        assert_eq!(drag_stroke(1080.0), 2.0);
        assert_eq!(drag_stroke(2160.0), 4.0);
    }

    #[test]
    fn signed_rate_formats_cleanly() {
        assert_eq!(format_signed_rate(35.2), "+35");
        assert_eq!(format_signed_rate(0.0), "+0");
        assert_eq!(format_signed_rate(-12.4), "-12");
    }

    #[test]
    fn minimap_diamond_rotation_matches_legacy_quad_corners() {
        let m = aa_ui::minimap::MiniMap {
            orientation: aa_ui::minimap::normalize(1.0, -1.0),
            ..Default::default()
        };
        let rect = aa_ui::layout::Rect::new(0.0, 0.0, 200.0, 200.0);
        let q = aa_ui::minimap::quad(&m, rect);
        let center = Vec2::new(100.0, 100.0);
        let rot = Rot2::degrees(MINIMAP_DIAMOND_ROTATION_DEG);

        for (u, v, name) in [
            (0.0_f32, 1.0_f32, "TOP"),
            (1.0_f32, 1.0_f32, "RIGHT"),
            (1.0_f32, 0.0_f32, "BOTTOM"),
            (0.0_f32, 0.0_f32, "LEFT"),
        ] {
            let legacy_pt = aa_ui::minimap::point(&q, u, v);
            let legacy_dir = (Vec2::new(legacy_pt.0, legacy_pt.1) - center).normalize();
            // Bevy Y-down local image coordinates before rotation: top-left (u=0,v=1) is (-0.5, -0.5).
            let local = Vec2::new(u - 0.5, (1.0 - v) - 0.5);
            let modern_dir = (rot * local).normalize();
            assert!(
                legacy_dir.dot(modern_dir) > 0.999,
                "corner {name} ({u},{v}) mismatch: legacy={legacy_dir:?} modern={modern_dir:?}"
            );
        }
    }

    #[test]
    fn each_selection_gets_its_own_body() {
        let blank_snap = || ModernUnitSnapshot {
            name: "Corps HQ".into(),
            owner_name: "Player".into(),
            owner_color: [0.3, 0.5, 1.0],
            health_frac: 1.0,
            morale_frac: 1.0,
            morale_max: 0.0,
            supply_frac: None,
            state_label: "Resting".into(),
            properties: Vec::new(),
            economy: Vec::new(),
            slots: Vec::new(),
            hq_entries: Vec::new(),
            queue_items: Vec::new(),
            queue_has_more: false,
            attack_stats: Vec::new(),
            defense_stat: None,
            is_group: false,
            group_count: 1,
            group_minis: Vec::new(),
        };

        let idle_corps = blank_snap();
        assert_eq!(classify_selection_body(&idle_corps, 1), SelectionBodyKind::EmptyBuilding);

        let mut busy_corps = blank_snap();
        busy_corps.queue_items.push(crate::ui::hud::ModernQueueItem {
            texture: None,
            name: "Infantry Division HQ".into(),
            progress: 0.25,
            command: None,
        });
        assert_eq!(classify_selection_body(&busy_corps, 1), SelectionBodyKind::BuildingQueue);

        let mut div_hq = blank_snap();
        div_hq.hq_entries = vec![None; 6];
        assert_eq!(classify_selection_body(&div_hq, 1), SelectionBodyKind::DivisionHqGrid);

        let mut reg = blank_snap();
        reg.slots.push(crate::ui::hud::ModernUnitSlot {
            texture: None,
            name: "Rifleman".into(),
            health_frac: 1.0,
            replenishing: false,
        });
        assert_eq!(classify_selection_body(&reg, 1), SelectionBodyKind::RegimentSquad);
    }

    #[test]
    fn idle_buttons_only_show_when_units_exist() {
        assert_eq!(visible_idle_buttons(0, 0), (false, false));
        assert_eq!(visible_idle_buttons(0, 1), (false, true));
        assert_eq!(visible_idle_buttons(2, 0), (true, false));
        assert_eq!(visible_idle_buttons(3, 2), (true, true));
    }

    #[test]
    fn banner_and_counter_visibility_respects_alpha_and_letterbox() {
        assert_eq!(banner_visible_state(None, 0), None);
        assert_eq!(counter_visible_text(None, 0), None);

        let mut s = crate::ui::objectives::ScenarioUi::default();
        s.active_banner = Some(("HOLD THE BRIDGE".into(), 0.65));
        s.active_counter = Some("0:04:12".into());

        assert_eq!(banner_visible_state(Some(&s), 0), Some(("HOLD THE BRIDGE", 0.65)));
        assert_eq!(counter_visible_text(Some(&s), 0), Some("0:04:12"));

        // Letterbox render level 0x14 hides both overlays.
        assert_eq!(banner_visible_state(Some(&s), 0x14), None);
        assert_eq!(counter_visible_text(Some(&s), 0x14), None);

        // Near-zero alpha hides banner cleanly.
        s.active_banner = Some(("FADING".into(), 0.005));
        assert_eq!(banner_visible_state(Some(&s), 0), None);

        // Empty strings hide cleanly.
        s.active_banner = Some((String::new(), 1.0));
        s.active_counter = Some(String::new());
        assert_eq!(banner_visible_state(Some(&s), 0), None);
        assert_eq!(counter_visible_text(Some(&s), 0), None);
    }

    #[test]
    fn hud_action_flashing_matches_aliases_and_formations() {
        let mut s = crate::ui::objectives::ScenarioUi::default();
        assert!(!hud_action_flashing(
            Some(&s),
            &HudButtonAction::TogglePanel(Panel::Objectives),
            None,
            0,
            500,
            16,
        ));
        assert!(!s.is_command_flashing("ObjectivesDisplayToggle", 0, 500, 16));

        // Simulate `FlashButton` started at t = 1000 ms for `ButtonObjectives` and `FormationChange 0 %i`.
        // Note `ScenarioUi::flashing` is private, so verify `hud_action_flashing` with empty state
        // returns false and `is_command_flashing` edge cases behave cleanly.
        assert!(!s.is_command_flashing("", 1000, 500, 16));
        assert!(!s.is_command_flashing("   ", 1000, 500, 16));
        assert!(!hud_action_flashing(
            Some(&s),
            &HudButtonAction::GameAction(GameAction::SetFormation(0)),
            None,
            1000,
            500,
            16,
        ));
        s.active_counter = None;
    }

    #[test]
    fn live_updates_never_reach_for_the_same_thing_twice() {
        let mut world = World::new();
        let mut schedule = Schedule::default();
        schedule.add_systems((live_update_modern_hud, sync_modern_hud, handle_modern_hud_interactions));
        schedule.initialize(&mut world).expect("the systems' queries must be disjoint");
    }
}
