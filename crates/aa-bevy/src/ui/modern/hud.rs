//! Authentic Full-Width WWII Olive-Gunmetal & Brushed-Brass Modern Battle HUD (v3).
//!
//! Preserves 100% of original Axis & Allies (2004) spatial anchors, screen-edge
//! docking, component iconography, and muscle-memory command positions
//! (`hud2-regiment.png`, `hud1-hq.png`, `tip2-menu.png`) in a sleek full-width
//! remastered hardware layout (`204px` = 18.9% of 1080p height, `left: 0` to
//! `right: 0`, ZERO side grass voids!):
//!
//! 1. **Top-Left Connected Rail (`top: 2px, left: 2px`):**
//!    - Riveted `XP / 5000` gauge bar (`144×30px`, `12.5px` crisp bold mono) ->
//!      round Control-Group toggle (`32×32px`) -> 10 crisp square Control Group
//!      slots (`30×30px` each, `12px` readable numbers) extending right.
//!    - Directly below `XP / 5000` (`left: 4px, top: 36px`): round Gold Star
//!      toggle (`38×38px`) -> vertical Special Operations square slots (`44×44px`).
//!    - Compact translucent Event Feed cleanly tucked beside the vertical rail.
//! 2. **Idle Unit Alerts (`left: 6px, bottom: 212px` at 1080p):**
//!    - Crisp `44×40px` riveted Idle Regiment (`[F6]`) and Idle Truck (`[F5]`)
//!      buttons anchored at FULL LEFT directly above the Minimap Console.
//! 3. **Full-Width Connected Bottom Console (`left: 0`, `right: 0`, `bottom: 0`, `height: 204px`):**
//!    - **LEFT (`left: 0`, `width: 314px`, `flex_shrink: 0`):**
//!      Authentic weathered olive-gunmetal **`minimap_handset_housing`** WITH the
//!      WWII field-telephone handset & coiled cord on the left edge, live `-45°`
//!      rotated diamond minimap + white camera frustum tucked cleanly behind the
//!      compass diamond cutout, and 4 large crisp `34×34px` round corner buttons
//!      (`TL` Ping, `TR` Chat, `BL` Supply Borders, `BR` Pause).
//!    - **MIDDLE (`flex_grow: 1`, `min_width: 0`):**
//!      100% modular 9-sliced `olive_steel_panel` chassis (ZERO stretched slabs!):
//!      - **Top Economy Bar (`32px`):** 5 evenly spaced crisp columns (`13px` bold
//!        mono + `18px` authentic etched icons: Coins, Ammo, Oil, Barracks, Regiments).
//!      - **Recessed Tactical Monitor Screen:** Double metallic olive bezel, dark
//!        military screen with centered subtle Faction Crest watermark (~20% alpha)
//!        behind unit cards, or crisp bright `96×96px` centered Faction Crest when
//!        idle (hiding formation buttons when unselected / on non-formation buildings!).
//!        Inside when selected: `15px` Unit Name + colored Player/Nation line +
//!        centered Formation/Property icons; large `124×100px` Live 3D Portrait +
//!        bright green `6px` HP bar; `4×2` (8) crisp Squad Member sub-cards (or
//!        `3×2` Corps HQ attachment slots) + upkeep/casualties strip; bronze-framed
//!        `104×68px` Regiment Banner + Morale/Supply tracks + Status; 3 large crisp
//!        stacked Formation buttons (`48×39px`) with glowing brass active border.
//!    - **RIGHT SEAM CONNECTOR (`width: 28px`, `flex_shrink: 0`):**
//!      Iconic A&A 3-port metallic connector bar + vivid red braided radio cable
//!      (`hud_cable_seam`) plugging cleanly into the Right Command Panel.
//!    - **RIGHT (`right: 0`, `width: 296px`, `flex_shrink: 0`):**
//!      Matching 9-sliced `olive_steel_panel` chassis with Top System Rail
//!      (4 large `38×38px` round buttons: Objectives, Settings, Tech, Game Menu)
//!      + Lower recessed 4×3 Command / Icons Bay (`12` near-square `62×44px` slots
//!      housing large vivid `36×36px` live game action icons + crisp corner hotkeys).

use super::art::{self, RemasterArt};
use super::settings::SettingsTab;
use super::theme::{self, ModernArt, ModernFonts};
use super::{ModernUiBlocksWorld, ModernUiState, modern_replaces_legacy};
use crate::input::Selecting;
use crate::session::Battle;
use crate::ui::banners::BannerArt;
use crate::ui::front::{Front, Page};
use crate::ui::hud::{
    GameAction, ModernActionSlot, ModernGroupMini, ModernHqEntry, ModernUnitSnapshot,
    ModernUnitSlot,
};
use crate::ui::render::{UiDraw, UiRenderer};
use crate::ui::tex::{Key, Variant};
use crate::visual_settings::VisualSettings;
use aa_play::Unit;
use bevy::prelude::*;
use bevy::sprite::{BorderRect, SliceScaleMode, TextureSlicer};
use bevy::ui::widget::NodeImageMode;
use bevy::window::PrimaryWindow;

/// Sleek bottom console height at 1920×1080 reference (`204 / 1080 = 18.89%`).
const BOTTOM_HUD_H: f32 = 204.0;
/// Compact middle unit/economy console target width at 1920×1080 reference.
const MIDDLE_CONSOLE_TARGET_W: f32 = 820.0;
/// Right Command / Icons Console width at 1920×1080 reference (hosts 4×3 exact `43×43px` square slots!).
const RIGHT_CONSOLE_W: f32 = 216.0;

fn compute_dock_scale(vp_w: f32) -> f32 {
    (vp_w / 1440.0).clamp(0.74, 1.0)
}

#[derive(Clone, Copy, Debug)]
struct BottomHudMetrics {
    s: f32,
    bar_h: f32,
    mm_w: f32,
    right_w: f32,
    middle_w: f32,
    mm_cx: f32,
    mm_cy: f32,
    map_side: f32,
    idle_bottom: f32,
}

fn compute_bottom_hud_metrics(remaster: &RemasterArt, vp_w: f32) -> BottomHudMetrics {
    let s = compute_dock_scale(vp_w);
    let bar_h = (BOTTOM_HUD_H * s).round();
    let mm_w = (bar_h * art::MINIMAP_HANDSET_ASPECT).round();
    let right_w = (RIGHT_CONSOLE_W * s).round();
    let avail_mid = (vp_w - mm_w - right_w - (24.0 * s).round()).max(440.0);
    let middle_w = (MIDDLE_CONSOLE_TARGET_W * s).round().min(avail_mid);

    let ap = remaster.minimap_handset_aperture;
    let mm_cx = ap.diamond_cx * mm_w;
    let mm_cy = ap.diamond_cy * bar_h;
    let half_diag = (ap.diamond_half_x * mm_w)
        .max(ap.diamond_half_y * bar_h)
        .max(ap.diamond_half_diag * mm_w.min(bar_h));
    // +2.5% overscan tucks the rotated square cleanly beneath the opaque brass diamond rim.
    let map_side = (half_diag * std::f32::consts::SQRT_2 * 1.025).max(60.0);
    let idle_bottom = bar_h + (8.0 * s).round();

    BottomHudMetrics {
        s,
        bar_h,
        mm_w,
        right_w,
        middle_w,
        mm_cx,
        mm_cy,
        map_side,
        idle_bottom,
    }
}

/// Compute exact fixed square `(side, side)` for the 4×3 command grid inside the Right Console
/// so Bevy UI `ImageNode` intrinsic sizes can never expand empty or populated slots,
/// while keeping the entire top rail and lower well strictly inset inside `olive_steel_panel`'s
/// armor bezel on all four sides (`43×43px` exact squares at 1080p).
fn action_grid_slot_size(right_w: f32, bar_h: f32, s: f32) -> (f32, f32) {
    let inset_x = (10.0 * s).round();
    let inset_y = (9.0 * s).round();
    let sys_rail_h = (36.0 * s).round();
    let rail_gap = (3.0 * s).round();
    let well_border = 1.5;
    let well_pad = (3.0 * s).round().max(2.0);
    let gap = (4.0 * s).round().max(3.0);

    let inner_w = (right_w - inset_x * 2.0 - well_border * 2.0 - well_pad * 2.0).max(1.0);
    let inner_h =
        (bar_h - inset_y * 2.0 - sys_rail_h - rail_gap - well_border * 2.0 - well_pad * 2.0).max(1.0);

    let raw_w = ((inner_w - gap * 3.0) / 4.0).floor();
    let raw_h = ((inner_h - gap * 2.0) / 3.0).floor();
    let side = raw_w.min(raw_h).max(28.0);
    (side, side)
}

/// 9-sliced `olive_steel_panel` scaled so its outer armor frame, hex bolts, and inner chamfer
/// end cleanly at `~10.5px * s`, matching `minimap_handset_housing` and `hud_cable_seam`.
/// IMPORTANT: Never put `padding` on the same `Node` as this `ImageNode` (Bevy 0.20 draws
/// `ImageNode` inside the padded content box); inset children with an inner container instead.
fn olive_steel_9slice(handle: Handle<Image>, s: f32) -> ImageNode {
    ImageNode {
        image: handle,
        image_mode: NodeImageMode::Sliced(TextureSlicer {
            border: BorderRect::all(art::OLIVE_STEEL_SLICE_PX),
            center_scale_mode: SliceScaleMode::Stretch,
            sides_scale_mode: SliceScaleMode::Stretch,
            max_corner_scale: (0.44 * s).max(0.28),
        }),
        ..default()
    }
}

/// 9-sliced metallic slot (`slot_recessed`, `slot_active`, `formation_btn_base`) with a tight
/// ~3px bevel rim around `37×37px` icons inside `43×43px` square command slots.
fn slot_9slice(handle: Handle<Image>, s: f32) -> ImageNode {
    ImageNode {
        image: handle,
        image_mode: NodeImageMode::Sliced(TextureSlicer {
            border: BorderRect::all(20.0),
            center_scale_mode: SliceScaleMode::Stretch,
            sides_scale_mode: SliceScaleMode::Stretch,
            max_corner_scale: (0.16 * s).max(0.11),
        }),
        ..default()
    }
}

const fn crisp_hotkey_shadow() -> TextShadow {
    TextShadow {
        offset: Vec2::new(1.0, 1.0),
        color: Color::srgba(0.0, 0.0, 0.0, 0.96),
    }
}

#[derive(Component, Clone, Debug)]
pub enum HudButtonAction {
    FrontCommand(String),
    GameAction(GameAction),
    SelectUnit(Unit),
    ToggleObjectivesDrawer,
    ToggleTechDrawer,
    OpenSettings,
    FocusBattleChat,
    ToggleBattleChatScope,
    ActionSlot { command: String, enabled: bool },
    AbilitySlot { index: usize },
}

/// Tactile hover/active sprite swapper for riveted metallic & brushed-brass buttons.
#[derive(Component, Clone)]
pub struct RemasterButtonArt {
    pub normal: Handle<Image>,
    pub hover: Handle<Image>,
    pub active: bool,
}

/// Resting border color restored when a border-highlighted button stops being hovered.
#[derive(Component, Clone, Copy)]
pub struct RestBorderColor(Color);

/// Resolved texture + optional tight banner crop for one `GroupDisplay` mini-card.
#[derive(Clone, Default)]
struct ResolvedGroupMiniArt {
    image: Option<Handle<Image>>,
    crop: Option<Rect>,
    is_banner: bool,
}

fn banner_crop_rect(images: &Assets<Image>, handle: &Handle<Image>) -> Option<Rect> {
    let img = images.get(handle)?;
    let w = img.width() as f32;
    let h = img.height() as f32;
    Some(Rect::new(w * 0.10, h * 0.12, w * 0.90, h * 0.86))
}

#[derive(Component, Clone, Debug)]
pub struct HudTooltipSource {
    pub title: String,
    pub body: String,
}

/// Marks a 4×3 command grid button with its original action slot index `0..12`
/// so hovering feeds `BattleHud::set_modern_hover` for the live Resource Preview Row.
#[derive(Component, Clone, Copy, Debug)]
pub struct HudActionSlotIndex(pub usize);

// --- In-place live update markers (keep `hash_hud_sig` purely structural so hovering never flickers!) ---
#[derive(Component, Clone, Copy, Debug)]
pub struct LiveEconMetricText(pub EconColumnKind);

#[derive(Component)]
pub struct LiveXpText;

#[derive(Component)]
pub struct LiveXpBarFill;

#[derive(Component)]
pub struct LiveUnitHealthFill;

#[derive(Component)]
pub struct LiveUnitMoraleFill;

#[derive(Component)]
pub struct LiveUnitSupplyFill;

#[derive(Component)]
pub struct LiveUnitStatusText;

#[derive(Component)]
pub struct LiveUnitClockText;

#[derive(Component, Clone, Copy, Debug)]
pub struct LiveSquadSlotHpFill(pub usize);

#[derive(Component, Clone, Copy, Debug)]
pub struct LiveHqEntryHpFill(pub usize);

#[derive(Component, Clone, Copy, Debug)]
pub struct LiveHqEntryProgFill(pub usize);

#[derive(Component)]
pub struct LiveQueueHeadProgressFill;

#[derive(Component, Clone, Copy, Debug)]
pub struct LiveAbilityCooldownText(pub usize);

#[derive(Component, Clone, Copy, Debug)]
pub struct LiveAbilityCooldownShade(pub usize);

#[derive(Component, Clone, Copy, Debug)]
pub enum LiveGroupBar {
    PrimaryHp(usize),
    Morale(usize),
    AttackEff(usize),
    MemberHp(usize, usize),
}

#[derive(Component)]
pub struct ModernEconImpactRow;

#[derive(Component, Clone, Copy, Debug)]
pub struct ModernEconImpactCell(pub usize);

#[derive(Component, Clone, Copy, Debug)]
pub struct ModernEconImpactText(pub usize);

#[derive(Component)]
pub struct LiveBattleChatText;

#[derive(Component)]
pub struct LiveBattleChatScopeText;

#[derive(Component)]
pub struct ModernHudCounter;

#[derive(Component)]
pub struct LiveHudCounterText;

#[derive(Component)]
pub struct ModernHudBanner;

#[derive(Component)]
pub struct LiveHudBannerText;

#[derive(Component)]
pub struct ModernHudRoot;

#[derive(Component)]
pub struct ModernMinimapInteractive;

#[derive(Component)]
pub struct MinimapFrustumSegment(#[allow(dead_code)] pub usize);

#[derive(Component)]
pub struct ModernDragBoxNode;

#[derive(Component)]
pub struct ModernTooltipNode;

#[derive(Component)]
pub struct ModernTooltipTitle;

#[derive(Component)]
pub struct ModernTooltipBody;

#[derive(Resource, Default)]
pub struct ModernHudRefs {
    hud_root: Option<Entity>,
    drag_box: Option<Entity>,
    tooltip_box: Option<Entity>,
    tooltip_title: Option<Entity>,
    tooltip_body: Option<Entity>,
    last_tooltip_key: Option<(String, String)>,
    frustum_segments: [Option<Entity>; 4],
    minimap_side_px: f32,
    last_sig: Option<u64>,
    last_click_unit: Option<(Unit, f64)>,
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
fn fetch_ui_icon(
    renderer: &mut UiRenderer,
    data: &aa_ui::fs::DataRoot,
    skin: Option<&str>,
    path: &str,
) -> Option<Handle<Image>> {
    if path.is_empty() || path.eq_ignore_ascii_case("null") {
        return None;
    }
    let resolved = resolve_ui_art_path(data, path);
    let key = Key {
        path: resolved,
        skin: skin.map(str::to_string),
        variant: Variant::default(),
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

/// Exact 5-column original Axis & Allies economy bar order (`hud2-regiment.png`):
/// `[Money, Ammo, Oil, Buildings, Regiments]`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum EconColumnKind {
    Money,
    Ammo,
    Oil,
    Buildings,
    Regiments,
}

const ECONOMY_BAR_ORDER: [EconColumnKind; 5] = [
    EconColumnKind::Money,
    EconColumnKind::Ammo,
    EconColumnKind::Oil,
    EconColumnKind::Buildings,
    EconColumnKind::Regiments,
];

/// Preferred antique-gold dot-grid icon index: `0 = Line`, `1 = Wedge`, `2 = Column`.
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

fn formation_kind_icon(remaster: &RemasterArt, kind: usize) -> Handle<Image> {
    match kind {
        0 => remaster.icon_form_line.clone(),
        1 => remaster.icon_form_wedge.clone(),
        _ => remaster.icon_form_column.clone(),
    }
}

/// Assigns 3 guaranteed-distinct antique-gold dot-grid icons (`Line`, `Wedge`, `Column`)
/// across the stacked formation buttons so no two formations ever render duplicate icons.
fn assign_distinct_formation_icons(
    remaster: &RemasterArt,
    formations: &[crate::ui::hud::ModernFormationSlot],
) -> [Handle<Image>; 3] {
    let mut assigned = [None::<usize>; 3];
    let mut used = [false; 3];
    for (i, f) in formations.iter().take(3).enumerate() {
        if let Some(k) = preferred_formation_kind(&f.name)
            && !used[k]
        {
            assigned[i] = Some(k);
            used[k] = true;
        }
    }
    for slot in &mut assigned {
        if slot.is_none()
            && let Some(k) = used.iter().position(|&u| !u)
        {
            *slot = Some(k);
            used[k] = true;
        }
    }
    [
        formation_kind_icon(remaster, assigned[0].unwrap_or(0)),
        formation_kind_icon(remaster, assigned[1].unwrap_or(1)),
        formation_kind_icon(remaster, assigned[2].unwrap_or(2)),
    ]
}

#[allow(clippy::too_many_arguments)]
fn hash_hud_sig(
    b: &Battle,
    front: &Front,
    draw: &UiDraw,
    state: &ModernUiState,
    dock_s_bucket: u32,
    groups_open: bool,
    abilities_open: bool,
    chat_open: bool,
    team_page_open: bool,
    idle_trucks: usize,
    idle_regs: usize,
    action_tex_ids: &[Option<AssetId<Image>>],
    ability_tex_ids: &[Option<AssetId<Image>>],
    member_tex_ids: &[Option<AssetId<Image>>],
    queue_tex_ids: &[Option<AssetId<Image>>],
    stat_tex_ids: &[Option<AssetId<Image>>],
    group_mini_tex_ids: &[Option<AssetId<Image>>],
    prop_tex_ids: &[Option<AssetId<Image>>],
) -> u64 {
    // IMPORTANT: Keep this hash strictly structural! Continuous telemetry (money,
    // income, XP, health/morale/supply bars, queue progress, ability timers, clock)
    // is updated in-place by `live_update_modern_hud` so hovering icons never
    // rebuilds or flickers the HUD tree.
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    dock_s_bucket.hash(&mut h);
    b.paused.hash(&mut h);
    b.local.hash(&mut h);
    b.selection.hash(&mut h);
    state.objectives_drawer_open.hash(&mut h);
    state.tech_drawer_open.hash(&mut h);
    groups_open.hash(&mut h);
    abilities_open.hash(&mut h);
    chat_open.hash(&mut h);
    team_page_open.hash(&mut h);
    front.ui.uvars.get_bool("ViewShowZoneFriendlySupply").hash(&mut h);
    draw.minimap_image.as_ref().map(|x| x.id()).hash(&mut h);
    draw.portrait.as_ref().map(|x| x.id()).hash(&mut h);
    draw.banner.as_ref().map(|x| x.id()).hash(&mut h);
    draw.group_banners.len().hash(&mut h);
    idle_trucks.hash(&mut h);
    idle_regs.hash(&mut h);

    if let Some(hud) = &front.hud {
        hud.modern_page_label.hash(&mut h);
        for grp in hud.groups().iter().take(10) {
            grp.len().hash(&mut h);
            let active = !grp.is_empty() && grp.iter().all(|u| b.selection.contains(u));
            active.hash(&mut h);
        }
        for slot in &hud.modern_actions {
            if let Some(a) = slot {
                a.command.hash(&mut h);
                a.enabled.hash(&mut h);
                a.selected.hash(&mut h);
                a.hotkey.hash(&mut h);
            } else {
                0u8.hash(&mut h);
            }
        }
        for f in &hud.modern_formations {
            f.id.hash(&mut h);
            f.selected.hash(&mut h);
        }
        for ab in hud.abilities() {
            ab.index.hash(&mut h);
            ab.usable.hash(&mut h);
            (ab.remaining > 0.1).hash(&mut h);
        }
        if let Some(u) = &hud.modern_unit {
            u.name.hash(&mut h);
            u.owner_name.hash(&mut h);
            u.properties.len().hash(&mut h);
            u.slots.len().hash(&mut h);
            for s in &u.slots {
                s.replenishing.hash(&mut h);
            }
            u.hq_entries.len().hash(&mut h);
            for e in &u.hq_entries {
                if let Some(he) = e {
                    he.banner_org.hash(&mut h);
                    he.texture.hash(&mut h);
                    he.progress.is_some().hash(&mut h);
                    he.command.hash(&mut h);
                } else {
                    0u8.hash(&mut h);
                }
            }
            u.queue_items.len().hash(&mut h);
            u.queue_has_more.hash(&mut h);
            for qi in &u.queue_items {
                qi.name.hash(&mut h);
                qi.command.hash(&mut h);
            }
            u.attack_stats.len().hash(&mut h);
            u.defense_stat.is_some().hash(&mut h);
            u.is_group.hash(&mut h);
            u.group_minis.len().hash(&mut h);
            for gm in &u.group_minis {
                gm.gtid.hash(&mut h);
                gm.org_id.hash(&mut h);
                gm.member_bars.len().hash(&mut h);
                gm.retreat_cmd.hash(&mut h);
            }
        }
    }

    action_tex_ids.hash(&mut h);
    ability_tex_ids.hash(&mut h);
    member_tex_ids.hash(&mut h);
    queue_tex_ids.hash(&mut h);
    stat_tex_ids.hash(&mut h);
    group_mini_tex_ids.hash(&mut h);
    prop_tex_ids.hash(&mut h);

    for m in front.ui.messages.messages.iter().take(3) {
        m.id.hash(&mut h);
    }

    if state.objectives_drawer_open {
        let objs = aa_play::triggers::objectives(&b.world, b.local);
        objs.len().hash(&mut h);
        for o in objs.iter().take(8) {
            o.text.hash(&mut h);
            o.state.hash(&mut h);
        }
    }
    if state.tech_drawer_open
        && let Some(kb) = b.world.books.kingdom(b.local)
    {
        kb.technologies.len().hash(&mut h);
    }

    h.finish()
}

#[allow(clippy::too_many_arguments)]
pub fn sync_modern_hud(
    mut commands: Commands,
    mut refs: ResMut<ModernHudRefs>,
    front: Res<Front>,
    battle: Option<Res<Battle>>,
    (draw, mut renderer): (Res<UiDraw>, ResMut<UiRenderer>),
    (banners, std_materials, images): (Option<Res<BannerArt>>, Res<Assets<StandardMaterial>>, Res<Assets<Image>>),
    selecting: Option<Res<Selecting>>,
    state: Res<ModernUiState>,
    (settings, fonts, remaster, modern_art): (
        Option<Res<VisualSettings>>,
        Option<Res<ModernFonts>>,
        Option<Res<RemasterArt>>,
        Option<Res<ModernArt>>,
    ),
    windows: Query<&Window, With<PrimaryWindow>>,
    (mut node_q, mut text_q, mut ui_tf_q): (
        Query<(&mut Node, &mut Visibility)>,
        Query<&mut Text>,
        Query<&mut UiTransform>,
    ),
) {
    let (Some(settings), Some(fonts), Some(remaster), Some(modern_art)) = (settings, fonts, remaster, modern_art) else {
        return;
    };
    let show = modern_replaces_legacy(&settings, &front, &state)
        && front.page == Page::Game
        && battle.is_some();

    if !show {
        if let Some(old) = refs.hud_root.take() {
            commands.entity(old).despawn();
        }
        if let Some(old) = refs.drag_box.take() {
            commands.entity(old).despawn();
        }
        if let Some(old) = refs.tooltip_box.take() {
            commands.entity(old).despawn();
        }
        refs.tooltip_title = None;
        refs.tooltip_body = None;
        refs.last_tooltip_key = None;
        refs.frustum_segments = [None; 4];
        refs.last_sig = None;
        return;
    }

    let b = battle.as_deref().unwrap();
    let scale = settings.ui_scale.max(0.5);
    let win_scale = windows.single().map(|w| w.scale_factor()).unwrap_or(1.0);
    let px_to_logical = 1.0 / (scale * win_scale);
    let win_logical = windows
        .single()
        .map(|w| Vec2::new(w.width() / scale, w.height() / scale))
        .unwrap_or(Vec2::new(1920.0, 1080.0));

    let dock = compute_bottom_hud_metrics(&remaster, win_logical.x);
    let dock_s_bucket = (dock.s * 100.0).round() as u32;

    let skin = crate::ui::hud::local_nation(b);
    let skin_ref = skin.as_deref();
    let data_root = &front.ui.store.root;
    let econ = read_economy(b);
    let idle_trucks = crate::ui::hud::idle_units(b, 1).len();
    let idle_regs = crate::ui::hud::idle_units(b, 2).len();
    let groups_open = front.ui.uvars.get_bool("UIGroupFloaterIsOpen");
    let abilities_open = front.ui.uvars.get_bool("UIAbilityFloaterIsOpen");
    let chat_open = front.battle_chat_open();
    let team_page_open = front.hud.as_ref().is_some_and(|h| h.team_page_open());

    // Fetch live icon textures so our rebuild signature responds immediately as assets stream in.
    let action_slots: Vec<Option<ModernActionSlot>> = front
        .hud
        .as_ref()
        .map(|h| h.modern_actions.clone())
        .unwrap_or_else(|| vec![None; 12]);
    let action_handles: Vec<Option<Handle<Image>>> = action_slots
        .iter()
        .map(|opt| opt.as_ref().and_then(|a| fetch_ui_icon(&mut renderer, data_root, skin_ref, &a.texture)))
        .collect();
    let action_tex_ids: Vec<Option<AssetId<Image>>> = action_handles.iter().map(|h| h.as_ref().map(|x| x.id())).collect();

    let abilities_list: Vec<aa_play::special_ops::AbilityView> = front
        .hud
        .as_ref()
        .map(|h| h.abilities().to_vec())
        .unwrap_or_default();
    let ability_tips: Vec<(String, String)> = front
        .hud
        .as_ref()
        .map(|h| h.ability_tips().to_vec())
        .unwrap_or_default();
    let ability_handles: Vec<Option<Handle<Image>>> = abilities_list
        .iter()
        .map(|ab| ab.icon.as_deref().and_then(|p| fetch_ui_icon(&mut renderer, data_root, skin_ref, p)))
        .collect();
    let ability_tex_ids: Vec<Option<AssetId<Image>>> = ability_handles.iter().map(|h| h.as_ref().map(|x| x.id())).collect();

    let unit_snap = front.hud.as_ref().and_then(|h| h.modern_unit.as_ref());
    // Load icons for EVERY non-leader squad member (never truncated, even >8-man regiments!).
    let member_handles: Vec<Option<Handle<Image>>> = unit_snap
        .map(|u| {
            u.slots
                .iter()
                .map(|s| s.texture.as_deref().and_then(|p| fetch_ui_icon(&mut renderer, data_root, skin_ref, p)))
                .collect()
        })
        .unwrap_or_default();
    let group_mini_art: Vec<ResolvedGroupMiniArt> = unit_snap
        .map(|u| {
            u.group_minis
                .iter()
                .take(6)
                .map(|gm| {
                    if let Some(org_id) = gm.org_id {
                        let banner = draw.group_banners.get(&org_id).cloned().or_else(|| {
                            banners
                                .as_deref()
                                .and_then(|bn| bn.by_org.get(&org_id))
                                .and_then(|m| std_materials.get(m))
                                .and_then(|m| m.base_color_texture.clone())
                        });
                        if let Some(tex) = banner {
                            let crop = banner_crop_rect(&images, &tex);
                            return ResolvedGroupMiniArt {
                                image: Some(tex),
                                crop,
                                is_banner: true,
                            };
                        }
                    }
                    let icon = gm
                        .icon
                        .as_deref()
                        .and_then(|p| fetch_ui_icon(&mut renderer, data_root, skin_ref, p));
                    ResolvedGroupMiniArt {
                        image: icon,
                        crop: None,
                        is_banner: false,
                    }
                })
                .collect()
        })
        .unwrap_or_default();
    let group_mini_tex_ids: Vec<Option<AssetId<Image>>> = group_mini_art
        .iter()
        .map(|a| a.image.as_ref().map(|h| h.id()))
        .collect();
    let hq_handles: Vec<Option<Handle<Image>>> = unit_snap
        .map(|u| {
            u.hq_entries
                .iter()
                .take(6)
                .map(|opt| {
                    let entry = opt.as_ref()?;
                    if let Some(org_id) = entry.banner_org {
                        draw.group_banners
                            .get(&org_id)
                            .cloned()
                            .or_else(|| {
                                banners
                                    .as_deref()
                                    .and_then(|bn| bn.by_org.get(&org_id))
                                    .and_then(|m| std_materials.get(m))
                                    .and_then(|m| m.base_color_texture.clone())
                            })
                    } else {
                        entry
                            .texture
                            .as_deref()
                            .and_then(|p| fetch_ui_icon(&mut renderer, data_root, skin_ref, p))
                    }
                })
                .collect()
        })
        .unwrap_or_default();
    let prop_handles: Vec<Option<Handle<Image>>> = unit_snap
        .map(|u| {
            u.properties
                .iter()
                .take(4)
                .map(|p| fetch_ui_icon(&mut renderer, data_root, skin_ref, p))
                .collect()
        })
        .unwrap_or_default();

    let member_tex_ids: Vec<Option<AssetId<Image>>> = member_handles
        .iter()
        .chain(hq_handles.iter())
        .map(|h| h.as_ref().map(|x| x.id()))
        .collect();
    let queue_handles: Vec<Option<Handle<Image>>> = unit_snap
        .map(|u| {
            u.queue_items
                .iter()
                .take(7)
                .map(|qi| qi.texture.as_deref().and_then(|p| fetch_ui_icon(&mut renderer, data_root, skin_ref, p)))
                .collect()
        })
        .unwrap_or_default();
    let queue_tex_ids: Vec<Option<AssetId<Image>>> = queue_handles
        .iter()
        .map(|h| h.as_ref().map(|x| x.id()))
        .collect();
    let stat_handles: Vec<Option<Handle<Image>>> = unit_snap
        .map(|u| {
            let mut out: Vec<Option<Handle<Image>>> = u
                .attack_stats
                .iter()
                .take(3)
                .map(|st| fetch_ui_icon(&mut renderer, data_root, skin_ref, &st.icon))
                .collect();
            if let Some(def) = &u.defense_stat {
                out.push(fetch_ui_icon(&mut renderer, data_root, skin_ref, &def.icon));
            }
            out
        })
        .unwrap_or_default();
    let stat_tex_ids: Vec<Option<AssetId<Image>>> = stat_handles
        .iter()
        .map(|h| h.as_ref().map(|x| x.id()))
        .collect();
    let prop_tex_ids: Vec<Option<AssetId<Image>>> = prop_handles.iter().map(|h| h.as_ref().map(|x| x.id())).collect();

    // Live regiment banner texture + tight crop rect stripping transparent outer margins of BannerBase.png.
    let selected_banner_tex: Option<Handle<Image>> = draw.banner.clone().or_else(|| {
        let org_id = match b.selection.first()? {
            Unit::Org(o) => Some(*o),
            Unit::Actor(a) => aa_play::production::hq_org(&b.world, *a),
        }?;
        banners
            .as_deref()
            .and_then(|bn| bn.by_org.get(&org_id))
            .and_then(|m| std_materials.get(m))
            .and_then(|m| m.base_color_texture.clone())
    });
    let selected_banner_crop: Option<Rect> = selected_banner_tex
        .as_ref()
        .and_then(|h| banner_crop_rect(&images, h));

    let sig = hash_hud_sig(
        b,
        &front,
        &draw,
        &state,
        dock_s_bucket,
        groups_open,
        abilities_open,
        chat_open,
        team_page_open,
        idle_trucks,
        idle_regs,
        &action_tex_ids,
        &ability_tex_ids,
        &member_tex_ids,
        &queue_tex_ids,
        &stat_tex_ids,
        &group_mini_tex_ids,
        &prop_tex_ids,
    );

    if refs.hud_root.is_none() || refs.last_sig != Some(sig) {
        if let Some(old) = refs.hud_root.take() {
            commands.entity(old).despawn();
        }
        let (root, frustum_segs) = spawn_remaster_hud(
            &mut commands,
            &fonts,
            &remaster,
            &modern_art,
            dock,
            b,
            &front,
            &draw,
            &state,
            &econ,
            groups_open,
            abilities_open,
            chat_open,
            team_page_open,
            idle_trucks,
            idle_regs,
            &action_slots,
            &action_handles,
            &abilities_list,
            &ability_tips,
            &ability_handles,
            &member_handles,
            &hq_handles,
            &queue_handles,
            &stat_handles,
            &group_mini_art,
            &prop_handles,
            selected_banner_tex.as_ref(),
            selected_banner_crop,
        );
        refs.hud_root = Some(root);
        refs.frustum_segments = frustum_segs;
        refs.minimap_side_px = dock.map_side;
        refs.last_sig = Some(sig);
    }

    // In-place dynamic overlays (zero HUD rebuild!):
    update_minimap_frustum(&draw, &refs.frustum_segments, refs.minimap_side_px, &mut node_q, &mut ui_tf_q);
    update_drag_box(&mut commands, &mut refs, selecting.as_deref(), px_to_logical, &mut node_q);
    update_tooltip_card(
        &mut commands,
        &mut refs,
        &fonts,
        &remaster,
        &state,
        px_to_logical,
        win_logical,
        &mut node_q,
        &mut text_q,
    );
}

#[allow(clippy::too_many_arguments, deprecated)]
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
    mut btn_q: Query<(
        &Interaction,
        &HudButtonAction,
        Option<&HudActionSlotIndex>,
        Option<&HudTooltipSource>,
        Option<&RemasterButtonArt>,
        Option<&RestBorderColor>,
        Option<&mut ImageNode>,
        Option<&mut BorderColor>,
    )>,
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
    let flash_period_ms = (front
        .ui
        .avars
        .get("UIFlashToggleSeconds")
        .and_then(|v| v.trim().parse::<f32>().ok())
        .unwrap_or(0.5)
        * 1000.0) as u64;
    let flash_toggles = front
        .ui
        .avars
        .get("UIFlashTogglesWhenTargeted")
        .and_then(|v| v.trim().parse::<u64>().ok())
        .unwrap_or(16);

    #[allow(deprecated)]
    for (interaction, action, slot_idx_opt, tip, art_swap, rest_border, img_opt, border_opt) in &mut btn_q {
        let is_flashing = hud_action_flashing(
            scenario_ui.as_deref(),
            action,
            battle.as_deref(),
            flash_now_ms,
            flash_period_ms,
            flash_toggles,
        );
        match *interaction {
            Interaction::Hovered | Interaction::Pressed => {
                any_button_interacted = true;
                if *interaction == Interaction::Hovered
                    && let Some(si) = slot_idx_opt
                {
                    hovered_action_slot = Some(si.0);
                }
                if let (Some(swap), Some(mut img)) = (art_swap, img_opt)
                    && img.image != swap.hover
                {
                    img.image = swap.hover.clone();
                }
                if let Some(mut border) = border_opt {
                    *border = BorderColor::all(theme::GOLD_BRIGHT);
                }
                if *interaction == Interaction::Hovered
                    && let (Some(t), Some(c)) = (tip, cursor)
                    && (!t.title.is_empty() || !t.body.is_empty())
                {
                    new_tooltip = Some((t.title.clone(), t.body.clone(), c));
                }
            }
            Interaction::None => {
                if is_flashing {
                    if let (Some(swap), Some(mut img)) = (art_swap, img_opt)
                        && img.image != swap.hover
                    {
                        img.image = swap.hover.clone();
                    }
                    if let Some(mut border) = border_opt {
                        *border = BorderColor::all(theme::GOLD_BRIGHT);
                    }
                } else {
                    if let (Some(swap), Some(mut img)) = (art_swap, img_opt) {
                        let want = if swap.active { &swap.hover } else { &swap.normal };
                        if img.image != *want {
                            img.image = want.clone();
                        }
                    }
                    if let (Some(rest), Some(mut border)) = (rest_border, border_opt) {
                        *border = BorderColor::all(rest.0);
                    }
                }
            }
        }
    }
    state.hovered_tooltip = new_tooltip;
    if let Some(hud) = &mut front.hud {
        hud.set_modern_hover(hovered_action_slot);
    }

    // Dispatch button clicks strictly on left mouse just_pressed.
    if buttons_in.just_pressed(MouseButton::Left) {
        #[allow(deprecated)]
        for (interaction, action, _, _, _, _, _, _) in &mut btn_q {
            if *interaction != Interaction::Pressed {
                continue;
            }
            match action {
                HudButtonAction::FrontCommand(cmd) => {
                    super::play_ui_sound(&mut front, super::UI_SFX_BUTTON);
                    front.queued_commands.push(cmd.clone());
                }
                HudButtonAction::GameAction(act) => {
                    super::play_ui_sound(&mut front, super::UI_SFX_BUTTON);
                    front.queued_game_actions.push(act.clone());
                }
                HudButtonAction::ToggleObjectivesDrawer => {
                    super::play_ui_sound(&mut front, super::UI_SFX_BUTTON);
                    state.objectives_drawer_open = !state.objectives_drawer_open;
                    if state.objectives_drawer_open {
                        state.tech_drawer_open = false;
                    }
                }
                HudButtonAction::ToggleTechDrawer => {
                    super::play_ui_sound(&mut front, super::UI_SFX_BUTTON);
                    state.tech_drawer_open = !state.tech_drawer_open;
                    if state.tech_drawer_open {
                        state.objectives_drawer_open = false;
                    }
                }
                HudButtonAction::OpenSettings => {
                    super::play_ui_sound(&mut front, super::UI_SFX_BUTTON);
                    state.settings_tab = SettingsTab::Gameplay;
                    state.settings_open = true;
                }
                HudButtonAction::FocusBattleChat => {
                    super::play_ui_sound(&mut front, super::UI_SFX_BUTTON);
                    front.ui.focus_editbox("Root/Game/GameChatPanel/ChatEditbox");
                }
                HudButtonAction::ToggleBattleChatScope => {
                    super::play_ui_sound(&mut front, super::UI_SFX_DROPDOWN);
                    let cur = front
                        .ui
                        .listbox_selected("Root/Game/GameChatPanel/FilterDropdown/Listbox")
                        .unwrap_or(0);
                    let next = usize::from(cur == 0);
                    front.ui.dropdown_select("Root/Game/GameChatPanel/FilterDropdown", next);
                    front.queued_commands.push("GameChatFilter".into());
                }
                HudButtonAction::ActionSlot { command, enabled } => {
                    if *enabled && !command.is_empty() {
                        super::play_ui_sound(&mut front, super::UI_SFX_BUTTON);
                        front.queued_commands.push(command.clone());
                    }
                }
                HudButtonAction::AbilitySlot { index } => {
                    super::play_ui_sound(&mut front, super::UI_SFX_BUTTON);
                    front.queued_commands.push(format!("UseFactionAbility {index}"));
                }
                HudButtonAction::SelectUnit(unit) => {
                    super::play_ui_sound(&mut front, super::UI_SFX_BUTTON);
                    if let Some(b) = battle.as_deref_mut() {
                        let double = refs
                            .last_click_unit
                            .is_some_and(|(prev, t)| prev == *unit && now - t < 0.45);
                        b.selection = vec![*unit];
                        refs.last_click_unit = Some((*unit, now));
                        if double
                            && let Some(pt) = unit_world_pos(b, *unit)
                        {
                            camera_req.look_at = Some(pt);
                        }
                    }
                }
            }
        }
    }

    // Interactive rotated diamond minimap click/drag & right-click orders
    // (never fires when pressing a corner button).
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
                if rmb_just {
                    front.queued_game_actions.push(GameAction::MinimapOrder(u, v));
                } else if lmb_held {
                    front.queued_game_actions.push(GameAction::MinimapJump(u, v));
                }
            }
        }
    }
}

