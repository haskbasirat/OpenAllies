//! aa-mind's native Mind arena hosted for aa-play actors (core owner).
//!
//! A hosted Mind is the concrete Mind 0x4CF480 case 4 builds
//! (`aa_mind::construct`): its core (state stack, pending and current
//! commands) lives in `Minds::arena`, and its embedded states are bound to
//! arena ids. Its native memory is kept by Mind offset: the constructor's
//! words and bytes, then whatever the hosted Thinks write. An embedded
//! state's field +k is Mind offset + k. The Mind's Updatable (Mind+8)
//! schedules on queue 4 (`crate::scheduler::THINK`; 0x50AD80 cancels the
//! pending think, then adds one). Commands handed to a hosted Mind
//! (0x4D9B60) are kept in `Minds::commands` with their reference counts.
//!
//! The aircraft Mind (AAI.cpp, `crate::combat::air`) and the element Mind
//! (UAI.cpp, `crate::movement`) and the regiment Mind (CAI.cpp, `crate::movement`)
//! are hosted; a regiment's kill, rout and engage are still aa-play's own (combat).
use crate::world::ActorId;
use aa_mind::{Arena, MindId, StateId};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// The concrete Mind class of a hosted Mind.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum HostedKind {
    /// Vtable 0xA32710 (AAI.cpp).
    Aircraft,
    /// Vtable 0xA35810 (UAI.cpp): a ground element's Mind on update queue 4
    /// (`crate::movement`'s element module).
    Element,
    /// Vtable 0xA335A0 (CAI.cpp): a regiment's Mind on update queue 4
    /// (`crate::movement`'s regiment module). Keyed `ORGANIZATION_MIND | o`.
    Regiment,
}

/// One hosted Mind's binding and native memory.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Hosted {
    pub kind: HostedKind,
    /// Embedded state at each Mind offset.
    pub states: BTreeMap<u32, StateId>,
    /// Mind words and bytes by offset (absent fields read 0).
    pub words: BTreeMap<u32, u32>,
    pub bytes: BTreeMap<u32, u8>,
}

/// A command object (the 0x4D9E20 context a hosted Mind keeps).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct HostedCommand {
    /// The predefined actor command index (aa-rules PREDEFINED_ACTOR_COMMANDS;
    /// command+8 is that definition).
    pub command: u32,
    /// +0xC flags: 1 target actor, 4 point.
    pub flags: u32,
    /// +0x10 target GTID; +0x18 / +0x1C point (binary32).
    pub target: u32,
    pub point: [u32; 2],
    /// +0x20 / +0x24 auxiliary point (flag 8), +0x28 speed (flag 0x10).
    #[serde(default)]
    pub auxiliary: [u32; 2],
    #[serde(default)]
    pub speed: u32,
    /// +0x3C trailing (queued) byte.
    pub trailing: bool,
    /// +4 reference count.
    pub refs: u32,
}

/// State IDs are allocated consecutively starting at one. Keep the
/// ordered table as the save format and index its dense prefix directly
/// for the frequent top-of-stack checks. Sparse imported states never
/// trigger an allocation proportional to the largest key.
#[derive(Clone, Debug, Default, Serialize)]
#[serde(transparent)]
pub struct StateOwners {
    table: BTreeMap<StateId, (ActorId, u32)>,
    #[serde(skip)]
    prefix: Vec<(ActorId, u32)>,
}

impl<'de> Deserialize<'de> for StateOwners {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let table = BTreeMap::<StateId, (ActorId, u32)>::deserialize(deserializer)?;
        let mut prefix = Vec::new();
        for (&id, &owner) in table.range(StateId(1)..) {
            if id.0 as usize != prefix.len() + 1 {
                break;
            }
            prefix.push(owner);
        }
        Ok(Self { table, prefix })
    }
}

impl StateOwners {
    #[inline]
    pub fn get(&self, id: &StateId) -> Option<&(ActorId, u32)> {
        self.prefix.get(id.0.wrapping_sub(1) as usize).or_else(|| self.table.get(id))
    }

    pub fn insert(&mut self, id: StateId, value: (ActorId, u32)) -> Option<(ActorId, u32)> {
        let index = id.0.wrapping_sub(1) as usize;
        if index == self.prefix.len() {
            self.prefix.push(value);
        } else if let Some(entry) = self.prefix.get_mut(index) {
            *entry = value;
        }
        self.table.insert(id, value)
    }
}

