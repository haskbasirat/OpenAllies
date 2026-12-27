//! Native `DYNAMIC_THINGS`, `DYNAMIC_THINGS_INDEX`, and `IDMGR` placement
//! editing: moving, rotating, ground-snapping, deleting, and cloning placed
//! map objects with lossless round-tripping and undo/redo support.
use crate::triggers::{
    AREA_THING_FLAGS, AreaInfo, AreaShape, AreaTail, CameraInfo, MapStringsLayer, NamedThingInfo,
    decode_camera_tail,
};
use aa_mapworld::{Chunk, IdManagerState, Inventory};

/// Override payload for an edited or newly created `GArea` (class 6) placement.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AreaPlacementOverride {
    pub thing_id: String,
    pub thing_name: String,
    pub tail: AreaTail,
}

/// Category of a placed record for editor filtering and icons.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlacementKind {
    StartLocation,
    Actor,
    DynamicDoodad,
    StaticObject,
}

/// One placed thing decoded from `DYNAMIC_THINGS`.
#[derive(Clone, Debug)]
pub struct PlacedRecord {
    pub ordinal: usize,
    pub thing_id: String,
    pub thing_name: String,
    pub class_code: u32,
    pub serialized_id: u32,
    pub owner_handle: Option<u32>,
    pub position_bits: [u32; 3],
    pub original_position_bits: [u32; 3],
    pub facing_bits: [u32; 3],
    pub original_facing_bits: [u32; 3],
    /// Original Z offset above original ground height (`orig_z - orig_ground`).
    pub ground_offset: f32,
    pub deleted: bool,
    pub is_new: bool,
    /// Optional edited `ThingState::name` override (used for trigger `mi_actor_named`).
    pub name_override: Option<String>,
    /// Optional edited/created `GArea` (class 6) payload override.
    pub area_override: Option<AreaPlacementOverride>,
    /// Byte offsets inside `raw` for `serialized_id`, `ThingState::name`, `position_bits`,
    /// `facing_bits`, `ObjectState`, and `opaque_tail`.
    id_offset: usize,
    name_offset: usize,
    name_end_offset: usize,
    pos_offset: usize,
    facing_offset: usize,
    object_offset: usize,
    opaque_tail_offset: usize,
    word_1c: u32,
    serialized_flags: u32,
    raw: Vec<u8>,
}

impl PlacedRecord {
    pub fn position(&self) -> [f32; 3] {
        self.position_bits.map(f32::from_bits)
    }

    pub fn facing(&self) -> [f32; 3] {
        self.facing_bits.map(f32::from_bits)
    }

    pub fn yaw(&self) -> f32 {
        let f = self.facing();
        if f[0] != 0.0 || f[1] != 0.0 {
            f[1].atan2(f[0])
        } else {
            -std::f32::consts::FRAC_PI_2
        }
    }

    pub fn kind(&self) -> PlacementKind {
        if self.thing_id.eq_ignore_ascii_case("start_loc") {
            PlacementKind::StartLocation
        } else if self.class_code == 3 {
            PlacementKind::Actor
        } else if self.class_code == 9 {
            PlacementKind::DynamicDoodad
        } else {
            PlacementKind::StaticObject
        }
    }

    pub fn is_area(&self) -> bool {
        self.class_code == 6
    }

    pub fn is_camera(&self) -> bool {
        self.class_code == 7
    }

    pub fn current_thing_id(&self) -> &str {
        self.area_override
            .as_ref()
            .map_or(self.thing_id.as_str(), |ov| ov.thing_id.as_str())
    }

    pub fn current_thing_name(&self) -> &str {
        if let Some(ov) = &self.area_override {
            ov.thing_name.as_str()
        } else if let Some(name) = &self.name_override {
            name.as_str()
        } else {
            self.thing_name.as_str()
        }
    }

    pub fn opaque_tail(&self) -> &[u8] {
        &self.raw[self.opaque_tail_offset..]
    }

    pub fn is_start_marker(&self) -> bool {
        self.thing_id.eq_ignore_ascii_case("start_loc")
            || self.thing_id.eq_ignore_ascii_case("placeholder_corpsunpacked")
    }

    /// Whether the user may safely delete this placement without breaking
    /// player starts, city block links, or scripted actors.
    pub fn can_delete(&self) -> bool {
        if self.is_new {
            return true;
        }
        if self.is_start_marker() {
            return false;
        }
        matches!(self.class_code, 2 | 9)
    }

