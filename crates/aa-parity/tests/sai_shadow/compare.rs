//! Order comparison at delivery time. A film record names the commands
//! received BEFORE its update. The AI requests made DURING that update
//! are due at the next admin tick. Keep the two timelines independent.
use aa_orders::commands::CommandWire;
use aa_orders::payload::Field;
use aa_parity::decree::id;
use aa_parity::film::FilmDecree;
use aa_parity::recording::{own_parameters, wire_tables};
use aa_parity::registries::Registries;
use aa_parity::{Decree, Film, classify};
use aa_play::orders::ActorOrder;
use aa_play::player_orders::native as wire;
use aa_play::{Command, World};
use std::collections::BTreeMap;

/// A semantic order, including its sender slots in selection order. Keep
/// floating-point words as bits, full target IDs and the entire ParameterSet.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Order {
    name: &'static str,
    flags: u16,
    payload: Option<(Vec<u16>, Decree)>,
}

impl Order {
    fn summary(&self) -> String {
        match &self.payload {
            Some((slots, _)) => format!("{} {:#x} {slots:?}", self.name, self.flags),
            None => format!("{} {:#x} (payload unavailable)", self.name, self.flags),
        }
    }

    fn read(d: &Decree, selection: &mut Vec<u16>) -> Option<Self> {
        let (name, flags, slots, payload) = match d {
            Decree::SelectionSet { slot } => {
                selection.clear();
                selection.push(*slot);
                return None;
            }
            Decree::SelectionAdd { slot } => {
                if !selection.contains(slot) {
                    selection.push(*slot);
                }
                return None;
            }
            Decree::SelectionRemove { slot } => {
                selection.retain(|s| s != slot);
                return None;
            }
            Decree::SelectionClear | Decree::SelectionClearNamed { .. } => {
                selection.clear();
                return None;
            }
            Decree::TellSelectedCommand(w) | Decree::TellActorCommand { command: w, .. } => {
                let slots = match d {
                    Decree::TellActorCommand { actor, .. } => vec![*actor],
                    _ => selection.clone(),
                };
                let name = classify::actor_command(d).map_or("default", |(_, name, _)| name);
                let fields = (!slots.is_empty()).then(|| Decree::TellSelectedCommand(w.clone()));
                (name, w.flags, slots, fields)
            }
            Decree::FactionUseAbility { .. } => ("use_ability", 0, Vec::new(), Some(d.clone())),
            Decree::TellActorAttack { .. } => ("actor_attack", 0, Vec::new(), Some(d.clone())),
            Decree::TellActorMove { .. } => ("actor_move", 0, Vec::new(), Some(d.clone())),
            Decree::TellActorAbility { .. } => ("actor_ability", 0, Vec::new(), Some(d.clone())),
            _ => return None,
        };
        Some(Self { name, flags, payload: payload.map(|d| (slots, d)) })
    }
}

#[derive(Default)]
struct Stats {
    film: usize,
    proposed: usize,
    paired: usize,
    kind: usize,
    shape: usize,
    comparable: usize,
    equal: usize,
    first: Option<String>,
    first_type: Option<String>,
}

impl Stats {
    fn observe(&mut self, tick: usize, film: &[Order], proposed: &[Order]) {
        self.film += film.len();
        self.proposed += proposed.len();
        for index in 0..film.len().max(proposed.len()) {
            let (a, b) = (film.get(index), proposed.get(index));
            let mut difference = Some("missing order");
            if let (Some(a), Some(b)) = (a, b) {
                self.paired += 1;
                let kind = a.name == b.name && !matches!(a.name, "other" | "unknown");
                let shape = kind && a.flags == b.flags;
                self.kind += usize::from(kind);
                self.shape += usize::from(shape);
                let known = a.payload.is_some() && b.payload.is_some();
                self.comparable += usize::from(known);
                self.equal += usize::from(known && shape && a.payload == b.payload);
                difference = if !kind {
                    Some("type")
                } else if !shape {
                    Some("flags")
                } else if !known {
                    None
                } else if a.payload != b.payload {
                    Some("sender or payload")
                } else {
                    None
                };
            }
            if let Some(reason) = difference {
                let text = || {
                    let summary = |order: Option<&Order>| order.map_or_else(|| "none".to_string(), Order::summary);
                    let mut message = format!("record {tick}, order {} ({reason}), film {}, proposed {}", index + 1, summary(a), summary(b));
                    if reason == "sender or payload" && let (Some(a), Some(b)) = (a, b) {
                        message.push_str(&format!("\n    raw film {:?}\n    raw proposed {:?}", a.payload, b.payload));
                    }
                    message
                };
                if matches!(reason, "missing order" | "type") && self.first_type.is_none() {
                    self.first_type = Some(text());
                }
                self.first.get_or_insert_with(text);
            }
        }
    }
}

