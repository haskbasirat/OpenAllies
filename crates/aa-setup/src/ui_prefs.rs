//! Stock setup preferences. Keep the player's language, encodings and control
//! definitions, overriding only the parts used by OpenAllies.
use crate::{Result, SetupError};
use aa_formats::RwdArchive;
use std::fs::File;

const OPTIONS: &str = "UI/Shared/options_dialog.tgi";
const FULLSCREEN_STRINGS: &str = r#"[Text language = default]
{
    ids = Localization/strings_fullscreen.tgi
    name = "@Localization/strings_fullscreen.tgi"
    openallies_fullscreen_label = "Fullscreen"
    openallies_fullscreen_tooltip = "Use the selected resolution in fullscreen mode."
}
"#;
const CADENCE: &str = "[Vars]\n{\n    int NetworkBroadcastUseMoreBandwidthThreshold = 0\n}\n";
const DISPLAY: &str = "[Vars]
{
    flag ResolutionWindowed = true
    flag ResolutionCoopFullscreenMode = false
    int ResolutionX = 1024
    int ResolutionY = 768
    flag RendererMultithreaded = true
}
";

fn read(archive: &mut RwdArchive<File>, path: &str) -> Result<Vec<u8>> {
    let index = archive
        .find(path)?
        .ok_or_else(|| SetupError::InvalidSource(format!("Missing {path} in Data.rwd")))?;
    if archive.entries()[index].size() > 1024 * 1024 {
        return Err(SetupError::InvalidSource(format!("Oversized preferences file {path}")));
    }
    let mut bytes = Vec::new();
    archive.copy_entry(index, &mut bytes)?;
    Ok(bytes)
}

// Only the battle action and formation contexts yield WASD to the camera.
fn camera_key(line: &[u8]) -> Option<usize> {
    let mut fields = line.split(u8::is_ascii_whitespace).filter(|s| !s.is_empty());
    let (command, key, target) = (fields.next()?, fields.next()?, fields.next()?);
    if !command.eq_ignore_ascii_case(b"map") || key.len() != 1 || !b"wasd".contains(&key[0].to_ascii_lowercase()) {
        return None;
    }
    let target = std::str::from_utf8(target).ok()?;
    let battle = target == "game|action|verify"
        || target.starts_with("game|action|verify|")
        || (target.starts_with("ActionButtonsButton_") && target.ends_with("|action"))
        || ((target.starts_with("CompanyFormationButtons_") || target.starts_with("GroupFormationButtons_"))
            && target.ends_with("|formation"));
    let after_map = &line.trim_ascii_start()[command.len()..];
    battle.then(|| line.len() - after_map.trim_ascii_start().len())
}

fn hotkeys(input: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(input.len());
    for line in input.split_inclusive(|&b| b == b'\n') {
        if let Some(start) = camera_key(line) {
            out.extend_from_slice(&line[..start]);
            out.extend_from_slice(b"alt-");
            out.extend_from_slice(&line[start..]);
        } else {
            out.extend_from_slice(line);
        }
    }
    out
}

fn fonts(input: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(input.len());
    for line in input.split_inclusive(|&b| b == b'\n') {
        let setting = line.split(|&b| b == b';').next().unwrap_or_default().trim_ascii_end();
        if let Some(prefix) = setting.strip_suffix(b"GulimChe")
            && prefix
                .trim_ascii_end()
                .strip_suffix(b"=")
                .is_some_and(|k| k.trim_ascii() == b"font")
        {
            out.extend_from_slice(prefix);
            out.extend_from_slice(b"Malgun Gothic");
            out.extend_from_slice(&line[setting.len()..]);
        } else {
            out.extend_from_slice(line);
        }
    }
    out
}