    /// Whether this record can be safely cloned with a fresh `IDMGR` GTID
    /// (plain static `GObject` records hold no updatable slots or actor links).
    pub fn can_clone(&self) -> bool {
        self.class_code == 2 && !self.is_start_marker()
    }

    pub fn modified(&self) -> bool {
        if self.is_new {
            !self.deleted
        } else {
            self.deleted
                || self.position_bits != self.original_position_bits
                || self.facing_bits != self.original_facing_bits
                || self.name_override.is_some()
                || self.area_override.is_some()
        }
    }

    fn encode_bytes(&self, override_z: Option<u32>, world_version: u32) -> Vec<u8> {
        let mut pos = self.position_bits;
        if let Some(z) = override_z {
            pos[2] = z;
        }
        if let Some(ov) = &self.area_override {
            let mut out = Vec::with_capacity(self.raw.len().max(96));
            push_utf16_str(&mut out, &ov.thing_id);
            out.extend_from_slice(&self.class_code.to_le_bytes());
            out.extend_from_slice(&self.serialized_id.to_le_bytes());
            // ThingState v2
            out.extend_from_slice(&2u32.to_le_bytes());
            push_utf16_str(&mut out, &ov.thing_name);
            out.extend_from_slice(&self.word_1c.to_le_bytes());
            for w in pos {
                out.extend_from_slice(&w.to_le_bytes());
            }
            for w in self.facing_bits {
                out.extend_from_slice(&w.to_le_bytes());
            }
            out.extend_from_slice(&self.serialized_flags.to_le_bytes());
            // ObjectState (preserved from original record when available, else native v5 default)
            if self.object_offset < self.opaque_tail_offset
                && self.opaque_tail_offset <= self.raw.len()
            {
                out.extend_from_slice(&self.raw[self.object_offset..self.opaque_tail_offset]);
            } else {
                encode_default_object_state(&mut out);
            }
            out.extend_from_slice(&ov.tail.encode(world_version));
            return out;
        }
        if let Some(new_name) = &self.name_override {
            let mut out = Vec::with_capacity(self.raw.len() + new_name.len() * 2 + 4);
            out.extend_from_slice(&self.raw[..self.name_offset]);
            out[self.id_offset..self.id_offset + 4]
                .copy_from_slice(&self.serialized_id.to_le_bytes());
            push_utf16_str(&mut out, new_name);
            out.extend_from_slice(&self.raw[self.name_end_offset..self.pos_offset]);
            for w in pos {
                out.extend_from_slice(&w.to_le_bytes());
            }
            for w in self.facing_bits {
                out.extend_from_slice(&w.to_le_bytes());
            }
            out.extend_from_slice(&self.raw[self.facing_offset + 12..]);
            return out;
        }
        let mut bytes = self.raw.clone();
        bytes[self.id_offset..self.id_offset + 4]
            .copy_from_slice(&self.serialized_id.to_le_bytes());
        for (i, w) in pos.iter().enumerate() {
            let at = self.pos_offset + i * 4;
            bytes[at..at + 4].copy_from_slice(&w.to_le_bytes());
        }
        for (i, w) in self.facing_bits.iter().enumerate() {
            let at = self.facing_offset + i * 4;
            bytes[at..at + 4].copy_from_slice(&w.to_le_bytes());
        }
        bytes
    }
}

/// Snapshot of a single placement state for symmetric undo/redo.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlacementState {
    pub position_bits: [u32; 3],
    pub facing_bits: [u32; 3],
    pub deleted: bool,
    pub name_override: Option<String>,
    pub area_override: Option<AreaPlacementOverride>,
}

/// Editable `DYNAMIC_THINGS` + `DYNAMIC_THINGS_INDEX` + `IDMGR` layer.
#[derive(Clone, Debug)]
pub struct ActorsLayer {
    world_version: u32,
    data_header_word: u32,
    records: Vec<PlacedRecord>,
    unsupported: Vec<(usize, Vec<u8>)>,
    id_manager: IdManagerState,
    original_id_manager: IdManagerState,
    original_count: usize,
}

impl ActorsLayer {
    pub fn decode(
        data_chunk: &Chunk,
        index_chunk: &Chunk,
        idmgr_chunk: &Chunk,
        ground_at: impl Fn(f32, f32) -> f32,
    ) -> Result<Self, String> {
        Self::decode_with_version(data_chunk, index_chunk, idmgr_chunk, 28, ground_at)
    }