impl std::ops::Deref for StateOwners {
    type Target = BTreeMap<StateId, (ActorId, u32)>;
    fn deref(&self) -> &Self::Target { &self.table }
}

impl std::ops::DerefMut for StateOwners {
    fn deref_mut(&mut self) -> &mut Self::Target {
        self.prefix.clear();
        &mut self.table
    }
}

#[test]
fn dense_state_index_keeps_sparse_and_replaced_states_and_save_order() {
    let mut owners = StateOwners::default();
    for id in [1, 2, 0, u32::MAX, 5, 3, 4, 2] {
        owners.insert(StateId(id), (id, id.wrapping_add(2)));
    }
    assert_eq!(owners.prefix.len(), 4);
    assert_eq!(owners.insert(StateId(2), (77, 88)), Some((2, 4)));
    let bytes = serde_json::to_vec(&owners).unwrap();
    assert_eq!(bytes, serde_json::to_vec(&owners.table).unwrap());
    let loaded: StateOwners = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(loaded.prefix.len(), 5);
    for (id, value) in owners.iter() {
        assert_eq!(loaded.get(id), Some(value));
        assert_eq!(owners.get(id), Some(value));
    }
    owners.remove(&StateId(2));
    assert_eq!(owners.get(&StateId(2)), None);
}

#[test]
fn restored_minds_read_live_actor_and_regiment_heads() {
    let mut minds = Minds::default();
    let actor = 7;
    let regiment = ORGANIZATION_MIND | actor;
    for (id, state, offset) in [(actor, StateId(1), 0x90), (regiment, StateId(2), 0x1cc)] {
        let mut core = aa_mind::Mind::base(id);
        core.stack.push_front(Some(state));
        minds.arena.minds.insert(mind_id(id), core);
        minds.owners.insert(state, (id, offset));
    }
    let saved = serde_json::to_vec(&minds).unwrap();
    let mut restored: Minds = serde_json::from_slice(&saved).unwrap();
    assert_eq!(serde_json::to_vec(&restored).unwrap(), saved);
    assert_eq!(restored.top_offset(actor), Some(0x90));
    assert_eq!(restored.top_offset(regiment), Some(0x1cc));
    restored.arena.mind_mut(mind_id(actor)).unwrap().stack.push_front(None);
    assert_eq!(restored.top_offset(actor), None);
    assert_eq!(restored.top_offset(regiment), Some(0x1cc));
    restored.arena.mind_mut(mind_id(actor)).unwrap().stack.pop_front();
    assert_eq!(restored.top_offset(actor), Some(0x90));
}

#[test]
fn hosted_actor_and_regiment_fields_keep_order_on_restore() {
    let actor = 11;
    let regiment = ORGANIZATION_MIND | actor;
    let mut minds = Minds::default();
    let mut ordered = BTreeMap::new();
    for (id, kind) in [(regiment, HostedKind::Regiment), (u32::MAX, HostedKind::Aircraft), (actor, HostedKind::Element)] {
        let hosted = Hosted {
            kind,
            states: [(0x90, StateId(id))].into(),
            words: [(0x108, id)].into(),
            bytes: [(0x144, 0)].into(),
        };
        minds.hosted.insert(id, hosted.clone());
        ordered.insert(id, hosted);
    }
    let bytes = serde_json::to_vec(&ordered).unwrap();
    assert_eq!(serde_json::to_vec(&minds.hosted).unwrap(), bytes);
    minds.hosted = serde_json::from_slice(&bytes).unwrap();
    minds.set_word(regiment, 0x108, 77);
    minds.set_byte(actor, 0x144, 1);
    assert_eq!(minds.word(regiment, 0x108), 77);
    assert_eq!(minds.word(actor, 0x108), actor);
    assert_eq!(minds.byte(actor, 0x144), 1);
    assert_eq!(minds.byte(regiment, 0x144), 0);
    assert_eq!(minds.state(u32::MAX, 0x90), Some(StateId(u32::MAX)));
    assert!(minds.is_hosted(actor, HostedKind::Element));
    assert!(minds.is_hosted(regiment, HostedKind::Regiment));
}