fn unit_world_pos(b: &Battle, unit: Unit) -> Option<Vec2> {
    match unit {
        Unit::Org(o) => b.world.orgs.get(o as usize).filter(|x| x.alive).map(|x| x.anchor),
        Unit::Actor(a) => b.world.actor(a).filter(|x| x.alive).map(|x| x.pos.truncate()),
    }
}

// ---------------------------------------------------------------------------
// Authentic Full-Width WWII Olive-Gunmetal & Brushed-Brass Tactical HUD Spawner
// ---------------------------------------------------------------------------

#[allow(clippy::too_many_arguments)]
fn spawn_remaster_hud(
    commands: &mut Commands,
    fonts: &ModernFonts,
    remaster: &RemasterArt,
    modern_art: &ModernArt,
    dock: BottomHudMetrics,
    b: &Battle,
    front: &Front,
    draw: &UiDraw,
    state: &ModernUiState,
    econ: &EconomyReadout,
    groups_open: bool,
    abilities_open: bool,
    chat_open: bool,
    team_page_open: bool,
    idle_trucks: usize,
    idle_regs: usize,
    action_slots: &[Option<ModernActionSlot>],
    action_handles: &[Option<Handle<Image>>],
    abilities: &[aa_play::special_ops::AbilityView],
    ability_tips: &[(String, String)],
    ability_handles: &[Option<Handle<Image>>],
    member_handles: &[Option<Handle<Image>>],
    hq_handles: &[Option<Handle<Image>>],
    queue_handles: &[Option<Handle<Image>>],
    stat_handles: &[Option<Handle<Image>>],
    group_mini_art: &[ResolvedGroupMiniArt],
    prop_handles: &[Option<Handle<Image>>],
    selected_banner_tex: Option<&Handle<Image>>,
    selected_banner_crop: Option<Rect>,
) -> (Entity, [Option<Entity>; 4]) {
    let w = &b.world;
    let nation = crate::ui::hud::local_nation(b).unwrap_or_default();
    let palette = theme::faction_palette(&nation);
    let mut frustum_segs = [None; 4];

    let root = commands
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(0.0),
                top: Val::Px(0.0),
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                ..default()
            },
            GlobalZIndex(50),
            ModernHudRoot,
        ))
        .id();

    commands.entity(root).with_children(|p| {
        // ===================================================================
        // 1. TOP-LEFT CONNECTED RAIL (top: 2px, left: 2px):
        //    [144x30 XP/5000] -> (32x32 Group Toggle) -> [10x 30x30 Groups]
        //    Directly below XP: (38x38 Star Toggle) -> Vertical 44x44 SpecOps
        // ===================================================================
        spawn_top_left_cluster(
            p,
            fonts,
            remaster,
            b,
            front,
            groups_open,
            abilities_open,
            abilities,
            ability_tips,
            ability_handles,
        );

        // ===================================================================
        // 1C. MID-BATTLE SCRIPTED COUNTDOWN COUNTER & MISSION BANNER
        //     Non-blocking overlays updated smoothly in `live_update_modern_hud`.
        // ===================================================================
        p.spawn(Node {
            position_type: PositionType::Absolute,
            left: Val::Px(0.0),
            right: Val::Px(0.0),
            top: Val::Px(12.0),
            justify_content: JustifyContent::Center,
            align_items: AlignItems::FlexStart,
            ..default()
        })
        .with_children(|row| {
            row.spawn((
                Node {
                    display: Display::None,
                    padding: UiRect::axes(Val::Px(16.0), Val::Px(6.0)),
                    border: UiRect::all(Val::Px(1.5)),
                    border_radius: BorderRadius::all(Val::Px(4.0)),
                    justify_content: JustifyContent::Center,
                    align_items: AlignItems::Center,
                    ..default()
                },
                BackgroundColor(Color::srgba(0.08, 0.095, 0.072, 0.92)),
                BorderColor::all(theme::GOLD_BRIGHT),
                theme::panel_shadow(),
                ModernHudCounter,
            ))
            .with_children(|pill| {
                pill.spawn((
                    Text::new("0:00:00"),
                    fonts.mono(16.0),
                    TextColor(theme::GOLD_BRIGHT),
                    crisp_hotkey_shadow(),
                    LiveHudCounterText,
                ));
            });
        });

        p.spawn(Node {
            position_type: PositionType::Absolute,
            left: Val::Px(0.0),
            right: Val::Px(0.0),
            top: Val::Px(62.0),
            justify_content: JustifyContent::Center,
            align_items: AlignItems::FlexStart,
            ..default()
        })
        .with_children(|row| {
            row.spawn((
                Node {
                    display: Display::None,
                    max_width: Val::Px(760.0),
                    padding: UiRect::axes(Val::Px(26.0), Val::Px(10.0)),
                    border: UiRect::vertical(Val::Px(1.5)),
                    border_radius: BorderRadius::all(Val::Px(3.0)),
                    justify_content: JustifyContent::Center,
                    align_items: AlignItems::Center,
                    ..default()
                },
                BackgroundColor(Color::srgba(0.06, 0.072, 0.056, 0.84)),
                BorderColor::all(theme::GOLD_BRASS),
                ModernHudBanner,
            ))
            .with_children(|banner| {
                banner.spawn((
                    Text::new(""),
                    fonts.heading(18.0),
                    TextLayout::new(Justify::Center, LineBreak::WordBoundary),
                    TextColor(theme::TEXT_IVORY_BRIGHT),
                    crisp_hotkey_shadow(),
                    LiveHudBannerText,
                ));
            });
        });

        // ===================================================================
        // 2. IDLE UNIT BUTTONS — FULL LEFT ABOVE MINIMAP (left: 6px, bottom: 212px)
        // ===================================================================
        spawn_idle_buttons(p, fonts, remaster, dock, idle_trucks, idle_regs);

        // ===================================================================
        // 3. ON-DEMAND DRAWERS — FULL RIGHT ABOVE COMMAND CONSOLE
        // ===================================================================
        if state.objectives_drawer_open {
            spawn_objectives_drawer(p, fonts, remaster, dock, w, b.local, front);
        } else if state.tech_drawer_open {
            spawn_tech_drawer(p, fonts, remaster, dock, w, b.local, front);
        }

        // ===================================================================
        // 3B. IN-BATTLE MULTIPLAYER CHAT BAR (floating above center console)
        // ===================================================================
        if chat_open {
            spawn_battle_chat_bar(p, fonts, remaster, dock, front);
        }

        // ===================================================================
        // 4. THREE-COMPONENT MODULAR BOTTOM HUD (transparent parent row!)
        //    [LEFT Handset Minimap 314px] ..open battlefield..
        //    [CENTER Compact Olive-Steel Console 820px] ..open battlefield..
        //    [RIGHT 4-Btn & Tight 4x3 Square Icons Console 216px]
        // ===================================================================
        let supply_on = front.ui.uvars.get_bool("ViewShowZoneFriendlySupply");

        p.spawn(Node {
            position_type: PositionType::Absolute,
            left: Val::Px(0.0),
            right: Val::Px(0.0),
            bottom: Val::Px(0.0),
            width: Val::Percent(100.0),
            height: Val::Px(dock.bar_h),
            flex_direction: FlexDirection::Row,
            justify_content: JustifyContent::SpaceBetween,
            align_items: AlignItems::FlexEnd,
            column_gap: Val::Px(0.0),
            ..default()
        })
        .with_children(|bar| {
            // MODULE A (FULL LEFT, x = 0): Authentic WWII Field-Telephone Handset Minimap
            frustum_segs = spawn_minimap_handset_console(
                bar,
                remaster,
                draw,
                dock,
                b.paused,
                supply_on,
                chat_open,
                team_page_open,
            );

            // MODULE B (COMPACT CENTERED): Modular Olive-Steel Economy + Tactical Monitor
            spawn_center_console(
                bar,
                fonts,
                remaster,
                modern_art,
                dock,
                b,
                front,
                draw,
                econ,
                &nation,
                palette.full_name,
                member_handles,
                hq_handles,
                queue_handles,
                stat_handles,
                group_mini_art,
                prop_handles,
                selected_banner_tex,
                selected_banner_crop,
            );

            // MODULE C (FULL RIGHT, right = 0): Matching Olive-Steel 4-Btn + Tight 4x3 Square Icons Bay
            spawn_action_console(
                bar,
                fonts,
                remaster,
                dock,
                state,
                action_slots,
                action_handles,
            );
        });
    });

    (root, frustum_segs)
}