    pub fn decode_with_version(
        data_chunk: &Chunk,
        index_chunk: &Chunk,
        idmgr_chunk: &Chunk,
        world_version: u32,
        ground_at: impl Fn(f32, f32) -> f32,
    ) -> Result<Self, String> {
        let inventory =
            Inventory::from_chunks(data_chunk.clone(), index_chunk.clone()).map_err(|e| e.to_string())?;
        let id_manager = IdManagerState::decode(idmgr_chunk).map_err(|e| e.to_string())?;
        let mut records = Vec::with_capacity(inventory.placements.len());
        for p in &inventory.placements {
            let raw = data_chunk.bytes[p.source_span.offset..p.source_span.offset + p.source_span.length]
                .to_vec();
            let id_len = 2 + p.thing_id_utf16.len() * 2;
            let id_offset = id_len + 4;
            let name_offset = id_offset + 4 + 4;
            let name_end_offset = name_offset + 2 + p.thing.name_utf16.len() * 2;
            let pos_offset = name_end_offset + 4;
            let facing_offset = pos_offset + 12;
            let object_offset =
                facing_offset + 12 + 4 + if p.thing.version == 1 { 4 } else { 0 };
            let opaque_tail_offset = p
                .opaque_tail_span
                .offset
                .saturating_sub(p.source_span.offset)
                .min(raw.len());
            if facing_offset + 12 > raw.len() {
                return Err("Placement record header offsets exceed record length".into());
            }
            let read_vec3 = |off: usize| -> [u32; 3] {
                [
                    u32::from_le_bytes(raw[off..off + 4].try_into().unwrap()),
                    u32::from_le_bytes(raw[off + 4..off + 8].try_into().unwrap()),
                    u32::from_le_bytes(raw[off + 8..off + 12].try_into().unwrap()),
                ]
            };
            if read_vec3(pos_offset) != p.thing.position_bits
                || read_vec3(facing_offset) != p.thing.facing_bits
            {
                return Err("Placement record offset verification failed".into());
            }
            let pos = p.thing.position_bits.map(f32::from_bits);
            let ground = ground_at(pos[0], pos[1]);
            records.push(PlacedRecord {
                ordinal: p.record_ordinal,
                thing_id: String::from_utf16_lossy(&p.thing_id_utf16),
                thing_name: String::from_utf16_lossy(&p.thing.name_utf16),
                class_code: p.class_code,
                serialized_id: p.serialized_id,
                owner_handle: p.actor.as_ref().map(|a| a.owner_handle),
                position_bits: p.thing.position_bits,
                original_position_bits: p.thing.position_bits,
                facing_bits: p.thing.facing_bits,
                original_facing_bits: p.thing.facing_bits,
                ground_offset: pos[2] - ground,
                deleted: false,
                is_new: false,
                name_override: None,
                area_override: None,
                id_offset,
                name_offset,
                name_end_offset,
                pos_offset,
                facing_offset,
                object_offset,
                opaque_tail_offset,
                word_1c: p.thing.word_1c,
                serialized_flags: p.thing.serialized_flags,
                raw,
            });
        }
        let unsupported = inventory
            .unsupported
            .into_iter()
            .map(|u| (u.record_ordinal, u.raw))
            .collect();
        let original_count = records.len();
        Ok(Self {
            world_version,
            data_header_word: inventory.data_header_word,
            records,
            unsupported,
            original_id_manager: id_manager.clone(),
            id_manager,
            original_count,
        })
    }

    pub fn records(&self) -> &[PlacedRecord] {
        &self.records
    }

    pub fn get(&self, index: usize) -> Option<&PlacedRecord> {
        self.records.get(index)
    }

    pub fn state_of(&self, index: usize) -> Option<PlacementState> {
        let r = self.records.get(index)?;
        Some(PlacementState {
            position_bits: r.position_bits,
            facing_bits: r.facing_bits,
            deleted: r.deleted,
            name_override: r.name_override.clone(),
            area_override: r.area_override.clone(),
        })
    }

    /// Number of placements that currently differ from the original map.
    pub fn changes(&self) -> usize {
        self.records.iter().filter(|r| r.modified()).count()
    }

    pub fn has_structural_changes(&self) -> bool {
        self.records.iter().any(|r| {
            if r.is_new {
                !r.deleted
            } else {
                r.deleted
            }
        })
    }

