//! Bucket links and owner lists hold private slots, never exposed event IDs.
//! The backing vector can grow during callbacks without invalidating a link.
//! Reuse is safe because unlink repairs the cursor and both lists before the
//! next callback. Only external cancellation needs the event ID index.
use super::{Error, EventId, Node, Result};
use std::collections::HashMap;
use std::num::NonZeroUsize;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Slot(NonZeroUsize);

impl Slot {
    fn index(self) -> usize {
        self.0.get() - 1
    }
}

enum Entry {
    Live(Node),
    Spare(Option<Slot>),
}

#[derive(Default)]
pub(super) struct Nodes {
    entries: Vec<Entry>,
    spare: Option<Slot>,
    // The game cancels by owner. Build this only when a client first
    // cancels by EventId, then maintain it for constant-time lookups.
    by_id: Option<HashMap<u64, Slot>>,
}

impl Nodes {
    pub(super) fn insert(&mut self, node: Node) -> Result<Slot> {
        let id = node.id;
        let slot = if let Some(slot) = self.spare {
            let entry = &mut self.entries[slot.index()];
            let Entry::Spare(next) = entry else {
                return Err(Error::InvalidCursor);
            };
            self.spare = *next;
            *entry = Entry::Live(node);
            slot
        } else {
            self.entries.try_reserve(1).map_err(|_| Error::Allocation)?;
            self.entries.push(Entry::Live(node));
            Slot(NonZeroUsize::new(self.entries.len()).unwrap())
        };
        if let Some(index) = &mut self.by_id {
            index.insert(id.0, slot);
        }
        Ok(slot)
    }

    pub(super) fn slot(&mut self, id: EventId) -> Option<Slot> {
        let index = self.by_id.get_or_insert_with(|| {
            let mut index = HashMap::with_capacity(self.entries.len());
            for (i, entry) in self.entries.iter().enumerate() {
                if let Entry::Live(node) = entry {
                    index.insert(node.id.0, Slot(NonZeroUsize::new(i + 1).unwrap()));
                }
            }
            index
        });
        index.get(&id.0).copied()
    }

    #[inline]
    pub(super) fn get(&self, slot: Slot) -> Option<&Node> {
        match self.entries.get(slot.index())? {
            Entry::Live(node) => Some(node),
            Entry::Spare(_) => None,
        }
    }

    #[inline]
    pub(super) fn get_mut(&mut self, slot: Slot) -> Option<&mut Node> {
        match self.entries.get_mut(slot.index())? {
            Entry::Live(node) => Some(node),
            Entry::Spare(_) => None,
        }
    }

    pub(super) fn remove(&mut self, slot: Slot) -> Result<Node> {
        let entry = self
            .entries
            .get_mut(slot.index())
            .ok_or(Error::InvalidCursor)?;
        let Entry::Live(node) = *entry else {
            return Err(Error::InvalidCursor);
        };
        if let Some(index) = &mut self.by_id {
            let removed = index.remove(&node.id.0);
            debug_assert_eq!(removed, Some(slot));
        }
        *entry = Entry::Spare(self.spare);
        self.spare = Some(slot);
        Ok(node)
    }

    #[cfg(test)]
    pub(super) fn len(&self) -> usize {
        self.entries
            .iter()
            .filter(|e| matches!(e, Entry::Live(_)))
            .count()
    }

    #[cfg(test)]
    pub(super) fn is_empty(&self) -> bool {
        self.len() == 0
    }
}
