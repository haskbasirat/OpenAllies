//! The original game interface over the battle (`KKC_UIGame`, aa-ui
//! `hud::Hud`): economy bar, object display, action buttons, minimap,
//! message log, game time, game menu.
//!
//! aa-ui builds and lays out every widget from the original TGI data; this
//! module is the `HudWorld` the native world implements, filled from the
//! aa-play battle (behaviour-faithful mapping, see each method), and the
//! action-button pages:
//! * the buttons of a selection are the original actor commands
//!   (Data/Game/actor_commands*.tgi: IDS, icon, preferred_position) that
//!   the aa-play world can carry out;
//! * a building that recruits shows `recruit` (slot 0); pressing it opens
//!   the recruit page: one button per recruitable organization (its
//!   RegimentButtons icon), greyed while a required structure or property
//!   is missing, with a "Requires" tooltip row (`0x5F7350`, `0x63BDF0`),
//!   and `structure_cancel_queued`'s IconCancel in the last slot to go
//!   back (07-recruit.png);
//! * own regiments: move, kill, retreat (Run), stop, guard, explore and, for
//!   one regiment that attaches to HQs, hq_attach / hq_detach (the
//!   05-regiment layout), plus the formation buttons of the unit panel
//!   (`FormationChange <id>`, `0x629AB0`, Organizations/Formations icons);
//! * the members' abilities add kill, bombard and repair (`0x530510`: an
//!   organization's command mask is the OR of its members'), builders
//!   with a mover construct (its page lists the builders' structures);
//! * an airfield adds air_attack / air_recon (its denizen's AirAttackCost /
//!   AirReconCost); a research structure research (its page: `0x5F77B0`);
//! * own structures: recruit, CommandAll (ActionButtonInfo index 4, an HQ:
//!   select its attached regiments, `0x60CCD0`), set_rally_point, pack /
//!   unpack, sell (SellFactor of the cost in the tooltip, `0x5F6860`;
//!   disabled under siege) (the 06-corps layout);
//! * every button carries its command's name and tooltip for the tooltip
//!   (`0x5F6860`: name in TextFontIDSToolTipName, then the tooltip).
use crate::session::Battle;
use aa_play::{DefClass, Unit, World};
use aa_ui::hud::{
    BarMaxima, CompanyInfo, HqSlot, Hud, HudAction, HudEconomy, HudImpact, HudResource, HudSelection, HudWorld, LayoutSlot, OwnerInfo,
    UnitIcon,
};
use aa_ui::ui::Ui;
use aa_ui::widget::{Widget, WidgetClass as C};
use bevy::prelude::*;

mod connection;
mod chat;

/// What the HUD asks the battle side to do (consumed by `input.rs`).
#[derive(Clone, Debug, PartialEq)]
pub enum GameAction {
    /// A mini's portrait (`DisplayObjectSelect <gtid> 0`, `0x6277E0`): that object alone.
    SelectThing(u32),
    /// A mini's button: an order for one thing, without selecting it (`0x612A70` with
    /// its `<gtid>`).
    OrderFor { gtid: u32, order: aa_play::orders::ActorOrder },
    TargetFor { gtid: u32, order: TargetOrder },
    /// `stop` for the selection.
    Stop,
    /// `recruit`: queue an organization at a building.
    Recruit { building: aa_play::ActorId, def: aa_play::DefId },
    /// A research page item (`PropertyDataSelectCommand`): research the
    /// building definition's research entry `index`.
    Research { building: aa_play::ActorId, index: usize },
    /// `pack`: a building back into its truck.
    Pack { building: aa_play::ActorId },
    /// `sell` (0x14).
    Sell { building: aa_play::ActorId },
    /// `hq_detach` (0x20) of the selected regiment.
    Detach { org: aa_play::OrgId },
    /// A formation button (`FormationChange <id>`): index into the layout
    /// formations, for the selected own regiments.
    SetFormation(usize),
    /// `CommandAll` (`0x60CCD0`): select every regiment attached to the HQ.
    CommandAll { building: aa_play::ActorId },
    /// `disband` (10) of the selection.
    Disband,
    /// An actor order with no target (`crate::orders`): rout, hq_attach.
    Order(aa_play::orders::ActorOrder),
    /// An idle button / F5-F6 (`CycleSelection 1` idle builder, `2` idle
    /// detached organization): select the next one and centre on it.
    CycleIdle(u32),
    /// Tab and Shift-Tab cycle the selection context, independent of idle units.
    CycleContext { backward: bool },
    /// Arm a targeted order: the next left click picks its target.
    Target(TargetOrder),
    /// ActorCommandCancel: drop the armed order (and its placement).
    CancelTarget,
    /// Minimap press/drag: jump the camera to (u, v) of the map.
    MinimapJump(f32, f32),
    /// Minimap right-click: issue default point/rally order at (u, v) of the map.
    MinimapOrder(f32, f32),
    /// Jump camera directly to a native world point (e.g. MessageLogAction click).
    LookAt(Vec2),
    /// Select control group `0..10` (clickable `GroupFloater` slot).
    SelectGroup(usize),
    /// Save the selected local units in a control group.
    SaveGroup(usize),
    /// Center camera on the currently selected unit(s) (`PortraitButton` click).
    CenterOnSelection,
    /// Cycle camera across recent located message-log events (`Space`).
    CycleMessageLog,
    TogglePause,
    /// The game menu pauses a single-player game while open.
    SetPaused(bool),
    /// The options dialog's game speed (GVar GameSpeed: 2^v).
    SetSpeed(f32),
    /// The options dialog's camera zoom (camera 0x7005F0).
    CameraZoom(f32),
    SpeedUp,
    SpeedDown,
    /// A +SELF general ability used at once (ui/abilities.rs, combat owner).
    UseAbility(usize),
    /// A recruit queue button (the structure's queue panel or an HQ slot
    /// holding a queued organization): cancel that queue entry.
    CancelRecruit { building: aa_play::ActorId, index: usize },
    /// `SelectObservingKingdom` (`0x5F4780` -> `0x5C0E90`): the observer's
    /// view kingdom.
    ObserveKingdom(Option<aa_play::KingdomId>),
}

#[derive(Clone, Debug, PartialEq)]
pub enum TargetOrder {
    TeamFlare(aa_netcode::lan::flare::Kind),
    /// `kill`: attack the clicked enemy.
    Attack,
    /// Truck `unpack`: deploy at the clicked ground point.
    Deploy(aa_play::ActorId),
    /// `move` (5): move to the clicked point.
    Move,
    /// `retreat` (7, "Run"): move ignoring enemies.
    Run,
    /// `guard` (2): guard the clicked object or area.
    Guard,
    /// `explore` (9): explore the clicked area.
    Explore,
    /// `set_rally_point` (0x10) of a building.
    Rally(aa_play::ActorId),
    /// `recruit_location` (0x11): a deployment menu's item, by transport to the clicked ground.
    RecruitAt(aa_play::ActorId, aa_play::DefId),
    /// A general ability's targeting state (`UseFactionAbility %i`,
    /// ui/abilities.rs, combat owner).
    Ability(usize),
    /// `bombard` (1): bombard the clicked actor or location.
    Bombard,
    /// `repair` (3): repair the clicked friendly actor.
    Repair,
    /// A construct page item (`construct` 4): build that structure at the
    /// clicked location.
    Construct(aa_play::DefId),
    /// An airfield's `air_attack` (0x19) / `air_recon` (0x1A) at the
    /// clicked location.
    AirAttack(aa_play::ActorId),
    AirRecon(aa_play::ActorId),
}

/// Snapshot of one live action button in the 4×3 tactical command grid for the Modern HUD.
#[derive(Clone, Debug, PartialEq)]
pub struct ModernActionSlot {
    pub slot: usize,
    pub texture: String,
    pub command: String,
    pub enabled: bool,
    pub selected: bool,
    pub name: String,
    pub tooltip: String,
    pub hotkey: String,
}

/// Snapshot of one formation toggle for the selected regiment(s) in the Modern HUD.
#[derive(Clone, Debug, PartialEq)]
pub struct ModernFormationSlot {
    pub id: usize,
    pub name: String,
    /// What it gives and what it costs, as the original's tip has it.
    pub tip: String,
    pub icon: String,
    pub selected: bool,
}

/// Snapshot of one squad-member slot inside a selected regiment for the Modern HUD.
#[derive(Clone, Debug, PartialEq)]
pub struct ModernUnitSlot {
    pub texture: Option<String>,
    pub name: String,
    pub health_frac: f32,
    pub replenishing: bool,
}

/// Snapshot of one attached regiment or queued production entry on a selected HQ/building.
#[derive(Clone, Debug, PartialEq)]
pub struct ModernHqEntry {
    pub texture: Option<String>,
    pub banner_org: Option<u32>,
    pub health_frac: f32,
    pub morale_frac: f32,
    pub progress: Option<f32>,
    pub command: Option<String>,
    pub tooltip: String,
}

/// Snapshot of one selected unit mini-card inside a multi-unit `GroupDisplay` for the Modern HUD.
#[derive(Clone, Debug, PartialEq)]
pub struct ModernGroupMini {
    pub gtid: u32,
    pub name: String,
    pub org_id: Option<u32>,
    pub icon: Option<String>,
    pub primary_health: Option<f32>,
    pub morale: f32,
    pub attack_efficiency: f32,
    pub member_bars: Vec<f32>,
    pub retreat_cmd: Option<String>,
}

/// Snapshot of one queued production/research item on a selected building.
#[derive(Clone, Debug, PartialEq)]
pub struct ModernQueueItem {
    pub texture: Option<String>,
    pub name: String,
    pub progress: f32,
    pub command: Option<String>,
}

/// Snapshot of one compact combat stat badge (attack weapon or armor shield).
#[derive(Clone, Debug, PartialEq)]
pub struct ModernStatBadge {
    pub icon: String,
    pub value: i32,
    pub tooltip: String,
}

/// One projected column in the hover Resource Preview Bar (`[Money, Ammo, Oil, Buildings, Regiments]`).
#[derive(Clone, Debug, PartialEq, Default)]
pub struct ModernImpactCell {
    pub text: String,
    pub invalid: bool,
}

/// Live hover economy impact preview mirroring Legacy's sliding `EconomicImpact` bar.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct ModernEconomyImpact {
    pub cells: [Option<ModernImpactCell>; 5],
}

/// Read-only snapshot of the active selection's unit console metadata for the Modern HUD.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct ModernUnitSnapshot {
    pub name: String,
    pub owner_name: String,
    pub owner_color: [f32; 3],
    pub health_frac: f32,
    pub morale_frac: f32,
    pub morale_max: f32,
    pub supply_frac: Option<f32>,
    pub state_label: String,
    pub properties: Vec<String>,
    pub economy: Vec<f32>,
    pub slots: Vec<ModernUnitSlot>,
    pub hq_entries: Vec<Option<ModernHqEntry>>,
    pub queue_items: Vec<ModernQueueItem>,
    pub queue_has_more: bool,
    pub attack_stats: Vec<ModernStatBadge>,
    pub defense_stat: Option<ModernStatBadge>,
    pub is_group: bool,
    pub group_count: usize,
    pub group_minis: Vec<ModernGroupMini>,
}

/// HUD output for the battle input this frame.
#[derive(Resource, Default)]
pub struct GameInput {
    pub actions: Vec<GameAction>,
    /// Keys the UI did not take (the in-game hotkeys).
    pub keys: Vec<KeyCode>,
}

/// One original actor command (Data/Game/actor_commands*.tgi).
#[derive(Clone, Debug)]
struct ActorCommand {
    ids: String,
    icon: String,
    position: i32,
    /// `name` and `tooltip` string keys.
    name: String,
    tooltip: String,
}

/// One Organizations/Formations formation: name key and icon (Data path).
#[derive(Clone, Debug)]
struct FormationInfo {
    name: String,
    icon: String,
    /// The formation's property icon (shown in the unit panel).
    property_icon: Option<String>,
    aggressive: bool,
    /// What its property changes.
    modifiers: Vec<aa_play::data::Modifier>,
}

/// Team commands (Data/Game/team_commands.tgi) for the team page.
#[derive(Clone, Debug)]
struct TeamCommand {
    id: String,
    icon: String,
    position: i32,
    name: String,
    tooltip: String,
}

impl TeamCommand {
    fn flare(&self) -> Option<aa_netcode::lan::flare::Kind> {
        use aa_netcode::lan::flare::Kind;
        match self.id.as_str() {
            "team_attack" => Some(Kind::Attack),
            "team_defend" => Some(Kind::Defend),
            "team_explore" => Some(Kind::Explore),
            "team_build" => Some(Kind::Build),
            _ => None,
        }
    }
}

/// An ActionButtonInfo of UI/Game/action_buttons.tgi (CommandAll...).
#[derive(Clone, Debug, Default)]
struct ButtonInfo {
    name: String,
    tooltip: String,
    index: i32,
    texture: String,
}

#[derive(Clone, Debug, PartialEq)]
enum ActionPage {
    Main,
    Recruit(aa_play::ActorId),
    /// `recruit_location` (`0x5F7350`, flag 0x800000): what comes by transport.
    RecruitLocation(aa_play::ActorId),
    /// `research` (`0x5F77B0`): the structure's research items.
    Research(aa_play::ActorId),
    /// `construct` (`0x5F7350`, flag 0x40000): the structures the selected
    /// builders can build (actor +0x108, `0x4D4CF0`).
    Construct,
    /// GoToTeamCommands (ActionButtonInfo index 8): the team commands.
    Team,
}

/// A Property's research button data (PropertyData +0x30
/// action_button_icon, +0x18 description) and each of its modifiers'
/// `repair` field (modifier +0x14 bit 0, in source order).
#[derive(Clone, Debug, Default)]
struct ResearchArt {
    icon: String,
    description: String,
    repair: Vec<bool>,
}

/// The observer buttons of the action panel (ActionButtonInfo
/// SelectObservingKingdomDefault, SelectObservingKingdom,
/// SelectObservingKingdomPage, `0x5F60D0`; the three go through `0x5F6FE0`).
#[derive(Clone, Debug, Default)]
struct ObserverButtons {
    kingdom: ButtonInfo,
    no_kingdom: ButtonInfo,
    page: ButtonInfo,
}

/// The kingdoms the observer panel shows from `page`, in slot order, and the
/// list position the page arrow continues at (`0x5F7E50`: up to 10 binoculars).
fn observer_kingdoms(w: &World, page: usize) -> (Vec<aa_play::KingdomId>, Option<usize>) {
    let mut shown = Vec::new();
    for (i, k) in w.kingdoms.iter().filter(|k| !k.independent).enumerate() {
        if i < page {
            continue;
        }
        if shown.len() > 9 {
            return (shown, Some(i));
        }
        shown.push(k.id);
    }
    (shown, None)
}

/// Changes that can affect the HUD between fixed simulation updates. Selection
/// and control groups are compared separately to avoid cloning their vectors.
#[derive(PartialEq)]
struct HudInputs {
    tick: u64,
    actors: usize,
    local: aa_play::KingdomId,
    observer: bool,
    observer_page: usize,
    page: ActionPage,
    hover: Option<usize>,
    placing: Option<(aa_play::DefId, bool)>,
    armed: Option<TargetOrder>,
    tint: Option<[f32; 3]>,
    ally: bool,
    groups_open: bool,
    abilities_open: bool,
    show_time: bool,
    camera_info: bool,
}

pub struct GameHud {
    /// The commands run this frame for the script listeners (5C44D0,
    /// ui/objectives.rs reads them).
    pub heard: Vec<String>,
    hud: Hud,
    inputs: Option<HudInputs>,
    refreshed_ms: u64,
    message_state: Option<(u64, usize, aa_play::KingdomId, u32)>,
    /// The current battle's localization. New skins and film overlays rebuild
    /// the game interface before reaching this cache.
    strings: aa_ui::resources::StringTable,
    resources: Vec<HudResource>,
    commands: Vec<ActorCommand>,
    formations: std::collections::HashMap<String, FormationInfo>,
    command_all: ButtonInfo,
    team_go: ButtonInfo,
    team_cancel: ButtonInfo,
    /// ActionButtonInfo ActorCommandCancel (action panel +0xCC): the only
    /// button while a construct item is being placed (`0x5F85A0`).
    command_cancel: ButtonInfo,
    team_commands: Vec<TeamCommand>,
    property_icons: std::collections::HashMap<String, String>,
    research_art: std::collections::HashMap<String, ResearchArt>,
    /// The command of the action button under the pointer (the economic
    /// impact preview of 0x602640).
    hovered: Option<usize>,
    /// The structure the placement mode is placing and whether it is a
    /// construct item (its impact is previewed: Unpack `0x603A00` ->
    /// `0x603620` -> `0x602640`, a construct item `0x603B50` -> `0x603A00`).
    placing: Option<(aa_play::DefId, bool)>,
    /// Verification aid (script step tint_actions): every action button
    /// drawn tinted.
    pub debug_tint: Option<[f32; 3]>,
    /// Only the hovered action needs its requirements and price formatted.
    slot_tip: Option<(String, String)>,
    formation_tips: Vec<(String, String)>,
    page: ActionPage,
    /// A submenu belongs to the selection that opened it.
    page_selection: Vec<Unit>,
    /// Action slot commands of the current page (slot -> command string).
    slot_commands: Vec<Option<String>>,
    /// Control groups mirrored from `input::Selecting` for `GroupFloater` icons.
    groups: Vec<Vec<Unit>>,
    /// Currently armed targeted order mirrored from `input::Selecting` for active highlight.
    pub armed: Option<TargetOrder>,
    /// Last selected HQ building (used by `BannerButton` `"CommandAll"`).
    last_hq: Option<aa_play::ActorId>,
    /// Current wall-clock ms (for 1000 ms `DisplayPause` blink).
    pub now_ms: u64,
    menu_open: bool,
    dialogs: BattleDialogs,
    connections: connection::Status,
    pub(super) chat: chat::Chat,
    pub(super) battle_files_enabled: bool,
    game_over: bool,
    /// Economy notices already announced (books.notices accumulates).
    seen_notices: usize,
    /// The game speed of the last frame (the change message).
    last_speed: Option<f32>,
    /// The owned displays (F1 objectives, F2 technology, F3 message log,
    /// F4 politics).
    panels: super::panels::Panels,
    /// The session's StartingExperience world rule (the faction's
    /// experience at time 0).
    pub starting_experience: f32,
    /// Actor names (cities) and kingdom display names.
    pub names: super::names::Names,
    /// The owners of the capturable actors last frame (who lost a capture).
    owned_before: std::collections::HashMap<aa_play::ActorId, aa_play::KingdomId>,
    /// Damaged non-constructing local buildings (fires `building_repair_complete` on reaching 100%).
    damaged_buildings: std::collections::HashSet<aa_play::ActorId>,
    /// The local general's abilities and their tooltips this frame
    /// (ui/abilities.rs, combat owner).
    abilities: Vec<aa_play::special_ops::AbilityView>,
    ability_tips: Vec<(String, String)>,
    /// Game events (message, sound, minimap ping; ui/game_events.rs).
    pub events: super::game_events::GameEvents,
    observer_buttons: ObserverButtons,
    /// The local player has no kingdom (the keys 0..9, q, w of the observer).
    observing: bool,
    /// Session+0xE4 == 4.
    in_film: bool,
    /// Action panel +0x1D4: the kingdom list position the page starts at.
    observer_page: usize,
    /// Action panel +0x1B8: the kingdoms of the buttons shown.
    observer_list: Vec<aa_play::KingdomId>,
    /// The hotkey table (start script and the `HotkeyConfiguration`
    /// file, aa_ui::hotkeys) and the configuration it holds.
    hotkeys: aa_ui::hotkeys::HotkeyTable,
    hotkey_configuration: String,
    /// The modifier flags of this frame's keys (alt 0x10, shift 0x20,
    /// ctrl 0x40).
    key_modifiers: u32,
    /// When true, WASD camera panning owns unmodified W/A/S/D keys so
    /// panning never fires Attack (A), Stop (S), or other unmodified WASD hotkeys.
    wasd_pan_active: bool,
    /// Each action slot's command as the original's button carries it
    /// (0x5F5710 compares a VERIFY hotkey's command with it), for the
    /// shown, enabled buttons.
    slot_native: Vec<Option<String>>,
    /// Each action slot holds a shown, enabled button (0x5EFAB0).
    slot_enabled: Vec<bool>,
    /// The formation buttons shown: `CompanyFormationButtons` or
    /// `GroupFormationButtons`.
    formation_widget: Option<&'static str>,
    /// Live 12-slot tactical command grid snapshot for the Modern HUD.
    pub modern_actions: Vec<Option<ModernActionSlot>>,
    /// Live formation options for the currently selected regiment(s).
    pub modern_formations: Vec<ModernFormationSlot>,
    /// Live read-only unit console snapshot for the current selection.
    pub modern_unit: Option<ModernUnitSnapshot>,
    /// Live projected economy impact row while hovering a build/deploy command or placing.
    pub modern_impact: Option<ModernEconomyImpact>,
    /// Active command sub-page title (`ORDERS`, `RECRUIT`, `DEPLOY`, `RESEARCH`, `CONSTRUCT`, `TEAM`).
    pub modern_page_label: &'static str,
}

const RESOURCE_KINDS: [(&str, u8); 3] = [("PurchaseResource", 0), ("UpkeepResource", 1), ("LimitedConsumedResource", 2)];

/// The resource registry in declaration order (Data/Game/resources.tgi,
/// `[0xB36530]+0x34`).
pub(crate) fn load_resources(ui: &mut Ui) -> Vec<HudResource> {
    let mut rows: Vec<(String, u8, String, Option<String>, Vec<(String, f32)>)> = Vec::new();
    for n in super::datafile::load(&ui.store.root, "Game/resources.tgi").iter().filter(|c| c.name.eq_ignore_ascii_case("Resource")) {
        let kind = RESOURCE_KINDS.iter().find(|(t, _)| n.template().is_some_and(|x| x.eq_ignore_ascii_case(t))).map(|(_, k)| *k);
        let Some(kind) = kind else { continue };
        let ids = n.get("IDS").unwrap_or_default().to_string();
        let icon = n.get("icon").unwrap_or_default().to_string();
        let limited = n.get("limited_by").filter(|s| !s.is_empty()).map(str::to_string);
        let cost = n
            .child("PurchaseCost")
            .map(|c| c.fields.iter().filter_map(|(k, v)| Some((k.clone(), v.trim().parse::<f32>().ok()?))).collect())
            .unwrap_or_default();
        rows.push((ids, kind, icon, limited, cost));
    }
    if rows.is_empty() {
        warn!("HUD: Game/resources.tgi gave no resources");
    }
    let ids: Vec<String> = rows.iter().map(|r| r.0.clone()).collect();
    rows.iter()
        .map(|(id, kind, icon, limited, cost)| HudResource {
            ids: id.clone(),
            kind: *kind,
            icon: icon.clone(),
            limited_by: limited.as_ref().and_then(|l| ids.iter().position(|x| x.eq_ignore_ascii_case(l))),
            limit_provider: rows.iter().any(|r| r.3.as_ref().is_some_and(|l| l.eq_ignore_ascii_case(id))),
            purchase_cost: ids.iter().map(|x| cost.iter().find(|(k, _)| k.eq_ignore_ascii_case(x)).map(|c| c.1).unwrap_or(0.0)).collect(),
        })
        .collect()
}

fn load_commands(ui: &mut Ui) -> Vec<ActorCommand> {
    let mut out = Vec::new();
    let mut files = vec!["Game/actor_commands.tgi".to_string(), "Game/actor_commands_aa.tgi".to_string()];
    files.extend(
        ui.store
            .root
            .list_dir("Game/ActorCommands")
            .into_iter()
            .filter(|f| f.to_ascii_lowercase().ends_with(".tgi"))
            .map(|f| if f.contains('/') { f } else { format!("Game/ActorCommands/{f}") }),
    );
    for f in files {
        for n in super::datafile::load(&ui.store.root, &f).iter().filter(|c| c.name.eq_ignore_ascii_case("ActorCommand")) {
            let ids = n.get("IDS").unwrap_or_default().to_string();
            if ids.is_empty() || out.iter().any(|c: &ActorCommand| c.ids == ids) {
                continue;
            }
            out.push(ActorCommand {
                ids,
                icon: n.get("icon").unwrap_or_default().to_string(),
                position: n.int("preferred_position").unwrap_or(-1),
                name: n.get("name").unwrap_or_default().trim_matches('"').to_string(),
                tooltip: n.get("tooltip").unwrap_or_default().trim_matches('"').to_string(),
            });
        }
    }
    if out.is_empty() {
        warn!("HUD: no actor commands read from Data/Game/actor_commands*.tgi");
    }
    out
}

/// Organizations/Formations/*.tgi: IDS (lower case) -> name and icon (the
/// icon path is relative to the formation file's folder).
fn load_formations(ui: &mut Ui) -> std::collections::HashMap<String, FormationInfo> {
    let mut out = std::collections::HashMap::new();
    for f in ui.store.root.list_dir("Organizations/Formations").into_iter().filter(|f| f.to_ascii_lowercase().ends_with(".tgi")) {
        for n in super::datafile::load(&ui.store.root, &format!("Organizations/Formations/{f}")).iter().filter(|n| n.name.eq_ignore_ascii_case("Formation")) {
            let Some(ids) = n.get("IDS") else { continue };
            let icon = n.get("icon").unwrap_or_default().trim_matches('"').to_string();
            let icon = if icon.starts_with('/') || icon.eq_ignore_ascii_case("null") { icon } else { format!("/Organizations/Formations/{icon}") };
            let property_icon = n
                .children_named("Property")
                .into_iter()
                .find_map(|p| p.get("icon").map(|s| s.trim_matches('"').to_string()))
                .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("null"));
            let modifiers = n.children_named("Property").into_iter().flat_map(|p| p.children_named("Modifier")).filter_map(formation_modifier).collect();
            out.insert(ids.to_ascii_lowercase(), FormationInfo {
                name: n.get("name").unwrap_or_default().trim_matches('"').to_string(),
                icon,
                property_icon,
                aggressive: n.get("aggressive").is_some_and(|v| v.trim().eq_ignore_ascii_case("true")),
                modifiers,
            });
        }
    }
    out
}

/// A formation's `[Modifier template=AddModifier / MultiplyModifier]`.
fn formation_modifier(n: &super::datafile::Node) -> Option<aa_play::data::Modifier> {
    let template = n.attrs.iter().find(|(k, _)| k.eq_ignore_ascii_case("template"))?.1.to_ascii_uppercase();
    Some(aa_play::data::Modifier {
        kind: template.strip_suffix("MODIFIER")?.to_string(),
        attribute: Some(n.get("attribute")?.trim().to_string()),
        amount: n.get("amount")?.trim().trim_start_matches('+').parse().ok()?,
        ..Default::default()
    })
}

/// The property and research buttons share a data source. Read each file
/// once when the player's HUD skin is loaded.
fn load_property_art(ui: &Ui) -> (std::collections::HashMap<String, String>, std::collections::HashMap<String, ResearchArt>) {
    let mut icons = std::collections::HashMap::new();
    let mut out = std::collections::HashMap::new();
    for f in ui.store.root.list_dir("Properties").into_iter().filter(|f| f.to_ascii_lowercase().ends_with(".tgi")) {
        for n in super::datafile::load(&ui.store.root, &format!("Properties/{f}")).iter() {
            let Some(ids) = n.get("IDS") else { continue };
            let clean = |s: Option<&str>| s.unwrap_or_default().trim_matches('"').trim().to_string();
            let icon = clean(n.get("icon"));
            if !icon.is_empty() && !icon.eq_ignore_ascii_case("null") {
                let icon = if icon.starts_with('/') { icon } else { format!("/Properties/{icon}") };
                icons.insert(ids.to_ascii_lowercase(), icon);
            }
            let icon = clean(n.get("action_button_icon"));
            let icon = if icon.is_empty() || icon.eq_ignore_ascii_case("null") || icon.starts_with('/') { icon } else { format!("/Properties/{icon}") };
            let description = clean(n.get("description"));
            let repair = n.children_named("Modifier").into_iter().map(|m| m.get("repair").is_some_and(|v| v.trim().eq_ignore_ascii_case("true"))).collect();
            out.insert(ids.to_ascii_lowercase(), ResearchArt { icon, description, repair });
        }
    }
    (icons, out)
}

fn load_team_commands(ui: &mut Ui) -> Vec<TeamCommand> {
    super::datafile::load(&ui.store.root, "Game/team_commands.tgi")
        .iter()
        .filter(|n| n.name.eq_ignore_ascii_case("TeamCommand"))
        .map(|n| TeamCommand {
            id: n.get("IDS").unwrap_or_default().to_ascii_lowercase(),
            icon: n.get("icon").unwrap_or_default().split(';').next().unwrap_or_default().trim().to_string(),
            position: n.int("preferred_position").unwrap_or(-1),
            name: n.get("name").unwrap_or_default().trim_matches('"').to_string(),
            tooltip: n.get("tooltip").unwrap_or_default().trim_matches('"').to_string(),
        })
        .collect()
}

/// An action button's command as the original's button carries it, the
/// text a VERIFY hotkey's command is compared with (0x5F5710): the
/// objectives' `native_text`, and the buttons it does not spell (the
/// button data of `CommandAll`, `ActorCommandCancel`, `CancelTeamCommands`,
/// the `structure_cancel_queued`, `construction_cancel`, `escort_on`,
/// `escort_off` and `rout` actor commands).
fn button_command_text(world: &World, command: &str, _team: &[TeamCommand]) -> Option<String> {
    if let Some(rest) = command.strip_prefix("AAPlay ") {
        let verb = rest.split_whitespace().next().unwrap_or("");
        let text = match verb {
            "command_all" => Some("CommandAll".to_string()),
            "command_cancel" => Some("ActorCommandCancel".to_string()),
            "team_back" => Some("CancelTeamCommands".to_string()),
            "recruit_back" => Some("ActorCommand structure_cancel_queued".to_string()),
            "construction_cancel" | "escort_on" | "escort_off" | "rout" => Some(format!("ActorCommand {verb}")),
            "team_command" => return None,
            _ => None,
        };
        if text.is_some() {
            return text;
        }
    }
    super::objectives::native_text(world, command)
}

/// The original's key code (the 0xB27B20 values, Windows virtual keys) of
/// a key.
fn virtual_key(key: KeyCode) -> Option<u32> {
    use KeyCode as K;
    let letter = |k: K| -> Option<u32> {
        let order = [
            K::KeyA, K::KeyB, K::KeyC, K::KeyD, K::KeyE, K::KeyF, K::KeyG, K::KeyH, K::KeyI, K::KeyJ, K::KeyK, K::KeyL, K::KeyM,
            K::KeyN, K::KeyO, K::KeyP, K::KeyQ, K::KeyR, K::KeyS, K::KeyT, K::KeyU, K::KeyV, K::KeyW, K::KeyX, K::KeyY, K::KeyZ,
        ];
        order.iter().position(|x| *x == k).map(|i| 0x41 + i as u32)
    };
    if let Some(c) = letter(key) {
        return Some(c);
    }
    let digits = [K::Digit0, K::Digit1, K::Digit2, K::Digit3, K::Digit4, K::Digit5, K::Digit6, K::Digit7, K::Digit8, K::Digit9];
    if let Some(i) = digits.iter().position(|x| *x == key) {
        return Some(0x30 + i as u32);
    }
    let numpad = [K::Numpad0, K::Numpad1, K::Numpad2, K::Numpad3, K::Numpad4, K::Numpad5, K::Numpad6, K::Numpad7, K::Numpad8, K::Numpad9];
    if let Some(i) = numpad.iter().position(|x| *x == key) {
        return Some(0x60 + i as u32);
    }
    let fkeys = [K::F1, K::F2, K::F3, K::F4, K::F5, K::F6, K::F7, K::F8, K::F9, K::F10, K::F11, K::F12];
    if let Some(i) = fkeys.iter().position(|x| *x == key) {
        return Some(0x70 + i as u32);
    }
    Some(match key {
        K::Space => 0x20,
        K::Enter | K::NumpadEnter => 0x0d,
        K::Tab => 0x09,
        K::Escape => 0x1b,
        K::Backspace => 0x08,
        K::Insert => 0x2d,
        K::Home => 0x24,
        K::Pause => 0x13,
        K::PageUp => 0x21,
        K::PageDown => 0x22,
        K::Delete => 0x2e,
        K::End => 0x23,
        K::ArrowLeft => 0x25,
        K::ArrowRight => 0x27,
        K::ArrowUp => 0x26,
        K::ArrowDown => 0x28,
        K::NumpadSubtract => 0x6d,
        K::NumpadAdd => 0x6b,
        K::NumpadDecimal => 0x6e,
        K::Equal => 0xbb,
        K::Minus => 0xbd,
        K::Backquote => 0xc0,
        K::PrintScreen => 0x2c,
        K::Semicolon => 0xba,
        K::Comma => 0xbc,
        K::Period => 0xbe,
        K::Slash => 0xbf,
        K::Backslash => 0xdc,
        K::Quote => 0xde,
        K::BracketLeft => 0xdb,
        K::BracketRight => 0xdd,
        _ => return None,
    })
}