    /// Find the paired `placeholder_corpsunpacked` for a `start_loc` (matching
    /// owner handle or original co-location within 0.5 m).
    pub fn paired_placeholder(&self, start_index: usize) -> Option<usize> {
        let start = self.records.get(start_index)?;
        if !start.thing_id.eq_ignore_ascii_case("start_loc") {
            return None;
        }
        let sp = start.original_position_bits.map(f32::from_bits);
        self.records.iter().enumerate().find_map(|(i, r)| {
            if i == start_index || r.deleted || !r.thing_id.eq_ignore_ascii_case("placeholder_corpsunpacked") {
                return None;
            }
            if start.owner_handle.is_some() && r.owner_handle == start.owner_handle {
                return Some(i);
            }
            let rp = r.original_position_bits.map(f32::from_bits);
            ((rp[0] - sp[0]).hypot(rp[1] - sp[1]) <= 0.5).then_some(i)
        })
    }

    /// Swap a placement's state (used for both edit application and undo/redo).
    pub fn swap_state(&mut self, index: usize, state: &mut PlacementState) -> bool {
        let Some(r) = self.records.get_mut(index) else {
            return false;
        };
        let prev = PlacementState {
            position_bits: r.position_bits,
            facing_bits: r.facing_bits,
            deleted: r.deleted,
            name_override: r.name_override.clone(),
            area_override: r.area_override.clone(),
        };
        if prev == *state {
            return false;
        }
        r.position_bits = state.position_bits;
        r.facing_bits = state.facing_bits;
        r.deleted = state.deleted;
        r.name_override = state.name_override.clone();
        r.area_override = state.area_override.clone();
        *state = prev;
        true
    }

    /// Assign or clear `ThingState::name` on a placed object/actor (used by triggers
    /// referencing named actors via `mi_actor_named`).
    pub fn rename_placement(
        &mut self,
        index: usize,
        new_name: &str,
    ) -> Result<Option<(usize, PlacementState)>, String> {
        let rec = self
            .records
            .get_mut(index)
            .ok_or_else(|| format!("Placement index {index} out of bounds"))?;
        if rec.deleted {
            return Err("Cannot rename a deleted placement".into());
        }
        let trimmed = new_name.trim();
        if rec.current_thing_name() == trimmed {
            return Ok(None);
        }
        let prev = PlacementState {
            position_bits: rec.position_bits,
            facing_bits: rec.facing_bits,
            deleted: rec.deleted,
            name_override: rec.name_override.clone(),
            area_override: rec.area_override.clone(),
        };
        if let Some(ov) = rec.area_override.as_mut() {
            ov.thing_name = trimmed.to_owned();
        } else if !rec.is_new && trimmed == rec.thing_name {
            rec.name_override = None;
        } else {
            rec.name_override = Some(trimmed.to_owned());
        }
        Ok(Some((index, prev)))
    }

    /// Move a placement (and its paired `placeholder_corpsunpacked` if it is a
    /// `start_loc`) to `(wx, wy, wz)`. Returns `(index, previous_state)` pairs.
    pub fn move_placement(
        &mut self,
        index: usize,
        wx: f32,
        wy: f32,
        ground_z: f32,
    ) -> Vec<(usize, PlacementState)> {
        let mut out = Vec::new();
        let Some(r) = self.records.get(index) else {
            return out;
        };
        if r.deleted {
            return out;
        }
        let paired = self.paired_placeholder(index);
        for target in std::iter::once(index).chain(paired) {
            let Some(rec) = self.records.get_mut(target) else {
                continue;
            };
            let prev = PlacementState {
                position_bits: rec.position_bits,
                facing_bits: rec.facing_bits,
                deleted: rec.deleted,
                name_override: rec.name_override.clone(),
                area_override: rec.area_override.clone(),
            };
            let next_pos = [
                wx.to_bits(),
                wy.to_bits(),
                (ground_z + rec.ground_offset).to_bits(),
            ];
            if rec.position_bits != next_pos {
                rec.position_bits = next_pos;
                out.push((target, prev));
            }
        }
        out
    }

    /// Rotate a placement to `yaw` radians around +Z (facing `[cos, sin, 0]`).
    pub fn rotate_placement(&mut self, index: usize, yaw: f32) -> Option<(usize, PlacementState)> {
        let rec = self.records.get_mut(index)?;
        if rec.deleted {
            return None;
        }
        let prev = PlacementState {
            position_bits: rec.position_bits,
            facing_bits: rec.facing_bits,
            deleted: rec.deleted,
            name_override: rec.name_override.clone(),
            area_override: rec.area_override.clone(),
        };
        let next_facing = [yaw.cos().to_bits(), yaw.sin().to_bits(), 0.0f32.to_bits()];
        if rec.facing_bits == next_facing {
            return None;
        }
        rec.facing_bits = next_facing;
        Some((index, prev))
    }