/// Every hosted Mind (`Books::minds`).
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Minds {
    pub arena: Arena,
    pub hosted: aa_mind::MindTable<ActorId, Hosted>,
    /// State id -> (actor, Mind offset).
    pub owners: StateOwners,
    pub next_state: u32,
    pub commands: BTreeMap<u32, HostedCommand>,
    pub next_command: u32,
    /// World service errors met by hosted Minds (kept for diagnostics, at
    /// most 64).
    pub notes: Vec<String>,
    /// [B3CE5C]: the aircraft Mind default (0x517D00) is running.
    #[serde(default)]
    pub resetting: bool,
}

/// The key of organization `o`'s Mind among the actors' (bit 31 is never an actor).
pub const ORGANIZATION_MIND: u32 = 0x8000_0000;

/// The arena id of `a`'s Mind.
pub fn mind_id(a: ActorId) -> MindId {
    MindId(a)
}

/// Mind +0x24 / +0x28 / +0x2C / +0x30: `Mind::words_24_30`.
pub fn core_word(offset: u32) -> Option<usize> {
    match offset {
        0x24 | 0x28 | 0x2c | 0x30 => Some(((offset - 0x24) / 4) as usize),
        _ => None,
    }
}

impl Minds {
    pub fn is_hosted(&self, a: ActorId, kind: HostedKind) -> bool {
        self.hosted.get(&a).is_some_and(|h| h.kind == kind)
    }
    /// Mind word at `offset`. +0x24..+0x30 live in the arena core
    /// (`Mind::words_24_30`, which the aa-mind Thinks read).
    pub fn word(&self, a: ActorId, offset: u32) -> u32 {
        if let Some(i) = core_word(offset) {
            return self.arena.minds.get(&mind_id(a)).map_or(0, |m| m.words_24_30[i]);
        }
        self.hosted.get(&a).and_then(|h| h.words.get(&offset)).copied().unwrap_or(0)
    }
    pub fn set_word(&mut self, a: ActorId, offset: u32, bits: u32) {
        if let Some(i) = core_word(offset) {
            if let Some(m) = self.arena.minds.get_mut(&mind_id(a)) {
                m.words_24_30[i] = bits;
            }
            return;
        }
        if let Some(h) = self.hosted.get_mut(&a) {
            h.words.insert(offset, bits);
        }
    }
    pub fn byte(&self, a: ActorId, offset: u32) -> u8 {
        self.hosted.get(&a).and_then(|h| h.bytes.get(&offset)).copied().unwrap_or(0)
    }
    pub fn set_byte(&mut self, a: ActorId, offset: u32, value: u8) {
        if let Some(h) = self.hosted.get_mut(&a) {
            h.bytes.insert(offset, value);
        }
    }
    /// The embedded state at Mind+`offset`.
    pub fn state(&self, a: ActorId, offset: u32) -> Option<StateId> {
        self.hosted.get(&a).and_then(|h| h.states.get(&offset)).copied()
    }
    /// The Mind and offset of a state.
    pub fn owner(&self, state: StateId) -> Option<(ActorId, u32)> {
        self.owners.get(&state).copied()
    }
    /// The offset of the state on top of `a`'s stack.
    #[inline]
    pub fn top_offset(&self, a: ActorId) -> Option<u32> {
        let top = self.arena.minds.get(&mind_id(a))?.stack.front().copied().flatten()?;
        self.owner(top).map(|(_, o)| o)
    }
    pub fn note(&mut self, what: impl std::fmt::Display) {
        if self.notes.len() < 64 {
            self.notes.push(what.to_string());
        }
    }

    /// Install a constructed Mind for `a` (0x4CF480 case 4).
    pub fn install(&mut self, a: ActorId, kind: HostedKind, built: aa_mind::construct::Constructed) -> Result<(), String> {
        let mut bindings = BTreeMap::new();
        for s in &built.states {
            self.next_state += 1;
            bindings.insert(s.offset, StateId(self.next_state));
        }
        let installed = built.install(mind_id(a), &bindings, &mut self.arena).map_err(|e| e.to_string())?;
        for (&offset, &id) in &installed.state_bindings {
            self.owners.insert(id, (a, offset));
        }
        self.hosted.insert(a, Hosted { kind, states: installed.state_bindings, words: installed.words, bytes: installed.bytes });
        Ok(())
    }

