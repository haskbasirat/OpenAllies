//! Location flares on the existing team-command request/decree pair (22/23).
use aa_orders::payload::{Field, ThingCheck};

/// Wire definitions in the order of the game's TeamCommand registry.
pub(super) fn flags(index: u32) -> aa_orders::Result<u32> {
    [0x103, 0x403, 0x2, 0x120008, 0x110801, 0x140008, 0x101001, 0x207, 0x10, 0x20]
        .get(index as usize).copied().ok_or(aa_orders::Error::SchemaContext("Unknown team command"))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum Kind {
    Attack = 0,
    Defend = 1,
    Explore = 2,
    Build = 7,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TeamFlare {
    pub kind: Kind,
    pub from: u16,
    pub at: [f32; 2],
}

impl TeamFlare {
    pub fn fields(self) -> Vec<Field> {
        let word = |value| Field::Uint { width: 32, value };
        let mut fields = vec![
            word(self.kind as u32),
            Field::Thing { check: ThingCheck::A8, slot: self.from },
            Field::Uint { width: 1, value: 0 }, // all human allies
        ];
        if self.kind != Kind::Explore {
            fields.push(word(0)); // no actor target
        }
        fields.extend(self.at.map(|v| word(v.to_bits())));
        fields
    }

    pub fn decode(fields: &[Field]) -> Option<Self> {
        use Field::{Thing, Uint};
        let [Uint { width: 32, value: id }, Thing { check: ThingCheck::A8, slot: from }, Uint { width: 1, value: 0 }, rest @ ..] = fields else { return None };
        let kind = match id {
            0 => Kind::Attack,
            1 => Kind::Defend,
            2 => Kind::Explore,
            7 => Kind::Build,
            _ => return None,
        };
        let point = match (kind, rest) {
            (Kind::Explore, xy) => xy,
            (_, [Uint { width: 32, value: 0 }, xy @ ..]) => xy,
            _ => return None,
        };
        let [Uint { width: 32, value: x }, Uint { width: 32, value: y }] = point else { return None };
        let at = [f32::from_bits(*x), f32::from_bits(*y)];
        (*from != 0 && at.iter().all(|v| v.is_finite() && *v >= 0.)).then_some(Self { kind, from: *from, at })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_supported_location_commands_round_trip() {
        for kind in [Kind::Attack, Kind::Defend, Kind::Explore, Kind::Build] {
            let flare = TeamFlare { kind, from: 2, at: [55.5, 17.0] };
            let mut fields = flare.fields();
            assert_eq!(TeamFlare::decode(&fields), Some(flare));
            fields[0] = Field::Uint { width: 32, value: 3 };
            assert_eq!(TeamFlare::decode(&fields), None);
            assert_eq!(TeamFlare::decode(&TeamFlare { at: [f32::NAN, 0.0], ..flare }.fields()), None);
            assert_eq!(TeamFlare::decode(&TeamFlare { from: 0, ..flare }.fields()), None);
        }
    }
}