    /// Mark a deletable placement as deleted.
    pub fn delete_placement(&mut self, index: usize) -> Option<(usize, PlacementState)> {
        let rec = self.records.get_mut(index)?;
        if rec.deleted || !rec.can_delete() {
            return None;
        }
        let prev = PlacementState {
            position_bits: rec.position_bits,
            facing_bits: rec.facing_bits,
            deleted: rec.deleted,
            name_override: rec.name_override.clone(),
            area_override: rec.area_override.clone(),
        };
        rec.deleted = true;
        Some((index, prev))
    }

    /// Clone a `can_clone()` static object template at `(wx, wy, ground_z)`
    /// with a freshly allocated GTID from `IDMGR`. Returns `(new_index, prior_state)`
    /// where `prior_state.deleted == true` so undo hides the clone cleanly.
    pub fn clone_placement(
        &mut self,
        template_index: usize,
        wx: f32,
        wy: f32,
        ground_z: f32,
        yaw: f32,
    ) -> Result<(usize, PlacementState), String> {
        let template = self
            .records
            .get(template_index)
            .ok_or_else(|| "Unknown placement template".to_owned())?
            .clone();
        if !template.can_clone() {
            return Err("Only static prop objects can be cloned".into());
        }
        let slot = self.allocate_slot()?;
        let serialized_id = slot; // generation 0, slot in low 16 bits
        let pos_bits = [
            wx.to_bits(),
            wy.to_bits(),
            (ground_z + template.ground_offset).to_bits(),
        ];
        let facing_bits = [yaw.cos().to_bits(), yaw.sin().to_bits(), 0.0f32.to_bits()];
        let next_ordinal = self.next_ordinal();
        let new_record = PlacedRecord {
            ordinal: next_ordinal,
            thing_id: template.thing_id.clone(),
            thing_name: template.thing_name.clone(),
            class_code: template.class_code,
            serialized_id,
            owner_handle: None,
            position_bits: pos_bits,
            original_position_bits: pos_bits,
            facing_bits,
            original_facing_bits: facing_bits,
            ground_offset: template.ground_offset,
            deleted: false,
            is_new: true,
            name_override: None,
            area_override: None,
            id_offset: template.id_offset,
            name_offset: template.name_offset,
            name_end_offset: template.name_end_offset,
            pos_offset: template.pos_offset,
            facing_offset: template.facing_offset,
            object_offset: template.object_offset,
            opaque_tail_offset: template.opaque_tail_offset,
            word_1c: template.word_1c,
            serialized_flags: template.serialized_flags,
            raw: template.raw.clone(),
        };
        let idx = self.records.len();
        self.records.push(new_record);
        Ok((
            idx,
            PlacementState {
                position_bits: pos_bits,
                facing_bits,
                deleted: true,
                name_override: None,
                area_override: None,
            },
        ))
    }

    fn next_ordinal(&self) -> usize {
        self.records
            .iter()
            .map(|r| r.ordinal)
            .chain(self.unsupported.iter().map(|(o, _)| *o))
            .max()
            .map_or(0, |m| m + 1)
    }

    fn allocate_area_thing_name(&self) -> String {
        let mut n = 0usize;
        loop {
            let cand = format!("area_{n}");
            let used = self
                .records
                .iter()
                .any(|r| r.current_thing_name().eq_ignore_ascii_case(&cand));
            if !used {
                return cand;
            }
            n += 1;
        }
    }

    /// Decode the `AreaTail` of placement `index` if it is a `GArea` (class 6).
    pub fn area_tail(&self, index: usize) -> Result<AreaTail, String> {
        let rec = self
            .records
            .get(index)
            .ok_or_else(|| format!("Placement index {index} out of bounds"))?;
        if !rec.is_area() {
            return Err(format!("Placement {index} is not a Map Area (class 6)"));
        }
        if let Some(ov) = &rec.area_override {
            return Ok(ov.tail.clone());
        }
        AreaTail::decode(rec.opaque_tail(), self.world_version)
    }