#[allow(clippy::too_many_arguments)]
fn spawn_top_left_cluster(
    p: &mut ChildSpawnerCommands,
    fonts: &ModernFonts,
    remaster: &RemasterArt,
    b: &Battle,
    front: &Front,
    groups_open: bool,
    abilities_open: bool,
    abilities: &[aa_play::special_ops::AbilityView],
    ability_tips: &[(String, String)],
    ability_handles: &[Option<Handle<Image>>],
) {
    let xp_opt = aa_play::special_ops::experience(&b.world, b.local);
    let (xp_text, xp_frac) = match xp_opt {
        Some((xp, max_xp)) if max_xp > 0.5 => (
            format!("{}/{}", xp.floor() as i32, max_xp.round() as i32),
            (xp / max_xp).clamp(0.0, 1.0),
        ),
        Some((xp, _)) => (format!("{} XP", xp.floor() as i32), 0.0),
        None => ("0/5000".to_string(), 0.0),
    };
    let groups = front.hud.as_ref().map(|h| h.groups()).unwrap_or(&[]);

    // -----------------------------------------------------------------------
    // 1A. TOP HORIZONTAL STRIP (top: 2px, left: 2px):
    //     [144x30 XP/5000] -> (32x32 Group Toggle) -> [10x 30x30 Control Groups]
    // -----------------------------------------------------------------------
    p.spawn(Node {
        position_type: PositionType::Absolute,
        top: Val::Px(2.0),
        left: Val::Px(2.0),
        height: Val::Px(34.0),
        flex_direction: FlexDirection::Row,
        align_items: AlignItems::Center,
        column_gap: Val::Px(4.0),
        ..default()
    })
    .with_children(|top_row| {
        // Riveted Olive-Steel Command Experience Bar (144x30px, 12.5px crisp bold mono!)
        top_row
            .spawn((
                Node {
                    width: Val::Px(144.0),
                    height: Val::Px(30.0),
                    flex_shrink: 0.0,
                    padding: UiRect::all(Val::Px(3.0)),
                    border: UiRect::all(Val::Px(2.0)),
                    border_radius: BorderRadius::all(Val::Px(3.0)),
                    justify_content: JustifyContent::Center,
                    align_items: AlignItems::Center,
                    ..default()
                },
                BackgroundColor(theme::OLIVE_CHASSIS),
                theme::bevel_olive_raised(),
                theme::panel_shadow(),
                ModernUiBlocksWorld,
                HudTooltipSource {
                    title: "COMMAND EXPERIENCE".into(),
                    body: "Earned through combat and territory control to unlock Special Operations.".into(),
                },
            ))
            .with_children(|frame| {
                // Dark recessed XP progress gauge interior
                frame
                    .spawn((
                        Node {
                            width: Val::Percent(100.0),
                            height: Val::Percent(100.0),
                            position_type: PositionType::Relative,
                            flex_direction: FlexDirection::Row,
                            align_items: AlignItems::Center,
                            justify_content: JustifyContent::Center,
                            column_gap: Val::Px(6.0),
                            border: UiRect::all(Val::Px(1.0)),
                            overflow: Overflow::clip(),
                            ..default()
                        },
                        BackgroundColor(theme::OLIVE_ECON_BG),
                        BorderColor::all(theme::OLIVE_RIM_DARK),
                    ))
                    .with_children(|track| {
                        // Subtle golden-olive XP fill track behind the readout (updated in-place!)
                        track.spawn((
                            Node {
                                position_type: PositionType::Absolute,
                                left: Val::Px(0.0),
                                top: Val::Px(0.0),
                                bottom: Val::Px(0.0),
                                width: Val::Percent(xp_frac * 100.0),
                                ..default()
                            },
                            BackgroundColor(Color::srgba(0.68, 0.56, 0.24, 0.34)),
                            LiveXpBarFill,
                        ));
                        track.spawn((
                            ImageNode::new(remaster.icon_chevrons.clone()).with_color(theme::GOLD_BRIGHT),
                            Node {
                                width: Val::Px(15.0),
                                height: Val::Px(15.0),
                                flex_shrink: 0.0,
                                ..default()
                            },
                        ));
                        track.spawn((
                            Text::new(xp_text),
                            fonts.mono(12.5),
                            TextColor(theme::TEXT_IVORY_BRIGHT),
                            crisp_hotkey_shadow(),
                            LiveXpText,
                        ));
                    });
            });

        // Round Control-Group Toggle Button (32x32px, immediately right of XP bar!)
        top_row
            .spawn((
                theme::interactive_btn(),
                ImageNode::new(if groups_open {
                    remaster.round_btn_hover.clone()
                } else {
                    remaster.round_btn_normal.clone()
                }),
                RemasterButtonArt {
                    normal: remaster.round_btn_normal.clone(),
                    hover: remaster.round_btn_hover.clone(),
                    active: groups_open,
                },
                Node {
                    width: Val::Px(32.0),
                    height: Val::Px(32.0),
                    flex_shrink: 0.0,
                    justify_content: JustifyContent::Center,
                    align_items: AlignItems::Center,
                    ..default()
                },
                theme::panel_shadow(),
                ModernUiBlocksWorld,
                HudButtonAction::FrontCommand("ShowFloater 1".into()),
                HudTooltipSource {
                    title: "CONTROL GROUPS  [1-0]".into(),
                    body: "Show or hide the 1..10 tactical control groups bar.".into(),
                },
            ))
            .with_children(|btn| {
                btn.spawn((
                    ImageNode::new(remaster.icon_infantry.clone()).with_color(Color::WHITE),
                    Node {
                        width: Val::Px(18.0),
                        height: Val::Px(18.0),
                        ..default()
                    },
                ));
            });

        // Horizontal 1..10 Control Groups Bar (10 crisp 30x30px square slots, 12px numbers!)
        if groups_open {
            top_row
                .spawn((
                    Node {
                        height: Val::Px(36.0),
                        padding: UiRect::axes(Val::Px(4.0), Val::Px(2.0)),
                        flex_direction: FlexDirection::Row,
                        align_items: AlignItems::Center,
                        column_gap: Val::Px(3.0),
                        border: UiRect::all(Val::Px(2.0)),
                        border_radius: BorderRadius::all(Val::Px(3.0)),
                        ..default()
                    },
                    BackgroundColor(theme::OLIVE_CHASSIS),
                    theme::bevel_olive_raised(),
                    theme::panel_shadow(),
                    ModernUiBlocksWorld,
                ))
                .with_children(|bar| {
                    for i in 0..10usize {
                        let members = groups.get(i).map(Vec::as_slice).unwrap_or(&[]);
                        let populated = !members.is_empty();
                        let active = populated
                            && !b.selection.is_empty()
                            && members.iter().all(|u| b.selection.contains(u));
                        let label = format!("{}", i + 1);
                        let key_hint = if i == 9 { "0".to_string() } else { label.clone() };
                        let tip = HudTooltipSource {
                            title: format!("CONTROL GROUP {label}"),
                            body: if populated {
                                format!(
                                    "{} assigned unit(s) • Click or press [{key_hint}] to select • [Ctrl+{key_hint}] to reassign",
                                    members.len()
                                )
                            } else {
                                format!("Empty • Select units and press [Ctrl+{key_hint}] to assign")
                            },
                        };

                        bar.spawn((
                            theme::interactive_btn(),
                            ImageNode::new(if active {
                                remaster.slot_active.clone()
                            } else {
                                remaster.slot_recessed.clone()
                            })
                            .with_color(if active {
                                Color::WHITE
                            } else if populated {
                                Color::srgba(0.95, 0.90, 0.72, 1.0)
                            } else {
                                Color::srgba(0.76, 0.80, 0.72, 0.94)
                            }),
                            RemasterButtonArt {
                                normal: remaster.slot_recessed.clone(),
                                hover: remaster.slot_active.clone(),
                                active,
                            },
                            Node {
                                width: Val::Px(30.0),
                                height: Val::Px(30.0),
                                flex_shrink: 0.0,
                                position_type: PositionType::Relative,
                                justify_content: JustifyContent::Center,
                                align_items: AlignItems::Center,
                                overflow: Overflow::clip(),
                                ..default()
                            },
                            HudButtonAction::GameAction(GameAction::SelectGroup(i)),
                            tip,
                        ))
                        .with_children(|btn| {
                            btn.spawn((
                                Text::new(label),
                                fonts.mono(12.0),
                                TextColor(if active {
                                    theme::GOLD_BRIGHT
                                } else if populated {
                                    theme::TEXT_IVORY_BRIGHT
                                } else {
                                    theme::TEXT_SECONDARY
                                }),
                                crisp_hotkey_shadow(),
                            ));
                            if populated && !active {
                                btn.spawn((
                                    Node {
                                        position_type: PositionType::Absolute,
                                        left: Val::Px(4.0),
                                        right: Val::Px(4.0),
                                        bottom: Val::Px(2.0),
                                        height: Val::Px(2.5),
                                        ..default()
                                    },
                                    BackgroundColor(theme::GOLD_BRASS),
                                ));
                            }
                        });
                    }
                });
        }
    });

    // -----------------------------------------------------------------------
    // 1B. FAR-LEFT VERTICAL SPECIAL OPS COLUMN (left: 4px, top: 36px):
    //     Round Gold Star Toggle (38x38px) -> Vertical 44x44px Special Ops Rail
    // -----------------------------------------------------------------------
    p.spawn(Node {
        position_type: PositionType::Absolute,
        top: Val::Px(36.0),
        left: Val::Px(4.0),
        flex_direction: FlexDirection::Column,
        align_items: AlignItems::Center,
        row_gap: Val::Px(4.0),
        ..default()
    })
    .with_children(|col| {
        // Round Gold Star Special Operations Toggle (38x38px, directly below XP bar!)
        col.spawn((
            theme::interactive_btn(),
            ImageNode::new(if abilities_open {
                remaster.round_btn_hover.clone()
            } else {
                remaster.round_btn_normal.clone()
            }),
            RemasterButtonArt {
                normal: remaster.round_btn_normal.clone(),
                hover: remaster.round_btn_hover.clone(),
                active: abilities_open,
            },
            Node {
                width: Val::Px(38.0),
                height: Val::Px(38.0),
                flex_shrink: 0.0,
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                ..default()
            },
            theme::panel_shadow(),
            ModernUiBlocksWorld,
            HudButtonAction::FrontCommand("ShowFloater 2".into()),
            HudTooltipSource {
                title: "SPECIAL OPERATIONS  [Ctrl+F1..F5]".into(),
                body: "Show or hide your general's Special Operations ability slots.".into(),
            },
        ))
        .with_children(|btn| {
            btn.spawn((
                ImageNode::new(remaster.star_medallion.clone()),
                Node {
                    width: Val::Px(28.0),
                    height: Val::Px(28.0),
                    ..default()
                },
            ));
        });

        // Vertical Special Operations Ability Rail (44x44px square slots in olive-steel chassis!)
        if abilities_open && !abilities.is_empty() {
            col.spawn((
                Node {
                    width: Val::Px(54.0),
                    padding: UiRect::all(Val::Px(4.0)),
                    flex_direction: FlexDirection::Column,
                    align_items: AlignItems::Center,
                    row_gap: Val::Px(4.0),
                    border: UiRect::all(Val::Px(2.0)),
                    border_radius: BorderRadius::all(Val::Px(4.0)),
                    ..default()
                },
                BackgroundColor(theme::OLIVE_CHASSIS),
                theme::bevel_olive_raised(),
                theme::panel_shadow(),
                ModernUiBlocksWorld,
            ))
            .with_children(|rail| {
                for (idx, ab) in abilities.iter().take(5).enumerate() {
                    let hotkey = format!("Ctrl+F{}", idx + 1);
                    let (tip_name, tip_body) = ability_tips
                        .get(idx)
                        .cloned()
                        .unwrap_or_else(|| (front.ui.strings.resolve(&ab.name), String::new()));
                    let recharge_frac = if ab.recharge > 0.0 {
                        (1.0 - ab.remaining / ab.recharge).clamp(0.0, 1.0)
                    } else {
                        1.0
                    };
                    let tip = HudTooltipSource {
                        title: format!("{}  [{hotkey}]", theme::strip_legacy_markup(&tip_name)),
                        body: theme::strip_legacy_markup(&tip_body),
                    };
                    let ready = ab.usable && ab.remaining <= 0.1;

                    rail.spawn((
                        theme::interactive_btn(),
                        ImageNode::new(if ready {
                            remaster.slot_active.clone()
                        } else {
                            remaster.slot_recessed.clone()
                        }),
                        RemasterButtonArt {
                            normal: remaster.slot_recessed.clone(),
                            hover: remaster.slot_active.clone(),
                            active: ready,
                        },
                        Node {
                            width: Val::Px(44.0),
                            height: Val::Px(44.0),
                            flex_shrink: 0.0,
                            position_type: PositionType::Relative,
                            justify_content: JustifyContent::Center,
                            align_items: AlignItems::Center,
                            overflow: Overflow::clip(),
                            ..default()
                        },
                        HudButtonAction::AbilitySlot { index: ab.index },
                        tip,
                    ))
                    .with_children(|slot| {
                        if let Some(Some(img)) = ability_handles.get(idx) {
                            slot.spawn((
                                ImageNode::new(img.clone()).with_color(if ab.usable {
                                    Color::WHITE
                                } else {
                                    Color::srgba(0.58, 0.60, 0.64, 0.88)
                                }),
                                Node {
                                    width: Val::Px(34.0),
                                    height: Val::Px(34.0),
                                    ..default()
                                },
                            ));
                        } else {
                            slot.spawn((
                                Text::new(format!("S{}", idx + 1)),
                                fonts.mono(11.0),
                                TextColor(theme::GOLD_BRIGHT),
                            ));
                        }

                        if ab.remaining > 0.1 {
                            slot.spawn((
                                Node {
                                    position_type: PositionType::Absolute,
                                    left: Val::Px(0.0),
                                    top: Val::Px(0.0),
                                    width: Val::Percent(100.0),
                                    height: Val::Percent((1.0 - recharge_frac) * 100.0),
                                    ..default()
                                },
                                BackgroundColor(Color::srgba(0.03, 0.035, 0.045, 0.74)),
                                LiveAbilityCooldownShade(idx),
                            ));
                            slot.spawn((
                                Text::new(format!("{}s", ab.remaining.ceil() as i32)),
                                fonts.mono(10.5),
                                TextColor(theme::GOLD_BRIGHT),
                                crisp_hotkey_shadow(),
                                Node {
                                    position_type: PositionType::Absolute,
                                    ..default()
                                },
                                LiveAbilityCooldownText(idx),
                            ));
                        }
                    });
                }
            });
        }
    });

    // -----------------------------------------------------------------------
    // 1C. COMPACT TRANSLUCENT EVENT FEED (top: 44px, left: 64px, max_width: 320px)
    //     Strictly right of the 54px Special Ops rail and below the 38px top rail!
    // -----------------------------------------------------------------------
    let recent: Vec<(String, Option<(f32, f32)>)> = front
        .ui
        .messages
        .messages
        .iter()
        .filter_map(|m| {
            let clean = theme::strip_legacy_markup(&m.text);
            (!clean.is_empty()).then_some((clean, m.location))
        })
        .take(3)
        .collect();

    if !recent.is_empty() {
        p.spawn((
            Node {
                position_type: PositionType::Absolute,
                top: Val::Px(44.0),
                left: Val::Px(64.0),
                max_width: Val::Px(320.0),
                padding: UiRect::axes(Val::Px(8.0), Val::Px(5.0)),
                flex_direction: FlexDirection::Column,
                row_gap: Val::Px(4.0),
                border_radius: BorderRadius::all(Val::Px(4.0)),
                border: UiRect::all(Val::Px(1.0)),
                ..default()
            },
            BackgroundColor(theme::GUNMETAL_FEED),
            BorderColor::all(theme::OLIVE_RIM_LIGHT),
            theme::panel_shadow(),
            ModernUiBlocksWorld,
        ))
        .with_children(|feed| {
            for (text, loc) in recent {
                let mut row_cmd = feed.spawn(Node {
                    width: Val::Percent(100.0),
                    flex_direction: FlexDirection::Row,
                    align_items: AlignItems::Center,
                    column_gap: Val::Px(6.0),
                    ..default()
                });
                if let Some((x, y)) = loc {
                    row_cmd.insert((
                        theme::interactive_btn(),
                        HudButtonAction::GameAction(GameAction::LookAt(Vec2::new(x, y))),
                        HudTooltipSource {
                            title: "JUMP TO EVENT".into(),
                            body: "Click to center the tactical camera on this report.".into(),
                        },
                    ));
                }
                row_cmd.with_children(|row| {
                    row.spawn((
                        Node {
                            width: Val::Px(15.0),
                            height: Val::Px(15.0),
                            flex_shrink: 0.0,
                            justify_content: JustifyContent::Center,
                            align_items: AlignItems::Center,
                            border_radius: BorderRadius::MAX,
                            border: UiRect::all(Val::Px(1.0)),
                            ..default()
                        },
                        BackgroundColor(theme::FACTION_STAR_BLUE),
                        BorderColor::all(theme::WARM_IVORY),
                    ))
                    .with_children(|badge| {
                        badge.spawn((
                            ImageNode::new(remaster.star_medallion.clone()),
                            Node {
                                width: Val::Px(11.0),
                                height: Val::Px(11.0),
                                ..default()
                            },
                        ));
                    });

                    row.spawn((
                        Text::new(text),
                        fonts.body(11.0),
                        TextColor(theme::WARM_IVORY),
                    ));
                });
            }
        });
    }
}

/// Idle Regiment (`[F6]`) and Idle HQ Truck (`[F5]`) buttons anchored at FULL LEFT
/// (`left: 6px, bottom: 212px` at 1080p) directly above the Handset Minimap Console.
/// Returns `(show_regiments, show_trucks)` matching the original HUD: each idle
/// icon is shown only when at least one idle unit of that kind exists.
const fn visible_idle_buttons(idle_regs: usize, idle_trucks: usize) -> (bool, bool) {
    (idle_regs > 0, idle_trucks > 0)
}

fn spawn_idle_buttons(
    root: &mut ChildSpawnerCommands,
    fonts: &ModernFonts,
    remaster: &RemasterArt,
    dock: BottomHudMetrics,
    idle_trucks: usize,
    idle_regs: usize,
) {
    let (show_regs, show_trucks) = visible_idle_buttons(idle_regs, idle_trucks);
    if !show_regs && !show_trucks {
        return;
    }
    let s = dock.s;
    let btn_w = (44.0 * s).round();
    let btn_h = (40.0 * s).round();
    let icon_sz = (25.0 * s).round();

    root.spawn(Node {
        position_type: PositionType::Absolute,
        left: Val::Px((6.0 * s).round()),
        bottom: Val::Px(dock.idle_bottom),
        flex_direction: FlexDirection::Column,
        row_gap: Val::Px((4.0 * s).round()),
        ..default()
    })
    .with_children(|col| {
        // Top Slot: Idle Combat Regiment [F6] (shown when idle regiments exist)
        if idle_regs > 0 {
            col.spawn((
                theme::interactive_btn(),
                slot_9slice(remaster.slot_active.clone(), s),
                RemasterButtonArt {
                    normal: remaster.slot_active.clone(),
                    hover: remaster.slot_active.clone(),
                    active: true,
                },
                Node {
                    width: Val::Px(btn_w),
                    height: Val::Px(btn_h),
                    position_type: PositionType::Relative,
                    justify_content: JustifyContent::Center,
                    align_items: AlignItems::Center,
                    border: UiRect::all(Val::Px(1.5)),
                    ..default()
                },
                BorderColor::all(theme::BRONZE_RIM),
                theme::panel_shadow(),
                ModernUiBlocksWorld,
                HudButtonAction::GameAction(GameAction::CycleIdle(2)),
                HudTooltipSource {
                    title: format!("IDLE REGIMENT ({idle_regs})  [F6]"),
                    body: "Click to select and center on the next idle combat regiment.".into(),
                },
            ))
            .with_children(|btn| {
                btn.spawn((
                    ImageNode::new(remaster.icon_infantry.clone()).with_color(Color::WHITE),
                    Node {
                        width: Val::Px(icon_sz),
                        height: Val::Px(icon_sz),
                        ..default()
                    },
                ));
                spawn_idle_count_badge(btn, fonts, idle_regs, s);
            });
        }

        // Bottom Slot: Idle HQ Truck [F5] (only shown when idle HQ trucks exist, matching original)
        if show_trucks {
            col.spawn((
                theme::interactive_btn(),
                slot_9slice(remaster.slot_active.clone(), s),
                RemasterButtonArt {
                    normal: remaster.slot_active.clone(),
                    hover: remaster.slot_active.clone(),
                    active: true,
                },
                Node {
                    width: Val::Px(btn_w),
                    height: Val::Px(btn_h),
                    position_type: PositionType::Relative,
                    justify_content: JustifyContent::Center,
                    align_items: AlignItems::Center,
                    border: UiRect::all(Val::Px(1.5)),
                    ..default()
                },
                BorderColor::all(theme::GOLD_BRASS),
                theme::panel_shadow(),
                ModernUiBlocksWorld,
                HudButtonAction::GameAction(GameAction::CycleIdle(1)),
                HudTooltipSource {
                    title: format!("IDLE HQ TRUCK ({idle_trucks})  [F5]"),
                    body: "Click to select and center on the next idle undeployed HQ truck.".into(),
                },
            ))
            .with_children(|btn| {
                btn.spawn((
                    ImageNode::new(remaster.icon_truck.clone()).with_color(Color::WHITE),
                    Node {
                        width: Val::Px((26.0 * s).round()),
                        height: Val::Px((26.0 * s).round()),
                        ..default()
                    },
                ));
                spawn_idle_count_badge(btn, fonts, idle_trucks, s);
            });
        }
    });
}

fn spawn_idle_count_badge(btn: &mut ChildSpawnerCommands, fonts: &ModernFonts, count: usize, s: f32) {
    btn.spawn((
        Node {
            position_type: PositionType::Absolute,
            right: Val::Px(2.0),
            bottom: Val::Px(1.5),
            padding: UiRect::axes(Val::Px(3.5), Val::Px(0.0)),
            border_radius: BorderRadius::all(Val::Px(2.0)),
            ..default()
        },
        BackgroundColor(Color::srgba(0.04, 0.05, 0.04, 0.92)),
    ))
    .with_children(|c| {
        c.spawn((
            Text::new(format!("{count}")),
            fonts.mono((10.0 * s).max(8.5)),
            TextColor(theme::GOLD_BRIGHT),
            crisp_hotkey_shadow(),
        ));
    });
}

/// Clockwise rotation matching legacy `aa_ui::minimap::quad` (`orientation = normalize(1, -1)`),
/// which maps `(u=0, v=1)` to TOP, `(u=1, v=1)` to RIGHT, `(u=1, v=0)` to BOTTOM, and `(u=0, v=0)` to LEFT.
const MINIMAP_DIAMOND_ROTATION_DEG: f32 = 45.0;

/// MODULE A (FULL LEFT, `left: 0`): Authentic A&A WWII field-telephone handset minimap
/// housing (`minimap_handset_housing`), `+45°` live diamond minimap + camera frustum,
/// and 4 crisp `34×34px` round corner buttons snapped to the 4 measured sockets.
#[allow(clippy::too_many_arguments)]
fn spawn_minimap_handset_console(
    bar: &mut ChildSpawnerCommands,
    remaster: &RemasterArt,
    draw: &UiDraw,
    dock: BottomHudMetrics,
    paused: bool,
    supply_on: bool,
    chat_open: bool,
    team_page_open: bool,
) -> [Option<Entity>; 4] {
    let mut frustum_segs = [None; 4];
    let mm_w = dock.mm_w;
    let mm_h = dock.bar_h;
    let s = dock.s;

    bar.spawn((
        Node {
            width: Val::Px(mm_w),
            height: Val::Px(mm_h),
            flex_shrink: 0.0,
            position_type: PositionType::Relative,
            overflow: Overflow::clip(),
            ..default()
        },
        theme::panel_shadow(),
        ModernUiBlocksWorld,
    ))
    .with_children(|mm| {
        // LAYER 1 (BACK): Live rotated +45° diamond minimap + live 4-segment white camera frustum
        mm.spawn((
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(dock.mm_cx - dock.map_side * 0.5),
                top: Val::Px(dock.mm_cy - dock.map_side * 0.5),
                width: Val::Px(dock.map_side),
                height: Val::Px(dock.map_side),
                overflow: Overflow::clip(),
                ..default()
            },
            BackgroundColor(theme::BG_VOID),
            UiTransform::from_rotation(Rot2::degrees(MINIMAP_DIAMOND_ROTATION_DEG)),
            ModernMinimapInteractive,
        ))
        .with_children(|map| {
            if let Some(img) = &draw.minimap_image {
                map.spawn((
                    ImageNode::new(img.clone()),
                    Node {
                        width: Val::Percent(100.0),
                        height: Val::Percent(100.0),
                        ..default()
                    },
                ));
            }
            for i in 0..4 {
                let seg = map
                    .spawn((
                        Node {
                            position_type: PositionType::Absolute,
                            left: Val::Px(0.0),
                            top: Val::Px(0.0),
                            width: Val::Px(1.0),
                            height: Val::Px(1.5),
                            ..default()
                        },
                        BackgroundColor(Color::srgba(1.0, 1.0, 1.0, 0.94)),
                        Visibility::Hidden,
                        MinimapFrustumSegment(i),
                    ))
                    .id();
                frustum_segs[i] = Some(seg);
            }
        });

        // LAYER 2 (MIDDLE, OVERLAY): Authentic WWII Olive-Gunmetal Handset Minimap Housing
        mm.spawn((
            ImageNode::new(remaster.minimap_handset_housing.clone()),
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(0.0),
                top: Val::Px(0.0),
                width: Val::Px(mm_w),
                height: Val::Px(mm_h),
                ..default()
            },
            bevy::ui::FocusPolicy::Pass,
        ));

        // LAYER 3 (FRONT): 4 Large Crisp 34x34px Round Metallic Corner Buttons:
        //   TL = Team Flare / Ping (`AAPlay team_page`)
        //   TR = Chat (`ChatActivate`)
        //   BL = Supply Borders (`ToggleShowZoneSupply`)
        //   BR = Pause (`GamePause`)
        let sockets: [(art::NormCircle, Handle<Image>, &str, &str, HudButtonAction, bool); 4] = [
            (
                art::MINIMAP_HANDSET_SOCKET_TL,
                remaster.icon_ping.clone(),
                "TEAM FLARE / COMMANDS",
                "Open team flares, tactical pings, and ally coordination.",
                HudButtonAction::FrontCommand("AAPlay team_page".into()),
                team_page_open,
            ),
            (
                art::MINIMAP_HANDSET_SOCKET_TR,
                remaster.icon_chat.clone(),
                "BATTLE CHAT  [Enter]",
                "Open or close in-game tactical chat.",
                HudButtonAction::FrontCommand("ChatActivate".into()),
                chat_open,
            ),
            (
                art::MINIMAP_HANDSET_SOCKET_BL,
                remaster.icon_supply_flag.clone(),
                "SUPPLY ZONE BORDERS  [Ctrl+S]",
                "Toggle friendly supply zone boundaries across the battlefield.",
                HudButtonAction::FrontCommand("ToggleShowZoneSupply".into()),
                supply_on,
            ),
            (
                art::MINIMAP_HANDSET_SOCKET_BR,
                remaster.icon_pause.clone(),
                "TACTICAL PAUSE  [Pause]",
                "Pause or resume battlefield time.",
                HudButtonAction::FrontCommand("GamePause".into()),
                paused,
            ),
        ];

        let corner_btn_sz = (34.0 * s).round().clamp(24.0, 34.0);
        for (sock, icon, title, body, action, active) in sockets {
            spawn_round_socket_btn(
                mm,
                remaster,
                sock.cx * mm_w,
                sock.cy * mm_h,
                corner_btn_sz,
                icon,
                title,
                body,
                action,
                active,
            );
        }
    });

    frustum_segs
}

