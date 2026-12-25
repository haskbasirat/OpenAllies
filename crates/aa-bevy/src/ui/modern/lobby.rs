//! Modern Remaster Multiplayer Lobby (`LobbyMenu`: LAN & Internet) plus
//! `CreateGameDialog` and `JoinDirectDialog` modals.
//!
//! Preserves exact original `lobby.tgi` layout: 82px classical carved limestone
//! cornice + 3 seamless 34px fluted columns, left sortable Server Browser card,
//! right Selected Game Info panel + weathered limestone plaque stack
//! (`Refresh`, `Create`, `Join`, `Join Direct`, `Options`, `Exit`).

use super::art::RemasterArt;
use super::menus::{
    self, MenuAction, MenuBtnVisual, ModernMenuRoot, ROW_BORDER_STEEL, ROW_WELL_EVEN,
    ROW_WELL_ODD, STAGING_COL_W, STAGING_CORNICE_CROWN_H, STAGING_CORNICE_DENTIL_H,
    STAGING_CORNICE_FRIEZE_BORDER_Y, STAGING_CORNICE_FRIEZE_H, STAGING_FIELD_BRONZE,
    STAGING_FIELD_STEEL, STAGING_RIGHT_WING_MIN_W, STAGING_RIGHT_WING_PCT, STONE_TRIM_DARK,
    STONE_TRIM_LIGHT, STONE_TRIM_MID, TEXT_IVORY, TEXT_IVORY_BRIGHT, TEXT_WARM_SUB,
};
use super::settings::SettingsTab;
use super::theme::{self, ModernFonts};
use super::ModernUiBlocksWorld;
use crate::ui::front::Front;
use bevy::prelude::*;
use bevy::ui::widget::NodeImageMode;

pub const LOBBY_SORT_HEADERS: [(usize, &str, f32); 5] = [
    (0, "LCK", 44.0),
    (1, "GAME NAME", 0.0),
    (2, "PLAYERS", 86.0),
    (3, "PING", 70.0),
    (4, "MAP", 190.0),
];

const CREATE_ROOT: &str = "Root/CreateGameDialog";
const CREATE_OBSERVERS_PATH: &str = "CreateGameDialog/AllowObserversToggle";
const JOIN_ROOT: &str = "Root/JoinDirectDialog";

const CREATE_DIALOG_BUTTON_ORDER: [&str; 2] = ["CREATE", "CANCEL"];
const JOIN_DIALOG_BUTTON_ORDER: [&str; 2] = ["JOIN", "CANCEL"];

/// Toggle `CreateGameDialog/AllowObserversToggle` via `Ui::with_widget`
/// (note: `with_widget` expects paths below `Root` with no `"Root/"` prefix).
pub(super) fn toggle_allow_observers(ui: &mut aa_ui::ui::Ui) -> bool {
    ui.with_widget(CREATE_OBSERVERS_PATH, |w| {
        if w.flags & aa_ui::state::widget_flag::SELECTED != 0 {
            w.flags &= !aa_ui::state::widget_flag::SELECTED;
        } else {
            w.flags |= aa_ui::state::widget_flag::SELECTED;
        }
    })
}

/// Step `CreateGameDialog/MaxPlayersDropDown` selection by `delta`, clamping
/// to available entries and refreshing layout.
pub(super) fn step_max_players(ui: &mut aa_ui::ui::Ui, delta: i32) -> Option<usize> {
    let dd = format!("{CREATE_ROOT}/MaxPlayersDropDown");
    let lb = format!("{dd}/Listbox");
    let len = ui.listbox_entries(&lb).len();
    if len == 0 {
        return None;
    }
    let cur = ui.listbox_selected(&lb).unwrap_or(0) as i32;
    let next = (cur + delta).clamp(0, len as i32 - 1) as usize;
    ui.dropdown_select(&dd, next);
    ui.layout();
    Some(next)
}

#[derive(Resource, Default)]
pub struct ModernLobbyState {
    pub last_click: Option<(usize, f64)>,
}

#[derive(Component, Clone, Debug)]
pub enum LobbyAction {
    SelectRow(usize),
    StepMaxPlayers(i32),
    ToggleObservers,
    FocusEditbox(String),
}

#[derive(Component)]
pub struct LobbyDialogModalRoot;

pub fn editbox_is_focused(front: &Front, path: &str) -> bool {
    front
        .ui
        .widget(path)
        .is_some_and(|w| w.flags & aa_ui::state::widget_flag::EDIT_FOCUS != 0)
}