    /// List all active named Map Areas (`GArea`, class 6).
    pub fn areas(&self, strings: Option<&MapStringsLayer>) -> Vec<AreaInfo> {
        let mut out = Vec::new();
        for (i, rec) in self.records.iter().enumerate() {
            if rec.deleted || !rec.is_area() {
                continue;
            }
            let Ok(tail) = self.area_tail(i) else {
                continue;
            };
            out.push(AreaInfo {
                placement_index: i,
                serialized_id: rec.serialized_id,
                thing_name: rec.current_thing_name().to_owned(),
                label: tail.resolved_label(strings),
                position: rec.position(),
                yaw: rec.yaw(),
                shape: AreaShape::from_shape68(tail.shape_words),
                updatable_id: tail.updatable_id,
            });
        }
        out
    }

    /// List all active Cameras (`GCamera`, class 7) for trigger `mi_camera` pickers.
    pub fn cameras(&self, strings: Option<&MapStringsLayer>) -> Vec<CameraInfo> {
        let mut out = Vec::new();
        for (i, rec) in self.records.iter().enumerate() {
            if rec.deleted || !rec.is_camera() {
                continue;
            }
            let Ok((label, zoom)) = decode_camera_tail(rec.opaque_tail(), strings) else {
                continue;
            };
            out.push(CameraInfo {
                placement_index: i,
                serialized_id: rec.serialized_id,
                thing_name: rec.thing_name.clone(),
                label,
                position: rec.position(),
                facing: rec.facing(),
                zoom,
            });
        }
        out
    }

    /// List all active placements with non-empty `ThingState::name`.
    pub fn named_things(&self) -> Vec<NamedThingInfo> {
        self.records
            .iter()
            .enumerate()
            .filter(|(_, r)| !r.deleted && !r.current_thing_name().is_empty())
            .map(|(i, r)| NamedThingInfo {
                placement_index: i,
                serialized_id: r.serialized_id,
                class_code: r.class_code,
                thing_id: r.current_thing_id().to_owned(),
                name: r.current_thing_name().to_owned(),
            })
            .collect()
    }

    /// Add a new named Map Area (`circle_area` or `box_area`, class 6) with a
    /// freshly allocated GTID from `IDMGR`.
    #[allow(clippy::too_many_arguments)]
    pub fn add_area(
        &mut self,
        label: &str,
        wx: f32,
        wy: f32,
        ground_z: f32,
        yaw: f32,
        shape: AreaShape,
        updatable_id: Option<i32>,
    ) -> Result<(usize, PlacementState), String> {
        let shape_words = shape.to_shape68()?;
        let slot = self.allocate_slot()?;
        let serialized_id = slot;
        let thing_id = shape.thing_id().to_owned();
        let thing_name = self.allocate_area_thing_name();
        let pos_bits = [wx.to_bits(), wy.to_bits(), ground_z.to_bits()];
        let facing_bits = [yaw.cos().to_bits(), yaw.sin().to_bits(), 0.0f32.to_bits()];
        let tail = AreaTail {
            updatable_version: (self.world_version >= 22).then_some(1),
            updatable_id: if self.world_version >= 22 {
                Some(updatable_id.unwrap_or(-1))
            } else {
                None
            },
            area_version: 2,
            label_utf16: label.encode_utf16().collect(),
            shape_words,
            entries: Vec::new(),
            trailing: Vec::new(),
        };
        let ov = AreaPlacementOverride {
            thing_id: thing_id.clone(),
            thing_name: thing_name.clone(),
            tail,
        };
        let next_ordinal = self.next_ordinal();
        let new_record = PlacedRecord {
            ordinal: next_ordinal,
            thing_id,
            thing_name,
            class_code: 6,
            serialized_id,
            owner_handle: None,
            position_bits: pos_bits,
            original_position_bits: pos_bits,
            facing_bits,
            original_facing_bits: facing_bits,
            ground_offset: 0.0,
            deleted: false,
            is_new: true,
            name_override: None,
            area_override: Some(ov.clone()),
            id_offset: 0,
            name_offset: 0,
            name_end_offset: 0,
            pos_offset: 0,
            facing_offset: 0,
            object_offset: 0,
            opaque_tail_offset: 0,
            word_1c: 0,
            serialized_flags: AREA_THING_FLAGS,
            raw: Vec::new(),
        };
        let idx = self.records.len();
        self.records.push(new_record);
        Ok((
            idx,
            PlacementState {
                position_bits: pos_bits,
                facing_bits,
                deleted: true,
                name_override: None,
                area_override: Some(ov),
            },
        ))
    }