fn fullscreen(mut input: Vec<u8>) -> Result<Vec<u8>> {
    // Place the extra checkbox after the resolution controls. The widget
    // references the same stock templates and texture paths as its neighbours.
    let mut offset = 0;
    let mut insertion = None;
    for line in input.split_inclusive(|&b| b == b'\n') {
        let heading = line.trim_ascii();
        if heading.starts_with(b"[ToggleFullscreen ") {
            return Err(SetupError::InvalidSource(format!(
                "Duplicate fullscreen option in {OPTIONS}"
            )));
        }
        if heading.starts_with(b"[DropDownGraphicsPreset ") && insertion.replace(offset).is_some() {
            return Err(SetupError::InvalidSource(format!(
                "Duplicate graphics presets in {OPTIONS}"
            )));
        }
        offset += line.len();
    }
    let at = insertion.ok_or_else(|| SetupError::InvalidSource(format!("Missing graphics presets in {OPTIONS}")))?;
    let widget = r##"			[ToggleFullscreen Template=ToggleButtonWidget]
			{
				tooltip = "#openallies_fullscreen_tooltip"
				[View Template=GroupVE]
				{
					L = 30
					T = 242
					R = +264
					B = +30
					[Child Template=DecalVETiledHorizontal]
					T = 3
					alpha_blending = true
					center_texture = /UI/%s/Menus/Options/SilverBlackLabelCenter.PNG
					ends_texture = /UI/%s/Menus/Options/SilverBlackLabelEnds.PNG
					[Child Template=SwitchSharedToggleButtonGroupVE]
					{
						L = 0
						T = 2
						R = +47
						B = +26
					}
					[Child Template=OptionsCheckboxSharedMediumLeftLabelVE]
					{
						L = 50
						T = 7
						R = +200
						B = +23
						text = "#openallies_fullscreen_label"
					}
				}
			}

"##;
    let newline = if input[..at].ends_with(b"\r\n") { "\r\n" } else { "\n" };
    input.splice(at..at, widget.replace('\n', newline).bytes());
    Ok(input)
}

pub(crate) fn generate(archive: &mut RwdArchive<File>) -> Result<Vec<(String, Vec<u8>)>> {
    let mut files = vec![
        ("AVars_ClientCadence.tgi".into(), CADENCE.as_bytes().to_vec()),
        ("UVars_Restored.tgi".into(), DISPLAY.as_bytes().to_vec()),
    ];
    // Retail patches and language packs may use a different options screen.
    // In that case the original widget tree is still usable unchanged.
    if archive.find(OPTIONS)?.is_some()
        && let Ok(screen) = fullscreen(read(archive, OPTIONS)?)
    {
        files.push((OPTIONS.into(), screen));
        files.push(("Localization/strings_fullscreen.tgi".into(), FULLSCREEN_STRINGS.as_bytes().to_vec()));
    }
    for layout in ["standard", "visual", "visual_dvorak"] {
        let path = format!("Localization/Hotkeys/Actions/hotkeys_{layout}_aa.txt");
        if archive.find(&path)?.is_none() { continue; }
        let bytes = hotkeys(&read(archive, &path)?);
        files.push((path, bytes));
    }
    for size in ["large", "medium", "metagame", "small", "tiny"] {
        let path = format!("Fonts/font_{size}.tgi");
        if archive.find(&path)?.is_none() { continue; }
        let bytes = fonts(&read(archive, &path)?);
        files.push((path, bytes));
    }
    Ok(files)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_unmodified_battle_wasd_keys_move() {
        let stock = b"map w GroupFormationButtons_1|formation\r\nmap a game|action|verify|1 \xe9\n\
                      map s ActionButtonsButton_5|action\nmap d dialog|defaults\nmap alt-a game|action|verify";
        let expected = b"map alt-w GroupFormationButtons_1|formation\r\nmap alt-a game|action|verify|1 \xe9\n\
                         map alt-s ActionButtonsButton_5|action\nmap d dialog|defaults\nmap alt-a game|action|verify";
        assert_eq!(hotkeys(stock), expected);
        assert_eq!(hotkeys(expected), expected);
    }

    #[test]
    fn font_substitution_preserves_comments_and_alternate_families() {
        let before = b"\tfont = GulimChe \t; \xe9\r\nfont = Arial\nbackup_font = GulimChe\n; font = GulimChe";
        let after = b"\tfont = Malgun Gothic \t; \xe9\r\nfont = Arial\nbackup_font = GulimChe\n; font = GulimChe";
        assert_eq!(fonts(before), after);
    }

    #[test]
    fn fullscreen_inserts_once_and_retains_localized_bytes() {
        let header = b"; \xf1\r\n";
        let anchor = b"\t[DropDownGraphicsPreset Template=Test]\r\n";
        let updated = fullscreen([header.as_slice(), anchor].concat()).unwrap();
        assert!(updated.starts_with(header));
        assert!(updated.ends_with(anchor));
        let widget = std::str::from_utf8(&updated[header.len()..]).unwrap();
        assert!(widget.contains("[ToggleFullscreen Template=ToggleButtonWidget]\r\n"));
        for key in ["openallies_fullscreen_label", "openallies_fullscreen_tooltip"] {
            assert!(widget.contains(key) && FULLSCREEN_STRINGS.contains(key));
        }
        assert!(fullscreen(updated).is_err());
        assert!(fullscreen(Vec::new()).is_err());
    }
}