/// Additional diagnostic for separating clock drift from a different
/// decision. Pair by global position alone. No searching or reordering,
/// and never used for the exact assertion.
#[derive(Default)]
struct Sequence {
    film: Vec<(usize, u32, Order)>,
    proposed: Vec<(usize, u32, Order)>,
}

impl Sequence {
    fn same_decisions(&self) -> impl Iterator<Item = (usize, usize)> + '_ {
        self.film.iter().zip(&self.proposed).filter_map(|((t, k, a), (u, l, b))| {
            (k == l && a.payload.is_some() && !matches!(a.name, "unknown" | "other") && a == b)
                .then_some((*t, *u))
        })
    }

    fn report(&self) {
        let same = self.same_decisions().count();
        let shifted = self.same_decisions().filter(|(a, b)| a != b).collect::<Vec<_>>();
        println!("AI sequence diagnostic, ignoring time only: {same} equal, {} recorded, {} proposed, {} shifted",
            self.film.len(), self.proposed.len(), shifted.len());
        for (a, b) in shifted.into_iter().take(20) {
            println!("  same decision, film record {a}, proposed record {b}");
        }
    }
}

pub(super) struct Comparison<'a> {
    registries: &'a Registries,
    tables: wire::Tables,
    players: BTreeMap<u32, u32>,
    selection: BTreeMap<u32, Vec<u16>>,
    by_kingdom: BTreeMap<u32, Stats>,
    first_dispatch_difference: Option<(usize, Vec<u32>, Vec<u32>)>,
    sequence: Option<Sequence>,
    unbound: usize,
    unmapped: BTreeMap<String, usize>,
}

impl<'a> Comparison<'a> {
    pub(super) fn new(world: &World, film: &Film, registries: &'a Registries) -> Self {
        let players = film.players.iter().filter_map(|p| {
            Some((p.id, aa_play::ids::kingdom_by_index(world, p.kingdom_index?)?))
        }).collect();
        let by_kingdom = world.kingdoms.iter()
            .filter(|k| super::computers_index(world, k.id))
            .map(|k| (k.id, Stats::default()))
            .collect();
        Self {
            registries, tables: wire_tables(registries), players, by_kingdom,
            selection: BTreeMap::new(), unbound: 0, unmapped: BTreeMap::new(),
            first_dispatch_difference: None,
            sequence: std::env::var_os("AA_SHADOW_DIFFERENCES").map(|_| Sequence::default()),
        }
    }

    /// Use the game's actual computer request writer. Recorder::requests
    /// supplies default recruit layouts and enables groups on multi-selection.
    fn encode(&self, world: &World, c: &Command) -> Result<Vec<Order>, String> {
        let prepared;
        let command = match c {
            Command::Recruit { kingdom, building, def } if world.data.def(*def).layout.is_some() => {
                prepared = Command::RecruitWith {
                    kingdom: *kingdom, building: *building, def: *def, parameters: own_parameters(world, *def),
                };
                &prepared
            }
            Command::Order { kingdom, units, order: ActorOrder::RecruitAt { def, at, parameters: None } }
                if world.data.def(*def).layout.is_some() => {
                prepared = Command::Order {
                    kingdom: *kingdom, units: units.clone(), order: ActorOrder::RecruitAt {
                        def: *def, at: *at, parameters: Some(own_parameters(world, *def)),
                    },
                };
                &prepared
            }
            _ => c,
        };
        let mut outbox = wire::Outbox { form: wire::OrderForm::Computer, ..Default::default() };
        let mut orders = Vec::new();
        let mut slots = Vec::new();
        let counts = |r| self.registries.count(r).map(|(n, _)| n);
        for (request, fields) in wire::requests(world, &self.tables, &mut outbox, command)? {
            let descriptor = aa_orders::flow::shape(request).map_or(request, |s| s.decree as usize);
            let d = Decree::from_fields(descriptor, &fields, &counts);
            if matches!(d, Decree::Other { .. }) {
                return Err(format!("untyped request {request}"));
            }
            if matches!(d, Decree::TellSelectedCommand(_)) && slots.len() > 1 {
                let group = Decree::TellSelectedCommand(CommandWire {
                    flags: 0x240, command: Some(37), boolean: true, ..Default::default()
                });
                orders.extend(Order::read(&group, &mut slots));
            }
            orders.extend(Order::read(&d, &mut slots));
        }
        if orders.is_empty() {
            return Err("command produced no actor or ability order".into());
        }
        Ok(orders)
    }