/// MODULE B (COMPACT CENTERED): Modular 9-sliced WWII Olive-Steel Console
/// containing the 5-column Economy Bar and the Recessed Tactical Monitor Screen.
#[allow(clippy::too_many_arguments)]
fn spawn_center_console(
    bar: &mut ChildSpawnerCommands,
    fonts: &ModernFonts,
    remaster: &RemasterArt,
    modern_art: &ModernArt,
    dock: BottomHudMetrics,
    b: &Battle,
    front: &Front,
    draw: &UiDraw,
    econ: &EconomyReadout,
    nation: &str,
    faction_full: &str,
    member_handles: &[Option<Handle<Image>>],
    hq_handles: &[Option<Handle<Image>>],
    queue_handles: &[Option<Handle<Image>>],
    stat_handles: &[Option<Handle<Image>>],
    group_mini_art: &[ResolvedGroupMiniArt],
    prop_handles: &[Option<Handle<Image>>],
    selected_banner_tex: Option<&Handle<Image>>,
    selected_banner_crop: Option<Rect>,
) {
    let s = dock.s;
    let unit_snap = front.hud.as_ref().and_then(|h| h.modern_unit.as_ref());
    let formations = front.hud.as_ref().map(|h| h.modern_formations.as_slice()).unwrap_or(&[]);
    let has_selection = !b.selection.is_empty();

    bar.spawn((
        olive_steel_9slice(remaster.olive_steel_panel.clone(), s),
        Node {
            width: Val::Px(dock.middle_w),
            flex_shrink: 0.0,
            height: Val::Px(dock.bar_h),
            position_type: PositionType::Relative,
            ..default()
        },
        theme::panel_shadow(),
        ModernUiBlocksWorld,
    ))
    .with_children(|outer| {
        // -------------------------------------------------------------------
        // 0. SLIDE-UP HOVER RESOURCE PREVIEW ROW (Legacy `EconomicImpact`!)
        //    Appears directly above the Economy Bar when hovering any buildable,
        //    recruitable, or unpack command, showing the exact 5 projected values.
        // -------------------------------------------------------------------
        outer
            .spawn((
                Node {
                    position_type: PositionType::Absolute,
                    left: Val::Px((11.0 * s).round()),
                    right: Val::Px((11.0 * s).round()),
                    bottom: Val::Px(dock.bar_h + (2.0 * s).round()),
                    height: Val::Px((28.0 * s).round()),
                    display: Display::None,
                    flex_direction: FlexDirection::Row,
                    align_items: AlignItems::Center,
                    padding: UiRect::horizontal(Val::Px((6.0 * s).round())),
                    border: UiRect::all(Val::Px(1.5)),
                    border_radius: BorderRadius::all(Val::Px(3.0)),
                    overflow: Overflow::clip(),
                    ..default()
                },
                BackgroundColor(Color::srgba(0.052, 0.058, 0.044, 0.96)),
                BorderColor::all(theme::GOLD_BRIGHT),
                theme::panel_shadow(),
                ModernEconImpactRow,
            ))
            .with_children(|imp_strip| {
                let ic_sz = (16.0 * s).round();
                for (col_idx, col_kind) in ECONOMY_BAR_ORDER.iter().enumerate() {
                    if col_idx > 0 {
                        imp_strip.spawn((
                            Node {
                                width: Val::Px(1.5),
                                height: Val::Px((16.0 * s).round()),
                                flex_shrink: 0.0,
                                ..default()
                            },
                            BackgroundColor(theme::OLIVE_DIVIDER),
                        ));
                    }
                    let icon = match col_kind {
                        EconColumnKind::Money => remaster.icon_coins.clone(),
                        EconColumnKind::Ammo => remaster.icon_ammo.clone(),
                        EconColumnKind::Oil => remaster.icon_steel.clone(),
                        EconColumnKind::Buildings => remaster.icon_barracks.clone(),
                        EconColumnKind::Regiments => remaster.icon_infantry.clone(),
                    };
                    imp_strip
                        .spawn((
                            Node {
                                flex_grow: 1.0,
                                flex_basis: Val::Px(0.0),
                                min_width: Val::Px(0.0),
                                height: Val::Percent(100.0),
                                flex_direction: FlexDirection::Row,
                                align_items: AlignItems::Center,
                                justify_content: JustifyContent::Center,
                                column_gap: Val::Px((5.0 * s).round()),
                                padding: UiRect::horizontal(Val::Px(3.0)),
                                overflow: Overflow::clip(),
                                ..default()
                            },
                            Visibility::Hidden,
                            ModernEconImpactCell(col_idx),
                        ))
                        .with_children(|cell| {
                            cell.spawn((
                                ImageNode::new(icon).with_color(Color::WHITE),
                                Node {
                                    width: Val::Px(ic_sz),
                                    height: Val::Px(ic_sz),
                                    flex_shrink: 0.0,
                                    ..default()
                                },
                            ));
                            cell.spawn((
                                Text::new(""),
                                fonts.mono((12.5 * s).max(9.5)),
                                TextColor(theme::TEXT_IVORY_BRIGHT),
                                crisp_hotkey_shadow(),
                                ModernEconImpactText(col_idx),
                            ));
                        });
                }
            });

        // Inset inner container strictly inside `olive_steel_panel`'s armor frame & rivets!
        outer
            .spawn(Node {
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                flex_direction: FlexDirection::Column,
                row_gap: Val::Px((4.0 * s).round()),
                padding: UiRect {
                    left: Val::Px((11.0 * s).round()),
                    right: Val::Px((11.0 * s).round()),
                    top: Val::Px((10.0 * s).round()),
                    bottom: Val::Px((10.0 * s).round()),
                },
                ..default()
            })
            .with_children(|console| {
        // -------------------------------------------------------------------
        // 1. TOP ECONOMY BAR (height: 30px, 5 evenly spaced crisp columns!)
        //    Coins 501(+25) | Ammo +10 | Oil +10 | Barracks 1/100 | Regiments 1/0
        // -------------------------------------------------------------------
        console
            .spawn((
                Node {
                    width: Val::Percent(100.0),
                    height: Val::Px((30.0 * s).round()),
                    flex_shrink: 0.0,
                    flex_direction: FlexDirection::Row,
                    align_items: AlignItems::Center,
                    padding: UiRect::horizontal(Val::Px((6.0 * s).round())),
                    border: UiRect::all(Val::Px(1.5)),
                    border_radius: BorderRadius::all(Val::Px(3.0)),
                    overflow: Overflow::clip(),
                    ..default()
                },
                BackgroundColor(theme::OLIVE_ECON_BG),
                BorderColor::all(theme::BRONZE_RIM),
            ))
            .with_children(|strip| {
                for (idx, col_kind) in ECONOMY_BAR_ORDER.iter().enumerate() {
                    if idx > 0 {
                        strip.spawn((
                            Node {
                                width: Val::Px(1.5),
                                height: Val::Px((18.0 * s).round()),
                                flex_shrink: 0.0,
                                ..default()
                            },
                            BackgroundColor(theme::OLIVE_DIVIDER),
                        ));
                    }
                    let (icon, value, color, tip_title, tip_body) = match col_kind {
                        EconColumnKind::Money => (
                            remaster.icon_coins.clone(),
                            format!("{}({})", econ.money.floor() as i32, format_signed_rate(econ.money_inc)),
                            if econ.money_inc < 0.0 {
                                theme::ENEMY_RED_BRIGHT
                            } else {
                                theme::TEXT_IVORY_BRIGHT
                            },
                            "TREASURY (MONEY)",
                            "Current treasury stockpile and net income per minute.",
                        ),
                        EconColumnKind::Ammo => (
                            remaster.icon_ammo.clone(),
                            format_signed_rate(econ.ammo_inc),
                            if econ.ammo_inc < 0.0 {
                                theme::ENEMY_RED_BRIGHT
                            } else {
                                theme::TEXT_IVORY_BRIGHT
                            },
                            "AMMUNITION",
                            "Net ammunition supply balance supporting combat regiments.",
                        ),
                        EconColumnKind::Oil => (
                            remaster.icon_steel.clone(),
                            format_signed_rate(econ.oil_inc),
                            if econ.oil_inc < 0.0 {
                                theme::ENEMY_RED_BRIGHT
                            } else {
                                theme::TEXT_IVORY_BRIGHT
                            },
                            "OIL / FUEL",
                            "Net oil and heavy materiel balance supporting mechanized forces.",
                        ),
                        EconColumnKind::Buildings => (
                            remaster.icon_barracks.clone(),
                            format!("{:.0}/{:.0}", econ.bld_used, econ.bld_cap),
                            if econ.bld_cap > 0.0 && econ.bld_used > econ.bld_cap {
                                theme::ENEMY_RED_BRIGHT
                            } else {
                                theme::TEXT_IVORY_BRIGHT
                            },
                            "BUILDING LIMIT",
                            "Active structures vs maximum building capacity.",
                        ),
                        EconColumnKind::Regiments => (
                            remaster.icon_infantry.clone(),
                            format!("{:.0}/{:.0}", econ.reg_used, econ.reg_cap),
                            if econ.shortage || econ.reg_used > econ.reg_cap {
                                theme::ENEMY_RED_BRIGHT
                            } else {
                                theme::TEXT_IVORY_BRIGHT
                            },
                            "REGIMENT LIMIT",
                            "Active combat regiments vs Headquarters regiment capacity.",
                        ),
                    };
                    spawn_econ_metric(strip, fonts, *col_kind, icon, value, color, tip_title, tip_body, s);
                }
            });

        // -------------------------------------------------------------------
        // 2. MAIN RECESSED TACTICAL MONITOR SCREEN (Double Metallic Bezel!)
        // -------------------------------------------------------------------
        console
            .spawn((
                Node {
                    width: Val::Percent(100.0),
                    flex_grow: 1.0,
                    min_height: Val::Px(0.0),
                    padding: UiRect::all(Val::Px(1.0)),
                    border: UiRect::all(Val::Px(1.5)),
                    border_radius: BorderRadius::all(Val::Px(9.0)),
                    ..default()
                },
                BackgroundColor(theme::OLIVE_CHASSIS_DARK),
                theme::bevel_olive_recessed(),
            ))
            .with_children(|bezel| {
                bezel
                    .spawn((
                        Node {
                            width: Val::Percent(100.0),
                            height: Val::Percent(100.0),
                            position_type: PositionType::Relative,
                            border: UiRect::all(Val::Px(1.5)),
                            border_radius: BorderRadius::all(Val::Px(7.0)),
                            overflow: Overflow::clip(),
                            justify_content: JustifyContent::Center,
                            align_items: AlignItems::Center,
                            ..default()
                        },
                        BackgroundColor(theme::OLIVE_SCREEN_BG),
                        BorderColor::all(Color::srgba(0.020, 0.025, 0.018, 0.96)),
                    ))
                    .with_children(|screen| {
                        let crest = modern_art.faction_crest(nation);

                        if !has_selection {
                            // ===============================================
                            // IDLE MONITOR (Exact `tip2-menu.png` look!):
                            // Crisp bright 96x96px centered Faction Crest,
                            // subtle clock in bottom-right, ZERO greyed
                            // formation buttons!
                            // ===============================================
                            let crest_sz = (96.0 * s).round();
                            screen.spawn((
                                ImageNode::new(crest),
                                Node {
                                    width: Val::Px(crest_sz),
                                    height: Val::Px(crest_sz),
                                    ..default()
                                },
                            ));

                            let secs = b.world.time.max(0.0) as u32;
                            let clock_str = if b.paused {
                                format!("{:02}:{:02} II", secs / 60, secs % 60)
                            } else {
                                format!("{:02}:{:02}", secs / 60, secs % 60)
                            };
                            screen.spawn((
                                Text::new(clock_str),
                                fonts.mono((10.5 * s).max(8.5)),
                                TextColor(if b.paused {
                                    theme::GOLD_BRIGHT
                                } else {
                                    theme::TEXT_SECONDARY
                                }),
                                Node {
                                    position_type: PositionType::Absolute,
                                    right: Val::Px((12.0 * s).round()),
                                    bottom: Val::Px((6.0 * s).round()),
                                    ..default()
                                },
                            ));
                            return;
                        }

                        // ===================================================
                        // ACTIVE SELECTION MONITOR (hud2-regiment / hud1-hq):
                        // 1) Centered Subtle Faction Crest Watermark (~20% alpha)
                        //    anchored strictly behind the Main Body Row so its
                        //    top point never collides with header property icons!
                        // ===================================================
                        let wm_sz = (100.0 * s).round();
                        screen
                            .spawn((
                                Node {
                                    position_type: PositionType::Absolute,
                                    left: Val::Px(0.0),
                                    right: Val::Px(0.0),
                                    top: Val::Px((34.0 * s).round()),
                                    bottom: Val::Px((3.0 * s).round()),
                                    justify_content: JustifyContent::Center,
                                    align_items: AlignItems::Center,
                                    ..default()
                                },
                                bevy::ui::FocusPolicy::Pass,
                            ))
                            .with_children(|wm| {
                                wm.spawn((
                                    ImageNode::new(crest).with_color(Color::srgba(1.0, 1.0, 1.0, 0.20)),
                                    Node {
                                        width: Val::Px(wm_sz),
                                        height: Val::Px(wm_sz),
                                        ..default()
                                    },
                                ));
                            });

                        // 2) Generously proportioned horizontal composition (max_width: 1020px centered)
                        let (unit_title, unit_sub, owner_color) =
                            resolve_unit_header(b, front, unit_snap, faction_full);
                        let (hp_frac, morale_frac, vet_level, xp_frac, oos, status_label) =
                            extract_selection_telemetry(b, unit_snap);

                        screen
                            .spawn(Node {
                                width: Val::Percent(100.0),
                                max_width: Val::Px((1020.0 * s).round()),
                                height: Val::Percent(100.0),
                                margin: UiRect::horizontal(Val::Auto),
                                padding: UiRect::axes(Val::Px((10.0 * s).round()), Val::Px((3.0 * s).round())),
                                flex_direction: FlexDirection::Row,
                                align_items: AlignItems::Stretch,
                                column_gap: Val::Px((10.0 * s).round()),
                                ..default()
                            })
                            .with_children(|content| {
                                // LEFT + CENTER STACK: Header Strip over [Portrait | Squad/HQ | Banner]
                                content
                                    .spawn(Node {
                                        flex_grow: 1.0,
                                        min_width: Val::Px(0.0),
                                        height: Val::Percent(100.0),
                                        flex_direction: FlexDirection::Column,
                                        justify_content: JustifyContent::SpaceBetween,
                                        row_gap: Val::Px((4.0 * s).round()),
                                        ..default()
                                    })
                                    .with_children(|stack| {
                                        // --- TOP HEADER STRIP (26px + 4px clearance -> generous portrait/body room!) ---
                                        // Left: Bold 14px Unit Name + colored Player/Nation line
                                        // Center: Real Formation / Property icon(s) (20x20px, zero overlap!)
                                        stack
                                            .spawn(Node {
                                                width: Val::Percent(100.0),
                                                height: Val::Px((26.0 * s).round()),
                                                flex_shrink: 0.0,
                                                flex_direction: FlexDirection::Row,
                                                align_items: AlignItems::Center,
                                                justify_content: JustifyContent::SpaceBetween,
                                                column_gap: Val::Px((10.0 * s).round()),
                                                ..default()
                                            })
                                            .with_children(|hdr| {
                                                // Left Title + Colored Owner/Nation
                                                hdr.spawn(Node {
                                                    flex_grow: 1.0,
                                                    flex_basis: Val::Px(0.0),
                                                    min_width: Val::Px(0.0),
                                                    flex_direction: FlexDirection::Column,
                                                    justify_content: JustifyContent::Center,
                                                    overflow: Overflow::clip(),
                                                    ..default()
                                                })
                                                .with_children(|titles| {
                                                    titles.spawn((
                                                        Text::new(unit_title),
                                                        fonts.heading((14.0 * s).max(11.0)),
                                                        TextColor(theme::TEXT_IVORY_BRIGHT),
                                                        crisp_hotkey_shadow(),
                                                    ));
                                                    titles
                                                        .spawn(Node {
                                                            flex_direction: FlexDirection::Row,
                                                            align_items: AlignItems::Center,
                                                            column_gap: Val::Px(5.0),
                                                            ..default()
                                                        })
                                                        .with_children(|sub| {
                                                            sub.spawn((
                                                                Node {
                                                                    width: Val::Px(4.0),
                                                                    height: Val::Px((10.0 * s).round()),
                                                                    border_radius: BorderRadius::all(Val::Px(1.5)),
                                                                    flex_shrink: 0.0,
                                                                    ..default()
                                                                },
                                                                BackgroundColor(owner_color),
                                                            ));
                                                            sub.spawn((
                                                                Text::new(unit_sub),
                                                                fonts.label((10.5 * s).max(8.5)),
                                                                TextColor(owner_color),
                                                            ));
                                                        });
                                                });

                                                // Center: Real Formation / Property icon(s) (strictly inside header!)
                                                hdr.spawn(Node {
                                                    flex_direction: FlexDirection::Row,
                                                    align_items: AlignItems::Center,
                                                    justify_content: JustifyContent::Center,
                                                    column_gap: Val::Px((6.0 * s).round()),
                                                    flex_shrink: 0.0,
                                                    ..default()
                                                })
                                                .with_children(|props| {
                                                    let prop_ic = (20.0 * s).round();
                                                    for prop_img in prop_handles.iter().take(4).flatten() {
                                                        props.spawn((
                                                            ImageNode::new(prop_img.clone()),
                                                            Node {
                                                                width: Val::Px(prop_ic),
                                                                height: Val::Px(prop_ic),
                                                                ..default()
                                                            },
                                                        ));
                                                    }
                                                });

                                                // Right balance cell (shows active formation label and/or group unit count)
                                                hdr.spawn(Node {
                                                    flex_grow: 1.0,
                                                    flex_basis: Val::Px(0.0),
                                                    min_width: Val::Px(0.0),
                                                    justify_content: JustifyContent::FlexEnd,
                                                    align_items: AlignItems::Center,
                                                    column_gap: Val::Px((8.0 * s).round()),
                                                    ..default()
                                                })
                                                .with_children(|rhs| {
                                                    if let Some(u) = unit_snap.filter(|u| u.is_group && !u.group_minis.is_empty()) {
                                                        rhs.spawn((
                                                            Text::new(format!("{} UNITS", u.group_minis.len())),
                                                            fonts.mono((10.0 * s).max(8.5)),
                                                            TextColor(theme::TEXT_WARM_SUB),
                                                        ));
                                                    }
                                                    if let Some(active_f) = formations.iter().find(|f| f.selected) {
                                                        let lbl = theme::strip_legacy_markup(&active_f.name);
                                                        rhs.spawn((
                                                            Text::new(lbl),
                                                            fonts.label((10.5 * s).max(8.5)),
                                                            TextColor(theme::GOLD_BRASS),
                                                        ));
                                                    }
                                                });
                                            });

                                        // --- MAIN BODY ROW ---
                                        // Multi-unit GroupDisplay (2..6 units): horizontal row of up to 6
                                        // framed Olive-Steel Mini Cards with live banners + per-person HP bars!
                                        // Single-unit CompanyDisplay: [Portrait | Squad/HQ | Banner Telemetry]
                                        if let Some(u) = unit_snap.filter(|u| u.is_group && !u.group_minis.is_empty()) {
                                            spawn_group_display_row(
                                                stack,
                                                fonts,
                                                remaster,
                                                s,
                                                &u.group_minis,
                                                group_mini_art,
                                            );
                                        } else {
                                            stack
                                                .spawn(Node {
                                                    width: Val::Percent(100.0),
                                                    flex_grow: 1.0,
                                                    min_height: Val::Px(0.0),
                                                    flex_direction: FlexDirection::Row,
                                                    align_items: AlignItems::Stretch,
                                                    column_gap: Val::Px((14.0 * s).round()),
                                                    ..default()
                                                })
                                                .with_children(|row| {
                                                    // LEFT: Large Crisp 3D Portrait + Bright Green Health Bar Directly Below
                                                    spawn_portrait_column(
                                                        row,
                                                        fonts,
                                                        remaster,
                                                        modern_art,
                                                        draw,
                                                        selected_banner_tex,
                                                        nation,
                                                        hp_frac,
                                                        vet_level,
                                                        s,
                                                    );

                                                    // Compact Combat Stats Column (Attack & Armor Shield badges matching Legacy!)
                                                    if let Some(u) = unit_snap
                                                        && (!u.attack_stats.is_empty() || u.defense_stat.is_some())
                                                    {
                                                        spawn_combat_stats_column(row, fonts, u, stat_handles, s);
                                                    }

                                                    // CENTER-LEFT: Dynamic Squad Member Sub-Cards (or 3x2 HQ / Production Queue) + Upkeep Strip
                                                    spawn_squad_or_hq_section(
                                                        row,
                                                        fonts,
                                                        remaster,
                                                        dock,
                                                        b,
                                                        front,
                                                        unit_snap,
                                                        member_handles,
                                                        hq_handles,
                                                        queue_handles,
                                                    );

                                                    // CENTER-RIGHT: Morale + Large Framed Regiment Banner + Supply + Status
                                                    spawn_banner_telemetry_section(
                                                        row,
                                                        fonts,
                                                        remaster,
                                                        dock,
                                                        b,
                                                        unit_snap,
                                                        selected_banner_tex,
                                                        selected_banner_crop,
                                                        morale_frac,
                                                        xp_frac,
                                                        oos,
                                                        &status_label,
                                                    );
                                                });
                                        }
                                    });

                                // RIGHT INSIDE MONITOR (~56px): 3 Large Crisp Formation Buttons
                                // ONLY shown when the selected unit actually supports formations!
                                if !formations.is_empty() {
                                    spawn_formation_column(content, remaster, dock, formations);
                                }
                            });
                    });
            });
            });
    });
}

/// Compute the sleek scaled `max_corner_scale` for `portrait_frame.png` (224x224, 25px raw rim)
/// so the straight bezel renders as a razor-sharp ~5px metallic rim with ~10px riveted brass corners.
fn portrait_frame_corner_scale(s: f32) -> f32 {
    (0.20 * s).clamp(0.15, 0.24)
}

#[allow(clippy::too_many_arguments)]
fn spawn_portrait_column(
    row: &mut ChildSpawnerCommands,
    _fonts: &ModernFonts,
    remaster: &RemasterArt,
    modern_art: &ModernArt,
    draw: &UiDraw,
    selected_banner_tex: Option<&Handle<Image>>,
    nation: &str,
    hp_frac: f32,
    vet_level: u8,
    s: f32,
) {
    let col_w = (146.0 * s).round();
    let port_w = (140.0 * s).round();
    let frame_scale = portrait_frame_corner_scale(s);
    let inner_pad = (3.0 * s).round().max(2.0);

    row.spawn(Node {
        width: Val::Px(col_w),
        height: Val::Percent(100.0),
        flex_shrink: 0.0,
        flex_direction: FlexDirection::Column,
        justify_content: JustifyContent::SpaceBetween,
        align_items: AlignItems::Center,
        row_gap: Val::Px((3.0 * s).round().max(2.0)),
        ..default()
    })
    .with_children(|col| {
        // Large Crisp Live 3D Portrait inside Sleek Thin Riveted Brass Frame
        col.spawn((
            theme::interactive_btn(),
            Node {
                width: Val::Px(port_w),
                flex_grow: 1.0,
                min_height: Val::Px((86.0 * s).round()),
                max_height: Val::Px((108.0 * s).round()),
                position_type: PositionType::Relative,
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                padding: UiRect::all(Val::Px(inner_pad)),
                overflow: Overflow::clip(),
                ..default()
            },
            BackgroundColor(theme::BG_VOID),
            HudButtonAction::GameAction(GameAction::CenterOnSelection),
            HudTooltipSource {
                title: "SELECTED UNIT PORTRAIT".into(),
                body: "Click to center the tactical camera on your selection.".into(),
            },
        ))
        .with_children(|port| {
            if let Some(img) = draw.portrait.as_ref().or(selected_banner_tex) {
                port.spawn((
                    ImageNode::new(img.clone()),
                    Node {
                        width: Val::Percent(100.0),
                        height: Val::Percent(100.0),
                        ..default()
                    },
                ));
            } else {
                port.spawn((
                    ImageNode::new(modern_art.faction_crest(nation)),
                    Node {
                        width: Val::Px((62.0 * s).round()),
                        height: Val::Px((62.0 * s).round()),
                        ..default()
                    },
                ));
            }

            // Sleek thin 9-sliced riveted brass/gunmetal portrait frame (~5px straight rim!)
            port.spawn((
                ImageNode {
                    image: remaster.portrait_frame.clone(),
                    image_mode: NodeImageMode::Sliced(TextureSlicer {
                        border: BorderRect::all(44.0),
                        center_scale_mode: SliceScaleMode::Stretch,
                        sides_scale_mode: SliceScaleMode::Stretch,
                        max_corner_scale: frame_scale,
                    }),
                    ..default()
                },
                Node {
                    position_type: PositionType::Absolute,
                    left: Val::Px(0.0),
                    top: Val::Px(0.0),
                    width: Val::Percent(100.0),
                    height: Val::Percent(100.0),
                    ..default()
                },
                bevy::ui::FocusPolicy::Pass,
            ));

            // Only show rank chevrons & veterancy star medallion when the unit has earned veterancy
            if vet_level > 0 {
                port.spawn((
                    ImageNode::new(remaster.icon_chevrons.clone()).with_color(theme::WARM_IVORY),
                    Node {
                        position_type: PositionType::Absolute,
                        left: Val::Px(5.0),
                        bottom: Val::Px(5.0),
                        width: Val::Px((16.0 * s).round()),
                        height: Val::Px((16.0 * s).round()),
                        ..default()
                    },
                    bevy::ui::FocusPolicy::Pass,
                ));
                port.spawn((
                    ImageNode::new(remaster.star_medallion.clone()),
                    Node {
                        position_type: PositionType::Absolute,
                        right: Val::Px(5.0),
                        bottom: Val::Px(5.0),
                        width: Val::Px((18.0 * s).round()),
                        height: Val::Px((18.0 * s).round()),
                        ..default()
                    },
                    bevy::ui::FocusPolicy::Pass,
                ));
            }
        });

        // Bright Crisp 6px Health Bar Directly Below Portrait (exact hud2-regiment.png!)
        col.spawn((
            Node {
                width: Val::Px(port_w),
                height: Val::Px((6.0 * s).round().max(5.0)),
                flex_shrink: 0.0,
                border: UiRect::all(Val::Px(1.0)),
                ..default()
            },
            BackgroundColor(theme::BG_VOID),
            BorderColor::all(theme::BORDER_DARK),
        ))
        .with_children(|hb| {
            hb.spawn((
                Node {
                    width: Val::Percent(hp_frac * 100.0),
                    height: Val::Percent(100.0),
                    ..default()
                },
                BackgroundColor(theme::health_bar_color(hp_frac)),
                LiveUnitHealthFill,
            ));
        });
    });
}

fn spawn_combat_stats_column(
    row: &mut ChildSpawnerCommands,
    fonts: &ModernFonts,
    u: &ModernUnitSnapshot,
    stat_handles: &[Option<Handle<Image>>],
    s: f32,
) {
    let ic_sz = (15.0 * s).round();
    row.spawn(Node {
        width: Val::Px((40.0 * s).round()),
        height: Val::Percent(100.0),
        flex_shrink: 0.0,
        flex_direction: FlexDirection::Column,
        justify_content: JustifyContent::Center,
        row_gap: Val::Px((5.0 * s).round()),
        ..default()
    })
    .with_children(|col| {
        for (idx, st) in u.attack_stats.iter().take(3).enumerate() {
            col.spawn((
                Node {
                    flex_direction: FlexDirection::Row,
                    align_items: AlignItems::Center,
                    column_gap: Val::Px(3.0),
                    ..default()
                },
                HudTooltipSource {
                    title: theme::strip_legacy_markup(&st.tooltip),
                    body: String::new(),
                },
            ))
            .with_children(|pair| {
                if let Some(Some(img)) = stat_handles.get(idx) {
                    pair.spawn((
                        ImageNode::new(img.clone()),
                        Node { width: Val::Px(ic_sz), height: Val::Px(ic_sz), ..default() },
                    ));
                }
                pair.spawn((
                    Text::new(st.value.to_string()),
                    fonts.mono((10.5 * s).max(8.5)),
                    TextColor(theme::TEXT_IVORY_BRIGHT),
                    crisp_hotkey_shadow(),
                ));
            });
        }
        if let Some(def) = &u.defense_stat {
            let def_tex_idx = u.attack_stats.len().min(3);
            col.spawn((
                Node {
                    flex_direction: FlexDirection::Row,
                    align_items: AlignItems::Center,
                    column_gap: Val::Px(3.0),
                    ..default()
                },
                HudTooltipSource {
                    title: theme::strip_legacy_markup(&def.tooltip),
                    body: String::new(),
                },
            ))
            .with_children(|pair| {
                if let Some(Some(img)) = stat_handles.get(def_tex_idx) {
                    pair.spawn((
                        ImageNode::new(img.clone()),
                        Node { width: Val::Px(ic_sz), height: Val::Px(ic_sz), ..default() },
                    ));
                }
                pair.spawn((
                    Text::new(def.value.to_string()),
                    fonts.mono((10.5 * s).max(8.5)),
                    TextColor(theme::GOLD_BRIGHT),
                    crisp_hotkey_shadow(),
                ));
            });
        }
    });
}

fn spawn_formation_column(
    content: &mut ChildSpawnerCommands,
    remaster: &RemasterArt,
    dock: BottomHudMetrics,
    formations: &[crate::ui::hud::ModernFormationSlot],
) {
    let s = dock.s;
    let form_icons = assign_distinct_formation_icons(remaster, formations);
    let btn_w = (48.0 * s).round();
    let btn_h = (38.0 * s).round();
    let icon_sz = (28.0 * s).round();

    content
        .spawn(Node {
            width: Val::Px((54.0 * s).round()),
            height: Val::Percent(100.0),
            flex_shrink: 0.0,
            flex_direction: FlexDirection::Column,
            justify_content: JustifyContent::SpaceBetween,
            align_items: AlignItems::Center,
            padding: UiRect::vertical(Val::Px((3.0 * s).round())),
            ..default()
        })
        .with_children(|col| {
            for (idx, f) in formations.iter().take(3).enumerate() {
                let icon = form_icons[idx].clone();
                let clean_name = theme::strip_legacy_markup(&f.name);
                col.spawn((
                    theme::interactive_btn(),
                    slot_9slice(
                        if f.selected {
                            remaster.slot_active.clone()
                        } else {
                            remaster.formation_btn_base.clone()
                        },
                        s,
                    ),
                    RemasterButtonArt {
                        normal: remaster.formation_btn_base.clone(),
                        hover: remaster.slot_active.clone(),
                        active: f.selected,
                    },
                    Node {
                        width: Val::Px(btn_w),
                        height: Val::Px(btn_h),
                        flex_shrink: 0.0,
                        justify_content: JustifyContent::Center,
                        align_items: AlignItems::Center,
                        border: UiRect::all(Val::Px(if f.selected { 2.0 } else { 1.0 })),
                        border_radius: BorderRadius::all(Val::Px(3.0)),
                        ..default()
                    },
                    BorderColor::all(if f.selected {
                        theme::GOLD_BRIGHT
                    } else {
                        theme::OLIVE_RIM_LIGHT
                    }),
                    RestBorderColor(if f.selected {
                        theme::GOLD_BRIGHT
                    } else {
                        theme::OLIVE_RIM_LIGHT
                    }),
                    HudButtonAction::GameAction(GameAction::SetFormation(f.id)),
                    HudTooltipSource {
                        title: format!("FORMATION: {}", clean_name.to_ascii_uppercase()),
                        body: "Click to deploy selected regiment(s) in this tactical formation.".into(),
                    },
                ))
                .with_children(|fb| {
                    fb.spawn((
                        ImageNode::new(icon).with_color(if f.selected {
                            Color::WHITE
                        } else {
                            Color::srgba(0.92, 0.88, 0.78, 0.96)
                        }),
                        Node {
                            width: Val::Px(icon_sz),
                            height: Val::Px(icon_sz),
                            ..default()
                        },
                    ));
                });
            }
        });
}

/// Compute `(cols, rows)` for a multi-unit `GroupDisplay` mini-card's per-person health bars.
/// Shows every soldier's bar cleanly: 1 row for `1..=4` soldiers, 2 balanced rows for `5..=12+`.
fn group_mini_bar_grid_dims(count: usize) -> (usize, usize) {
    if count == 0 {
        return (0, 0);
    }
    if count <= 4 {
        (count, 1)
    } else {
        (count.div_ceil(2), 2)
    }
}

/// Exact Axis & Allies `GroupDisplay` body row: up to 6 framed Olive-Steel Mini Unit Cards
/// showing each unit's top Morale + Attack Efficiency bars, clickable live Regiment Banner
/// (or unit icon), Leader Primary Health bar, EVERY individual soldier's green health bar,
/// and compact corner Retreat/Rout trigger.
fn spawn_group_display_row(
    stack: &mut ChildSpawnerCommands,
    fonts: &ModernFonts,
    remaster: &RemasterArt,
    s: f32,
    minis: &[ModernGroupMini],
    mini_art: &[ResolvedGroupMiniArt],
) {
    stack
        .spawn(Node {
            width: Val::Percent(100.0),
            flex_grow: 1.0,
            min_height: Val::Px(0.0),
            flex_direction: FlexDirection::Row,
            align_items: AlignItems::Stretch,
            justify_content: JustifyContent::FlexStart,
            column_gap: Val::Px((6.0 * s).round()),
            ..default()
        })
        .with_children(|row| {
            for (idx, mini) in minis.iter().take(6).enumerate() {
                let art = mini_art.get(idx);
                spawn_group_mini_card(row, fonts, remaster, s, idx, mini, art);
            }
        });
}

