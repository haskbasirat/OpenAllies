//! Embedded states have consecutive IDs starting at one in a running game.
//! Keep their live values together. A restored Mind can arrive with arbitrary
//! IDs and must not allocate slots for a gap or change save order.
use crate::{State, StateId};
use serde::{Deserialize, Serialize, Serializer, ser::SerializeMap};
use std::collections::BTreeMap;

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(from = "BTreeMap<StateId, State>")]
pub struct StateTable {
    // Always exactly 1..=prefix.len(), independent of insertion order.
    prefix: Vec<(StateId, State)>,
    sparse: BTreeMap<StateId, State>,
}

impl StateTable {
    #[inline]
    pub fn get(&self, id: &StateId) -> Option<&State> {
        match self.prefix.get(id.0.wrapping_sub(1) as usize) {
            Some((_, state)) => Some(state),
            None => self.sparse.get(id),
        }
    }

    #[inline]
    pub fn get_mut(&mut self, id: &StateId) -> Option<&mut State> {
        match self.prefix.get_mut(id.0.wrapping_sub(1) as usize) {
            Some((_, state)) => Some(state),
            None => self.sparse.get_mut(id),
        }
    }

    pub fn contains_key(&self, id: &StateId) -> bool {
        self.get(id).is_some()
    }

    pub fn insert(&mut self, id: StateId, state: State) -> Option<State> {
        let slot = id.0.wrapping_sub(1) as usize;
        if let Some((_, old)) = self.prefix.get_mut(slot) {
            return Some(std::mem::replace(old, state));
        }
        if slot != self.prefix.len() || id.0 == 0 {
            return self.sparse.insert(id, state);
        }
        self.prefix.push((id, state));
        // Filling a gap can join a run that arrived out of order.
        while !self.sparse.is_empty() {
            let Some(next) = (self.prefix.len() as u32).checked_add(1) else {
                break;
            };
            let Some(entry) = self.sparse.remove_entry(&StateId(next)) else {
                break;
            };
            self.prefix.push(entry);
        }
        None
    }

    pub fn len(&self) -> usize {
        self.prefix.len() + self.sparse.len()
    }

    pub fn is_empty(&self) -> bool {
        self.prefix.is_empty() && self.sparse.is_empty()
    }

    pub fn iter(&self) -> impl DoubleEndedIterator<Item = (&StateId, &State)> {
        self.sparse
            .get_key_value(&StateId(0))
            .into_iter()
            .chain(self.prefix.iter().map(|(id, state)| (id, state)))
            .chain(self.sparse.range(StateId(1)..))
    }

    pub fn keys(&self) -> impl DoubleEndedIterator<Item = &StateId> {
        self.iter().map(|(id, _)| id)
    }

    pub fn values(&self) -> impl DoubleEndedIterator<Item = &State> {
        self.iter().map(|(_, state)| state)
    }
}

impl std::ops::Index<&StateId> for StateTable {
    type Output = State;
    fn index(&self, id: &StateId) -> &State {
        self.get(id).expect("no entry found for key")
    }
}

impl Extend<(StateId, State)> for StateTable {
    fn extend<T: IntoIterator<Item = (StateId, State)>>(&mut self, entries: T) {
        for (id, state) in entries {
            self.insert(id, state);
        }
    }
}

impl FromIterator<(StateId, State)> for StateTable {
    fn from_iter<T: IntoIterator<Item = (StateId, State)>>(entries: T) -> Self {
        let mut table = Self::default();
        table.extend(entries);
        table
    }
}

impl From<BTreeMap<StateId, State>> for StateTable {
    fn from(map: BTreeMap<StateId, State>) -> Self {
        map.into_iter().collect()
    }
}

impl IntoIterator for StateTable {
    type Item = (StateId, State);
    type IntoIter = std::iter::Chain<
        std::iter::Chain<std::option::IntoIter<Self::Item>, std::vec::IntoIter<Self::Item>>,
        std::collections::btree_map::IntoIter<StateId, State>,
    >;
    fn into_iter(mut self) -> Self::IntoIter {
        self.sparse
            .remove_entry(&StateId(0))
            .into_iter()
            .chain(self.prefix)
            .chain(self.sparse)
    }
}

impl Serialize for StateTable {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut map = serializer.serialize_map(Some(self.len()))?;
        for (id, state) in self.iter() {
            map.serialize_entry(id, state)?;
        }
        map.end()
    }
}

#[test]
fn live_states_and_checkpoint_bytes_match_ordered_map_across_gaps() {
    let mut table = StateTable::default();
    let mut original = BTreeMap::new();
    for raw in [u32::MAX, 3, 0, 1, 4, 2, 1, 4, 8, 0x8000_0001, 0] {
        let id = StateId(raw);
        let state = State {
            parent: crate::MindId(raw.reverse_bits()),
            discard_on_suspend: raw & 1 == 1,
            status: table.len() as u32,
        };
        assert_eq!(table.insert(id, state.clone()), original.insert(id, state));
        assert_eq!(table.len(), original.len());
        assert!(table.iter().eq(original.iter()));
        assert_eq!(table.keys().next_back(), original.keys().next_back());
        assert_eq!(table.values().next(), original.values().next());
        let bytes = serde_json::to_vec(&original).unwrap();
        assert_eq!(serde_json::to_vec(&table).unwrap(), bytes);
        let restored: StateTable = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(restored, table);
        assert!(restored.into_iter().eq(original.clone()));
    }
    assert_eq!(table.prefix.len(), 4);
    for id in [0, 1, 3, 8, u32::MAX].map(StateId) {
        table.get_mut(&id).unwrap().status = 2;
        assert_eq!(table[&id].status, 2);
    }
    assert!(table.get(&StateId(5)).is_none());
}
