//! Adapt a player's own archive to OpenAllies. Source files are never edited.
use crate::{Result, SetupError, SetupProgress, SetupStage, SourceInfo, badges, detect, ui_prefs};
use aa_formats::RwdArchive;
use aa_rules::{runtime, sources::FileIdentity};
use std::{
    fs::{self, File},
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
};

fn text(archive: &mut RwdArchive<File>, name: &str) -> Result<String> {
    let index = archive
        .find(name)?
        .ok_or_else(|| SetupError::InvalidSource(format!("Data.rwd is missing {name}")))?;
    if archive.entries()[index].size() > 2 << 20 {
        return Err(SetupError::InvalidSource(format!(
            "Unexpected size for {name}"
        )));
    }
    let mut bytes = Vec::new();
    archive.copy_entry(index, &mut bytes)?;
    // A byte-for-character mapping preserves legacy local encodings outside
    // the ASCII identifiers and values we actually replace.
    Ok(bytes.into_iter().map(char::from).collect())
}

fn set_value(input: &str, key: &str, value: &str) -> Result<String> {
    let mut output = String::new();
    let mut found = false;
    for line in input.split_inclusive('\n') {
        if let Some((lhs, rhs)) = line.split_once('=')
            && !lhs.trim_start().starts_with([';', '/'])
            && lhs
                .split_whitespace()
                .last()
                .is_some_and(|name| name.eq_ignore_ascii_case(key))
        {
            let rhs = rhs.trim_start_matches([' ', '\t']);
            let end = rhs.find([' ', '\t', '\r', '\n', ';']).unwrap_or(rhs.len());
            output.push_str(&line[..line.len() - rhs.len()]);
            output.push_str(value);
            output.push_str(&rhs[end..]);
            found = true;
        } else {
            output.push_str(line);
        }
    }
    if !found {
        return Err(SetupError::InvalidSource(format!(
            "Game rules are missing {key}"
        )));
    }
    Ok(output)
}

fn templates(mut data: String) -> Result<String> {
    let missing = || SetupError::InvalidSource("Missing random-map template in Data.rwd".into());
    let last_size = data.rfind("[MapSize]").ok_or_else(missing)?;
    let first_major = last_size
        + data[last_size..]
            .find("[Kingdom Template=RMCKingdomMajor]")
            .ok_or_else(missing)?;
    let team = first_major + data[first_major..].find("[Team]").ok_or_else(missing)?;
    let mut sides = String::new();
    for (i, color) in [
        "gray", "maroon", "lime", "purple", "sky", "orange", "gold", "aqua",
    ]
    .iter()
    .enumerate()
    {
        let n = i + 9;
        if !data.contains(&format!("IDS = side{n:02}")) {
            sides.push_str(&format!("[Kingdom Template=RMCKingdomMajor]\n{{\nIDS = side{n:02}\nname = \"Player {n}\"\ncolor = {color}\nteam = null\nplayable = true\nrequired = false\nSAI_default_ids = null\n}}\n\n"));
        }
    }
    data.insert_str(team, &sides);
    let mut maps = String::new();
    for (size, min, max) in [(768, 8, 12), (1024, 12, 16)] {
        if !data.contains(&format!("width = {size}")) {
            maps.push_str(&format!("[MapSize]\nwidth = {size}\nheight = {size}\nrecommended_kingdoms_min = {min}\nrecommended_kingdoms_max = {max}\n\n"));
        }
    }
    data.insert_str(first_major, &maps);
    Ok(data)
}