pub fn spawn_lobby(
    commands: &mut Commands,
    fonts: &ModernFonts,
    art: &RemasterArt,
    images: &Assets<Image>,
    front: &Front,
) -> Entity {
    let is_internet = front.lan.is_internet();
    let (sort_col, sort_asc) = front.lan.lobby_sort();
    let rows = front.lan.lobby_rows(&front.ui);
    let selected_row = rows.iter().find(|r| r.selected).cloned();
    let has_selection = selected_row.is_some();
    let game_count = rows.len();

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
        // --- TOP 82px ARCHITECTURAL CARVED LIMESTONE CORNICE ---
        spawn_architectural_header(
            p,
            fonts,
            art,
            if is_internet { "INTERNET LOBBY" } else { "LAN LOBBY" },
            "MULTIPLAYER SERVER BROWSER",
            &if game_count == 0 {
                "SCANNING...".to_string()
            } else if game_count == 1 {
                "1 MATCH".to_string()
            } else {
                format!("{game_count} MATCHES")
            },
        );

        // --- MAIN SPLIT ROW: LEFT WING | RIGHT TWIN-COLUMN WING ---
        p.spawn(Node {
            width: Val::Percent(100.0),
            flex_grow: 1.0,
            flex_direction: FlexDirection::Row,
            min_height: Val::Px(0.0),
            ..default()
        })
        .with_children(|body| {
            // LEFT WING: Far-left fluted column + Server Browser panel
            body.spawn(Node {
                flex_grow: 1.0,
                flex_basis: Val::Px(0.0),
                height: Val::Percent(100.0),
                flex_direction: FlexDirection::Row,
                align_items: AlignItems::Stretch,
                min_height: Val::Px(0.0),
                ..default()
            })
            .with_children(|left_wing| {
                menus::spawn_classical_column(left_wing, art, STAGING_COL_W, 43.0);

                left_wing
                    .spawn(Node {
                        flex_grow: 1.0,
                        flex_basis: Val::Px(0.0),
                        height: Val::Percent(100.0),
                        flex_direction: FlexDirection::Column,
                        padding: UiRect::axes(Val::Px(10.0), Val::Px(8.0)),
                        min_height: Val::Px(0.0),
                        ..default()
                    })
                    .with_children(|col| {
                        col.spawn((
                            Node {
                                width: Val::Percent(100.0),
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
                                    padding: UiRect::axes(Val::Px(22.0), Val::Px(18.0)),
                                    row_gap: Val::Px(6.0),
                                    min_height: Val::Px(0.0),
                                    ..default()
                                })
                                .with_children(|panel| {
                                    // Sortable Gold Header Bar
                                    panel
                                        .spawn((
                                            Node {
                                                width: Val::Percent(100.0),
                                                height: Val::Px(32.0),
                                                flex_shrink: 0.0,
                                                flex_direction: FlexDirection::Row,
                                                align_items: AlignItems::Center,
                                                padding: UiRect::horizontal(Val::Px(6.0)),
                                                column_gap: Val::Px(6.0),
                                                border: UiRect::all(Val::Px(1.0)),
                                                ..default()
                                            },
                                            BackgroundColor(Color::srgba(0.115, 0.102, 0.078, 0.94)),
                                            BorderColor::all(theme::BRONZE_RIM),
                                        ))
                                        .with_children(|hdr| {
                                            for (idx, label, width_px) in LOBBY_SORT_HEADERS {
                                                let active = sort_col == idx;
                                                let mut node = Node {
                                                    height: Val::Px(24.0),
                                                    flex_direction: FlexDirection::Row,
                                                    column_gap: Val::Px(5.0),
                                                    align_items: AlignItems::Center,
                                                    justify_content: if idx == 0 || idx == 2 || idx == 3 {
                                                        JustifyContent::Center
                                                    } else {
                                                        JustifyContent::FlexStart
                                                    },
                                                    padding: UiRect::horizontal(Val::Px(6.0)),
                                                    ..default()
                                                };
                                                if width_px > 0.0 {
                                                    node.width = Val::Px(width_px);
                                                    node.flex_shrink = 0.0;
                                                } else {
                                                    node.flex_grow = 1.0;
                                                    node.flex_basis = Val::Px(0.0);
                                                    node.min_width = Val::Px(0.0);
                                                }
                                                hdr.spawn((
                                                    theme::interactive_btn(),
                                                    node,
                                                    BackgroundColor(if active {
                                                        theme::GOLD_FILL_SUBTLE
                                                    } else {
                                                        Color::NONE
                                                    }),
                                                    MenuBtnVisual::ScoreColHeader { selected: active },
                                                    MenuAction::FrontCommand(format!("LobbySort {idx}")),
                                                ))
                                                .with_children(|b| {
                                                    b.spawn((
                                                        Text::new(label),
                                                        fonts.mono(10.5),
                                                        TextLayout::new(Justify::Left, LineBreak::NoWrap),
                                                        TextColor(if active {
                                                            theme::GOLD_BRIGHT
                                                        } else {
                                                            TEXT_WARM_SUB
                                                        }),
                                                    ));
                                                    if active {
                                                        b.spawn((
                                                            Node {
                                                                width: Val::Px(9.0),
                                                                height: Val::Px(9.0),
                                                                flex_shrink: 0.0,
                                                                ..default()
                                                            },
                                                            ImageNode::new(art.dropdown_caret.clone())
                                                                .with_color(theme::GOLD_BRIGHT),
                                                            UiTransform::from_rotation(if sort_asc {
                                                                Rot2::PI
                                                            } else {
                                                                Rot2::IDENTITY
                                                            }),
                                                        ));
                                                    }
                                                });
                                            }
                                        });

                                    // Scrollable Server List Well
                                    panel
                                        .spawn((
                                            Node {
                                                width: Val::Percent(100.0),
                                                flex_grow: 1.0,
                                                flex_direction: FlexDirection::Column,
                                                padding: UiRect::all(Val::Px(4.0)),
                                                row_gap: Val::Px(3.0),
                                                border: UiRect::all(Val::Px(1.0)),
                                                overflow: Overflow::scroll_y(),
                                                min_height: Val::Px(0.0),
                                                ..default()
                                            },
                                            BackgroundColor(theme::GUNMETAL_WELL),
                                            BorderColor::all(ROW_BORDER_STEEL),
                                        ))
                                        .with_children(|list| {
                                            if rows.is_empty() {
                                                list.spawn(Node {
                                                    width: Val::Percent(100.0),
                                                    flex_grow: 1.0,
                                                    justify_content: JustifyContent::Center,
                                                    align_items: AlignItems::Center,
                                                    flex_direction: FlexDirection::Column,
                                                    row_gap: Val::Px(10.0),
                                                    padding: UiRect::all(Val::Px(28.0)),
                                                    ..default()
                                                })
                                                .with_children(|empty| {
                                                    empty.spawn((
                                                        Node { width: Val::Px(36.0), height: Val::Px(36.0), ..default() },
                                                        ImageNode::new(art.icon_globe.clone()).with_color(theme::GOLD_BRASS),
                                                    ));
                                                    empty.spawn((
                                                        Text::new(if is_internet {
                                                            "No active online matches found."
                                                        } else {
                                                            "No active LAN matches found."
                                                        }),
                                                        fonts.heading(15.0),
                                                        TextColor(TEXT_IVORY),
                                                    ));
                                                    empty.spawn((
                                                        Text::new(
                                                            "Click REFRESH to scan again, JOIN DIRECT to connect by IP, or CREATE to host a new match.",
                                                        ),
                                                        fonts.body(12.5),
                                                        TextLayout::new(Justify::Center, LineBreak::WordBoundary),
                                                        TextColor(TEXT_WARM_SUB),
                                                    ));
                                                });
                                            } else {
                                                for row in &rows {
                                                    let bg = if row.selected {
                                                        Color::srgba(0.245, 0.200, 0.118, 0.96)
                                                    } else if row.index % 2 == 0 {
                                                        ROW_WELL_EVEN
                                                    } else {
                                                        ROW_WELL_ODD
                                                    };
                                                    let bc = if row.selected {
                                                        theme::GOLD_BRIGHT
                                                    } else {
                                                        ROW_BORDER_STEEL
                                                    };
                                                    list.spawn((
                                                        theme::interactive_btn(),
                                                        Node {
                                                            width: Val::Percent(100.0),
                                                            height: Val::Px(34.0),
                                                            flex_shrink: 0.0,
                                                            flex_direction: FlexDirection::Row,
                                                            align_items: AlignItems::Center,
                                                            padding: UiRect::horizontal(Val::Px(6.0)),
                                                            column_gap: Val::Px(6.0),
                                                            border: UiRect::all(Val::Px(1.0)),
                                                            ..default()
                                                        },
                                                        BackgroundColor(bg),
                                                        BorderColor::all(bc),
                                                        LobbyAction::SelectRow(row.index),
                                                    ))
                                                    .with_children(|r| {
                                                        r.spawn(Node {
                                                            width: Val::Px(44.0),
                                                            justify_content: JustifyContent::Center,
                                                            align_items: AlignItems::Center,
                                                            ..default()
                                                        })
                                                        .with_children(|c| {
                                                            if row.locked {
                                                                c.spawn((
                                                                    Text::new("PW"),
                                                                    fonts.mono(10.0),
                                                                    TextColor(theme::GOLD_BRIGHT),
                                                                ));
                                                            }
                                                        });
                                                        r.spawn(Node {
                                                            flex_grow: 1.0,
                                                            flex_basis: Val::Px(0.0),
                                                            min_width: Val::Px(0.0),
                                                            overflow: Overflow::clip(),
                                                            ..default()
                                                        })
                                                        .with_children(|c| {
                                                            c.spawn((
                                                                Text::new(theme::strip_legacy_markup(&row.name)),
                                                                fonts.label(13.0),
                                                                TextLayout::new(Justify::Left, LineBreak::NoWrap),
                                                                TextColor(if row.selected {
                                                                    TEXT_IVORY_BRIGHT
                                                                } else {
                                                                    TEXT_IVORY
                                                                }),
                                                            ));
                                                        });
                                                        r.spawn(Node {
                                                            width: Val::Px(86.0),
                                                            justify_content: JustifyContent::Center,
                                                            ..default()
                                                        })
                                                        .with_children(|c| {
                                                            c.spawn((
                                                                Text::new(row.players.clone()),
                                                                fonts.mono(11.5),
                                                                TextColor(TEXT_IVORY),
                                                            ));
                                                        });
                                                        r.spawn(Node {
                                                            width: Val::Px(70.0),
                                                            justify_content: JustifyContent::Center,
                                                            ..default()
                                                        })
                                                        .with_children(|c| {
                                                            c.spawn((
                                                                Text::new(if row.ping.is_empty() {
                                                                    "—".into()
                                                                } else {
                                                                    format!("{} ms", row.ping)
                                                                }),
                                                                fonts.mono(11.0),
                                                                TextColor(TEXT_WARM_SUB),
                                                            ));
                                                        });
                                                        r.spawn(Node {
                                                            width: Val::Px(190.0),
                                                            overflow: Overflow::clip(),
                                                            ..default()
                                                        })
                                                        .with_children(|c| {
                                                            c.spawn((
                                                                Text::new(theme::strip_legacy_markup(&row.map)),
                                                                fonts.body(12.0),
                                                                TextLayout::new(Justify::Left, LineBreak::NoWrap),
                                                                TextColor(TEXT_WARM_SUB),
                                                            ));
                                                        });
                                                    });
                                                }
                                            }
                                        });
                                });
                        });
                    });
            });

            // RIGHT TWIN-COLUMN WING (identical sizing to Staging!)
            body.spawn(Node {
                width: Val::Percent(STAGING_RIGHT_WING_PCT),
                min_width: Val::Px(STAGING_RIGHT_WING_MIN_W),
                flex_shrink: 0.0,
                height: Val::Percent(100.0),
                flex_direction: FlexDirection::Row,
                align_items: AlignItems::Stretch,
                min_height: Val::Px(0.0),
                ..default()
            })
            .with_children(|right_wing| {
                menus::spawn_classical_column(right_wing, art, STAGING_COL_W, 43.0);

                right_wing
                    .spawn((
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
                    .with_children(|right_col| {
                        // Upper 43%: Selected Match / Commander Info Square
                        right_col
                            .spawn((
                                Node {
                                    width: Val::Percent(100.0),
                                    height: Val::Percent(43.0),
                                    padding: UiRect::all(Val::Px(6.0)),
                                    border: UiRect::bottom(Val::Px(3.0)),
                                    ..default()
                                },
                                BackgroundColor(Color::srgb(0.055, 0.058, 0.062)),
                                BorderColor::all(STONE_TRIM_LIGHT),
                            ))
                            .with_children(|frame| {
                                frame
                                    .spawn((
                                        Node {
                                            width: Val::Percent(100.0),
                                            height: Val::Percent(100.0),
                                            flex_direction: FlexDirection::Column,
                                            padding: UiRect::axes(Val::Px(14.0), Val::Px(12.0)),
                                            row_gap: Val::Px(6.0),
                                            border: UiRect::all(Val::Px(2.0)),
                                            overflow: Overflow::clip_y(),
                                            ..default()
                                        },
                                        BackgroundColor(Color::srgba(0.042, 0.046, 0.040, 0.96)),
                                        BorderColor::all(theme::BRONZE_RIM),
                                    ))
                                    .with_children(|info| {
                                        info.spawn((
                                            Text::new(if is_internet {
                                                "ONLINE LOBBY STATUS"
                                            } else {
                                                "LAN LOBBY STATUS"
                                            }),
                                            fonts.mono(10.5),
                                            TextColor(theme::GOLD_BRASS),
                                        ));
                                        info.spawn((
                                            Text::new(format!("Commander: {}", front.lan_nickname())),
                                            fonts.label(13.0),
                                            TextColor(TEXT_IVORY_BRIGHT),
                                        ));
                                        info.spawn((
                                            Node {
                                                width: Val::Percent(100.0),
                                                height: Val::Px(1.0),
                                                margin: UiRect::vertical(Val::Px(4.0)),
                                                ..default()
                                            },
                                            BackgroundColor(theme::BRONZE_RIM),
                                        ));
                                        if let Some(sel) = &selected_row {
                                            info.spawn((
                                                Text::new(theme::strip_legacy_markup(&sel.name)),
                                                fonts.heading(15.0),
                                                TextColor(TEXT_IVORY_BRIGHT),
                                            ));
                                            if !sel.map.is_empty() {
                                                info.spawn((
                                                    Text::new(format!("Map: {}", theme::strip_legacy_markup(&sel.map))),
                                                    fonts.body(12.5),
                                                    TextColor(TEXT_IVORY),
                                                ));
                                            }
                                            if !sel.players.is_empty() {
                                                info.spawn((
                                                    Text::new(format!("Players: {}", sel.players)),
                                                    fonts.mono(11.5),
                                                    TextColor(TEXT_WARM_SUB),
                                                ));
                                            }
                                            if sel.locked {
                                                info.spawn((
                                                    Text::new("Password Protected"),
                                                    fonts.mono(11.0),
                                                    TextColor(theme::GOLD_BRIGHT),
                                                ));
                                            }
                                        } else {
                                            info.spawn((
                                                Text::new("Select a match from the server list or host a new game."),
                                                fonts.body(12.5),
                                                TextColor(TEXT_WARM_SUB),
                                            ));
                                        }
                                    });
                            });

                        // Lower 57%: Limestone Ashlar Action Plaque Bay
                        // Matches original `lobby.tgi`: REFRESH tightly at top,
                        // open limestone spacer in middle, action stack tightly at bottom.
                        right_col
                            .spawn((
                                Node {
                                    width: Val::Percent(100.0),
                                    flex_grow: 1.0,
                                    flex_direction: FlexDirection::Column,
                                    justify_content: JustifyContent::FlexStart,
                                    padding: UiRect::axes(Val::Px(12.0), Val::Px(12.0)),
                                    row_gap: Val::Px(7.0),
                                    min_height: Val::Px(0.0),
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
                                    "REFRESH",
                                    44.0,
                                    MenuAction::FrontCommand("LobbyRefreshServerList".into()),
                                    false,
                                    false,
                                );

                                // Flexible spacer pushing CREATE..EXIT tightly to the bottom
                                stack.spawn(Node {
                                    flex_grow: 1.0,
                                    min_height: Val::Px(12.0),
                                    ..default()
                                });

                                stack
                                    .spawn(Node {
                                        width: Val::Percent(100.0),
                                        flex_direction: FlexDirection::Column,
                                        row_gap: Val::Px(7.0),
                                        ..default()
                                    })
                                    .with_children(|bottom| {
                                        menus::spawn_full_width_plaque(
                                            bottom,
                                            fonts,
                                            art,
                                            images,
                                            "CREATE",
                                            48.0,
                                            MenuAction::FrontCommand("LobbyHost".into()),
                                            true,
                                            false,
                                        );
                                        if has_selection {
                                            menus::spawn_full_width_plaque(
                                                bottom,
                                                fonts,
                                                art,
                                                images,
                                                "JOIN",
                                                46.0,
                                                MenuAction::FrontCommand("LobbyJoin".into()),
                                                false,
                                                false,
                                            );
                                        } else {
                                            menus::spawn_full_width_plaque_disabled(
                                                bottom,
                                                fonts,
                                                art,
                                                images,
                                                "JOIN",
                                                46.0,
                                            );
                                        }
                                        if !is_internet {
                                            menus::spawn_full_width_plaque(
                                                bottom,
                                                fonts,
                                                art,
                                                images,
                                                "JOIN DIRECT",
                                                46.0,
                                                MenuAction::FrontCommand("LobbyJoinDirect".into()),
                                                false,
                                                false,
                                            );
                                        }
                                        menus::spawn_full_width_plaque(
                                            bottom,
                                            fonts,
                                            art,
                                            images,
                                            "OPTIONS",
                                            44.0,
                                            MenuAction::OpenSettings(SettingsTab::Network),
                                            false,
                                            false,
                                        );
                                        menus::spawn_full_width_plaque(
                                            bottom,
                                            fonts,
                                            art,
                                            images,
                                            "EXIT",
                                            46.0,
                                            MenuAction::FrontCommand("LobbyConfirmExit".into()),
                                            false,
                                            false,
                                        );
                                    });
                            });
                    });

                menus::spawn_classical_column(right_wing, art, STAGING_COL_W, 43.0);
            });
        });

        spawn_bottom_plinth_rail(p);
    });

    root
}

