//! Live transitions in the existing HUD widgets, including the actual click targets.

use aa_ui::draw::DrawKind;
use aa_ui::fs::DataRoot;
use aa_ui::hud::*;
use aa_ui::layout::Screen;
use aa_ui::state::widget_flag as wf;
use aa_ui::ui::{MouseButton, Ui, UiEvent};
use aa_ui::ve::VeKind;

fn game_ui() -> Ui {
    let mut ui = Ui::new(DataRoot::workspace_default(), Screen { width: 1920, height: 1080 });
    ui.set_skin(Some("USA"), DataRoot::workspace_skins());
    ui
}

fn click(ui: &mut Ui, path: &str) -> Option<String> {
    let r = ui.widget(path).unwrap().root.outer.rect;
    let (x, y) = ((r.l + r.r) * 0.5, (r.t + r.b) * 0.5);
    ui.take_events();
    ui.mouse_down(x, y, MouseButton::Left);
    ui.mouse_up(x, y, MouseButton::Left);
    ui.take_events().into_iter().find_map(|e| match e {
        UiEvent::Command { command, .. } => Some(command),
        _ => None,
    })
}

#[test]
fn truck_portrait_and_status_tips_use_current_names_and_actual_points() {
    let mut ui = game_ui();
    let world = PlaceholderWorld { scene: PlaceholderScene::Corps };
    let mut hud = Hud::show(&mut ui, &world);
    let display = format!("{GAME}/ControlPanel/ObjectDisplay/CompanyDisplay");
    let HudSelection::Company(mut c) = world.selection() else { panic!() };
    c.name = "Infantry Division HQ".into();
    c.state = Some("Moving".into());
    c.health = 0.75;
    c.morale = (0.5, 0.25);
    c.attack_efficiency = (0.8, 1.0);
    c.supply = Some(0.25);
    c.maxima = BarMaxima { health: 400.0, morale: 150.0, supply: 2400.0 };
    hud.update_prepared(&mut ui, &world, HudSelection::Company(c), vec![None; 12]);
    for (part, expected) in [
        ("PortraitButton", "Infantry Division HQ"),
        ("BannerButton", "Infantry Division HQ"),
        ("Health", "Health 300/400"),
        ("Morale", "Morale 75/150"),
        ("AttackEfficiency", "Attack Efficiency 80%"),
        ("SupplyStockpile", "Supply 600/2400"),
    ] {
        assert_eq!(ui.widget(&format!("{display}/{part}")).unwrap().tooltip, expected, "{part}");
    }
    // Recorded pointer position from the 1920x1080 truck move.
    let path = ui.pick_tooltip(0.4 * 1920.0, 0.83 * 1080.0).unwrap();
    assert!(path.starts_with(&format!("{display}/PortraitButton")), "{path}");
    assert_eq!(ui.widget(&format!("{GAME}/EconomyBar/money")).unwrap().tooltip, "Money Production");
    assert_eq!(ui.widget(&format!("{GAME}/EconomyBar/unit_limit_consumed")).unwrap().tooltip, "Unit Limit");
    hud.update(&mut ui, &world);
    assert_eq!(ui.widget(&format!("{display}/PortraitButton")).unwrap().tooltip, "1st Infantry Division HQ");
}

