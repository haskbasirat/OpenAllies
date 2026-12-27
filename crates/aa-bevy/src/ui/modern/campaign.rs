//! What a click on a mission does. The pages themselves are drawn in
//! `pages/campaign.rs` and `pages/credits.rs`.

use super::art::RemasterArt;
use super::menus::ModernMenuRoot;
use super::theme::{ModernArt, ModernFonts};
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

/// Only named by `menus`, which no longer draws these pages.
pub fn spawn_campaign_screen(
    commands: &mut Commands,
    _fonts: &ModernFonts,
    _art: &RemasterArt,
    _modern_art: &ModernArt,
    _images: &Assets<Image>,
    _front: &Front,
    _globe_tex: Option<Handle<Image>>,
) -> (Entity, Option<Entity>) {
    (commands.spawn((Node::default(), ModernMenuRoot)).id(), None)
}

/// Only named by `menus`, which no longer draws this page.
pub fn spawn_credits_screen(commands: &mut Commands, _fonts: &ModernFonts, _art: &RemasterArt, _images: &Assets<Image>, _front: &Front) -> Entity {
    commands.spawn((Node::default(), ModernMenuRoot)).id()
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
