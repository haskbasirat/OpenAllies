//! Modern Remaster Campaign, World War II Chooser, Debriefing & Credits screens.
//!
//! Covers:
//! - `Page::Campaign` + `Screen::Missions` (`choose_campaign.tgi`)
//! - `Page::Campaign` + `Screen::Choose` (`choose_dynamic_campaign.tgi`)
//! - `Page::Campaign` + `Screen::Debriefing` (`debriefing.tgi`)
//! - `Page::Credits` (`credits.tgi`)

use super::art::RemasterArt;
use super::lobby::{spawn_architectural_header, spawn_bottom_plinth_rail};
use super::menus::{
    self, MenuAction, MenuBtnVisual, MenuGlobeBackdrop, ModernMenuRoot, ROW_BORDER_STEEL,
    ROW_WELL_EVEN, ROW_WELL_ODD, STAGING_COL_W, STAGING_FIELD_BRONZE, STAGING_RIGHT_WING_MIN_W,
    STAGING_RIGHT_WING_PCT, STONE_TRIM_DARK, STONE_TRIM_MID, TEXT_IVORY, TEXT_IVORY_BRIGHT,
    TEXT_WARM_SUB,
};
use super::theme::{self, ModernArt, ModernFonts};
use super::ModernUiBlocksWorld;
use crate::campaign::{CampaignUi, Screen};
use crate::ui::front::Front;
use bevy::prelude::*;

#[derive(Component, Clone, Debug)]
pub enum CampaignAction {
    SelectMission { index: usize, param: String },
}

#[derive(Resource, Default)]
pub struct ModernCampaignState {
    pub last_mission_click: Option<(usize, f64)>,
}

pub fn spawn_campaign_screen(
    commands: &mut Commands,
    fonts: &ModernFonts,
    art: &RemasterArt,
    modern_art: &ModernArt,
    images: &Assets<Image>,
    front: &Front,
    globe_tex: Option<Handle<Image>>,
) -> (Entity, Option<Entity>) {
    match front.campaign.screen {
        Screen::Missions => (spawn_choose_campaign(commands, fonts, art, images, front), None),
        Screen::Choose => spawn_choose_wwii(commands, fonts, art, modern_art, images, front, globe_tex),
        Screen::Debriefing => (spawn_debriefing(commands, fonts, art, images, front), None),
        Screen::Map | Screen::Cinematic => unreachable!(),
    }
}