#[test]
fn hq_waiting_training_attached_and_cleared_in_one_slot() {
    let mut ui = game_ui();
    let world = PlaceholderWorld { scene: PlaceholderScene::Corps };
    let mut hud = Hud::show(&mut ui, &world);
    let slot = format!("{GAME}/ControlPanel/ObjectDisplay/CompanyDisplay/HQAttached/HQAttachedOrganization");
    let bar = format!("{slot}/RecruitProgress");
    let button = format!("{slot}/Button");
    let set = |ui: &mut Ui, hud: &mut Hud, entry| {
        let HudSelection::Company(mut c) = world.selection() else { panic!() };
        c.hq = Some(vec![entry, None, None, None, None]);
        hud.update_prepared(ui, &world, HudSelection::Company(c), vec![None; 12]);
    };
    let visible = |ui: &Ui, name: &str| ui.widget(&format!("{slot}/{name}")).unwrap().flags & wf::SHOWN != 0;
    let mut item = HqSlot {
        texture: Some("/UI/%s/Game/RegimentButtons/IconInfantry.png".into()),
        command: Some("AAPlay cancel_recruit 31 2".into()),
        tooltip: "Recon Infantry Regiment".into(),
        ..Default::default()
    };
    for p in [0.0, 0.5, 1.0] {
        item.progress = Some(p);
        set(&mut ui, &mut hud, Some(item.clone()));
        assert!(visible(&ui, "Button/ButtonDecal"));
        assert!(!visible(&ui, "Button/ButtonModel"));
        assert!(visible(&ui, "RecruitProgress"));
        assert!(!visible(&ui, "Health"));
        assert!(!visible(&ui, "Morale"));
        let w = ui.widget(&bar).unwrap();
        assert_eq!(w.tooltip, format!("Progress {:.0}/100", p * 100.0));
        let VeKind::StatusBar(s) = &w.sub_ve.as_ref().unwrap().kind else { panic!() };
        assert_eq!(s.value, p);
        assert_eq!(click(&mut ui, &button), item.command);
    }
    item.progress = None;
    item.banner = Some(17);
    item.command = Some("DisplayObjectSelect 863 0".into());
    item.health = 0.9;
    item.morale = 0.7;
    set(&mut ui, &mut hud, Some(item.clone()));
    assert!(!visible(&ui, "RecruitProgress"));
    assert!(visible(&ui, "Health"));
    assert!(visible(&ui, "Morale"));
    assert!(!visible(&ui, "Button/ButtonDecal"));
    assert!(visible(&ui, "Button/ButtonModel"));
    assert!(ui.draw_list().commands.iter().any(|d| d.widget == format!("{button}/ButtonModel")
        && matches!(&d.kind, DrawKind::External { model: Some(model), rect, .. }
            if model == "banner:17" && rect.r > rect.l && rect.b > rect.t)));
    assert_eq!(click(&mut ui, &button), item.command);
    set(&mut ui, &mut hud, None);
    for name in ["RecruitProgress", "Health", "Morale", "Button/ButtonDecal", "Button/ButtonModel"] {
        assert!(!visible(&ui, name));
    }
    assert!(ui.widget(&button).unwrap().tooltip.is_empty());
    assert_eq!(click(&mut ui, &button), None);
}

#[test]
fn grouped_portraits_and_member_health_rebind_on_reordering() {
    let mut ui = game_ui();
    let world = PlaceholderWorld { scene: PlaceholderScene::Regiment };
    let mut hud = Hud::show(&mut ui, &world);
    let panel = format!("{GAME}/ControlPanel/ObjectDisplay/GroupDisplay");
    let mut group = GroupInfo {
        name: "Test group".into(),
        owner: None,
        formations: vec![],
        minis: vec![
            MiniInfo {
                gtid: 1, name: "1st Recon Infantry Regiment".into(),
                maxima: BarMaxima { health: 400.0, morale: 150.0, supply: 0.0 },
                kind: MiniKind::Company {
                    org: 3, health: Some(0.75), morale: (0.5, 0.25),
                    attack_efficiency: (0.8, 1.0), bars: vec![(0.5, 120.0)],
                    retreat: Some("ActorCommand retreat 1".into()),
                },
            },
            MiniInfo {
                gtid: 2, name: "Supply Truck".into(),
                maxima: BarMaxima { health: 250.0, ..Default::default() },
                kind: MiniKind::Simple { icon: None, health: 0.4 },
            },
        ],
    };
    for name in ["Supply Truck", "Infantry Division HQ"] {
        group.minis[1].name = name.into();
        hud.update_prepared(&mut ui, &world, HudSelection::Group(Box::new(group.clone())), vec![None; 12]);
        for (part, tip) in [
            ("CompanyMini/PortraitButton", "1st Recon Infantry Regiment"),
            ("CompanyMini/PrimaryHealth", "Health 300/400"),
            ("CompanyMini/HealthBars/Health", "Health 60/120"),
            ("CompanyMini/Morale", "Morale 75/150"),
            ("CompanyMini/AttackEfficiency", "Attack Efficiency 80%"),
            ("CompanyMini/RetreatRoutButton", "Run"),
            ("SimpleActorMini/PortraitButton", name),
            ("SimpleActorMini/Health", "Health 100/250"),
        ] {
            assert_eq!(ui.widget(&format!("{panel}/{part}")).unwrap().tooltip, tip, "{part}");
        }
    }
}

