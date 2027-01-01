//! Runtime lookup by actor or regiment number. The ordered index remains the
//! source of iteration and save order, independent of insertion and removal.
use super::{Mind, MindId};
use serde::{Deserialize, Serialize, Serializer};
use std::collections::BTreeMap;

// Only the core's MindId and the host's raw actor ID can index the slots.
pub trait MindKey: Copy + Ord {
    fn raw(self) -> u32;
}
impl MindKey for MindId {
    fn raw(self) -> u32 {
        self.0
    }
}
impl MindKey for u32 {
    fn raw(self) -> u32 {
        self
    }
}

#[derive(Clone, Debug)]
pub struct MindTable<K = MindId, V = Mind> {
    entries: Vec<(K, V)>,
    ordered: BTreeMap<K, usize>,
    // Bit 31 separates the host's regiment IDs from ordinary actor IDs.
    slots: [Vec<usize>; 2],
}

impl<K, V> Default for MindTable<K, V> {
    fn default() -> Self {
        Self {
            entries: Vec::new(),
            ordered: BTreeMap::new(),
            slots: Default::default(),
        }
    }
}

impl<K: MindKey, V> MindTable<K, V> {
    #[inline]
    fn slot(&self, id: &K) -> Option<usize> {
        let lane = &self.slots[(id.raw() >> 31) as usize];
        if let Some(&index) = lane.get((id.raw() & 0x7fff_ffff) as usize)
            && index != usize::MAX
        {
            return Some(index);
        }
        self.ordered.get(id).copied()
    }

    fn set_slot(&mut self, id: K, index: usize) {
        let lane = &mut self.slots[(id.raw() >> 31) as usize];
        let offset = (id.raw() & 0x7fff_ffff) as usize;
        if offset >= lane.len() {
            // Sparse imported identities use the ordered index. Bound memory
            // by the live population, even for a succession of widely spaced IDs.
            if index == usize::MAX
                || offset > self.entries.len().saturating_mul(4).saturating_add(256)
            {
                return;
            }
            lane.resize(offset + 1, usize::MAX);
        }
        lane[offset] = index;
    }

    #[inline]
    pub fn get(&self, id: &K) -> Option<&V> {
        Some(&self.entries[self.slot(id)?].1)
    }

    #[inline]
    pub fn get_mut(&mut self, id: &K) -> Option<&mut V> {
        let index = self.slot(id)?;
        Some(&mut self.entries[index].1)
    }

    pub fn contains_key(&self, id: &K) -> bool {
        self.slot(id).is_some()
    }

    pub fn insert(&mut self, id: K, mind: V) -> Option<V> {
        let index = self.entries.len();
        match self.ordered.entry(id) {
            std::collections::btree_map::Entry::Occupied(entry) => {
                return Some(std::mem::replace(&mut self.entries[*entry.get()].1, mind));
            }
            std::collections::btree_map::Entry::Vacant(entry) => {
                entry.insert(index);
            }
        }
        self.entries.push((id, mind));
        self.set_slot(id, index);
        None
    }

    pub fn remove(&mut self, id: &K) -> Option<V> {
        let index = self.ordered.remove(id)?;
        self.set_slot(*id, usize::MAX);
        let (_, removed) = self.entries.swap_remove(index);
        if let Some(&(moved, _)) = self.entries.get(index) {
            *self.ordered.get_mut(&moved).unwrap() = index;
            self.set_slot(moved, index);
        }
        Some(removed)
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn keys(&self) -> impl DoubleEndedIterator<Item = &K> + ExactSizeIterator {
        self.ordered.keys()
    }

    pub fn iter(&self) -> impl DoubleEndedIterator<Item = (&K, &V)> + ExactSizeIterator {
        self.ordered.iter().map(|(id, &i)| (id, &self.entries[i].1))
    }

    pub fn values(&self) -> impl DoubleEndedIterator<Item = &V> + ExactSizeIterator {
        self.iter().map(|(_, mind)| mind)
    }
}

impl<K: MindKey, V> std::ops::Index<&K> for MindTable<K, V> {
    type Output = V;
    fn index(&self, id: &K) -> &V {
        self.get(id).expect("no entry found for key")
    }
}

impl<K: MindKey, V: PartialEq> PartialEq for MindTable<K, V> {
    fn eq(&self, other: &Self) -> bool {
        self.iter().eq(other.iter())
    }
}

impl<K: MindKey, V: Eq> Eq for MindTable<K, V> {}

impl<K: MindKey + Serialize, V: Serialize> Serialize for MindTable<K, V> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_map(self.iter())
    }
}

impl<'de, K: MindKey + Deserialize<'de>, V: Deserialize<'de>> Deserialize<'de> for MindTable<K, V> {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let map = BTreeMap::<K, V>::deserialize(deserializer)?;
        Ok(map.into())
    }
}

impl<K: MindKey, V> FromIterator<(K, V)> for MindTable<K, V> {
    fn from_iter<T: IntoIterator<Item = (K, V)>>(entries: T) -> Self {
        let mut table = Self::default();
        for (id, mind) in entries {
            table.insert(id, mind);
        }
        table
    }
}

impl<K: MindKey, V> From<BTreeMap<K, V>> for MindTable<K, V> {
    fn from(map: BTreeMap<K, V>) -> Self {
        map.into_iter().collect()
    }
}

impl<K: MindKey, V, const N: usize> From<[(K, V); N]> for MindTable<K, V> {
    fn from(entries: [(K, V); N]) -> Self {
        entries.into_iter().collect()
    }
}

#[test]
fn lookup_and_save_order_match_map_across_replacements_and_removals() {
    let mut table = MindTable::default();
    let mut map = BTreeMap::new();
    let ids = [
        1,
        0x8000_0001,
        u32::MAX,
        0,
        0x8000_0000,
        5,
        17,
        1,
        0x7fff_ffff,
        9,
    ];
    for (n, id) in ids.into_iter().map(MindId).enumerate() {
        let mind = Mind::base(n as u32);
        assert_eq!(table.insert(id, mind.clone()), map.insert(id, mind));
    }
    for id in [1, 0x8000_0001, 1, 0, u32::MAX].map(MindId) {
        assert_eq!(table.remove(&id), map.remove(&id));
        for check in ids.map(MindId) {
            assert_eq!(table.get(&check), map.get(&check));
        }
    }
    let id = MindId(9);
    table.get_mut(&id).unwrap().current_command = Some(32);
    map.get_mut(&id).unwrap().current_command = Some(32);
    assert_eq!(table[&id], map[&id]);
    assert_eq!(table.keys().next_back(), map.keys().next_back());
    let bytes = serde_json::to_vec(&table).unwrap();
    assert_eq!(bytes, serde_json::to_vec(&map).unwrap());
    assert_eq!(serde_json::from_slice::<MindTable>(&bytes).unwrap(), table);
    assert!(table.slots.iter().all(|lane| lane.len() <= 18));
}