fn spawn_choose_campaign(
    commands: &mut Commands,
    fonts: &ModernFonts,
    art: &RemasterArt,
    images: &Assets<Image>,
    front: &Front,
) -> Entity {
    let ch = &front.campaign.missions;
    let active_c = ch.campaigns.get(ch.campaign);
    let levels = ch.difficulty_levels();
    let cur_diff = active_c.map(|c| c.state.difficulty as usize).unwrap_or(1);
    let done_total = ch
        .campaigns
        .iter()
        .flat_map(|c| c.state.states.iter())
        .filter(|&&s| s == 2)
        .count();
    let all_total: usize = ch.campaigns.iter().map(|c| c.missions.len()).sum();

    let root = commands
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(0.0),
                top: Val::Px(0.0),
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                flex_direction: FlexDirection::Column,
                overflow: Overflow::clip(),
                ..default()
            },
            BackgroundColor(Color::srgb(0.052, 0.056, 0.062)),
            BackgroundGradient(vec![Gradient::Linear(LinearGradient::to_bottom_right(vec![
                ColorStop::auto(Color::srgb(0.078, 0.080, 0.084)),
                ColorStop::auto(Color::srgb(0.044, 0.047, 0.052)),
                ColorStop::auto(Color::srgb(0.068, 0.060, 0.050)),
            ]))]),
            GlobalZIndex(40),
            ModernMenuRoot,
            ModernUiBlocksWorld,
        ))
        .id();

    commands.entity(root).with_children(|p| {
        spawn_architectural_header(
            p,
            fonts,
            art,
            "SINGLE PLAYER",
            "CAMPAIGNS",
            &format!("{done_total}/{all_total} COMPLETE"),
        );

        p.spawn(Node {
            width: Val::Percent(100.0),
            flex_grow: 1.0,
            flex_direction: FlexDirection::Row,
            min_height: Val::Px(0.0),
            ..default()
        })
        .with_children(|body| {
            menus::spawn_classical_column(body, art, STAGING_COL_W, 43.0);

            body.spawn(Node {
                flex_grow: 1.0,
                height: Val::Percent(100.0),
                flex_direction: FlexDirection::Row,
                padding: UiRect::axes(Val::Px(12.0), Val::Px(10.0)),
                column_gap: Val::Px(12.0),
                min_height: Val::Px(0.0),
                ..default()
            })
            .with_children(|main| {
                // Left (~32%): Campaign Selector Cards
                main.spawn((
                    Node {
                        width: Val::Percent(32.0),
                        height: Val::Percent(100.0),
                        min_height: Val::Px(0.0),
                        ..default()
                    },
                    menus::panel_plate(images, art, 0.44),
                    theme::panel_shadow(),
                ))
                .with_children(|outer| {
                    outer
                        .spawn(Node {
                            width: Val::Percent(100.0),
                            height: Val::Percent(100.0),
                            flex_direction: FlexDirection::Column,
                            padding: UiRect::axes(Val::Px(20.0), Val::Px(18.0)),
                            row_gap: Val::Px(8.0),
                            overflow: Overflow::scroll_y(),
                            ..default()
                        })
                        .with_children(|list| {
                            list.spawn((Text::new("THEATERS"), fonts.mono(10.5), TextColor(theme::GOLD_BRASS)));
                            for (i, c) in ch.campaigns.iter().enumerate() {
                                let selected = i == ch.campaign;
                                let done = c.state.states.iter().filter(|&&s| s == 2).count();
                                let cname = theme::strip_legacy_markup(&front.ui.strings.resolve(&c.name));
                                list.spawn((
                                    theme::interactive_btn(),
                                    Node {
                                        width: Val::Percent(100.0),
                                        padding: UiRect::axes(Val::Px(14.0), Val::Px(12.0)),
                                        flex_direction: FlexDirection::Column,
                                        row_gap: Val::Px(4.0),
                                        border: UiRect::all(Val::Px(if selected { 1.8 } else { 1.0 })),
                                        flex_shrink: 0.0,
                                        ..default()
                                    },
                                    BackgroundColor(if selected {
                                        Color::srgba(0.245, 0.200, 0.118, 0.96)
                                    } else {
                                        ROW_WELL_ODD
                                    }),
                                    BorderColor::all(if selected { theme::GOLD_BRIGHT } else { ROW_BORDER_STEEL }),
                                    MenuBtnVisual::StagingField { bronze: selected },
                                    MenuAction::FrontCommand(format!("CampaignSelectCampaign {}", c.ids)),
                                ))
                                .with_children(|card| {
                                    card.spawn((
                                        Text::new(cname),
                                        fonts.heading(15.0),
                                        TextColor(if selected { TEXT_IVORY_BRIGHT } else { TEXT_IVORY }),
                                    ));
                                    card.spawn((
                                        Text::new(format!("{done}/{} MISSIONS COMPLETED", c.missions.len())),
                                        fonts.mono(10.0),
                                        TextColor(if done == c.missions.len() && !c.missions.is_empty() {
                                            theme::INCOME_GREEN
                                        } else {
                                            theme::GOLD_BRASS
                                        }),
                                    ));
                                });
                            }
                        });
                });

                // Right (~68%): Mission List + Difficulty + Action Bar
                main.spawn((
                    Node {
                        flex_grow: 1.0,
                        flex_basis: Val::Px(0.0),
                        height: Val::Percent(100.0),
                        min_height: Val::Px(0.0),
                        ..default()
                    },
                    menus::panel_plate(images, art, 0.44),
                    theme::panel_shadow(),
                ))
                .with_children(|outer| {
                    outer
                        .spawn(Node {
                            width: Val::Percent(100.0),
                            height: Val::Percent(100.0),
                            flex_direction: FlexDirection::Column,
                            padding: UiRect::axes(Val::Px(22.0), Val::Px(18.0)),
                            row_gap: Val::Px(10.0),
                            min_height: Val::Px(0.0),
                            ..default()
                        })
                        .with_children(|panel| {
                            let title = active_c
                                .map(|c| theme::strip_legacy_markup(&front.ui.strings.resolve(&c.name)).to_ascii_uppercase())
                                .unwrap_or_else(|| "MISSIONS".into());
                            panel.spawn((
                                Text::new(title),
                                fonts.heading(16.5),
                                TextColor(theme::GOLD_BRIGHT),
                                menus::text_shadow_soft(),
                            ));

                            panel
                                .spawn((
                                    Node {
                                        width: Val::Percent(100.0),
                                        flex_grow: 1.0,
                                        flex_direction: FlexDirection::Column,
                                        padding: UiRect::all(Val::Px(6.0)),
                                        row_gap: Val::Px(4.0),
                                        border: UiRect::all(Val::Px(1.0)),
                                        overflow: Overflow::scroll_y(),
                                        min_height: Val::Px(0.0),
                                        ..default()
                                    },
                                    BackgroundColor(theme::GUNMETAL_WELL),
                                    BorderColor::all(ROW_BORDER_STEEL),
                                ))
                                .with_children(|ml| {
                                    if let Some(c) = active_c {
                                        for (mi, m) in c.missions.iter().enumerate() {
                                            let st = c.state.states.get(mi).copied().unwrap_or(1);
                                            if st == 1 {
                                                continue;
                                            }
                                            let selected = ch.mission == mi;
                                            let mname = theme::strip_legacy_markup(&front.ui.strings.resolve(&m.name));
                                            let is_cin = m.kind.eq_ignore_ascii_case("CINEMATIC");
                                            ml.spawn((
                                                theme::interactive_btn(),
                                                Node {
                                                    width: Val::Percent(100.0),
                                                    height: Val::Px(36.0),
                                                    flex_shrink: 0.0,
                                                    flex_direction: FlexDirection::Row,
                                                    justify_content: JustifyContent::SpaceBetween,
                                                    align_items: AlignItems::Center,
                                                    padding: UiRect::horizontal(Val::Px(12.0)),
                                                    border: UiRect::all(Val::Px(1.0)),
                                                    ..default()
                                                },
                                                BackgroundColor(if selected {
                                                    Color::srgba(0.245, 0.200, 0.118, 0.96)
                                                } else if mi % 2 == 0 {
                                                    ROW_WELL_EVEN
                                                } else {
                                                    ROW_WELL_ODD
                                                }),
                                                BorderColor::all(if selected { theme::GOLD_BRIGHT } else { ROW_BORDER_STEEL }),
                                                CampaignAction::SelectMission {
                                                    index: mi,
                                                    param: mi.to_string(),
                                                },
                                            ))
                                            .with_children(|row| {
                                                row.spawn((
                                                    Text::new(format!("{:02}.  {mname}", mi + 1)),
                                                    fonts.label(13.0),
                                                    TextColor(if selected { TEXT_IVORY_BRIGHT } else { TEXT_IVORY }),
                                                ));
                                                let badge = if st == 2 {
                                                    ("COMPLETE", theme::INCOME_GREEN)
                                                } else if is_cin {
                                                    ("CUTSCENE", theme::GOLD_BRIGHT)
                                                } else {
                                                    ("OPEN", TEXT_WARM_SUB)
                                                };
                                                row.spawn((
                                                    Text::new(badge.0),
                                                    fonts.mono(10.0),
                                                    TextColor(badge.1),
                                                ));
                                            });
                                        }
                                    }
                                });

                            // Difficulty Radio Row
                            if !levels.is_empty() {
                                panel
                                    .spawn(Node {
                                        width: Val::Percent(100.0),
                                        height: Val::Px(34.0),
                                        flex_shrink: 0.0,
                                        flex_direction: FlexDirection::Row,
                                        align_items: AlignItems::Center,
                                        column_gap: Val::Px(10.0),
                                        ..default()
                                    })
                                    .with_children(|drow| {
                                        drow.spawn((Text::new("DIFFICULTY"), fonts.mono(11.0), TextColor(TEXT_WARM_SUB)));
                                        for (li, (ids, key)) in levels.iter().enumerate() {
                                            let active = li == cur_diff;
                                            let lbl = theme::strip_legacy_markup(&front.ui.strings.resolve(key)).to_ascii_uppercase();
                                            drow.spawn((
                                                theme::interactive_btn(),
                                                Node {
                                                    height: Val::Px(28.0),
                                                    padding: UiRect::horizontal(Val::Px(14.0)),
                                                    justify_content: JustifyContent::Center,
                                                    align_items: AlignItems::Center,
                                                    border: UiRect::all(Val::Px(1.2)),
                                                    ..default()
                                                },
                                                BackgroundColor(if active { STAGING_FIELD_BRONZE } else { ROW_WELL_ODD }),
                                                BorderColor::all(if active { theme::GOLD_BRIGHT } else { ROW_BORDER_STEEL }),
                                                MenuBtnVisual::StagingField { bronze: active },
                                                MenuAction::FrontCommand(format!("CampaignDifficulty {ids}")),
                                            ))
                                            .with_children(|b| {
                                                b.spawn((
                                                    Text::new(lbl),
                                                    fonts.mono(11.0),
                                                    TextColor(if active { theme::GOLD_BRIGHT } else { TEXT_IVORY }),
                                                ));
                                            });
                                        }
                                    });
                            }

                            // Action Bar
                            panel
                                .spawn(Node {
                                    width: Val::Percent(100.0),
                                    height: Val::Px(46.0),
                                    flex_shrink: 0.0,
                                    flex_direction: FlexDirection::Row,
                                    justify_content: JustifyContent::SpaceBetween,
                                    align_items: AlignItems::Center,
                                    ..default()
                                })
                                .with_children(|foot| {
                                    menus::spawn_plaque_button(
                                        foot,
                                        fonts,
                                        art,
                                        images,
                                        "BACK",
                                        140.0,
                                        42.0,
                                        MenuAction::FrontCommand("CampaignExit".into()),
                                        false,
                                        false,
                                    );
                                    foot.spawn(Node { flex_direction: FlexDirection::Row, column_gap: Val::Px(12.0), ..default() })
                                        .with_children(|r| {
                                            menus::spawn_plaque_button(
                                                r,
                                                fonts,
                                                art,
                                                images,
                                                "PLAY",
                                                164.0,
                                                42.0,
                                                MenuAction::FrontCommand("CampaignConfirmPlay".into()),
                                                true,
                                                false,
                                            );
                                            menus::spawn_plaque_button(
                                                r,
                                                fonts,
                                                art,
                                                images,
                                                "REPLAY",
                                                132.0,
                                                42.0,
                                                MenuAction::FrontCommand("CampaignPlay".into()),
                                                false,
                                                false,
                                            );
                                        });
                                });
                        });
                });
            });

            menus::spawn_classical_column(body, art, STAGING_COL_W, 43.0);
        });

        spawn_bottom_plinth_rail(p);
    });

    root
}