/// The numbered name of an actor (`0x4D8AB0`, the number per kingdom and
/// definition from `0x4E4980`): "%dst %s", "%dnd %s", "%drd %s", "%dth %s".
fn numbered(strings: Option<&aa_ui::resources::StringTable>, n: usize, name: &str) -> String {
    if n == 0 { return name.to_owned(); }
    let (m10, m100) = (n % 10, n % 100);
    let key = if (11..=20).contains(&m100) || m10 == 0 || m10 > 3 {
        "#actor_name_numbered|ds"
    } else if m10 == 1 {
        "#actor_name_numbered_st|ds"
    } else if m10 == 2 {
        "#actor_name_numbered_nd|ds"
    } else {
        "#actor_name_numbered_rd|ds"
    };
    let Some(s) = strings else { return name.to_string() };
    s.resolve(key).replacen("%d", &n.to_string(), 1).replacen("%s", name, 1)
}

/// 4D8CA0 reads the organization actor's +170. The division keeps its
/// number through pack/unpack even though its leader changes actors.
fn organization_name(w: &World, strings: Option<&aa_ui::resources::StringTable>, id: aa_play::OrgId, name: &str) -> String {
    let n = w.books.org(id).map_or(0, |b| b.name_number);
    numbered(strings, n as usize, name)
}

/// UI/Game/action_buttons.tgi `[<name> Template = ActionButtonInfo]`.
fn load_button_info(ui: &mut Ui, name: &str) -> ButtonInfo {
    let Ok(n) = ui.store.node(&format!("UI/Game/action_buttons.tgi:ActionButtons/{name}")) else { return ButtonInfo::default() };
    ButtonInfo {
        name: n.string_or_empty("name"),
        tooltip: n.string_or_empty("tooltip"),
        index: n.int("index").unwrap_or(-1),
        texture: n.string_or_empty("texture"),
    }
}

/// A resource cost for a tooltip: every non-zero stockpiled value with its
/// resource glyph (`0x5C4D10`).
fn cost_text(ui: &Ui, res: &[HudResource], values: &[f32]) -> String {
    let mut out = Vec::new();
    for (i, r) in res.iter().enumerate() {
        let v = values.get(i).copied().unwrap_or(0.0);
        if v == 0.0 || r.kind != 0 {
            continue;
        }
        let icon = ui.strings.glyphs.get(r.icon.to_ascii_lowercase().as_str()).copied().map(String::from).unwrap_or_default();
        out.push(format!("{icon}{v:.0}"));
    }
    out.join("  ")
}

/// An upkeep line for a tooltip (the economy label's format, `0x5C4CB0`):
/// every non-zero value with its glyph, signed, limited resources as their
/// amount.
fn upkeep_text(ui: &Ui, res: &[HudResource], values: &[f32]) -> String {
    let mut out = Vec::new();
    for (i, r) in res.iter().enumerate() {
        let v = values.get(i).copied().unwrap_or(0.0);
        if v == 0.0 || r.limit_provider {
            continue;
        }
        let icon = ui.strings.glyphs.get(r.icon.to_ascii_lowercase().as_str()).copied().map(String::from).unwrap_or_default();
        if r.kind == 2 {
            out.push(format!("{icon}{:.0}", v.abs()));
        } else if v > 0.0 {
            out.push(format!("{icon}+{v}"));
        } else {
            out.push(format!("{icon}{v}"));
        }
    }
    out.join(" ")
}

/// A definition's display name: a localization key (with or without '#'),
/// else the text as written.
pub fn name(ui: &Ui, key: &str) -> String {
    let k = if key.starts_with('#') { key.to_string() } else { format!("#{key}") };
    let s = ui.strings.resolve(&k);
    if s.is_empty() || s == ui.strings.resolve("#error_missing_string") { key.trim_start_matches('#').to_string() } else { s }
}

/// Scaled `<setx=...>` tab stop for two-column tooltips (`UITabWidth * screen_scale`).
pub fn tooltip_tab_x(ui: &Ui) -> i32 {
    let base = ui.avars.float("UITabWidth").unwrap_or(100.0);
    let sx = if ui.reference.width > 0.0 { ui.screen.width as f32 / ui.reference.width } else { 1.0 };
    (base * sx).round().max(80.0) as i32
}

/// The nation skin of the local kingdom (`Skins/<NATION>`, KKC_UI::Reskin).
pub fn local_nation(b: &Battle) -> Option<String> {
    b.world.kingdoms.iter().find(|k| k.id == b.local).map(|k| k.nation.to_ascii_uppercase())
}

/// The floater uses zero-based slots while hotkeys_groups.txt names them
/// group_1 through group_10 (the 0 key).
fn group_slot(text: &str) -> Option<usize> {
    let text = text.trim();
    let slot = match text.strip_prefix("group_") {
        Some(n) => n.parse::<usize>().ok()?.checked_sub(1)?,
        None => text.parse().ok()?,
    };
    (slot < 10).then_some(slot)
}

/// Immutable definition data and the unconnected widget tree. World values,
/// hotkeys, messages, options and layout are read from the live UI on entry.
struct HudParts {
    hud: Hud,
    game: Widget,
    resources: Vec<HudResource>,
    commands: Vec<ActorCommand>,
    formations: std::collections::HashMap<String, FormationInfo>,
    command_all: ButtonInfo,
    team_go: ButtonInfo,
    team_cancel: ButtonInfo,
    command_cancel: ButtonInfo,
    observer_buttons: ObserverButtons,
    team_commands: Vec<TeamCommand>,
    property_icons: std::collections::HashMap<String, String>,
    research_art: std::collections::HashMap<String, ResearchArt>,
}

impl HudParts {
    fn load(ui: &mut Ui, prefetch: bool) -> Self {
        let resources = load_resources(ui);
        let commands = load_commands(ui);
        let formations = load_formations(ui);
        let command_all = load_button_info(ui, "CommandAll");
        let team_go = load_button_info(ui, "GoToTeamCommands");
        let team_cancel = load_button_info(ui, "CancelTeamCommands");
        let command_cancel = load_button_info(ui, "ActorCommandCancel");
        let observer_buttons = ObserverButtons {
            kingdom: load_button_info(ui, "SelectObservingKingdomDefault"),
            no_kingdom: load_button_info(ui, "SelectObservingKingdom"),
            page: load_button_info(ui, "SelectObservingKingdomPage"),
        };
        let team_commands = load_team_commands(ui);
        let (property_icons, research_art) = load_property_art(ui);
        let (hud, game) = if prefetch {
            if !team_go.texture.is_empty() {
                ui.prepare_texture(&team_go.texture);
            }
            Hud::prepare(ui, resources.clone())
        } else {
            let ids = resources.iter().map(|r| r.ids.clone()).collect::<Vec<_>>();
            let (mut hud, game) = Hud::construct(ui, &ids);
            let _ = hud.bind_resources(resources.clone());
            (hud, game)
        };
        Self { hud, game, resources, commands, formations, command_all, team_go, team_cancel, command_cancel, observer_buttons, team_commands, property_icons, research_art }
    }
}

/// The pause menu and message box have their own panel textures. Read their
/// headers independently so a cold menu cannot delay the HUD's Ready handoff.
#[derive(Default)]
struct BattleDialogs {
    pending: Option<std::thread::JoinHandle<(Ui, Widget)>>,
    menu: Option<Box<Widget>>,
}

impl BattleDialogs {
    fn prepare(loader: &mut Ui) -> Widget {
        let mut menu = GameHud::menu_widget();
        loader.load_widget(&mut menu, None);
        loader.prepare_widget_textures(&menu);
        loader.prepare_game_message_box();
        // The file list binds its first row one frame after Load. Its hidden
        // ItemLook already has both focused and selected artwork on activation.
        // Use the detached chooser without reading any profile or save files.
        super::dialogs::FilmDialog::mount(loader, false);
        if let Some(dialog) = loader.disconnect(super::dialogs::FILM_ROOT)
            && let Some(row) = dialog.find("SelectPanel/SelectListBox/ItemLook")
        {
            loader.prepare_widget_textures(row);
        }
        menu
    }

    fn poll(&mut self, ui: &mut Ui) {
        let Some(job) = self.pending.take_if(|job| job.is_finished()) else { return };
        if let Ok((mut loader, menu)) = job.join()
            && ui.accept_widget_loader(&mut loader)
            && menu.diagnostics.is_empty()
        {
            self.menu = Some(Box::new(menu));
        }
    }
}

pub(super) struct HudLoad {
    main: std::thread::JoinHandle<(Ui, HudParts)>,
    dialogs: BattleDialogs,
}

impl HudLoad {
    /// The loading screen has the actual local kingdom by this point. Copy
    /// only the icon names. No world or live UI goes to the worker.
    pub(super) fn start(ui: &Ui, battle: &Battle, skins: std::path::PathBuf, artwork: super::tex::Prefetch) -> Option<Self> {
        let mut loader = ui.widget_loader();
        let nation = local_nation(battle);
        let icons: Vec<_> = aa_play::special_ops::general(&battle.world, battle.local)
            .into_iter().flat_map(|g| &g.abilities).filter_map(|a| a.icon.clone()).collect();
        let def_icons: Vec<String> = battle
            .world
            .data
            .defs
            .iter()
            .filter_map(|d| d.icon.as_deref())
            .filter(|s| !s.is_empty())
            .collect::<std::collections::BTreeSet<_>>()
            .into_iter()
            .map(str::to_string)
            .collect();
        let mut dialog_loader = ui.widget_loader();
        dialog_loader.set_skin(nation.as_deref(), &skins);
        let dialog_art = artwork.clone();
        let main = std::thread::Builder::new().name("hud-load".into()).spawn(move || {
            loader.set_skin(nation.as_deref(), skins);
            for path in icons {
                loader.prepare_texture(&path);
            }
            let parts = HudParts::load(&mut loader, true);
            artwork.prepared(&mut loader);
            // The first selection usually opens the Corps controls. Resolve
            // their skin and resolution before Ready, after the HUD itself.
            for path in [
                "SharedTextures/ButtonUnfocused.png",
                "ObjectDisplay/BorderUnfocusedPortrait.tga",
                "ObjectDisplay/BackgroundDecalEconomyBarEnds.tga",
                "ObjectDisplay/BackgroundDecalEconomyBarCenter.tga",
                "ActionButtons/IconCommission.png",
                "ActionButtons/IconSetRallyPoint.png",
                "ActionButtons/IconResearch.png",
                "ActionButtons/IconPack.png",
                "ActionButtons/IconSell.png",
                "BuildingButtons/IconHQInfantry.png",
            ] {
                loader.prepare_texture(&format!("/UI/%s/Game/{path}"));
            }
            // Pre-resolve command, formation, team, and research icons already
            // in HudParts so opening command/recruit sub-pages does not stall
            // draw_list on cold file opens.
            for path in parts.commands.iter().map(|c| c.icon.as_str())
                .chain(parts.formations.values().map(|f| f.icon.as_str()))
                .chain(parts.formations.values().filter_map(|f| f.property_icon.as_deref()))
                .chain(parts.team_commands.iter().map(|t| t.icon.as_str()))
                .chain([parts.command_all.texture.as_str(), parts.team_cancel.texture.as_str(), parts.command_cancel.texture.as_str()])
                .chain(parts.property_icons.values().map(String::as_str))
                .chain(parts.research_art.values().map(|r| r.icon.as_str()))
            {
                if !path.is_empty() {
                    loader.prepare_texture(path);
                }
            }
            artwork.prepared(&mut loader);
            (loader, parts)
        }).ok()?;
        let pending = std::thread::Builder::new().name("hud-dialogs".into()).spawn(move || {
            let menu = BattleDialogs::prepare(&mut dialog_loader);
            dialog_art.prepared(&mut dialog_loader);
            for path in &def_icons {
                dialog_loader.prepare_texture(path);
            }
            dialog_art.prepared(&mut dialog_loader);
            (dialog_loader, menu)
        }).ok();
        Some(Self { main, dialogs: BattleDialogs { pending, menu: None } })
    }

    fn take_ready(self, ui: &mut Ui) -> (Option<HudParts>, BattleDialogs) {
        let parts = if self.main.is_finished() {
            self.main.join().ok().and_then(|(mut loader, parts)| ui.accept_widget_loader(&mut loader).then_some(parts))
        } else {
            None
        };
        (parts, self.dialogs)
    }
}

impl GameHud {
    #[cfg(test)]
    pub fn show(ui: &mut Ui, battle: Option<&Battle>) -> Self {
        Self::show_with_film(ui, battle, None)
    }

    pub fn show_with_film(ui: &mut Ui, battle: Option<&Battle>, film_path: Option<&std::path::Path>) -> Self {
        Self::show_prepared(ui, battle, film_path, None)
    }

    pub(super) fn show_prepared(ui: &mut Ui, battle: Option<&Battle>, film_path: Option<&std::path::Path>, load: Option<HudLoad>) -> Self {
        let (parts, mut dialogs) = load.map(|job| job.take_ready(ui)).unwrap_or_default();
        let HudParts { mut hud, game, resources, commands, formations, command_all, team_go, team_cancel, command_cancel, observer_buttons, team_commands, property_icons, research_art } =
            parts.unwrap_or_else(|| HudParts::load(ui, false));
        let names = super::names::Names::for_film(film_path.filter(|_| battle.is_some_and(Battle::in_film)));
        ui.clear();
        dialogs.poll(ui);
        ui.connect(game);
        hud.on_connected(ui);
        let mut g = GameHud {
            heard: Vec::new(),
            hud,
            inputs: None,
            refreshed_ms: 0,
            message_state: None,
            strings: ui.strings.clone(),
            resources,
            commands,
            formations,
            command_all,
            team_go,
            team_cancel,
            command_cancel,
            team_commands,
            property_icons,
            research_art,
            hovered: None,
            placing: None,
            debug_tint: None,
            slot_tip: None,
            formation_tips: Vec::new(),
            page: ActionPage::Main,
            page_selection: Vec::new(),
            slot_commands: vec![None; 12],
            groups: Vec::new(),
            armed: None,
            last_hq: None,
            now_ms: 0,
            menu_open: false,
            dialogs,
            connections: Default::default(),
            chat: Default::default(),
            battle_files_enabled: false,
            game_over: false,
            seen_notices: 0,
            last_speed: None,
            panels: Default::default(),
            starting_experience: 0.0,
            names,
            owned_before: Default::default(),
            damaged_buildings: Default::default(),
            abilities: Vec::new(),
            ability_tips: Vec::new(),
            events: Default::default(),
            observer_buttons,
            observing: false,
            in_film: false,
            observer_page: 0,
            observer_list: Vec::new(),
            hotkeys: ui.hotkey_table(),
            hotkey_configuration: ui.uvars.get_str("HotkeyConfiguration"),
            key_modifiers: 0,
            wasd_pan_active: false,
            slot_native: vec![None; 12],
            slot_enabled: vec![false; 12],
            formation_widget: None,
            modern_actions: vec![None; 12],
            modern_formations: Vec::new(),
            modern_unit: None,
            modern_impact: None,
            modern_page_label: "ORDERS",
        };
        if let Some(b) = battle {
            g.update(ui, b);
        }
        g
    }

    /// Transition action sub-page while clearing stale hover, tooltip, and
    /// cached HUD button state so switching or cancelling HQ submenus never
    /// leaves stale buttons, tooltips, or economy previews behind.
    fn set_page(&mut self, page: ActionPage) {
        if self.page != page {
            self.page = page;
            self.hovered = None;
            self.slot_tip = None;
            self.inputs = None;
        }
    }

    fn structure_submenu_valid(b: &Battle, id: aa_play::ActorId) -> bool {
        selected_structure(b) == Some(id)
            && b.world.actor(id).is_some_and(|a| {
                a.alive
                    && !a.removed
                    && a.kingdom == Some(b.local)
                    && !matches!(
                        a.activity,
                        aa_play::Activity::Packing
                            | aa_play::Activity::Unpacking
                            | aa_play::Activity::Dying
                            | aa_play::Activity::Dead
                    )
                    && !b.world.books.actor(id).is_some_and(|bk| bk.constructing)
            })
    }

    /// Per-frame update from the battle.
    pub fn update(&mut self, ui: &mut Ui, b: &Battle) {
        self.dialogs.poll(ui);
        // Changing directly between builders, or clearing the selection on the
        // team page, must rebuild the new selection's normal command grid.
        if self.page_selection != b.selection || (self.page == ActionPage::Team && !crate::net::game::has_human_ally(b)) {
            self.page_selection.clone_from(&b.selection);
            self.set_page(ActionPage::Main);
            self.hovered = None;
            self.slot_tip = None;
            self.inputs = None;
        }
        // Validate any open HQ/building or construct sub-page BEFORE checking
        // the `HudInputs` cache so packing, dying, captured, or empty-builder
        // transitions reset to `Main` immediately with zero stale buttons.
        if let ActionPage::Recruit(id) | ActionPage::RecruitLocation(id) | ActionPage::Research(id) = self.page
            && !Self::structure_submenu_valid(b, id)
        {
            self.set_page(ActionPage::Main);
        }
        if self.page == ActionPage::Construct {
            let orgs: Vec<&aa_play::Organization> = b
                .selection
                .iter()
                .filter_map(|u| match u {
                    Unit::Org(o) => b.world.orgs.get(*o as usize).filter(|o| o.alive && o.kingdom == b.local),
                    _ => None,
                })
                .collect();
            if construct_list(&b.world, &orgs).is_empty() {
                self.set_page(ActionPage::Main);
            }
        }
        self.observing = b.local_kingdom().is_none();
        self.in_film = b.in_film();
        // Real-time widgets, input and network status stay responsive even
        // when paused or rendering several frames between world updates.
        self.connections.update(ui, b.lan.as_ref(), self.now_ms);
        self.chat.bind(ui, b.lan.as_ref());
        let blink_pause = b.paused && !self.menu_open && (self.now_ms / 1000) % 2 == 0;
        ui.set_visible("Game/DisplayPause", blink_pause);
        ui.set_flag("Root/Game/ControlPanel/ButtonPause", aa_ui::state::widget_flag::SELECTED, b.paused);
        ui.set_flag("Root/Game/ControlPanel/ButtonSupplyBorder", aa_ui::state::widget_flag::SELECTED, ui.uvars.get_bool("ViewShowZoneFriendlySupply"));
        let configuration = ui.uvars.get_str("HotkeyConfiguration");
        if configuration != self.hotkey_configuration {
            self.hotkeys = ui.hotkey_table();
            self.hotkey_configuration = configuration;
            self.inputs = None;
        }
        self.names.update(&ui.store.root, &ui.strings, b);
        let messages = (b.world.tick, b.world.actors.len(), b.local, b.speed.to_bits());
        if self.message_state != Some(messages) || self.seen_notices != b.world.books.notices.len() {
            self.messages(ui, b);
            self.message_state = Some(messages);
        }
        self.panels.update(ui, b, &self.property_icons);
        let inputs = HudInputs {
            tick: b.world.tick,
            actors: b.world.actors.len(),
            local: b.local,
            observer: self.observing,
            observer_page: self.observer_page,
            page: self.page.clone(),
            hover: self.hovered,
            placing: self.placing,
            armed: self.armed.clone(),
            tint: self.debug_tint,
            ally: crate::net::game::has_human_ally(b),
            groups_open: ui.uvars.get_bool("UIGroupFloaterIsOpen"),
            abilities_open: ui.uvars.get_bool("UIAbilityFloaterIsOpen"),
            show_time: ui.uvars.get_bool("ViewShowElapsedGameTime"),
            camera_info: ui.uvars.get_bool("CameraInformation"),
        };
        if self.inputs.as_ref() == Some(&inputs) && self.heard.is_empty() && ui.now_ms.saturating_sub(self.refreshed_ms) < 1000 {
            return;
        }
        self.refreshed_ms = ui.now_ms;
        self.inputs = Some(inputs);
        if self.observing {
            self.observer_list = observer_kingdoms(&b.world, self.observer_page).0;
        }
        self.game_over = b.world.winner.is_some();
        self.last_hq = selected_hq(b);
        self.abilities = aa_play::special_ops::abilities(&b.world, b.local);
        let mut view = View {
            battle: Some(b),
            resources: &self.resources,
            commands: &self.commands,
            page: &self.page,
            ui_strings: Some(&self.strings),
            formations: &self.formations,
            command_all: &self.command_all,
            team_go: &self.team_go,
            team_cancel: &self.team_cancel,
            command_cancel: &self.command_cancel,
            observer_buttons: &self.observer_buttons,
            observer_page: self.observer_page,
            team_commands: &self.team_commands,
            property_icons: &self.property_icons,
            research_art: &self.research_art,
            hovered: None,
            placing: self.placing,
            debug_tint: self.debug_tint,
            starting_experience: self.starting_experience,
            names: &self.names,
            groups: &self.groups,
            armed: self.armed.as_ref(),
            abilities: &self.abilities,
        };
        let buttons = view.action_buttons();
        self.slot_commands = buttons.iter().map(|a| a.as_ref().map(|a| a.command.clone())).collect();
        self.slot_native = buttons.iter().map(|a| a.as_ref().filter(|a| a.enabled).and_then(|a| button_command_text(&b.world, &a.command, &self.team_commands))).collect();
        self.slot_enabled = buttons.iter().map(|a| a.as_ref().is_some_and(|a| a.enabled)).collect();
        self.modern_page_label = match self.page {
            ActionPage::Main => "ORDERS",
            ActionPage::Recruit(_) => "RECRUIT",
            ActionPage::RecruitLocation(_) => "DEPLOY",
            ActionPage::Research(_) => "RESEARCH",
            ActionPage::Construct => "CONSTRUCT",
            ActionPage::Team => "TEAM",
        };
        self.modern_actions = buttons
            .iter()
            .enumerate()
            .map(|(slot, opt)| {
                opt.as_ref().map(|a| {
                    let (name, tooltip) = view.tip(ui, &a.command).unwrap_or_else(|| (String::new(), String::new()));
                    let native = button_command_text(&b.world, &a.command, &self.team_commands);
                    let hotkey = self.action_hotkey_label(slot, native.as_deref());
                    ModernActionSlot {
                        slot,
                        texture: a.texture.clone(),
                        command: a.command.clone(),
                        enabled: a.enabled,
                        selected: a.selected,
                        name,
                        tooltip,
                        hotkey,
                    }
                })
            })
            .collect();
        view.hovered = self.hovered.and_then(|i| self.slot_commands.get(i)).and_then(Option::as_deref);
        self.slot_tip = view.hovered.and_then(|cmd| view.tip(ui, cmd));
        let selection = view.selection();
        let mut modern_unit = modern_unit_from_selection(&selection);
        if let Some(u) = modern_unit.as_mut()
            && !u.is_group
            && let [Unit::Actor(a)] = b.selection.as_slice()
            && let Some(actor) = b.world.actor(*a)
            && b.world.data.def(actor.def).class == Some(DefClass::Building)
            && aa_play::production::hq_org(&b.world, actor.id).is_none()
            && shows_production(&b.world, b.local, actor)
        {
            let items = queue_items(&b.world, actor.id);
            u.queue_has_more = items.len() > QUEUE_WIDGETS;
            u.queue_items = items
                .into_iter()
                .map(|it| {
                    let label = match &it.research {
                        Some(p) => b
                            .world
                            .data
                            .property(p)
                            .map(|x| name(ui, &x.name))
                            .unwrap_or_else(|| p.clone()),
                        None => name(ui, &b.world.data.def(it.def).name),
                    };
                    let icon = match &it.research {
                        Some(p) => self
                            .research_art
                            .get(&p.to_ascii_lowercase())
                            .map(|x| x.icon.clone())
                            .filter(|s| !s.is_empty()),
                        None => b.world.data.def(it.def).icon.clone(),
                    };
                    let command = (actor.kingdom == Some(b.local))
                        .then(|| format!("AAPlay cancel_recruit {} {}", actor.id, it.index));
                    ModernQueueItem {
                        texture: icon,
                        name: label,
                        progress: it.progress.clamp(0.0, 1.0),
                        command,
                    }
                })
                .collect();
        }
        self.modern_unit = modern_unit;
        self.modern_impact = compute_modern_economy_impact(
            &self.resources,
            view.economy().as_ref(),
            view.economic_impact().as_ref(),
        );
        let slots = |list: &[aa_ui::hud::Formation]| -> Vec<ModernFormationSlot> {
            let slot = |f: &aa_ui::hud::Formation| {
                let (name, tip) = view.formation_tip(ui, f.id as usize);
                ModernFormationSlot { id: f.id as usize, name, tip, icon: f.texture.clone(), selected: f.selected }
            };
            list.iter().map(slot).collect()
        };
        self.modern_formations = match &selection {
            HudSelection::Company(c) => slots(&c.formations),
            HudSelection::Group(g) => slots(&g.formations),
            _ => Vec::new(),
        };
        self.formation_tips = self.modern_formations.iter().map(|f| (f.name.clone(), f.tip.clone())).collect();
        self.formation_widget = match &selection {
            HudSelection::Company(_) => Some("CompanyFormationButtons"),
            HudSelection::Group(_) => Some("GroupFormationButtons"),
            _ => None,
        };
        self.hud.update_prepared(ui, &view, selection, buttons);
        let shortage = b.world.books.kingdom(b.local).is_some_and(|k| k.shortage_ratio > 0.0);
        ui.with_widget("Game/EconomyBar/UpkeepShortageIcon", |w| w.set_visible(shortage));
        if self.observing {
            // no local kingdom: neither the group floater nor the abilities
            // floater ([O] 12-ingame-3s.png, 40-observe-kingdom-1.png)
            for floater in ["Game/GroupFloater", "Game/FactionAbilitiesFloater"] {
                ui.with_widget(floater, |w| w.set_visible(false));
            }
        }
        // the generals' ability buttons: tooltips
        self.ability_tips = self.abilities.iter().map(|v| super::abilities::tip(ui, v)).collect();
        // a truck is a simple actor in the original (SimpleActorDisplay: no
        // banner view); shown here in the company display without its
        // banner button
        let truck = match b.selection.first() {
            Some(Unit::Actor(a)) => b.world.actor(*a).is_some_and(|x| b.world.data.def(x.def).class == Some(DefClass::Truck)),
            _ => false,
        };
        // a structure outside any HQ organization (the Corps HQ) is a
        // simple actor too: its queue panel takes the banner's place
        let simple = match b.selection.as_slice() {
            [Unit::Actor(a)] => b.world.actor(*a).is_some_and(|x| b.world.data.def(x.def).class == Some(DefClass::Building) && aa_play::production::hq_org(&b.world, x.id).is_none()),
            _ => false,
        };
        let truck = truck || simple;
        for part in ["BannerButton", "Morale", "AttackEfficiency"] {
            ui.with_widget(&format!("Game/ControlPanel/ObjectDisplay/CompanyDisplay/{part}"), |w| w.set_visible(!truck));
        }
        recruit_queue(ui, b, &self.research_art);
    }