fn generate(archive: &mut RwdArchive<File>) -> Result<Vec<(String, Vec<u8>)>> {
    let mut files = badges::generate(archive)?;
    files.extend(ui_prefs::generate(archive)?);
    for path in [
        "Game/SVars_AA.tgi",
        "AVars.tgi",
        "AVars_version.tgi",
        "Special/Things/thing_start_location.tgi",
        "Game/connection_types.tgi",
        "Templates/template_rmc_aa.tgi",
    ] {
        let src = text(archive, path)?;
        let updated = match path {
            "Game/SVars_AA.tgi" => set_value(
                &set_value(&src, "KingdomsMax", "16")?,
                "EconomyLimitedResourceMax",
                "200",
            )?,
            "AVars.tgi" => set_value(&src, "MultiplayerMaxNumPlayers", "16")?,
            "AVars_version.tgi" => set_value(&src, "Version", runtime::CURRENT)?,
            "Special/Things/thing_start_location.tgi" => {
                set_value(&src, "building_limit_provided", "100")?
            }
            "Game/connection_types.tgi" => {
                let (slow, fast) = src.split_once("Broadband").ok_or_else(|| {
                    SetupError::InvalidSource("Missing broadband connection definition".into())
                })?;
                format!("{slow}Broadband{}", set_value(fast, "maxplayers", "16")?)
            }
            _ => templates(src)?,
        };
        files.push((path.to_owned(), updated.chars().map(|c| c as u8).collect()));
    }
    files.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(files)
}

pub(crate) fn prepare(
    info: &SourceInfo,
    target: &Path,
    progress: &impl Fn(SetupProgress),
    cancel: &AtomicBool,
) -> Result<(usize, usize)> {
    let mut archive = RwdArchive::open(&info.data_rwd)?;
    let generated = generate(&mut archive)?;
    let dir = target
        .join("reconstruction")
        .join(runtime::PREPARED)
        .join("game");
    let dest = dir.join("Data.rwd");
    let mut copied = 0;
    let total = generated.len() + 2;
    let step = |current| -> Result<()> {
        if cancel.load(Ordering::Relaxed) {
            return Err(SetupError::Cancelled);
        }
        progress(SetupProgress {
            stage: SetupStage::CopyingExpanded,
            current,
            total,
            message: "Preparing OpenAllies game data".into(),
        });
        Ok(())
    };
    step(0)?;
    let (size, sha256) = detect::sha256_file(&info.data_rwd)?;
    if !dest.is_file() || detect::sha256_file(&dest)? != (size, sha256.clone()) {
        detect::copy_file_atomic(&info.data_rwd, &dest)?;
        copied += 1;
    }
    let mut files = Vec::new();
    for (path, bytes) in generated {
        step(files.len() + 1)?;
        let file = FileIdentity {
            path: format!("Data/{path}"),
            size: bytes.len() as u64,
            sha256: detect::sha256_bytes(&bytes),
        };
        let dst = dir.join(&file.path);
        if fs::read(&dst).ok().as_ref() != Some(&bytes) {
            detect::write_bytes_atomic(&dst, &bytes)?;
            copied += 1;
        }
        files.push(file);
    }
    let prepared = runtime::PreparedFiles {
        format: runtime::PREPARED_FORMAT.into(),
        version: runtime::CURRENT.into(),
        archive: FileIdentity {
            path: "Data.rwd".into(),
            size,
            sha256,
        },
        files,
    };
    let bytes = serde_json::to_vec(&prepared).map_err(|e| SetupError::Format(e.to_string()))?;
    let path = runtime::prepared_path(target);
    step(total - 1)?;
    if fs::read(&path).ok().as_ref() != Some(&bytes) {
        detect::write_bytes_atomic(&path, &bytes)?;
        copied += 1;
    }
    step(total)?;
    Ok((copied, total - copied))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn version_changes_preserve_comments_spacing_and_line_endings() {
        for version in ["1.0.0.0", "1.0.5.0", "1.0.5.14", "1.0.5.16"] {
            let input = format!("; Version = test\r\nstring Version\t= {version} ; local\r\n");
            assert_eq!(
                set_value(&input, "version", runtime::CURRENT).unwrap(),
                "; Version = test\r\nstring Version\t= 1.0.5.16 ; local\r\n"
            );
        }
        assert!(set_value("OtherVersion = 1", "version", "2").is_err());
    }
}