/// Shared 82px classical carved limestone cornice matching Staging's pixel-exact 4 pilasters.
pub(super) fn spawn_architectural_header(
    parent: &mut ChildSpawnerCommands,
    fonts: &ModernFonts,
    art: &RemasterArt,
    left_label: &str,
    center_title: &str,
    right_label: &str,
) {
    parent
        .spawn((
            Node {
                width: Val::Percent(100.0),
                height: Val::Px(STAGING_CORNICE_CROWN_H + STAGING_CORNICE_FRIEZE_H + STAGING_CORNICE_DENTIL_H),
                flex_shrink: 0.0,
                flex_direction: FlexDirection::Column,
                overflow: Overflow::clip(),
                ..default()
            },
            BackgroundColor(Color::srgb(0.060, 0.062, 0.066)),
            theme::panel_shadow(),
        ))
        .with_children(|cornice| {
            cornice.spawn((
                Node {
                    width: Val::Percent(100.0),
                    height: Val::Px(STAGING_CORNICE_CROWN_H),
                    flex_shrink: 0.0,
                    ..default()
                },
                ImageNode {
                    image: art.stone_cornice_crown.clone(),
                    image_mode: NodeImageMode::Tiled {
                        tile_x: true,
                        tile_y: false,
                        stretch_value: 1.0,
                    },
                    ..default()
                },
            ));

            cornice
                .spawn((
                    Node {
                        width: Val::Percent(100.0),
                        height: Val::Px(STAGING_CORNICE_FRIEZE_H),
                        flex_shrink: 0.0,
                        flex_direction: FlexDirection::Row,
                        align_items: AlignItems::Stretch,
                        border: UiRect::vertical(Val::Px(STAGING_CORNICE_FRIEZE_BORDER_Y)),
                        ..default()
                    },
                    BackgroundColor(Color::srgb(0.115, 0.098, 0.078)),
                    BackgroundGradient(vec![Gradient::Linear(LinearGradient::to_bottom(vec![
                        ColorStop::auto(Color::srgb(0.088, 0.074, 0.058)),
                        ColorStop::auto(Color::srgb(0.145, 0.118, 0.090)),
                        ColorStop::auto(Color::srgb(0.078, 0.066, 0.052)),
                    ]))]),
                    BorderColor {
                        top: Color::srgb(0.08, 0.07, 0.05),
                        bottom: theme::BRONZE_RIM,
                        left: Color::NONE,
                        right: Color::NONE,
                    },
                ))
                .with_children(|frieze| {
                    frieze
                        .spawn(Node {
                            flex_grow: 1.0,
                            flex_basis: Val::Px(0.0),
                            height: Val::Percent(100.0),
                            flex_direction: FlexDirection::Row,
                            align_items: AlignItems::Center,
                            min_width: Val::Px(0.0),
                            ..default()
                        })
                        .with_children(|lw| {
                            menus::spawn_cornice_pilaster(lw, art, STAGING_COL_W);
                            lw.spawn(Node {
                                width: Val::Px(220.0),
                                height: Val::Percent(100.0),
                                padding: UiRect::horizontal(Val::Px(12.0)),
                                align_items: AlignItems::Center,
                                flex_shrink: 0.0,
                                ..default()
                            })
                            .with_children(|l| {
                                l.spawn((
                                    Text::new(left_label),
                                    fonts.mono(11.5),
                                    TextLayout::new(Justify::Left, LineBreak::NoWrap),
                                    TextColor(theme::GOLD_BRIGHT),
                                    menus::text_shadow_soft(),
                                ));
                            });
                            menus::spawn_cornice_pilaster(lw, art, STAGING_COL_W);
                            lw.spawn(Node {
                                flex_grow: 1.0,
                                flex_basis: Val::Px(0.0),
                                min_width: Val::Px(0.0),
                                height: Val::Percent(100.0),
                                justify_content: JustifyContent::Center,
                                align_items: AlignItems::Center,
                                column_gap: Val::Px(10.0),
                                overflow: Overflow::clip(),
                                ..default()
                            })
                            .with_children(|mid| {
                                mid.spawn((
                                    Node { width: Val::Px(20.0), height: Val::Px(20.0), flex_shrink: 0.0, ..default() },
                                    ImageNode::new(art.star_medallion.clone()),
                                ));
                                mid.spawn((
                                    Text::new(center_title),
                                    fonts.heading(16.0),
                                    TextLayout::new(Justify::Center, LineBreak::NoWrap),
                                    TextColor(TEXT_IVORY_BRIGHT),
                                    menus::text_shadow_crisp(),
                                ));
                            });
                        });

                    frieze
                        .spawn(Node {
                            width: Val::Percent(STAGING_RIGHT_WING_PCT),
                            min_width: Val::Px(STAGING_RIGHT_WING_MIN_W),
                            flex_shrink: 0.0,
                            height: Val::Percent(100.0),
                            flex_direction: FlexDirection::Row,
                            align_items: AlignItems::Center,
                            ..default()
                        })
                        .with_children(|rw| {
                            menus::spawn_cornice_pilaster(rw, art, STAGING_COL_W);
                            rw.spawn(Node {
                                flex_grow: 1.0,
                                flex_basis: Val::Px(0.0),
                                height: Val::Percent(100.0),
                                justify_content: JustifyContent::Center,
                                align_items: AlignItems::Center,
                                ..default()
                            })
                            .with_children(|r| {
                                r.spawn((
                                    Text::new(right_label),
                                    fonts.mono(12.0),
                                    TextLayout::new(Justify::Center, LineBreak::NoWrap),
                                    TextColor(theme::GOLD_BRIGHT),
                                    menus::text_shadow_soft(),
                                ));
                            });
                            menus::spawn_cornice_pilaster(rw, art, STAGING_COL_W);
                        });
                });

            cornice.spawn((
                Node {
                    width: Val::Percent(100.0),
                    height: Val::Px(STAGING_CORNICE_DENTIL_H),
                    flex_shrink: 0.0,
                    ..default()
                },
                ImageNode {
                    image: art.stone_cornice_dentil.clone(),
                    image_mode: NodeImageMode::Tiled {
                        tile_x: true,
                        tile_y: false,
                        stretch_value: 1.0,
                    },
                    ..default()
                },
            ));
        });
}