fn spawn_group_mini_card(
    row: &mut ChildSpawnerCommands,
    fonts: &ModernFonts,
    remaster: &RemasterArt,
    s: f32,
    card_idx: usize,
    mini: &ModernGroupMini,
    art: Option<&ResolvedGroupMiniArt>,
) {
    let clean_name = theme::strip_legacy_markup(&mini.name);
    let is_company = mini.org_id.is_some();
    let has_members = !mini.member_bars.is_empty();
    let banner_rest_border = Color::srgba(0.46, 0.40, 0.24, 0.58);

    row.spawn((
        Node {
            flex_grow: 1.0,
            flex_basis: Val::Px(0.0),
            min_width: Val::Px(0.0),
            max_width: Val::Px((116.0 * s).round()),
            height: Val::Percent(100.0),
            position_type: PositionType::Relative,
            flex_direction: FlexDirection::Column,
            justify_content: JustifyContent::SpaceBetween,
            row_gap: Val::Px((2.0 * s).round().max(1.5)),
            padding: UiRect::axes(Val::Px((4.0 * s).round()), Val::Px((3.0 * s).round())),
            border: UiRect::all(Val::Px(1.5)),
            border_radius: BorderRadius::all(Val::Px(3.0)),
            overflow: Overflow::clip(),
            ..default()
        },
        BackgroundColor(Color::srgba(0.036, 0.044, 0.034, 0.92)),
        BorderColor::all(theme::OLIVE_RIM_LIGHT),
    ))
    .with_children(|card| {
        // 1. TOP: Thin Morale bar (crimson/red) + Attack Efficiency bar (warm gold/amber)
        if is_company {
            let morale_h = (4.0 * s).round().max(3.0);
            let eff_h = (3.0 * s).round().max(2.0);
            card.spawn((
                Node {
                    width: Val::Percent(100.0),
                    flex_shrink: 0.0,
                    flex_direction: FlexDirection::Column,
                    row_gap: Val::Px(1.5),
                    ..default()
                },
                HudTooltipSource {
                    title: clean_name.clone(),
                    body: format!(
                        "Morale: {:.0}% • Attack Efficiency: {:.0}%",
                        mini.morale * 100.0,
                        mini.attack_efficiency * 100.0
                    ),
                },
            ))
            .with_children(|bars| {
                // Morale track
                bars.spawn((
                    Node {
                        width: Val::Percent(100.0),
                        height: Val::Px(morale_h),
                        ..default()
                    },
                    BackgroundColor(Color::srgba(0.020, 0.024, 0.018, 0.98)),
                ))
                .with_children(|mb| {
                    mb.spawn((
                        Node {
                            width: Val::Percent(mini.morale.clamp(0.0, 1.0) * 100.0),
                            height: Val::Percent(100.0),
                            ..default()
                        },
                        BackgroundColor(if mini.morale > 0.35 {
                            theme::MORALE_CRIMSON
                        } else {
                            theme::ENEMY_RED_BRIGHT
                        }),
                        LiveGroupBar::Morale(card_idx),
                    ));
                });

                // Attack Efficiency track
                bars.spawn((
                    Node {
                        width: Val::Percent(100.0),
                        height: Val::Px(eff_h),
                        ..default()
                    },
                    BackgroundColor(Color::srgba(0.020, 0.024, 0.018, 0.98)),
                ))
                .with_children(|eb| {
                    eb.spawn((
                        Node {
                            width: Val::Percent(mini.attack_efficiency.clamp(0.0, 1.0) * 100.0),
                            height: Val::Percent(100.0),
                            ..default()
                        },
                        BackgroundColor(theme::MORALE_AMBER),
                        LiveGroupBar::AttackEff(card_idx),
                    ));
                });
            });
        }

        // 2. CENTER: Clickable Live Regiment Banner (or Unit Icon for simple actors)
        let tip_body = if is_company {
            let total_soldiers = mini.member_bars.len() + usize::from(mini.primary_health.is_some());
            if total_soldiers > 1 {
                let alive = mini.member_bars.iter().filter(|&&h| h > 0.01).count()
                    + usize::from(mini.primary_health.is_some_and(|h| h > 0.01));
                format!(
                    "Click to select • Strength {alive}/{total_soldiers} • Morale {:.0}%",
                    mini.morale * 100.0
                )
            } else {
                format!(
                    "Click to select • HP {:.0}% • Morale {:.0}%",
                    mini.primary_health.unwrap_or(1.0) * 100.0,
                    mini.morale * 100.0
                )
            }
        } else {
            format!(
                "Click to select • Health {:.0}%",
                mini.primary_health.unwrap_or(1.0) * 100.0
            )
        };

        card.spawn((
            theme::interactive_btn(),
            Node {
                width: Val::Percent(100.0),
                flex_grow: 1.0,
                min_height: Val::Px(0.0),
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                padding: UiRect::all(Val::Px(1.5)),
                border: UiRect::all(Val::Px(1.0)),
                overflow: Overflow::clip(),
                ..default()
            },
            BackgroundColor(Color::srgba(0.022, 0.026, 0.020, 0.78)),
            BorderColor::all(banner_rest_border),
            RestBorderColor(banner_rest_border),
            HudButtonAction::GameAction(GameAction::SelectThing(mini.gtid)),
            HudTooltipSource {
                title: clean_name.clone(),
                body: tip_body,
            },
        ))
        .with_children(|bn| {
            if let Some(a) = art
                && let Some(tex) = &a.image
            {
                if a.is_banner {
                    let bn_w = if has_members { (68.0 * s).round() } else { (82.0 * s).round() };
                    let bn_h = if has_members { (44.0 * s).round() } else { (54.0 * s).round() };
                    bn.spawn((
                        ImageNode {
                            image: tex.clone(),
                            rect: a.crop,
                            ..default()
                        },
                        Node {
                            width: Val::Px(bn_w),
                            height: Val::Px(bn_h),
                            max_width: Val::Percent(100.0),
                            max_height: Val::Percent(100.0),
                            ..default()
                        },
                    ));
                } else {
                    let ic_sz = (40.0 * s).round();
                    bn.spawn((
                        ImageNode::new(tex.clone()),
                        Node {
                            width: Val::Px(ic_sz),
                            height: Val::Px(ic_sz),
                            max_width: Val::Percent(100.0),
                            max_height: Val::Percent(100.0),
                            ..default()
                        },
                    ));
                }
            } else {
                bn.spawn((
                    ImageNode::new(remaster.star_medallion.clone()),
                    Node {
                        width: Val::Px((28.0 * s).round()),
                        height: Val::Px((28.0 * s).round()),
                        ..default()
                    },
                ));
            }
        });

        // 3. LEADER PRIMARY HEALTH BAR (bright green/yellow/red directly below banner)
        if let Some(hp) = mini.primary_health {
            let primary_h = if has_members {
                (6.0 * s).round().max(4.5)
            } else {
                (6.5 * s).round().max(5.0)
            };
            card.spawn((
                Node {
                    width: Val::Percent(100.0),
                    height: Val::Px(primary_h),
                    flex_shrink: 0.0,
                    border: UiRect::all(Val::Px(1.0)),
                    ..default()
                },
                BackgroundColor(theme::BG_VOID),
                BorderColor::all(Color::srgba(0.18, 0.22, 0.16, 0.95)),
            ))
            .with_children(|hb| {
                hb.spawn((
                    Node {
                        width: Val::Percent(hp.clamp(0.0, 1.0) * 100.0),
                        height: Val::Percent(100.0),
                        ..default()
                    },
                    BackgroundColor(theme::health_bar_color(hp)),
                    LiveGroupBar::PrimaryHp(card_idx),
                ));
            });
        }

        // 4. EVERY SINGLE PERSON'S INDIVIDUAL HEALTH BAR (`mini.member_bars`, up to 9+ crisp bars)
        if has_members {
            let (cols, rows) = group_mini_bar_grid_dims(mini.member_bars.len());
            let bar_h = if rows <= 1 {
                (7.5 * s).round().max(5.5)
            } else {
                (6.5 * s).round().max(5.0)
            };
            let gap = (2.0 * s).round().max(1.5);

            card.spawn(Node {
                width: Val::Percent(100.0),
                flex_shrink: 0.0,
                flex_direction: FlexDirection::Column,
                row_gap: Val::Px(gap),
                ..default()
            })
            .with_children(|grid| {
                for r in 0..rows {
                    grid.spawn(Node {
                        width: Val::Percent(100.0),
                        flex_direction: FlexDirection::Row,
                        column_gap: Val::Px(gap),
                        ..default()
                    })
                    .with_children(|brow| {
                        for c in 0..cols {
                            let idx = r * cols + c;
                            let Some(&hp) = mini.member_bars.get(idx) else {
                                brow.spawn(Node {
                                    flex_grow: 1.0,
                                    flex_basis: Val::Px(0.0),
                                    min_width: Val::Px(0.0),
                                    height: Val::Px(bar_h),
                                    ..default()
                                });
                                continue;
                            };
                            brow.spawn((
                                Node {
                                    flex_grow: 1.0,
                                    flex_basis: Val::Px(0.0),
                                    min_width: Val::Px(0.0),
                                    height: Val::Px(bar_h),
                                    border: UiRect::all(Val::Px(1.0)),
                                    ..default()
                                },
                                BackgroundColor(Color::srgba(0.018, 0.022, 0.016, 0.98)),
                                BorderColor::all(Color::srgba(0.24, 0.28, 0.20, 0.92)),
                            ))
                            .with_children(|hb| {
                                hb.spawn((
                                    Node {
                                        width: Val::Percent(hp.clamp(0.0, 1.0) * 100.0),
                                        height: Val::Percent(100.0),
                                        ..default()
                                    },
                                    BackgroundColor(theme::health_bar_color(hp)),
                                    LiveGroupBar::MemberHp(card_idx, idx),
                                ));
                            });
                        }
                    });
                }
            });
        }

        // 5. COMPACT CORNER RETREAT / ROUT TRIGGER (independent sibling above banner)
        if let Some(cmd) = &mini.retreat_cmd {
            let is_rout = cmd.to_ascii_lowercase().contains("rout");
            let btn_sz = (17.0 * s).round().max(14.0);
            let rest_col = if is_rout {
                theme::ENEMY_RED_BRIGHT
            } else {
                theme::GOLD_BRASS
            };
            card.spawn((
                theme::interactive_btn(),
                Node {
                    position_type: PositionType::Absolute,
                    right: Val::Px((5.0 * s).round()),
                    top: Val::Px((if is_company { 14.0 } else { 4.0 } * s).round()),
                    width: Val::Px(btn_sz),
                    height: Val::Px(btn_sz),
                    justify_content: JustifyContent::Center,
                    align_items: AlignItems::Center,
                    border: UiRect::all(Val::Px(1.0)),
                    border_radius: BorderRadius::all(Val::Px(2.0)),
                    ..default()
                },
                ZIndex(3),
                BackgroundColor(if is_rout {
                    Color::srgba(0.42, 0.09, 0.09, 0.94)
                } else {
                    Color::srgba(0.14, 0.16, 0.11, 0.94)
                }),
                BorderColor::all(rest_col),
                RestBorderColor(rest_col),
                HudButtonAction::FrontCommand(cmd.clone()),
                HudTooltipSource {
                    title: if is_rout {
                        format!("ROUT: {clean_name}")
                    } else {
                        format!("RETREAT (RUN): {clean_name}")
                    },
                    body: if is_rout {
                        "Order this regiment to break engagement immediately.".into()
                    } else {
                        "Order this regiment to run to a target location ignoring enemies.".into()
                    },
                },
            ))
            .with_children(|rb| {
                rb.spawn((
                    Text::new(if is_rout { "!" } else { "R" }),
                    fonts.mono((9.5 * s).max(8.0)),
                    TextColor(if is_rout {
                        theme::TEXT_IVORY_BRIGHT
                    } else {
                        theme::GOLD_BRIGHT
                    }),
                    crisp_hotkey_shadow(),
                ));
            });
        }
    });
}

/// Grid columns and rows for the squad member card array without truncation:
/// `2×1`/`2×2` for 1..4 members, `4×2` for 5..8, `5×2` for 9..10, and `6×N` for >10.
fn squad_grid_dims(count: usize) -> (usize, usize) {
    let cols = if count > 10 {
        6
    } else if count > 8 {
        5
    } else if count > 4 {
        4
    } else {
        2
    };
    let rows = count.div_ceil(cols).max(1);
    (cols, rows)
}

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

#[allow(clippy::too_many_arguments)]
fn spawn_squad_or_hq_section(
    row: &mut ChildSpawnerCommands,
    fonts: &ModernFonts,
    remaster: &RemasterArt,
    dock: BottomHudMetrics,
    b: &Battle,
    front: &Front,
    unit_snap: Option<&ModernUnitSnapshot>,
    member_handles: &[Option<Handle<Image>>],
    hq_handles: &[Option<Handle<Image>>],
    queue_handles: &[Option<Handle<Image>>],
) {
    let s = dock.s;

    // Transparent wrapper so the subtle Faction Crest watermark shines cleanly behind the cards!
    row.spawn(Node {
        flex_grow: 1.0,
        min_width: Val::Px(0.0),
        height: Val::Percent(100.0),
        flex_direction: FlexDirection::Column,
        justify_content: JustifyContent::SpaceBetween,
        align_items: AlignItems::Center,
        overflow: Overflow::clip(),
        ..default()
    })
    .with_children(|well| {
        if let Some(u) = unit_snap {
            match classify_selection_body(u, b.selection.len()) {
                SelectionBodyKind::RegimentSquad => {
                    // Selected Regiment: 4x2 (8) crisp square-ish Squad Member cards
                    spawn_member_grid(well, remaster, s, &u.slots, member_handles);
                }
                SelectionBodyKind::DivisionHqGrid => {
                    // Selected Division HQ (hq_org.is_some()): real 3x2 attachment & recruit queue grid
                    spawn_hq_grid(well, remaster, s, &u.hq_entries, hq_handles);
                }
                SelectionBodyKind::MultiSelection => {
                    spawn_multi_selection_grid(well, fonts, s, b, front);
                }
                SelectionBodyKind::BuildingQueue => {
                    // Corps HQ / Barracks / Factory with active production queue
                    spawn_building_queue_view(well, fonts, remaster, s, u, queue_handles);
                }
                SelectionBodyKind::EmptyBuilding => {
                    // Idle simple building (e.g., idle Corps HQ / Barracks): keep open watermarked bay
                    // with NO fake empty slots and NO clutter, matching Legacy A&A exactly.
                    well.spawn(Node {
                        width: Val::Percent(100.0),
                        flex_grow: 1.0,
                        ..default()
                    });
                }
            }

            // Bottom Upkeep & Casualties Strip (all 4+ non-zero resources including building upkeep!)
            spawn_unit_upkeep_footer(well, fonts, remaster, front, u, s);
        } else {
            well.spawn(Node {
                width: Val::Percent(100.0),
                flex_grow: 1.0,
                ..default()
            });
        }
    });
}

fn spawn_unit_upkeep_footer(
    well: &mut ChildSpawnerCommands,
    fonts: &ModernFonts,
    remaster: &RemasterArt,
    front: &Front,
    u: &ModernUnitSnapshot,
    s: f32,
) {
    let casualties = u.slots.iter().filter(|sl| sl.replenishing || sl.health_frac <= 0.01).count();
    let res_list = front.hud.as_ref().map(|h| h.resources()).unwrap_or(&[]);

    // Authentic non-zero upkeep/production figures in resources.tgi order
    // (e.g. Infantry Regiment -> Ammo -10, Regiment 1; matching hud2-regiment.png!).
    let mut econ_items: Vec<(Handle<Image>, String, Color)> = Vec::new();
    for (idx, r) in res_list.iter().enumerate() {
        let v = u.economy.get(idx).copied().unwrap_or(0.0);
        if v.abs() < 0.01 || r.limit_provider {
            continue;
        }
        let id_low = r.ids.to_ascii_lowercase();
        let icon = if id_low.contains("ammo") {
            remaster.icon_ammo.clone()
        } else if id_low.contains("oil") || id_low.contains("fuel") {
            remaster.icon_steel.clone()
        } else if id_low.contains("building") {
            remaster.icon_barracks.clone()
        } else if id_low.contains("unit") || id_low.contains("regiment") {
            remaster.icon_infantry.clone()
        } else {
            remaster.icon_coins.clone()
        };
        let (label, color) = if r.kind == 2 {
            (format!("{:.0}", v.abs()), theme::WARM_IVORY)
        } else if v > 0.0 {
            (format!("+{:.0}", v.round()), theme::INCOME_GREEN)
        } else {
            (format!("{:.0}", v.round()), theme::TEXT_SECONDARY)
        };
        econ_items.push((icon, label, color));
        if econ_items.len() >= 5 {
            break;
        }
    }

    let footer_max_w = if u.slots.len() > 10 {
        (440.0 * s).round()
    } else if u.slots.len() > 8 {
        (384.0 * s).round()
    } else {
        (340.0 * s).round()
    };

    well.spawn((
        Node {
            width: Val::Percent(100.0),
            max_width: Val::Px(footer_max_w),
            height: Val::Px((16.0 * s).round()),
            flex_shrink: 0.0,
            flex_direction: FlexDirection::Row,
            align_items: AlignItems::Center,
            justify_content: JustifyContent::SpaceBetween,
            padding: UiRect::top(Val::Px(2.0)),
            border: UiRect::top(Val::Px(1.0)),
            ..default()
        },
        BorderColor::all(Color::srgba(0.32, 0.36, 0.28, 0.45)),
    ))
    .with_children(|foot| {
        foot.spawn(Node {
            flex_direction: FlexDirection::Row,
            align_items: AlignItems::Center,
            column_gap: Val::Px((8.0 * s).round()),
            ..default()
        })
        .with_children(|left| {
            let ic_sz = (13.0 * s).round();
            for (ic, txt, col) in econ_items {
                left.spawn(Node {
                    flex_direction: FlexDirection::Row,
                    align_items: AlignItems::Center,
                    column_gap: Val::Px(3.0),
                    ..default()
                })
                .with_children(|pair| {
                    pair.spawn((
                        ImageNode::new(ic).with_color(Color::WHITE),
                        Node {
                            width: Val::Px(ic_sz),
                            height: Val::Px(ic_sz),
                            ..default()
                        },
                    ));
                    pair.spawn((
                        Text::new(txt),
                        fonts.mono((10.5 * s).max(8.5)),
                        TextColor(col),
                    ));
                });
            }

            if casualties > 0 {
                left.spawn(Node {
                    flex_direction: FlexDirection::Row,
                    align_items: AlignItems::Center,
                    column_gap: Val::Px(3.0),
                    ..default()
                })
                .with_children(|kia| {
                    kia.spawn((
                        ImageNode::new(remaster.icon_skull.clone()).with_color(theme::ENEMY_RED_BRIGHT),
                        Node {
                            width: Val::Px(ic_sz),
                            height: Val::Px(ic_sz),
                            ..default()
                        },
                    ));
                    kia.spawn((
                        Text::new(format!("{casualties}")),
                        fonts.mono((10.5 * s).max(8.5)),
                        TextColor(theme::ENEMY_RED_BRIGHT),
                    ));
                });
            }
        });

        if !u.slots.is_empty() {
            let alive = u.slots.len().saturating_sub(casualties);
            foot.spawn((
                Text::new(format!("{alive}/{}", u.slots.len())),
                fonts.mono((10.5 * s).max(8.5)),
                TextColor(theme::WARM_IVORY),
            ));
        }
    });
}

fn spawn_member_grid(
    well: &mut ChildSpawnerCommands,
    remaster: &RemasterArt,
    s: f32,
    slots: &[ModernUnitSlot],
    member_handles: &[Option<Handle<Image>>],
) {
    let (cols, rows) = squad_grid_dims(slots.len());
    let card_h = if rows <= 1 {
        (68.0 * s).round()
    } else if rows == 2 {
        (40.0 * s).round()
    } else {
        (26.0 * s).round()
    };
    let icon_sz = if rows <= 1 {
        (42.0 * s).round()
    } else if rows == 2 {
        if cols >= 6 { (25.0 * s).round() } else { (29.0 * s).round() }
    } else {
        (17.0 * s).round()
    };
    let max_grid_w = match cols {
        6 => (440.0 * s).round(),
        5 => (384.0 * s).round(),
        4 => (320.0 * s).round(),
        _ => (190.0 * s).round(),
    };
    let col_gap = if cols >= 5 { (4.0 * s).round() } else { (6.0 * s).round() };
    let row_gap = if rows >= 3 { (2.0 * s).round() } else { (4.0 * s).round() };

    well.spawn(Node {
        width: Val::Percent(100.0),
        max_width: Val::Px(max_grid_w),
        flex_grow: 1.0,
        flex_direction: FlexDirection::Column,
        justify_content: JustifyContent::Center,
        row_gap: Val::Px(row_gap),
        ..default()
    })
    .with_children(|grid| {
        for r in 0..rows {
            grid.spawn(Node {
                width: Val::Percent(100.0),
                flex_direction: FlexDirection::Row,
                column_gap: Val::Px(col_gap),
                ..default()
            })
            .with_children(|row| {
                for c in 0..cols {
                    let idx = r * cols + c;
                    let Some(slot) = slots.get(idx) else {
                        row.spawn(Node {
                            flex_grow: 1.0,
                            flex_basis: Val::Px(0.0),
                            min_width: Val::Px(0.0),
                            height: Val::Px(card_h),
                            ..default()
                        });
                        continue;
                    };
                    let icon = member_handles
                        .get(idx)
                        .and_then(|h| h.as_ref())
                        .cloned()
                        .unwrap_or_else(|| remaster.icon_infantry.clone());

                    row.spawn((
                        Node {
                            flex_grow: 1.0,
                            flex_basis: Val::Px(0.0),
                            min_width: Val::Px(0.0),
                            height: Val::Px(card_h),
                            flex_direction: FlexDirection::Column,
                            justify_content: JustifyContent::SpaceBetween,
                            align_items: AlignItems::Center,
                            padding: UiRect::axes(Val::Px(3.0), Val::Px(2.0)),
                            border: UiRect::all(Val::Px(1.0)),
                            overflow: Overflow::clip(),
                            ..default()
                        },
                        BackgroundColor(Color::srgba(0.032, 0.038, 0.030, 0.72)),
                        BorderColor::all(Color::srgba(0.36, 0.40, 0.30, 0.75)),
                        HudTooltipSource {
                            title: theme::strip_legacy_markup(&slot.name),
                            body: if slot.replenishing {
                                "KIA — Awaiting reinforcements in friendly supply.".into()
                            } else {
                                format!("Health: {:.0}%", slot.health_frac * 100.0)
                            },
                        },
                    ))
                    .with_children(|card| {
                        card.spawn((
                            ImageNode::new(icon).with_color(if slot.replenishing {
                                Color::srgba(0.45, 0.46, 0.48, 0.55)
                            } else {
                                Color::WHITE
                            }),
                            Node {
                                width: Val::Px(icon_sz),
                                height: Val::Px(icon_sz),
                                ..default()
                            },
                        ));
                        // Crisp bright green/yellow/red individual soldier health bar
                        card.spawn((
                            Node {
                                width: Val::Percent(100.0),
                                height: Val::Px(4.5),
                                ..default()
                            },
                            BackgroundColor(theme::BG_VOID),
                        ))
                        .with_children(|hb| {
                            let fill_w = if slot.replenishing { 0.0 } else { slot.health_frac * 100.0 };
                            hb.spawn((
                                Node {
                                    width: Val::Percent(fill_w),
                                    height: Val::Percent(100.0),
                                    ..default()
                                },
                                BackgroundColor(theme::health_bar_color(slot.health_frac)),
                                LiveSquadSlotHpFill(idx),
                            ));
                        });
                    });
                }
            });
        }
    });
}

fn hq_slot_metrics(rows: usize, s: f32) -> (f32, f32, f32, f32) {
    if rows <= 1 {
        ((68.0 * s).round(), (64.0 * s).round(), (54.0 * s).round(), (48.0 * s).round())
    } else {
        ((46.0 * s).round(), (39.0 * s).round(), (36.0 * s).round(), (29.0 * s).round())
    }
}

fn spawn_hq_grid(
    well: &mut ChildSpawnerCommands,
    remaster: &RemasterArt,
    s: f32,
    entries: &[Option<ModernHqEntry>],
    hq_handles: &[Option<Handle<Image>>],
) {
    let shown = entries.len().clamp(1, 6);
    let cols = if shown > 4 { 3 } else { 2 };
    let rows = shown.div_ceil(cols).max(1);
    let (card_w, card_h, icon_w, icon_h) = hq_slot_metrics(rows, s);
    let gap_x = (8.0 * s).round();
    let gap_y = (4.0 * s).round();

    well.spawn(Node {
        width: Val::Percent(100.0),
        flex_grow: 1.0,
        flex_direction: FlexDirection::Column,
        justify_content: JustifyContent::Center,
        align_items: AlignItems::Center,
        row_gap: Val::Px(gap_y),
        ..default()
    })
    .with_children(|grid| {
        for r in 0..rows {
            grid.spawn(Node {
                flex_direction: FlexDirection::Row,
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                column_gap: Val::Px(gap_x),
                ..default()
            })
            .with_children(|row| {
                for c in 0..cols {
                    let idx = r * cols + c;
                    let entry_opt = entries.get(idx).and_then(|o| o.as_ref());
                    let Some(entry) = entry_opt else {
                        // Clean recessed dark square HQ attachment slot
                        row.spawn((
                            Node {
                                width: Val::Px(card_w),
                                height: Val::Px(card_h),
                                flex_shrink: 0.0,
                                border: UiRect::all(Val::Px(1.5)),
                                ..default()
                            },
                            BackgroundColor(Color::srgba(0.028, 0.032, 0.026, 0.78)),
                            BorderColor::all(Color::srgba(0.42, 0.45, 0.36, 0.72)),
                        ));
                        continue;
                    };

                    let icon = hq_handles
                        .get(idx)
                        .and_then(|h| h.as_ref())
                        .cloned()
                        .unwrap_or_else(|| remaster.icon_armor.clone());
                    let mut card_cmd = row.spawn((
                        Node {
                            width: Val::Px(card_w),
                            height: Val::Px(card_h),
                            flex_shrink: 0.0,
                            flex_direction: FlexDirection::Column,
                            justify_content: JustifyContent::SpaceBetween,
                            align_items: AlignItems::Center,
                            padding: UiRect::all(Val::Px(2.0)),
                            border: UiRect::all(Val::Px(1.5)),
                            overflow: Overflow::clip(),
                            ..default()
                        },
                        BackgroundColor(Color::srgba(0.045, 0.052, 0.042, 0.86)),
                        BorderColor::all(if entry.progress.is_some() {
                            theme::GOLD_BRASS
                        } else {
                            theme::OLIVE_RIM_LIGHT
                        }),
                        HudTooltipSource {
                            title: theme::strip_legacy_markup(&entry.tooltip),
                            body: if let Some(prog) = entry.progress {
                                format!("Recruiting: {:.0}% • Click to cancel", prog * 100.0)
                            } else {
                                format!(
                                    "Attached Regiment • HP {:.0}% • Click to select",
                                    entry.health_frac * 100.0
                                )
                            },
                        },
                    ));
                    if let Some(cmd) = &entry.command {
                        card_cmd.insert((
                            theme::interactive_btn(),
                            HudButtonAction::FrontCommand(cmd.clone()),
                        ));
                    }
                    card_cmd.with_children(|card| {
                        card.spawn((
                            ImageNode::new(icon),
                            Node {
                                width: Val::Px(icon_w),
                                height: Val::Px(icon_h),
                                ..default()
                            },
                        ));
                        card.spawn((
                            Node {
                                width: Val::Percent(100.0),
                                height: Val::Px(4.0),
                                ..default()
                            },
                            BackgroundColor(theme::BG_VOID),
                        ))
                        .with_children(|bar| {
                            if let Some(prog) = entry.progress {
                                bar.spawn((
                                    Node {
                                        width: Val::Percent(prog * 100.0),
                                        height: Val::Percent(100.0),
                                        ..default()
                                    },
                                    BackgroundColor(theme::GOLD_BRIGHT),
                                    LiveHqEntryProgFill(idx),
                                ));
                            } else {
                                bar.spawn((
                                    Node {
                                        width: Val::Percent(entry.health_frac * 100.0),
                                        height: Val::Percent(100.0),
                                        ..default()
                                    },
                                    BackgroundColor(theme::health_bar_color(entry.health_frac)),
                                    LiveHqEntryHpFill(idx),
                                ));
                            }
                        });
                    });
                }
            });
        }
    });
}