    /// This frame's game events (KKC_GameEventManager AddEvent 0x42D130,
    /// ui/game_events.rs: the message, its sound and its minimap ping) from
    /// the battle events and the economy notices, and the other messages
    /// (message system send 0x40B5C0 with the original message types).
    fn messages(&mut self, ui: &mut Ui, b: &Battle) {
        let w = &b.world;
        let names = &self.names;
        let kingdom_name = |k: Option<aa_play::KingdomId>| w.kingdoms.iter().find(|x| Some(x.id) == k).map(|x| names.kingdom(&x.name).to_string()).unwrap_or_default();
        // an actor's name: its own (a city) or its definition's
        let actor_name = |ui: &Ui, a: &aa_play::Actor| names.actor(a.id).map(str::to_string).unwrap_or_else(|| name(ui, &w.data.def(a.def).name));
        let org_name = |ui: &Ui, id: aa_play::OrgId| w.orgs.get(id as usize)
            .map(|o| organization_name(w, Some(&ui.strings), id, &name(ui, &w.data.def(o.def).name))).unwrap_or_default();
        let anchor = |o: aa_play::OrgId| w.orgs.get(o as usize).map(|o| o.anchor);
        // (event, its %s arguments, its ground point, its kingdom)
        let mut events: Vec<(&str, Vec<String>, Option<Vec2>, Option<aa_play::KingdomId>)> = Vec::new();
        let mut plain: Vec<(&str, String)> = Vec::new();
        let local = Some(b.local);
        for e in b.pre_step_events() {
            match e {
                // 0x582E80 asks the newly created thing for its display name.
                // The layout branch sends 0x15 (0x5830E0); a single actor
                // sends 0x14 (0x58322C). Each has its own text and sound.
                aa_play::Event::Recruited { kingdom, org: Some(o), .. } if *kingdom == b.local => {
                    events.push(("company_commissioned", vec![org_name(ui, *o)], anchor(*o), local));
                }
                aa_play::Event::Recruited { kingdom, org: None, actor: Some(id) } if *kingdom == b.local => {
                    if let Some(a) = w.actors.get(*id as usize) {
                        events.push(("company_recruited", vec![actor_name(ui, a)], Some(a.pos.truncate()), local));
                    }
                }
                aa_play::Event::OrgDestroyed { org } => {
                    let Some(o) = w.orgs.get(*org as usize) else { continue };
                    if o.kingdom == b.local {
                        events.push(("mobile_actor_lost", vec![org_name(ui, *org)], Some(o.anchor), local));
                    } else {
                        events.push(("actor_destroyed", vec![kingdom_name(Some(o.kingdom)), org_name(ui, *org)], Some(o.anchor), local));
                    }
                }
                aa_play::Event::Died { actor } => {
                    let Some(a) = w.actors.get(*actor as usize) else { continue };
                    let def = w.data.def(a.def);
                    if def.class != Some(DefClass::Building) {
                        continue;
                    }
                    let at = Some(a.pos.truncate());
                    if a.kingdom == Some(b.local) {
                        events.push(("static_actor_lost", vec![name(ui, &def.name)], at, local));
                    } else if a.kingdom.is_some() {
                        events.push(("actor_destroyed", vec![kingdom_name(a.kingdom), name(ui, &def.name)], at, local));
                    }
                }
                // OnConstructionFinished (0x565B00) announces a builder's
                // completed structure. Mobile deployment (0x57634D) fires
                // its own scenario trigger without this HUD announcement.
                aa_play::Event::ConstructionFinished { actor, kingdom } if *kingdom == b.local => {
                    let Some(a) = w.actors.get(*actor as usize) else { continue };
                    events.push(("building_construction_complete", vec![actor_name(ui, a)], Some(a.pos.truncate()), local));
                }
                aa_play::Event::Promoted { org, .. } => {
                    if w.orgs.get(*org as usize).is_some_and(|o| o.kingdom == b.local) {
                        events.push(("company_experience_gained_level", vec![org_name(ui, *org)], anchor(*org), local));
                    }
                }
                // company_routed: UVar UIEventFilterEngagement (false by
                // default) drops it
                aa_play::Event::Routed { org } => {
                    if w.orgs.get(*org as usize).is_some_and(|o| o.kingdom == b.local) {
                        events.push(("company_routed", vec![org_name(ui, *org)], anchor(*org), local));
                    }
                }
                // global: every player hears allies_lost / enemies_won by the
                // defeated kingdom's relation (the sounds' who_flags)
                aa_play::Event::KingdomDefeated { kingdom } => {
                    events.push(("kingdom_defeated", vec![kingdom_name(Some(*kingdom))], None, Some(*kingdom)));
                }
                // game_events actor_captured (BUILDING_CAPTURED, "You have
                // captured %s") / actor_captured_by_enemy
                // (BUILDING_NEGATIVE, "%s captured by %s")
                aa_play::Event::Captured { actor, kingdom } => {
                    let Some(a) = w.actors.get(*actor as usize) else { continue };
                    let at = Some(a.pos.truncate());
                    if *kingdom == b.local {
                        events.push(("actor_captured", vec![actor_name(ui, a)], at, local));
                    } else if self.owned_before.get(actor).is_some_and(|k| *k == b.local) && aa_play::fog::actor_visible(w, *actor, Some(b.local)) {
                        // The event's reader asks actor vt+0x70 `0x4D3B80` (visible to the player).
                        events.push(("actor_captured_by_enemy", vec![actor_name(ui, a), kingdom_name(Some(*kingdom))], at, local));
                    }
                }
                // 0x26 is a company notification after an accepted order.
                // Keep the reporting unit's name and the event-time position.
                aa_play::Event::BombardTargetLost { kingdom, unit, at } if *kingdom == b.local => {
                    let subject = match *unit {
                        Unit::Actor(id) => w.actors.get(id as usize).map(|a| actor_name(ui, a)),
                        Unit::Org(id) => w.orgs.get(id as usize).map(|_| org_name(ui, id)),
                    };
                    if let Some(subject) = subject {
                        events.push(("bombard_target_lost_in_fog", vec![subject], Some(*at), local));
                    }
                }
                // refusals play `error` (GameError.wav), no log line (reason goes to program log)
                aa_play::Event::Refused { kingdom, reason } if *kingdom == b.local => {
                    info!("command refused: {reason}");
                    self.events.sounds.push(super::game_events::Sound { ids: "error".into(), at: None, owner: local });
                }
                aa_play::Event::Healed { target, .. } => {
                    if self.damaged_buildings.contains(target)
                        && let Some(a) = w.actors.get(*target as usize)
                        && a.alive
                        && a.kingdom == local
                        && !w.books.actor(a.id).is_some_and(|x| x.constructing)
                    {
                        let max_hp = w.data.def(a.def).health;
                        if max_hp > 0.0 && a.health >= max_hp - 0.01 {
                            self.damaged_buildings.remove(target);
                            events.push(("building_repair_complete", vec![actor_name(ui, a)], Some(a.pos.truncate()), local));
                        }
                    }
                }
                // KKC_AbilityEffectDescribeEconomy::Use (0x4CC050): the user
                // gets "ability_effect_describe_economy|ss" (the target
                // kingdom's name, its economy line 0x4E7200) as GENERIC_EVENT
                aa_play::Event::EconomyDescribed { kingdom, of } if *kingdom == b.local => {
                    let name = kingdom_name(Some(*of));
                    let economy = describe_economy(ui, &self.resources, w, *of);
                    let text = ui.strings.resolve("#ability_effect_describe_economy|ss").replacen("%s", &name, 1).replacen("%s", &economy, 1);
                    info!("economy described: {text}");
                    plain.push(("GENERIC_EVENT", text));
                }
                _ => {}
            }
        }
        // the economy's notices since the last frame (they accumulate)
        let notices = &w.books.notices;
        if notices.len() < self.seen_notices {
            self.seen_notices = 0;
        }
        for n in &notices[self.seen_notices..] {
            match n {
                // 0x4E9C40: kingdom_upkeep_shortage (the short percent) /
                // kingdom_upkeep_repaired
                aa_play::books::Notice::UpkeepShortage { kingdom, percent } if *kingdom == b.local => {
                    events.push(("kingdom_upkeep_shortage", vec![percent.to_string()], None, local));
                }
                aa_play::books::Notice::UpkeepRepaired { kingdom } if *kingdom == b.local => {
                    events.push(("kingdom_upkeep_repaired", Vec::new(), None, local));
                }
                // 0x584120: research_complete, the property's name
                aa_play::books::Notice::Researched { kingdom, property } if *kingdom == b.local => {
                    let p = w.data.property(property).map(|p| name(ui, &p.name)).unwrap_or_else(|| property.clone());
                    events.push(("research_complete", vec![p], None, local));
                }
                // an unaffordable purchase (0x582950 recruit, 0x5845F0
                // research, 0x574A10 HQ attach): the error message with the
                // name and the price (0x5C4D10) as GENERIC_ERROR (0x40C230
                // type 0x11) to the buyer
                aa_play::books::Notice::Unaffordable { kingdom, what, cost, .. } if *kingdom == b.local => {
                    let price: Vec<f32> = self.resources.iter().map(|r| w.data.resource_index(&r.ids).and_then(|j| cost.get(j).copied()).unwrap_or(0.0)).collect();
                    let price = cost_text(ui, &self.resources, &price);
                    let (key, subject) = match what {
                        aa_play::books::Purchase::Recruit(d) => ("#recruit_error_affording|ss", name(ui, &w.data.def(*d).name)),
                        aa_play::books::Purchase::Research(p) => ("#research_error_affording|ss", w.data.property(p).map(|x| name(ui, &x.name)).unwrap_or_else(|| p.clone())),
                        // the organization actor's name (actor vfunc +0x24,
                        // 0x4D99D0 -> 0x4D8CA0 -> 0x4D8AB0): numbered per
                        // kingdom and definition
                        aa_play::books::Purchase::Attach(o) => ("#hq_error_attach_affording|ss", org_name(ui, *o)),
                    };
                    let text = ui.strings.resolve(key).replacen("%s", &subject, 1).replacen("%s", &price, 1);
                    plain.push(("GENERIC_ERROR", text));
                }
                // an unaffordable air attack / air recon (0x56D5A0 /
                // 0x56D7C0 / 0x56DA00): denizen_error_affording|ss with the
                // subject string (denizen_air_attack / denizen_air_recon)
                // and the price (0x5C4D10), GENERIC_ERROR (type 0x11)
                aa_play::books::Notice::DenizenUnaffordable { kingdom, what, cost, .. } if *kingdom == b.local => {
                    let price: Vec<f32> = self.resources.iter().map(|r| w.data.resource_index(&r.ids).and_then(|j| cost.get(j).copied()).unwrap_or(0.0)).collect();
                    let price = cost_text(ui, &self.resources, &price);
                    let subject = ui.strings.resolve(&format!("#{what}"));
                    let text = ui.strings.resolve("#denizen_error_affording|ss").replacen("%s", &subject, 1).replacen("%s", &price, 1);
                    plain.push(("GENERIC_ERROR", text));
                }
                aa_play::books::Notice::ConstructRefused { kingdom, .. } if *kingdom == b.local => {
                    self.events.sounds.push(super::game_events::Sound { ids: "error".into(), at: None, owner: local });
                }
                aa_play::books::Notice::BuildingSold { kingdom, def, at, .. } if *kingdom == b.local => {
                    events.push(("building_sold", vec![name(ui, &w.data.def(*def).name)], Some(*at), local));
                }
                _ => {}
            }
        }
        self.seen_notices = notices.len();
        // Track damage for repair completion. State 20 drives the minimap
        // flash. A&A's options_dialog.tgi explicitly excludes siege events,
        // so entering that state alone does not post a game event.
        for a in w.actors.iter().filter(|a| a.alive && !a.removed && a.kingdom == local && w.data.def(a.def).class == Some(DefClass::Building)) {
            if !w.books.actor(a.id).is_some_and(|x| x.constructing) {
                let max_hp = w.data.def(a.def).health;
                if max_hp > 0.0 && a.health < max_hp - 0.5 {
                    self.damaged_buildings.insert(a.id);
                }
            }
        }
        self.damaged_buildings.retain(|id| w.actor(*id).is_some_and(|a| a.alive && !a.removed));
        // no view kingdom: an event goes to the local kingdom or to all
        // (AddEvent 0x42D130), so only the global one is left ([O]: nothing
        // in the log of a film run without a view kingdom)
        if b.view_kingdom().is_none() {
            events.retain(|e| e.0 == "kingdom_defeated");
        }
        // a game speed change (0x76F3F0: |old - new| >= 0.0001 posts
        // networking_change_game_speed|f, 100 * 2^v, as GENERIC_EVENT)
        if self.last_speed.is_some_and(|s| (s.log2() - b.speed.log2()).abs() >= 0.0001) {
            let t = ui.strings.resolve("#networking_change_game_speed|f");
            let text = t.replacen("%.0f", &format!("{:.0}", b.speed * 100.0), 1).replace("%%", "%");
            plain.push(("GENERIC_EVENT", text));
        }
        self.last_speed = Some(b.speed);
        for (ids, args, at, owner) in events {
            let args: Vec<&str> = args.iter().map(String::as_str).collect();
            self.events.fire(ui, ids, &args, at, owner);
        }
        for (kind, text) in plain {
            self.events.send_message(ui, kind, &text, None);
        }
        self.owned_before = w
            .actors
            .iter()
            .filter(|a| a.alive && w.data.def(a.def).captureable)
            .filter_map(|a| a.kingdom.map(|k| (a.id, k)))
            .collect();
    }

    /// Original `Esc` priority in battle: cancel armed order -> leave action sub-page
    /// -> close open side panels -> return `None` to let `Esc` toggle `GameMenuDialog`.
    pub fn handle_escape(&mut self, ui: &mut Ui, has_armed: bool) -> Option<Vec<GameAction>> {
        if self.menu_open {
            return None;
        }
        if has_armed {
            return Some(vec![GameAction::CancelTarget]);
        }
        if self.page != ActionPage::Main {
            self.set_page(ActionPage::Main);
            return Some(Vec::new());
        }
        if self.panels.close_any(ui) {
            return Some(Vec::new());
        }
        None
    }

    /// HUD commands: action buttons, control panel buttons, game menu.
    /// `None` = not a HUD command; `Some(actions)` = handled.
    pub fn command(&mut self, ui: &mut Ui, cmd: &str) -> Option<Vec<GameAction>> {
        // A toggle changes its own flags on release, even if the command is
        // handled by chat and never reaches the script listeners. Refresh the
        // authoritative button states without waiting for a simulation tick.
        self.inputs = None;
        if self.chat.command(ui, cmd) {
            return Some(Vec::new());
        }
        self.heard.push(cmd.to_string());
        if let Some(rest) = cmd.strip_prefix("SelectGroup ") {
            return Some(group_slot(rest).map(GameAction::SelectGroup).into_iter().collect());
        }
        if let Some(rest) = cmd.strip_prefix("SaveGroup ") {
            return Some(group_slot(rest).map(GameAction::SaveGroup).into_iter().collect());
        }
        if cmd == "CenterOnSelection" {
            return Some(vec![GameAction::CenterOnSelection]);
        }
        if cmd == "CycleMessageLog" {
            return Some(vec![GameAction::CycleMessageLog]);
        }
        if cmd == "CloseSideOrDisplayPanel" {
            self.panels.close_any(ui);
            return Some(Vec::new());
        }
        if cmd == "CommandAll" {
            return Some(self.last_hq.map(|building| GameAction::CommandAll { building }).into_iter().collect());
        }
        if let Some(rest) = cmd.strip_prefix("ShowFloater ") {
            match rest.trim() {
                "1" => {
                    let v = ui.uvars.get_bool("UIGroupFloaterIsOpen");
                    ui.uvars.set_bool("UIGroupFloaterIsOpen", !v);
                }
                "2" => {
                    let v = ui.uvars.get_bool("UIAbilityFloaterIsOpen");
                    ui.uvars.set_bool("UIAbilityFloaterIsOpen", !v);
                }
                _ => {}
            }
            return Some(Vec::new());
        }
        if let Some(rest) = cmd.strip_prefix("MessageLogAction ") {
            if let Ok(id) = rest.trim().parse::<u32>()
                && let Some((x, y)) = ui.messages.messages.iter().find(|m| m.id == id).and_then(|m| m.location)
            {
                return Some(vec![GameAction::LookAt(Vec2::new(x, y))]);
            }
            return Some(Vec::new());
        }
        // the observer buttons and keys: 0x5F4750 the page (no argument or a
        // bad one: the first), 0x5F4780 only without a local kingdom: no
        // argument clears the view, else a position in the buttons' list
        if let Some(rest) = cmd.strip_prefix("SelectObservingKingdomPage") {
            self.observer_page = rest.trim().parse::<usize>().unwrap_or(0);
            return Some(Vec::new());
        }
        if let Some(rest) = cmd.strip_prefix("SelectObservingKingdom") {
            if !self.observing {
                return Some(Vec::new());
            }
            return Some(match rest.trim() {
                "" => vec![GameAction::ObserveKingdom(None)],
                n => n.parse::<usize>().ok().and_then(|i| self.observer_list.get(i)).map(|k| GameAction::ObserveKingdom(Some(*k))).into_iter().collect(),
            });
        }
        if let Some(rest) = cmd.strip_prefix("AAPlay ") {
            return Some(self.action(rest).into_iter().collect());
        }
        // the idle buttons (0x623520): "CycleSelection <kind>"
        if let Some(rest) = cmd.strip_prefix("CycleSelection") {
            return Some(match rest.trim() {
                "0" => vec![GameAction::CycleContext { backward: false }],
                "100" => vec![GameAction::CycleContext { backward: true }],
                "1" => vec![GameAction::CycleIdle(1)],
                "2" => vec![GameAction::CycleIdle(2)],
                _ => Vec::new(),
            });
        }
        // the owned displays' toggles and close buttons
        if self.panels.command(ui, cmd) {
            return Some(Vec::new());
        }
        // the formation buttons (0x628490): "FormationChange <id> "
        if let Some(rest) = cmd.strip_prefix("FormationChange") {
            return Some(rest.trim().parse::<usize>().ok().map(GameAction::SetFormation).into_iter().collect());
        }
        // the general ability buttons (CommandUseFactionAbility 0x612750)
        if let Some(rest) = cmd.strip_prefix("UseFactionAbility") {
            return Some(rest.trim().parse::<usize>().ok().and_then(|i| super::abilities::command(ui, &self.abilities, i)).into_iter().collect());
        }
        // a mini's portrait (0x6277E0): that object alone
        if let Some(rest) = cmd.strip_prefix("DisplayObjectSelect ") {
            let gtid = rest.split_whitespace().next().and_then(|g| g.parse::<u32>().ok());
            return Some(gtid.map(GameAction::SelectThing).into_iter().collect());
        }
        // a mini's RetreatRoutButton (0x62E9C0): "ActorCommand <ids> <gtid>", the
        // command for that one organization (0x612A70, Facing +0x3C)
        if let Some(rest) = cmd.strip_prefix("ActorCommand ") {
            let mut words = rest.split_whitespace();
            if let (Some(ids), Some(gtid)) = (words.next(), words.next().and_then(|g| g.parse::<u32>().ok())) {
                return Some(match ids {
                    "retreat" => vec![GameAction::TargetFor { gtid, order: TargetOrder::Run }],
                    "rout" => vec![GameAction::OrderFor { gtid, order: aa_play::orders::ActorOrder::Rout }],
                    _ => Vec::new(),
                });
            }
        }
        Some(match cmd {
            // ControlPanel ButtonMenu -> the in-game menu (0x5C0C40)
            "OpenGameMenuDialog" => {
                self.open_menu(ui);
                vec![GameAction::SetPaused(true)]
            }
            "ReturnToGame" => {
                self.close_menu(ui);
                vec![GameAction::SetPaused(false)]
            }
            "DisplayConnectionStatus" => {
                self.connections.show(ui);
                vec![]
            }
            connection::CLOSE => vec![],
            "GamePause" => vec![GameAction::TogglePause],
            // ControlPanel ButtonSupplyBorder / ctrl-s: UVar
            // ViewShowZoneFriendlySupply (the button shows it selected,
            // game_interface_update)
            "ToggleShowZoneSupply" => {
                let on = ui.uvars.get_bool("ViewShowZoneFriendlySupply");
                ui.uvars.set_bool("ViewShowZoneFriendlySupply", !on);
                vec![]
            }
            "SpeedUp" => vec![GameAction::SpeedUp],
            "SpeedDown" => vec![GameAction::SpeedDown],
            _ => return None,
        })
    }

    fn action(&mut self, rest: &str) -> Option<GameAction> {
        let mut it = rest.split_whitespace();
        let verb = it.next()?;
        let arg = it.next().and_then(|s| s.parse::<u32>().ok());
        let arg2 = it.next().and_then(|s| s.parse::<u32>().ok());
        match verb {
            "recruit_page" => {
                self.set_page(ActionPage::Recruit(arg?));
                None
            }
            "recruit_location_page" => {
                self.set_page(ActionPage::RecruitLocation(arg?));
                None
            }
            "recruit_at" => Some(GameAction::Target(TargetOrder::RecruitAt(arg?, arg2?))),
            "recruit_back" => {
                let cancel_armed = matches!(self.page, ActionPage::RecruitLocation(_) | ActionPage::Construct);
                self.set_page(ActionPage::Main);
                cancel_armed.then_some(GameAction::CancelTarget)
            }
            "research_page" => {
                self.set_page(ActionPage::Research(arg?));
                None
            }
            // A purchase returns the selected building to its normal buttons
            // immediately. Its production queue stays active. Both mouse and
            // keyboard dispatch use this path. A location order still needs
            // the map click, and cancelling a queue entry is a separate action.
            "recruit" | "research" => {
                let (building, item) = (arg?, arg2?);
                self.set_page(ActionPage::Main);
                Some(if verb == "recruit" {
                    GameAction::Recruit { building, def: item }
                } else {
                    GameAction::Research { building, index: item as usize }
                })
            }
            "cancel_recruit" => Some(GameAction::CancelRecruit { building: arg?, index: arg2? as usize }),
            "stop" => Some(GameAction::Stop),
            "kill" => Some(GameAction::Target(TargetOrder::Attack)),
            "move" => Some(GameAction::Target(TargetOrder::Move)),
            "retreat" => Some(GameAction::Target(TargetOrder::Run)),
            "guard" => Some(GameAction::Target(TargetOrder::Guard)),
            "explore" => Some(GameAction::Target(TargetOrder::Explore)),
            "bombard" => Some(GameAction::Target(TargetOrder::Bombard)),
            "repair" => Some(GameAction::Target(TargetOrder::Repair)),
            "construct_page" => {
                self.set_page(ActionPage::Construct);
                None
            }
            "construct" => Some(GameAction::Target(TargetOrder::Construct(arg?))),
            "air_attack" => Some(GameAction::Target(TargetOrder::AirAttack(arg?))),
            "air_recon" => Some(GameAction::Target(TargetOrder::AirRecon(arg?))),
            // TellHQAttachCycle 0x57B0A0: no target, the next HQ.
            "hq_attach" => Some(GameAction::Order(aa_play::orders::ActorOrder::HqCycle)),
            // rout (8): the command mask's bit 8, while engaged (0x521E10).
            "rout" => Some(GameAction::Order(aa_play::orders::ActorOrder::Rout)),
            "escort_on" => Some(GameAction::Order(aa_play::orders::ActorOrder::Escort { on: true })),
            "escort_off" => Some(GameAction::Order(aa_play::orders::ActorOrder::Escort { on: false })),
            // 0x4ED360 cases 0x25 / 0x26: the selection's group behaviour.
            "group_behavior_enable" => Some(GameAction::Order(aa_play::orders::ActorOrder::GroupBehavior { enable: true, boolean: None })),
            "group_behavior_disable" => Some(GameAction::Order(aa_play::orders::ActorOrder::GroupBehavior { enable: false, boolean: None })),
            // construction_cancel (19), 0x565860: bit 19 of the mask, 0x565140.
            "construction_cancel" => Some(GameAction::Order(aa_play::orders::ActorOrder::ConstructionCancel)),
            "hq_detach" => Some(GameAction::Detach { org: arg? }),
            "unpack" => Some(GameAction::Target(TargetOrder::Deploy(arg?))),
            "pack" => Some(GameAction::Pack { building: arg? }),
            "set_rally_point" => Some(GameAction::Target(TargetOrder::Rally(arg?))),
            "sell" => Some(GameAction::Sell { building: arg? }),
            "command_all" => Some(GameAction::CommandAll { building: arg? }),
            "disband" => Some(GameAction::Disband),
            "team_page" => {
                self.set_page(ActionPage::Team);
                None
            }
            "team_command" => Some(GameAction::Target(TargetOrder::TeamFlare(self.team_commands.get(arg? as usize)?.flare()?))),
            "team_back" => {
                self.set_page(ActionPage::Main);
                Some(GameAction::CancelTarget)
            }
            "command_cancel" => {
                if matches!(self.page, ActionPage::RecruitLocation(_) | ActionPage::Construct | ActionPage::Team) {
                    self.set_page(ActionPage::Main);
                }
                Some(GameAction::CancelTarget)
            }
            _ => None,
        }
    }

    fn menu_widget() -> Widget {
        let w = |c: C, n: &str| Widget::new(c, n, false);
        let mut d = Widget::new(C::TopLevel, "UI/Game/game_menu.tgi:GameMenuDialog", true);
        d.add_child(w(C::Label, "GamePausedLabel"));
        d.add_child(Widget::push_button("ButtonOptions", false, "OptionsDialog"));
        d.add_child(Widget::push_button("ButtonLoad", false, "GameLoadDialog"));
        d.add_child(Widget::push_button("ButtonSave", false, "GameSaveDialog"));
        let mut finished = w(C::PushButton, "ButtonFinished");
        finished.command = Some("RequestFinishedConfirm".into());
        finished.add_child(w(C::Label, "Client"));
        d.add_child(finished);
        d.add_child(Widget::push_button("ButtonQuit", false, "QuitConfirm"));
        d.add_child(Widget::push_button("ButtonConnectionStatus", false, "DisplayConnectionStatus"));
        d.add_child(Widget::push_button("ButtonReturnToGame", false, "ReturnToGame"));
        d
    }

    /// The in-game menu dialog (`0x5C0C40` -> `0x61D3B0`, Init `0x61D5D0`).
    pub(super) fn open_menu(&mut self, ui: &mut Ui) {
        if self.menu_open {
            return;
        }
        self.chat.close(ui);
        self.dialogs.poll(ui);
        if let Some(menu) = self.dialogs.menu.as_deref() {
            ui.connect(menu.clone());
        } else {
            aa_ui::screens::show(ui, Self::menu_widget());
        }
        // the leave-game button's text by the game state (host, single
        // player against computer opponents); no connection status offline
        // (0x774C80: a film host's is End Film; Load stays disabled, 0x76AD40)
        let key = if self.in_film {
            "#ui_game_menu_leave_game_host_film"
        } else if self.game_over {
            "#ui_game_menu_leave_game_host_game_over"
        } else {
            "#ui_game_menu_leave_game_host_game_not_over_only_human_vs_ai_left"
        };
        let text = ui.strings.resolve(key);
        ui.set_label("GameMenuDialog/ButtonFinished", &text);
        // Only live, single-player custom battles can be resumed.
        for button in ["GameMenuDialog/ButtonLoad", "GameMenuDialog/ButtonSave"] {
            ui.with_widget(button, |w| w.set_enabled(self.battle_files_enabled));
        }
        ui.with_widget("GameMenuDialog/ButtonConnectionStatus", |w| w.set_enabled(self.connections.enabled()));
        ui.layout();
        self.menu_open = true;
    }

    fn close_menu(&mut self, ui: &mut Ui) {
        if self.menu_open {
            ui.disconnect("GameMenuDialog");
            ui.layout();
            self.menu_open = false;
        }
    }

    pub fn menu_open(&self) -> bool {
        self.menu_open
    }

    pub fn chat_open(&self) -> bool {
        self.chat.is_open()
    }

    /// Returns `(battle_files_enabled, connection_status_enabled, leave_button_label)`
    /// mirroring the exact original `GameMenuDialog` state in `open_menu`.
    pub fn pause_menu_state(&self, ui: &Ui) -> (bool, bool, String) {
        let key = if self.in_film {
            "#ui_game_menu_leave_game_host_film"
        } else if self.game_over {
            "#ui_game_menu_leave_game_host_game_over"
        } else {
            "#ui_game_menu_leave_game_host_game_not_over_only_human_vs_ai_left"
        };
        (
            self.battle_files_enabled,
            self.connections.enabled(),
            ui.strings.resolve(key),
        )
    }

    pub fn abilities(&self) -> &[aa_play::special_ops::AbilityView] {
        &self.abilities
    }

    pub fn ability_tips(&self) -> &[(String, String)] {
        &self.ability_tips
    }

    /// The objectives, technology, message log and politics displays.
    /// A technology's picture and the text key that explains it.
    pub fn research_look(&self, property: &str) -> Option<(String, String)> {
        self.research_art.get(&property.to_ascii_lowercase()).map(|a| (a.icon.clone(), a.description.clone()))
    }

    pub fn panels(&self) -> &super::panels::Panels {
        &self.panels
    }

    pub fn toggle_panel(&mut self, ui: &mut Ui, panel: super::panels::Panel) {
        self.panels.toggle_alone(ui, panel);
    }

    /// Read-only view of the live 1..10 control groups mirrored from `input::Selecting`.
    pub fn groups(&self) -> &[Vec<Unit>] {
        &self.groups
    }

    /// Whether the team flare/command action page (`GoToTeamCommands`) is currently open.
    pub fn team_page_open(&self) -> bool {
        self.page == ActionPage::Team
    }

    /// Read-only view of the loaded `resources.tgi` resource registry order.
    pub fn resources(&self) -> &[HudResource] {
        &self.resources
    }

    /// Resolve a concise uppercase hotkey label (`A`, `S`, `H`, `R`, `DEL`, ...) for action grid slot `slot`.
    fn action_hotkey_label(&self, slot: usize, native_cmd: Option<&str>) -> String {
        use aa_ui::hotkeys::{KEY_NAMES, key_flag};
        let suppressed_wasd = |code: u32, flags: u32| -> bool {
            self.wasd_pan_active
                && (flags & (key_flag::CTRL | key_flag::ALT)) == 0
                && matches!(code, 0x41 | 0x44 | 0x53 | 0x57)
        };
        let fmt_key = |code: u32, flags: u32| -> String {
            let name = KEY_NAMES
                .iter()
                .find(|(_, c)| *c == code)
                .map(|(n, _)| *n)
                .unwrap_or("");
            let lower = name.to_ascii_lowercase();
            let short = match lower.as_str() {
                "escape" | "esc" => "ESC",
                "delete" => "DEL",
                "space" => "SPC",
                "backspace" => "BS",
                "enter" | "return" => "ENT",
                "tab" => "TAB",
                "insert" => "INS",
                "pause" => "PAU",
                "leftbracket" | "[" => "[",
                "rightbracket" | "]" => "]",
                other => other,
            };
            let upper = short.to_ascii_uppercase();
            if upper.len() > 3 {
                return String::new();
            }
            if flags & key_flag::CTRL != 0 {
                format!("^{upper}")
            } else if flags & key_flag::ALT != 0 {
                if upper.len() == 1 {
                    format!("A+{upper}")
                } else {
                    upper
                }
            } else {
                upper
            }
        };
        let widget_name = format!("ActionButtonsButton_{slot}");
        if let Some(b) = self
            .hotkeys
            .list(&widget_name)
            .iter()
            .find(|b| b.flags & key_flag::DOWN != 0 && !suppressed_wasd(b.code, b.flags))
        {
            let lbl = fmt_key(b.code, b.flags);
            if !lbl.is_empty() {
                return lbl;
            }
        }
        if let Some(cmd) = native_cmd {
            let mut best: Option<&aa_ui::hotkeys::Binding> = None;
            for b in self.hotkeys.list("game") {
                if b.flags & key_flag::DOWN == 0
                    || suppressed_wasd(b.code, b.flags)
                    || !b.command.eq_ignore_ascii_case(cmd)
                {
                    continue;
                }
                let unmodified = (b.flags & (key_flag::CTRL | key_flag::ALT | key_flag::SHIFT)) == 0;
                let replace = match best {
                    None => true,
                    Some(prev) => {
                        let prev_unmod = (prev.flags & (key_flag::CTRL | key_flag::ALT | key_flag::SHIFT)) == 0;
                        (unmodified && !prev_unmod) || (unmodified == prev_unmod && b.priority > prev.priority)
                    }
                };
                if replace {
                    best = Some(b);
                }
            }
            if let Some(b) = best {
                return fmt_key(b.code, b.flags);
            }
        }
        String::new()
    }

    pub fn battle_files_enabled(&self) -> bool {
        self.battle_files_enabled
    }

    /// The modifiers held with this frame's keys (alt, shift, ctrl).
    pub fn set_key_modifiers(&mut self, ctrl: bool, shift: bool, alt: bool) {
        use aa_ui::hotkeys::key_flag;
        self.key_modifiers = if ctrl { key_flag::CTRL } else { 0 } | if shift { key_flag::SHIFT } else { 0 } | if alt { key_flag::ALT } else { 0 };
    }

    /// Sync whether WASD camera panning currently owns unmodified `W`/`A`/`S`/`D` keys.
    pub fn set_wasd_pan_active(&mut self, active: bool) {
        if self.wasd_pan_active != active {
            self.wasd_pan_active = active;
            self.inputs = None;
        }
    }

    /// Returns true while WASD camera panning suppresses unmodified `W`/`A`/`S`/`D` hotkeys.
    pub fn wasd_pan_active(&self) -> bool {
        self.wasd_pan_active
    }

    /// 0x40FCA0 for the Game interface's hotkeys: ACTION | VERIFY holds
    /// while a shown, enabled action button carries the command (0x5F5710,
    /// `_wcsicmp`); DEV, EDITORDEV, EDITBOX, ALLOW_CHEATS and TESTMODE do
    /// not hold in a battle of this client (no developer mode, no edit box
    /// in the Game interface's list, no cheats, not the test mode);
    /// FORMATION | VERIFY compares the formation buttons' commands, which
    /// no shipped hotkey uses.
    fn hotkey_context(&self, flags: u32, command: &str) -> bool {
        use aa_ui::hotkeys::context_flag as cf;
        if flags & (cf::DEV | cf::EDITORDEV | cf::EDITBOX | cf::ALLOW_CHEATS | cf::TESTMODE) != 0 {
            return false;
        }
        if flags & cf::VERIFY != 0 {
            if flags & cf::ACTION != 0 {
                return self.slot_native.iter().flatten().any(|c| c.eq_ignore_ascii_case(command));
            }
            if flags & cf::FORMATION != 0 {
                return false;
            }
        }
        true
    }

    /// 0x497220 + 0x5EFAB0 for the widgets the battle hotkeys name: the
    /// Game interface, the shown formation buttons, the shown, enabled
    /// action buttons and the control panel's display buttons.
    fn hotkey_widget_active(&self, widget: &str) -> bool {
        let numbered = |prefix: &str| widget.get(..prefix.len()).filter(|p| p.eq_ignore_ascii_case(prefix)).and_then(|_| widget[prefix.len()..].parse::<usize>().ok());
        if widget.eq_ignore_ascii_case("game") {
            return true;
        }
        if let Some(i) = numbered("ActionButtonsButton_") {
            return self.slot_commands.get(i).is_some_and(Option::is_some) && self.slot_enabled.get(i).copied().unwrap_or(false);
        }
        if let Some(f) = self.formation_widget {
            if let Some(i) = numbered(&format!("{f}_")) {
                return i < self.formation_tips.len();
            }
        }
        ["ButtonObjectives", "ButtonTechnology", "ButtonMessageLog", "ButtonPolitics"].iter().any(|w| w.eq_ignore_ascii_case(widget))
    }