pub(super) fn spawn_bottom_plinth_rail(parent: &mut ChildSpawnerCommands) {
    parent.spawn((
        Node {
            width: Val::Percent(100.0),
            height: Val::Px(14.0),
            flex_shrink: 0.0,
            border: UiRect::new(Val::Px(0.0), Val::Px(0.0), Val::Px(2.0), Val::Px(2.0)),
            ..default()
        },
        BackgroundColor(STONE_TRIM_MID),
        BackgroundGradient(vec![Gradient::Linear(LinearGradient::to_bottom(vec![
            ColorStop::auto(STONE_TRIM_LIGHT),
            ColorStop::auto(STONE_TRIM_MID),
            ColorStop::auto(STONE_TRIM_DARK),
        ]))]),
        BorderColor {
            top: Color::srgb(0.84, 0.82, 0.77),
            bottom: STONE_TRIM_DARK,
            left: STONE_TRIM_DARK,
            right: STONE_TRIM_DARK,
        },
    ));
}

/// Modal overlay for `CreateGameDialog` or `JoinDirectDialog` (`GlobalZIndex(110)`).
pub fn spawn_lobby_dialog_modal(
    commands: &mut Commands,
    fonts: &ModernFonts,
    art: &RemasterArt,
    images: &Assets<Image>,
    front: &Front,
    dialog: &str,
) -> Option<Entity> {
    if !matches!(dialog, "CreateGameDialog" | "JoinDirectDialog") {
        return None;
    }

    let root = commands
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                left: Val::Px(0.0),
                top: Val::Px(0.0),
                width: Val::Percent(100.0),
                height: Val::Percent(100.0),
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                ..default()
            },
            BackgroundColor(theme::BG_BACKDROP_SCRIM),
            GlobalZIndex(110),
            LobbyDialogModalRoot,
            ModernUiBlocksWorld,
        ))
        .id();

    commands.entity(root).with_children(|p| {
        let card_w = if dialog == "CreateGameDialog" { 520.0 } else { 480.0 };
        p.spawn((
            Node {
                width: Val::Px(card_w),
                ..default()
            },
            menus::panel_plate(images, art, 0.46),
            theme::panel_shadow(),
        ))
        .with_children(|outer| {
            outer
                .spawn(Node {
                    width: Val::Percent(100.0),
                    padding: UiRect::all(Val::Px(28.0)),
                    flex_direction: FlexDirection::Column,
                    row_gap: Val::Px(14.0),
                    ..default()
                })
                .with_children(|card| {
                    if dialog == "CreateGameDialog" {
                        card.spawn(Node {
                            flex_direction: FlexDirection::Row,
                            align_items: AlignItems::Center,
                            column_gap: Val::Px(10.0),
                            ..default()
                        })
                        .with_children(|hdr| {
                            hdr.spawn((
                                Node { width: Val::Px(22.0), height: Val::Px(22.0), ..default() },
                                ImageNode::new(art.star_medallion.clone()),
                            ));
                            hdr.spawn((
                                Text::new("HOST MULTIPLAYER GAME"),
                                fonts.heading(17.0),
                                TextColor(theme::GOLD_BRIGHT),
                                menus::text_shadow_soft(),
                            ));
                        });

                        let name_path = format!("{CREATE_ROOT}/GameNameEditbox");
                        let pw_path = format!("{CREATE_ROOT}/PasswordEditbox");
                        spawn_edit_field_row(
                            card,
                            fonts,
                            "GAME NAME",
                            &front.ui.editbox_text(&name_path).unwrap_or_default(),
                            editbox_is_focused(front, &name_path),
                            name_path,
                            false,
                        );
                        spawn_edit_field_row(
                            card,
                            fonts,
                            "PASSWORD",
                            &front.ui.editbox_text(&pw_path).unwrap_or_default(),
                            editbox_is_focused(front, &pw_path),
                            pw_path,
                            true,
                        );

                        // Max Players Stepper (`Root/CreateGameDialog/MaxPlayersDropDown`)
                        let dd_list = format!("{CREATE_ROOT}/MaxPlayersDropDown/Listbox");
                        let entries = front.ui.listbox_entries(&dd_list);
                        let sel_idx = front.ui.listbox_selected(&dd_list).unwrap_or(0);
                        let cur_players = entries
                            .get(sel_idx)
                            .map(|e| e.text.as_str())
                            .unwrap_or("8");

                        card.spawn(Node {
                            width: Val::Percent(100.0),
                            height: Val::Px(34.0),
                            flex_direction: FlexDirection::Row,
                            justify_content: JustifyContent::SpaceBetween,
                            align_items: AlignItems::Center,
                            ..default()
                        })
                        .with_children(|row| {
                            row.spawn((Text::new("MAX PLAYERS"), fonts.mono(11.5), TextColor(TEXT_WARM_SUB)));
                            row.spawn(Node {
                                flex_direction: FlexDirection::Row,
                                align_items: AlignItems::Center,
                                column_gap: Val::Px(6.0),
                                ..default()
                            })
                            .with_children(|ctrl| {
                                for (lbl, delta) in [("−", -1), ("+", 1)] {
                                    if delta == 1 {
                                        ctrl.spawn((
                                            Node {
                                                width: Val::Px(56.0),
                                                height: Val::Px(28.0),
                                                justify_content: JustifyContent::Center,
                                                align_items: AlignItems::Center,
                                                border: UiRect::all(Val::Px(1.0)),
                                                ..default()
                                            },
                                            BackgroundColor(STAGING_FIELD_BRONZE),
                                            BorderColor::all(theme::BRONZE_RIM),
                                        ))
                                        .with_children(|v| {
                                            v.spawn((Text::new(cur_players), fonts.mono(13.0), TextColor(TEXT_IVORY_BRIGHT)));
                                        });
                                    }
                                    ctrl.spawn((
                                        theme::interactive_btn(),
                                        Node {
                                            width: Val::Px(30.0),
                                            height: Val::Px(28.0),
                                            justify_content: JustifyContent::Center,
                                            align_items: AlignItems::Center,
                                            border: UiRect::all(Val::Px(1.0)),
                                            ..default()
                                        },
                                        BackgroundColor(STAGING_FIELD_STEEL),
                                        BorderColor::all(theme::BRONZE_RIM),
                                        MenuBtnVisual::StagingField { bronze: false },
                                        LobbyAction::StepMaxPlayers(delta),
                                    ))
                                    .with_children(|b| {
                                        b.spawn((Text::new(lbl), fonts.heading(15.0), TextColor(TEXT_IVORY_BRIGHT)));
                                    });
                                }
                            });
                        });

                        // Allow Observers Toggle (`Root/CreateGameDialog/AllowObserversToggle`)
                        let obs_on = front
                            .ui
                            .widget(&format!("{CREATE_ROOT}/AllowObserversToggle"))
                            .is_some_and(|w| w.flags & aa_ui::state::widget_flag::SELECTED != 0);
                        card.spawn((
                            theme::interactive_btn(),
                            Node {
                                width: Val::Percent(100.0),
                                height: Val::Px(34.0),
                                flex_direction: FlexDirection::Row,
                                justify_content: JustifyContent::SpaceBetween,
                                align_items: AlignItems::Center,
                                padding: UiRect::horizontal(Val::Px(10.0)),
                                border: UiRect::all(Val::Px(1.0)),
                                ..default()
                            },
                            BackgroundColor(if obs_on { STAGING_FIELD_BRONZE } else { ROW_WELL_ODD }),
                            BorderColor::all(if obs_on { theme::GOLD_BRIGHT } else { ROW_BORDER_STEEL }),
                            LobbyAction::ToggleObservers,
                        ))
                        .with_children(|row| {
                            row.spawn((Text::new("ALLOW OBSERVERS"), fonts.mono(11.5), TextColor(TEXT_IVORY)));
                            row.spawn((
                                Text::new(if obs_on { "ON" } else { "OFF" }),
                                fonts.mono(11.5),
                                TextColor(if obs_on { theme::GOLD_BRIGHT } else { theme::TEXT_MUTED }),
                            ));
                        });

                        card.spawn(Node {
                            width: Val::Percent(100.0),
                            flex_direction: FlexDirection::Row,
                            justify_content: JustifyContent::FlexEnd,
                            column_gap: Val::Px(12.0),
                            margin: UiRect::top(Val::Px(6.0)),
                            ..default()
                        })
                        .with_children(|foot| {
                            // Original `create_game_dialog.tgi`: CREATE left, CANCEL right.
                            for label in CREATE_DIALOG_BUTTON_ORDER {
                                if label == "CREATE" {
                                    menus::spawn_plaque_button(
                                        foot,
                                        fonts,
                                        art,
                                        images,
                                        "CREATE",
                                        148.0,
                                        42.0,
                                        MenuAction::FrontCommand("CreateGameCreate".into()),
                                        true,
                                        false,
                                    );
                                } else {
                                    menus::spawn_plaque_button(
                                        foot,
                                        fonts,
                                        art,
                                        images,
                                        "CANCEL",
                                        132.0,
                                        42.0,
                                        MenuAction::FrontCommand("CreateGameCancel".into()),
                                        false,
                                        false,
                                    );
                                }
                            }
                        });
                    } else {
                        card.spawn(Node {
                            flex_direction: FlexDirection::Row,
                            align_items: AlignItems::Center,
                            column_gap: Val::Px(10.0),
                            ..default()
                        })
                        .with_children(|hdr| {
                            hdr.spawn((
                                Node { width: Val::Px(22.0), height: Val::Px(22.0), ..default() },
                                ImageNode::new(art.icon_globe.clone()).with_color(theme::GOLD_BRIGHT),
                            ));
                            hdr.spawn((
                                Text::new("JOIN DIRECT IP"),
                                fonts.heading(17.0),
                                TextColor(theme::GOLD_BRIGHT),
                                menus::text_shadow_soft(),
                            ));
                        });

                        let ip_path = format!("{JOIN_ROOT}/IPEditbox");
                        let port_path = format!("{JOIN_ROOT}/PortEditbox");
                        spawn_edit_field_row(
                            card,
                            fonts,
                            "ADDRESS",
                            &front.ui.editbox_text(&ip_path).unwrap_or_default(),
                            editbox_is_focused(front, &ip_path),
                            ip_path,
                            false,
                        );
                        spawn_edit_field_row(
                            card,
                            fonts,
                            "PORT",
                            &front.ui.editbox_text(&port_path).unwrap_or_default(),
                            editbox_is_focused(front, &port_path),
                            port_path,
                            false,
                        );

                        card.spawn(Node {
                            width: Val::Percent(100.0),
                            flex_direction: FlexDirection::Row,
                            justify_content: JustifyContent::FlexEnd,
                            column_gap: Val::Px(12.0),
                            margin: UiRect::top(Val::Px(6.0)),
                            ..default()
                        })
                        .with_children(|foot| {
                            // Original convention: JOIN left, CANCEL right.
                            for label in JOIN_DIALOG_BUTTON_ORDER {
                                if label == "JOIN" {
                                    menus::spawn_plaque_button(
                                        foot,
                                        fonts,
                                        art,
                                        images,
                                        "JOIN",
                                        148.0,
                                        42.0,
                                        MenuAction::FrontCommand("JoinDirectJoin".into()),
                                        true,
                                        false,
                                    );
                                } else {
                                    menus::spawn_plaque_button(
                                        foot,
                                        fonts,
                                        art,
                                        images,
                                        "CANCEL",
                                        132.0,
                                        42.0,
                                        MenuAction::FrontCommand("JoinDirectCancel".into()),
                                        false,
                                        false,
                                    );
                                }
                            }
                        });
                    }
                });
        });
    });

    Some(root)
}