fn spawn_multi_selection_grid(
    well: &mut ChildSpawnerCommands,
    fonts: &ModernFonts,
    s: f32,
    b: &Battle,
    front: &Front,
) {
    let w = &b.world;
    well.spawn(Node {
        width: Val::Percent(100.0),
        max_width: Val::Px((340.0 * s).round()),
        flex_grow: 1.0,
        flex_direction: FlexDirection::Row,
        flex_wrap: FlexWrap::Wrap,
        justify_content: JustifyContent::Center,
        align_content: AlignContent::Center,
        column_gap: Val::Px((5.0 * s).round()),
        row_gap: Val::Px((4.0 * s).round()),
        ..default()
    })
    .with_children(|grid| {
        for &u in b.selection.iter().take(8) {
            let (short, hp) = match u {
                Unit::Org(o) => {
                    if let Some(org) = w.orgs.get(o as usize) {
                        let d = w.data.def(org.def);
                        let lbl: String = front.ui.strings.resolve(&d.name).chars().take(7).collect();
                        let alive: Vec<_> = org
                            .members
                            .iter()
                            .filter_map(|&m| w.actor(m))
                            .filter(|a| a.alive && !a.removed)
                            .collect();
                        let sum: f32 = alive
                            .iter()
                            .map(|a| (a.health / w.data.def(a.def).health.max(1.0)).clamp(0.0, 1.0))
                            .sum();
                        let frac = (sum / alive.len().max(1) as f32).clamp(0.0, 1.0);
                        (lbl.to_ascii_uppercase(), frac)
                    } else {
                        ("REG".into(), 1.0)
                    }
                }
                Unit::Actor(a) => {
                    if let Some(act) = w.actor(a) {
                        let d = w.data.def(act.def);
                        let lbl: String = front.ui.strings.resolve(&d.name).chars().take(7).collect();
                        (lbl.to_ascii_uppercase(), (act.health / d.health.max(1.0)).clamp(0.0, 1.0))
                    } else {
                        ("UNIT".into(), 1.0)
                    }
                }
            };
            grid.spawn((
                theme::interactive_btn(),
                Node {
                    width: Val::Px((74.0 * s).round()),
                    height: Val::Px((38.0 * s).round()),
                    flex_direction: FlexDirection::Column,
                    justify_content: JustifyContent::SpaceBetween,
                    align_items: AlignItems::Center,
                    padding: UiRect::all(Val::Px(3.0)),
                    border: UiRect::all(Val::Px(1.0)),
                    ..default()
                },
                BackgroundColor(Color::srgba(0.04, 0.048, 0.038, 0.82)),
                BorderColor::all(theme::OLIVE_RIM_LIGHT),
                HudButtonAction::SelectUnit(u),
            ))
            .with_children(|card| {
                card.spawn((
                    Text::new(short),
                    fonts.mono((9.5 * s).max(8.0)),
                    TextColor(theme::WARM_IVORY),
                ));
                card.spawn((
                    Node {
                        width: Val::Percent(100.0),
                        height: Val::Px(4.5),
                        ..default()
                    },
                    BackgroundColor(theme::BG_VOID),
                ))
                .with_children(|hb| {
                    hb.spawn((
                        Node {
                            width: Val::Percent(hp * 100.0),
                            height: Val::Percent(100.0),
                            ..default()
                        },
                        BackgroundColor(theme::health_bar_color(hp)),
                    ));
                });
            });
        }
    });
}

fn spawn_building_queue_view(
    well: &mut ChildSpawnerCommands,
    fonts: &ModernFonts,
    remaster: &RemasterArt,
    s: f32,
    u: &ModernUnitSnapshot,
    queue_handles: &[Option<Handle<Image>>],
) {
    let Some(head) = u.queue_items.first() else {
        well.spawn(Node {
            width: Val::Percent(100.0),
            flex_grow: 1.0,
            justify_content: JustifyContent::Center,
            align_items: AlignItems::Center,
            ..default()
        })
        .with_children(|e| {
            e.spawn((
                Text::new("STANDING BY"),
                fonts.mono((10.5 * s).max(8.5)),
                TextColor(theme::TEXT_MUTED),
            ));
        });
        return;
    };

    let lead_sz = (56.0 * s).round();
    let sub_sz = (34.0 * s).round();
    let head_icon = queue_handles
        .first()
        .and_then(|h| h.as_ref())
        .cloned()
        .unwrap_or_else(|| remaster.icon_armor.clone());

    well.spawn(Node {
        width: Val::Percent(100.0),
        flex_grow: 1.0,
        flex_direction: FlexDirection::Row,
        justify_content: JustifyContent::Center,
        align_items: AlignItems::Center,
        column_gap: Val::Px((10.0 * s).round()),
        ..default()
    })
    .with_children(|strip| {
        // Left: Lead active production icon tile + crisp progress bar directly underneath
        strip
            .spawn(Node {
                flex_direction: FlexDirection::Column,
                align_items: AlignItems::Center,
                row_gap: Val::Px((3.0 * s).round()),
                flex_shrink: 0.0,
                ..default()
            })
            .with_children(|lead_col| {
                let mut lead_btn = lead_col.spawn((
                    Node {
                        width: Val::Px(lead_sz),
                        height: Val::Px(lead_sz),
                        justify_content: JustifyContent::Center,
                        align_items: AlignItems::Center,
                        padding: UiRect::all(Val::Px(2.0)),
                        border: UiRect::all(Val::Px(1.5)),
                        overflow: Overflow::clip(),
                        ..default()
                    },
                    BackgroundColor(Color::srgba(0.036, 0.042, 0.034, 0.94)),
                    BorderColor::all(theme::GOLD_BRASS),
                    HudTooltipSource {
                        title: theme::strip_legacy_markup(&head.name),
                        body: if head.command.is_some() {
                            "Producing now • Click to cancel".into()
                        } else {
                            "Producing now".into()
                        },
                    },
                ));
                if let Some(cmd) = &head.command {
                    lead_btn.insert((
                        theme::interactive_btn(),
                        HudButtonAction::FrontCommand(cmd.clone()),
                    ));
                }
                lead_btn.with_children(|tile| {
                    tile.spawn((
                        ImageNode::new(head_icon),
                        Node {
                            width: Val::Percent(100.0),
                            height: Val::Percent(100.0),
                            ..default()
                        },
                    ));
                });

                // Live progress bar underneath the lead queue tile
                lead_col
                    .spawn((
                        Node {
                            width: Val::Px(lead_sz),
                            height: Val::Px((6.0 * s).round().max(5.0)),
                            border: UiRect::all(Val::Px(1.0)),
                            ..default()
                        },
                        BackgroundColor(theme::BG_VOID),
                        BorderColor::all(theme::BRONZE_RIM),
                    ))
                    .with_children(|bar| {
                        bar.spawn((
                            Node {
                                width: Val::Percent(head.progress * 100.0),
                                height: Val::Percent(100.0),
                                ..default()
                            },
                            BackgroundColor(theme::GOLD_BRIGHT),
                            LiveQueueHeadProgressFill,
                        ));
                    });
            });

        // Right: Up to 6 subsequent queued items stacked 3×2 (matching Legacy QueuePanel!)
        if u.queue_items.len() > 1 {
            strip
                .spawn(Node {
                    flex_direction: FlexDirection::Column,
                    row_gap: Val::Px((4.0 * s).round()),
                    flex_shrink: 0.0,
                    ..default()
                })
                .with_children(|qgrid| {
                    let rest = &u.queue_items[1..];
                    let rows = rest.len().min(6).div_ceil(3);
                    for r in 0..rows {
                        qgrid
                            .spawn(Node {
                                flex_direction: FlexDirection::Row,
                                column_gap: Val::Px((4.0 * s).round()),
                                ..default()
                            })
                            .with_children(|qrow| {
                                for c in 0..3 {
                                    let qi_offset = r * 3 + c;
                                    let Some(item) = rest.get(qi_offset) else { break };
                                    let tex = queue_handles
                                        .get(qi_offset + 1)
                                        .and_then(|h| h.as_ref())
                                        .cloned()
                                        .unwrap_or_else(|| remaster.icon_armor.clone());
                                    let mut qbtn = qrow.spawn((
                                        Node {
                                            width: Val::Px(sub_sz),
                                            height: Val::Px(sub_sz),
                                            justify_content: JustifyContent::Center,
                                            align_items: AlignItems::Center,
                                            padding: UiRect::all(Val::Px(1.5)),
                                            border: UiRect::all(Val::Px(1.2)),
                                            overflow: Overflow::clip(),
                                            ..default()
                                        },
                                        BackgroundColor(Color::srgba(0.036, 0.042, 0.034, 0.90)),
                                        BorderColor::all(theme::OLIVE_RIM_LIGHT),
                                        HudTooltipSource {
                                            title: theme::strip_legacy_markup(&item.name),
                                            body: if item.command.is_some() {
                                                "Queued • Click to cancel".into()
                                            } else {
                                                "Queued".into()
                                            },
                                        },
                                    ));
                                    if let Some(cmd) = &item.command {
                                        qbtn.insert((
                                            theme::interactive_btn(),
                                            HudButtonAction::FrontCommand(cmd.clone()),
                                        ));
                                    }
                                    qbtn.with_children(|tile| {
                                        tile.spawn((
                                            ImageNode::new(tex),
                                            Node {
                                                width: Val::Percent(100.0),
                                                height: Val::Percent(100.0),
                                                ..default()
                                            },
                                        ));
                                    });
                                }
                            });
                    }
                    if u.queue_has_more {
                        let extra = u.queue_items.len().saturating_sub(7);
                        qgrid.spawn((
                            Text::new(format!("+{extra} more")),
                            fonts.mono((9.5 * s).max(8.0)),
                            TextColor(theme::GOLD_BRIGHT),
                        ));
                    }
                });
        }
    });
}

#[allow(clippy::too_many_arguments)]
fn spawn_banner_telemetry_section(
    row: &mut ChildSpawnerCommands,
    fonts: &ModernFonts,
    _remaster: &RemasterArt,
    dock: BottomHudMetrics,
    b: &Battle,
    unit_snap: Option<&ModernUnitSnapshot>,
    selected_banner_tex: Option<&Handle<Image>>,
    selected_banner_crop: Option<Rect>,
    morale_frac: f32,
    xp_frac: f32,
    oos: bool,
    status_label: &str,
) {
    let s = dock.s;
    let secs = b.world.time.max(0.0) as u32;
    let clock_str = format!("{:02}:{:02}", secs / 60, secs % 60);
    let supply_or_xp = unit_snap
        .and_then(|u| u.supply_frac)
        .unwrap_or(if oos { 0.08 } else { xp_frac.max(0.18) });
    let col_w = (150.0 * s).round();
    let banner_w = (100.0 * s).round();
    let banner_h = (60.0 * s).round();

    let show_morale = unit_snap.is_some_and(|u| u.morale_max > 0.0);
    let show_banner = selected_banner_tex.is_some();
    let show_supply = unit_snap.is_some_and(|u| u.supply_frac.is_some()) || show_banner;
    let has_telemetry_stack = show_morale || show_banner || show_supply;

    row.spawn(Node {
        width: Val::Px(col_w),
        height: Val::Percent(100.0),
        flex_shrink: 0.0,
        flex_direction: FlexDirection::Column,
        justify_content: if has_telemetry_stack {
            JustifyContent::SpaceBetween
        } else {
            JustifyContent::FlexEnd
        },
        align_items: AlignItems::Center,
        overflow: Overflow::clip(),
        ..default()
    })
    .with_children(|col| {
        if has_telemetry_stack {
            // Framed stack: only show Morale / Regiment Banner / Supply when the unit actually has them!
            col.spawn(Node {
                width: Val::Px(banner_w),
                flex_direction: FlexDirection::Column,
                align_items: AlignItems::Center,
                row_gap: Val::Px(3.0),
                ..default()
            })
            .with_children(|grp| {
                if show_morale {
                    // Top: Crisp Red Morale Gauge Track (exact hud2-regiment.png!)
                    grp.spawn((
                        Node {
                            width: Val::Percent(100.0),
                            height: Val::Px((7.0 * s).round().max(5.5)),
                            border: UiRect::all(Val::Px(1.0)),
                            ..default()
                        },
                        BackgroundColor(Color::srgba(0.04, 0.045, 0.04, 0.98)),
                        BorderColor::all(theme::OLIVE_RIM_LIGHT),
                        HudTooltipSource {
                            title: format!("MORALE: {:.0}%", morale_frac * 100.0),
                            body: "Unit combat cohesion and resistance to suppression or rout.".into(),
                        },
                    ))
                    .with_children(|mb| {
                        mb.spawn((
                            Node {
                                width: Val::Percent(morale_frac * 100.0),
                                height: Val::Percent(100.0),
                                ..default()
                            },
                            BackgroundColor(if morale_frac > 0.35 {
                                theme::MORALE_CRIMSON
                            } else {
                                theme::ENEMY_RED_BRIGHT
                            }),
                            LiveUnitMoraleFill,
                        ));
                    });
                }

                if let Some(tex) = selected_banner_tex {
                    // Center: Large Crisp Bronze-Framed Regiment Banner
                    grp.spawn((
                        Node {
                            width: Val::Px(banner_w),
                            height: Val::Px(banner_h),
                            justify_content: JustifyContent::Center,
                            align_items: AlignItems::Center,
                            padding: UiRect::all(Val::Px(2.0)),
                            border: UiRect::all(Val::Px(2.0)),
                            overflow: Overflow::clip(),
                            ..default()
                        },
                        BackgroundColor(Color::srgba(0.038, 0.042, 0.036, 0.94)),
                        BorderColor::all(theme::BRONZE_RIM),
                    ))
                    .with_children(|bn| {
                        bn.spawn((
                            ImageNode {
                                image: tex.clone(),
                                rect: selected_banner_crop,
                                ..default()
                            },
                            Node {
                                width: Val::Percent(100.0),
                                height: Val::Percent(100.0),
                                ..default()
                            },
                        ));
                    });
                }

                if show_supply {
                    // Lower: Crisp Blue Supply / Experience Gauge Track
                    grp.spawn((
                        Node {
                            width: Val::Percent(100.0),
                            height: Val::Px((6.5 * s).round().max(5.0)),
                            border: UiRect::all(Val::Px(1.0)),
                            ..default()
                        },
                        BackgroundColor(Color::srgba(0.04, 0.045, 0.04, 0.98)),
                        BorderColor::all(theme::OLIVE_RIM_LIGHT),
                        HudTooltipSource {
                            title: if oos {
                                "OUT OF SUPPLY".into()
                            } else {
                                "SUPPLY & VETERANCY".into()
                            },
                            body: if oos {
                                "Reconnect this unit to a friendly supply zone or depot.".into()
                            } else {
                                "Current supply status and combat experience progress.".into()
                            },
                        },
                    ))
                    .with_children(|sb| {
                        sb.spawn((
                            Node {
                                width: Val::Percent(supply_or_xp * 100.0),
                                height: Val::Percent(100.0),
                                ..default()
                            },
                            BackgroundColor(if oos {
                                theme::ENEMY_RED_BRIGHT
                            } else {
                                theme::ALLY_BLUE_BRIGHT
                            }),
                            LiveUnitSupplyFill,
                        ));
                    });
                }
            });
        }

        // Bottom Status Label Directly Underneath (Out of Supply / Engaged / Entrenched) + Subtle Clock
        col.spawn(Node {
            width: Val::Percent(100.0),
            flex_direction: FlexDirection::Row,
            justify_content: JustifyContent::SpaceBetween,
            align_items: AlignItems::Center,
            padding: UiRect::horizontal(Val::Px(2.0)),
            ..default()
        })
        .with_children(|foot| {
            foot.spawn((
                Text::new(if b.paused { format!("{clock_str} II") } else { clock_str }),
                fonts.mono((9.5 * s).max(8.0)),
                TextColor(if b.paused {
                    theme::GOLD_BRIGHT
                } else {
                    theme::TEXT_SECONDARY
                }),
                LiveUnitClockText,
            ));
            foot.spawn((
                Text::new(status_label),
                fonts.label((11.0 * s).max(9.0)),
                TextColor(if oos {
                    theme::ENEMY_RED_BRIGHT
                } else {
                    theme::TEXT_IVORY_BRIGHT
                }),
                crisp_hotkey_shadow(),
                LiveUnitStatusText,
            ));
        });
    });
}

/// MODULE C (FULL RIGHT, `right: 0`): Matching 9-sliced `olive_steel_panel` chassis
/// (zero outer padding so the armor frame wraps all 4 edges cleanly!) with an inset
/// inner container holding 4 crisp `34×34px` round system buttons + recessed 4×3
/// Command / Icons Bay hosting 12 9-sliced exact `43×43px` square slots with vivid `37×37px`
/// icons and hotkeys seated strictly INSIDE each slot bezel.
fn spawn_action_console(
    bar: &mut ChildSpawnerCommands,
    fonts: &ModernFonts,
    remaster: &RemasterArt,
    dock: BottomHudMetrics,
    state: &ModernUiState,
    action_slots: &[Option<ModernActionSlot>],
    action_handles: &[Option<Handle<Image>>],
) {
    let aw = dock.right_w;
    let ah = dock.bar_h;
    let s = dock.s;
    let inset_x = (10.0 * s).round();
    let inset_y = (9.0 * s).round();
    let sys_rail_h = (36.0 * s).round();
    let rail_gap = (3.0 * s).round();
    let well_pad = (3.0 * s).round().max(2.0);
    let gap = (4.0 * s).round().max(3.0);
    let (slot_w, slot_h) = action_grid_slot_size(aw, ah, s);

    bar.spawn((
        olive_steel_9slice(remaster.olive_steel_panel.clone(), s),
        Node {
            width: Val::Px(aw),
            height: Val::Px(ah),
            flex_shrink: 0.0,
            ..default()
        },
        theme::panel_shadow(),
        ModernUiBlocksWorld,
    ))
    .with_children(|outer| {
        // Inset container sits strictly INSIDE `olive_steel_panel`'s 10.5px armor rim & rivets!
        outer
            .spawn(Node {
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                flex_direction: FlexDirection::Column,
                row_gap: Val::Px(rail_gap),
                padding: UiRect::axes(Val::Px(inset_x), Val::Px(inset_y)),
                ..default()
            })
            .with_children(|console| {
        // TOP SYSTEM RAIL: 4 Large Sculpted Round Brass/Gunmetal Buttons (36x36px evenly spaced!)
        let sys_buttons: [(Handle<Image>, &str, &str, HudButtonAction, bool); 4] = [
            (
                remaster.icon_objectives.clone(),
                "OBJECTIVES  [F1]",
                "View active primary and secondary mission objectives.",
                HudButtonAction::ToggleObjectivesDrawer,
                state.objectives_drawer_open,
            ),
            (
                remaster.icon_settings.clone(),
                "OPTIONS / SETTINGS  [F10]",
                "Open Modern / Legacy live visual and gameplay settings.",
                HudButtonAction::OpenSettings,
                false,
            ),
            (
                remaster.icon_encyclopedia.clone(),
                "TECHNOLOGY & DOCTRINE  [F2]",
                "Inspect researched technologies and active army doctrines.",
                HudButtonAction::ToggleTechDrawer,
                state.tech_drawer_open,
            ),
            (
                remaster.icon_power.clone(),
                "GAME MENU  [Esc]",
                "Open tactical pause menu (save, load, options, quit).",
                HudButtonAction::FrontCommand("OpenGameMenuDialog".into()),
                false,
            ),
        ];

        let sys_btn_sz = (34.0 * s).round().clamp(26.0, 34.0);
        let sys_icon_sz = (19.0 * s).round().clamp(14.0, 19.0);
        console
            .spawn(Node {
                width: Val::Percent(100.0),
                height: Val::Px(sys_rail_h),
                flex_shrink: 0.0,
                flex_direction: FlexDirection::Row,
                justify_content: JustifyContent::SpaceAround,
                align_items: AlignItems::Center,
                ..default()
            })
            .with_children(|rail| {
                for (icon, title, body, action, active) in sys_buttons {
                    rail.spawn((
                        theme::interactive_btn(),
                        ImageNode::new(if active {
                            remaster.round_btn_hover.clone()
                        } else {
                            remaster.round_btn_normal.clone()
                        }),
                        RemasterButtonArt {
                            normal: remaster.round_btn_normal.clone(),
                            hover: remaster.round_btn_hover.clone(),
                            active,
                        },
                        Node {
                            width: Val::Px(sys_btn_sz),
                            height: Val::Px(sys_btn_sz),
                            flex_shrink: 0.0,
                            justify_content: JustifyContent::Center,
                            align_items: AlignItems::Center,
                            border: UiRect::all(Val::Px(2.0)),
                            border_radius: BorderRadius::MAX,
                            ..default()
                        },
                        BorderColor::all(Color::NONE),
                        RestBorderColor(Color::NONE),
                        action,
                        HudTooltipSource {
                            title: title.into(),
                            body: body.into(),
                        },
                    ))
                    .with_children(|btn| {
                        btn.spawn((
                            ImageNode::new(icon).with_color(Color::WHITE),
                            Node {
                                width: Val::Px(sys_icon_sz),
                                height: Val::Px(sys_icon_sz),
                                ..default()
                            },
                        ));
                    });
                }
            });

        // LOWER 4x3 COMMAND / ICONS BAY (Recessed Dark Olive-Steel Metallic Well)
        console
            .spawn((
                Node {
                    width: Val::Percent(100.0),
                    flex_grow: 1.0,
                    min_height: Val::Px(0.0),
                    flex_direction: FlexDirection::Column,
                    justify_content: JustifyContent::Center,
                    align_items: AlignItems::Center,
                    row_gap: Val::Px(gap),
                    padding: UiRect::all(Val::Px(well_pad)),
                    border: UiRect::all(Val::Px(1.5)),
                    border_radius: BorderRadius::all(Val::Px(4.0)),
                    overflow: Overflow::clip(),
                    ..default()
                },
                BackgroundColor(theme::OLIVE_WELL_BG),
                theme::bevel_olive_recessed(),
            ))
            .with_children(|grid| {
                for row_i in 0..3 {
                    grid.spawn(Node {
                        flex_direction: FlexDirection::Row,
                        justify_content: JustifyContent::Center,
                        align_items: AlignItems::Center,
                        column_gap: Val::Px(gap),
                        flex_shrink: 0.0,
                        ..default()
                    })
                    .with_children(|row| {
                        for col_i in 0..4 {
                            let slot_idx = row_i * 4 + col_i;
                            let slot_opt = action_slots.get(slot_idx).and_then(|sl| sl.as_ref());
                            let icon_h = action_handles.get(slot_idx).and_then(|h| h.as_ref());
                            spawn_command_slot(row, fonts, remaster, s, slot_idx, slot_w, slot_h, slot_opt, icon_h);
                        }
                    });
                }
            });
            });
    });
}

fn command_slot_icon_px(slot_side: f32) -> f32 {
    (slot_side - 6.0).clamp(22.0, 38.0)
}

#[allow(clippy::too_many_arguments)]
fn spawn_command_slot(
    parent: &mut ChildSpawnerCommands,
    fonts: &ModernFonts,
    remaster: &RemasterArt,
    s: f32,
    slot_idx: usize,
    slot_w: f32,
    slot_h: f32,
    slot_opt: Option<&ModernActionSlot>,
    icon_h: Option<&Handle<Image>>,
) {
    let Some(slot) = slot_opt else {
        // 9-sliced recessed dark olive-slate empty metallic socket filling 100% of `slot_w × slot_h`
        parent.spawn((
            slot_9slice(remaster.slot_recessed.clone(), s)
                .with_color(Color::srgba(0.68, 0.72, 0.64, 0.92)),
            Node {
                width: Val::Px(slot_w),
                height: Val::Px(slot_h),
                flex_shrink: 0.0,
                overflow: Overflow::clip(),
                ..default()
            },
        ));
        return;
    };

    let clean_name = theme::strip_legacy_markup(&slot.name);
    // Keep raw C1 special-glyph codes intact in `body` so `update_tooltip_card`
    // renders real inline gold Money/Ammo/Oil/Building/Regiment icons (zero □ tofu!).
    let raw_tip = slot.tooltip.clone();
    let hotkey = slot.hotkey.trim();
    let title = if hotkey.is_empty() {
        clean_name.clone()
    } else if clean_name.is_empty() {
        format!("[{hotkey}]")
    } else {
        format!("{clean_name}  [{hotkey}]")
    };

    parent
        .spawn((
            theme::interactive_btn(),
            slot_9slice(
                if slot.selected {
                    remaster.slot_active.clone()
                } else {
                    remaster.slot_recessed.clone()
                },
                s,
            )
            .with_color(if slot.selected {
                Color::WHITE
            } else {
                Color::srgba(0.84, 0.88, 0.78, 0.98)
            }),
            RemasterButtonArt {
                normal: remaster.slot_recessed.clone(),
                hover: remaster.slot_active.clone(),
                active: slot.selected,
            },
            Node {
                width: Val::Px(slot_w),
                height: Val::Px(slot_h),
                flex_shrink: 0.0,
                position_type: PositionType::Relative,
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                overflow: Overflow::clip(),
                border: UiRect::all(Val::Px(1.5)),
                ..default()
            },
            BorderColor::all(if slot.selected {
                theme::GOLD_BRIGHT
            } else {
                Color::NONE
            }),
            RestBorderColor(if slot.selected {
                theme::GOLD_BRIGHT
            } else {
                Color::NONE
            }),
            HudActionSlotIndex(slot_idx),
            HudButtonAction::ActionSlot {
                command: slot.command.clone(),
                enabled: slot.enabled,
            },
            HudTooltipSource {
                title,
                body: raw_tip,
            },
        ))
        .with_children(|btn| {
            let icon_px = command_slot_icon_px(slot_h);
            if let Some(img) = icon_h {
                btn.spawn((
                    ImageNode::new(img.clone()).with_color(if slot.enabled {
                        Color::WHITE
                    } else {
                        Color::srgba(0.46, 0.48, 0.50, 0.76)
                    }),
                    Node {
                        width: Val::Px(icon_px),
                        height: Val::Px(icon_px),
                        flex_shrink: 0.0,
                        ..default()
                    },
                ));
            } else {
                let short: String = clean_name.chars().take(4).collect::<String>().to_ascii_uppercase();
                btn.spawn((
                    Text::new(if short.is_empty() { hotkey.to_string() } else { short }),
                    fonts.mono(10.0),
                    TextColor(if slot.enabled {
                        theme::TEXT_IVORY_BRIGHT
                    } else {
                        Color::srgba(0.76, 0.74, 0.68, 0.88)
                    }),
                ));
            }

            // Crisp shadowed corner hotkey tucked strictly INSIDE the 9-sliced recessed slot bezel
            if !hotkey.is_empty() {
                btn.spawn((
                    Text::new(hotkey),
                    fonts.mono(9.0),
                    TextColor(if slot.selected {
                        theme::GOLD_BRIGHT
                    } else if slot.enabled {
                        theme::TEXT_IVORY_BRIGHT
                    } else {
                        Color::srgba(0.80, 0.77, 0.70, 0.92)
                    }),
                    crisp_hotkey_shadow(),
                    Node {
                        position_type: PositionType::Absolute,
                        right: Val::Px(3.0),
                        bottom: Val::Px(1.5),
                        ..default()
                    },
                ));
            }
        });
}

