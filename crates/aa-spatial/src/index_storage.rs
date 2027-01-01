//! Ordinary actors use consecutive keys starting at one. Keep their rows in
//! small pages so a lookup needs no tree walk, even when scenery is numerous.
//! All other keys are still full 32-bit identities, never GTID slot aliases.
use super::{ActorKey, KeyHasher, Member};
use std::collections::{BTreeMap, HashMap, hash_map::Entry};
use std::hash::BuildHasherDefault;

// The live actor range in aa-play. This is only a storage cutoff.
const DIRECT_END: ActorKey = 0x4000;
const PAGE: usize = 64;

#[derive(Default)]
#[cfg_attr(test, derive(Clone, Debug, PartialEq, Eq))]
pub(super) struct Members {
    pages: Vec<Option<Box<[Option<Member>; PAGE]>>>,
    ordered: BTreeMap<ActorKey, Member>,
    leased: bool,
}

impl Members {
    // Load leases reuse their sorted map intact, including low keys. Keep all
    // insertions during a lease there too, so drop can park it in one move.
    pub(super) fn leased(ordered: BTreeMap<ActorKey, Member>) -> Self {
        Self {
            ordered,
            leased: true,
            ..Self::default()
        }
    }

    pub(super) fn into_parked(self) -> BTreeMap<ActorKey, Member> {
        self.ordered
    }

    #[inline]
    pub(super) fn get(&self, &key: &ActorKey) -> Option<&Member> {
        if key < DIRECT_END && !self.leased {
            let i = key as usize;
            self.pages.get(i / PAGE)?.as_ref()?[i % PAGE].as_ref()
        } else {
            self.ordered.get(&key)
        }
    }

    #[inline]
    pub(super) fn get_mut(&mut self, &key: &ActorKey) -> Option<&mut Member> {
        if key < DIRECT_END && !self.leased {
            let i = key as usize;
            self.pages.get_mut(i / PAGE)?.as_mut()?[i % PAGE].as_mut()
        } else {
            self.ordered.get_mut(&key)
        }
    }

    pub(super) fn insert(&mut self, member: Member) {
        let key = member.key;
        if key < DIRECT_END && !self.leased {
            let i = key as usize;
            if self.pages.len() <= i / PAGE {
                self.pages.resize_with(i / PAGE + 1, || None);
            }
            let page =
                self.pages[i / PAGE].get_or_insert_with(|| Box::new(std::array::from_fn(|_| None)));
            page[i % PAGE] = Some(member);
        } else {
            self.ordered.insert(key, member);
        }
    }

    pub(super) fn remove(&mut self, &key: &ActorKey) -> Option<Member> {
        if key < DIRECT_END && !self.leased {
            let i = key as usize;
            self.pages.get_mut(i / PAGE)?.as_mut()?[i % PAGE].take()
        } else {
            self.ordered.remove(&key)
        }
    }

    pub(super) fn values(&self) -> impl Iterator<Item = &Member> {
        // Pages are the low prefix in ascending key order, or empty on lease.
        self.pages
            .iter()
            .flatten()
            .flat_map(|p| p.iter().flatten())
            .chain(self.ordered.values())
    }

    pub(super) fn is_empty(&self) -> bool {
        self.ordered.is_empty()
            && self
                .pages
                .iter()
                .flatten()
                .all(|p| p.iter().all(Option::is_none))
    }

    #[cfg(test)]
    pub(super) fn len(&self) -> usize {
        self.values().count()
    }
}

// Marks belong to the index, independently of the lifetime of a field lease.
// Nested queries share them and follow links, never storage iteration order.
#[derive(Default)]
pub(super) struct QueryLinks {
    direct: Vec<Option<ActorKey>>,
    other: HashMap<ActorKey, ActorKey, BuildHasherDefault<KeyHasher>>,
}

impl QueryLinks {
    pub(super) fn get(&self, key: ActorKey) -> Option<ActorKey> {
        if key < DIRECT_END {
            self.direct.get(key as usize).copied().flatten()
        } else {
            self.other.get(&key).copied()
        }
    }

    #[inline]
    pub(super) fn mark(&mut self, key: ActorKey, next: ActorKey) -> bool {
        if key < DIRECT_END {
            let i = key as usize;
            if self.direct.len() <= i {
                self.direct.resize(i + 1, None);
            }
            let link = &mut self.direct[i];
            if link.is_some() {
                return false;
            }
            *link = Some(next);
        } else if let Entry::Vacant(entry) = self.other.entry(key) {
            entry.insert(next);
        } else {
            return false;
        }
        true
    }

    #[inline]
    pub(super) fn remove(&mut self, key: ActorKey) -> Option<ActorKey> {
        if key < DIRECT_END {
            self.direct.get_mut(key as usize)?.take()
        } else {
            self.other.remove(&key)
        }
    }

    #[cfg(test)]
    pub(super) fn is_empty(&self) -> bool {
        self.other.is_empty() && self.direct.iter().all(Option::is_none)
    }
}