struct Powers(PlaceholderWorld, bool);
impl HudWorld for Powers {
    fn resources(&self) -> Vec<HudResource> { self.0.resources() }
    fn economy(&self) -> Option<HudEconomy> { self.0.economy() }
    fn economic_impact(&self) -> Option<HudImpact> { None }
    fn faction_experience(&self) -> Option<FactionExperience> { self.0.faction_experience() }
    fn faction_abilities(&self) -> Vec<HudAbility> {
        let mut abilities = self.0.faction_abilities();
        abilities[0].usable = self.1;
        abilities
    }
    fn group_textures(&self) -> Vec<Option<String>> { Vec::new() }
    fn idle_builder(&self) -> bool { false }
    fn idle_detached_organization(&self) -> bool { false }
    fn game_time(&self) -> f32 { 0.0 }
    fn selection(&self) -> HudSelection { HudSelection::None }
    fn action_buttons(&self) -> Vec<Option<HudAction>> { vec![None; 12] }
}

#[test]
fn missing_member_keeps_group_layout_shows_replacement_and_returns_to_color() {
    let mut ui = game_ui();
    let world = PlaceholderWorld { scene: PlaceholderScene::Regiment };
    let mut hud = Hud::show(&mut ui, &world);
    let panel = format!("{GAME}/ControlPanel/ObjectDisplay/CompanyDisplay/CompanyUnits");
    let slot = format!("{panel}/CompanyUnit#2");
    let target = format!("{slot}/UnitButton/UnitButtonDecal");
    let mut pos = None;
    for (replenishing, value) in [(false, 0.8), (true, 0.25), (false, 1.0)] {
        let HudSelection::Company(mut c) = world.selection() else { panic!() };
        c.leader_slot = 0;
        c.slots[1].unit = None;
        let member = c.slots[2].unit.as_mut().unwrap();
        member.health = value;
        member.replenishing = replenishing;
        hud.update_prepared(&mut ui, &world, HudSelection::Company(c), vec![None; 12]);
        assert_eq!(ui.widget(&format!("{panel}/CompanyUnit")).unwrap().flags & wf::SHOWN, 0);
        assert_eq!(ui.widget(&format!("{panel}/CompanyUnit#1")).unwrap().flags & wf::SHOWN, 0);
        let item = ui.widget(&slot).unwrap();
        assert_ne!(item.flags & wf::SHOWN, 0);
        let rect = item.root.outer.rect;
        assert_eq!(*pos.get_or_insert(rect), rect);
        let bar = ui.widget(&format!("{slot}/Health")).unwrap();
        let VeKind::StatusBar(s) = &bar.sub_ve.as_ref().unwrap().kind else { panic!() };
        assert_eq!(s.value, value);
        let icon = ui.draw_list().commands.into_iter().find_map(|d| match d.kind {
            DrawKind::Quad(q) if d.widget == target => Some(q),
            _ => None,
        }).expect("the same regiment slot stays visible");
        assert_eq!(icon.effect, if replenishing { 3 } else { 2 });
        assert_eq!(icon.tint, [0.0, 0.2, 1.0]);
        for i in 0..3 {
            let name = if i == 0 { "UnitBorderDecal".into() } else { format!("UnitBorderDecal#{i}") };
            let frame = ui.widget(&format!("{panel}/{name}")).unwrap();
            let bounds = frame.root.outer.rect;
            assert_ne!(frame.flags & wf::SHOWN, 0);
            assert!(bounds.r > bounds.l && bounds.b > bounds.t);
        }
    }
}

#[test]
fn unavailable_power_greys_only_the_icon_and_keeps_frame_and_error_feedback() {
    let mut ui = game_ui();
    let mut world = Powers(PlaceholderWorld { scene: PlaceholderScene::Ingame }, false);
    let mut hud = Hud::show(&mut ui, &world);
    let button = format!("{GAME}/FactionAbilitiesFloater/Abilities/ItemPanel/Ability/AbilityButton");
    ui.uvars.set_bool("UIAbilityFloaterIsOpen", true);
    for usable in [false, true, false] {
        world.1 = usable;
        hud.update(&mut ui, &world);
        assert_ne!(ui.widget(&button).unwrap().flags & wf::ENABLED, 0);
        let list = ui.draw_list();
        assert!(list.commands.iter().any(|d| d.widget == button && matches!(&d.kind,
            DrawKind::Quad(q) if q.texture.as_deref().is_some_and(|p| p.to_ascii_lowercase().contains("border"))
        )), "power button lost its frame");
        let icon = list.commands.into_iter().find_map(|d| match d.kind {
            DrawKind::Quad(q) if d.widget == format!("{button}/AbilityButtonDecal") => Some(q),
            _ => None,
        }).expect("power icon drawn");
        assert_eq!(icon.effect, u8::from(!usable));
        assert_eq!(click(&mut ui, &button).as_deref(), Some("PLACEHOLDER ability 0"));
    }
}