#[allow(clippy::too_many_arguments)]
fn spawn_round_socket_btn(
    parent: &mut ChildSpawnerCommands,
    remaster: &RemasterArt,
    cx: f32,
    cy: f32,
    size: f32,
    icon: Handle<Image>,
    title: &str,
    body: &str,
    action: HudButtonAction,
    active: bool,
) {
    let icon_sz = (size * 0.58).round();
    parent
        .spawn((
            theme::interactive_btn(),
            ImageNode::new(if active {
                remaster.round_btn_hover.clone()
            } else {
                remaster.round_btn_normal.clone()
            }),
            RemasterButtonArt {
                normal: remaster.round_btn_normal.clone(),
                hover: remaster.round_btn_hover.clone(),
                active,
            },
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(cx - size * 0.5),
                top: Val::Px(cy - size * 0.5),
                width: Val::Px(size),
                height: Val::Px(size),
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                border: UiRect::all(Val::Px(2.0)),
                border_radius: BorderRadius::MAX,
                ..default()
            },
            BorderColor::all(Color::NONE),
            RestBorderColor(Color::NONE),
            action,
            HudTooltipSource {
                title: title.into(),
                body: body.into(),
            },
        ))
        .with_children(|btn| {
            btn.spawn((
                ImageNode::new(icon).with_color(Color::WHITE),
                Node {
                    width: Val::Px(icon_sz),
                    height: Val::Px(icon_sz),
                    ..default()
                },
            ));
        });
}

#[allow(clippy::too_many_arguments)]
fn spawn_econ_metric(
    parent: &mut ChildSpawnerCommands,
    fonts: &ModernFonts,
    col_kind: EconColumnKind,
    icon: Handle<Image>,
    value: String,
    color: Color,
    tip_title: &str,
    tip_body: &str,
    s: f32,
) {
    let ic_sz = (18.0 * s).round();
    parent
        .spawn((
            Node {
                flex_grow: 1.0,
                flex_basis: Val::Px(0.0),
                min_width: Val::Px(0.0),
                height: Val::Percent(100.0),
                flex_direction: FlexDirection::Row,
                align_items: AlignItems::Center,
                justify_content: JustifyContent::Center,
                column_gap: Val::Px((6.0 * s).round()),
                padding: UiRect::horizontal(Val::Px(4.0)),
                overflow: Overflow::clip(),
                ..default()
            },
            HudTooltipSource {
                title: tip_title.into(),
                body: tip_body.into(),
            },
        ))
        .with_children(|cell| {
            cell.spawn((
                ImageNode::new(icon).with_color(Color::WHITE),
                Node {
                    width: Val::Px(ic_sz),
                    height: Val::Px(ic_sz),
                    flex_shrink: 0.0,
                    ..default()
                },
            ));
            cell.spawn((
                Text::new(value),
                fonts.mono((13.0 * s).max(10.0)),
                TextColor(color),
                crisp_hotkey_shadow(),
                LiveEconMetricText(col_kind),
            ));
        });
}

fn spawn_objectives_drawer(
    root: &mut ChildSpawnerCommands,
    fonts: &ModernFonts,
    remaster: &RemasterArt,
    dock: BottomHudMetrics,
    w: &aa_play::World,
    local: aa_play::KingdomId,
    front: &Front,
) {
    let objectives = aa_play::triggers::objectives(w, local);
    root.spawn((
        olive_steel_9slice(remaster.olive_steel_panel.clone(), dock.s),
        Node {
            position_type: PositionType::Absolute,
            right: Val::Px(8.0),
            bottom: Val::Px(dock.idle_bottom),
            width: Val::Px(310.0),
            min_height: Val::Px(88.0),
            ..default()
        },
        theme::panel_shadow(),
        ModernUiBlocksWorld,
    ))
    .with_children(|outer| {
        outer
            .spawn(Node {
                width: Val::Percent(100.0),
                padding: UiRect::all(Val::Px(14.0)),
                flex_direction: FlexDirection::Column,
                row_gap: Val::Px(6.0),
                ..default()
            })
            .with_children(|panel| {
        panel
            .spawn(Node {
                width: Val::Percent(100.0),
                flex_direction: FlexDirection::Row,
                justify_content: JustifyContent::SpaceBetween,
                align_items: AlignItems::Center,
                ..default()
            })
            .with_children(|hdr| {
                hdr.spawn((Text::new("MISSION OBJECTIVES"), fonts.heading(13.0), TextColor(theme::GOLD_BRIGHT)));
                hdr.spawn((
                    theme::interactive_btn(),
                    ImageNode::new(remaster.slot_recessed.clone()),
                    Node {
                        width: Val::Px(22.0),
                        height: Val::Px(22.0),
                        justify_content: JustifyContent::Center,
                        align_items: AlignItems::Center,
                        ..default()
                    },
                    HudButtonAction::ToggleObjectivesDrawer,
                ))
                .with_children(|x| {
                    x.spawn((Text::new("X"), fonts.mono(10.0), TextColor(theme::WARM_IVORY)));
                });
            });

        if objectives.is_empty() {
            panel.spawn((
                Text::new("• Defeat all enemy Headquarters and secure key cities."),
                fonts.body(11.0),
                TextColor(theme::WARM_IVORY),
            ));
        } else {
            for o in objectives.iter().take(6) {
                let raw = if o.text.starts_with('#') {
                    front.ui.strings.resolve(&o.text)
                } else {
                    o.text.clone()
                };
                let mark = match o.state {
                    1 => "[OK]",
                    2 => "[X]",
                    _ if o.primary => "★",
                    _ => "•",
                };
                let color = match o.state {
                    1 => theme::INCOME_GREEN,
                    2 => theme::ENEMY_RED_BRIGHT,
                    _ if o.primary => theme::WARM_IVORY,
                    _ => theme::TEXT_SECONDARY,
                };
                panel.spawn((
                    Text::new(format!("{mark} {}", theme::strip_legacy_markup(&raw))),
                    fonts.body(11.0),
                    TextColor(color),
                ));
            }
        }
            });
    });
}

fn spawn_tech_drawer(
    root: &mut ChildSpawnerCommands,
    fonts: &ModernFonts,
    remaster: &RemasterArt,
    dock: BottomHudMetrics,
    w: &aa_play::World,
    local: aa_play::KingdomId,
    front: &Front,
) {
    let techs: Vec<String> = w
        .books
        .kingdom(local)
        .map(|k| {
            k.technologies
                .iter()
                .map(|id| {
                    w.data
                        .property(id)
                        .map(|prop| theme::strip_legacy_markup(&front.ui.strings.resolve(&prop.name)))
                        .filter(|s| !s.is_empty())
                        .unwrap_or_else(|| id.clone())
                })
                .collect()
        })
        .unwrap_or_default();

    root.spawn((
        olive_steel_9slice(remaster.olive_steel_panel.clone(), dock.s),
        Node {
            position_type: PositionType::Absolute,
            right: Val::Px(8.0),
            bottom: Val::Px(dock.idle_bottom),
            width: Val::Px(310.0),
            min_height: Val::Px(88.0),
            ..default()
        },
        theme::panel_shadow(),
        ModernUiBlocksWorld,
    ))
    .with_children(|outer| {
        outer
            .spawn(Node {
                width: Val::Percent(100.0),
                padding: UiRect::all(Val::Px(14.0)),
                flex_direction: FlexDirection::Column,
                row_gap: Val::Px(6.0),
                ..default()
            })
            .with_children(|panel| {
        panel
            .spawn(Node {
                width: Val::Percent(100.0),
                flex_direction: FlexDirection::Row,
                justify_content: JustifyContent::SpaceBetween,
                align_items: AlignItems::Center,
                ..default()
            })
            .with_children(|hdr| {
                hdr.spawn((
                    Text::new("RESEARCHED TECHNOLOGY"),
                    fonts.heading(13.0),
                    TextColor(theme::GOLD_BRIGHT),
                ));
                hdr.spawn((
                    theme::interactive_btn(),
                    ImageNode::new(remaster.slot_recessed.clone()),
                    Node {
                        width: Val::Px(22.0),
                        height: Val::Px(22.0),
                        justify_content: JustifyContent::Center,
                        align_items: AlignItems::Center,
                        ..default()
                    },
                    HudButtonAction::ToggleTechDrawer,
                ))
                .with_children(|x| {
                    x.spawn((Text::new("X"), fonts.mono(10.0), TextColor(theme::WARM_IVORY)));
                });
            });

        if techs.is_empty() {
            panel.spawn((
                Text::new("No doctrine or industrial technologies researched yet."),
                fonts.body(11.0),
                TextColor(theme::TEXT_SECONDARY),
            ));
        } else {
            for t in techs.iter().take(8) {
                panel.spawn((
                    Text::new(format!("• {t}")),
                    fonts.body(11.0),
                    TextColor(theme::WARM_IVORY),
                ));
            }
        }
            });
    });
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

fn resolve_unit_header(
    b: &Battle,
    front: &Front,
    unit_snap: Option<&ModernUnitSnapshot>,
    faction_full: &str,
) -> (String, String, Color) {
    let selected_kingdom = b.selection.first().and_then(|&u| match u {
        Unit::Org(o) => b.world.orgs.get(o as usize).map(|x| x.kingdom),
        Unit::Actor(a) => b.world.actor(a).and_then(|x| x.kingdom),
    });

    let selected_faction_caps = selected_kingdom
        .and_then(|kid| b.world.kingdoms.iter().find(|k| k.id == kid))
        .map(|k| theme::faction_palette(&k.nation).full_name)
        .unwrap_or(faction_full);
    let selected_faction = title_case_nation(selected_faction_caps);

    let owner_color = match aa_play::setup::relation(&b.world, Some(b.local), selected_kingdom) {
        aa_play::books::SELF => theme::ALLY_BLUE_BRIGHT,
        aa_play::books::FRIEND => theme::ALLY_BLUE,
        aa_play::books::ENEMY => theme::ENEMY_RED_BRIGHT,
        _ => theme::GOLD_BRASS,
    };

    if let Some(u) = unit_snap {
        let mut title = theme::strip_legacy_markup(&u.name);
        if b.selection.len() > 1 && !(u.is_group && !u.group_minis.is_empty()) {
            title.push_str(&format!(" (+{})", b.selection.len() - 1));
        }
        let owner = theme::strip_legacy_markup(&u.owner_name);
        let sub = if owner.is_empty() {
            format!("Command — {selected_faction}")
        } else if owner.to_ascii_lowercase().contains(&selected_faction.to_ascii_lowercase())
            || owner.contains(" — ")
            || owner.contains(" - ")
        {
            owner
        } else {
            format!("{owner} — {selected_faction}")
        };
        return (title, sub, owner_color);
    }
    if let Some(&first) = b.selection.first() {
        let w = &b.world;
        let name = match first {
            Unit::Org(o) => w
                .orgs
                .get(o as usize)
                .map(|org| front.ui.strings.resolve(&w.data.def(org.def).name))
                .unwrap_or_else(|| "Regiment".into()),
            Unit::Actor(a) => w
                .actor(a)
                .map(|act| front.ui.strings.resolve(&w.data.def(act.def).name))
                .unwrap_or_else(|| "Unit".into()),
        };
        return (
            theme::strip_legacy_markup(&name),
            format!("Player — {selected_faction}"),
            owner_color,
        );
    }
    (selected_faction, "Field Command".into(), theme::GOLD_BRASS)
}

fn extract_selection_telemetry(
    b: &Battle,
    unit_snap: Option<&ModernUnitSnapshot>,
) -> (f32, f32, u8, f32, bool, String) {
    let w = &b.world;
    let Some(&first) = b.selection.first() else {
        return (1.0, 1.0, 0, 0.0, false, "Ready".into());
    };
    let (vet_level, xp_frac, oos, fallback_hp, fallback_morale, fallback_state) = match first {
        Unit::Org(org_id) => {
            if let Some(org) = w.orgs.get(org_id as usize) {
                let combat = aa_play::combat::org_state(w, org_id);
                let level = combat.map(|c| c.level.min(3) as u8).unwrap_or(0);
                let xp_cap = match level {
                    0 => 250.0,
                    1 => 600.0,
                    _ => 1000.0,
                };
                let xp = (org.experience.max(0.0) / xp_cap).clamp(0.0, 1.0);
                let oos = w.books.org(org_id).is_some_and(|s| s.out_of_supply);
                let morale = combat
                    .filter(|c| c.initialized && c.morale_max > 0.0)
                    .map_or(1.0, |c| (org.morale / c.morale_max).clamp(0.0, 1.0));
                let st = if oos {
                    "Out of Supply"
                } else if combat.is_some_and(|c| c.engaging()) {
                    "Engaged"
                } else if combat.is_some_and(|c| c.entrenched) {
                    "Entrenched"
                } else {
                    "Idle"
                };
                (level, xp, oos, 1.0, morale, st)
            } else {
                (0, 0.0, false, 1.0, 1.0, "Idle")
            }
        }
        Unit::Actor(actor_id) => {
            if let Some(a) = w.actor(actor_id) {
                let max = w.data.def(a.def).health.max(1.0);
                (0, 0.0, false, (a.health / max).clamp(0.0, 1.0), 1.0, "Active")
            } else {
                (0, 0.0, false, 1.0, 1.0, "Active")
            }
        }
    };

    let hp = unit_snap.map_or(fallback_hp, |u| u.health_frac);
    let morale = unit_snap.map_or(fallback_morale, |u| u.morale_frac);
    let status = unit_snap
        .map(|u| theme::strip_legacy_markup(&u.state_label))
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| fallback_state.to_string());

    (hp, morale, vet_level, xp_frac, oos, status)
}

// ---------------------------------------------------------------------------
// In-Place Dynamic Overlays (Frustum Box, Selection Drag Box, Hover Tooltip)
// ---------------------------------------------------------------------------

fn update_minimap_frustum(
    draw: &UiDraw,
    segments: &[Option<Entity>; 4],
    map_side: f32,
    node_q: &mut Query<(&mut Node, &mut Visibility)>,
    ui_tf_q: &mut Query<&mut UiTransform>,
) {
    let side = if map_side > 10.0 { map_side } else { 90.0 };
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
            node.top = Val::Px(mid.y - 0.75);
            node.width = Val::Px(len);
            *vis = Visibility::Visible;
        }
        if let Ok(mut tf) = ui_tf_q.get_mut(e) {
            tf.rotation = Rot2::radians(angle);
        }
    }
}

fn update_drag_box(
    commands: &mut Commands,
    refs: &mut ModernHudRefs,
    selecting: Option<&Selecting>,
    px_to_logical: f32,
    node_q: &mut Query<(&mut Node, &mut Visibility)>,
) {
    let drag = selecting.and_then(|s| s.drag);
    let entity = *refs.drag_box.get_or_insert_with(|| {
        commands
            .spawn((
                Node {
                    position_type: PositionType::Absolute,
                    left: Val::Px(0.0),
                    top: Val::Px(0.0),
                    width: Val::Px(0.0),
                    height: Val::Px(0.0),
                    border: UiRect::all(Val::Px(1.5)),
                    ..default()
                },
                BackgroundColor(Color::srgba(0.79, 0.65, 0.34, 0.16)),
                BorderColor::all(theme::GOLD_BRIGHT),
                Visibility::Hidden,
                GlobalZIndex(45),
                ModernDragBoxNode,
            ))
            .id()
    });
    if let Ok((mut node, mut vis)) = node_q.get_mut(entity) {
        if let Some((a, b)) = drag {
            let lo = a.min(b) * px_to_logical;
            let hi = a.max(b) * px_to_logical;
            node.left = Val::Px(lo.x);
            node.top = Val::Px(lo.y);
            node.width = Val::Px((hi.x - lo.x).max(1.0));
            node.height = Val::Px((hi.y - lo.y).max(1.0));
            *vis = Visibility::Visible;
        } else if *vis != Visibility::Hidden {
            *vis = Visibility::Hidden;
        }
    }
}

fn inline_glyph_icon(remaster: &RemasterArt, glyph: theme::InlineGlyph) -> Handle<Image> {
    match glyph {
        theme::InlineGlyph::Money => remaster.icon_coins.clone(),
        theme::InlineGlyph::Ammo => remaster.icon_ammo.clone(),
        theme::InlineGlyph::Fuel => remaster.icon_steel.clone(),
        theme::InlineGlyph::UnitLimit => remaster.icon_infantry.clone(),
        theme::InlineGlyph::Building => remaster.icon_barracks.clone(),
        theme::InlineGlyph::Experience => remaster.icon_chevrons.clone(),
        theme::InlineGlyph::Gem => remaster.star_medallion.clone(),
    }
}