    pub(super) fn observe(&mut self, tick: usize, world: &World, decrees: &[FilmDecree], deliver: bool) {
        let mut film = BTreeMap::<u32, Vec<Order>>::new();
        let mut proposed = BTreeMap::<u32, Vec<Order>>::new();
        let mut film_sequence = Vec::new();
        let mut proposed_sequence = Vec::new();
        for record in decrees {
            let d = &record.decree;
            if let Decree::Other { fields } = d
                && usize::from(record.descriptor) == id::MIDGAME_CREATE_AIS
                && let [Field::Text(name), Field::Uint { value: player, .. }, ..] = fields.as_slice()
            {
                let name = String::from_utf16_lossy(name);
                if let Some(k) = world.kingdoms.iter().find(|k| {
                    world.ids.kingdom_slot(k.id).and_then(|s| world.map.slots.get(s))
                        .is_some_and(|s| s.id.eq_ignore_ascii_case(&name))
                }) {
                    self.players.insert(*player, k.id);
                }
            }
            let Some(p) = record.player else { continue };
            if let Decree::GamePlayerKingdom { kingdom } = d
                && let Some(aa_play::ids::Thing::Kingdom(k)) = world.ids.thing_at_slot(*kingdom)
            {
                self.players.insert(p, k);
            }
            let Some(order) = Order::read(d, self.selection.entry(p).or_default()) else { continue };
            let Some(&k) = self.players.get(&p) else {
                self.unbound += 1;
                continue;
            };
            if self.by_kingdom.contains_key(&k) {
                if let Some(sequence) = &mut self.sequence {
                    sequence.film.push((tick, k, order.clone()));
                }
                film_sequence.push(k);
                film.entry(k).or_default().push(order);
            }
        }
        for c in world.sai_orders.iter().filter(|_| deliver) {
            let Some((k, name, flags, _)) = super::shape(world, c) else { continue };
            if !self.by_kingdom.contains_key(&k) {
                if k == u32::MAX {
                    self.unbound += 1;
                }
                continue;
            }
            let orders = match self.encode(world, c) {
                Ok(orders) => orders,
                Err(why) => {
                    *self.unmapped.entry(why).or_default() += 1;
                    vec![Order { name, flags: flags as u16, payload: None }]
                }
            };
            if let Some(sequence) = &mut self.sequence {
                sequence.proposed.extend(orders.iter().map(|o| (tick, k, o.clone())));
            }
            proposed_sequence.extend(std::iter::repeat_n(k, orders.len()));
            proposed.entry(k).or_default().extend(orders);
        }
        if self.first_dispatch_difference.is_none() && film_sequence != proposed_sequence {
            self.first_dispatch_difference = Some((tick, film_sequence, proposed_sequence));
        }
        for (&k, stats) in &mut self.by_kingdom {
            let a = film.get(&k).map(Vec::as_slice).unwrap_or_default();
            let b = proposed.get(&k).map(Vec::as_slice).unwrap_or_default();
            stats.observe(tick, a, b);
            if self.sequence.is_some() && a != b {
                println!("AI difference at record {tick} k{k} film {a:?} proposed {b:?}");
            }
        }
    }

    pub(super) fn assert_exact(&self) {
        assert_eq!(self.unbound, 0);
        assert!(self.unmapped.is_empty(), "unencodable orders: {:?}", self.unmapped);
        assert_eq!(self.first_dispatch_difference, None, "AI dispatch sequence differs");
        assert!(!self.by_kingdom.is_empty());
        for (&k, s) in &self.by_kingdom {
            assert!(s.film > 0, "k{k} did not issue a recorded order");
            assert_eq!((s.film, s.proposed), (s.equal, s.equal), "k{k} {:?}", s.first);
        }
    }

