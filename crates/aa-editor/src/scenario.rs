//! Scenario-level metadata (`MAP_HEADER`), lighting (`SUN` chunk codec &
//! presets), and pre-save validation checks across start locations, named map
//! areas, and triggers.
use crate::{
    actors::ActorsLayer,
    terrain::VariationInfo,
    triggers::{AreaInfo, AreaShape, CameraInfo, ElementSection, MapStringsLayer, TriggersLayer, TypedParamValue},
};
use aa_mapworld::header::MapHeader;
use std::collections::{HashMap, HashSet};

/// Authentic time-of-day lighting presets for the `.RMP` `SUN` chunk.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SunPreset {
    Day,
    Dawn,
    Dusk,
    Night,
}

impl SunPreset {
    pub fn next(self) -> Self {
        match self {
            Self::Day => Self::Dawn,
            Self::Dawn => Self::Dusk,
            Self::Dusk => Self::Night,
            Self::Night => Self::Day,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Day => "Day",
            Self::Dawn => "Dawn",
            Self::Dusk => "Dusk",
            Self::Night => "Night",
        }
    }

    /// `(direction, [diffuse, ambient, specular], dimmer)` in native map space.
    pub fn values(self) -> ([f32; 3], [[f32; 3]; 3], f32) {
        match self {
            Self::Day => (
                [-0.45, 0.35, -0.82],
                [[0.96, 0.94, 0.88], [0.46, 0.48, 0.52], [0.85, 0.84, 0.80]],
                1.0,
            ),
            Self::Dawn => (
                [0.72, 0.30, -0.62],
                [[0.95, 0.72, 0.54], [0.42, 0.38, 0.46], [0.78, 0.62, 0.50]],
                0.92,
            ),
            Self::Dusk => (
                [-0.75, 0.28, -0.60],
                [[0.92, 0.58, 0.38], [0.36, 0.32, 0.42], [0.74, 0.52, 0.38]],
                0.88,
            ),
            Self::Night => (
                [-0.35, 0.25, -0.90],
                [[0.22, 0.28, 0.44], [0.14, 0.17, 0.26], [0.24, 0.30, 0.45]],
                0.78,
            ),
        }
    }
}

/// Snapshot of editable `SUN` chunk state for symmetric Undo/Redo.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SunSnapshot {
    pub direction_bits: [u32; 3],
    pub current_bits: [[u32; 3]; 3],
    pub target_bits: [[u32; 3]; 3],
    pub color_duration_bits: u32,
    pub current_dimmer_bits: u32,
}

/// Lossless codec & editor for the `.RMP` `SUN` chunk (`GWorld+4C`).
#[derive(Clone, Debug)]
pub struct SunState {
    version: u32,
    updatable: u32,
    updatable_id: Option<u32>,
    original: SunSnapshot,
    current: SunSnapshot,
    tail: Vec<u8>,
}

impl SunState {
    pub fn decode(bytes: &[u8]) -> Result<Self, String> {
        let mut at = 0usize;
        let mut word = || -> Result<u32, String> {
            let slice = bytes
                .get(at..at + 4)
                .ok_or_else(|| format!("SUN chunk truncated at byte {at}"))?;
            at += 4;
            Ok(u32::from_le_bytes(slice.try_into().unwrap()))
        };
        let version = word()?;
        let updatable = word()?;
        if version > 2 || updatable > 1 {
            return Err(format!("Unsupported SUN chunk version={version} updatable={updatable}"));
        }
        let updatable_id = if updatable >= 1 { Some(word()?) } else { None };
        let direction_bits = [word()?, word()?, word()?];
        let mut triple = || -> Result<[u32; 3], String> { Ok([word()?, word()?, word()?]) };
        let current_bits = [triple()?, triple()?, triple()?];
        let target_bits = [triple()?, triple()?, triple()?];
        let color_duration_bits = word()?;
        let current_dimmer_bits = word()?;
        let tail = bytes[at..].to_vec();
        let snap = SunSnapshot {
            direction_bits,
            current_bits,
            target_bits,
            color_duration_bits,
            current_dimmer_bits,
        };
        Ok(Self {
            version,
            updatable,
            updatable_id,
            original: snap,
            current: snap,
            tail,
        })
    }

