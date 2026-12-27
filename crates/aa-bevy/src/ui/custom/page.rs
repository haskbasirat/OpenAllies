//! What the page to set up a battle asks of the session beyond the original's
//! own screen: the battle's rules with their values, changed where they stand.
//! A change goes the way of the map windows, so a network battle's other
//! players get it as they get those.
use super::{Action, Custom, Source};
use crate::ui::gamedata::WorldRule;
use aa_ui::message_box::{MessageBoxRequest, SHARED};
use aa_ui::ui::Ui;

impl Custom {
    /// The rules a player may set for this battle, and their values: those the
    /// map's own window lists.
    pub fn open_rules(&self) -> Vec<(&WorldRule, &str)> {
        let (Some(s), Some(data)) = (&self.session, &self.data) else { return Vec::new() };
        let of_map: &[(String, String, bool)] = match &s.source {
            Source::Random { rmc, .. } => data.rmcs.iter().find(|r| r.ids.eq_ignore_ascii_case(rmc)).map_or(&[], |r| &r.rules),
            Source::Map(_) => &[],
            _ => return Vec::new(),
        };
        let mut open: Vec<(&WorldRule, &str)> = s
            .rules
            .iter()
            .filter_map(|v| {
                let rule = data.rules.iter().find(|r| r.ids.eq_ignore_ascii_case(&v.ids))?;
                let hidden = of_map.iter().any(|(ids, _, shown)| !shown && ids.eq_ignore_ascii_case(&rule.ids));
                (!rule.never_editable && !hidden).then_some((rule, v.value.as_str()))
            })
            .collect();
        const FIRST: [&str; 6] = ["resourcestockpiledefault", "startingexperience", "fogofwar", "difficultylevel", "sun", "cityvictoryratio"];
        open.sort_by_key(|(r, _)| FIRST.iter().position(|f| r.ids.eq_ignore_ascii_case(f)).unwrap_or(FIRST.len()));
        open
    }

    /// How many sides the random map's size is good for.
    pub fn good_for_sides(&self) -> Option<(i32, i32)> {
        let (Source::Random { rmc, size, .. }, data) = (&self.session.as_ref()?.source, self.data.as_ref()?) else { return None };
        let rmc = data.rmcs.iter().find(|r| r.ids.eq_ignore_ascii_case(rmc))?;
        rmc.sizes.iter().find(|s| (s.0, s.1) == *size).filter(|s| s.2 >= 0 && s.3 >= 0).map(|s| (s.2, s.3))
    }

    /// The name of a rule in plain words, from the name the game shows.
    pub fn rule_label(&self, ui: &Ui, shown: &str) -> String {
        let rule = self.data.as_ref().and_then(|d| d.rules.iter().find(|r| ui.strings.resolve(&r.name) == shown));
        rule.map_or_else(|| sentence(shown), |r| rule_name(ui, r))
    }

    /// The page's own commands.
    pub(super) fn page_command(&mut self, ui: &mut Ui, cmd: &str) -> Option<Action> {
        let (what, rest) = cmd.split_once(' ')?;
        let (ids, value) = rest.split_once(' ').unwrap_or((rest, ""));
        match what {
            "StagingSetRule" => {
                let value = self.open_rules().into_iter().find(|(r, _)| r.ids.eq_ignore_ascii_case(ids)).and_then(|(r, _)| fitting(r, value));
                match (value, self.session.as_mut().and_then(|s| s.rules.iter_mut().find(|r| r.ids.eq_ignore_ascii_case(ids)))) {
                    (Some(value), Some(rule)) if rule.value != value => {
                        rule.value = value;
                        self.net_dialog_choice = self.net_occupants.is_some();
                        if !self.net_dialog_choice {
                            self.refresh(ui);
                        }
                    }
                    (None, Some(_)) => {
                        let text = "That is not a number this rule can take.".to_string();
                        let ok = ui.strings.resolve("#button_ok");
                        ui.show_message_box(SHARED, MessageBoxRequest { text, buttons: vec![(ok, String::new())] });
                    }
                    _ => {}
                }
                Some(Action::None)
            }
            // a number of one's own
            "StagingAskRule" => {
                let (text, now, ids) = {
                    let (rule, now) = self.open_rules().into_iter().find(|(r, _)| r.ids.eq_ignore_ascii_case(ids))?;
                    let most = rule.editbox_max.map_or_else(String::new, |m| format!(", up to {}", m as i64));
                    (format!("{}{most}", rule_name(ui, rule)), number(now), rule.ids.clone())
                };
                let ok = ui.strings.resolve("#button_ok");
                let cancel = ui.strings.resolve("#button_cancel");
                let ask = MessageBoxRequest { text, buttons: vec![(ok, format!("StagingSetRule {ids} %s")), (cancel, String::new())] };
                ui.show_prompt_box(SHARED, ask, &now);
                Some(Action::None)
            }
            _ => None,
        }
    }
}

/// `value` as this rule takes it, none when it does not.
fn fitting(rule: &WorldRule, value: &str) -> Option<String> {
    let value = value.trim();
    match rule.kind.as_str() {
        "bool" => value.parse::<bool>().ok().map(|b| b.to_string()),
        "int" | "fixed" => {
            let v = value.parse::<f32>().ok().filter(|v| v.is_finite())?;
            let v = if rule.use_slider { v.clamp(rule.slider.0, rule.slider.1) } else { v.clamp(0.0, rule.editbox_max.unwrap_or(f32::MAX)) };
            Some(format!("{}", v.round()))
        }
        _ => rule.enum_values.iter().find(|(id, _)| id.eq_ignore_ascii_case(value)).map(|(id, _)| id.clone()),
    }
}