fn spawn_choose_wwii(
    commands: &mut Commands,
    fonts: &ModernFonts,
    art: &RemasterArt,
    modern_art: &ModernArt,
    images: &Assets<Image>,
    front: &Front,
    globe_tex: Option<Handle<Image>>,
) -> (Entity, Option<Entity>) {
    let data = CampaignUi::ready_data();
    let ch = &front.campaign.choose;
    let mut globe_ent = None;

    let root = commands
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(0.0),
                top: Val::Px(0.0),
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                flex_direction: FlexDirection::Column,
                overflow: Overflow::clip(),
                ..default()
            },
            BackgroundColor(Color::srgb(0.042, 0.046, 0.052)),
            BackgroundGradient(vec![Gradient::Linear(LinearGradient::to_bottom_right(vec![
                ColorStop::auto(Color::srgb(0.072, 0.074, 0.080)),
                ColorStop::auto(Color::srgb(0.032, 0.036, 0.042)),
                ColorStop::auto(Color::srgb(0.064, 0.056, 0.046)),
            ]))]),
            GlobalZIndex(40),
            ModernMenuRoot,
            ModernUiBlocksWorld,
        ))
        .id();

    commands.entity(root).with_children(|p| {
        spawn_architectural_header(p, fonts, art, "STRATEGIC", "WORLD WAR II CAMPAIGN", "SELECT COMMAND");

        p.spawn(Node {
            width: Val::Percent(100.0),
            flex_grow: 1.0,
            flex_direction: FlexDirection::Row,
            min_height: Val::Px(0.0),
            ..default()
        })
        .with_children(|body| {
            menus::spawn_classical_column(body, art, STAGING_COL_W, 43.0);

            body.spawn(Node {
                flex_grow: 1.0,
                height: Val::Percent(100.0),
                flex_direction: FlexDirection::Row,
                padding: UiRect::axes(Val::Px(12.0), Val::Px(10.0)),
                column_gap: Val::Px(12.0),
                min_height: Val::Px(0.0),
                ..default()
            })
            .with_children(|center| {
                // Nation cards
                center
                    .spawn((
                        Node { width: Val::Percent(48.0), height: Val::Percent(100.0), ..default() },
                        menus::panel_plate(images, art, 0.44),
                        theme::panel_shadow(),
                    ))
                    .with_children(|outer| {
                        outer
                            .spawn(Node {
                                width: Val::Percent(100.0),
                                height: Val::Percent(100.0),
                                flex_direction: FlexDirection::Column,
                                padding: UiRect::axes(Val::Px(20.0), Val::Px(18.0)),
                                row_gap: Val::Px(8.0),
                                overflow: Overflow::scroll_y(),
                                ..default()
                            })
                            .with_children(|list| {
                                list.spawn((Text::new("POWER / NATION"), fonts.mono(10.5), TextColor(theme::GOLD_BRASS)));
                                if let Some(d) = data.as_deref() {
                                    for (i, c) in d.meta.campaigns.iter().enumerate() {
                                        let active = i == ch.campaign;
                                        let name = theme::strip_legacy_markup(&front.ui.strings.resolve(&c.name));
                                        let nation_ids = c
                                            .kingdoms
                                            .get(c.default_kingdom)
                                            .map(|k| k.nation_ids.as_str())
                                            .unwrap_or("");
                                        list.spawn((
                                            theme::interactive_btn(),
                                            Node {
                                                width: Val::Percent(100.0),
                                                height: Val::Px(58.0),
                                                flex_shrink: 0.0,
                                                flex_direction: FlexDirection::Row,
                                                align_items: AlignItems::Center,
                                                padding: UiRect::horizontal(Val::Px(14.0)),
                                                column_gap: Val::Px(12.0),
                                                border: UiRect::all(Val::Px(if active { 1.8 } else { 1.0 })),
                                                ..default()
                                            },
                                            BackgroundColor(if active {
                                                Color::srgba(0.245, 0.200, 0.118, 0.96)
                                            } else {
                                                ROW_WELL_ODD
                                            }),
                                            BorderColor::all(if active { theme::GOLD_BRIGHT } else { ROW_BORDER_STEEL }),
                                            MenuBtnVisual::StagingField { bronze: active },
                                            MenuAction::FrontCommand(format!("SetDynamicCampaign {}", c.ids)),
                                        ))
                                        .with_children(|row| {
                                            row.spawn((
                                                Node { width: Val::Px(34.0), height: Val::Px(34.0), flex_shrink: 0.0, ..default() },
                                                ImageNode::new(modern_art.faction_crest(nation_ids)),
                                            ));
                                            row.spawn((
                                                Text::new(name),
                                                fonts.heading(15.0),
                                                TextColor(if active { TEXT_IVORY_BRIGHT } else { TEXT_IVORY }),
                                            ));
                                        });
                                    }
                                } else {
                                    list.spawn((Text::new("Loading campaign data..."), fonts.body(13.0), TextColor(TEXT_WARM_SUB)));
                                }
                            });
                    });

                // Generals list
                center
                    .spawn((
                        Node { flex_grow: 1.0, flex_basis: Val::Px(0.0), height: Val::Percent(100.0), ..default() },
                        menus::panel_plate(images, art, 0.44),
                        theme::panel_shadow(),
                    ))
                    .with_children(|outer| {
                        outer
                            .spawn(Node {
                                width: Val::Percent(100.0),
                                height: Val::Percent(100.0),
                                flex_direction: FlexDirection::Column,
                                padding: UiRect::axes(Val::Px(20.0), Val::Px(18.0)),
                                row_gap: Val::Px(8.0),
                                overflow: Overflow::scroll_y(),
                                ..default()
                            })
                            .with_children(|list| {
                                list.spawn((Text::new("COMMANDER / GENERAL"), fonts.mono(10.5), TextColor(theme::GOLD_BRASS)));
                                for (i, f) in ch.factions.iter().enumerate() {
                                    let active = i == ch.faction;
                                    let fname = theme::strip_legacy_markup(&front.ui.strings.resolve(&f.name));
                                    list.spawn((
                                        theme::interactive_btn(),
                                        Node {
                                            width: Val::Percent(100.0),
                                            height: Val::Px(46.0),
                                            flex_shrink: 0.0,
                                            align_items: AlignItems::Center,
                                            padding: UiRect::horizontal(Val::Px(14.0)),
                                            border: UiRect::all(Val::Px(if active { 1.8 } else { 1.0 })),
                                            ..default()
                                        },
                                        BackgroundColor(if active {
                                            Color::srgba(0.245, 0.200, 0.118, 0.96)
                                        } else {
                                            ROW_WELL_ODD
                                        }),
                                        BorderColor::all(if active { theme::GOLD_BRIGHT } else { ROW_BORDER_STEEL }),
                                        MenuBtnVisual::StagingField { bronze: active },
                                        MenuAction::FrontCommand(format!("SetGeneral {i}")),
                                    ))
                                    .with_children(|row| {
                                        row.spawn((
                                            Text::new(fname),
                                            fonts.heading(14.0),
                                            TextColor(if active { TEXT_IVORY_BRIGHT } else { TEXT_IVORY }),
                                        ));
                                    });
                                }
                            });
                    });
            });

            // Right Twin-Column Action Wing with rotating Earth theater preview
            body.spawn(Node {
                width: Val::Percent(STAGING_RIGHT_WING_PCT),
                min_width: Val::Px(STAGING_RIGHT_WING_MIN_W),
                flex_shrink: 0.0,
                height: Val::Percent(100.0),
                flex_direction: FlexDirection::Row,
                min_height: Val::Px(0.0),
                ..default()
            })
            .with_children(|rw| {
                menus::spawn_classical_column(rw, art, STAGING_COL_W, 43.0);

                rw.spawn((
                    Node {
                        flex_grow: 1.0,
                        flex_basis: Val::Px(0.0),
                        height: Val::Percent(100.0),
                        flex_direction: FlexDirection::Column,
                        min_height: Val::Px(0.0),
                        ..default()
                    },
                    BackgroundColor(Color::srgb(0.11, 0.11, 0.105)),
                ))
                .with_children(|rc| {
                    // Upper 43%: Rotating Globe Preview
                    rc.spawn((
                        Node {
                            width: Val::Percent(100.0),
                            height: Val::Percent(43.0),
                            justify_content: JustifyContent::Center,
                            align_items: AlignItems::Center,
                            overflow: Overflow::clip(),
                            border: UiRect::bottom(Val::Px(3.0)),
                            ..default()
                        },
                        BackgroundColor(Color::srgb(0.028, 0.032, 0.038)),
                        BorderColor::all(STONE_TRIM_MID),
                    ))
                    .with_children(|gp| {
                        let g_handle = globe_tex.clone().unwrap_or_else(|| art.icon_globe.clone());
                        let vis = if globe_tex.is_some() { Visibility::Visible } else { Visibility::Hidden };
                        let e = gp
                            .spawn((
                                Node {
                                    width: Val::Px(220.0),
                                    height: Val::Px(220.0),
                                    border_radius: BorderRadius::MAX,
                                    ..default()
                                },
                                ImageNode::new(g_handle),
                                vis,
                                MenuGlobeBackdrop,
                            ))
                            .id();
                        globe_ent = Some(e);
                    });

                    // Lower 57%: Limestone Action Stack
                    rc.spawn((
                        Node {
                            width: Val::Percent(100.0),
                            flex_grow: 1.0,
                            flex_direction: FlexDirection::Column,
                            justify_content: JustifyContent::FlexEnd,
                            padding: UiRect::axes(Val::Px(12.0), Val::Px(14.0)),
                            row_gap: Val::Px(10.0),
                            ..default()
                        },
                        BackgroundColor(STONE_TRIM_MID),
                        BackgroundGradient(vec![Gradient::Linear(LinearGradient::to_bottom(vec![
                            ColorStop::auto(Color::srgb(0.655, 0.635, 0.592)),
                            ColorStop::auto(Color::srgb(0.560, 0.542, 0.502)),
                            ColorStop::auto(Color::srgb(0.495, 0.478, 0.440)),
                        ]))]),
                    ))
                    .with_children(|stack| {
                        menus::spawn_full_width_plaque(
                            stack,
                            fonts,
                            art,
                            images,
                            "NEW CAMPAIGN",
                            48.0,
                            MenuAction::FrontCommand("DynamicCampaignNew".into()),
                            true,
                            false,
                        );
                        menus::spawn_full_width_plaque(
                            stack,
                            fonts,
                            art,
                            images,
                            "LOAD CAMPAIGN",
                            46.0,
                            MenuAction::FrontCommand("DynamicCampaignLoad".into()),
                            false,
                            false,
                        );
                        stack.spawn((
                            Node {
                                width: Val::Percent(100.0),
                                height: Val::Px(3.0),
                                border: UiRect::vertical(Val::Px(1.0)),
                                ..default()
                            },
                            BackgroundColor(theme::GOLD_BRASS),
                            BorderColor::all(STONE_TRIM_DARK),
                        ));
                        menus::spawn_full_width_plaque(
                            stack,
                            fonts,
                            art,
                            images,
                            "BACK",
                            46.0,
                            MenuAction::FrontCommand("DynamicCampaignExit".into()),
                            false,
                            false,
                        );
                    });
                });

                menus::spawn_classical_column(rw, art, STAGING_COL_W, 43.0);
            });
        });

        spawn_bottom_plinth_rail(p);
    });

    (root, globe_ent)
}