fn spawn_edit_field_row(
    parent: &mut ChildSpawnerCommands,
    fonts: &ModernFonts,
    label: &str,
    value: &str,
    focused: bool,
    path: String,
    masked: bool,
) {
    let display = if masked && !value.is_empty() {
        "•".repeat(value.chars().count())
    } else {
        value.to_string()
    };
    parent
        .spawn(Node {
            width: Val::Percent(100.0),
            flex_direction: FlexDirection::Column,
            row_gap: Val::Px(4.0),
            ..default()
        })
        .with_children(|grp| {
            grp.spawn((Text::new(label), fonts.mono(10.5), TextColor(TEXT_WARM_SUB)));
            grp.spawn((
                theme::interactive_btn(),
                Node {
                    width: Val::Percent(100.0),
                    height: Val::Px(34.0),
                    padding: UiRect::horizontal(Val::Px(10.0)),
                    align_items: AlignItems::Center,
                    border: UiRect::all(Val::Px(1.2)),
                    overflow: Overflow::clip(),
                    ..default()
                },
                BackgroundColor(Color::srgba(0.036, 0.040, 0.046, 0.96)),
                BorderColor::all(if focused { theme::GOLD_BRIGHT } else { theme::BRONZE_RIM }),
                LobbyAction::FocusEditbox(path),
            ))
            .with_children(|box_el| {
                let is_empty = display.is_empty();
                box_el.spawn((
                    Text::new(if focused {
                        format!("{display}|")
                    } else if is_empty {
                        "Click to type...".to_string()
                    } else {
                        display
                    }),
                    fonts.body(13.0),
                    TextLayout::new(Justify::Left, LineBreak::NoWrap),
                    TextColor(if is_empty && !focused {
                        theme::TEXT_MUTED
                    } else {
                        TEXT_IVORY_BRIGHT
                    }),
                ));
            });
        });
}