    /// A key press in the battle (0x5EFC70 over the hotkey table,
    /// aa_ui::hotkeys): the widgets' own hotkeys (a press of the formation
    /// buttons, the action buttons of the visual configurations, the
    /// control panel's display buttons), then the Game interface's list
    /// (Find 0x40A610: the VERIFY hotkeys of the action buttons shown, the
    /// priorities of the observer and team keys). A command of the Game
    /// interface's list runs as the action button carrying it would run it;
    /// a command this client has no handler for leaves the key to the
    /// camera and group keys.
    pub fn hotkey(&mut self, ui: &mut Ui, key: KeyCode) -> Option<Vec<GameAction>> {
        use aa_ui::hotkeys::{Fire, key_flag};
        // When WASD camera panning is active, unmodified W/A/S/D belong to camera
        // panning so panning never fires Attack (A), Stop (S), or other WASD orders.
        // Ctrl/Alt-modified chords (e.g. Ctrl+S supply border) still pass through.
        if self.wasd_pan_active
            && (self.key_modifiers & (key_flag::CTRL | key_flag::ALT)) == 0
            && matches!(key, KeyCode::KeyW | KeyCode::KeyA | KeyCode::KeyS | KeyCode::KeyD)
        {
            return None;
        }
        let code = virtual_key(key)?;
        let flags = key_flag::DOWN | self.key_modifiers;
        let mut pressed: Option<String> = None;
        {
            let buttons = self.hotkeys.widgets().filter(|w| !w.eq_ignore_ascii_case("game") && !w.eq_ignore_ascii_case("root")).map(str::to_string).collect::<Vec<_>>();
            for w in buttons {
                if let Some(Fire::Press(p)) = self.hotkeys.key_event(&w, code, flags, |f, c| self.hotkey_context(f, c), |x| self.hotkey_widget_active(x)) {
                    pressed = Some(p);
                    break;
                }
            }
        }
        if let Some(widget) = pressed {
            let numbered = |prefix: &str| widget.get(..prefix.len()).filter(|p| p.eq_ignore_ascii_case(prefix)).and_then(|_| widget[prefix.len()..].parse::<usize>().ok());
            if let Some(i) = numbered("ActionButtonsButton_") {
                let cmd = self.slot_commands.get(i).cloned().flatten()?;
                return self.command(ui, &cmd);
            }
            if let Some(i) = self.formation_widget.and_then(|f| numbered(&format!("{f}_"))) {
                self.heard.push(format!("FormationChange {i}"));
                return Some(vec![GameAction::SetFormation(i)]);
            }
            // F1..F4: the control panel's display buttons
            if self.panels.hotkey(ui, key) {
                if let Some(cmd) = super::panels::Panels::hotkey_command(key) {
                    self.heard.push(cmd.to_string());
                }
                return Some(Vec::new());
            }
            return None;
        }
        let fire = self.hotkeys.key_event("game", code, flags, |f, c| self.hotkey_context(f, c), |x| self.hotkey_widget_active(x));
        let Some(Fire::Command(cmd)) = fire else { return None };
        // an action button's command: the button's own
        let slot = self.slot_native.iter().position(|c| c.as_deref().is_some_and(|c| c.eq_ignore_ascii_case(&cmd)));
        let run = match slot {
            Some(i) => self.slot_commands.get(i).cloned().flatten()?,
            None => cmd,
        };
        self.command(ui, &run)
    }

    /// The action slots' commands of this frame (the script's button flash).
    pub fn slot_command_list(&self) -> Vec<Option<String>> {
        self.slot_commands.clone()
    }

    pub(super) fn set_groups(&mut self, groups: &[Vec<Unit>]) {
        if self.groups != groups {
            self.groups.resize_with(groups.len(), Vec::new);
            self.groups.clone_from_slice(groups);
            self.inputs = None;
        }
    }

    /// The widget under the pointer: an action button's command is
    /// previewed in the economic impact bar.
    pub fn set_hover(&mut self, path: Option<&str>) {
        self.hovered = path.and_then(|p| {
            let at = p.find("ActionButtons/ActionButtonsButton")? + "ActionButtons/ActionButtonsButton".len();
            let i = match p[at..].strip_prefix('#') {
                Some(n) => n.split('/').next()?.parse::<usize>().ok()?,
                None => 0,
            };
            Some(i)
        });
    }

    /// Set the hovered tactical command slot directly from the Modern HUD so the
    /// live `ModernEconomyImpact` projection bar stays in 1:1 parity with Legacy.
    pub fn set_modern_hover(&mut self, slot: Option<usize>) {
        self.hovered = slot;
    }

    /// The structure being placed (the placement mode) and whether it is a
    /// construct item, previewed in the economic impact bar. Entering the
    /// construct placement closes the construct page (`0x5F85A0` ->
    /// `0x5F5300` releases the page command).
    pub fn set_placing(&mut self, placing: Option<(aa_play::DefId, bool)>) {
        if placing.is_some_and(|(_, construct)| construct) && self.page == ActionPage::Construct {
            self.set_page(ActionPage::Main);
        }
        self.placing = placing;
    }

    /// The tooltip (name, text) of an action button slot / formation button
    /// widget path, for the tooltip module.
    pub fn tooltip(&self, path: &str) -> Option<(String, String)> {
        let index = |seg: &str| -> Option<usize> {
            let at = path.find(seg)? + seg.len();
            let rest = &path[at..];
            if let Some(n) = rest.strip_prefix('#') {
                n.split('/').next()?.parse().ok()
            } else {
                Some(0)
            }
        };
        if path.contains("ActionButtons/ActionButtonsButton") {
            let i = index("ActionButtonsButton")?;
            return (self.hovered == Some(i)).then(|| self.slot_tip.clone()).flatten();
        }
        if path.contains("FormationButtons/FormationButton") {
            let i = index("FormationButtons/FormationButton")?;
            return self.formation_tips.get(i).cloned();
        }
        // the general ability items (0x6081B0)
        if let Some(i) = super::abilities::item_index(path) {
            return self.ability_tips.get(i).cloned();
        }
        None
    }
}

/// A kingdom's economy line (`0x4E7200`): every resource that is not a
/// limit provider, two spaces apart, a limited one as `0x5C8F10` (used /
/// the provider's amount), the others as `0x5C9830` (net income, with the
/// stock for a stockpiled one), then the commander's experience
/// (`0x4CE5F0` -> `0x4CE3A0`: the experience glyph, balance / maximum).
fn describe_economy(ui: &Ui, resources: &[HudResource], w: &World, of: aa_play::KingdomId) -> String {
    let Some(k) = w.kingdoms.iter().find(|k| k.id == of) else { return String::new() };
    let n = resources.len();
    let index = |ids: &str| resources.iter().position(|r| r.ids.eq_ignore_ascii_case(ids));
    let (mut production, mut upkeep, mut stock) = (vec![0.0f32; n], vec![0.0f32; n], vec![0.0f32; n]);
    for (ids, i) in [("money", aa_play::data::MONEY), ("ammo", aa_play::data::AMMO), ("oil", aa_play::data::OIL)] {
        if let Some(j) = index(ids) {
            production[j] = k.income[i];
            stock[j] = k.stockpile[i];
        }
    }
    for ids in ["unit_limit_provided", "unit_limit_consumed", "building_limit_provided", "building_limit_consumed"] {
        if let (Some(j), Some((p, c))) = (index(ids), aa_play::economy::rates(w, of, ids)) {
            production[j] = p;
            upkeep[j] = c;
        }
    }
    let invalid = ui.uvars.get_point3("UIColorOptionInvalid");
    let mut s = String::new();
    for (i, r) in resources.iter().enumerate() {
        if r.limit_provider {
            continue;
        }
        if !s.is_empty() {
            s.push_str("  ");
        }
        let icon = ui.strings.glyphs.get(r.icon.to_ascii_lowercase().as_str()).copied().map(|c| c as u32).unwrap_or(0);
        if r.kind == 2 {
            let j = r.limited_by.unwrap_or(i);
            s.push_str(&aa_ui::hud::limit_text(icon, upkeep[i], production[j], invalid));
        } else {
            s.push_str(&aa_ui::hud::resource_text(icon, production[i] - upkeep[i], invalid, r.kind == 0, stock[i]));
        }
    }
    if let Some((value, max)) = aa_play::special_ops::experience(w, of) {
        let glyph = ui.avars.float("FontFactionExperienceGlyphIndex").map(|v| v as u32).unwrap_or(0);
        let mut t = match char::from_u32(glyph).filter(|_| glyph != 0) {
            Some(c) => format!("{c} {value:.0}"),
            None => format!("{value:.0}"),
        };
        if max >= 0.0 {
            t.push_str(&format!("/{max:.0}"));
        }
        s.push_str(&t);
    }
    s
}

/// The structure of a deployed division HQ organization: its living member
/// building with the recruit component (the HQ organization itself has
/// none).
fn hq_structure(w: &World, org: &aa_play::Organization) -> Option<aa_play::ActorId> {
    w.data.def(org.def).max_attachments?;
    org.members
        .iter()
        .copied()
        .find(|m| w.actor(*m).is_some_and(|a| a.alive && !a.removed && w.data.def(a.def).class == Some(DefClass::Building) && !w.data.def(a.def).recruits.is_empty()))
}

/// CommandAll (0x5F8A20, 0x60CCD0) follows the HQ component. A packed
/// division still commands its attachments through its living truck.
/// Keep this separate from structure-only production and queue commands.
fn selected_hq(b: &Battle) -> Option<aa_play::ActorId> {
    let [unit] = b.selection.as_slice() else { return None };
    let w = &b.world;
    let id = aa_play::ids::target_actor(w, *unit)?;
    let a = w.actor(id).filter(|a| a.alive && !a.removed && a.kingdom == Some(b.local))?;
    (aa_play::production::hq_org(w, id).is_some()
        || w.data.def(a.def).has_component("HQComponent")
        || w.orgs.iter().any(|o| o.alive && o.hq == Some(id))).then_some(id)
}

/// DenizenGroup behaviour bits (denizen +0x38 capability, +0x3C readiness):
/// AIR_OFFENSIVE (air_attack) and AIR_RECON (air_recon).
const AIR_OFFENSIVE: u32 = aa_play::denizen::AIR_OFFENSIVE;
const AIR_RECON: u32 = aa_play::denizen::AIR_RECON;

/// The denizen's capability (+0x38, `0x567F80(0)` / `0x567FA0(0)`).
fn air_capable(w: &World, actor: aa_play::ActorId, bit: u32) -> bool {
    w.books.actor(actor).and_then(|b| b.denizen.as_ref()).is_some_and(|d| d.behaviors & bit != 0)
}

/// The command mask bit of air_attack (0x19) / air_recon (0x1A)
/// (`0x569C70`: the capability and the readiness +0x3C, which `0x5696B0`
/// rebuilds from the aircraft at home; aa-play `denizen::enabled`).
fn air_ready(w: &World, actor: aa_play::ActorId, bit: u32) -> bool {
    let command = if bit == AIR_OFFENSIVE { aa_play::denizen::COMMAND_AIR_ATTACK } else { aa_play::denizen::COMMAND_AIR_RECON };
    aa_play::denizen::enabled(w, actor, command)
}

/// The one selected own structure (building or deployed HQ organization).
fn selected_structure(b: &Battle) -> Option<aa_play::ActorId> {
    let w = &b.world;
    match b.selection.as_slice() {
        [Unit::Actor(id)] => w.actor(*id).filter(|a| a.kingdom == Some(b.local)).map(|a| a.id),
        [Unit::Org(o)] => w.orgs.get(*o as usize).filter(|o| o.alive && o.kingdom == b.local).and_then(|o| hq_structure(w, o)),
        _ => None,
    }
}

/// The structures the selected own organizations can build (`0x4D4CF0`):
/// each member with a builder list (ActorData +0x504, `Def::builds`) and a
/// mover (`0x530510` gives construct only with one) adds the structures
/// it lists that are not in the list yet, each at the list's head (the
/// member's own list is itself head-built, so one member keeps the
/// authored order).
fn construct_list(w: &World, orgs: &[&aa_play::Organization]) -> Vec<aa_play::DefId> {
    let mut list: Vec<aa_play::DefId> = Vec::new();
    for o in orgs {
        for m in o.members.iter().filter_map(|m| w.actor(*m)).filter(|a| a.alive && !a.removed) {
            let d = w.data.def(m.def);
            if !d.has_component("MoverComponent") {
                continue;
            }
            for s in d.builds.iter().rev() {
                if !list.contains(s) {
                    list.insert(0, *s);
                }
            }
        }
    }
    list
}

/// A queue entry as the HUD shows it.
struct QueueEntry {
    def: aa_play::DefId,
    /// The item reserves an HQ attachment (shown in the HQ slots).
    attaches: bool,
    /// Index in the building's queue (CancelRecruit).
    index: usize,
    /// `0x5889B0` for the head (1 - (deadline - now or pause) / duration),
    /// 0 for the waiting ones.
    progress: f32,
    /// A research item (queue kind 1): its property id.
    research: Option<String>,
}

fn queue_items(w: &World, building: aa_play::ActorId) -> Vec<QueueEntry> {
    let Some(q) = w.books.actor(building).map(|b| &b.queue) else { return Vec::new() };
    queue_entries(q, w.time)
}

fn queue_entries(q: &aa_play::books::Queue, time: f32) -> Vec<QueueEntry> {
    let now = q.paused_at.unwrap_or(time);
    q.items
        .iter()
        .enumerate()
        .map(|(i, it)| QueueEntry {
            def: it.def,
            attaches: it.attaches,
            index: i,
            progress: if i == 0 && q.deadline > 0.0 && q.duration > 0.0 {
                (1.0 - (q.deadline - now) / q.duration).clamp(0.0, 1.0)
            } else {
                0.0
            },
            research: it.research.clone(),
        })
        .collect()
}

/// 0x4D1510 walks states in registry order and only replaces the current
/// name when another state has strictly higher priority.
fn display_state<'a>(states: impl IntoIterator<Item = &'a str>, defs: &std::collections::BTreeMap<String, aa_play::data::ActorStateDef>) -> Option<&'a str> {
    let mut best = None;
    for state in states {
        let priority = defs.get(state).map_or(0, |d| d.priority);
        if best.is_none_or(|(p, _)| priority > p) {
            best = Some((priority, state));
        }
    }
    best.map(|(_, state)| state)
}

/// `supply` false: whoever asks may not know that it is out of supply.
fn unit_state(w: &World, unit: Unit, supply: bool) -> Option<&'static str> {
    use aa_play::orders::mask::{state_bits, state_names};
    // Reuse the command mask's Mind and production states, including walks
    // to a work site, guard sub-states and the active queue head.
    let states = state_names(state_bits(w, unit));
    let extra = match unit {
        Unit::Org(o) => aa_play::combat::org_state(w, o)
            .is_some_and(|c| c.initialized && c.entrenched)
            .then_some("organization_entrenched"),
        Unit::Actor(id) => {
            let a = w.actor(id)?;
            // For commands, production::busy also blocks a disabled structure
            // as if unpacking. Body +0x104 bit 7 (0x561F12) is a distinct label.
            Some(if w.books.actor(id).is_some_and(|b| b.disabled && b.deploy.is_none()) {
                "disabled"
            } else if matches!(a.order, aa_play::Order::Attack { .. }) {
                "mind_attacking"
            } else if matches!(a.order, aa_play::Order::Move { .. } | aa_play::Order::Deploy { .. }) || aa_play::movement::actor_moving(w, id) {
                "mind_moving"
            } else {
                "mind_resting"
            })
        }
    };
    let states = states.filter(|s| extra != Some("disabled") || !matches!(*s, "structure_unpacking" | "structure_packing" | "mind_unpacking"))
        .filter(|s| supply || *s != "out_of_supply");
    display_state(states.chain(extra), &w.data.actor_states)
}

/// 0x62E3B0 reads live combat values. Morale and its breakpoint are
/// points, while the bar and marker expect fractions of maximum morale.
fn regiment_bars(morale: f32, combat: Option<&aa_play::combat::OrgCombat>) -> ((f32, f32), (f32, f32)) {
    let Some(c) = combat.filter(|c| c.initialized) else {
        return ((morale.clamp(0.0, 1.0), 0.0), (1.0, 1.0));
    };
    let bars = if c.morale_max > 0.0 {
        ((morale / c.morale_max).clamp(0.0, 1.0), (c.breakpoint / c.morale_max).clamp(0.0, 1.0))
    } else {
        (1.0, 0.0)
    };
    (bars, (c.attack_efficiency, c.attack_efficiency_desired))
}

/// The selected thing can use a faction portrait or another thing's
/// portrait (e.g. a paratrooper officer uses the infantry portrait).
/// Both references are Thing IDs, including on campaign-only factions.
pub(super) fn portrait_model(w: &World, def: &aa_play::Def, owner: Option<aa_play::KingdomId>) -> Option<String> {
    let lookup = |id: &str| w.data.find(id).and_then(|d| w.data.def(d).model.clone());
    let faction = owner.filter(|_| def.show_faction_portrait)
        .and_then(|k| aa_play::special_ops::general(w, k))
        .and_then(|g| g.portrait.as_deref()).and_then(lookup);
    faction.or_else(|| def.portrait_ids.as_deref().and_then(lookup)).or_else(|| def.model.clone())
}

fn actor_values(w: &World, a: &aa_play::Actor, strings: Option<&aa_ui::resources::StringTable>) -> aa_ui::hud::DisplayValues {
    use aa_ui::hud::{DisplayValues, NumericValue};
    let def = w.data.def(a.def);
    let attack = def.weapons.iter().filter(|ability| ability.damage > 0.0).filter_map(|ability| {
        let icon = ability.display_icon.clone()?;
        let tooltip = strings.map(|s| s.resolve(&ability.display_name)).unwrap_or_default();
        Some(NumericValue { icon, value: aa_play::combat::display_power(w, a, ability).round() as i32, tooltip })
    }).take(5).collect();
    let defense = def.defense_icon.as_ref().map(|icon| NumericValue {
        icon: icon.clone(),
        value: aa_play::combat::display_defense(w, a).round() as i32,
        tooltip: strings.map(|s| s.resolve("#template_game_DefenseValues_ToolTip")).unwrap_or_default(),
    });
    DisplayValues { attack, defense }
}

pub(crate) fn body_maximum(w: &World, a: &aa_play::Actor) -> f32 {
    w.combat.actor(a.id)
        .filter(|c| c.initialized && c.max_health > 0.0)
        .map_or_else(|| aa_play::production::max_health(w, a.kingdom, a.def), |c| c.max_health)
}

fn morale_maximum(w: &World, id: aa_play::OrgId) -> f32 {
    aa_play::combat::org_state(w, id).filter(|c| c.initialized).map_or(0.0, |c| c.morale_max)
}

/// 0x62D520 / 0x578AD0: a vacant, assigned slot keeps its definition and
/// displays the accumulated replacement points. An unused layout entry has
/// no icon and doesn't count towards the attachment's health.
fn member_slot(w: &World, org: &aa_play::Organization, i: usize) -> Option<(aa_play::DefId, f32, f32, bool)> {
    if let Some(member) = org.members.iter().filter_map(|&m| w.actor(m)).find(|m| m.alive && !m.removed && m.slot == Some(i as u16)) {
        let max = body_maximum(w, member);
        return Some((member.def, (member.health / max.max(1e-6)).clamp(0.0, 1.0), max, false));
    }
    let id = aa_play::production::slot_element(w, org.id, i).filter(|&d| d != aa_play::data::NO_DEF)?;
    let points = w.books.org(org.id).and_then(|b| b.progress.get(i)).copied().unwrap_or(0.0);
    let max = w.data.def(id).health;
    Some((id, (points / max.max(1e-6)).clamp(0.0, 1.0), max, true))
}

/// 0x62D9D0 averages the health fractions of the assigned slots, including
/// casualties at zero until the replacement appears.
fn attachment_health(w: &World, org: &aa_play::Organization) -> f32 {
    let mut count = 0;
    let mut total = 0.0;
    for i in 0..w.data.def(org.def).slots.len() {
        if let Some((_, health, _, replenishing)) = member_slot(w, org, i) {
            count += 1;
            if !replenishing {
                total += health;
            }
        }
    }
    if count == 0 { 0.0 } else { total / count as f32 }
}

/// A regiment's health for the Modern panel: all of its men, as `0x62D9D0`
/// counts them for a division. The leader's alone says nothing once they fell.
fn strength(slots: &[aa_ui::hud::LayoutSlot]) -> Option<f32> {
    let men: Vec<_> = slots.iter().filter_map(|s| s.unit.as_ref()).collect();
    (!men.is_empty()).then(|| men.iter().map(|u| if u.replenishing { 0.0 } else { u.health }).sum::<f32>() / men.len() as f32)
}

fn shows_production(w: &World, local: aa_play::KingdomId, actor: &aa_play::Actor) -> bool {
    matches!(aa_play::setup::relation(w, Some(local), actor.kingdom), aa_play::books::SELF | aa_play::books::FRIEND)
}

/// Intrinsic properties with artwork, keeping the first occurrence of each
/// icon in display order. A regiment and its individual members have distinct
/// PropertiesComponent lists.
fn intrinsic_icons<'a>(
    ids: impl Iterator<Item = &'a String>,
    art: &std::collections::HashMap<String, String>,
) -> Vec<String> {
    let mut icons = Vec::new();
    for id in ids {
        if let Some(icon) = art.get(id) && !icons.contains(icon) {
            icons.push(icon.clone());
        }
    }
    icons
}

/// Mirror the terrain properties used by the battle (0x4D4130 and
/// 0x4CEF10). Only show modifiers that apply to this mover's properties.
fn terrain_icons(w: &World, a: &aa_play::Actor, icons: &std::collections::HashMap<String, String>, out: &mut Vec<String>) {
    let def = w.data.def(a.def);
    if !a.alive || a.removed || def.speed_max <= 0.0 || def.flying {
        return;
    }
    let Some((x, y)) = w.map.cell_of(a.pos.truncate()) else { return };
    let Some(&v) = w.map.cell_variation.get((y * w.map.width + x) as usize) else { return };
    let Some(tile) = w.map.variations.get(v as usize).and_then(|id| w.data.terrain.find(id)) else { return };
    for key in &tile.properties {
        let Some(p) = w.data.property(key) else { continue };
        if p.required_properties.iter().all(|r| def.properties.iter().any(|q| q.eq_ignore_ascii_case(r)))
            && let Some(icon) = icons.get(&key.to_ascii_lowercase())
            && !out.contains(icon)
        {
            out.push(icon.clone());
        }
    }
}

const DISPLAY: &str = "Root/Game/ControlPanel/ObjectDisplay/CompanyDisplay";
const SIMPLE_NODE: &str = "UI/Game/object_display.tgi:ObjectDisplay/SimpleActorDisplay";
/// QueuePanel max_queue_widgets (KKD_MAX_WIDGETS_QUEUE_DISPLAY_BUTTONS 6:
/// the current button and 5 queue buttons), 3 per row when stacked.
const QUEUE_WIDGETS: usize = 6;
const QUEUE_ROW: usize = 3;

fn seg(name: &str, i: usize) -> String {
    if i == 0 { name.to_string() } else { format!("{name}#{i}") }
}

/// Load a code-built widget against the data node `parent`.
fn load_under(ui: &mut Ui, item: &mut Widget, parent: &str) {
    if let Ok(n) = ui.store.node(parent) {
        let strings = ui.strings.clone();
        let resolve = |v: &str| strings.resolve(v);
        let root = std::sync::Arc::new(n.clone());
        item.load(&mut ui.store, Some((&n, &root)), Some(10), &resolve);
    }
}

fn set_decal(ui: &mut Ui, path: &str, texture: Option<String>) {
    ui.with_widget(path, |w| {
        if let Some(aa_ui::ve::ViewElement { kind: aa_ui::ve::VeKind::Decal(d), .. }) = &mut w.sub_ve {
            d.texture = texture;
        }
    });
}

/// SimpleActorDisplay QueuePanel (`0x629F20`): CurrentButton, Progress,
/// Queue with 5 QueueButtons and the QueueMoreIndicator.
fn queue_panel(ui: &mut Ui) -> Widget {
    let w = |c: C, n: &str| Widget::new(c, n, false);
    let button = |n: &str| {
        let mut b = w(C::PushButton, n);
        b.client_name = "UnitButtonDecal".into();
        b.add_child(w(C::Decal, "UnitButtonDecal"));
        b
    };
    let mut p = w(C::Panel, "QueuePanel");
    p.add_child(button("CurrentButton"));
    p.add_child(w(C::StatusBar, "Progress"));
    let mut q = w(C::Panel, "Queue");
    for _ in 1..QUEUE_WIDGETS {
        q.add_child(button("QueueButton"));
    }
    q.add_child(w(C::Decal, "QueueMoreIndicator"));
    p.add_child(q);
    load_under(ui, &mut p, SIMPLE_NODE);
    p
}

/// The selected structure's recruit queue, as the original shows it:
/// * a structure without an HQ organization (the Corps HQ, a factory) has
///   the SimpleActorDisplay QueuePanel (`0x6286F0`): the head item in the
///   CurrentButton with the recruit progress below it (RecruitProgressBar:
///   red, yellow, green), the next ones in the QueueButtons, the
///   QueueMoreIndicator when more are queued than fit; no HQ slots;
/// * a division HQ uses the HQ slots instead (see company_for_building).
/// A research item (queue kind 1) shows its property's action_button_icon
/// (PropertyData +0x30, `0x6286F0`), a recruit its definition's icon
/// (ActorData +0xF0).
/// A queue button cancels its entry (CancelRecruit, the paid cost comes
/// back).
fn recruit_queue(ui: &mut Ui, b: &Battle, research_art: &std::collections::HashMap<String, ResearchArt>) {
    let w = &b.world;
    if ui.widget(DISPLAY).is_none() {
        return;
    }
    // The command selection helper accepts only owned units. The original
    // also shows allied queues, but viewing one does not authorize cancellation.
    let simple = match b.selection.as_slice() {
        [Unit::Actor(id)] => w.actor(*id).filter(|a| {
            w.data.def(a.def).class == Some(DefClass::Building) && aa_play::production::hq_org(w, a.id).is_none()
        }),
        _ => None,
    };
    let lone = simple.is_some();
    let shown = simple.filter(|a| {
        shows_production(w, b.local, a)
            && w.books.actor(a.id).is_some_and(|s| !s.queue.items.is_empty())
    });
    // the structure queue panel
    let qp = format!("{DISPLAY}/QueuePanel");
    if shown.is_some() && ui.widget(&qp).is_none() {
        let p = queue_panel(ui);
        let _ = ui.attach(DISPLAY, p);
        ui.layout();
        // the queue buttons stacked 3 per row (should_queue_stack)
        let g = ui.geo();
        let bw = ui.widget(&format!("{qp}/Queue/QueueButton")).map(|x| (x.root.outer.rect.r - x.root.outer.rect.l) / g.sx).unwrap_or(32.0);
        let bh = ui.widget(&format!("{qp}/Queue/QueueButton")).map(|x| (x.root.outer.rect.b - x.root.outer.rect.t) / g.sy).unwrap_or(32.0);
        for i in 0..QUEUE_WIDGETS - 1 {
            ui.set_position(&format!("{qp}/Queue/{}", seg("QueueButton", i)), (i % QUEUE_ROW) as f32 * bw, (i / QUEUE_ROW) as f32 * bh);
        }
    }
    let rel = |p: &str| p.strip_prefix("Root/").unwrap_or(p).to_string();
    // 0x628E60 -> 0x6247B0: the QueuePanel is there only while the
    // structure (own or allied) has something queued; with an empty queue
    // the panel is removed, no button, bar or indicator stays
    ui.with_widget(&rel(&qp), |x| x.set_visible(shown.is_some()));
    ui.with_widget(&rel(&format!("{DISPLAY}/HQAttached")), |x| x.set_visible(!lone));
    if let Some(actor) = shown {
        let id = actor.id;
        let items = queue_items(w, id);
        let progress = items.first().map_or(0.0, |it| it.progress);
        aa_ui::hud::set_recruit_progress(ui, &format!("{qp}/Progress"), progress);
        for i in 0..QUEUE_WIDGETS {
            let bp = if i == 0 { format!("{qp}/CurrentButton") } else { format!("{qp}/Queue/{}", seg("QueueButton", i - 1)) };
            let item = items.get(i);
            let name = item
                .map(|it| match &it.research {
                    Some(p) => w.data.property(p).map(|x| name(ui, &x.name)).unwrap_or_else(|| p.clone()),
                    None => name(ui, &w.data.def(it.def).name),
                })
                .unwrap_or_default();
            let cmd = item.filter(|_| actor.kingdom == Some(b.local)).map(|it| format!("AAPlay cancel_recruit {id} {}", it.index));
            let icon = item.and_then(|it| match &it.research {
                Some(p) => research_art.get(&p.to_ascii_lowercase()).map(|x| x.icon.clone()).filter(|s| !s.is_empty()),
                None => w.data.def(it.def).icon.clone(),
            });
            set_decal(ui, &rel(&format!("{bp}/UnitButtonDecal")), icon);
            ui.with_widget(&rel(&bp), |x| {
                x.set_visible(item.is_some());
                x.command = cmd.clone();
                x.tooltip = name.clone();
            });
        }
        let more = items.len() > QUEUE_WIDGETS;
        ui.with_widget(&rel(&format!("{qp}/Queue/QueueMoreIndicator")), |x| x.set_visible(more));
    }
}

/// Compute the 5-column hover Resource Preview Row (`[Money, Ammo, Oil, Buildings, Regiments]`)
/// mirroring `aa_ui::hud::Hud::bar_update` (`0x602D10`) exactly.
fn compute_modern_economy_impact(
    resources: &[HudResource],
    econ: Option<&HudEconomy>,
    impact: Option<&HudImpact>,
) -> Option<ModernEconomyImpact> {
    let econ = econ?;
    let imp = impact?;
    let n = resources.len();
    if n == 0 {
        return None;
    }
    let get = |v: &Vec<f32>, i: usize| v.get(i).copied().unwrap_or(0.0);
    let upkeep_changes = imp.upkeep.iter().any(|v| *v != 0.0);
    let cost_changes = imp.cost.iter().any(|v| *v != 0.0);
    if !upkeep_changes && !cost_changes {
        return None;
    }

    let mut net = vec![0.0f32; n];
    for i in 0..n {
        if !upkeep_changes {
            net[i] = get(&econ.production, i) - get(&econ.upkeep, i);
        } else {
            let r = &resources[i];
            let mut v = (get(&econ.preview_production, i) - get(&econ.upkeep, i)) + get(&imp.upkeep, i);
            if r.limit_provider && econ.limited_max < v {
                v = econ.limited_max;
            }
            net[i] = v;
            if r.kind == 1 {
                let d = get(&imp.upkeep, i);
                let shortfall = if d >= 0.0 || net[i] >= 0.0 {
                    let base = get(&econ.production, i) - get(&econ.upkeep, i);
                    if 0.0 < d && base < 0.0 {
                        d.min(-base)
                    } else {
                        0.0
                    }
                } else {
                    d.max(net[i])
                };
                for kk in 0..n {
                    if resources[kk].kind == 0 {
                        net[kk] += shortfall * r.purchase_cost.get(kk).copied().unwrap_or(0.0);
                    }
                }
            }
        }
    }

    let fmt_signed = |v: f32| -> String {
        let r = v.round() as i32;
        if r >= 0 { format!("+{r}") } else { format!("{r}") }
    };

    let mut cells: [Option<ModernImpactCell>; 5] = [None, None, None, None, None];
    let mut any_visible = false;
    for i in 0..n {
        let r = &resources[i];
        if r.limit_provider {
            continue;
        }
        let base = get(&econ.production, i) - get(&econ.upkeep, i);
        let unchanged = get(&imp.upkeep, i) == 0.0 && get(&imp.cost, i) == 0.0 && net[i] == base;
        let visible = if r.kind != 2 {
            !unchanged
        } else {
            let j = r.limited_by.unwrap_or(i);
            !(unchanged && get(&imp.upkeep, j) == 0.0 && get(&imp.cost, j) == 0.0)
        };
        if !visible {
            continue;
        }
        let id_low = r.ids.to_ascii_lowercase();
        let col_idx = if id_low.contains("ammo") {
            1
        } else if id_low.contains("oil") || id_low.contains("fuel") {
            2
        } else if id_low.contains("building") {
            3
        } else if id_low.contains("unit") || id_low.contains("regiment") {
            4
        } else if r.kind == 0 {
            0
        } else {
            continue;
        };
        let cell = if r.kind == 2 {
            let j = r.limited_by.unwrap_or(i);
            let amt = -net[i];
            let lim = net[j];
            let amt_clean = if amt.abs() < 0.5 { 0.0 } else { amt };
            let lim_clean = if lim.abs() < 0.5 { 0.0 } else { lim };
            ModernImpactCell {
                text: format!("{:.0}/{:.0}", amt_clean.round(), lim_clean.round()),
                invalid: amt > lim + 0.001,
            }
        } else if r.kind == 0 {
            let stock = get(&econ.stock, i) - get(&imp.cost, i);
            let stock_floor = stock.floor() as i32;
            ModernImpactCell {
                text: format!("{stock_floor}({})", fmt_signed(net[i])),
                invalid: stock < 0.0 || net[i] < 0.0,
            }
        } else {
            ModernImpactCell {
                text: fmt_signed(net[i]),
                invalid: net[i] < 0.0,
            }
        };
        cells[col_idx] = Some(cell);
        any_visible = true;
    }

    any_visible.then_some(ModernEconomyImpact { cells })
}