fn spawn_debriefing(
    commands: &mut Commands,
    fonts: &ModernFonts,
    art: &RemasterArt,
    images: &Assets<Image>,
    front: &Front,
) -> Entity {
    let sh = &front.campaign.debriefed;
    let won = sh.result.won;
    let camp_name = theme::strip_legacy_markup(&front.ui.strings.resolve(&sh.campaign_name)).to_ascii_uppercase();
    let status_text = theme::strip_legacy_markup(&front.ui.strings.resolve(&sh.text));
    let primary: Vec<_> = sh.result.objectives.iter().filter(|o| o.primary).collect();
    let secondary: Vec<_> = sh.result.objectives.iter().filter(|o| !o.primary).collect();

    let root = commands
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(0.0),
                top: Val::Px(0.0),
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                flex_direction: FlexDirection::Column,
                overflow: Overflow::clip(),
                ..default()
            },
            BackgroundColor(Color::srgb(0.052, 0.056, 0.062)),
            BackgroundGradient(vec![Gradient::Linear(LinearGradient::to_bottom_right(vec![
                ColorStop::auto(Color::srgb(0.078, 0.080, 0.084)),
                ColorStop::auto(Color::srgb(0.044, 0.047, 0.052)),
                ColorStop::auto(Color::srgb(0.068, 0.060, 0.050)),
            ]))]),
            GlobalZIndex(40),
            ModernMenuRoot,
            ModernUiBlocksWorld,
        ))
        .id();

    commands.entity(root).with_children(|p| {
        spawn_architectural_header(
            p,
            fonts,
            art,
            if won { "VICTORY" } else { "DEFEAT" },
            if won { "MISSION ACCOMPLISHED" } else { "MISSION FAILED" },
            &camp_name,
        );

        p.spawn(Node {
            width: Val::Percent(100.0),
            flex_grow: 1.0,
            flex_direction: FlexDirection::Row,
            min_height: Val::Px(0.0),
            ..default()
        })
        .with_children(|body| {
            menus::spawn_classical_column(body, art, STAGING_COL_W, 43.0);

            body.spawn(Node {
                flex_grow: 1.0,
                height: Val::Percent(100.0),
                flex_direction: FlexDirection::Column,
                padding: UiRect::axes(Val::Px(24.0), Val::Px(16.0)),
                row_gap: Val::Px(14.0),
                min_height: Val::Px(0.0),
                ..default()
            })
            .with_children(|main| {
                // Narrative panel
                main.spawn((
                    Node {
                        width: Val::Percent(100.0),
                        height: Val::Percent(36.0),
                        min_height: Val::Px(120.0),
                        ..default()
                    },
                    menus::panel_plate(images, art, 0.44),
                    theme::panel_shadow(),
                ))
                .with_children(|outer| {
                    outer
                        .spawn(Node {
                            width: Val::Percent(100.0),
                            height: Val::Percent(100.0),
                            padding: UiRect::axes(Val::Px(24.0), Val::Px(20.0)),
                            overflow: Overflow::scroll_y(),
                            ..default()
                        })
                        .with_children(|n| {
                            n.spawn((Text::new(status_text), fonts.body(14.0), TextColor(TEXT_IVORY)));
                        });
                });

                // Primary & Secondary Objectives
                main.spawn(Node {
                    width: Val::Percent(100.0),
                    flex_grow: 1.0,
                    flex_direction: FlexDirection::Row,
                    column_gap: Val::Px(14.0),
                    min_height: Val::Px(0.0),
                    ..default()
                })
                .with_children(|row| {
                    for (title, objs) in [("PRIMARY OBJECTIVES", &primary), ("SECONDARY OBJECTIVES", &secondary)] {
                        row.spawn((
                            Node {
                                flex_grow: 1.0,
                                flex_basis: Val::Px(0.0),
                                height: Val::Percent(100.0),
                                min_height: Val::Px(0.0),
                                ..default()
                            },
                            menus::panel_plate(images, art, 0.44),
                            theme::panel_shadow(),
                        ))
                        .with_children(|outer| {
                            outer
                                .spawn(Node {
                                    width: Val::Percent(100.0),
                                    height: Val::Percent(100.0),
                                    flex_direction: FlexDirection::Column,
                                    padding: UiRect::axes(Val::Px(22.0), Val::Px(18.0)),
                                    row_gap: Val::Px(8.0),
                                    overflow: Overflow::scroll_y(),
                                    ..default()
                                })
                                .with_children(|pane| {
                                    pane.spawn((Text::new(title), fonts.heading(14.0), TextColor(theme::GOLD_BRIGHT)));
                                    for o in objs {
                                        let ok = o.state == 1;
                                        pane.spawn(Node {
                                            width: Val::Percent(100.0),
                                            flex_direction: FlexDirection::Row,
                                            align_items: AlignItems::Center,
                                            column_gap: Val::Px(10.0),
                                            padding: UiRect::axes(Val::Px(10.0), Val::Px(6.0)),
                                            border: UiRect::all(Val::Px(1.0)),
                                            ..default()
                                        })
                                        .insert(BackgroundColor(ROW_WELL_ODD))
                                        .insert(BorderColor::all(if ok { theme::INCOME_GREEN } else { theme::ENEMY_RED_BRIGHT }))
                                        .with_children(|item| {
                                            item.spawn((
                                                Text::new(if ok { "OK" } else { "NO" }),
                                                fonts.mono(10.0),
                                                TextColor(if ok { theme::INCOME_GREEN } else { theme::ENEMY_RED_BRIGHT }),
                                            ));
                                            item.spawn((
                                                Text::new(theme::strip_legacy_markup(&front.ui.strings.resolve(&o.text))),
                                                fonts.body(12.5),
                                                TextColor(TEXT_IVORY),
                                            ));
                                        });
                                    }
                                });
                        });
                    }
                });

                // Bottom action row
                main.spawn(Node {
                    width: Val::Percent(100.0),
                    height: Val::Px(48.0),
                    flex_shrink: 0.0,
                    flex_direction: FlexDirection::Row,
                    justify_content: JustifyContent::SpaceBetween,
                    align_items: AlignItems::Center,
                    ..default()
                })
                .with_children(|foot| {
                    foot.spawn(Node { flex_direction: FlexDirection::Row, column_gap: Val::Px(12.0), ..default() })
                        .with_children(|l| {
                            menus::spawn_plaque_button(
                                l, fonts, art, images, "SCORING", 136.0, 42.0,
                                MenuAction::FrontCommand("DebriefingScoring".into()), false, false,
                            );
                            if sh.result.film {
                                menus::spawn_plaque_button(
                                    l, fonts, art, images, "SAVE FILM", 142.0, 42.0,
                                    MenuAction::FrontCommand("DebriefingSaveFilm".into()), false, false,
                                );
                            }
                            menus::spawn_plaque_button(
                                l, fonts, art, images, "REPLAY", 132.0, 42.0,
                                MenuAction::FrontCommand("DebriefingReplay".into()), false, false,
                            );
                        });
                    foot.spawn(Node { flex_direction: FlexDirection::Row, column_gap: Val::Px(12.0), ..default() })
                        .with_children(|r| {
                            if sh.play_next {
                                menus::spawn_plaque_button(
                                    r, fonts, art, images, "PLAY NEXT", 164.0, 42.0,
                                    MenuAction::FrontCommand("DebriefingPlayNext".into()), true, false,
                                );
                            }
                            menus::spawn_plaque_button(
                                r, fonts, art, images, "EXIT", 136.0, 42.0,
                                MenuAction::FrontCommand("DebriefingExit".into()), false, false,
                            );
                        });
                });
            });

            menus::spawn_classical_column(body, art, STAGING_COL_W, 43.0);
        });

        spawn_bottom_plinth_rail(p);
    });

    root
}