#[allow(deprecated)]
pub fn handle_modern_lobby_interactions(
    mut front: ResMut<Front>,
    mut lobby_state: ResMut<ModernLobbyState>,
    time: Res<Time>,
    q: Query<(&Interaction, &LobbyAction), Changed<Interaction>>,
) {
    let now = time.elapsed_secs_f64();
    for (interaction, action) in &q {
        if *interaction != Interaction::Pressed {
            continue;
        }
        match action {
            LobbyAction::SelectRow(idx) => {
                super::play_ui_sound(&mut front, super::UI_SFX_BUTTON);
                let double = lobby_state
                    .last_click
                    .is_some_and(|(prev, t)| prev == *idx && now - t < 0.45);
                let Front { lan, ui, .. } = &mut *front;
                lan.select_lobby_row(ui, *idx);
                if double {
                    lobby_state.last_click = None;
                    front.queued_commands.push("LobbyJoin".into());
                } else {
                    lobby_state.last_click = Some((*idx, now));
                }
            }
            LobbyAction::StepMaxPlayers(delta) => {
                super::play_ui_sound(&mut front, super::UI_SFX_DROPDOWN);
                step_max_players(&mut front.ui, *delta);
            }
            LobbyAction::ToggleObservers => {
                super::play_ui_sound(&mut front, super::UI_SFX_TOGGLE);
                toggle_allow_observers(&mut front.ui);
            }
            LobbyAction::FocusEditbox(path) => {
                super::play_ui_sound(&mut front, super::UI_SFX_BUTTON);
                front.ui.focus_editbox(path);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lobby_headers_cover_all_five_sort_columns() {
        assert_eq!(LOBBY_SORT_HEADERS.len(), 5);
        for (i, &(idx, label, _)) in LOBBY_SORT_HEADERS.iter().enumerate() {
            assert_eq!(idx, i);
            assert!(!label.is_empty());
        }
    }

    #[test]
    fn lobby_shares_exact_staging_architectural_constants() {
        assert_eq!(STAGING_COL_W, 34.0);
        assert_eq!(STAGING_CORNICE_CROWN_H + STAGING_CORNICE_FRIEZE_H + STAGING_CORNICE_DENTIL_H, 82.0);
        assert!(STAGING_RIGHT_WING_MIN_W >= 390.0);
    }

    #[test]
    fn dialog_button_order_places_primary_left_of_cancel() {
        assert_eq!(CREATE_DIALOG_BUTTON_ORDER, ["CREATE", "CANCEL"]);
        assert_eq!(JOIN_DIALOG_BUTTON_ORDER, ["JOIN", "CANCEL"]);
    }

    #[test]
    fn allow_observers_toggle_flips_selected_flag_via_with_widget() {
        use aa_ui::state::widget_flag as wf;
        use aa_ui::widget::{Widget, WidgetClass};

        let dir = std::env::temp_dir().join("openallies_lobby_observers_test");
        let _ = std::fs::create_dir_all(&dir);
        let tex = crate::ui::tex::UiTextures::new(&dir, aa_ui::fs::DataRoot::expanded(&dir));
        let mut front = Front::new(&dir, tex.prefetch.clone(), None);

        let mut dlg = Widget::new(WidgetClass::TopLevel, "CreateGameDialog", true);
        dlg.add_child(Widget::toggle_button("AllowObserversToggle", false, ""));
        aa_ui::screens::show(&mut front.ui, dlg);

        let is_on = |ui: &aa_ui::ui::Ui| {
            ui.widget("Root/CreateGameDialog/AllowObserversToggle")
                .is_some_and(|w| w.flags & wf::SELECTED != 0)
        };
        assert!(!is_on(&front.ui));
        assert!(toggle_allow_observers(&mut front.ui));
        assert!(is_on(&front.ui));
        assert!(toggle_allow_observers(&mut front.ui));
        assert!(!is_on(&front.ui));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn step_max_players_clamps_and_updates_listbox_selection() {
        use aa_ui::widget::{Widget, WidgetClass};

        let dir = std::env::temp_dir().join("openallies_lobby_maxplayers_test");
        let _ = std::fs::create_dir_all(&dir);
        let tex = crate::ui::tex::UiTextures::new(&dir, aa_ui::fs::DataRoot::expanded(&dir));
        let mut front = Front::new(&dir, tex.prefetch.clone(), None);

        let mut dlg = Widget::new(WidgetClass::TopLevel, "CreateGameDialog", true);
        dlg.add_child(Widget::composite(WidgetClass::DropDown, "MaxPlayersDropDown", false));
        aa_ui::screens::show(&mut front.ui, dlg);

        let dd = "Root/CreateGameDialog/MaxPlayersDropDown";
        let lb = format!("{dd}/Listbox");
        for n in 2..=4 {
            front.ui.listbox_add(&lb, &n.to_string(), &n.to_string());
        }
        front.ui.dropdown_select(dd, 1);
        assert_eq!(front.ui.listbox_selected(&lb), Some(1));

        assert_eq!(step_max_players(&mut front.ui, 1), Some(2));
        assert_eq!(front.ui.listbox_selected(&lb), Some(2));
        // Clamps at upper bound.
        assert_eq!(step_max_players(&mut front.ui, 1), Some(2));
        assert_eq!(front.ui.listbox_selected(&lb), Some(2));
        // Steps down and clamps at lower bound.
        assert_eq!(step_max_players(&mut front.ui, -5), Some(0));
        assert_eq!(front.ui.listbox_selected(&lb), Some(0));

        let _ = std::fs::remove_dir_all(&dir);
    }
}