/// Build the read-only Modern HUD snapshot from a resolved `HudSelection`.
/// Keeps every squad member (never truncated), the leader first, for `Company` selections
/// and every mini-card with per-person health bars for `Group` selections.
fn modern_unit_from_selection(selection: &HudSelection) -> Option<ModernUnitSnapshot> {
    let mut modern_impact_fn_marker = ();
    let _ = &mut modern_impact_fn_marker;
    match selection {
        HudSelection::Company(c) => Some(ModernUnitSnapshot {
            name: c.name.clone(),
            owner_name: c.owner.as_ref().map(|o| o.name.clone()).unwrap_or_default(),
            owner_color: c.owner.as_ref().map(|o| o.kingdom_color).unwrap_or([0.85, 0.72, 0.36]),
            health_frac: strength(&c.slots).unwrap_or(c.health).clamp(0.0, 1.0),
            morale_frac: c.morale.0.clamp(0.0, 1.0),
            morale_max: c.maxima.morale,
            supply_frac: c.supply.map(|v| v.clamp(0.0, 1.0)),
            state_label: c.state.clone().unwrap_or_default(),
            properties: c.properties.clone(),
            economy: c.economy.clone().unwrap_or_default(),
            slots: c
                .slots
                .get(c.leader_slot.max(0) as usize)
                .filter(|_| c.leader_slot >= 0)
                .into_iter()
                .chain(c.slots.iter().enumerate().filter(|&(i, _)| i as i32 != c.leader_slot).map(|(_, s)| s))
                .filter_map(|s| {
                    let u = s.unit.as_ref()?;
                    Some(ModernUnitSlot {
                        texture: u.texture.clone(),
                        name: u.name.clone(),
                        health_frac: u.health.clamp(0.0, 1.0),
                        replenishing: u.replenishing,
                    })
                })
                .collect(),
            hq_entries: c
                .hq
                .as_ref()
                .map(|list| {
                    list.iter()
                        .map(|opt| {
                            opt.as_ref().map(|h| ModernHqEntry {
                                texture: h.texture.clone(),
                                banner_org: h.banner,
                                health_frac: h.health.clamp(0.0, 1.0),
                                morale_frac: h.morale.clamp(0.0, 1.0),
                                progress: h.progress.map(|p| p.clamp(0.0, 1.0)),
                                command: h.command.clone(),
                                tooltip: h.tooltip.clone(),
                            })
                        })
                        .collect()
                })
                .unwrap_or_default(),
            queue_items: Vec::new(),
            queue_has_more: false,
            attack_stats: c
                .values
                .attack
                .iter()
                .map(|v| ModernStatBadge {
                    icon: v.icon.clone(),
                    value: v.value,
                    tooltip: v.tooltip.clone(),
                })
                .collect(),
            defense_stat: c.values.defense.as_ref().map(|v| ModernStatBadge {
                icon: v.icon.clone(),
                value: v.value,
                tooltip: v.tooltip.clone(),
            }),
            is_group: false,
            group_count: 1,
            group_minis: Vec::new(),
        }),
        HudSelection::Group(g) => Some(ModernUnitSnapshot {
            name: g.name.clone(),
            owner_name: g.owner.as_ref().map(|o| o.name.clone()).unwrap_or_default(),
            owner_color: g.owner.as_ref().map(|o| o.kingdom_color).unwrap_or([0.85, 0.72, 0.36]),
            health_frac: 1.0,
            morale_frac: 1.0,
            morale_max: 0.0,
            supply_frac: None,
            state_label: format!("{} UNITS", g.minis.len()),
            properties: Vec::new(),
            economy: Vec::new(),
            slots: Vec::new(),
            hq_entries: Vec::new(),
            queue_items: Vec::new(),
            queue_has_more: false,
            attack_stats: Vec::new(),
            defense_stat: None,
            is_group: true,
            group_count: g.minis.len(),
            group_minis: g
                .minis
                .iter()
                .map(|m| match &m.kind {
                    aa_ui::hud::MiniKind::Company {
                        org,
                        health,
                        morale,
                        attack_efficiency,
                        bars,
                        retreat,
                    } => ModernGroupMini {
                        gtid: m.gtid,
                        name: m.name.clone(),
                        org_id: Some(*org),
                        icon: None,
                        primary_health: health.map(|h| h.clamp(0.0, 1.0)),
                        morale: morale.0.clamp(0.0, 1.0),
                        attack_efficiency: attack_efficiency.0.clamp(0.0, 1.0),
                        member_bars: bars.iter().map(|(h, _)| h.clamp(0.0, 1.0)).collect(),
                        retreat_cmd: retreat.clone(),
                    },
                    aa_ui::hud::MiniKind::Simple { icon, health } => ModernGroupMini {
                        gtid: m.gtid,
                        name: m.name.clone(),
                        org_id: None,
                        icon: icon.clone(),
                        primary_health: Some(health.clamp(0.0, 1.0)),
                        morale: 1.0,
                        attack_efficiency: 1.0,
                        member_bars: Vec::new(),
                        retreat_cmd: None,
                    },
                })
                .collect(),
        }),
        _ => None,
    }
}

/// The battle as the HUD reads it.
struct View<'a> {
    battle: Option<&'a Battle>,
    resources: &'a [HudResource],
    commands: &'a [ActorCommand],
    page: &'a ActionPage,
    ui_strings: Option<&'a aa_ui::resources::StringTable>,
    formations: &'a std::collections::HashMap<String, FormationInfo>,
    command_all: &'a ButtonInfo,
    team_go: &'a ButtonInfo,
    team_cancel: &'a ButtonInfo,
    command_cancel: &'a ButtonInfo,
    observer_buttons: &'a ObserverButtons,
    observer_page: usize,
    team_commands: &'a [TeamCommand],
    property_icons: &'a std::collections::HashMap<String, String>,
    research_art: &'a std::collections::HashMap<String, ResearchArt>,
    hovered: Option<&'a str>,
    placing: Option<(aa_play::DefId, bool)>,
    /// Verification aid: every action button tinted (script tint_actions).
    debug_tint: Option<[f32; 3]>,
    starting_experience: f32,
    names: &'a super::names::Names,
    groups: &'a [Vec<Unit>],
    armed: Option<&'a TargetOrder>,
    abilities: &'a [aa_play::special_ops::AbilityView],
}

impl View<'_> {
    fn world(&self) -> Option<&World> {
        self.battle.map(|b| &b.world)
    }
    fn local(&self) -> Option<&aa_play::Kingdom> {
        let b = self.battle?;
        b.world.kingdoms.iter().find(|k| k.id == b.local)
    }
    fn name(&self, key: &str) -> String {
        match self.ui_strings {
            Some(s) => {
                let k = if key.starts_with('#') { key.to_string() } else { format!("#{key}") };
                let r = s.resolve(&k);
                if r.is_empty() || r == s.resolve("#error_missing_string") { key.trim_start_matches('#').to_string() } else { r }
            }
            None => key.to_string(),
        }
    }
    fn name_or_empty(&self, key: &str) -> String {
        if key.is_empty() { String::new() } else { self.name(key) }
    }
    fn res_index(&self, ids: &str) -> Option<usize> {
        self.resources.iter().position(|r| r.ids.eq_ignore_ascii_case(ids))
    }
    fn command(&self, ids: &str) -> Option<&ActorCommand> {
        self.commands.iter().find(|c| c.ids == ids)
    }
    fn owner(&self, kingdom: Option<aa_play::KingdomId>) -> Option<OwnerInfo> {
        let b = self.battle?;
        // Independent kingdoms (cities, farms) show as neutral (no owner).
        let k = b.world.kingdoms.iter().find(|k| Some(k.id) == kingdom && !k.independent)?;
        let local = self.local()?;
        let c = k.color;
        // diplomatic colour 0x457CD0 -> 0x454D30 by the local kingdom's
        // relation (0 self green, 1 friend blue, 2 neutral grey 0.8, 3 enemy red)
        let relation = super::banners::relation_colors()[(aa_play::setup::relation(&b.world, Some(local.id), Some(k.id)) as usize).min(3)];
        Some(OwnerInfo {
            name: k.name.clone(),
            rank_glyph: None,
            kingdom_color: [c[0] as f32 / 255.0, c[1] as f32 / 255.0, c[2] as f32 / 255.0],
            relation_color: Some(relation),
        })
    }
    /// The economy line of a definition (`0x56FE00`): production minus
    /// upkeep per resource in registry order (06-corps: "+30 +10 +5 +5 1",
    /// 05-regiment: "-10 1"; limited resources shown as their amount).
    fn upkeep(&self, def: &aa_play::Def) -> Vec<f32> {
        if let Some(w) = self.world() {
            if !def.production_all.is_empty() || !def.upkeep_all.is_empty() {
                return self
                    .resources
                    .iter()
                    .map(|r| match w.data.resource_index(&r.ids) {
                        Some(j) => def.production_all.get(j).copied().unwrap_or(0.0) - def.upkeep_all.get(j).copied().unwrap_or(0.0),
                        None => 0.0,
                    })
                    .collect();
            }
        }
        let mut v = vec![0.0; self.resources.len()];
        for (ids, i) in [("money", aa_play::data::MONEY), ("ammo", aa_play::data::AMMO), ("oil", aa_play::data::OIL)] {
            if let Some(j) = self.res_index(ids) {
                v[j] = -def.upkeep[i];
            }
        }
        if let Some(j) = self.res_index("unit_limit_consumed") {
            v[j] = def.unit_limit_consumed;
        }
        v
    }
    fn state_text(&self, unit: Unit) -> Option<String> {
        let w = self.world()?;
        let kingdom = match unit {
            Unit::Org(o) => w.orgs.get(o as usize).map(|x| x.kingdom),
            Unit::Actor(a) => w.actor(a).and_then(|x| x.kingdom),
        };
        let supply = self.battle.is_none_or(|b| b.knows_supply(kingdom));
        unit_state(w, unit, supply).map(|s| self.name(&format!("#actor_states_{s}_name")))
    }
    fn display_name(&self, def: aa_play::DefId, organization: Option<aa_play::OrgId>) -> String {
        let Some(w) = self.world() else { return String::new() };
        let name = self.name(&w.data.def(def).name);
        match organization {
            Some(o) => organization_name(w, self.ui_strings, o, &name),
            None => name,
        }
    }
    /// 0x624270: use the leader's portrait when available.
    fn portrait(&self, org: &aa_play::Organization) -> Option<String> {
        let w = self.world()?;
        let d = w.data.def(org.def);
        let leader = d.leader_slot.and_then(|l| d.slots.get(l as usize)).map(|s| s.0).filter(|&x| x != aa_play::data::NO_DEF);
        let who = leader.or_else(|| d.slots.iter().map(|s| s.0).find(|&x| x != aa_play::data::NO_DEF)).unwrap_or(org.def);
        portrait_model(w, w.data.def(who), Some(org.kingdom)).or_else(|| d.model.clone())
    }
    /// The economy line of a definition through the production quote
    /// (`0x56F850` / `0x56F580` / `0x56F660`: the definition and, for an
    /// organization, every layout slot): production minus upkeep per
    /// resource in registry order.
    fn econ_of(&self, def: aa_play::DefId) -> Vec<f32> {
        let Some(w) = self.world() else { return vec![0.0; self.resources.len()] };
        let up = aa_play::production::quote(w, def, aa_play::production::Vector::Upkeep);
        let pr = aa_play::production::quote(w, def, aa_play::production::Vector::Production);
        self.resources
            .iter()
            .map(|r| match w.data.resource_index(&r.ids) {
                Some(j) => pr.get(j).copied().unwrap_or(0.0) - up.get(j).copied().unwrap_or(0.0),
                None => 0.0,
            })
            .collect()
    }
    fn cost_of(&self, def: aa_play::DefId) -> Vec<f32> {
        let Some(w) = self.world() else { return vec![0.0; self.resources.len()] };
        let c = aa_play::production::quote(w, def, aa_play::production::Vector::Cost);
        self.resources.iter().map(|r| w.data.resource_index(&r.ids).and_then(|j| c.get(j).copied()).unwrap_or(0.0)).collect()
    }
    fn company_for_org(&self, org: &aa_play::Organization) -> Option<CompanyInfo> {
        let w = self.world()?;
        let def = w.data.def(org.def);
        let members: Vec<&aa_play::Actor> = org.members.iter().filter_map(|m| w.actor(*m)).collect();
        let mut slots = Vec::with_capacity(def.slots.len());
        for i in 0..def.slots.len() {
            let position = def.slot_entries.get(i).map_or(i, |&entry| entry as usize);
            let member = member_slot(w, org, i);
            let definition = member.map_or(-1, |(d, _, _, _)| d as i32);
            let unit = member.map(|(id, health, max_health, replenishing)| UnitIcon {
                texture: w.data.def(id).icon.clone(),
                name: self.name(&w.data.def(id).name),
                max_health,
                health,
                replenishing,
                alt_background: false,
            });
            slots.push(LayoutSlot { position, definition, unit });
        }
        // 0x578BA0: the portrait reflects the leader, including resupply.
        let leader = def.leader_slot.and_then(|i| slots.get(i as usize)?.unit.as_ref());
        let health = leader.map_or_else(|| attachment_health(w, org), |u| u.health);
        let maxima = BarMaxima {
            health: leader.map_or_else(|| if members.len() == 1 { body_maximum(w, members[0]) } else { 100.0 }, |u| u.max_health),
            morale: morale_maximum(w, org.id),
            supply: 0.0,
        };
        let (morale, attack_efficiency) = regiment_bars(org.morale, aa_play::combat::org_state(w, org.id));
        // the formation buttons: up to 3, only for an own layout with more
        // than one formation (0x629AB0)
        let own = self.battle.is_some_and(|b| b.local == org.kingdom);
        let current = aa_play::player_orders::formation(w, org.id);
        let formations: Vec<aa_ui::hud::Formation> = if own && def.formations.len() > 1 {
            def.formations
                .iter()
                .enumerate()
                .take(3)
                .map(|(i, f)| aa_ui::hud::Formation {
                    id: i as i32,
                    texture: self.formations.get(&f.id.to_ascii_lowercase()).map(|x| x.icon.clone()).unwrap_or_default(),
                    selected: current == Some(i),
                })
                .collect()
        } else {
            Vec::new()
        };
        // 4C4CF0 prepends each authored property (ActorInitInputs). These
        // appear before the current formation, terrain and entrenchment.
        let mut properties = intrinsic_icons(def.properties.iter().rev(), self.property_icons);
        if let Some(icon) = current.and_then(|i| def.formations.get(i)).and_then(|f| self.formations.get(&f.id.to_ascii_lowercase())).and_then(|f| f.property_icon.clone()) {
            properties.push(icon);
        }
        let leader_id = aa_play::ids::target_actor(w, Unit::Org(org.id));
        if let Some(a) = leader_id.and_then(|id| w.actor(id))
            && self.battle.is_some_and(|b| super::fog::sees(b, a.id))
        {
            terrain_icons(w, a, self.property_icons, &mut properties);
        }
        if aa_play::combat::org_state(w, org.id).is_some_and(|c| c.initialized && c.entrenched) {
            // infantry_entrench requires the infantry property
            let infantry = members.iter().any(|a| w.data.def(a.def).properties.iter().any(|p| p.eq_ignore_ascii_case("infantry")));
            let key = if infantry { "infantry_entrench" } else { "vehicle_entrench" };
            if let Some(icon) = self.property_icons.get(key) {
                properties.push(icon.clone());
            }
        }
        // an HQ truck organization (its members trucks) is a truck
        let truck = members.iter().all(|a| w.data.def(a.def).class == Some(DefClass::Truck)) && !members.is_empty();
        Some(CompanyInfo {
            name: self.display_name(org.def, Some(org.id)),
            owner: self.owner(Some(org.kingdom)),
            portrait_model: if truck { members.first().and_then(|a| portrait_model(w, w.data.def(a.def), a.kingdom)) } else { self.portrait(org) },
            banner_model: None,
            values: Default::default(),
            health,
            maxima,
            morale,
            attack_efficiency,
            supply: None,
            economy: Some(self.econ_of(org.def)),
            state: self.state_text(Unit::Org(org.id)),
            slots: if truck { Vec::new() } else { slots },
            leader_slot: def.leader_slot.map_or(-1, i32::from),
            hq: def.max_attachments.and_then(|_| {
                Some(self.hq_slots(w, w.actor(leader_id?)?, Some(org.id)))
            }),
            formations,
            properties,
        })
    }
    /// A truck or another single actor (the SimpleActor display is not
    /// ported in aa-ui; the company display shows its name, owner, health,
    /// economy and state, without members).
    /// GroupDisplay SetSelection `0x6296C0`: up to six objects in the selection's
    /// order; the last names the Name and Owner labels (`0x626310`).
    fn group_selection(&self) -> HudSelection {
        use aa_ui::hud::{GroupInfo, MiniInfo, MiniKind};
        let (Some(b), Some(w)) = (self.battle, self.world()) else { return HudSelection::None };
        let mut group = GroupInfo { name: String::new(), owner: None, minis: Vec::new(), formations: Vec::new() };
        for u in b.selection.iter().take(6) {
            let Some(gtid) = aa_play::player_orders::native::gtid_of_unit(w, *u) else { continue };
            match *u {
                Unit::Org(id) => {
                    let Some(o) = w.orgs.get(id as usize).filter(|o| o.alive) else { continue };
                    let Some(c) = self.company_for_org(o) else { continue };
                    let own = o.kingdom == b.local;
                    // 0x62D6B0: retreat (7), else rout (8), when the kingdom may give it
                    let bits = aa_play::orders::guess::action_bits(w, *u);
                    let retreat = own.then(|| if bits >> 7 & 1 != 0 { Some("retreat") } else if bits >> 8 & 1 != 0 { Some("rout") } else { None }).flatten().map(|c| format!("ActorCommand {c} {gtid}"));
                    // 0x62EB90 excludes the primary slot by expanded index,
                    // not the layout entry shared by several members.
                    let bars = c.slots.iter().enumerate()
                        .filter(|(i, _)| *i as i32 != c.leader_slot)
                        .filter_map(|(_, s)| s.unit.as_ref().map(|u| (u.health, u.max_health)))
                        .take(9).collect();
                    // 0x628490: the formations join, at most three
                    for f in c.formations.iter().filter(|_| own) {
                        if group.formations.len() < 3 && !group.formations.iter().any(|x| x.id == f.id) {
                            group.formations.push(f.clone());
                        }
                    }
                    group.name = c.name.clone();
                    group.owner = c.owner.clone();
                    group.minis.push(MiniInfo {
                        gtid,
                        name: c.name,
                        maxima: c.maxima,
                        kind: MiniKind::Company { org: id, health: c.portrait_model.is_some().then_some(c.health), morale: c.morale, attack_efficiency: c.attack_efficiency, bars, retreat },
                    });
                }
                Unit::Actor(id) => {
                    let Some(a) = w.actor(id) else { continue };
                    let def = w.data.def(a.def);
                    group.name = self.display_name(a.def, aa_play::production::hq_org(w, id));
                    group.owner = self.owner(a.kingdom);
                    let max = body_maximum(w, a);
                    group.minis.push(MiniInfo {
                        gtid,
                        name: group.name.clone(),
                        maxima: BarMaxima { health: max, ..Default::default() },
                        kind: MiniKind::Simple { icon: def.icon.clone(), health: (a.health / max.max(1e-6)).clamp(0.0, 1.0) },
                    });
                }
            }
        }
        if group.minis.is_empty() {
            return HudSelection::None;
        }
        HudSelection::Group(Box::new(group))
    }

    fn company_for_actor(&self, a: &aa_play::Actor) -> Option<CompanyInfo> {
        let w = self.world()?;
        let def = w.data.def(a.def);
        let max = body_maximum(w, a);
        let mut properties = intrinsic_icons(def.properties.iter(), self.property_icons);
        if self.battle.is_some_and(|b| super::fog::sees(b, a.id)) {
            terrain_icons(w, a, self.property_icons, &mut properties);
        }
        Some(CompanyInfo {
            name: self.display_name(a.def, aa_play::production::hq_org(w, a.id)),
            owner: self.owner(a.kingdom),
            portrait_model: portrait_model(w, def, a.kingdom),
            banner_model: None,
            values: actor_values(w, a, self.ui_strings),
            health: (a.health / max.max(1e-6)).clamp(0.0, 1.0),
            maxima: BarMaxima { health: max, ..Default::default() },
            morale: (1.0, 0.0),
            attack_efficiency: (1.0, 1.0),
            supply: None,
            economy: Some(self.econ_of(a.def)),
            state: self.state_text(Unit::Actor(a.id)),
            slots: Vec::new(),
            leader_slot: -1,
            hq: None,
            formations: Vec::new(),
            properties,
        })
    }
    // The same HQAttached grid follows a division before and after deployment.
    fn hq_slots(&self, w: &World, a: &aa_play::Actor, hq_org: Option<aa_play::OrgId>) -> Vec<Option<HqSlot>> {
        let Some(org) = hq_org.and_then(|id| w.orgs.get(id as usize)) else { return Vec::new() };
        if !self.battle.is_some_and(|b| shows_production(w, b.local, a)) {
            return Vec::new();
        }
        let hq_members = &org.members;
        let mut hq: Vec<Option<HqSlot>> = w
            .orgs
            .iter()
            .filter(|o| o.alive && o.hq.is_some_and(|h| h == a.id || hq_members.contains(&h)))
            .map(|o| {
                let gtid = aa_play::player_orders::native::gtid_of_unit(w, Unit::Org(o.id));
                let ((morale, _), _) = regiment_bars(o.morale, aa_play::combat::org_state(w, o.id));
                Some(HqSlot {
                    texture: None,
                    banner: Some(o.id),
                    health: attachment_health(w, o),
                    morale,
                    morale_max: morale_maximum(w, o.id),
                    progress: None,
                    command: gtid.filter(|&id| id != 0).map(|id| format!("DisplayObjectSelect {id} 0")),
                    tooltip: self.display_name(o.def, Some(o.id)),
                })
            })
            .collect();
        // 0x62E0F0: the HQ's attachment list also holds the organizations
        // queued there (0x62D9D0 type 2: their icon and the recruit
        // progress, see `recruit_queue`), then the free attachments, up to
        // 6 slots
        if w.data.def(a.def).class == Some(DefClass::Building) {
            for item in queue_items(w, a.id).into_iter().filter(|it| it.attaches) {
                let def = w.data.def(item.def);
                hq.push(Some(HqSlot {
                    texture: def.icon.clone(),
                    progress: Some(item.progress),
                    command: self.battle.filter(|b| a.kingdom == Some(b.local)).map(|_| format!("AAPlay cancel_recruit {} {}", a.id, item.index)),
                    tooltip: self.name(&def.name),
                    ..Default::default()
                }));
            }
        }
        let slots = w.data.def(org.def).max_attachments.unwrap_or(0) as usize;
        hq.resize(slots.max(hq.len()).min(6), None);
        hq
    }
    fn company_for_building(&self, a: &aa_play::Actor) -> Option<CompanyInfo> {
        let w = self.world()?;
        let def = w.data.def(a.def);
        let hq_org = aa_play::production::hq_org(w, a.id);
        let hq = self.hq_slots(w, a, hq_org);
        let (morale, attack_efficiency) = hq_org
            .map(|o| regiment_bars(w.orgs[o as usize].morale, aa_play::combat::org_state(w, o)))
            .unwrap_or(((1.0, 0.0), (1.0, 1.0)));
        let max = body_maximum(w, a);
        Some(CompanyInfo {
            // a named actor (a city) shows its name (GetName vtable +0x24)
            name: self.names.building(w, a.id).map(str::to_string).unwrap_or_else(|| self.display_name(a.def, hq_org)),
            owner: self.owner(a.kingdom),
            portrait_model: portrait_model(w, def, a.kingdom),
            banner_model: None,
            values: if hq_org.is_none() { actor_values(w, a, self.ui_strings) } else { Default::default() },
            health: (a.health / max.max(1e-6)).clamp(0.0, 1.0),
            maxima: BarMaxima { health: max, morale: hq_org.map_or(0.0, |o| morale_maximum(w, o)), supply: def.supply_stockpile_max },
            morale,
            attack_efficiency,
            // a supply relay's stockpile (SupplyComponent +18 / stockpile_max)
            supply: (def.supply_relay && def.supply_stockpile_max > 0.0 && self.battle.is_none_or(|b| b.knows_supply(a.kingdom)))
                .then(|| (w.books.actor(a.id).map_or(0.0, |s| s.supply_stock) / def.supply_stockpile_max).clamp(0.0, 1.0)),
            economy: Some(self.econ_of(a.def)),
            state: self.state_text(Unit::Actor(a.id)),
            slots: Vec::new(),
            leader_slot: -1,
            hq: Some(hq),
            formations: Vec::new(),
            properties: intrinsic_icons(def.properties.iter(), self.property_icons),
        })
    }
    /// `0x63BDF0`, the "Requires" row of an item tooltip while some of its
    /// requirements are missing (`0x581F70`'s / `0x5842F0`'s out lists):
    /// ui_tooltip_item_title_requires in UIColorOptionInvalid and, in the
    /// value column, every required structure (`0x638FB0`) and then every
    /// required property (`0x63BA00`) of the definition (an organization:
    /// of each layout slot), each list without repeats and sorted by display
    /// name, then id (`0x638650`), joined by ", " (`0x638A00`). A missing
    /// one is in UIColorOptionInvalid, and so is the separator after it. A
    /// missing property reads recruit_missing_required_property ("%s
    /// (Tech)"), or recruit_missing_required_property_tech_known ("%s (%s)")
    /// with the name of a structure of the kingdom's nation that researches
    /// it (ActorData +0x558).
    fn requires_row(&self, ui: &Ui, def: aa_play::DefId, missing_structures: &[aa_play::DefId], missing_properties: &[String]) -> Option<String> {
        if missing_structures.is_empty() && missing_properties.is_empty() {
            return None;
        }
        let w = self.world()?;
        let d = w.data.def(def);
        let reqs: Vec<&aa_play::data::Requirements> = if d.has_component("OrganizationComponent") {
            d.slots.iter().map(|s| s.0).filter(|&s| s != aa_play::data::NO_DEF).map(|s| &w.data.def(s).requirements).collect()
        } else {
            vec![&d.requirements]
        };
        let sorted = |mut v: Vec<(String, String)>| {
            v.sort_by(|a, b| a.0.to_lowercase().cmp(&b.0.to_lowercase()).then_with(|| a.1.to_lowercase().cmp(&b.1.to_lowercase())));
            v
        };
        let mut structures: Vec<(String, String)> = Vec::new();
        let mut structure_defs: Vec<aa_play::DefId> = Vec::new();
        for s in reqs.iter().flat_map(|r| r.structures.iter()) {
            if let Some(sd) = w.data.find(s).filter(|sd| !structure_defs.contains(sd)) {
                structure_defs.push(sd);
                structures.push((self.name(&w.data.def(sd).name), w.data.def(sd).id.clone()));
            }
        }
        let mut properties: Vec<(String, String)> = Vec::new();
        for p in reqs.iter().flat_map(|r| r.properties.iter()) {
            if !properties.iter().any(|(_, id)| id.eq_ignore_ascii_case(p)) {
                let name = w.data.property(p).map(|x| self.name(&x.name)).unwrap_or_else(|| p.clone());
                properties.push((name, p.clone()));
            }
        }
        let invalid = ui.uvars.get_point3("UIColorOptionInvalid");
        let red = |s: &str| aa_ui::text::color_wrap(s, invalid);
        let mut text = String::new();
        let mut prev_red = false;
        let mut add = |item: String, missing: bool| {
            if !text.is_empty() {
                text.push_str(&if prev_red { red(", ") } else { ", ".to_string() });
            }
            text.push_str(&if missing { red(&item) } else { item });
            prev_red = missing;
        };
        for (name, id) in sorted(structures) {
            let missing = w.data.find(&id).is_some_and(|sd| missing_structures.contains(&sd));
            add(name, missing);
        }
        let nation = self.local().map(|k| k.nation.clone()).unwrap_or_default();
        for (name, id) in sorted(properties) {
            if !missing_properties.iter().any(|m| m.eq_ignore_ascii_case(&id)) {
                add(name, false);
                continue;
            }
            let researcher = w.data.defs.iter().find(|x| {
                x.nation.as_deref().is_some_and(|n| n.eq_ignore_ascii_case(&nation)) && x.research.iter().any(|r| r.property.eq_ignore_ascii_case(&id))
            });
            let item = match (researcher, self.ui_strings) {
                (Some(r), Some(s)) => s.resolve("#recruit_missing_required_property_tech_known|ss").replacen("%s", &name, 1).replacen("%s", &self.name(&r.name), 1),
                (None, Some(s)) => s.resolve("#recruit_missing_required_property|s").replacen("%s", &name, 1),
                (_, None) => name,
            };
            add(item, true);
        }
        let tab = tooltip_tab_x(ui);
        Some(format!("{}<setx={tab}>{text}", red(&self.name("#ui_tooltip_item_title_requires"))))
    }
    fn act(&self, ids: &str, cmd: String) -> Option<(i32, HudAction)> {
        let c = self.command(ids)?;
        Some((c.position, HudAction { texture: c.icon.clone(), command: cmd, enabled: true, selected: false, targeted: false, tint: None }))
    }
    fn act_enabled(&self, ids: &str, cmd: String, enabled: bool) -> Option<(i32, HudAction)> {
        self.act(ids, cmd).map(|(p, mut a)| {
            a.enabled = enabled;
            (p, a)
        })
    }
    /// The formation buttons' tip (`0x6276C0`, layout formation index): the
    /// name, "Behavior" with aggressive or passive (`0x63EA00`), and the
    /// property's modifier lines after a blank line (`0x63BFD0`).
    fn formation_tip(&self, ui: &Ui, index: usize) -> (String, String) {
        let Some((b, w)) = self.battle.zip(self.world()) else { return Default::default() };
        let org = b.selection.iter().find_map(|u| match u {
            Unit::Org(o) => w.orgs.get(*o as usize),
            _ => None,
        });
        let Some(f) = org.and_then(|o| w.data.def(o.def).formations.get(index)) else { return Default::default() };
        let Some(info) = self.formations.get(&f.id.to_ascii_lowercase()) else { return (f.id.clone(), String::new()) };
        let behavior = if info.aggressive { "#ui_tooltip_behavior_aggressive" } else { "#ui_tooltip_behavior_passive" };
        let mut text = format!("{}<setx={}>{}", ui.strings.resolve("#ui_tooltip_item_title_behavior"), tooltip_tab_x(ui), ui.strings.resolve(behavior));
        let lines: Vec<String> = info.modifiers.iter().filter_map(|m| super::modifiers::describe(ui, &w.data, self.resources, m, false)).collect();
        if !lines.is_empty() {
            text.push_str("\n\n");
            text.push_str(&lines.join("\n"));
        }
        (self.name(&info.name), text)
    }
    /// The observer panel, `0x5F7E50`: binoculars tinted with the kingdom's
    /// colour (`0x5F7150`, `SelectObservingKingdom <i>`) for up to 10 kingdoms
    /// from the page start. The page arrow also accounts for unused major
    /// slots in the original creator list (GWorld+0x158). A four-player
    /// scenario can fit on one page even when a generated map with the
    /// same number of active players has a second page.
    fn observer_panel(&self) -> Vec<Option<HudAction>> {
        let mut v: Vec<Option<HudAction>> = vec![None; 12];
        let Some(w) = self.world() else { return v };
        let o = self.observer_buttons;
        let button = |texture: &str, command: String, tint: Option<[f32; 3]>| Some(HudAction { texture: texture.to_string(), command, enabled: true, selected: false, targeted: false, tint });
        let (shown, more) = observer_kingdoms(w, self.observer_page);
        for (slot, id) in shown.iter().enumerate() {
            let Some(k) = w.kingdoms.iter().find(|k| k.id == *id) else { continue };
            v[slot] = button(&o.kingdom.texture, format!("SelectObservingKingdom {slot}"), Some(k.color.map(|c| c as f32 / 255.0)));
        }
        let authored_slots = self.battle.and_then(|b| b.film.as_ref()).map_or_else(
            || w.map.slots.iter().filter(|k| !k.independent).count(),
            |p| p.film().header.creator_kingdoms.iter().filter(|k| !k.independent).count(),
        );
        if (more.is_some() || self.observer_page != 0 || authored_slots > 11)
            && let Some(i) = usize::try_from(o.page.index).ok().filter(|i| *i < 12)
        {
            v[i] = button(&o.page.texture, format!("SelectObservingKingdomPage {}", more.unwrap_or(0)), None);
        }
        if let Some(i) = usize::try_from(o.no_kingdom.index).ok().filter(|i| *i < 12) {
            v[i] = button(&o.no_kingdom.texture, "SelectObservingKingdom".to_string(), None);
        }
        v
    }
    /// The (name, tooltip) of an action button's command (`0x5F6860`).
    fn tip(&self, ui: &Ui, cmd: &str) -> Option<(String, String)> {
        // the observer buttons (0x5F7150): the kingdom's name, the button
        // info's texts
        if let Some(rest) = cmd.strip_prefix("SelectObservingKingdomPage") {
            let _ = rest;
            return Some((self.name_or_empty(&self.observer_buttons.page.name), self.name_or_empty(&self.observer_buttons.page.tooltip)));
        }
        if let Some(rest) = cmd.strip_prefix("SelectObservingKingdom") {
            let info = if rest.trim().is_empty() { &self.observer_buttons.no_kingdom } else { &self.observer_buttons.kingdom };
            let name = rest.trim().parse::<usize>().ok().and_then(|slot| {
                let w = self.world()?;
                let id = *observer_kingdoms(w, self.observer_page).0.get(slot)?;
                let k = w.kingdoms.iter().find(|k| k.id == id)?;
                Some(self.names.kingdom(&k.name).to_string())
            });
            return Some((name.unwrap_or_else(|| self.name_or_empty(&info.name)), self.name_or_empty(&info.tooltip)));
        }
        if cmd == "ChatActivateTeam" {
            let chat = self.team_commands.iter().find(|t| t.id == "team_chat")?;
            return Some((self.name_or_empty(&chat.name), self.name_or_empty(&chat.tooltip)));
        }
        let rest = cmd.strip_prefix("AAPlay ")?;
        let mut it = rest.split_whitespace();
        let verb = it.next()?;
        let arg = it.next().and_then(|s| s.parse::<u32>().ok());
        let arg2 = it.next().and_then(|s| s.parse::<u32>().ok());
        let resolve = |k: &str| if k.is_empty() { String::new() } else { self.name(k) };
        let w = self.world()?;
        match verb {
            "recruit" | "recruit_at" => {
                // a recruit page item (0x5F64A0): the organization's name,
                // then the "Requires" row while a requirement is missing
                // (0x63BDF0), the "Cost" and "Upkeep" rows with the values
                // in a second column
                let (building, def) = (arg?, arg2?);
                let d = w.data.def(def);
                let cost = self.cost_of(def);
                let upkeep = self.econ_of(def);
                let up = upkeep_text(ui, self.resources, &upkeep);
                let mut rows = Vec::new();
                let missing = aa_play::production::recruit_requirements(w, building, def);
                rows.extend(self.requires_row(ui, def, &missing.structures, &missing.properties));
                let tab = tooltip_tab_x(ui);
                rows.push(format!("{}<setx={tab}>{}", resolve("#ui_tooltip_item_title_cost"), cost_text(ui, self.resources, &cost)));
                if !up.is_empty() {
                    rows.push(format!("{}<setx={tab}>{}", resolve("#ui_tooltip_item_title_upkeep"), up));
                }
                Some((resolve(&d.name), rows.join("\n")))
            }
            "research" => {
                let (building, index) = (arg?, arg2? as usize);
                let a = w.actor(building)?;
                let r = w.data.def(a.def).research.get(index)?;
                let prop = w.data.property(&r.property);
                let name = prop.map(|p| resolve(&p.name)).unwrap_or_else(|| r.property.clone());
                let missing = aa_play::production::research_requirements(w, building, index);
                if missing.code == 1 {
                    // 0x5842F0: the button's whole tooltip is
                    // research_error_missing_requirements ("%s required:
                    // %s"), the missing structures then properties joined
                    // by grammatical_element_separator (0x4C5630 / 0x4C5560)
                    let sep = resolve("#grammatical_element_separator");
                    let list: Vec<String> = missing
                        .structures
                        .iter()
                        .map(|d| resolve(&w.data.def(*d).name))
                        .chain(missing.properties.iter().map(|p| w.data.property(p).map(|x| resolve(&x.name)).unwrap_or_else(|| p.clone())))
                        .collect();
                    let text = resolve("#research_error_missing_requirements|ss").replacen("%s", &name, 1).replacen("%s", &list.join(&sep), 1);
                    return Some((String::new(), text));
                }
                // 0x5F6790: the property's name, its research cost
                // (0x6401E0), "Affects" with the properties it requires of
                // an actor (0x63B8C0), its modifier lines after a blank line
                // (0x63BFD0, ui/modifiers.rs), then its description
                // (0x638D90).
                let cost: Vec<f32> = self.resources.iter().map(|hr| w.data.resource_index(&hr.ids).and_then(|j| r.cost.get(j).copied()).unwrap_or(0.0)).collect();
                let tab = tooltip_tab_x(ui);
                let mut text = format!("{}<setx={tab}>{}", resolve("#ui_tooltip_item_title_cost"), cost_text(ui, self.resources, &cost));
                let affects: Vec<String> = prop.map(|p| p.required_properties.iter().map(|q| w.data.property(q).map(|x| resolve(&x.name)).unwrap_or_else(|| q.clone())).collect()).unwrap_or_default();
                if !affects.is_empty() {
                    text.push_str(&format!("\n{}<setx={tab}>{}", resolve("#ui_tooltip_item_title_required_properties"), affects.join(", ")));
                }
                let art = self.research_art.get(&r.property.to_ascii_lowercase());
                let lines: Vec<String> = prop
                    .map(|p| {
                        p.modifiers
                            .iter()
                            .enumerate()
                            .filter_map(|(i, m)| super::modifiers::describe(ui, &w.data, self.resources, m, art.and_then(|a| a.repair.get(i).copied()).unwrap_or(false)))
                            .collect()
                    })
                    .unwrap_or_default();
                if !lines.is_empty() {
                    text.push_str("\n\n");
                    text.push_str(&lines.join("\n"));
                }
                let description = art.map(|x| resolve(&x.description)).unwrap_or_default();
                if !description.is_empty() {
                    text.push_str("\n\n");
                    text.push_str(&description);
                }
                Some((name, text))
            }
            "research_page" => self.command("research").map(|c| (resolve(&c.name), resolve(&c.tooltip))),
            "construct_page" => self.command("construct").map(|c| (resolve(&c.name), resolve(&c.tooltip))),
            "construct" => {
                // 0x5F6590 (not an upgrade): the structure's name, the
                // "Cost" (0x640140) and "Upkeep" (0x640590) rows, then the
                // sections 0x639AB0 adds after one blank line before the
                // first of them (0x9F20AC "\n"):
                // - 0x63B270 "Recruits" (a StructureComponent's recruit
                //   list, ActorData +0x454): each organization whose
                //   property requirements the kingdom meets (0x4C5250 with
                //   the structure test off), followed by
                //   ui_tooltip_other_requirements|s with the other
                //   structures it requires (+0x2C8), joined by ", "
                //   (0x638A00);
                // - 0x63B5C0 "Upgrades" (ConstructionComponent [Upgrade],
                //   +0x4C0), 0x63AEF0 "Properties Provided" / "Technology"
                //   (Element / StructureComponent SupportProperty, Structure
                //   TechnologyProperty, +0x2D8 / +0x434 / +0x43C): no AA
                //   definition authors these lists;
                // - 0x63B740 "Researches": the research items 0x5842F0 lets
                //   the kingdom research; it needs a kingdom-level 0x5842F0
                //   (aa-play's takes the researching building), and no AA
                //   construct item has research items;
                // - 0x63A440: the description (ActorData +0x30), which no
                //   AA construct item has (aa-play does not load it).
                let def = arg?;
                let d = w.data.def(def);
                let cost = self.cost_of(def);
                let up = upkeep_text(ui, self.resources, &self.econ_of(def));
                let tab = tooltip_tab_x(ui);
                let mut rows = vec![format!("{}<setx={tab}>{}", resolve("#ui_tooltip_item_title_cost"), cost_text(ui, self.resources, &cost))];
                if !up.is_empty() {
                    rows.push(format!("{}<setx={tab}>{}", resolve("#ui_tooltip_item_title_upkeep"), up));
                }
                let mut sections = Vec::new();
                if d.has_component("StructureComponent") {
                    let known = self.local().and_then(|k| w.books.kingdom(k.id)).map(|k| k.technologies.clone()).unwrap_or_default();
                    let has = |p: &String| known.iter().any(|t| t.eq_ignore_ascii_case(p));
                    let mut recruits = Vec::new();
                    for r in &d.recruits {
                        let rq = &w.data.def(*r).requirements;
                        let props_met = rq.properties.is_empty() || if rq.any_property { rq.properties.iter().any(has) } else { rq.properties.iter().all(has) };
                        if !props_met {
                            continue;
                        }
                        let others: Vec<String> = rq.structures.iter().filter_map(|s| w.data.find(s)).filter(|s| *s != def).map(|s| resolve(&w.data.def(s).name)).collect();
                        let mut item = resolve(&w.data.def(*r).name);
                        if !others.is_empty() {
                            item.push_str(&resolve("#ui_tooltip_other_requirements|s").replacen("%s", &others.join(", "), 1));
                        }
                        recruits.push(item);
                    }
                    if !recruits.is_empty() {
                        sections.push(format!("{}<setx={tab}>{}", resolve("#ui_tooltip_item_title_recruits"), recruits.join(", ")));
                    }
                }
                if !sections.is_empty() {
                    rows.push(String::new());
                    rows.extend(sections);
                }
                Some((resolve(&d.name), rows.join("\n")))
            }
            "recruit_back" => self.command("structure_cancel_queued").map(|c| (resolve(&c.name), resolve(&c.tooltip))),
            "command_all" => Some((resolve(&self.command_all.name), resolve(&self.command_all.tooltip))),
            "team_page" => Some((resolve(&self.team_go.name), resolve(&self.team_go.tooltip))),
            "team_back" => Some((resolve(&self.team_cancel.name), resolve(&self.team_cancel.tooltip))),
            "command_cancel" => Some((resolve(&self.command_cancel.name), resolve(&self.command_cancel.tooltip))),
            "team_command" => self.team_commands.get(arg? as usize).map(|t| (resolve(&t.name), resolve(&t.tooltip))),
            "recruit_page" => self.command("recruit").map(|c| (resolve(&c.name), resolve(&c.tooltip))),
            "recruit_location_page" => self.command("recruit_location").map(|c| (resolve(&c.name), resolve(&c.tooltip))),
            "sell" => {
                let c = self.command("sell")?;
                let a = w.actor(arg?)?;
                let value = aa_play::player_orders::sell_value(w, a.def);
                // registry order of the HUD resources
                let values: Vec<f32> = self.resources.iter().map(|r| w.data.resource_index(&r.ids).and_then(|i| value.get(i).copied()).unwrap_or(0.0)).collect();
                let text = resolve(&c.tooltip).replacen("%s", &cost_text(ui, self.resources, &values), 1);
                Some((resolve(&c.name), text))
            }
            ids => self.command(ids).map(|c| (resolve(&c.name), resolve(&c.tooltip))),
        }
    }
}