pub fn spawn_credits_screen(
    commands: &mut Commands,
    fonts: &ModernFonts,
    art: &RemasterArt,
    images: &Assets<Image>,
    front: &Front,
) -> Entity {
    let root = commands
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(0.0),
                top: Val::Px(0.0),
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                flex_direction: FlexDirection::Column,
                overflow: Overflow::clip(),
                ..default()
            },
            BackgroundColor(Color::srgb(0.042, 0.045, 0.050)),
            BackgroundGradient(vec![Gradient::Linear(LinearGradient::to_bottom_right(vec![
                ColorStop::auto(Color::srgb(0.068, 0.070, 0.074)),
                ColorStop::auto(Color::srgb(0.032, 0.035, 0.040)),
                ColorStop::auto(Color::srgb(0.058, 0.050, 0.042)),
            ]))]),
            GlobalZIndex(40),
            ModernMenuRoot,
            ModernUiBlocksWorld,
        ))
        .id();

    commands.entity(root).with_children(|p| {
        spawn_architectural_header(p, fonts, art, "AXIS & ALLIES", "CREDITS", "OPENALLIES");

        p.spawn(Node {
            width: Val::Percent(100.0),
            flex_grow: 1.0,
            flex_direction: FlexDirection::Row,
            min_height: Val::Px(0.0),
            ..default()
        })
        .with_children(|body| {
            menus::spawn_classical_column(body, art, STAGING_COL_W, 43.0);

            body.spawn(Node {
                flex_grow: 1.0,
                height: Val::Percent(100.0),
                flex_direction: FlexDirection::Column,
                align_items: AlignItems::Center,
                padding: UiRect::axes(Val::Px(32.0), Val::Px(18.0)),
                row_gap: Val::Px(14.0),
                min_height: Val::Px(0.0),
                ..default()
            })
            .with_children(|center| {
                center
                    .spawn((
                        Node {
                            width: Val::Percent(76.0),
                            max_width: Val::Px(820.0),
                            flex_grow: 1.0,
                            min_height: Val::Px(0.0),
                            ..default()
                        },
                        menus::panel_plate(images, art, 0.44),
                        theme::panel_shadow(),
                    ))
                    .with_children(|outer| {
                        outer
                            .spawn(Node {
                                width: Val::Percent(100.0),
                                height: Val::Percent(100.0),
                                flex_direction: FlexDirection::Column,
                                align_items: AlignItems::Center,
                                padding: UiRect::axes(Val::Px(28.0), Val::Px(24.0)),
                                row_gap: Val::Px(6.0),
                                overflow: Overflow::scroll_y(),
                                ..default()
                            })
                            .with_children(|list| {
                                if let Some(cr) = front.credits_snapshot() {
                                    for node in &cr.nodes {
                                        if let aa_ui::credits::CreditNode::Text { label_ids, text, .. } = node {
                                            let is_head = label_ids.to_ascii_lowercase().contains("title")
                                                || label_ids.to_ascii_lowercase().contains("head")
                                                || label_ids.to_ascii_lowercase().contains("section");
                                            list.spawn((
                                                Text::new(theme::strip_legacy_markup(text)),
                                                if is_head { fonts.heading(16.0) } else { fonts.body(13.0) },
                                                TextLayout::new(Justify::Center, LineBreak::WordBoundary),
                                                TextColor(if is_head { theme::GOLD_BRIGHT } else { TEXT_IVORY }),
                                            ));
                                        }
                                    }
                                }
                            });
                    });

                center.spawn(Node {
                    width: Val::Percent(76.0),
                    max_width: Val::Px(820.0),
                    height: Val::Px(46.0),
                    flex_shrink: 0.0,
                    justify_content: JustifyContent::FlexEnd,
                    align_items: AlignItems::Center,
                    ..default()
                })
                .with_children(|foot| {
                    menus::spawn_plaque_button(
                        foot, fonts, art, images, "EXIT", 160.0, 42.0,
                        MenuAction::FrontCommand("CreditsEndCredits".into()), true, false,
                    );
                });
            });

            menus::spawn_classical_column(body, art, STAGING_COL_W, 43.0);
        });

        spawn_bottom_plinth_rail(p);
    });

    root
}

