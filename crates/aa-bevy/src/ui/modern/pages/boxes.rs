//! What lies over a page or a battle: the pause menu, questions and messages.
use super::*;
use crate::ui::modern::lobby::editbox_is_focused;
use crate::ui::modern::look;
use crate::ui::modern::settings::SettingsTab;
use aa_ui::message_box::MessageBoxRequest;

fn paused(cx: &Cx) -> bool {
    // Its Save and Load boxes take its place until they are closed.
    cx.front.page == FrontPage::Game && cx.front.hud.as_ref().is_some_and(|h| h.menu_open()) && !cx.front.is_battle_files_open()
}

pub fn sig(cx: &Cx) -> Option<u64> {
    let mut h = DefaultHasher::new();
    ((cx.kit.window.x * 0.25) as u32, (cx.kit.window.y * 0.25) as u32).hash(&mut h);
    if let Some(m) = cx.front.message_box() {
        (&m.text, &m.buttons).hash(&mut h);
        if let Some(path) = cx.front.prompt_editbox_path() {
            (cx.front.ui.editbox_text(&path), editbox_is_focused(cx.front, &path)).hash(&mut h);
        }
        return Some(h.finish());
    }
    paused(cx).then(|| {
        cx.front.hud.as_ref().map(|x| x.pause_menu_state(&cx.front.ui)).hash(&mut h);
        cx.front.lan.active().hash(&mut h);
        h.finish()
    })
}

/// Which box it is, whatever is typed into it.
pub fn kind(cx: &Cx) -> u64 {
    let mut h = DefaultHasher::new();
    cx.front.message_box().map(|m| (&m.text, &m.buttons)).hash(&mut h);
    h.finish()
}

pub fn spawn(commands: &mut Commands, cx: &Cx) -> Option<Entity> {
    match cx.front.message_box() {
        Some(m) => Some(message(commands, cx, m)),
        None => paused(cx).then(|| pause(commands, cx)),
    }
}

/// What a question says in this look: a title that asks, a line that tells what
/// happens, and what its buttons do. The others keep the game's own words.
fn wording(cx: &Cx, m: &MessageBoxRequest) -> (String, String, Vec<String>) {
    let command = m.buttons.first().map(|b| b.1.as_str()).unwrap_or_default();
    let two = |t: &str, body: &str, yes: &str, no: &str| (t.to_string(), body.to_string(), vec![yes.to_string(), no.to_string()]);
    match command {
        "StagingExit" if m.buttons.len() == 2 && cx.front.lan.active() => two("Leave the room?", "The others go on without you.", "Leave", "Stay"),
        "StagingExit" if m.buttons.len() == 2 => two("Leave this battle?", "What you have set here is lost.", "Leave", "Stay"),
        "Quit" if m.buttons.len() == 2 => two("Quit OpenAllies?", "You go back to your desktop.", "Quit", "Stay"),
        // The battle's end: the other button goes on with it. (Leaving by the
        // pause menu asks with the same command, but its other button is empty.)
        "RequestFinished" if m.buttons.get(1).is_some_and(|b| !b.1.is_empty()) => {
            let end = if cx.front.campaign.in_mission() { "End the mission" } else { "End the battle" };
            if m.text == cx.front.ui.strings.resolve("#ui_mission_message_won") {
                two("Victory", "You have won. You can end it here, or keep playing.", end, "Keep playing")
            } else if m.text == cx.front.ui.strings.resolve("#ui_mission_message_lost") {
                two("Defeat", "You have lost. You can end it here, or stay and watch.", end, "Keep watching")
            } else {
                two("The battle is over", "You can end it here, or stay and watch.", end, "Keep watching")
            }
        }
        "RequestFinished" if m.buttons.len() == 2 && cx.front.page == FrontPage::Game => {
            if cx.front.campaign.in_mission() {
                two("Leave the mission?", "It ends here, and you see how it went.", "Leave", "Stay")
            } else {
                two("Leave the battle?", "It ends here, and you see the score.", "Leave", "Stay")
            }
        }
        // The long list of folders is in the log; what helps is said here.
        _ if m.text.contains("openallies-ids.txt") => (
            "Internet play is not set up here".into(),
            "This copy of the game has no online settings. Battles on your network work without them: choose LAN, or Join direct there.".into(),
            vec!["Ok".into()],
        ),
        _ => {
            let text = super::super::theme::strip_legacy_markup(&m.text);
            let buttons = m.buttons.iter().map(|b| super::super::theme::strip_legacy_markup(&b.0)).collect();
            // A short question stands as the title.
            match text.split_once('\n') {
                Some((first, rest)) if first.chars().count() <= 44 && !rest.trim().is_empty() => (first.trim().into(), rest.trim().into(), buttons),
                _ if text.chars().count() <= 34 => (text, String::new(), buttons),
                _ => (String::new(), text, buttons),
            }
        }
    }
}