/// The local kingdom's idle units (`CycleSelection` kinds): 1 idle
/// builders (trucks that are not moving or unpacking), 2 idle detached
/// organizations (fighting regiments without an HQ, standing).
pub fn idle_units(b: &Battle, kind: u32) -> Vec<Unit> {
    let w = &b.world;
    let mut out = Vec::new();
    match kind {
        1 => {
            for a in w.actors.iter().filter(|a| a.alive && !a.removed && a.kingdom == Some(b.local)) {
                let d = w.data.def(a.def);
                if d.class != Some(DefClass::Truck) || d.unpacks_to.is_none() {
                    continue;
                }
                let busy = w.books.actor(a.id).is_some_and(|s| s.deploy.is_some());
                let unit = match a.org {
                    Some(o) if w.orgs.get(o as usize).is_some_and(|x| x.alive) => {
                        if w.orgs[o as usize].order != aa_play::Order::Idle {
                            continue;
                        }
                        Unit::Org(o)
                    }
                    _ => Unit::Actor(a.id),
                };
                if a.order == aa_play::Order::Idle && !busy && !out.contains(&unit) {
                    out.push(unit);
                }
            }
        }
        _ => {
            for o in w.orgs.iter().filter(|o| o.alive && o.kingdom == b.local && o.hq.is_none() && o.order == aa_play::Order::Idle) {
                let d = w.data.def(o.def);
                let fights = o.members.iter().filter_map(|m| w.actor(*m)).any(|a| a.alive && !w.data.def(a.def).weapons.is_empty());
                if d.supply_used && d.max_attachments.is_none() && fights {
                    out.push(Unit::Org(o.id));
                }
            }
        }
    }
    out
}

/// Place actions at their preferred position, else the first free slot.
fn place(actions: Vec<(i32, HudAction)>) -> Vec<Option<HudAction>> {
    let mut v: Vec<Option<HudAction>> = vec![None; 12];
    let mut rest = Vec::new();
    for (p, a) in actions {
        if (0..12).contains(&p) && v[p as usize].is_none() {
            v[p as usize] = Some(a);
        } else {
            rest.push(a);
        }
    }
    for a in rest {
        if let Some(slot) = v.iter_mut().find(|s| s.is_none()) {
            *slot = Some(a);
        }
    }
    v
}

impl HudWorld for View<'_> {
    fn resources(&self) -> Vec<HudResource> {
        self.resources.to_vec()
    }

    /// The local kingdom's economy arrays (economy+0x1A0/+0x1B8/+0x1C4)
    /// from the aa-play kingdom: net per-minute income, stockpile, unit
    /// limit provided / used. aa-play keeps no building limit yet.
    fn economy(&self) -> Option<HudEconomy> {
        let k = self.local()?;
        let n = self.resources.len();
        let (mut production, mut upkeep, mut stock) = (vec![0.0; n], vec![0.0; n], vec![0.0; n]);
        for (ids, i) in [("money", aa_play::data::MONEY), ("ammo", aa_play::data::AMMO), ("oil", aa_play::data::OIL)] {
            if let Some(j) = self.res_index(ids) {
                production[j] = k.income[i];
                stock[j] = k.stockpile[i];
            }
        }
        let _ = k;
        // All four limit resources as (provided, consumed) from the kingdom's
        // books; the bar shows upkeep[consumed] / production[provider].
        if let (Some(b), Some(w)) = (self.battle, self.world()) {
            for ids in ["unit_limit_provided", "unit_limit_consumed", "building_limit_provided", "building_limit_consumed"] {
                if let (Some(j), Some((p, c))) = (self.res_index(ids), aa_play::economy::rates(w, b.local, ids)) {
                    production[j] = p;
                    upkeep[j] = c;
                }
            }
        }
        let limited_max = self.world().and_then(|w| w.data.rule_ci("EconomyLimitedResourceMax")).unwrap_or(f32::MAX);
        Some(HudEconomy { preview_production: production.clone(), production, upkeep, stock, limited_max })
    }

    /// The hovered recruit item's impact (`0x602640`): its upkeep change
    /// (production minus upkeep, negative) and its cost.
    fn economic_impact(&self) -> Option<HudImpact> {
        let w = self.world()?;
        // Unpack replaces a living truck. The kingdom's current rates
        // already include that truck's production, upkeep and limits.
        // The Expanded recording's second German HQ previews +78 -> +85,
        // +42 -> +45 and +23 -> +25, with no extra building or unit slots.
        // a construct item (0x603B50 -> 0x603A00, a structure without an
        // organization layout): no upkeep change, the cost the first
        // selected builder is quoted (0x6025E0)
        if let Some((def, true)) = self.placing.filter(|_| self.hovered.is_none_or(|h| !h.starts_with("AAPlay recruit "))) {
            return Some(HudImpact { upkeep: vec![0.0; self.resources.len()], cost: self.cost_of(def) });
        }
        if let Some((def, false)) = self.placing.filter(|_| self.hovered.is_none_or(|h| !h.starts_with("AAPlay recruit "))) {
            let mut upkeep = self.econ_of(def);
            for (i, r) in self.resources.iter().enumerate() {
                if r.kind == 2 {
                    upkeep[i] = -upkeep[i].abs();
                }
            }
            if let Some(TargetOrder::Deploy(truck)) = self.armed
                && let Some(a) = w.actor(*truck).filter(|a| a.alive && !a.removed && w.data.def(a.def).unpacks_to == Some(def))
            {
                for ((change, old), r) in upkeep.iter_mut().zip(self.econ_of(a.def)).zip(self.resources) {
                    *change -= if r.kind == 2 { -old.abs() } else { old };
                }
            }
            return Some(HudImpact { upkeep, cost: vec![0.0; self.resources.len()] });
        }
        let hovered = self.hovered?;
        let rest = hovered.strip_prefix("AAPlay recruit ").or_else(|| hovered.strip_prefix("AAPlay recruit_at "))?;
        let def = rest.split_whitespace().nth(1)?.parse::<u32>().ok()?;
        let d = w.data.def(def);
        let mut upkeep = self.econ_of(def);
        // limited resources: the consumed amount as a negative change
        for (i, r) in self.resources.iter().enumerate() {
            if r.kind == 2 {
                upkeep[i] = -upkeep[i].abs();
            }
        }
        let _ = d;
        let cost = self.cost_of(def);
        Some(HudImpact { upkeep, cost })
    }

    /// The kingdom's commander (+0x230) tracks periodic and organization
    /// gains, special operation costs and the faction's experience cap.
    /// Without a commander, estimate the balance from the starting value
    /// and the two experience gain rules.
    fn faction_experience(&self) -> Option<aa_ui::hud::FactionExperience> {
        let (b, w) = (self.battle?, self.world()?);
        // no view kingdom: no experience counter ([O] 12-ingame-3s.png)
        b.view_kingdom()?;
        // 0x4CE3A0 formats XP with %.0f. Keep the fractional balance until
        // then. Only stockpiled resources are floored before formatting.
        if let Some((value, max)) = aa_play::special_ops::experience(w, b.local) {
            return Some(aa_ui::hud::FactionExperience { value, max });
        }
        let periodic = w.data.rule_ci("ExperienceFactionGainPeriodic").unwrap_or(1.0);
        let mult = w.data.rule_ci("ExperienceFactionGainMultiplier").unwrap_or(1.0);
        let gained: f32 = w.orgs.iter().filter(|o| o.kingdom == b.local).map(|o| o.experience.max(0.0)).sum();
        let max = 5000.0;
        // the faction starts with the StartingExperience world rule
        Some(aa_ui::hud::FactionExperience { value: (self.starting_experience + periodic * w.time + mult * gained).min(max), max })
    }

    fn faction_abilities(&self) -> Vec<aa_ui::hud::HudAbility> {
        // the local general's special operations (ui/abilities.rs)
        super::abilities::hud_items(self.abilities)
    }

    fn group_textures(&self) -> Vec<Option<String>> {
        let Some(w) = self.world() else { return vec![None; 10] };
        (0..10)
            .map(|i| {
                let units = self.groups.get(i)?;
                for u in units {
                    let def = match *u {
                        Unit::Org(o) => w.orgs.get(o as usize).filter(|x| x.alive).map(|x| x.def),
                        Unit::Actor(a) => w.actor(a).filter(|x| x.alive && !x.removed).map(|x| x.def),
                    };
                    if let Some(icon) = def.and_then(|d| w.data.def(d).icon.clone()) {
                        return Some(icon);
                    }
                }
                None
            })
            .collect()
    }

    fn idle_builder(&self) -> bool {
        self.battle.is_some_and(|b| !idle_units(b, 1).is_empty())
    }

    fn idle_detached_organization(&self) -> bool {
        self.battle.is_some_and(|b| !idle_units(b, 2).is_empty())
    }

    fn game_time(&self) -> f32 {
        self.world().map(|w| w.time).unwrap_or(0.0)
    }

    fn selection(&self) -> HudSelection {
        let (Some(b), Some(w)) = (self.battle, self.world()) else { return HudSelection::None };
        if b.selection.len() > 1 {
            return self.group_selection();
        }
        let Some(first) = b.selection.first() else { return HudSelection::None };
        match *first {
            Unit::Org(id) => {
                let Some(o) = w.orgs.get(id as usize).filter(|o| o.alive) else { return HudSelection::None };
                // a deployed division HQ: its structure's display (HQ slots,
                // recruit queue) with the organization's leader portrait
                let shown = match hq_structure(w, o).and_then(|s| w.actor(s)) {
                    Some(a) => self.company_for_building(a),
                    None => self.company_for_org(o),
                };
                match shown {
                    Some(c) => HudSelection::Company(Box::new(c)),
                    None => HudSelection::None,
                }
            }
            Unit::Actor(id) => {
                let Some(a) = w.actor(id) else { return HudSelection::None };
                match w.data.def(a.def).class {
                    Some(DefClass::Building) => match self.company_for_building(a) {
                        Some(c) => HudSelection::Company(Box::new(c)),
                        None => HudSelection::None,
                    },
                    // trucks and other single actors (SimpleActor display)
                    _ => match self.company_for_actor(a) {
                        Some(c) => HudSelection::Company(Box::new(c)),
                        None => HudSelection::None,
                    },
                }
            }
        }
    }

    fn action_buttons(&self) -> Vec<Option<HudAction>> {
        // the page's buttons; a verification run can tint them all
        // (script step tint_actions: texture effect mode 2, or 3 when
        // disabled)
        let mut v = (|| -> Vec<Option<HudAction>> {
            let (Some(b), Some(w)) = (self.battle, self.world()) else { return vec![None; 12] };
            // 0x5F8E00: no local kingdom and nothing selected
            if b.local_kingdom().is_none() && b.selection.is_empty() {
                // Session+0x168 clears the panel (0x5F5300)
                return if b.view_locked() { vec![None; 12] } else { self.observer_panel() };
            }
            let own = |k: Option<aa_play::KingdomId>| k == Some(b.local);
            // placing a construct item (0x612A70 -> 0x5F85A0): the panel holds
            // only ActorCommandCancel, in the last slot, until the placement
            // ends
            if self.placing.is_some_and(|(_, construct)| construct) {
                let mut v: Vec<Option<HudAction>> = vec![None; 12];
                if !self.command_cancel.texture.is_empty() {
                    v[11] = Some(HudAction { texture: self.command_cancel.texture.clone(), command: "AAPlay command_cancel".into(), enabled: true, selected: false, targeted: false, tint: None });
                }
                return v;
            }
            match self.page {
                ActionPage::Recruit(id) | ActionPage::RecruitLocation(id) => {
                    let by_air = matches!(self.page, ActionPage::RecruitLocation(_));
                    let id = *id;
                    let Some(a) = w.actor(id) else { return vec![None; 12] };
                    let def = w.data.def(a.def);
                    let mut v: Vec<Option<HudAction>> = vec![None; 12];
                    // 0x5F7350: a button per recruit, enabled while 0x581F70
                    // finds its requirements met (code 0); code 2 leaves its
                    // slot empty. The price is not part of it: an unaffordable
                    // recruit is refused when pressed (0x6157B0 -> 0x582950).
                    // Flag 0x200000 (recruit) passes over what has ActorData +0x184,
                    // a transport, 0x800000 (recruit_location) over what has none:
                    // neither takes a slot.
                    let entries = def.recruits.iter().filter(|r| w.data.def(**r).transport_actor.is_some() == by_air);
                    for (i, r) in entries.take(11).enumerate() {
                        let code = aa_play::production::recruit_requirements(w, id, *r).code;
                        if code == 2 {
                            continue;
                        }
                        let rd = w.data.def(*r);
                        v[i] = Some(HudAction {
                            texture: rd.icon.clone().unwrap_or_default(),
                            command: if by_air { format!("AAPlay recruit_at {id} {r}") } else { format!("AAPlay recruit {id} {r}") },
                            enabled: code == 0,
                            selected: false,
                            targeted: false,
                            tint: None,
                        });
                    }
                    if let Some(c) = self.command("structure_cancel_queued") {
                        v[11] = Some(HudAction { texture: c.icon.clone(), command: "AAPlay recruit_back".into(), enabled: true, selected: false, targeted: false, tint: None });
                    }
                    v
                }
                ActionPage::Construct => {
                    // 0x5F7350 (behavior flag 0x40000): a button per structure of
                    // the builders' list, up to 11 (0x5F6D30 with the
                    // definition's icon), the back button in the last slot
                    let own_orgs: Vec<&aa_play::Organization> = b
                        .selection
                        .iter()
                        .filter_map(|u| match u {
                            Unit::Org(o) => w.orgs.get(*o as usize).filter(|o| o.alive && own(Some(o.kingdom))),
                            _ => None,
                        })
                        .collect();
                    let mut v: Vec<Option<HudAction>> = vec![None; 12];
                    for (i, d) in construct_list(w, &own_orgs).into_iter().take(11).enumerate() {
                        v[i] = Some(HudAction { texture: w.data.def(d).icon.clone().unwrap_or_default(), command: format!("AAPlay construct {d}"), enabled: true, selected: false, targeted: false, tint: None });
                    }
                    if let Some(c) = self.command("structure_cancel_queued") {
                        v[11] = Some(HudAction { texture: c.icon.clone(), command: "AAPlay recruit_back".into(), enabled: true, selected: false, targeted: false, tint: None });
                    }
                    v
                }
                ActionPage::Research(id) => {
                    // 0x5F77B0: the structure's research items in order, up to
                    // 11 slots; 0x5844A0 code 2 shows nothing and takes no
                    // slot, code 4 (known, queued here or in progress in the
                    // kingdom) leaves its slot empty, code 1 (a structure
                    // missing) a disabled button, code 0 an enabled one
                    // (0x5F6EA0: PropertyDataSelectCommand, the property's
                    // action_button_icon); the back button as on the recruit
                    // page (0x5F6FE0 on the last slot)
                    let id = *id;
                    let Some(a) = w.actor(id) else { return vec![None; 12] };
                    let mut v: Vec<Option<HudAction>> = vec![None; 12];
                    let mut slot = 0;
                    for (index, r) in w.data.def(a.def).research.iter().enumerate() {
                        if slot > 10 {
                            break;
                        }
                        let code = aa_play::production::research_requirements(w, id, index).code;
                        match code {
                            2 => continue,
                            4 => {}
                            _ => {
                                let texture = self.research_art.get(&r.property.to_ascii_lowercase()).map(|x| x.icon.clone()).unwrap_or_default();
                                v[slot] = Some(HudAction { texture, command: format!("AAPlay research {id} {index}"), enabled: code == 0, selected: false, targeted: false, tint: None });
                            }
                        }
                        slot += 1;
                    }
                    if let Some(c) = self.command("structure_cancel_queued") {
                        v[11] = Some(HudAction { texture: c.icon.clone(), command: "AAPlay recruit_back".into(), enabled: true, selected: false, targeted: false, tint: None });
                    }
                    v
                }
                ActionPage::Team => {
                    let allies = crate::net::game::has_human_ally(b);
                    let mut acts: Vec<(i32, HudAction)> = Vec::new();
                    for (i, t) in self.team_commands.iter().enumerate().filter(|(_, t)| !t.icon.is_empty()) {
                        if acts.iter().any(|(p, _)| *p == t.position) {
                            continue;
                        }
                        let chat = t.id == "team_chat";
                        let command = if chat { "ChatActivateTeam".into() } else { format!("AAPlay team_command {i}") };
                        let enabled = allies && (chat || t.flare().is_some());
                        acts.push((t.position, HudAction { texture: t.icon.clone(), command, enabled, selected: false, targeted: false, tint: None }));
                    }
                    if !self.team_cancel.texture.is_empty() {
                        acts.push((self.team_cancel.index, HudAction { texture: self.team_cancel.texture.clone(), command: "AAPlay team_back".into(), enabled: true, selected: false, targeted: false, tint: None }));
                    }
                    place(acts)
                }
                ActionPage::Main => {
                    let mut acts = Vec::new();
                    let own_orgs: Vec<&aa_play::Organization> = b
                        .selection
                        .iter()
                        .filter_map(|u| match u {
                            Unit::Org(o) => w.orgs.get(*o as usize).filter(|o| o.alive && own(Some(o.kingdom)) && hq_structure(w, o).is_none()),
                            _ => None,
                        })
                        .collect();
                    let member_defs = |o: &aa_play::Organization| -> Vec<&aa_play::Def> { o.members.iter().filter_map(|m| w.actor(*m)).filter(|a| a.alive).map(|a| w.data.def(a.def)).collect() };
                    // 0x5F88C0 reads the selected organizations' actions through
                    // 0x437810. A mobile HQ has movement orders even when its
                    // truck has no attack ability.
                    let action_bits = own_orgs.iter().fold(0u64, |bits, o| bits | aa_play::orders::guess::action_bits(w, Unit::Org(o.id)));
                    let fighting = own_orgs.iter().any(|o| member_defs(o).iter().any(|d| !d.weapons.is_empty()));
                    let own_trucks: Vec<aa_play::ActorId> = b
                        .selection
                        .iter()
                        .filter_map(|u| match u {
                            Unit::Actor(a) => w.actor(*a).filter(|x| x.alive && own(x.kingdom) && w.data.def(x.def).class == Some(DefClass::Truck)).map(|x| x.id),
                            _ => None,
                        })
                        .collect();
                    // 0x530510 over the members' performer abilities (an
                    // organization's command mask is the OR of its members',
                    // 0x589A60): kill (0) for one with an ability (0x57E230),
                    // unless all its abilities bombard (0x57E2F0); bombard (1)
                    // for one with an ability flagged bombard (AbilityDefinition
                    // +0x54 bit 3, 0x57E280); repair (3) for one with a healing
                    // ability (0x57E1C0 -> 0x4BE970: a HEAL effect)
                    const BOMBARD: u32 = 1 << 3;
                    const HEAL: u32 = 3;
                    let performer = |d: &aa_play::Def| d.weapons.iter().filter(|x| !x.defender).cloned().collect::<Vec<_>>();
                    let caps: Vec<Vec<aa_play::data::Weapon>> = own_orgs.iter().flat_map(|o| member_defs(o)).map(performer).collect();
                    let can_kill = caps.iter().any(|ws| !ws.is_empty() && (!ws.iter().any(|x| x.flags & BOMBARD != 0) || ws.iter().any(|x| x.flags & BOMBARD == 0)));
                    let can_bombard = caps.iter().any(|ws| ws.iter().any(|x| x.flags & BOMBARD != 0));
                    let can_repair = caps.iter().any(|ws| ws.iter().any(|x| x.effects.iter().any(|e| e.kind == HEAL)));
                    if !own_orgs.is_empty() || !own_trucks.is_empty() {
                        acts.extend(self.act("move", "AAPlay move".into()));
                        if can_kill {
                            acts.extend(self.act("kill", "AAPlay kill".into()));
                        }
                        if action_bits & (1 << 7) != 0 {
                            acts.extend(self.act("retreat", "AAPlay retreat".into()));
                        }
                        // rout (8): bit 8 of an organization's mask, only while
                        // the engage state runs (0x521E10).
                        if action_bits & (1 << 8) != 0 {
                            acts.extend(self.act("rout", "AAPlay rout".into()));
                        }
                        if can_bombard {
                            acts.extend(self.act("bombard", "AAPlay bombard".into()));
                        }
                        if can_repair {
                            acts.extend(self.act("repair", "AAPlay repair".into()));
                        }
                        // construct (4): a member with a mover and a build list
                        // (0x530510: mover and actor +0x108); the button opens
                        // the construct page (behavior flags 0x50030)
                        if !construct_list(w, &own_orgs).is_empty() {
                            acts.extend(self.act("construct", "AAPlay construct_page".into()));
                        }
                        // air_attack (0x19) / air_recon (0x1A) of a denizen
                        // member (a carrier in its organization): 0x5F88C0 adds
                        // them only through the selection's command mask (the
                        // organization's is its members' OR, 0x589A60), so only
                        // while one is ready, and enabled; the order goes to the
                        // first ready member
                        for (bit, ids) in [(AIR_OFFENSIVE, "air_attack"), (AIR_RECON, "air_recon")] {
                            let ready = own_orgs.iter().flat_map(|o| o.members.iter().copied()).find(|m| w.actor(*m).is_some_and(|a| a.alive) && air_ready(w, *m, bit));
                            if let Some(m) = ready {
                                acts.extend(self.act(ids, format!("AAPlay {ids} {m}")));
                            }
                        }
                        acts.extend(self.act("stop", "AAPlay stop".into()));
                        // 0x437810 -> 0x436950: with more than one thing selected the
                        // settings exist (0x4ECF00), and one of the two commands shows.
                        if b.selection.len() > 1 {
                            let on = w.orders.groups.settings.get(&b.local).is_some_and(|s| s.on);
                            let ids = if on { "group_behavior_disable" } else { "group_behavior_enable" };
                            acts.extend(self.act(ids, format!("AAPlay {ids}")));
                        }
                        if action_bits & (1 << 2) != 0 {
                            acts.extend(self.act("guard", "AAPlay guard".into()));
                        }
                        if action_bits & (1 << 9) != 0 {
                            acts.extend(self.act("explore", "AAPlay explore".into()));
                        }
                    }
                    if let Some(id) = selected_hq(b) && !self.command_all.texture.is_empty() {
                        acts.push((self.command_all.index, HudAction { texture: self.command_all.texture.clone(), command: format!("AAPlay command_all {id}"), enabled: true, selected: false, targeted: false, tint: None }));
                    }
                    // the team commands page (ActionButtonInfo GoToTeamCommands)
                    if !self.team_go.texture.is_empty() && crate::net::game::has_human_ally(b) {
                        let building = selected_structure(b).is_some_and(|id| w.actor(id).is_some_and(|a| w.data.def(a.def).class == Some(DefClass::Building)));
                        if !own_orgs.is_empty() || building {
                            acts.push((self.team_go.index, HudAction { texture: self.team_go.texture.clone(), command: "AAPlay team_page".into(), enabled: true, selected: false, targeted: false, tint: None }));
                        }
                    }
                    // one regiment that attaches to HQs: hq_attach / hq_detach
                    if let [Unit::Org(o)] = b.selection.as_slice() {
                        if let Some(org) = w.orgs.get(*o as usize).filter(|x| x.alive && own(Some(x.kingdom))) {
                            let od = w.data.def(org.def);
                            if od.max_attachments.is_none() && od.supply_used && fighting {
                                // 0x579580(1): an HQ to cycle to, attached or not.
                                acts.extend(self.act_enabled("hq_attach", "AAPlay hq_attach".into(), action_bits >> 31 & 1 != 0));
                                acts.extend(self.act_enabled("hq_detach", format!("AAPlay hq_detach {o}"), org.hq.is_some()));
                            }
                            // an HQ truck organization unpacks through its truck
                            if let Some(t) = org.members.iter().copied().find(|m| w.actor(*m).is_some_and(|a| a.alive && w.data.def(a.def).unpacks_to.is_some())) {
                                acts.extend(self.act("unpack", format!("AAPlay unpack {t}")));
                            }
                        }
                    }
                    // a structure: the selected building, or a deployed division
                    // HQ organization's structure (the recruit component is on
                    // the building, not on its organization)
                    if let Some(id) = &selected_structure(b) {
                        if let Some(a) = w.actor(*id).filter(|a| own(a.kingdom)) {
                            let def = w.data.def(a.def);
                            if !def.recruits.is_empty() {
                                // 0x582C40 (0x581F30): `recruit` for a list with an entry
                                // without a transport, `recruit_location` for one with
                                if def.recruits.iter().any(|r| w.data.def(*r).transport_actor.is_none()) {
                                    acts.extend(self.act("recruit", format!("AAPlay recruit_page {id}")));
                                }
                                if def.recruits.iter().any(|r| w.data.def(*r).transport_actor.is_some()) {
                                    acts.extend(self.act("recruit_location", format!("AAPlay recruit_location_page {id}")));
                                }
                                acts.extend(self.act("set_rally_point", format!("AAPlay set_rally_point {id}")));
                            }
                            // a ResearchComponent (actor +0xB4): research
                            // (actor_commands_aa.tgi, preferred_position 6)
                            if !def.research.is_empty() {
                                acts.extend(self.act("research", format!("AAPlay research_page {id}")));
                            }
                            // a denizen (0x5F88C0 for one own actor: an airfield,
                            // a carrier outside an organization): shown while it
                            // has the capability, +0x38 bits 0x10 / 0x40
                            // (0x567F80(0) / 0x567FA0(0)), enabled by the command
                            // mask (0x437810; 0x569C70: capability and readiness
                            // +0x3C)
                            if air_capable(w, *id, AIR_OFFENSIVE) {
                                acts.extend(self.act_enabled("air_attack", format!("AAPlay air_attack {id}"), air_ready(w, *id, AIR_OFFENSIVE)));
                            }
                            if air_capable(w, *id, AIR_RECON) {
                                acts.extend(self.act_enabled("air_recon", format!("AAPlay air_recon {id}"), air_ready(w, *id, AIR_RECON)));
                            }
                            // escort_on / escort_off, bits 27 and 28 of 0x569C70:
                            // +0x38 bit 0x80 and which of the two +0x21 allows
                            if let Some(d) = w.books.actor(*id).and_then(|b| b.denizen.as_ref()).filter(|d| d.behaviors & aa_play::denizen::AIR_ESCORT != 0) {
                                let (ids, cmd) = if d.escort { ("escort_off", "AAPlay escort_off") } else { ("escort_on", "AAPlay escort_on") };
                                acts.extend(self.act(ids, cmd.into()));
                            }
                            if def.unpacks_to.is_some() {
                                acts.extend(self.act("unpack", format!("AAPlay unpack {id}")));
                            }
                            if def.packs_to.is_some() {
                                acts.extend(self.act("pack", format!("AAPlay pack {id}")));
                            }
                            if aa_play::orders::guess::action_bits(w, Unit::Actor(*id)) >> 19 & 1 != 0 {
                                acts.extend(self.act("construction_cancel", "AAPlay construction_cancel".into()));
                            }
                            if aa_play::player_orders::sellable(w, *id) {
                                acts.extend(self.act_enabled("sell", format!("AAPlay sell {id}"), aa_play::player_orders::sell_refused(w, *id).is_none()));
                            }
                        }
                    }
                    // trucks and HQ truck organizations can be disbanded
                    if !own_trucks.is_empty() || (!own_orgs.is_empty() && !fighting) {
                        acts.extend(self.act("disband", "AAPlay disband".into()));
                    }
                    place(acts)
                }
            }
        })();
        if let Some(armed) = self.armed {
            let match_cmd: Option<String> = match armed {
                TargetOrder::TeamFlare(kind) => self.team_commands.iter().position(|t| t.flare() == Some(*kind)).map(|i| format!("AAPlay team_command {i}")),
                TargetOrder::Attack => Some("AAPlay kill".into()),
                // Expanded 16.1 keeps the normal unpack button while the
                // placement ghost follows the cursor (A&A_0005 and 0006).
                // The order remains armed for placement and economy preview.
                TargetOrder::Deploy(_) => None,
                TargetOrder::Move => Some("AAPlay move".into()),
                TargetOrder::Run => Some("AAPlay retreat".into()),
                TargetOrder::Guard => Some("AAPlay guard".into()),
                TargetOrder::Explore => Some("AAPlay explore".into()),
                TargetOrder::Rally(id) => Some(format!("AAPlay set_rally_point {id}")),
                TargetOrder::RecruitAt(b, d) => Some(format!("AAPlay recruit_at {b} {d}")),
                TargetOrder::Bombard => Some("AAPlay bombard".into()),
                TargetOrder::Repair => Some("AAPlay repair".into()),
                TargetOrder::Construct(d) => Some(format!("AAPlay construct {d}")),
                TargetOrder::AirAttack(id) => Some(format!("AAPlay air_attack {id}")),
                TargetOrder::AirRecon(id) => Some(format!("AAPlay air_recon {id}")),
                TargetOrder::Ability(_) => None,
            };
            if let Some(cmd) = match_cmd {
                for a in v.iter_mut().flatten() {
                    if a.command == cmd {
                        a.selected = true;
                    }
                }
            }
        }
        if let Some(t) = self.debug_tint {
            for a in v.iter_mut().flatten() {
                a.tint = Some(t);
            }
        }
        v
    }
}