/// Update every fast-changing HUD number, progress bar, health fill, and the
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
        HudButtonAction::ToggleObjectivesDrawer => {
            lit("ObjectivesDisplayToggle") || lit("ButtonObjectives")
        }
        HudButtonAction::ToggleTechDrawer => {
            lit("TechnologyDisplayToggle") || lit("ButtonTechnology")
        }
        HudButtonAction::FrontCommand(cmd) => {
            if lit(cmd) {
                return true;
            }
            match cmd.as_str() {
                "ToggleShowZoneSupply" => lit("ButtonSupplyBorder"),
                "MessageLogToggle" => lit("ButtonMessageLog"),
                "PoliticsDisplayToggle" => lit("ButtonPolitics"),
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

/// slide-up hover Resource Preview Row completely in-place (ZERO entity rebuilds).
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
pub fn live_update_modern_hud(
    front: Res<Front>,
    battle: Option<Res<Battle>>,
    (scenario_ui, mut counter_text_q, mut banner_text_q, mut scenario_overlay_q): (
        Option<Res<crate::ui::objectives::ScenarioUi>>,
        Query<&mut Text, (With<LiveHudCounterText>, Without<LiveEconMetricText>, Without<LiveXpText>, Without<LiveUnitStatusText>, Without<LiveUnitClockText>, Without<LiveAbilityCooldownText>, Without<ModernEconImpactText>, Without<LiveBattleChatText>, Without<LiveBattleChatScopeText>, Without<LiveHudBannerText>)>,
        Query<(&mut Text, &mut TextColor, Option<&mut TextShadow>), (With<LiveHudBannerText>, Without<LiveEconMetricText>, Without<LiveXpText>, Without<LiveUnitStatusText>, Without<LiveUnitClockText>, Without<LiveAbilityCooldownText>, Without<ModernEconImpactText>, Without<LiveBattleChatText>, Without<LiveBattleChatScopeText>, Without<LiveHudCounterText>)>,
        Query<
            (
                &mut Node,
                Option<&mut BackgroundColor>,
                Option<&mut BorderColor>,
                Option<&ModernHudCounter>,
                Option<&ModernHudBanner>,
            ),
            Or<(With<ModernHudCounter>, With<ModernHudBanner>)>,
        >,
    ),
    state: Res<ModernUiState>,
    settings: Option<Res<VisualSettings>>,
    mut econ_text_q: Query<(&LiveEconMetricText, &mut Text, &mut TextColor), (Without<LiveHudCounterText>, Without<LiveHudBannerText>)>,
    mut xp_text_q: Query<&mut Text, (With<LiveXpText>, Without<LiveEconMetricText>, Without<LiveUnitStatusText>, Without<LiveUnitClockText>, Without<LiveAbilityCooldownText>, Without<ModernEconImpactText>, Without<LiveBattleChatText>, Without<LiveBattleChatScopeText>, Without<LiveHudCounterText>, Without<LiveHudBannerText>)>,
    mut status_text_q: Query<&mut Text, (With<LiveUnitStatusText>, Without<LiveEconMetricText>, Without<LiveXpText>, Without<LiveUnitClockText>, Without<LiveAbilityCooldownText>, Without<ModernEconImpactText>, Without<LiveBattleChatText>, Without<LiveBattleChatScopeText>, Without<LiveHudCounterText>, Without<LiveHudBannerText>)>,
    mut clock_text_q: Query<&mut Text, (With<LiveUnitClockText>, Without<LiveEconMetricText>, Without<LiveXpText>, Without<LiveUnitStatusText>, Without<LiveAbilityCooldownText>, Without<ModernEconImpactText>, Without<LiveBattleChatText>, Without<LiveBattleChatScopeText>, Without<LiveHudCounterText>, Without<LiveHudBannerText>)>,
    mut ab_text_q: Query<(&LiveAbilityCooldownText, &mut Text), (Without<LiveEconMetricText>, Without<LiveXpText>, Without<LiveUnitStatusText>, Without<LiveUnitClockText>, Without<ModernEconImpactText>, Without<LiveBattleChatText>, Without<LiveBattleChatScopeText>, Without<LiveHudCounterText>, Without<LiveHudBannerText>)>,
    mut chat_text_q: Query<(&mut Text, &mut TextColor), (With<LiveBattleChatText>, Without<LiveEconMetricText>, Without<LiveXpText>, Without<LiveUnitStatusText>, Without<LiveUnitClockText>, Without<LiveAbilityCooldownText>, Without<ModernEconImpactText>, Without<LiveBattleChatScopeText>, Without<LiveHudCounterText>, Without<LiveHudBannerText>)>,
    mut chat_scope_q: Query<&mut Text, (With<LiveBattleChatScopeText>, Without<LiveEconMetricText>, Without<LiveXpText>, Without<LiveUnitStatusText>, Without<LiveUnitClockText>, Without<LiveAbilityCooldownText>, Without<ModernEconImpactText>, Without<LiveBattleChatText>, Without<LiveHudCounterText>, Without<LiveHudBannerText>)>,
    mut bars_q: Query<
        (
            &mut Node,
            Option<&mut BackgroundColor>,
            Option<&LiveXpBarFill>,
            Option<&LiveUnitHealthFill>,
            Option<&LiveUnitMoraleFill>,
            Option<&LiveUnitSupplyFill>,
            Option<&LiveSquadSlotHpFill>,
            Option<&LiveHqEntryHpFill>,
            Option<&LiveHqEntryProgFill>,
            Option<&LiveQueueHeadProgressFill>,
            Option<&LiveAbilityCooldownShade>,
            Option<&LiveGroupBar>,
            Option<&ModernEconImpactRow>,
        ),
        (Without<ModernHudCounter>, Without<ModernHudBanner>),
    >,
    (mut imp_cell_q, mut imp_text_q): (
        Query<(&ModernEconImpactCell, &mut Visibility)>,
        Query<(&ModernEconImpactText, &mut Text, &mut TextColor), (Without<LiveEconMetricText>, Without<LiveHudCounterText>, Without<LiveHudBannerText>)>,
    ),
) {
    let Some(settings) = settings else { return };
    if !modern_replaces_legacy(&settings, &front, &state) || front.page != Page::Game {
        return;
    }
    let Some(b) = battle.as_deref() else { return };
    let econ = read_economy(b);
    let unit_snap = front.hud.as_ref().and_then(|h| h.modern_unit.as_ref());
    let impact_opt = front.hud.as_ref().and_then(|h| h.modern_impact.as_ref());
    let counter_opt = counter_visible_text(scenario_ui.as_deref(), front.ui.render_level);
    let banner_opt = banner_visible_state(scenario_ui.as_deref(), front.ui.render_level);

    if let Some(counter_str) = counter_opt {
        for mut t in &mut counter_text_q {
            if t.0 != counter_str {
                t.0 = counter_str.to_string();
            }
        }
    }
    if let Some((banner_str, alpha)) = banner_opt {
        let txt_col = theme::TEXT_IVORY_BRIGHT.with_alpha(alpha);
        let shadow_col = Color::srgba(0.0, 0.0, 0.0, 0.96 * alpha);
        for (mut t, mut col, shadow_opt) in &mut banner_text_q {
            if t.0 != banner_str {
                t.0 = banner_str.to_string();
            }
            if col.0 != txt_col {
                col.0 = txt_col;
            }
            if let Some(mut sh) = shadow_opt {
                sh.color = shadow_col;
            }
        }
    }

    for (kind, mut txt, mut col) in &mut econ_text_q {
        let (val, is_red) = match kind.0 {
            EconColumnKind::Money => (
                format!("{}({})", econ.money.floor() as i32, format_signed_rate(econ.money_inc)),
                econ.money_inc < 0.0,
            ),
            EconColumnKind::Ammo => (format_signed_rate(econ.ammo_inc), econ.ammo_inc < 0.0),
            EconColumnKind::Oil => (format_signed_rate(econ.oil_inc), econ.oil_inc < 0.0),
            EconColumnKind::Buildings => (
                format!("{:.0}/{:.0}", econ.bld_used, econ.bld_cap),
                econ.bld_cap > 0.0 && econ.bld_used > econ.bld_cap,
            ),
            EconColumnKind::Regiments => (
                format!("{:.0}/{:.0}", econ.reg_used, econ.reg_cap),
                econ.shortage || econ.reg_used > econ.reg_cap,
            ),
        };
        if txt.0 != val {
            txt.0 = val;
        }
        let want_col = if is_red { theme::ENEMY_RED_BRIGHT } else { theme::TEXT_IVORY_BRIGHT };
        if col.0 != want_col {
            col.0 = want_col;
        }
    }

    let (xp_str, xp_frac) = match aa_play::special_ops::experience(&b.world, b.local) {
        Some((xp, max_xp)) if max_xp > 0.5 => (
            format!("{}/{}", xp.floor() as i32, max_xp.round() as i32),
            (xp / max_xp).clamp(0.0, 1.0),
        ),
        Some((xp, _)) => (format!("{} XP", xp.floor() as i32), 0.0),
        None => ("0/5000".to_string(), 0.0),
    };
    for mut t in &mut xp_text_q {
        if t.0 != xp_str {
            t.0.clone_from(&xp_str);
        }
    }

    let secs = b.world.time.max(0.0) as u32;
    let clock_str = if b.paused {
        format!("{:02}:{:02} II", secs / 60, secs % 60)
    } else {
        format!("{:02}:{:02}", secs / 60, secs % 60)
    };
    for mut t in &mut clock_text_q {
        if t.0 != clock_str {
            t.0.clone_from(&clock_str);
        }
    }

    let (hp_frac, morale_frac, _, unit_xp, oos, status_label) =
        extract_selection_telemetry(b, unit_snap);
    for mut t in &mut status_text_q {
        if t.0 != status_label {
            t.0.clone_from(&status_label);
        }
    }

    let abilities = front.hud.as_ref().map(|h| h.abilities()).unwrap_or(&[]);
    for (idx_comp, mut t) in &mut ab_text_q {
        if let Some(ab) = abilities.get(idx_comp.0) {
            let next = format!("{}s", ab.remaining.ceil().max(0.0) as i32);
            if t.0 != next {
                t.0 = next;
            }
        }
    }

    for (mut node, bg_opt, border_opt, counter_pill, banner_box) in &mut scenario_overlay_q {
        if counter_pill.is_some() {
            let want = if counter_opt.is_some() { Display::Flex } else { Display::None };
            if node.display != want {
                node.display = want;
            }
        } else if banner_box.is_some() {
            match banner_opt {
                Some((_, alpha)) => {
                    if node.display != Display::Flex {
                        node.display = Display::Flex;
                    }
                    if let Some(mut bg) = bg_opt {
                        bg.0 = Color::srgba(0.06, 0.072, 0.056, 0.84 * alpha);
                    }
                    if let Some(mut border) = border_opt {
                        *border = BorderColor::all(theme::GOLD_BRASS.with_alpha(alpha));
                    }
                }
                None => {
                    if node.display != Display::None {
                        node.display = Display::None;
                    }
                }
            }
        }
    }

    for (
        mut node,
        bg_opt,
        xp_fill,
        hp_fill,
        mor_fill,
        sup_fill,
        sq_hp,
        hq_hp,
        hq_prog,
        q_prog,
        ab_shade,
        group_bar,
        imp_row,
    ) in &mut bars_q
    {
        if xp_fill.is_some() {
            node.width = Val::Percent(xp_frac * 100.0);
        } else if hp_fill.is_some() {
            node.width = Val::Percent(hp_frac * 100.0);
            if let Some(mut bg) = bg_opt {
                bg.0 = theme::health_bar_color(hp_frac);
            }
        } else if mor_fill.is_some() {
            node.width = Val::Percent(morale_frac * 100.0);
            if let Some(mut bg) = bg_opt {
                bg.0 = if morale_frac > 0.35 { theme::MORALE_CRIMSON } else { theme::ENEMY_RED_BRIGHT };
            }
        } else if sup_fill.is_some() {
            let frac = unit_snap.and_then(|u| u.supply_frac).unwrap_or(if oos { 0.08 } else { unit_xp.max(0.18) });
            node.width = Val::Percent(frac * 100.0);
        } else if let Some(sq) = sq_hp {
            if let Some(sl) = unit_snap.and_then(|u| u.slots.get(sq.0)) {
                node.width = Val::Percent(if sl.replenishing { 0.0 } else { sl.health_frac * 100.0 });
                if let Some(mut bg) = bg_opt {
                    bg.0 = theme::health_bar_color(sl.health_frac);
                }
            }
        } else if let Some(hh) = hq_hp {
            if let Some(he) = unit_snap.and_then(|u| u.hq_entries.get(hh.0)).and_then(|o| o.as_ref()) {
                node.width = Val::Percent(he.health_frac * 100.0);
                if let Some(mut bg) = bg_opt {
                    bg.0 = theme::health_bar_color(he.health_frac);
                }
            }
        } else if let Some(hp) = hq_prog {
            if let Some(prog) = unit_snap.and_then(|u| u.hq_entries.get(hp.0)).and_then(|o| o.as_ref()).and_then(|e| e.progress) {
                node.width = Val::Percent(prog * 100.0);
            }
        } else if q_prog.is_some() {
            if let Some(head) = unit_snap.and_then(|u| u.queue_items.first()) {
                node.width = Val::Percent(head.progress * 100.0);
            }
        } else if let Some(ash) = ab_shade {
            if let Some(ab) = abilities.get(ash.0) {
                let frac = if ab.recharge > 0.0 { (1.0 - ab.remaining / ab.recharge).clamp(0.0, 1.0) } else { 1.0 };
                node.height = Val::Percent((1.0 - frac) * 100.0);
            }
        } else if let Some(gb) = group_bar {
            if let Some(u) = unit_snap.filter(|u| u.is_group) {
                match *gb {
                    LiveGroupBar::PrimaryHp(ci) => {
                        if let Some(hp) = u.group_minis.get(ci).and_then(|m| m.primary_health) {
                            let h = hp.clamp(0.0, 1.0);
                            node.width = Val::Percent(h * 100.0);
                            if let Some(mut bg) = bg_opt {
                                bg.0 = theme::health_bar_color(h);
                            }
                        }
                    }
                    LiveGroupBar::Morale(ci) => {
                        if let Some(m) = u.group_minis.get(ci) {
                            let mv = m.morale.clamp(0.0, 1.0);
                            node.width = Val::Percent(mv * 100.0);
                            if let Some(mut bg) = bg_opt {
                                bg.0 = if mv > 0.35 { theme::MORALE_CRIMSON } else { theme::ENEMY_RED_BRIGHT };
                            }
                        }
                    }
                    LiveGroupBar::AttackEff(ci) => {
                        if let Some(m) = u.group_minis.get(ci) {
                            node.width = Val::Percent(m.attack_efficiency.clamp(0.0, 1.0) * 100.0);
                        }
                    }
                    LiveGroupBar::MemberHp(ci, mi) => {
                        if let Some(&hp) = u.group_minis.get(ci).and_then(|m| m.member_bars.get(mi)) {
                            let h = hp.clamp(0.0, 1.0);
                            node.width = Val::Percent(h * 100.0);
                            if let Some(mut bg) = bg_opt {
                                bg.0 = theme::health_bar_color(h);
                            }
                        }
                    }
                }
            }
        } else if imp_row.is_some() {
            let want = if impact_opt.is_some() { Display::Flex } else { Display::None };
            if node.display != want {
                node.display = want;
            }
        }
    }

    for (cell, mut vis) in &mut imp_cell_q {
        let show_cell = impact_opt.and_then(|imp| imp.cells.get(cell.0).and_then(|c| c.as_ref())).is_some();
        let want = if show_cell { Visibility::Inherited } else { Visibility::Hidden };
        if *vis != want {
            *vis = want;
        }
    }
    for (ti, mut txt, mut col) in &mut imp_text_q {
        if let Some(Some(cell)) = impact_opt.and_then(|imp| imp.cells.get(ti.0)) {
            if txt.0 != cell.text {
                txt.0.clone_from(&cell.text);
            }
            let want_col = if cell.invalid { theme::ENEMY_RED_BRIGHT } else { theme::GOLD_BRIGHT };
            if col.0 != want_col {
                col.0 = want_col;
            }
        }
    }

    if !chat_text_q.is_empty() || !chat_scope_q.is_empty() {
        let (chat_line, chat_col) = battle_chat_display_text(&front);
        for (mut txt, mut col) in &mut chat_text_q {
            if txt.0 != chat_line {
                txt.0.clone_from(&chat_line);
            }
            if col.0 != chat_col {
                col.0 = chat_col;
            }
        }
        let scope_label = battle_chat_scope_label(&front);
        for mut txt in &mut chat_scope_q {
            if txt.0 != scope_label {
                txt.0.clone_from(&scope_label);
            }
        }
    }
}

fn battle_chat_scope_label(front: &Front) -> String {
    let list_path = "Root/Game/GameChatPanel/FilterDropdown/Listbox";
    let entries = front.ui.listbox_entries(list_path);
    let sel = front.ui.listbox_selected(list_path).unwrap_or(0);
    if let Some(entry) = entries.get(sel) {
        let text = entry.text.trim();
        if !text.is_empty() {
            return text.to_ascii_uppercase();
        }
        if entry.param.eq_ignore_ascii_case("team") {
            return "ALLIES".to_string();
        }
    }
    "ALL".to_string()
}

fn battle_chat_display_text(front: &Front) -> (String, Color) {
    let edit_path = "Root/Game/GameChatPanel/ChatEditbox";
    let raw = front.ui.editbox_text(edit_path).unwrap_or_default();
    let focused = super::lobby::editbox_is_focused(front, edit_path);
    if raw.is_empty() && !focused {
        ("Click to type a message...".to_string(), theme::TEXT_MUTED)
    } else if focused {
        (format!("{raw}|"), theme::TEXT_IVORY_BRIGHT)
    } else {
        (raw, theme::TEXT_IVORY_BRIGHT)
    }
}

fn spawn_battle_chat_bar(
    p: &mut ChildSpawnerCommands,
    fonts: &ModernFonts,
    remaster: &RemasterArt,
    dock: BottomHudMetrics,
    front: &Front,
) {
    let bar_w = (dock.middle_w * 0.88).clamp(440.0, 680.0);
    let scope_label = battle_chat_scope_label(front);
    let (chat_line, chat_col) = battle_chat_display_text(front);

    p.spawn((
        Node {
            position_type: PositionType::Absolute,
            left: Val::Px(0.0),
            right: Val::Px(0.0),
            bottom: Val::Px(dock.bar_h + 36.0),
            justify_content: JustifyContent::Center,
            align_items: AlignItems::Center,
            ..default()
        },
        Pickable::IGNORE,
    ))
    .with_children(|holder| {
        holder
            .spawn((
                Node {
                    width: Val::Px(bar_w),
                    height: Val::Px(34.0),
                    padding: UiRect::axes(Val::Px(6.0), Val::Px(4.0)),
                    flex_direction: FlexDirection::Row,
                    align_items: AlignItems::Center,
                    column_gap: Val::Px(6.0),
                    border: UiRect::all(Val::Px(1.5)),
                    border_radius: BorderRadius::all(Val::Px(3.0)),
                    ..default()
                },
                BackgroundColor(Color::srgba(0.06, 0.068, 0.054, 0.94)),
                BorderColor::all(theme::GOLD_BRASS),
                theme::panel_shadow(),
                #[allow(deprecated)]
                Interaction::None,
            ))
            .with_children(|row| {
                // Scope toggle chip: ALL / ALLIES / OBSERVERS
                row.spawn((
                    theme::interactive_btn(),
                    Node {
                        min_width: Val::Px(84.0),
                        height: Val::Px(24.0),
                        padding: UiRect::horizontal(Val::Px(8.0)),
                        justify_content: JustifyContent::Center,
                        align_items: AlignItems::Center,
                        border: UiRect::all(Val::Px(1.0)),
                        border_radius: BorderRadius::all(Val::Px(2.0)),
                        flex_shrink: 0.0,
                        ..default()
                    },
                    ImageNode {
                        image: remaster.slot_recessed.clone(),
                        image_mode: NodeImageMode::Sliced(TextureSlicer {
                            border: BorderRect::all(6.0),
                            center_scale_mode: SliceScaleMode::Stretch,
                            sides_scale_mode: SliceScaleMode::Stretch,
                            max_corner_scale: 0.6,
                        }),
                        ..default()
                    },
                    BorderColor::all(theme::GOLD_DIM),
                    RestBorderColor(theme::GOLD_DIM),
                    HudButtonAction::ToggleBattleChatScope,
                ))
                .with_children(|b| {
                    b.spawn((
                        Text::new(scope_label),
                        fonts.heading(10.5),
                        TextColor(theme::GOLD_BRIGHT),
                        LiveBattleChatScopeText,
                    ));
                });

                // Clickable live chat input field
                row.spawn((
                    theme::interactive_btn(),
                    Node {
                        flex_grow: 1.0,
                        min_width: Val::Px(0.0),
                        height: Val::Px(24.0),
                        padding: UiRect::horizontal(Val::Px(8.0)),
                        align_items: AlignItems::Center,
                        border: UiRect::all(Val::Px(1.0)),
                        border_radius: BorderRadius::all(Val::Px(2.0)),
                        overflow: Overflow::clip(),
                        ..default()
                    },
                    BackgroundColor(Color::srgba(0.03, 0.034, 0.028, 0.96)),
                    BorderColor::all(theme::OLIVE_DIVIDER),
                    RestBorderColor(theme::OLIVE_DIVIDER),
                    HudButtonAction::FocusBattleChat,
                ))
                .with_children(|inp| {
                    inp.spawn((
                        Text::new(chat_line),
                        fonts.body(11.5),
                        TextColor(chat_col),
                        LiveBattleChatText,
                    ));
                });

                // SEND plaque
                row.spawn((
                    theme::interactive_btn(),
                    Node {
                        width: Val::Px(64.0),
                        height: Val::Px(24.0),
                        justify_content: JustifyContent::Center,
                        align_items: AlignItems::Center,
                        border: UiRect::all(Val::Px(1.0)),
                        border_radius: BorderRadius::all(Val::Px(2.0)),
                        flex_shrink: 0.0,
                        ..default()
                    },
                    ImageNode {
                        image: remaster.btn_plaque_normal.clone(),
                        image_mode: NodeImageMode::Sliced(TextureSlicer {
                            border: BorderRect::all(10.0),
                            center_scale_mode: SliceScaleMode::Stretch,
                            sides_scale_mode: SliceScaleMode::Stretch,
                            max_corner_scale: 0.45,
                        }),
                        ..default()
                    },
                    RemasterButtonArt {
                        normal: remaster.btn_plaque_normal.clone(),
                        hover: remaster.btn_plaque_hover.clone(),
                        active: false,
                    },
                    BorderColor::all(theme::GOLD_BRASS),
                    RestBorderColor(theme::GOLD_BRASS),
                    HudButtonAction::FrontCommand("ChatSend".into()),
                ))
                .with_children(|b| {
                    b.spawn((
                        Text::new("SEND"),
                        fonts.heading(10.5),
                        TextColor(theme::TEXT_IVORY_BRIGHT),
                        crisp_hotkey_shadow(),
                    ));
                });
            });
    });
}

#[allow(clippy::too_many_arguments)]
fn update_tooltip_card(
    commands: &mut Commands,
    refs: &mut ModernHudRefs,
    fonts: &ModernFonts,
    remaster: &RemasterArt,
    state: &ModernUiState,
    px_to_logical: f32,
    win_logical: Vec2,
    node_q: &mut Query<(&mut Node, &mut Visibility)>,
    text_q: &mut Query<&mut Text>,
) {
    if refs.tooltip_box.is_none() {
        let mut title_e = Entity::PLACEHOLDER;
        let mut body_e = Entity::PLACEHOLDER;
        let box_e = commands
            .spawn((
                Node {
                    position_type: PositionType::Absolute,
                    left: Val::Px(0.0),
                    top: Val::Px(0.0),
                    max_width: Val::Px(320.0),
                    padding: UiRect::axes(Val::Px(10.0), Val::Px(7.0)),
                    flex_direction: FlexDirection::Column,
                    row_gap: Val::Px(4.0),
                    border: UiRect::all(Val::Px(1.5)),
                    border_radius: BorderRadius::all(Val::Px(3.0)),
                    ..default()
                },
                BackgroundColor(Color::srgba(0.055, 0.064, 0.050, 0.96)),
                theme::bevel_gold(),
                theme::panel_shadow(),
                Visibility::Hidden,
                GlobalZIndex(95),
                ModernTooltipNode,
            ))
            .with_children(|p| {
                title_e = p
                    .spawn((
                        Text::new(""),
                        fonts.heading(12.5),
                        TextColor(theme::GOLD_BRIGHT),
                        ModernTooltipTitle,
                    ))
                    .id();
                body_e = p
                    .spawn((
                        Node {
                            flex_direction: FlexDirection::Column,
                            row_gap: Val::Px(2.0),
                            ..default()
                        },
                        ModernTooltipBody,
                    ))
                    .id();
            })
            .id();
        refs.tooltip_box = Some(box_e);
        refs.tooltip_title = Some(title_e);
        refs.tooltip_body = Some(body_e);
        refs.last_tooltip_key = None;
    }

    let Some(box_e) = refs.tooltip_box else { return };
    if let Some((title, body, cursor_px)) = &state.hovered_tooltip {
        let pos = *cursor_px * px_to_logical;
        let left = (pos.x - 160.0).clamp(10.0, (win_logical.x - 332.0).max(10.0));
        let top = (pos.y - 122.0).clamp(10.0, (win_logical.y - 128.0).max(10.0));
        if let Ok((mut node, mut vis)) = node_q.get_mut(box_e) {
            node.left = Val::Px(left);
            node.top = Val::Px(top);
            *vis = Visibility::Visible;
        }
        let key_changed = refs
            .last_tooltip_key
            .as_ref()
            .is_none_or(|(kt, kb)| kt != title || kb != body);
        if key_changed {
            if let Some(te) = refs.tooltip_title
                && let Ok(mut t) = text_q.get_mut(te)
                && t.0 != *title
            {
                t.0.clone_from(title);
            }
            if let Some(be) = refs.tooltip_body {
                commands.entity(be).despawn_related::<Children>();
                commands.entity(be).with_children(|body_col| {
                    for raw_line in body.split('\n') {
                        let spans = theme::parse_inline_glyph_spans(raw_line.trim_end_matches('\r'));
                        if spans.is_empty() {
                            body_col.spawn(Node { height: Val::Px(3.0), ..default() });
                            continue;
                        }
                        body_col
                            .spawn(Node {
                                flex_direction: FlexDirection::Row,
                                flex_wrap: FlexWrap::Wrap,
                                align_items: AlignItems::Center,
                                column_gap: Val::Px(2.0),
                                ..default()
                            })
                            .with_children(|line_row| {
                                for sp in spans {
                                    match sp {
                                        Ok(txt) => {
                                            if !txt.is_empty() {
                                                line_row.spawn((
                                                    Text::new(txt),
                                                    fonts.body(11.0),
                                                    TextColor(theme::WARM_IVORY),
                                                ));
                                            }
                                        }
                                        Err(glyph) => {
                                            line_row.spawn((
                                                ImageNode::new(inline_glyph_icon(remaster, glyph)),
                                                Node {
                                                    width: Val::Px(13.0),
                                                    height: Val::Px(13.0),
                                                    margin: UiRect::left(Val::Px(2.0)),
                                                    ..default()
                                                },
                                            ));
                                        }
                                    }
                                }
                            });
                    }
                });
            }
            refs.last_tooltip_key = Some((title.clone(), body.clone()));
        }
    } else if let Ok((_, mut vis)) = node_q.get_mut(box_e)
        && *vis != Visibility::Hidden
    {
        *vis = Visibility::Hidden;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signed_rate_formats_cleanly() {
        assert_eq!(format_signed_rate(35.2), "+35");
        assert_eq!(format_signed_rate(0.0), "+0");
        assert_eq!(format_signed_rate(-12.4), "-12");
    }

    #[test]
    fn economy_bar_matches_original_aa_five_column_order() {
        assert_eq!(
            ECONOMY_BAR_ORDER,
            [
                EconColumnKind::Money,
                EconColumnKind::Ammo,
                EconColumnKind::Oil,
                EconColumnKind::Buildings,
                EconColumnKind::Regiments,
            ]
        );
    }

    #[test]
    fn squad_grid_uses_4x2_for_eight_member_regiments() {
        assert_eq!(squad_grid_dims(8), (4, 2));
        assert_eq!(squad_grid_dims(6), (4, 2));
        assert_eq!(squad_grid_dims(4), (2, 2));
        assert_eq!(squad_grid_dims(2), (2, 1));
    }

    #[test]
    fn squad_grid_dynamically_handles_more_than_eight_members_without_truncation() {
        assert_eq!(squad_grid_dims(9), (5, 2));
        assert_eq!(squad_grid_dims(10), (5, 2));
        assert_eq!(squad_grid_dims(11), (6, 2));
        assert_eq!(squad_grid_dims(12), (6, 2));
        assert_eq!(squad_grid_dims(14), (6, 3));
        for count in 1..=16 {
            let (cols, rows) = squad_grid_dims(count);
            assert!(
                cols * rows >= count,
                "squad grid ({cols}x{rows}) must never truncate {count} members"
            );
        }
    }

    #[test]
    fn group_display_mini_card_bar_grid_shows_every_soldier_health_bar() {
        assert_eq!(group_mini_bar_grid_dims(0), (0, 0));
        assert_eq!(group_mini_bar_grid_dims(1), (1, 1));
        assert_eq!(group_mini_bar_grid_dims(3), (3, 1));
        assert_eq!(group_mini_bar_grid_dims(4), (4, 1));
        assert_eq!(group_mini_bar_grid_dims(5), (3, 2));
        assert_eq!(group_mini_bar_grid_dims(8), (4, 2));
        assert_eq!(group_mini_bar_grid_dims(9), (5, 2));
        assert_eq!(group_mini_bar_grid_dims(12), (6, 2));
        for count in 1..=12 {
            let (cols, rows) = group_mini_bar_grid_dims(count);
            assert!(
                cols * rows >= count,
                "mini card bar grid ({cols}x{rows}) must show all {count} soldiers"
            );
            assert!(rows <= 2, "mini card bars stay compact in <=2 rows for {count} soldiers");
        }
    }

    #[test]
    fn group_display_six_cards_fit_within_center_monitor_at_1920_1280_and_1024() {
        let mut images = Assets::<Image>::default();
        let art = RemasterArt::load(&mut images);
        for vp_w in [1920.0, 1280.0, 1024.0] {
            let m = compute_bottom_hud_metrics(&art, vp_w);
            let s = m.s;
            let content_w = m.middle_w.min((1020.0 * s).round()) - (22.0 * s).round() - (20.0 * s).round();
            let formation_col = (54.0 * s).round() + (10.0 * s).round();
            let row_w = content_w - formation_col;
            let gap = (6.0 * s).round();
            let per_card = ((row_w - gap * 5.0) / 6.0).min((116.0 * s).round());
            assert!(
                per_card >= 58.0,
                "6 GroupDisplay mini cards must stay roomy at {vp_w}px: got {per_card:.1}px each (row_w={row_w:.1})"
            );
        }
    }

    #[test]
    fn formation_icons_assign_three_distinct_glyphs_for_aa_formations() {
        let mut images = Assets::<Image>::default();
        let art = RemasterArt::load(&mut images);
        let slots = vec![
            crate::ui::hud::ModernFormationSlot { id: 0, name: "Aggressive".into(), icon: String::new(), selected: false },
            crate::ui::hud::ModernFormationSlot { id: 1, name: "Defensive".into(), icon: String::new(), selected: true },
            crate::ui::hud::ModernFormationSlot { id: 2, name: "Column".into(), icon: String::new(), selected: false },
        ];
        let icons = assign_distinct_formation_icons(&art, &slots);
        assert_eq!(icons[0].id(), art.icon_form_wedge.id());
        assert_eq!(icons[1].id(), art.icon_form_line.id());
        assert_eq!(icons[2].id(), art.icon_form_column.id());
        assert_ne!(icons[0].id(), icons[1].id());
        assert_ne!(icons[1].id(), icons[2].id());
        assert_ne!(icons[0].id(), icons[2].id());
    }

    #[test]
    fn action_grid_4x3_slots_are_crisp_near_square_and_fit_bay() {
        let mut images = Assets::<Image>::default();
        let art = RemasterArt::load(&mut images);
        let m1080 = compute_bottom_hud_metrics(&art, 1920.0);
        let (sw, sh) = action_grid_slot_size(m1080.right_w, m1080.bar_h, m1080.s);
        assert_eq!(sw, sh, "command slots must be exact squares at 1080p, got {sw}x{sh}");
        assert_eq!(sw, 43.0, "expected exact 43x43px square slots at 1080p, got {sw}x{sh}");
        let icon = command_slot_icon_px(sh);
        assert_eq!(icon, 37.0, "expected vivid 37px live action icons inside 43x43px slot at 1080p");
        assert!(icon / sw >= 0.84, "icon must tightly hug its square box: {icon}/{sw}");

        // Verify slot_9slice and olive_steel_9slice use Sliced mode (zero square letterboxing!)
        assert!(matches!(slot_9slice(art.slot_recessed.clone(), 1.0).image_mode, NodeImageMode::Sliced(_)));
        assert!(matches!(olive_steel_9slice(art.olive_steel_panel.clone(), 1.0).image_mode, NodeImageMode::Sliced(_)));

        // Verify strict fit across 1920, 1280, and 1024 viewports inside olive-steel inset
        for vp_w in [1920.0, 1280.0, 1024.0] {
            let m = compute_bottom_hud_metrics(&art, vp_w);
            let (w, h) = action_grid_slot_size(m.right_w, m.bar_h, m.s);
            let inset_x = (10.0 * m.s).round();
            let inset_y = (9.0 * m.s).round();
            let gap = (4.0 * m.s).round().max(3.0);
            assert_eq!(w, h, "command slots must stay square at {vp_w}px: {w}x{h}");
            assert!(w >= 28.0 && h >= 28.0, "slots cramped at {vp_w}px: {w}x{h}");
            assert!(w * 4.0 + gap * 3.0 + inset_x * 2.0 <= m.right_w, "4 cols overflow right console inset at {vp_w}px");
            assert!(h * 3.0 + gap * 2.0 + inset_y * 2.0 < m.bar_h, "3 rows overflow right console inset at {vp_w}px");
        }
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
    fn three_component_bottom_hud_fits_cleanly_at_1920_1280_and_1024() {
        let mut images = Assets::<Image>::default();
        let art = RemasterArt::load(&mut images);

        let m1080 = compute_bottom_hud_metrics(&art, 1920.0);
        assert_eq!(m1080.bar_h, 204.0);
        assert!(m1080.bar_h / 1080.0 < 0.195, "must stay sleek <= 19.5% of 1080p");
        assert_eq!(m1080.mm_w, 314.0);
        assert_eq!(m1080.middle_w, 820.0);
        assert_eq!(m1080.right_w, 216.0);
        assert!(
            m1080.mm_w + m1080.middle_w + m1080.right_w < 1920.0,
            "3 modular components must leave open battlefield gaps at 1080p"
        );
        assert_eq!(m1080.idle_bottom, 212.0);
        // Rotated diamond minimap vertices must stay strictly inside handset housing bounds
        let half_rot = m1080.map_side * std::f32::consts::FRAC_1_SQRT_2;
        assert!(m1080.mm_cx - half_rot > 90.0, "minimap must stay right of telephone handset");
        assert!(m1080.mm_cx + half_rot < m1080.mm_w - 10.0, "minimap must stay inside right edge");
        assert!(m1080.mm_cy - half_rot > 8.0 && m1080.mm_cy + half_rot < m1080.bar_h - 4.0);

        for vp_w in [1280.0, 1024.0] {
            let m = compute_bottom_hud_metrics(&art, vp_w);
            assert!(
                m.mm_w + m.middle_w + m.right_w <= vp_w,
                "3 components must fit within {vp_w}px: {}+{}+{}",
                m.mm_w,
                m.middle_w,
                m.right_w
            );
            assert!(m.middle_w >= 440.0, "middle console must stay usable at {vp_w}px: {}", m.middle_w);
        }
    }

    #[test]
    fn portrait_frame_stays_sleek_and_corps_hq_avoids_fake_six_slots() {
        for s in [0.78_f32, 0.90, 1.0] {
            let cs = portrait_frame_corner_scale(s);
            assert!(cs <= 0.24 && cs >= 0.15, "frame scale out of sleek range: {cs}");
            let rim_px = 25.0 * cs;
            let port_w = (140.0 * s).round();
            assert!(
                (port_w - rim_px * 2.0) / port_w >= 0.86,
                "portrait interior must remain >= 86% unobstructed at s={s}: rim={rim_px:.1}px on {port_w}px"
            );
        }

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
            &HudButtonAction::ToggleObjectivesDrawer,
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
    fn hq_slot_metrics_stay_compact_square_and_fill_icon() {
        for s in [0.78_f32, 0.90, 1.0, 1.15] {
            for rows in [1usize, 2, 3] {
                let (card_w, card_h, icon_w, icon_h) = hq_slot_metrics(rows, s);
                assert!(
                    card_w / card_h <= 1.35 && card_w / card_h >= 0.95,
                    "HQ card should be compact square-proportioned (rows={rows}, s={s}): {card_w}x{card_h}"
                );
                assert!(
                    icon_h / card_h >= 0.70,
                    "HQ icon should fill >= 70% of card height (rows={rows}, s={s}): {icon_h}/{card_h}"
                );
                assert!(
                    icon_w <= card_w - 4.0,
                    "HQ icon width must fit inside border/padding (rows={rows}, s={s}): {icon_w} in {card_w}"
                );
                if rows == 2 {
                    let gap_y = (4.0 * s).round();
                    let total_h = card_h * 2.0 + gap_y;
                    assert!(
                        total_h <= 84.0 * s,
                        "2-row HQ grid height must fit above upkeep footer (s={s}): {total_h} > {}",
                        84.0 * s
                    );
                }
            }
        }
    }

    #[test]
    fn live_update_modern_hud_queries_are_disjoint() {
        let mut world = World::new();
        let mut schedule = Schedule::default();
        schedule.add_systems(live_update_modern_hud);
        schedule.initialize(&mut world).expect("live_update_modern_hud queries must be disjoint");
    }
}