    /// Resize or change the shape of a Map Area (`GArea`, class 6).
    pub fn resize_area(
        &mut self,
        index: usize,
        shape: AreaShape,
    ) -> Result<Option<(usize, PlacementState)>, String> {
        let shape_words = shape.to_shape68()?;
        let mut tail = self.area_tail(index)?;
        let rec = self
            .records
            .get_mut(index)
            .ok_or_else(|| format!("Placement index {index} out of bounds"))?;
        if rec.deleted {
            return Err("Cannot resize a deleted Map Area".into());
        }
        let new_thing_id = shape.thing_id().to_owned();
        if tail.shape_words == shape_words && rec.current_thing_id() == new_thing_id {
            return Ok(None);
        }
        let prev = PlacementState {
            position_bits: rec.position_bits,
            facing_bits: rec.facing_bits,
            deleted: rec.deleted,
            name_override: rec.name_override.clone(),
            area_override: rec.area_override.clone(),
        };
        tail.shape_words = shape_words;
        let thing_name = rec.current_thing_name().to_owned();
        let next_ov = AreaPlacementOverride {
            thing_id: new_thing_id,
            thing_name,
            tail,
        };
        rec.area_override = Some(next_ov);
        if !rec.is_new && rec.encode_bytes(None, self.world_version) == rec.raw {
            rec.area_override = None;
        }
        Ok(Some((index, prev)))
    }

    /// Rename the display label (and optionally internal thing name) of a Map Area.
    pub fn rename_area(
        &mut self,
        index: usize,
        new_label: &str,
        new_thing_name: Option<&str>,
    ) -> Result<Option<(usize, PlacementState)>, String> {
        let mut tail = self.area_tail(index)?;
        let rec = self
            .records
            .get_mut(index)
            .ok_or_else(|| format!("Placement index {index} out of bounds"))?;
        if rec.deleted {
            return Err("Cannot rename a deleted Map Area".into());
        }
        let new_label_utf16: Vec<u16> = new_label.encode_utf16().collect();
        let next_thing_name = new_thing_name
            .map(ToOwned::to_owned)
            .unwrap_or_else(|| rec.current_thing_name().to_owned());
        if tail.area_version >= 2
            && tail.label_utf16 == new_label_utf16
            && rec.current_thing_name() == next_thing_name
        {
            return Ok(None);
        }
        let prev = PlacementState {
            position_bits: rec.position_bits,
            facing_bits: rec.facing_bits,
            deleted: rec.deleted,
            name_override: rec.name_override.clone(),
            area_override: rec.area_override.clone(),
        };
        tail.area_version = 2;
        tail.label_utf16 = new_label_utf16;
        let thing_id = rec.current_thing_id().to_owned();
        rec.area_override = Some(AreaPlacementOverride {
            thing_id,
            thing_name: next_thing_name,
            tail,
        });
        if !rec.is_new && rec.encode_bytes(None, self.world_version) == rec.raw {
            rec.area_override = None;
        }
        Ok(Some((index, prev)))
    }

    /// Delete a Map Area (`GArea`, class 6), returning `(index, prior_state, updatable_id)`.
    pub fn delete_area(
        &mut self,
        index: usize,
    ) -> Result<Option<(usize, PlacementState, Option<i32>)>, String> {
        let tail = self.area_tail(index)?;
        let rec = self
            .records
            .get_mut(index)
            .ok_or_else(|| format!("Placement index {index} out of bounds"))?;
        if rec.deleted {
            return Ok(None);
        }
        let prev = PlacementState {
            position_bits: rec.position_bits,
            facing_bits: rec.facing_bits,
            deleted: rec.deleted,
            name_override: rec.name_override.clone(),
            area_override: rec.area_override.clone(),
        };
        rec.deleted = true;
        Ok(Some((index, prev, tail.updatable_id)))
    }

    fn allocate_slot(&mut self) -> Result<u32, String> {
        if self.id_manager.highest_slot == 0 {
            self.id_manager.serialized_generations.push(0);
            self.id_manager.highest_slot = 1;
        }
        if self.id_manager.highest_slot >= 65_535 {
            return Err("ID manager slot table is full".into());
        }
        let slot = self.id_manager.highest_slot;
        self.id_manager.serialized_generations.push(0);
        self.id_manager.highest_slot = slot + 1;
        self.id_manager.next_slot = self.id_manager.highest_slot.clamp(1, 65_535);
        Ok(slot)
    }