    pub fn encode(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(112 + self.tail.len());
        out.extend_from_slice(&self.version.to_le_bytes());
        out.extend_from_slice(&self.updatable.to_le_bytes());
        if let Some(uid) = self.updatable_id {
            out.extend_from_slice(&uid.to_le_bytes());
        }
        for w in self.current.direction_bits {
            out.extend_from_slice(&w.to_le_bytes());
        }
        for t in self.current.current_bits {
            for w in t {
                out.extend_from_slice(&w.to_le_bytes());
            }
        }
        for t in self.current.target_bits {
            for w in t {
                out.extend_from_slice(&w.to_le_bytes());
            }
        }
        out.extend_from_slice(&self.current.color_duration_bits.to_le_bytes());
        out.extend_from_slice(&self.current.current_dimmer_bits.to_le_bytes());
        out.extend_from_slice(&self.tail);
        out
    }

    pub fn is_dirty(&self) -> bool {
        self.current != self.original
    }

    pub fn snapshot(&self) -> SunSnapshot {
        self.current
    }

    pub fn swap_snapshot(&mut self, other: &mut SunSnapshot) {
        std::mem::swap(&mut self.current, other);
    }

    pub fn direction(&self) -> [f32; 3] {
        self.current.direction_bits.map(f32::from_bits)
    }

    pub fn diffuse(&self) -> [f32; 3] {
        self.active_colors()[0]
    }

    pub fn ambient(&self) -> [f32; 3] {
        self.active_colors()[1]
    }

    pub fn dimmer(&self) -> f32 {
        f32::from_bits(self.current.current_dimmer_bits)
    }

    fn active_colors(&self) -> [[f32; 3]; 3] {
        let dur = f32::from_bits(self.current.color_duration_bits);
        let src = if dur > 0.0 {
            self.current.current_bits
        } else {
            self.current.target_bits
        };
        [
            src[0].map(f32::from_bits),
            src[1].map(f32::from_bits),
            src[2].map(f32::from_bits),
        ]
    }

    /// Approximate time-of-day preset matching the current sun colors.
    pub fn preset_guess(&self) -> SunPreset {
        let d = self.diffuse();
        let luma = 0.299 * d[0] + 0.587 * d[1] + 0.114 * d[2];
        if luma < 0.45 {
            SunPreset::Night
        } else if d[0] - d[2] > 0.30 {
            if self.direction()[0] >= 0.0 {
                SunPreset::Dawn
            } else {
                SunPreset::Dusk
            }
        } else {
            SunPreset::Day
        }
    }

    pub fn apply_preset(&mut self, preset: SunPreset) -> Option<SunSnapshot> {
        let (dir, colors, dimmer) = preset.values();
        self.set_lighting(dir, colors, dimmer)
    }

    pub fn set_lighting(
        &mut self,
        direction: [f32; 3],
        colors: [[f32; 3]; 3],
        dimmer: f32,
    ) -> Option<SunSnapshot> {
        let len = (direction[0] * direction[0]
            + direction[1] * direction[1]
            + direction[2] * direction[2])
            .sqrt();
        let dir = if len > 1e-4 {
            [direction[0] / len, direction[1] / len, direction[2] / len]
        } else {
            [-0.45, 0.35, -0.82]
        };
        let clamp3 = |c: [f32; 3]| {
            [
                c[0].clamp(0.0, 2.0).to_bits(),
                c[1].clamp(0.0, 2.0).to_bits(),
                c[2].clamp(0.0, 2.0).to_bits(),
            ]
        };
        let color_bits = [clamp3(colors[0]), clamp3(colors[1]), clamp3(colors[2])];
        let next = SunSnapshot {
            direction_bits: dir.map(f32::to_bits),
            current_bits: color_bits,
            target_bits: color_bits,
            color_duration_bits: 0.0f32.to_bits(),
            current_dimmer_bits: dimmer.clamp(0.1, 2.0).to_bits(),
        };
        if next == self.current {
            return None;
        }
        let prev = self.current;
        self.current = next;
        Some(prev)
    }

    pub fn mix_fingerprint(&self, h: &mut u64) {
        let mix = |h: &mut u64, v: u64| {
            *h ^= v;
            *h = h.wrapping_mul(1099511628211);
        };
        for w in self.current.direction_bits {
            mix(h, u64::from(w));
        }
        for t in self.current.current_bits.into_iter().chain(self.current.target_bits) {
            for w in t {
                mix(h, u64::from(w));
            }
        }
        mix(h, u64::from(self.current.color_duration_bits));
        mix(h, u64::from(self.current.current_dimmer_bits));
    }
}

/// High-level scenario properties decoded from `MAP_HEADER` (+ `MAPSTRINGS`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MapHeaderSummary {
    pub name_key: String,
    pub description_key: String,
    pub biome: String,
    pub weather: String,
    pub game_type: String,
    pub world_extents: [f32; 2],
    pub rng_seed: u32,
    pub team_count: usize,
    pub kingdom_count: usize,
}