#[cfg(test)]
mod unit_name_tests {
    use super::{numbered, organization_name};
    use aa_play::{Controller, GameData, GameMap, PlayerSetup, SkirmishSetup, World, production};
    use std::sync::Arc;

    #[test]
    #[ignore = "requires AA_GAME_ROOT and the supplied Expanded rules and English strings"]
    fn supplied_divisions_and_recon_use_independent_localized_ordinals() {
        let root = std::path::PathBuf::from(std::env::var_os("AA_GAME_ROOT").unwrap());
        let data = Arc::new(GameData::load(&root).unwrap());
        let mut store = aa_ui::tgi::TgiStore::new(aa_ui::fs::DataRoot::expanded(&root.join("reconstruction")));
        let strings = aa_ui::resources::StringTable::load(&mut store);
        for nation in ["ger", "gbr", "usa", "rus", "jpn"] {
            let numbered = |id: &str| data.def(data.find(id).unwrap()).numbered;
            for kind in ["hq_infantry", "hq_armor", "hq_mechanized", "hq_airborne", "infantry_recon"] {
                assert!(numbered(&format!("regiment_{nation}_{kind}")));
            }
            assert!(!numbered(&format!("{nation}_truck_infantry")));
            assert!(!numbered(&format!("{nation}_corps")));
        }
        let map = GameMap::load_with(&root, "(2v2)Berlin", &data).unwrap();
        let side = |start| PlayerSetup {
            name: format!("Player {start}"), nation: "ger".into(), team: 0, color: [0, 76, 255], controller: Controller::Human, start,
        };
        let setup = SkirmishSetup {
            map_id: "(2v2)Berlin".into(), players: vec![side(0), side(2)], starting_resources: Some(5000.0), seed: 1,
        };
        let mut world = World::new_skirmish(data, Arc::new(map), &setup).unwrap();
        let mut spawn = |owner, id: &str| {
            let def = world.data.find(id).unwrap();
            let at = [30.0 + world.orgs.len() as f32 * 10.0, 60.0].into();
            let org = production::spawn_organization(&mut world, def, owner, at, 0.0, None);
            let title = strings.resolve(&world.data.def(def).name);
            organization_name(&world, Some(&strings), org, &title)
        };
        assert_eq!(spawn(0, "regiment_ger_hq_infantry"), "1st Infantry Division HQ");
        assert_eq!(spawn(0, "regiment_ger_hq_infantry"), "2nd Infantry Division HQ");
        assert_eq!(spawn(1, "regiment_ger_hq_infantry"), "1st Infantry Division HQ");
        for ordinal in ["1st", "2nd"] {
            let name = spawn(0, "regiment_ger_infantry_recon");
            let message = strings.format("game_events_company_commissioned_game_message|*", &[&name]);
            assert_eq!(message, format!("{ordinal} Recon Infantry Regiment commissioned"));
        }
        for (n, expected) in [(0, "Unit"), (3, "3rd Unit"), (11, "11th Unit"), (12, "12th Unit"),
            (13, "13th Unit"), (21, "21st Unit"), (112, "112th Unit")] {
            assert_eq!(numbered(Some(&strings), n, "Unit"), expected);
        }
    }
}

#[cfg(test)]
mod actor_display_tests {
    use super::{actor_values, portrait_model};
    use aa_play::{GameData, World, special_ops};
    use std::sync::Arc;

    #[test]
    #[ignore = "requires AA_GAME_ROOT and the supplied Expanded data"]
    fn selected_hq_and_officer_use_the_authored_portraits_and_values() {
        let root = std::path::PathBuf::from(std::env::var_os("AA_GAME_ROOT").unwrap());
        let files = aa_ui::fs::DataRoot::expanded(&root.join("reconstruction"));
        let data = Arc::new(GameData::load(&root).unwrap());
        let generals = Arc::new(special_ops::GeneralData::load(&root, &data).unwrap());
        let mut w = World::empty(data.clone(), Default::default(), 1);
        special_ops::attach(&mut w, generals.clone());
        let corps = data.find("ger_corps").unwrap();
        for general in &generals.generals {
            special_ops::set_general(&mut w, 0, Some(&general.id)).unwrap();
            let path = portrait_model(&w, data.def(corps), Some(0)).unwrap();
            assert!(path.starts_with("Generals/") && files.exists(&path), "{}: {path}", general.id);
        }
        special_ops::set_general(&mut w, 0, Some("manstein")).unwrap();
        let path = portrait_model(&w, data.def(corps), Some(0)).unwrap();
        assert_eq!(path, "Generals/GER/Manstein/MansteinPortrait.nif");
        for nation in ["ger", "gbr", "rus", "usa", "jpn"] {
            for suffix in ["corps", "corps_dynamic", "hq_infantry", "hq_airborne", "hq_armor", "hq_mechanized"] {
                let id = format!("{nation}_{suffix}");
                assert!(data.def(data.find(&id).unwrap()).show_faction_portrait, "{id}");
            }
            let officer = data.def(data.find(&format!("{nation}_paratrooper_co")).unwrap());
            let infantry = data.def(data.find(&format!("{nation}_infantry_co_portrait")).unwrap());
            assert_eq!(portrait_model(&w, officer, Some(0)), infantry.model);
        }
        let id = w.spawn_actor(corps, None, Default::default(), 0.0);
        let values = actor_values(&w, w.actor(id).unwrap(), None);
        assert_eq!(values.attack.len(), 1);
        assert_eq!(values.attack[0].value, 22);
        assert!(files.exists(&values.attack[0].icon));
        let defense = values.defense.unwrap();
        assert_eq!(defense.value, 5);
        assert!(files.exists(&defense.icon));
    }
}

#[cfg(test)]
mod hotkey_tests {
    use super::*;

    #[test]
    fn prepared_battle_dialogs_match_an_early_escape_and_keep_live_buttons() {
        use aa_ui::fs::DataRoot;
        use aa_ui::message_box::{GAME, MessageBoxRequest};
        use aa_ui::state::widget_flag::ENABLED;
        use std::time::Duration;

        let data = DataRoot::workspace_default();
        if !data.root().is_dir() {
            return;
        }
        let mut ui = Ui::new(data, aa_ui::layout::Screen { width: 1280, height: 720 });
        ui.set_skin(Some("GBR"), DataRoot::workspace_skins());
        let mut hud = GameHud::show(&mut ui, None);
        hud.battle_files_enabled = true;
        let mut loader = ui.widget_loader();
        let menu = BattleDialogs::prepare(&mut loader);
        let hints = loader.take_prepared_art();
        for panel in ["menutile", "messageboxtile"] {
            assert_eq!(hints.iter().filter(|(path, _, _)| path.to_ascii_lowercase().contains(panel)).count(), 6);
        }
        for row in ["listselected", "listhighlight"] {
            assert_eq!(hints.iter().filter(|(path, _, _)| path.to_ascii_lowercase().contains(row)).count(), 2);
        }
        assert!(loader.root.children.is_empty());

        // Hold the worker until after a live click. Even a slow preparation
        // must leave Escape usable and never replace an already open modal.
        let (tx, rx) = std::sync::mpsc::channel();
        hud.dialogs.pending = Some(std::thread::spawn(move || {
            rx.recv_timeout(Duration::from_secs(5)).unwrap();
            (loader, menu)
        }));
        let req = MessageBoxRequest { text: "Battle saved.".into(), buttons: vec![("OK".into(), "Close".into())] };
        hud.open_menu(&mut ui);
        ui.show_message_box(GAME, req.clone());
        assert!(hud.dialogs.pending.is_some());
        let first = ui.draw_list();
        tx.send(()).unwrap();
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while hud.dialogs.pending.is_some() {
            hud.dialogs.poll(&mut ui);
            assert!(std::time::Instant::now() < deadline);
            std::thread::yield_now();
        }
        assert!(hud.dialogs.menu.is_some());
        assert_eq!(ui.message_box_command(0).as_deref(), Some("Close"));
        assert_eq!(first, ui.draw_list());
        ui.close_message_box();
        hud.close_menu(&mut ui);
        hud.open_menu(&mut ui);
        ui.show_message_box(GAME, req);
        assert_eq!(first, ui.draw_list());
        ui.close_message_box();
        hud.close_menu(&mut ui);
        hud.battle_files_enabled = false;
        hud.open_menu(&mut ui);
        for path in ["Root/GameMenuDialog/ButtonSave", "Root/GameMenuDialog/ButtonLoad"] {
            assert_eq!(ui.widget(path).unwrap().flags & ENABLED, 0);
        }
    }

    #[test]
    fn terrain_icons_follow_the_movers_tile_and_required_properties() {
        let mut data = aa_play::GameData::default();
        data.defs.push(aa_play::Def {
            speed_max: 3., properties: vec!["vehicle".into()], health: 500., ..Default::default()
        });
        let mut icons = std::collections::HashMap::new();
        for kind in ["infantry", "vehicle"] {
            data.properties.insert(kind.into(), aa_play::data::PropertyDef {
                id: kind.into(), required_properties: vec![kind.into()], ..Default::default()
            });
            icons.insert(kind.into(), format!("{kind}.png"));
        }
        data.terrain.variations.insert("forest".into(), aa_play::map::TerrainVariationDef {
            properties: vec!["infantry".into(), "vehicle".into(), "vehicle".into()], ..Default::default()
        });
        let map = aa_play::GameMap {
            width: 2, height: 1, cell_size: 2., flags: vec![0, 0],
            cell_variation: vec![0, 1], variations: vec!["grass".into(), "forest".into()], ..Default::default()
        };
        let mut w = World::empty(data.into(), map.into(), 1);
        let id = w.spawn_actor(0, None, [3., 1., 0.].into(), 0.);
        let mut out = Vec::new();
        terrain_icons(&w, w.actor(id).unwrap(), &icons, &mut out);
        assert_eq!(out, ["vehicle.png"]);
        w.actors[id as usize].pos.x = 1.;
        out.clear();
        terrain_icons(&w, w.actor(id).unwrap(), &icons, &mut out);
        assert!(out.is_empty());
    }

    #[test]
    fn intrinsic_icons_skip_missing_art_and_keep_the_first_visible_occurrence() {
        let ids = ["move", "hidden", "recon", "also_move"].map(String::from);
        let art = std::collections::HashMap::from([
            ("move".into(), "movement.png".into()),
            ("also_move".into(), "movement.png".into()),
            ("recon".into(), "morale.png".into()),
        ]);
        assert_eq!(intrinsic_icons(ids.iter(), &art), ["movement.png", "morale.png"]);
        assert!(intrinsic_icons(ids[1..2].iter(), &art).is_empty());
    }

    fn supplied_hud_skirmish() -> (World, Ui) {
        use aa_play::{Controller, GameData, GameMap, PlayerSetup, SkirmishSetup};
        let root = std::path::PathBuf::from(std::env::var_os("AA_GAME_ROOT").unwrap());
        let data = std::sync::Arc::new(GameData::load(&root).unwrap());
        let map = GameMap::load_with(&root, "(2v2)Berlin", &data).unwrap();
        let side = |start| PlayerSetup {
            name: format!("Player {start}"), nation: "ger".into(), team: start as u32,
            color: [0, 76, 255], controller: Controller::Human, start,
        };
        let setup = SkirmishSetup {
            map_id: "(2v2)Berlin".into(), players: vec![side(0), side(2)], starting_resources: Some(5000.), seed: 1,
        };
        let world = World::new_skirmish(data, map.into(), &setup).unwrap();
        let ui = Ui::new(aa_ui::fs::DataRoot::expanded(&root.join("reconstruction")), aa_ui::layout::Screen { width: 1600, height: 900 });
        (world, ui)
    }

    #[test]
    #[ignore = "requires AA_GAME_ROOT and the supplied Expanded HUD"]
    fn observer_number_keys_match_buttons_and_switch_the_view_only() {
        let (world, mut ui) = supplied_hud_skirmish();
        let mut b = Battle::new(world, 0);
        b.observe();
        let mut hud = GameHud::show(&mut ui, Some(&b));
        let shown = |ui: &Ui, path| ui.widget(path).is_some_and(|w| w.flags & 1 != 0);
        assert!(!shown(&ui, "Root/Game/EconomyBar"));
        assert!(!shown(&ui, "Root/Game/FactionExperience"));
        assert!(hud.slot_commands[10].is_none());

        for (step, (key, slot, view)) in [
            (KeyCode::Digit1, 0, Some(0)), (KeyCode::Digit2, 1, Some(1)), (KeyCode::Digit0, 11, None)
        ].into_iter().enumerate() {
            let click = hud.slot_commands[slot].clone().unwrap();
            let expected = Some(vec![GameAction::ObserveKingdom(view)]);
            assert_eq!(hud.hotkey(&mut ui, key), expected);
            assert_eq!(hud.command(&mut ui, &click), expected);
            b.set_view_kingdom(view);
            ui.update((step as u64 + 1) * 1000);
            hud.update(&mut ui, &b);
            assert_eq!(b.view_kingdom(), view);
            assert_eq!(b.local_kingdom(), None);
            assert_eq!(shown(&ui, "Root/Game/EconomyBar"), view.is_some());
            assert_eq!(shown(&ui, "Root/Game/FactionExperience"), view.is_some());
        }
    }

    #[test]
    #[ignore = "requires AA_GAME_ROOT and the supplied Expanded HUD"]
    fn faction_experience_rounds_only_at_the_one_second_label_refresh() {
        use aa_play::special_ops::{self, General, GeneralData};
        let (mut world, mut ui) = supplied_hud_skirmish();
        let general = General { id: "test".into(), experience_max: 5000., ..Default::default() };
        special_ops::attach(&mut world, std::sync::Arc::new(GeneralData { generals: vec![general], ..Default::default() }));
        special_ops::set_general(&mut world, 0, Some("test")).unwrap();
        special_ops::restore_commander(&mut world, 0, 219.75, vec![]);
        let mut b = Battle::new(world, 0);
        let stock = b.world.kingdoms[0].stockpile;
        let label = |ui: &Ui| {
            let widget = ui.widget("Root/Game/FactionExperience").unwrap();
            let aa_ui::ve::VeKind::Label(l) = &widget.sub_ve.as_ref().unwrap().kind else { panic!("missing XP label") };
            l.text.clone()
        };
        let mut hud = GameHud::show(&mut ui, Some(&b));
        assert!(label(&ui).ends_with(" 220/5000"));
        assert_eq!(special_ops::experience(&b.world, 0), Some((219.75, 5000.)));

        special_ops::restore_commander(&mut b.world, 0, 221.25, vec![]);
        ui.update(999);
        hud.update(&mut ui, &b);
        assert!(label(&ui).ends_with(" 220/5000"));
        ui.update(1000);
        hud.update(&mut ui, &b);
        assert!(label(&ui).ends_with(" 221/5000"));
        assert_eq!(special_ops::experience(&b.world, 0), Some((221.25, 5000.)));

        // Without a general the estimate goes through the same formatter.
        b.world.special_ops.commanders.clear();
        hud.starting_experience = 32.75;
        ui.update(2000);
        hud.update(&mut ui, &b);
        assert!(label(&ui).ends_with(" 33/5000"));
        assert_eq!(b.world.kingdoms[0].stockpile, stock);
    }

    #[test]
    #[ignore = "requires the supplied game events and English localization"]
    fn only_builder_completion_announces_construction_to_the_owner() {
        use aa_play::Event::{ConstructionFinished, Deployed};
        let mut data = aa_play::GameData::default();
        data.defs.push(aa_play::Def { class: Some(DefClass::Building), name: "#ger_hq_infantry_Thing_name".into(), ..Default::default() });
        data.defs.push(aa_play::Def { name: "#ger_bunker_artillery_Thing_name".into(), ..Default::default() });
        let mut world = World::empty(data.into(), Default::default(), 1);
        let hq = world.spawn_actor(0, Some(0), Default::default(), 0.);
        let bunker = world.spawn_actor(1, Some(0), [12., 16., 0.].into(), 0.);
        let enemy = world.spawn_actor(1, Some(1), [22., 26., 0.].into(), 0.);
        let mut b = Battle::new(world, 0);
        let mut ui = Ui::new(aa_ui::fs::DataRoot::workspace_default(), aa_ui::layout::Screen { width: 1280, height: 720 });
        let mut hud = GameHud::show(&mut ui, None);
        ui.messages.clear();
        b.frame_events = vec![Deployed { building: hq }, ConstructionFinished { actor: enemy, kingdom: 1 }];
        hud.messages(&mut ui, &b);
        assert!(ui.messages.messages.is_empty());
        assert!(hud.events.sounds.is_empty());
        assert!(hud.events.pings.is_empty());

        b.frame_events.clear();
        b.world.books.actor_mut(hq).saved_siege = true;
        assert!(aa_play::supply::under_siege(&b.world, hq));
        hud.messages(&mut ui, &b);
        assert!(ui.messages.messages.is_empty());
        assert!(hud.events.sounds.is_empty());
        assert!(hud.events.pings.is_empty());

        b.frame_events = vec![ConstructionFinished { actor: bunker, kingdom: 0 }];
        hud.messages(&mut ui, &b);
        let messages = &ui.messages.messages;
        assert_eq!(messages.len(), 1);
        assert_eq!(messages[0].text, "Artillery Battery construction complete");
        assert_eq!(messages[0].kind, "BUILDING_GENERIC");
        assert_eq!(messages[0].location, Some((12., 16.)));
    }

    #[test]
    #[ignore = "requires the supplied game events and English localization"]
    fn lost_bombard_target_notifies_only_the_owner_without_a_refusal_sound() {
        use aa_play::Event::BombardTargetLost;
        let mut data = aa_play::GameData::default();
        data.defs.push(aa_play::Def { name: "#ger_bunker_artillery_Thing_name".into(), ..Default::default() });
        data.defs.push(aa_play::Def { name: "#regiment_ger_infantry_artillery_name".into(), ..Default::default() });
        let mut world = World::empty(data.into(), Default::default(), 1);
        let battery = world.spawn_actor(0, Some(0), Default::default(), 0.);
        world.orgs.push(aa_play::Organization {
            id: 0, def: 1, kingdom: 0, members: Vec::new(), hq: None, order: Default::default(),
            anchor: Default::default(), heading: 0., morale: 1., experience: 0., alive: true,
        });
        world.books.org_mut(0).name_number = 2;
        let mut b = Battle::new(world, 0);
        b.frame_events = vec![
            BombardTargetLost { kingdom: 0, unit: Unit::Actor(battery), at: [12., 16.].into() },
            BombardTargetLost { kingdom: 0, unit: Unit::Org(0), at: [22., 26.].into() },
            BombardTargetLost { kingdom: 1, unit: Unit::Org(0), at: [32., 36.].into() },
        ];
        let mut ui = Ui::new(aa_ui::fs::DataRoot::workspace_default(), aa_ui::layout::Screen { width: 1280, height: 720 });
        let mut hud = GameHud::show(&mut ui, None);
        ui.messages.clear();
        hud.messages(&mut ui, &b);
        hud.events.message_sounds(&ui);
        let messages = &ui.messages.messages;
        assert_eq!(messages.len(), 2);
        assert!(messages.iter().all(|m| m.kind == "COMPANY_NEGATIVE"));
        assert_eq!(messages[0].text, "2nd Mortar Infantry Regiment lost bombard target in fog");
        assert_eq!(messages[0].location, Some((22., 26.)));
        assert_eq!(messages[1].text, "Artillery Battery lost bombard target in fog");
        assert_eq!(messages[1].location, Some((12., 16.)));
        assert!(hud.events.sounds.is_empty());
        assert!(hud.events.pings.is_empty());
    }

    #[test]
    #[ignore = "requires AA_GAME_ROOT and the supplied Expanded 16.1 data"]
    fn recon_intrinsics_precede_formation_and_clear_on_selection_change() {
        let (mut world, mut ui) = supplied_hud_skirmish();
        let recon = world.data.find("regiment_ger_infantry_recon").unwrap();
        let regular = world.data.find("regiment_ger_infantry").unwrap();
        let scout = aa_play::production::spawn_organization(&mut world, recon, 0, [42., 60.].into(), 0., None);
        let infantry = aa_play::production::spawn_organization(&mut world, regular, 0, [56., 60.].into(), 0., None);
        let mut b = Battle::new(world, 0);
        b.selection = vec![Unit::Org(scout)];
        let mut hud = GameHud::show(&mut ui, Some(&b));
        let visible_icons = |ui: &Ui| {
            (0..7).filter_map(|i| {
                let w = ui.widget(&format!("{DISPLAY}/Properties/{}", seg("PropertyBar", i))).unwrap();
                if w.flags & 1 == 0 { return None; }
                let aa_ui::ve::VeKind::Decal(d) = &w.sub_ve.as_ref().unwrap().kind else { panic!("missing property decal") };
                d.texture.clone()
            }).collect::<Vec<_>>()
        };
        let movement = "/Properties/PropertyIcons/IconPropertyMovement.png";
        let morale = "/Properties/PropertyIcons/IconPropertyMorale.png";
        let formation = "/Properties/PropertyIcons/IconPropertyFormationAggressive.png";
        assert_eq!(&visible_icons(&ui)[..3], &[movement, morale, formation]);
        b.selection = vec![Unit::Org(infantry)];
        hud.update(&mut ui, &b);
        let icons = visible_icons(&ui);
        assert_eq!(icons[0], formation);
        assert!(icons.iter().all(|icon| icon != movement && icon != morale));
    }