    /// Encode `DYNAMIC_THINGS`, `DYNAMIC_THINGS_INDEX`, and `IDMGR`.
    /// When `snap_ground` is provided, any surviving placement whose underlying
    /// ground elevation changed from `original_ground` gets its Z snapped cleanly.
    pub fn encode(
        &self,
        original_ground: impl Fn(f32, f32) -> f32,
        current_ground: impl Fn(f32, f32) -> f32,
        heights_changed: bool,
    ) -> (Vec<u8>, Vec<u8>, Vec<u8>) {
        let mut rows: Vec<(usize, Vec<u8>)> = Vec::with_capacity(self.records.len() + self.unsupported.len());
        let mut active_new_max_slot: Option<u32> = None;
        for r in &self.records {
            if r.deleted {
                continue;
            }
            if r.is_new {
                let slot = r.serialized_id & 0xFFFF;
                active_new_max_slot = Some(active_new_max_slot.map_or(slot, |m| m.max(slot)));
            }
            let override_z = if heights_changed {
                let pos = r.position();
                let og = original_ground(pos[0], pos[1]);
                let cg = current_ground(pos[0], pos[1]);
                if (cg - og).abs() > 1e-5 {
                    Some((cg + r.ground_offset).to_bits())
                } else {
                    None
                }
            } else {
                None
            };
            rows.push((r.ordinal, r.encode_bytes(override_z, self.world_version)));
        }
        for (ord, raw) in &self.unsupported {
            rows.push((*ord, raw.clone()));
        }
        rows.sort_by_key(|(ord, _)| *ord);

        let mut data = Vec::new();
        data.extend_from_slice(&0u32.to_le_bytes());
        data.extend_from_slice(&self.data_header_word.to_le_bytes());

        let mut index = Vec::with_capacity(8 + rows.len() * 4);
        index.extend_from_slice(&0u32.to_le_bytes());
        index.extend_from_slice(&(rows.len() as u32).to_le_bytes());
        for (_, bytes) in rows {
            index.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
            data.extend_from_slice(&bytes);
        }

        // Only expand IDMGR past its original high-water mark for active new clones.
        let idmgr = if let Some(max_slot) = active_new_max_slot {
            let highest = self.original_id_manager.highest_slot.max(max_slot + 1);
            let mut gens = self.id_manager.serialized_generations.clone();
            gens.truncate(highest as usize);
            while gens.len() < highest as usize {
                gens.push(0);
            }
            encode_idmgr(highest.clamp(1, 65_535), highest, &gens)
        } else {
            encode_idmgr(
                self.original_id_manager.next_slot,
                self.original_id_manager.highest_slot,
                &self.original_id_manager.serialized_generations,
            )
        };
        (data, index, idmgr)
    }

    pub fn original_count(&self) -> usize {
        self.original_count
    }

    /// Unique clonable static-object templates in the map, sorted by `thing_id`.
    pub fn clone_templates(&self) -> Vec<(usize, String)> {
        let mut seen = std::collections::BTreeMap::new();
        for (i, r) in self.records.iter().enumerate() {
            if !r.is_new && r.can_clone() {
                seen.entry(r.thing_id.clone()).or_insert(i);
            }
        }
        seen.into_iter().map(|(name, idx)| (idx, name)).collect()
    }
}

fn push_utf16_str(out: &mut Vec<u8>, s: &str) {
    let units: Vec<u16> = s.encode_utf16().collect();
    let len = units.len().min(u16::MAX as usize) as u16;
    out.extend_from_slice(&len.to_le_bytes());
    for u in &units[..len as usize] {
        out.extend_from_slice(&u.to_le_bytes());
    }
}

fn encode_default_object_state(out: &mut Vec<u8>) {
    out.extend_from_slice(&5u32.to_le_bytes()); // version 5
    out.extend_from_slice(&1.0f32.to_bits().to_le_bytes()); // scale
    out.extend_from_slice(&(-1i32 as u32).to_le_bytes()); // variant
    out.extend_from_slice(&0u32.to_le_bytes()); // associated_object_id
    out.extend_from_slice(&0u16.to_le_bytes()); // legacy_word
    out.extend_from_slice(&0u32.to_le_bytes()); // nested_count
}

fn encode_idmgr(next_slot: u32, highest_slot: u32, generations: &[u16]) -> Vec<u8> {
    let mut out = Vec::with_capacity(16 + generations.len() * 2);
    for w in [0u32, next_slot, highest_slot, 65_536u32] {
        out.extend_from_slice(&w.to_le_bytes());
    }
    for &g in generations {
        out.extend_from_slice(&g.to_le_bytes());
    }
    out
}