impl MapHeaderSummary {
    pub fn from_header(header: &MapHeader) -> Self {
        Self {
            name_key: String::from_utf16_lossy(&header.name_key),
            description_key: String::from_utf16_lossy(&header.description_key),
            biome: String::from_utf16_lossy(&header.creator.biome),
            weather: String::from_utf16_lossy(&header.creator.weather),
            game_type: String::from_utf16_lossy(&header.rules.game_type),
            world_extents: header.creator.world_extents_bits.map(f32::from_bits),
            rng_seed: header.creator.rng_seed,
            team_count: header.parameters.teams.len(),
            kingdom_count: header.parameters.kingdoms.len(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ValidationSeverity {
    Error,
    Warning,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ValidationIssue {
    pub severity: ValidationSeverity,
    pub category: &'static str,
    pub message: String,
}

/// Result of running [`crate::terrain::Document::validate`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ScenarioValidation {
    pub issues: Vec<ValidationIssue>,
}

impl ScenarioValidation {
    pub fn errors(&self) -> impl Iterator<Item = &ValidationIssue> {
        self.issues
            .iter()
            .filter(|i| i.severity == ValidationSeverity::Error)
    }

    pub fn warnings(&self) -> impl Iterator<Item = &ValidationIssue> {
        self.issues
            .iter()
            .filter(|i| i.severity == ValidationSeverity::Warning)
    }

    pub fn error_count(&self) -> usize {
        self.errors().count()
    }

    pub fn warning_count(&self) -> usize {
        self.warnings().count()
    }

    pub fn is_valid(&self) -> bool {
        self.error_count() == 0
    }

    pub fn summary(&self) -> String {
        let e = self.error_count();
        let w = self.warning_count();
        if e == 0 && w == 0 {
            "Scenario valid (0 errors, 0 warnings).".into()
        } else if e == 0 {
            format!("Scenario valid ({w} warning{}).", if w == 1 { "" } else { "s" })
        } else {
            format!(
                "{e} error{}, {w} warning{}.",
                if e == 1 { "" } else { "s" },
                if w == 1 { "" } else { "s" }
            )
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn validate_scenario(
    width: usize,
    height: usize,
    tile_size: f32,
    world_extents: [f32; 2],
    cells: &[u16],
    variation_info: &[VariationInfo],
    actors: Option<&ActorsLayer>,
    areas: &[AreaInfo],
    cameras: &[CameraInfo],
    triggers: &TriggersLayer,
) -> ScenarioValidation {
    let mut issues = Vec::new();
    let mut push = |severity: ValidationSeverity, category: &'static str, message: String| {
        issues.push(ValidationIssue {
            severity,
            category,
            message,
        });
    };

    // 1. Start locations: count, bounds, passable dry land, spacing.
    let mut starts: Vec<(usize, [f32; 3])> = Vec::new();
    let mut active_actor_ids = HashSet::new();
    if let Some(layer) = actors {
        for (idx, r) in layer.records().iter().enumerate() {
            if r.deleted {
                continue;
            }
            active_actor_ids.insert(r.serialized_id);
            if r.thing_id.eq_ignore_ascii_case("start_loc") {
                starts.push((idx, r.position()));
            }
        }
    }
    if starts.is_empty() {
        push(
            ValidationSeverity::Error,
            "start_loc",
            "Scenario has no player start locations (start_loc).".into(),
        );
    } else if starts.len() < 2 {
        push(
            ValidationSeverity::Warning,
            "start_loc",
            "Only 1 start location placed (skirmish requires at least 2).".into(),
        );
    }
    for (n, &(_, p)) in starts.iter().enumerate() {
        if !p[0].is_finite()
            || !p[1].is_finite()
            || p[0] < 0.0
            || p[1] < 0.0
            || p[0] >= world_extents[0]
            || p[1] >= world_extents[1]
        {
            push(
                ValidationSeverity::Error,
                "start_loc",
                format!("Start location #{} at ({:.1}, {:.1}) is outside map bounds.", n + 1, p[0], p[1]),
            );
            continue;
        }
        let tx = ((p[0] / tile_size.max(1.0)).floor() as usize).min(width.saturating_sub(1));
        let ty = ((p[1] / tile_size.max(1.0)).floor() as usize).min(height.saturating_sub(1));
        if let Some(&var) = cells.get(ty * width + tx)
            && let Some(info) = variation_info.get(var as usize)
            && (info.is_water() || !info.land)
        {
            push(
                ValidationSeverity::Error,
                "start_loc",
                format!(
                    "Start location #{} at ({:.0}, {:.0}) sits on water or impassable terrain.",
                    n + 1,
                    p[0],
                    p[1]
                ),
            );
        }
    }
    for i in 0..starts.len() {
        for j in (i + 1)..starts.len() {
            let d = (starts[i].1[0] - starts[j].1[0]).hypot(starts[i].1[1] - starts[j].1[1]);
            if d < 24.0 {
                push(
                    ValidationSeverity::Warning,
                    "start_loc",
                    format!(
                        "Start locations #{} and #{} are very close ({d:.1} m apart).",
                        i + 1,
                        j + 1
                    ),
                );
            }
        }
    }

    // 2. Named Map Areas (`GArea`).
    let mut area_ids = HashSet::new();
    let mut label_counts: HashMap<String, usize> = HashMap::new();
    for a in areas {
        area_ids.insert(a.serialized_id);
        let trimmed = a.label.trim();
        if trimmed.is_empty() {
            push(
                ValidationSeverity::Warning,
                "area",
                format!("Map area GTID {} has an empty label.", a.serialized_id),
            );
        } else {
            *label_counts.entry(trimmed.to_ascii_lowercase()).or_default() += 1;
        }
        if !a.position[0].is_finite() || !a.position[1].is_finite() {
            push(
                ValidationSeverity::Error,
                "area",
                format!("Map area \"{}\" has non-finite coordinates.", a.label),
            );
        }
        match a.shape {
            AreaShape::Circle { radius } if !radius.is_finite() || radius <= 0.0 => {
                push(
                    ValidationSeverity::Error,
                    "area",
                    format!("Circle area \"{}\" has invalid radius {radius}.", a.label),
                );
            }
            AreaShape::Box { width: w, height: h }
                if !w.is_finite() || !h.is_finite() || w <= 0.0 || h <= 0.0 =>
            {
                push(
                    ValidationSeverity::Error,
                    "area",
                    format!("Box area \"{}\" has invalid size {w}x{h}.", a.label),
                );
            }
            _ => {}
        }
    }
    for (lbl, cnt) in label_counts {
        if cnt > 1 {
            push(
                ValidationSeverity::Warning,
                "area",
                format!("Duplicate area label \"{lbl}\" ({cnt} areas share this name)."),
            );
        }
    }

    // 3. Triggers & MAPSTRINGS referential integrity.
    let camera_ids: HashSet<u32> = cameras.iter().map(|c| c.serialized_id).collect();
    let trigger_ids: HashSet<u32> = triggers.triggers().iter().map(|t| t.id).collect();
    let strings: &MapStringsLayer = triggers.map_strings();
    for (ti, trig) in triggers.triggers().iter().enumerate() {
        let tname = {
            let n = trig.name();
            if n.is_empty() { format!("Trigger #{}", ti + 1) } else { n }
        };
        if trig.actions.is_empty() {
            push(
                ValidationSeverity::Warning,
                "trigger",
                format!("Trigger \"{tname}\" has no effects/actions."),
            );
        }
        for section in [ElementSection::Events, ElementSection::Conditions, ElementSection::Actions] {
            for (ei, elem) in trig.elements(section).iter().enumerate() {
                if !elem.is_valid() {
                    push(
                        ValidationSeverity::Error,
                        "trigger",
                        format!(
                            "Trigger \"{tname}\" has invalid {section:?} element #{} (opcode {}).",
                            ei + 1,
                            elem.opcode
                        ),
                    );
                }
                for param in &elem.parameters {
                    match param.as_typed() {
                        Some(TypedParamValue::Area(id)) if id != 0 && !area_ids.contains(&id) => {
                            push(
                                ValidationSeverity::Error,
                                "trigger",
                                format!("Trigger \"{tname}\" references missing map area GTID {id}."),
                            );
                        }
                        Some(TypedParamValue::Camera(id)) if id != 0 && !camera_ids.contains(&id) => {
                            push(
                                ValidationSeverity::Error,
                                "trigger",
                                format!("Trigger \"{tname}\" references missing camera GTID {id}."),
                            );
                        }
                        Some(TypedParamValue::ActorId(id)) if id != 0 && !active_actor_ids.contains(&id) => {
                            push(
                                ValidationSeverity::Error,
                                "trigger",
                                format!("Trigger \"{tname}\" references missing actor GTID {id}."),
                            );
                        }
                        Some(TypedParamValue::Trigger(id)) if id != 0 && !trigger_ids.contains(&id) => {
                            push(
                                ValidationSeverity::Error,
                                "trigger",
                                format!("Trigger \"{tname}\" references missing trigger ID {id}."),
                            );
                        }
                        Some(TypedParamValue::LocalizedKey(key))
                            if key.to_ascii_lowercase().starts_with("map_string_")
                                && strings.get(&key).is_none() =>
                        {
                            push(
                                ValidationSeverity::Warning,
                                "trigger",
                                format!("Trigger \"{tname}\" references missing map string \"{key}\"."),
                            );
                        }
                        _ => {}
                    }
                }
            }
        }
    }

    ScenarioValidation { issues }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sun_state_codec_preserves_bytes_and_applies_presets_symmetrically() {
        let mut raw = Vec::new();
        raw.extend_from_slice(&2u32.to_le_bytes()); // version
        raw.extend_from_slice(&1u32.to_le_bytes()); // updatable
        raw.extend_from_slice(&77u32.to_le_bytes()); // updatable_id
        for f in [
            -0.45f32, 0.35, -0.82,
            0.9, 0.9, 0.85, 0.45, 0.45, 0.5, 0.8, 0.8, 0.8,
            0.9, 0.9, 0.85, 0.45, 0.45, 0.5, 0.8, 0.8, 0.8,
            0.0, 1.0,
        ] {
            raw.extend_from_slice(&f.to_bits().to_le_bytes());
        }
        raw.extend_from_slice(&[0xAA, 0xBB, 0xCC, 0xDD]); // preserved trailing bytes

        let mut sun = SunState::decode(&raw).expect("decode SUN");
        assert!(!sun.is_dirty());
        assert_eq!(sun.encode(), raw);
        assert_eq!(sun.preset_guess(), SunPreset::Day);

        let mut snap = sun.apply_preset(SunPreset::Night).expect("apply Night");
        assert!(sun.is_dirty());
        assert_eq!(sun.preset_guess(), SunPreset::Night);
        let night_bytes = sun.encode();
        assert_ne!(night_bytes, raw);
        let reloaded = SunState::decode(&night_bytes).expect("re-decode Night");
        assert_eq!(reloaded.preset_guess(), SunPreset::Night);
        assert!(reloaded.diffuse()[0] < 0.3);

        // Undo back to exact original bytes.
        sun.swap_snapshot(&mut snap);
        assert!(!sun.is_dirty());
        assert_eq!(sun.encode(), raw);
    }

    #[test]
    fn scenario_validation_detects_bad_starts_dangling_refs_and_passes_clean_maps() {
        use crate::triggers::{ElementSection, TriggersLayer, TypedParamValue};

        let variations = [VariationInfo::land(), VariationInfo::water(false, 0.2, 3.0)];
        let cells = [0u16, 1, 0, 0];
        let mut triggers = TriggersLayer::decode(None, None, "English").unwrap();
        let ti = triggers.add_trigger("WatchArea", "");
        let ei = triggers.add_element(ti, ElementSection::Events, 5).unwrap();
        triggers
            .set_parameter(ti, ElementSection::Events, ei, 1, &TypedParamValue::Area(999))
            .unwrap();
        let ai = triggers.add_element(ti, ElementSection::Actions, 36).unwrap();
        triggers
            .set_parameter(
                ti,
                ElementSection::Actions,
                ai,
                0,
                &TypedParamValue::LocalizedKey("map_string_missing".into()),
            )
            .unwrap();

        let area = AreaInfo {
            placement_index: 0,
            serialized_id: 42,
            thing_name: "area_0".into(),
            label: "Alpha".into(),
            position: [4.0, 4.0, 0.0],
            yaw: 0.0,
            shape: AreaShape::Circle { radius: 8.0 },
            updatable_id: Some(1),
        };

        // Missing start_loc + dangling area GTID 999 -> errors; missing map_string -> warning.
        let bad = validate_scenario(2, 2, 4.0, [8.0, 8.0], &cells, &variations, None, &[area.clone()], &[], &triggers);
        assert!(!bad.is_valid());
        assert!(bad.errors().any(|e| e.category == "start_loc"));
        assert!(bad.errors().any(|e| e.message.contains("missing map area GTID 999")));
        assert!(bad.warnings().any(|w| w.message.contains("map_string_missing")));

        // Fix dangling area ref & add missing map string -> only start_loc error remains.
        triggers
            .set_parameter(ti, ElementSection::Events, ei, 1, &TypedParamValue::Area(42))
            .unwrap();
        triggers.set_map_string("map_string_missing", "Fixed!").unwrap();
        let partial = validate_scenario(2, 2, 4.0, [8.0, 8.0], &cells, &variations, None, &[area], &[], &triggers);
        assert_eq!(partial.error_count(), 1);
        assert_eq!(partial.warning_count(), 0);
        assert_eq!(partial.errors().next().unwrap().category, "start_loc");
    }
}