fn message(commands: &mut Commands, cx: &Cx, m: &MessageBoxRequest) -> Entity {
    let k = cx.kit;
    let (title, body, buttons) = wording(cx, m);
    let prompt = cx.front.prompt_editbox_path();
    k.dialog(
        commands,
        130,
        ModernModalRoot,
        &title,
        600.0,
        |d| {
            if !body.is_empty() {
                d.spawn((Text::new(body), k.text(22.0), TextColor(super::super::kit::PROSE), Node { max_width: k.px(520.0), ..default() }));
            }
            if let Some(path) = &prompt {
                let words = cx.front.ui.editbox_text(path).unwrap_or_default();
                d.spawn(Node { height: k.px(18.0), ..default() });
                k.field(d, &words, "", editbox_is_focused(cx.front, path), Val::Percent(100.0), MenuAction::FocusEditbox(path.clone()));
            }
        },
        |b| {
            // The answer that does something stands at the right, on the strap.
            for (i, words) in buttons.iter().enumerate().skip(1) {
                k.words(b, words, 26.0, true, MenuAction::CloseMessageBoxIdx(i));
            }
            if let Some(words) = buttons.first() {
                let wide = (words.chars().count() as f32 * 15.0 + 70.0).max(160.0);
                k.strap_sized(b, words, wide, 56.0, 26.0, true, MenuAction::CloseMessageBoxIdx(0));
            }
        },
    )
}

fn pause(commands: &mut Commands, cx: &Cx) -> Entity {
    let k = cx.kit;
    let (files, connections, leave) = cx.front.hud.as_ref().map(|h| h.pause_menu_state(&cx.front.ui)).unwrap_or_default();
    let net = cx.front.lan.active();
    // Two words of the original's are clearer here; the rest are its own.
    let leave = match super::super::theme::strip_legacy_markup(&leave).as_str() {
        "Abort Mission" | "" if !cx.front.campaign.in_mission() => "Leave battle".to_string(),
        "Abort Mission" | "" => "Leave mission".to_string(),
        other => {
            let mut c = other.chars();
            c.next().map(|f| f.to_uppercase().collect::<String>() + &c.as_str().to_lowercase()).unwrap_or_default()
        }
    };
    let root = commands
        .spawn((
            Node { position_type: PositionType::Absolute, width: Val::Percent(100.0), height: Val::Percent(100.0), align_items: AlignItems::Center, justify_content: JustifyContent::Center, ..default() },
            BackgroundColor(look::shade(0.80)),
            GlobalZIndex(120),
            bevy::ui::FocusPolicy::Block,
            super::super::ModernUiBlocksWorld,
            ModernModalRoot,
        ))
        .id();
    let go = |c: &str| MenuAction::FrontCommand(c.into());
    commands.entity(root).with_children(|p| {
        p.spawn(Node { width: k.px(360.0), margin: UiRect::bottom(k.px(90.0)), ..k.column(0.0) }).with_children(|l| {
            let title = k.say(l, if net { "Battle" } else { "Paused" }, k.disp(30.0), look::DIM);
            l.commands().entity(title).entry::<Node>().and_modify(|mut n| n.margin.bottom = Val::Px(14.0));
            menu_item(&k, l, "Resume", 52.0, 72.0, false, None, go("ReturnToGame"));
            if files {
                menu_item(&k, l, "Save", 52.0, 72.0, false, None, go("GameSaveDialog"));
                menu_item(&k, l, "Load", 52.0, 72.0, false, None, go("GameLoadDialog"));
            }
            menu_item(&k, l, "Options", 52.0, 72.0, false, None, MenuAction::OpenSettings(SettingsTab::Gameplay));
            if connections {
                menu_item(&k, l, "Connections", 52.0, 72.0, false, None, go("DisplayConnectionStatus"));
            }
            menu_item(&k, l, &leave, 52.0, 72.0, false, None, go("RequestFinishedConfirm"));
            menu_item(&k, l, "Quit OpenAllies", 52.0, 72.0, false, None, go("QuitConfirm"));
        });
    });
    root
}
