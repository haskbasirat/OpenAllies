//! Native `DYNAMIC_THINGS`, `DYNAMIC_THINGS_INDEX`, and `IDMGR` placement
//! editing: moving, rotating, ground-snapping, deleting, and cloning placed
//! map objects with lossless round-tripping and undo/redo support.
use aa_mapworld::{Chunk, IdManagerState, Inventory};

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
    /// Byte offsets inside `raw` for `serialized_id`, `position_bits`, and `facing_bits`.
    id_offset: usize,
    pos_offset: usize,
    facing_offset: usize,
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
        }
    }

    fn encode_bytes(&self, override_z: Option<u32>) -> Vec<u8> {
        let mut bytes = self.raw.clone();
        bytes[self.id_offset..self.id_offset + 4]
            .copy_from_slice(&self.serialized_id.to_le_bytes());
        let mut pos = self.position_bits;
        if let Some(z) = override_z {
            pos[2] = z;
        }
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
}

/// Editable `DYNAMIC_THINGS` + `DYNAMIC_THINGS_INDEX` + `IDMGR` layer.
#[derive(Clone, Debug)]
pub struct ActorsLayer {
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
            let pos_offset = name_offset + 2 + p.thing.name_utf16.len() * 2 + 4;
            let facing_offset = pos_offset + 12;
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
                id_offset,
                pos_offset,
                facing_offset,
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
        };
        if prev == *state {
            return false;
        }
        r.position_bits = state.position_bits;
        r.facing_bits = state.facing_bits;
        r.deleted = state.deleted;
        *state = prev;
        true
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
        let next_ordinal = self
            .records
            .iter()
            .map(|r| r.ordinal)
            .chain(self.unsupported.iter().map(|(o, _)| *o))
            .max()
            .map_or(0, |m| m + 1);
        let new_record = PlacedRecord {
            ordinal: next_ordinal,
            thing_id: template.thing_id.clone(),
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
            id_offset: template.id_offset,
            pos_offset: template.pos_offset,
            facing_offset: template.facing_offset,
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
            },
        ))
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
            rows.push((r.ordinal, r.encode_bytes(override_z)));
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