    #[test]
    #[ignore = "requires AA_GAME_ROOT and the supplied Expanded 16.1 data"]
    fn corps_and_mobile_division_have_distinct_commands_and_attachment_slots() {
        use aa_play::production;
        let (mut world, mut ui) = supplied_hud_skirmish();
        let data = world.data.clone();
        let corps = world.actors.iter().find(|a| a.kingdom == Some(0) && a.def == data.find("ger_corps").unwrap()).unwrap().id;
        let hq = data.find("regiment_ger_hq_infantry").unwrap();
        let division = production::spawn_organization(&mut world, hq, 0, [42., 60.].into(), 0., None);
        let other = production::spawn_organization(&mut world, hq, 1, [56., 60.].into(), 0., None);
        let mut b = Battle::new(world, 0);
        b.selection = vec![Unit::Actor(corps)];
        let mut hud = GameHud::show(&mut ui, Some(&b));
        assert_eq!(hud.slot_native[0].as_deref(), Some("ActorCommand recruit"));
        assert_eq!(hud.slot_commands[8], None);
        assert_eq!(hud.last_hq, None);

        b.selection = vec![Unit::Org(division)];
        hud.update(&mut ui, &b);
        let truck = aa_play::ids::target_actor(&b.world, Unit::Org(division)).unwrap();
        assert_eq!(hud.last_hq, Some(truck));
        let buttons: Vec<_> = hud.slot_native.iter().enumerate().filter_map(|(i, c)| Some((i, c.as_deref()?))).collect();
        assert_eq!(buttons, [
            (0, "ActorCommand move"), (2, "ActorCommand retreat"), (3, "ActorCommand stop"),
            (4, "CommandAll"), (6, "ActorCommand guard"), (7, "ActorCommand explore"),
            (9, "ActorCommand unpack"), (11, "ActorCommand disband"),
        ]);
        assert_eq!(hud.command(&mut ui, "CommandAll"), Some(vec![GameAction::CommandAll { building: truck }]));
        let visible_slots = |ui: &Ui| (0..6).filter(|&i| {
            let p = format!("{DISPLAY}/HQAttached/{}", seg("HQAttachedOrganization", i));
            ui.widget(&p).is_some_and(|w| w.flags & 1 != 0)
        }).count();
        assert_eq!(visible_slots(&ui), 5);
        let unpack = "Root/Game/ControlPanel/ActionButtons/ActionButtonsButton#9";
        hud.armed = Some(TargetOrder::Deploy(truck));
        hud.set_placing(Some((data.find("ger_hq_infantry").unwrap(), false)));
        hud.update(&mut ui, &b);
        assert_eq!(hud.slot_commands[9], Some(format!("AAPlay unpack {truck}")));
        assert_eq!(ui.widget(unpack).unwrap().flags & aa_ui::state::widget_flag::SELECTED, 0);
        hud.armed = None;
        hud.set_placing(None);
        b.selection = vec![Unit::Org(other)];
        hud.update(&mut ui, &b);
        assert_eq!(visible_slots(&ui), 0);
        assert!(hud.slot_commands.iter().all(Option::is_none));
        assert_eq!(hud.command(&mut ui, "CommandAll"), Some(vec![]));
    }

    #[test]
    fn hq_queue_keeps_the_real_cancel_index_and_paused_time() {
        use aa_play::books::{Queue, QueueItem};
        let mut q = Queue {
            items: vec![
                QueueItem { research: Some("technology".into()), ..Default::default() },
                QueueItem { def: 17, attaches: true, ..Default::default() },
            ],
            deadline: 12.0,
            duration: 8.0,
            paused_at: Some(6.0),
            ..Default::default()
        };
        let queue = queue_entries(&q, 10.0);
        assert_eq!(queue[0].progress, 0.25);
        let slot = queue.iter().find(|i| i.attaches).unwrap();
        assert_eq!((slot.index, slot.def, slot.progress), (1, 17, 0.0));
        q.items.remove(0);
        q.paused_at = None;
        let queue = queue_entries(&q, 10.0);
        assert_eq!((queue[0].index, queue[0].def, queue[0].progress), (0, 17, 0.75));
        assert_eq!(queue_entries(&q, 15.0)[0].progress, 1.0);
        assert_eq!(queue_entries(&q, 3.0)[0].progress, 0.0);
        q.deadline = 0.0;
        assert_eq!(queue_entries(&q, 10.0)[0].progress, 0.0);
    }

    #[test]
    fn display_priorities_use_real_mask_indices_and_first_on_tie() {
        use aa_play::data::ActorStateDef;
        use aa_play::orders::mask::state_names;
        let defs = [
            ("mind_resting", 4), ("mind_moving", 8), ("mind_building", 8), ("disabled", 4),
            ("construction", 10), ("structure_packing", 14), ("structure_unpacking", 14),
            ("structure_recruiting", 8), ("structure_researching", 8), ("active_construction", 2), ("out_of_supply", 6),
        ].into_iter().map(|(id, priority)| (id.to_string(), ActorStateDef { priority, ..Default::default() })).collect();
        let state = |n| display_state(state_names(n), &defs);
        let idle = 1u64 << 12;
        assert_eq!(state(idle | 1 << 8), Some("mind_moving"));
        assert_eq!(state(idle | 1 << 2 | 1 << 8), Some("mind_building"));
        assert_eq!(state(idle | 1 << 31), Some("structure_recruiting"));
        assert_eq!(state(idle | 1 << 28), Some("structure_researching"));
        assert_eq!(state(idle | 1 << 21 | 1 << 32), Some("construction"));
        assert_eq!(state(idle | 1 << 25), Some("structure_packing"));
        assert_eq!(state(idle | 1 << 26), Some("structure_unpacking"));

        let mut data = aa_play::GameData::default();
        data.actor_states = defs;
        data.defs.push(aa_play::Def::default());
        let mut world = World::empty(data.into(), aa_play::GameMap::default().into(), 1);
        let id = world.spawn_actor(0, None, Default::default(), 0.0);
        let unit = Unit::Actor(id);
        world.books.actor_mut(id).constructing = true;
        assert_eq!(unit_state(&world, unit, true), Some("construction"));
        world.books.actor_mut(id).constructing = false;
        world.books.actor_mut(id).queue.items.push(Default::default());
        assert_eq!(unit_state(&world, unit, true), Some("structure_recruiting"));
        world.books.actor_mut(id).queue.items[0].research = Some("tech".into());
        assert_eq!(unit_state(&world, unit, true), Some("structure_researching"));
        world.books.actor_mut(id).disabled = true;
        assert_eq!(unit_state(&world, unit, true), Some("disabled"));
        // out of supply is said of the own side only
        world.books.actor_mut(id).disabled = false;
        world.books.actor_mut(id).queue.items.clear();
        world.books.actor_mut(id).out_of_supply = true;
        assert_eq!(unit_state(&world, unit, true), Some("out_of_supply"));
        assert_eq!(unit_state(&world, unit, false), Some("mind_resting"));
    }

    #[test]
    fn regiment_bars_convert_morale_points_and_preserve_attack_efficiency() {
        let mut combat = aa_play::combat::OrgCombat::default();
        combat.initialized = true;
        combat.morale_max = 200.0;
        combat.breakpoint = 50.0;
        combat.attack_efficiency = 0.6;
        combat.attack_efficiency_desired = 0.9;
        assert_eq!(regiment_bars(100.0, Some(&combat)), ((0.5, 0.25), (0.6, 0.9)));
        combat.morale_max = 0.0;
        assert_eq!(regiment_bars(0.0, Some(&combat)), ((1.0, 0.0), (0.6, 0.9)));
    }

    #[test]
    fn replacement_progress_and_hq_health_distinguish_casualties_from_unused_slots() {
        let mut data = aa_play::GameData::default();
        data.defs.push(aa_play::Def {
            slots: vec![(1, [0.0; 2]), (1, [0.0; 2]), (aa_play::data::NO_DEF, [0.0; 2])],
            ..Default::default()
        });
        data.defs.push(aa_play::Def { health: 100.0, ..Default::default() });
        let mut world = World::empty(data.into(), aa_play::GameMap::default().into(), 1);
        let id = world.spawn_actor(1, Some(0), Default::default(), 0.0);
        world.actors[id as usize].slot = Some(0);
        let combat = &mut world.combat.actors[id as usize];
        combat.initialized = true;
        combat.max_health = 200.0;
        world.orgs.push(aa_play::Organization {
            id: 0, def: 0, kingdom: 0, members: vec![id], hq: None,
            order: Default::default(), anchor: Default::default(), heading: 0.0,
            morale: 0.0, experience: 0.0, alive: true,
        });
        world.books.org_mut(0).progress = vec![0.0, 25.0, 0.0];
        let org = &world.orgs[0];
        assert_eq!(member_slot(&world, org, 0), Some((1, 0.5, 200.0, false)));
        assert_eq!(member_slot(&world, org, 1), Some((1, 0.25, 100.0, true)));
        assert_eq!(member_slot(&world, org, 2), None);
        assert_eq!(attachment_health(&world, org), 0.25);
    }

    #[test]
    fn formations_know_what_they_give_and_cost() {
        let mut ui = Ui::new(aa_ui::fs::DataRoot::workspace_default(), aa_ui::layout::Screen { width: 1280, height: 720 });
        let all = load_formations(&mut ui);
        let of = |id: &str| (all[id].aggressive, all[id].modifiers.iter().map(|m| (m.kind.clone(), m.attribute.clone().unwrap(), m.amount)).collect::<Vec<_>>());
        let times = |attribute: &str, amount| ("MULTIPLY".to_string(), attribute.to_string(), amount);
        assert_eq!(of("regiment_aggressive"), (true, vec![times("SPEED_MAX", -0.25)]));
        assert_eq!(of("regiment_defensive"), (true, vec![times("ATTACK_EFFICIENCY_DESIRED", -0.25)]));
        assert_eq!(of("regiment_column"), (false, vec![times("SPEED_MAX", 0.25), times("ATTACK_EFFICIENCY_DESIRED", -0.5)]));
    }

    #[test]
    fn formation_tips_follow_the_button_index_in_both_panels() {
        let mut ui = Ui::new(aa_ui::fs::DataRoot::workspace_default(), aa_ui::layout::Screen { width: 1280, height: 720 });
        let mut hud = GameHud::show(&mut ui, None);
        hud.formation_tips = ["First", "Second", "Third"].map(|n| (n.to_string(), String::new())).to_vec();
        for panel in ["CompanyDisplay/FormationButtons", "GroupDisplay/GroupFormationButtons"] {
            let path = format!("Root/Game/ControlPanel/ObjectDisplay/{panel}/FormationButton");
            assert_eq!(hud.tooltip(&path).unwrap().0, "First");
            assert_eq!(hud.tooltip(&format!("{path}#1")).unwrap().0, "Second");
            assert_eq!(hud.tooltip(&format!("{path}#2/FormationButtonDecal")).unwrap().0, "Third");
            assert!(hud.tooltip(&format!("{path}#3")).is_none());
        }
    }

    #[test]
    fn purchases_close_the_submenu_and_keep_the_order() {
        let mut ui = Ui::new(aa_ui::fs::DataRoot::workspace_default(), aa_ui::layout::Screen { width: 1280, height: 720 });
        let mut hud = GameHud::show(&mut ui, None);
        for def in [23, 24] {
            assert_eq!(hud.command(&mut ui, "AAPlay recruit_page 9"), Some(vec![]));
            assert_eq!(hud.page, ActionPage::Recruit(9));
            assert!(hud.action("recruit 9").is_none());
            assert_eq!(hud.page, ActionPage::Recruit(9));
            assert_eq!(hud.command(&mut ui, &format!("AAPlay recruit 9 {def}")),
                       Some(vec![GameAction::Recruit { building: 9, def }]));
            assert_eq!(hud.page, ActionPage::Main);
        }
        hud.action("research_page 9");
        assert_eq!(hud.page, ActionPage::Research(9));
        assert_eq!(hud.action("research 9 3"), Some(GameAction::Research { building: 9, index: 3 }));
        assert_eq!(hud.page, ActionPage::Main);
        hud.action("recruit_page 9");
        assert_eq!(hud.action("cancel_recruit 9 0"), Some(GameAction::CancelRecruit { building: 9, index: 0 }));
        assert_eq!(hud.page, ActionPage::Recruit(9));
    }

    #[test]
    fn named_and_numbered_group_slots_agree() {
        for i in 0..10 {
            assert_eq!(group_slot(&format!("group_{}", i + 1)), Some(i));
            assert_eq!(group_slot(&i.to_string()), Some(i));
        }
        for invalid in ["", "group_0", "group_11", "group_x", "10", "-1"] {
            assert_eq!(group_slot(invalid), None);
        }
    }

    #[test]
    fn group_hotkeys_and_floater_issue_the_same_actions() {
        let data = aa_ui::fs::DataRoot::workspace_default();
        if !data.root().is_dir() {
            return;
        }
        let mut ui = Ui::new(data, aa_ui::layout::Screen { width: 1024, height: 768 });
        let mut hud = GameHud::show(&mut ui, None);
        for backward in [false, true] {
            hud.set_key_modifiers(false, backward, false);
            assert_eq!(hud.hotkey(&mut ui, KeyCode::Tab), Some(vec![GameAction::CycleContext { backward }]));
        }
        hud.set_key_modifiers(false, false, false);
        assert_eq!(hud.hotkey(&mut ui, KeyCode::F5), Some(vec![GameAction::CycleIdle(2)]));
        assert_eq!(hud.hotkey(&mut ui, KeyCode::F6), Some(vec![GameAction::CycleIdle(1)]));
        for (key, slot) in [(KeyCode::Digit1, 0), (KeyCode::Digit0, 9)] {
            hud.set_key_modifiers(true, false, false);
            assert_eq!(hud.hotkey(&mut ui, key), Some(vec![GameAction::SaveGroup(slot)]));
            hud.set_key_modifiers(false, false, false);
            let click = hud.command(&mut ui, &format!("SelectGroup {slot}"));
            assert_eq!(click, Some(vec![GameAction::SelectGroup(slot)]));
            assert_eq!(hud.hotkey(&mut ui, key), click);
        }
    }

    /// Every key the client maps has a name in the original's key table,
    /// and the action hotkeys' letters and digits are the table's.
    #[test]
    fn virtual_keys_are_the_key_table_codes() {
        use aa_ui::hotkeys::{KEY_NAMES, key_code};
        let keys = [
            KeyCode::KeyA, KeyCode::KeyZ, KeyCode::Digit0, KeyCode::Digit9, KeyCode::Numpad4, KeyCode::F1, KeyCode::F12,
            KeyCode::Delete, KeyCode::Escape, KeyCode::Tab, KeyCode::Minus, KeyCode::Equal, KeyCode::Backslash,
            KeyCode::BracketLeft, KeyCode::BracketRight, KeyCode::Backquote, KeyCode::PrintScreen, KeyCode::Pause,
            KeyCode::NumpadSubtract, KeyCode::NumpadAdd, KeyCode::Home, KeyCode::End, KeyCode::PageUp, KeyCode::PageDown,
        ];
        for k in keys {
            let c = virtual_key(k).unwrap_or_else(|| panic!("{k:?}"));
            assert!(KEY_NAMES.iter().any(|(_, v)| *v == c), "{k:?} {c:#x}");
        }
        assert_eq!(virtual_key(KeyCode::KeyA), key_code("a"));
        assert_eq!(virtual_key(KeyCode::Delete), key_code("delete"));
        assert_eq!(virtual_key(KeyCode::Numpad4), key_code("numpad-left"));
        assert_eq!(virtual_key(KeyCode::Equal), key_code("plus"));
        assert_eq!(virtual_key(KeyCode::Backquote), key_code("grave"));
    }

    #[test]
    fn wasd_pan_suppresses_unmodified_wasd_hotkeys_but_preserves_ctrl_chords_and_legacy_mode() {
        let data = aa_ui::fs::DataRoot::workspace_default();
        if !data.root().is_dir() {
            return;
        }
        // 1. Test unmodified classic WASD bindings (stock Data/Localization/Hotkeys/Actions).
        let stock = aa_ui::fs::DataRoot::new(
            aa_ui::fs::DataRoot::reconstruction_dir().join("assets/original/Data"),
        );
        let mut ui = Ui::new(stock, aa_ui::layout::Screen { width: 1280, height: 720 });
        ui.uvars.set_str("HotkeyConfiguration", "classic_hotkey_config");
        let mut hud = GameHud::show(&mut ui, None);
        hud.slot_commands[1] = Some("AAPlay kill".into());
        hud.slot_native[1] = Some("ActorCommand kill".into());
        hud.slot_enabled[1] = true;
        hud.slot_commands[3] = Some("AAPlay stop".into());
        hud.slot_native[3] = Some("ActorCommand stop".into());
        hud.slot_enabled[3] = true;
        hud.formation_widget = Some("CompanyFormationButtons");
        hud.formation_tips = ["Line", "Wedge", "Column"].map(|n| (n.to_string(), String::new())).to_vec();

        // Default (wasd_pan_active = false): classic A (Attack), S (Stop), W (Formation 1) work.
        assert!(!hud.wasd_pan_active());
        hud.set_key_modifiers(false, false, false);
        assert_eq!(hud.hotkey(&mut ui, KeyCode::KeyA), Some(vec![GameAction::Target(TargetOrder::Attack)]));
        assert_eq!(hud.hotkey(&mut ui, KeyCode::KeyS), Some(vec![GameAction::Stop]));
        assert_eq!(hud.hotkey(&mut ui, KeyCode::KeyW), Some(vec![GameAction::SetFormation(1)]));
        assert_eq!(hud.action_hotkey_label(1, Some("ActorCommand kill")), "A");
        assert_eq!(hud.action_hotkey_label(3, Some("ActorCommand stop")), "S");

        // Enable WASD camera pan: unmodified W/A/S/D must be ignored by battle hotkeys.
        hud.set_wasd_pan_active(true);
        assert!(hud.wasd_pan_active());
        hud.set_key_modifiers(false, false, false);
        for key in [KeyCode::KeyW, KeyCode::KeyA, KeyCode::KeyS, KeyCode::KeyD] {
            assert_eq!(hud.hotkey(&mut ui, key), None, "{key:?} must not fire battle hotkey while WASD pan is active");
        }
        // Shift+WASD (no Ctrl/Alt) is also ignored by battle hotkeys while WASD pan is active.
        hud.set_key_modifiers(false, true, false);
        assert_eq!(hud.hotkey(&mut ui, KeyCode::KeyA), None);
        assert_eq!(hud.hotkey(&mut ui, KeyCode::KeyS), None);
        // Action hotkey badge omits suppressed unmodified A/S when WASD pan is active.
        assert_ne!(hud.action_hotkey_label(1, Some("ActorCommand kill")), "A");
        assert_ne!(hud.action_hotkey_label(3, Some("ActorCommand stop")), "S");

        // Non-WASD hotkeys and Ctrl chords (e.g. Ctrl+1 SaveGroup) continue working normally!
        hud.set_key_modifiers(false, false, false);
        assert_eq!(hud.hotkey(&mut ui, KeyCode::F5), Some(vec![GameAction::CycleIdle(2)]));
        hud.set_key_modifiers(true, false, false);
        assert_eq!(hud.hotkey(&mut ui, KeyCode::Digit1), Some(vec![GameAction::SaveGroup(0)]));

        // Turning WASD pan back OFF restores classic A/S hotkeys immediately.
        hud.set_wasd_pan_active(false);
        hud.set_key_modifiers(false, false, false);
        assert_eq!(hud.hotkey(&mut ui, KeyCode::KeyA), Some(vec![GameAction::Target(TargetOrder::Attack)]));
        assert_eq!(hud.hotkey(&mut ui, KeyCode::KeyS), Some(vec![GameAction::Stop]));

        // 2. Also verify stock Visual grid hotkeys (W=slot 1, A=slot 4, S=slot 5, D=slot 6).
        ui.uvars.set_str("HotkeyConfiguration", "visual_hotkey_config");
        let mut visual_hud = GameHud::show(&mut ui, None);
        visual_hud.slot_commands[1] = Some("AAPlay kill".into());
        visual_hud.slot_enabled[1] = true;
        visual_hud.slot_commands[4] = Some("AAPlay stop".into());
        visual_hud.slot_enabled[4] = true;
        visual_hud.set_key_modifiers(false, false, false);
        assert_eq!(visual_hud.hotkey(&mut ui, KeyCode::KeyW), Some(vec![GameAction::Target(TargetOrder::Attack)]));
        assert_eq!(visual_hud.hotkey(&mut ui, KeyCode::KeyA), Some(vec![GameAction::Stop]));
        visual_hud.set_wasd_pan_active(true);
        assert_eq!(visual_hud.hotkey(&mut ui, KeyCode::KeyW), None);
        assert_eq!(visual_hud.hotkey(&mut ui, KeyCode::KeyA), None);
        assert_ne!(visual_hud.action_hotkey_label(1, None), "W");
        assert_ne!(visual_hud.action_hotkey_label(4, None), "A");

        // 3. Expanded v16.1 Alt+A/Alt+S bindings still fire when Alt is held even with WASD pan ON!
        let mut exp_ui = Ui::new(data, aa_ui::layout::Screen { width: 1280, height: 720 });
        exp_ui.uvars.set_str("HotkeyConfiguration", "classic_hotkey_config");
        let mut exp_hud = GameHud::show(&mut exp_ui, None);
        exp_hud.slot_commands[1] = Some("AAPlay kill".into());
        exp_hud.slot_native[1] = Some("ActorCommand kill".into());
        exp_hud.slot_enabled[1] = true;
        exp_hud.slot_commands[3] = Some("AAPlay stop".into());
        exp_hud.slot_native[3] = Some("ActorCommand stop".into());
        exp_hud.slot_enabled[3] = true;
        exp_hud.set_wasd_pan_active(true);
        exp_hud.set_key_modifiers(false, false, true);
        assert_eq!(exp_hud.hotkey(&mut exp_ui, KeyCode::KeyA), Some(vec![GameAction::Target(TargetOrder::Attack)]));
        assert_eq!(exp_hud.hotkey(&mut exp_ui, KeyCode::KeyS), Some(vec![GameAction::Stop]));
        assert_eq!(exp_hud.action_hotkey_label(1, Some("ActorCommand kill")), "A+A");
        assert_eq!(exp_hud.action_hotkey_label(3, Some("ActorCommand stop")), "A+S");
    }

    #[test]
    fn modern_unit_snapshot_preserves_group_minis_per_person_bars_and_all_company_slots() {
        use aa_ui::hud::{GroupInfo, MiniInfo, MiniKind};

        // 1. Multi-unit GroupSelection preserves EVERY mini-card + per-person health bar!
        let group = HudSelection::Group(Box::new(GroupInfo {
            name: "1st Infantry Regiment".into(),
            owner: Some(OwnerInfo {
                name: "Player".into(),
                rank_glyph: None,
                kingdom_color: [0.2, 0.5, 1.0],
                relation_color: None,
            }),
            minis: vec![
                MiniInfo {
                    gtid: 101,
                    name: "1st Infantry Regiment".into(),
                    maxima: BarMaxima::default(),
                    kind: MiniKind::Company {
                        org: 7,
                        health: Some(0.85),
                        morale: (0.90, 0.25),
                        attack_efficiency: (0.75, 1.0),
                        bars: vec![
                            (1.0, 100.0), (0.8, 100.0), (0.5, 100.0), (0.2, 100.0),
                            (0.0, 100.0), (1.2, 100.0), (0.65, 100.0), (0.95, 100.0),
                        ],
                        retreat: Some("ActorCommand retreat 101".into()),
                    },
                },
                MiniInfo {
                    gtid: 202,
                    name: "HQ Truck".into(),
                    maxima: BarMaxima::default(),
                    kind: MiniKind::Simple {
                        icon: Some("/UI/Icons/Truck.png".into()),
                        health: 0.60,
                    },
                },
            ],
            formations: Vec::new(),
        }));
        let snap = modern_unit_from_selection(&group).expect("group snapshot");
        assert!(snap.is_group);
        assert_eq!(snap.group_count, 2);
        assert_eq!(snap.group_minis.len(), 2);
        let c = &snap.group_minis[0];
        assert_eq!(c.gtid, 101);
        assert_eq!(c.org_id, Some(7));
        assert_eq!(c.primary_health, Some(0.85));
        assert_eq!(c.morale, 0.90);
        assert_eq!(c.attack_efficiency, 0.75);
        assert_eq!(c.member_bars, vec![1.0, 0.8, 0.5, 0.2, 0.0, 1.0, 0.65, 0.95]);
        assert_eq!(c.retreat_cmd.as_deref(), Some("ActorCommand retreat 101"));
        let s = &snap.group_minis[1];
        assert_eq!(s.gtid, 202);
        assert_eq!(s.org_id, None);
        assert_eq!(s.icon.as_deref(), Some("/UI/Icons/Truck.png"));
        assert_eq!(s.primary_health, Some(0.60));
        assert!(s.member_bars.is_empty());

        // 2. Single-unit CompanySelection keeps leader HP on portrait bar and ALL >8 non-leader slots!
        let mut slots = Vec::new();
        for i in 0..11 {
            slots.push(LayoutSlot {
                position: i,
                definition: 0,
                unit: Some(UnitIcon {
                    texture: Some(format!("soldier_{i}.png")),
                    name: format!("Soldier {i}"),
                    max_health: 100.0,
                    health: if i == 0 { 0.72 } else { 0.90 },
                    replenishing: false,
                    alt_background: false,
                }),
            });
        }
        let company = HudSelection::Company(Box::new(CompanyInfo {
            name: "Heavy Infantry".into(),
            owner: None,
            portrait_model: Some("officer.nif".into()),
            banner_model: None,
            values: Default::default(),
            health: 0.72,
            maxima: BarMaxima::default(),
            morale: (0.8, 0.2),
            attack_efficiency: (1.0, 1.0),
            supply: None,
            economy: None,
            state: None,
            slots,
            leader_slot: 0,
            hq: None,
            formations: Vec::new(),
            properties: Vec::new(),
        }));
        let csnap = modern_unit_from_selection(&company).expect("company snapshot");
        assert!(!csnap.is_group);
        assert!((csnap.health_frac - (0.72 + 10.0 * 0.9) / 11.0).abs() < 1e-5, "the whole regiment, not its leader");
        assert_eq!(csnap.slots.len(), 11, "the leader and all 10 soldiers must be kept without truncation");
        assert!(csnap.group_minis.is_empty());
    }

    #[test]
    fn hq_submenus_reset_cleanly_on_purchase_cancel_selection_switch_and_pack() {
        let data_root = aa_ui::fs::DataRoot::workspace_default();
        if !data_root.root().is_dir() {
            return;
        }
        let mut gdata = aa_play::GameData::default();
        // Def 0: recruitable regiment; Def 1: air-dropped regiment; Def 2: HQ building
        gdata.defs.push(aa_play::Def { id: "reg_inf".into(), name: "Infantry".into(), ..Default::default() });
        gdata.defs.push(aa_play::Def { id: "reg_para".into(), name: "Paratroopers".into(), transport_actor: Some("c47".into()), ..Default::default() });
        gdata.defs.push(aa_play::Def {
            id: "hq_inf".into(),
            name: "Infantry HQ".into(),
            class: Some(DefClass::Building),
            recruits: vec![0, 1],
            packs_to: Some(0),
            ..Default::default()
        });
        gdata.defs.push(aa_play::Def {
            id: "rifleman".into(),
            name: "Rifleman".into(),
            class: Some(DefClass::Member),
            ..Default::default()
        });
        let mut world = World::empty(std::sync::Arc::new(gdata), Default::default(), 1);
        let hq = world.spawn_actor(2, Some(0), [10.0, 10.0, 0.0].into(), 0.0);
        let soldier = world.spawn_actor(3, Some(0), [20.0, 10.0, 0.0].into(), 0.0);
        let mut b = Battle::new(world, 0);
        b.selection = vec![Unit::Actor(hq)];

        let mut ui = Ui::new(data_root, aa_ui::layout::Screen { width: 1280, height: 720 });
        let mut hud = GameHud::show(&mut ui, Some(&b));
        hud.update(&mut ui, &b);
        assert_eq!(hud.page, ActionPage::Main);
        assert_eq!(hud.modern_page_label, "ORDERS");

        // 1. Open Recruit submenu -> hover a button -> recruit item -> returns to Main with cleared hover/tip.
        assert_eq!(hud.command(&mut ui, &format!("AAPlay recruit_page {hq}")), Some(Vec::new()));
        assert_eq!(hud.page, ActionPage::Recruit(hq));
        hud.hovered = Some(0);
        hud.slot_tip = Some(("Infantry".into(), "Recruit".into()));
        hud.update(&mut ui, &b);
        assert_eq!(hud.modern_page_label, "RECRUIT");
        assert_eq!(
            hud.command(&mut ui, &format!("AAPlay recruit {hq} 0")),
            Some(vec![GameAction::Recruit { building: hq, def: 0 }])
        );
        assert_eq!(hud.page, ActionPage::Main);
        assert!(hud.hovered.is_none() && hud.slot_tip.is_none());

        // 2. Open Deploy (RecruitLocation) submenu -> arm recruit_at -> recruit_back cancels target & returns to Main.
        assert_eq!(hud.command(&mut ui, &format!("AAPlay recruit_location_page {hq}")), Some(Vec::new()));
        assert_eq!(hud.page, ActionPage::RecruitLocation(hq));
        assert_eq!(
            hud.command(&mut ui, &format!("AAPlay recruit_at {hq} 1")),
            Some(vec![GameAction::Target(TargetOrder::RecruitAt(hq, 1))])
        );
        assert_eq!(
            hud.command(&mut ui, "AAPlay recruit_back"),
            Some(vec![GameAction::CancelTarget])
        );
        assert_eq!(hud.page, ActionPage::Main);

        // 3. Open Deploy submenu -> command_cancel cancels target & returns to Main cleanly.
        assert_eq!(hud.command(&mut ui, &format!("AAPlay recruit_location_page {hq}")), Some(Vec::new()));
        assert_eq!(
            hud.command(&mut ui, "AAPlay command_cancel"),
            Some(vec![GameAction::CancelTarget])
        );
        assert_eq!(hud.page, ActionPage::Main);

        // 4. Open Research submenu -> switch selection to soldier -> immediately resets to Main with zero stale buttons.
        assert_eq!(hud.command(&mut ui, &format!("AAPlay research_page {hq}")), Some(Vec::new()));
        hud.hovered = Some(1);
        hud.slot_tip = Some(("Upgrade".into(), "Desc".into()));
        b.selection = vec![Unit::Actor(soldier)];
        hud.update(&mut ui, &b);
        assert_eq!(hud.page, ActionPage::Main);
        assert_eq!(hud.modern_page_label, "ORDERS");
        assert!(hud.hovered.is_none() && hud.slot_tip.is_none());

        // 5. Select HQ -> open Recruit submenu -> HQ starts packing -> immediately resets to Main even with same selection!
        b.selection = vec![Unit::Actor(hq)];
        hud.update(&mut ui, &b);
        assert_eq!(hud.command(&mut ui, &format!("AAPlay recruit_page {hq}")), Some(Vec::new()));
        hud.update(&mut ui, &b);
        assert_eq!(hud.page, ActionPage::Recruit(hq));
        b.world.actors[hq as usize].activity = aa_play::Activity::Packing;
        hud.update(&mut ui, &b);
        assert_eq!(hud.page, ActionPage::Main);
        assert_eq!(hud.modern_page_label, "ORDERS");

        // 6. Escape priority: armed cancels first, second Escape exits submenu cleanly.
        b.world.actors[hq as usize].activity = aa_play::Activity::Idle;
        hud.update(&mut ui, &b);
        assert_eq!(hud.command(&mut ui, &format!("AAPlay recruit_page {hq}")), Some(Vec::new()));
        hud.hovered = Some(0);
        assert_eq!(hud.handle_escape(&mut ui, true), Some(vec![GameAction::CancelTarget]));
        assert_eq!(hud.page, ActionPage::Recruit(hq));
        assert_eq!(hud.handle_escape(&mut ui, false), Some(Vec::new()));
        assert_eq!(hud.page, ActionPage::Main);
        assert!(hud.hovered.is_none());
    }
}