/// A number without what follows its point.
fn number(value: &str) -> String {
    value.trim().parse::<f32>().map_or_else(|_| value.to_string(), |v| format!("{v:.0}"))
}

/// Game names write every word with a capital; here only the first has one.
pub fn sentence(words: &str) -> String {
    let small = |w: &str| if w.chars().filter(|c| c.is_alphabetic()).count() > 1 && w.chars().all(|c| !c.is_lowercase()) { w.to_string() } else { w.to_lowercase() };
    words.split_whitespace().enumerate().map(|(i, w)| if i == 0 { w.to_string() } else { small(w) }).collect::<Vec<_>>().join(" ")
}

pub fn rule_name(ui: &Ui, rule: &WorldRule) -> String {
    match rule.ids.to_ascii_lowercase().as_str() {
        "resourcestockpiledefault" => "Starting money".into(),
        "startingexperience" => "Starting experience".into(),
        "difficultylevel" => "Difficulty".into(),
        "cityvictoryratio" => "Cities needed to win".into(),
        _ => sentence(&ui.strings.resolve(&rule.name)),
    }
}

/// A rule's value in words.
pub fn rule_words(ui: &Ui, rule: &WorldRule, value: &str) -> String {
    match rule.kind.as_str() {
        "bool" => if value.eq_ignore_ascii_case("true") { "On" } else { "Off" }.into(),
        "int" | "fixed" if rule.ids.eq_ignore_ascii_case("CityVictoryRatio") => match number(value).as_str() {
            "0" => "Off".into(),
            n => format!("{n}%"),
        },
        "int" | "fixed" => number(value),
        _ => {
            let name = rule.enum_values.iter().find(|(id, _)| id.eq_ignore_ascii_case(value)).map(|(_, n)| ui.strings.resolve(n));
            sentence(name.as_deref().unwrap_or(value))
        }
    }
}

/// The values to offer in a list, and whether a number of one's own may be
/// asked for besides.
pub fn rule_values(rule: &WorldRule, now: &str) -> (Vec<String>, bool) {
    match rule.kind.as_str() {
        "bool" => (vec!["true".into(), "false".into()], false),
        "int" | "fixed" if rule.use_slider => {
            let (from, to, step) = (rule.slider.0, rule.slider.1, rule.slider.2.max(1.0));
            let n = ((to - from) / step).floor().clamp(0.0, 100.0) as usize;
            ((0..=n).map(|i| format!("{:.0}", from + step * i as f32)).collect(), false)
        }
        "int" | "fixed" => {
            let most = rule.editbox_max.unwrap_or(99_999.0);
            let mut v: Vec<f32> = [0.0, 200.0, 500.0, 1000.0, 1500.0, 2000.0, 3000.0, 5000.0, 10_000.0, 20_000.0].into_iter().filter(|v| *v <= most).collect();
            if let Ok(now) = now.trim().parse::<f32>()
                && !v.contains(&now)
            {
                v.push(now);
                v.sort_by(f32::total_cmp);
            }
            (v.into_iter().map(|v| format!("{v:.0}")).collect(), true)
        }
        _ => (rule.enum_values.iter().map(|(id, _)| id.clone()).collect(), false),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use aa_ui::{fs::DataRoot, layout::Screen};

    #[test]
    fn a_rule_changes_on_the_page_and_keeps_the_sides() {
        let mut ui = Ui::new(DataRoot::workspace_default(), Screen { width: 1280, height: 720 });
        let mut custom = Custom::new(&DataRoot::reconstruction_dir());
        custom.show(&mut ui);
        let seats = custom.state.teams.clone();
        let value = |c: &Custom, ids: &str| c.open_rules().into_iter().find(|(r, _)| r.ids.eq_ignore_ascii_case(ids)).map(|(_, v)| v.to_string());
        assert_eq!(value(&custom, "ResourceStockpileDefault").map(|v| number(&v)).as_deref(), Some("500"));
        assert!(value(&custom, "Multiplayer").is_none(), "a rule nobody may edit is not offered");

        for (cmd, ids, want) in [
            ("StagingSetRule ResourceStockpileDefault 1500", "ResourceStockpileDefault", "1500"),
            ("StagingSetRule ResourceStockpileDefault 123456789", "ResourceStockpileDefault", "99999"),
            ("StagingSetRule FogOfWar full", "FogOfWar", "FULL"),
        ] {
            assert!(matches!(custom.command(&mut ui, cmd, "ModernUI"), Some(Action::None)));
            assert_eq!(value(&custom, ids).as_deref(), Some(want), "{cmd}");
        }
        assert!(ui.message_box.is_none());
        custom.command(&mut ui, "StagingSetRule ResourceStockpileDefault much", "ModernUI");
        assert_eq!(value(&custom, "ResourceStockpileDefault").as_deref(), Some("99999"));
        assert!(ui.message_box.is_some(), "a word is no amount");
        ui.close_message_box();
        assert_eq!(custom.state.teams, seats);
        assert!(!custom.net_dialog_choice, "a battle alone has nobody to tell");

        custom.command(&mut ui, "StagingAskRule StartingExperience", "ModernUI");
        assert_eq!(ui.message_box_command(0).as_deref(), Some("StagingSetRule StartingExperience 200"));
    }

    #[test]
    fn names_have_one_capital() {
        assert_eq!(sentence("Fog of War"), "Fog of war");
        assert_eq!(sentence("Time of Day"), "Time of day");
        assert_eq!(sentence("USA First"), "USA first");
    }
}
