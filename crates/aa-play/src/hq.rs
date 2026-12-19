//! A division's badge belongs to its organization, including while the HQ is
//! packed. Live organizations are the used list, so death or disbanding frees
//! the slot without renumbering any surviving division.
use crate::world::{KingdomId, OrgId, World};
use aa_mapworld::saved_components::SavedComponent;

fn badges(world: &World, kingdom: KingdomId) -> Option<&[String]> {
    let owner = world.kingdoms.iter().find(|k| k.id == kingdom)?;
    Some(&world.data.nation(&owner.nation)?.badges)
}

fn pick(badges: &[String], draw: u32, used: impl Iterator<Item = usize>) -> Option<usize> {
    // Expanded's first _extra.png marker after entry zero ends the random
    // pool. A collision always scans from zero, across the *whole* list.
    // Unmarked nations keep their original full-list random draw.
    let originals = badges.iter().enumerate().skip(1).find(|(_, path)| path.ends_with("_extra.png")).map_or(badges.len(), |(i, _)| i);
    let first = (draw as usize).checked_rem(originals)?;
    let mut taken = vec![false; badges.len()];
    for i in used {
        if let Some(slot) = taken.get_mut(i) {
            *slot = true;
        }
    }
    if taken[first] { taken.iter().position(|&in_use| !in_use) } else { Some(first) }
}

/// The create check can fail after a recruit is already in the queue. Its
/// caller then uses the usual failed production path to return the cost.
pub(super) fn assign(world: &mut World, o: OrgId, kingdom: KingdomId, draw: u32) -> bool {
    let list = badges(world, kingdom);
    let badge = list.and_then(|paths| {
        let used = world.orgs.iter().filter(|x| x.alive && x.kingdom == kingdom && x.id != o).filter_map(|x| world.books.org(x.id)?.hq_badge);
        pick(paths, draw, used)
    });
    // Standalone worlds without a nation definition have no badge system.
    let allowed = list.is_none() || badge.is_some();
    let books = world.books.org_mut(o);
    books.hq_draw = Some(draw);
    books.hq_badge = badge;
    allowed
}

pub(super) fn transfer(world: &mut World, o: OrgId, to: KingdomId) {
    let org = &world.orgs[o as usize];
    let changed = org.kingdom != to;
    if changed && world.data.def(org.def).has_component("HQComponent") {
        // A captured HQ still changes hands when the receiver has no free
        // badge. It then displays no number (the saved value -1).
        let draw = world.random_u32_at(crate::trace::sites::HQ_NUMBER);
        assign(world, o, to, draw);
    }
    if changed {
        crate::creation::number_org(world, o, to, 0);
    }
    let org = &mut world.orgs[o as usize];
    org.kingdom = to;
    org.hq = None;
    crate::combat::refresh_action_mask(world, o);
}

/// Read the badge from the already validated slot 30 payload. A version-one
/// updatable prefix includes a registration id before the HQ version.
fn saved_badge(bytes: &[u8]) -> Option<usize> {
    let mut words = bytes.chunks_exact(4).map(|word| i32::from_le_bytes(word.try_into().unwrap()));
    match words.next()? {
        0 => {}
        1 => { words.next()?; }
        _ => return None,
    }
    let _version = words.next()?;
    usize::try_from(words.next()?).ok()
}

pub(super) fn restore(world: &mut World, o: OrgId, components: &[(u8, SavedComponent)]) {
    let Some((30, SavedComponent::Hq(hq))) = components.iter().find(|(slot, _)| *slot == 30) else { return };
    let list = badges(world, world.orgs[o as usize].kingdom);
    let badge = saved_badge(&hq.bytes).filter(|&i| list.is_none_or(|paths| i < paths.len()));
    world.books.org_mut(o).hq_badge = badge;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn organization_numbers_survive_deaths_and_use_the_new_owners_counter() {
        let numbered = crate::Def { numbered: true, ..Default::default() };
        let data = crate::GameData { defs: vec![numbered.clone(), numbered, Default::default()], ..Default::default() };
        let mut w = World::empty(std::sync::Arc::new(data), Default::default(), 1);
        let spawn = |w: &mut World, owner, def| crate::production::spawn_organization(w, def, owner, Default::default(), 0.0, None);
        let number = |w: &World, id| w.books.org(id).unwrap().name_number;
        let first = spawn(&mut w, 0, 0);
        let second = spawn(&mut w, 0, 0);
        let allied = spawn(&mut w, 1, 0);
        let recon = spawn(&mut w, 0, 1);
        let ambient = spawn(&mut w, 0, 2);
        assert_eq!([first, second, allied, recon, ambient].map(|id| number(&w, id)), [1, 2, 1, 1, 0]);
        w.orgs[first as usize].alive = false;
        transfer(&mut w, second, 1);
        assert_eq!(number(&w, second), 2);
        transfer(&mut w, second, 1);
        let third = spawn(&mut w, 0, 0);
        let new_ally = spawn(&mut w, 1, 0);
        assert_eq!((number(&w, third), number(&w, new_ally)), (3, 3));
        transfer(&mut w, second, 0);
        assert_eq!(number(&w, second), 4);
        assert_eq!(number(&w, third), 3);
    }

    #[test]
    fn a_saved_number_does_not_increment_the_restored_definition_count() {
        let def = crate::Def { numbered: true, ..Default::default() };
        let data = crate::GameData { defs: vec![def], ..Default::default() };
        let mut w = World::empty(std::sync::Arc::new(data), Default::default(), 1);
        w.books.kingdom_mut(0, 0).name_counts.insert(0, 20);
        w.ids.restore_scope = true;
        let org = crate::production::new_organization(&mut w, 0, 0, Default::default(), 0.0, None);
        crate::creation::number_org(&mut w, org, 0, 13);
        w.ids.restore_scope = false;
        let next = crate::production::spawn_organization(&mut w, 0, 0, Default::default(), 0.0, None);
        assert_eq!(w.books.org(org).unwrap().name_number, 13);
        assert_eq!(w.books.org(next).unwrap().name_number, 21);
    }

    #[test]
    fn badge_scan_uses_first_exact_marker_after_entry_zero() {
        let names = ["a_extra.png", "b_EXTRA.png", "c_extra.png.bak", "d_extra.png", "e_extra.png"].map(String::from);
        assert_eq!(pick(&names, 4, std::iter::empty()), Some(1));
        assert_eq!(pick(&names, 4, [1].into_iter()), Some(0));
        assert_eq!(pick(&names, 4, 0..3), Some(3));
        assert_eq!(pick(&names, 4, 0..5), None);
        assert_eq!(pick(&names[..3], 2, 0..1), Some(2));
        assert_eq!(pick(&names[..1], u32::MAX, 0..0), Some(0));
        assert_eq!(pick(&[], 1, 0..0), None);
    }

    #[test]
    fn saved_badge_follows_optional_updatable_id() {
        let saved = |words: &[i32]| saved_badge(&words.iter().flat_map(|w| w.to_le_bytes()).collect::<Vec<_>>());
        assert_eq!(saved(&[1, 75, 3, 39, 0]), Some(39));
        assert_eq!(saved(&[0, 1, 0, 0]), Some(0));
        assert_eq!(saved(&[1, 17, 3, -1, 0]), None);
        assert_eq!(saved(&[1, 17, 3]), None);
    }
}