#[allow(deprecated)]
pub fn handle_modern_campaign_interactions(
    mut front: ResMut<Front>,
    mut st: ResMut<ModernCampaignState>,
    time: Res<Time>,
    q: Query<(&Interaction, &CampaignAction), Changed<Interaction>>,
) {
    let now = time.elapsed_secs_f64();
    for (interaction, action) in &q {
        if *interaction != Interaction::Pressed {
            continue;
        }
        match action {
            CampaignAction::SelectMission { index, param } => {
                super::play_ui_sound(&mut front, super::UI_SFX_BUTTON);
                let double = st
                    .last_mission_click
                    .is_some_and(|(prev, t)| prev == *index && now - t < 0.45);
                front.queued_commands.push(format!("CampaignSelectMission {param}"));
                if double {
                    st.last_mission_click = None;
                    front.queued_commands.push("CampaignConfirmPlay".into());
                } else {
                    st.last_mission_click = Some((*index, now));
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn campaign_screens_reuse_aligned_cornice_and_column_widths() {
        assert_eq!(STAGING_COL_W, 34.0);
        assert!(STAGING_RIGHT_WING_MIN_W >= 340.0);
        assert!(STAGING_RIGHT_WING_PCT > 20.0 && STAGING_RIGHT_WING_PCT < 35.0);
    }
}