    /// `0x4CF480` case 4 followed by the Mind's Load (`0x536340`, `0x528C20`): the
    /// saved stores, stack and commands over the constructed Mind. Nothing is
    /// scheduled: the queue Load names the Mind's own Updatable.
    pub fn install_saved(&mut self, a: ActorId, kind: HostedKind, built: aa_mind::construct::Constructed, saved: &aa_mind::saved_load::Saved) -> Result<aa_mind::saved_load::Applied, String> {
        let mut bindings = BTreeMap::new();
        for s in &built.states {
            self.next_state += 1;
            bindings.insert(s.offset, StateId(self.next_state));
        }
        let mut installed = built.install(mind_id(a), &bindings, &mut self.arena).map_err(|e| e.to_string())?;
        let mut commands = aa_mind::saved_load::CommandBindings::default();
        if let Some(base) = saved.base() {
            for c in &base.commands {
                let id = self.saved_command(c)?;
                commands.pending.push(id);
            }
            if let Some(c) = &base.current_command {
                commands.current = Some(self.saved_command(c)?);
            }
        }
        let applied = match saved {
            aa_mind::saved_load::Saved::Regiment(regiment) => aa_mind::regiment_load::apply_stores(regiment, &mut installed, &mut self.arena, &commands),
            _ => aa_mind::saved_load::apply_with_commands(saved, &mut installed, &mut self.arena, &commands),
        }
        .map_err(|e| e.to_string())?;
        for (&offset, &id) in &installed.state_bindings {
            self.owners.insert(id, (a, offset));
        }
        self.hosted.insert(a, Hosted { kind, states: installed.state_bindings, words: installed.words, bytes: installed.bytes });
        Ok(applied)
    }

    /// A restored Mind whose stack holds a state this host does not run (`hosted`, by
    /// Mind offset) idles in `sleep` instead: a labelled rendition until those states
    /// are hosted (the regiments' and elements' kill, engage and the like of a campaign
    /// map, which `crate::combat` still holds). Returns whether it did.
    pub fn sleep_unless_hosted(&mut self, a: ActorId, hosted: &[u32], sleep: u32) -> bool {
        let Some(mind) = self.arena.minds.get(&mind_id(a)) else { return false };
        let foreign = mind.stack.iter().flatten().any(|s| self.owners.get(s).is_none_or(|&(_, offset)| !hosted.contains(&offset)));
        if !foreign {
            return false;
        }
        let states: Vec<StateId> = self.hosted.get(&a).map_or_else(Vec::new, |h| h.states.values().copied().collect());
        for s in states {
            if let Some(state) = self.arena.states.get_mut(&s) {
                state.status = 0;
            }
        }
        let sleep = self.state(a, sleep);
        if let Some(mind) = self.arena.minds.get_mut(&mind_id(a)) {
            mind.stack.clear();
            mind.stack.push_front(sleep);
        }
        if let Some(state) = sleep.and_then(|s| self.arena.states.get_mut(&s)) {
            state.status = 2;
        }
        true
    }

    /// A live command for a saved one (`0x4D9C80`, `0x4DACE0`). The definition's IDS
    /// names the predefined actor command.
    fn saved_command(&mut self, c: &aa_mind::saved_command::Command) -> Result<u32, String> {
        let name = c.definition.as_deref().map(String::from_utf16_lossy).unwrap_or_default();
        let name = name.trim_end_matches('\0');
        let command = aa_rules::native::actor_command::PREDEFINED_ACTOR_COMMANDS
            .iter()
            .position(|d| d.id.eq_ignore_ascii_case(name))
            .ok_or_else(|| format!("saved command {name:?} is no predefined actor command"))? as u32;
        self.next_command += 1;
        let id = self.next_command;
        self.commands.insert(
            id,
            HostedCommand {
                command,
                flags: c.flags,
                target: c.word10,
                point: c.position_bits,
                auxiliary: c.auxiliary_bits,
                speed: c.scalar_bits,
                trailing: c.trailing != 0,
                refs: 1,
            },
        );
        Ok(id)
    }

    /// A command object for `command` (0x4D9E20 + the target / point).
    pub fn new_command(&mut self, command: u32, target: Option<u32>, point: Option<[u32; 2]>) -> u32 {
        self.next_command += 1;
        let id = self.next_command;
        let mut flags = 0;
        if target.is_some() {
            flags |= 1;
        }
        if point.is_some() {
            flags |= 4;
        }
        self.commands.insert(id, HostedCommand { command, flags, target: target.unwrap_or(0), point: point.unwrap_or([0; 2]), auxiliary: [0; 2], speed: 0, trailing: false, refs: 0 });
        id
    }
}