    pub(super) fn report(&self, seed: u32, live: bool) {
        println!("-- AI only, seed {seed}, by zero-based film record and in-kingdom order (first order is 1)");
        println!("Compare at the next admin tick (t+1 at normal speed). No timing tolerance or batch realignment.");
        println!("Payload equality includes sender slots and raw fields. Checkpoints and AI orders are assessed separately.");
        if let Some((tick, expected, got)) = &self.first_dispatch_difference {
            println!("First difference in sending kingdoms at record {tick}: film {expected:?}, proposed {got:?}");
        }
        if live {
            println!("Live worlds evolve independently. Equal slot numbers need not identify the same actors.");
        }
        if self.by_kingdom.is_empty() {
            println!("No computer kingdoms identified. No comparison possible.");
        }
        for (&k, s) in &self.by_kingdom {
            let players = self.players.iter().filter_map(|(&p,&owner)| (owner == k).then_some(p)).collect::<Vec<_>>();
            println!("AI k{k} players {players:?} film {} proposed {} same-record pairs {} type matches {} type+flags matches {} payload equal {}/{} comparable", s.film, s.proposed, s.paired, s.kind, s.shape, s.equal, s.comparable);
            println!("  film only {}, proposal only {}, paired without full payload {}", s.film - s.paired, s.proposed - s.paired, s.paired - s.comparable);
            println!("  first known difference {}", s.first.as_deref().unwrap_or("none observed"));
            println!("  first type or timing difference {}", s.first_type.as_deref().unwrap_or("none observed"));
        }
        println!("  excluded unbound orders {}, proposals without wire data {:?}", self.unbound, self.unmapped);
        if let Some(sequence) = &self.sequence {
            sequence.report();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn movement(x: f32, slots: &[u16]) -> Order {
        let d = Decree::TellSelectedCommand(CommandWire {
            flags: 0x5c, command: Some(5), position: [x.to_bits(), 0], ..Default::default()
        });
        Order::read(&d, &mut slots.to_vec()).unwrap()
    }

    #[test]
    fn sequence_diagnostic_ignores_only_time_and_never_searches_for_a_match() {
        let a = movement(12., &[31]);
        let b = movement(12., &[32]);
        let mut seq = Sequence {
            film: vec![(4, 1, a.clone()), (5, 2, b.clone())],
            proposed: vec![(5, 1, a), (5, 1, b)],
        };
        assert_eq!(seq.same_decisions().collect::<Vec<_>>(), [(4, 5)]);
        seq.proposed.swap(0, 1);
        assert_eq!(seq.same_decisions().count(), 0);
    }

    #[test]
    fn counts_cannot_hide_a_shifted_or_reordered_command() {
        let a = movement(12., &[31]);
        let b = Order::read(&Decree::FactionUseAbility {
            ability: 1, words: [0, 0], target: None,
        }, &mut Vec::new()).unwrap();
        let mut stats = Stats::default();
        stats.observe(4, std::slice::from_ref(&a), &[]);
        stats.observe(5, &[], std::slice::from_ref(&a));
        stats.observe(8, &[a.clone(), b.clone()], &[b, a]);
        assert_eq!((stats.film, stats.proposed), (3, 3));
        assert_eq!((stats.paired, stats.kind, stats.equal), (2, 0, 0));
        assert!(stats.first_type.unwrap().contains("record 4, order 1"));
    }

    #[test]
    fn same_kind_and_flags_do_not_imply_same_sender_or_position_bits() {
        let mut stats = Stats::default();
        stats.observe(2, &[movement(0., &[3, 4])], &[movement(0., &[3, 4])]);
        stats.observe(3, &[movement(0., &[3, 4])], &[movement(0., &[4, 3])]);
        stats.observe(4, &[movement(0., &[3, 4])], &[movement(-0., &[3, 4])]);
        stats.observe(5, &[movement(0., &[])], &[movement(0., &[])]);
        assert_eq!((stats.kind, stats.shape), (4, 4));
        assert_eq!((stats.comparable, stats.equal), (3, 1));
        assert!(stats.first.unwrap().contains("record 3, order 1"));
        assert!(stats.first_type.is_none());
    }
}

