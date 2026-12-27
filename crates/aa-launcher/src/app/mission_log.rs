//! Read-only view of the scripted campaign records written by
//! aa-bevy's campaign::missions::CampaignState. Never initialize a save here.
use std::fs::File;
use std::io::{self, Read};
use std::path::Path;

pub(super) struct Campaign {
    pub name: String,
    pub missions: Vec<Mission>,
    /// Missing records are normal on a new profile.
    pub unreadable: bool,
}

impl Campaign {
    pub fn won(&self) -> usize {
        self.missions.iter().filter(|m| m.complete).count()
    }
}

pub(super) struct Mission {
    pub name: String,
    pub complete: bool,
}

struct Layout {
    ids: &'static str,
    name: &'static str,
    slots: &'static [Option<&'static str>],
}

// The record stores positions only. Keep the order of Campaign/campaign_aa.tgi,
// including the cinematic slots (None), even though the launcher hides them.
const CAMPAIGNS: [Layout; 3] = [
    Layout {
        ids: "campaign_aa_allies",
        name: "Allies",
        slots: &[
            None,
            Some("Battle of El Alamein"),
            Some("Battle of Guadalcanal"),
            Some("Battle of Stalingrad"),
            Some("Battle of Kursk"),
            Some("Road to Rome"),
            None,
            Some("Operation Overlord: D-Day"),
            Some("Normandy Breakout"),
            Some("Operation Market Garden"),
            Some("Battle of the Bulge"),
            None,
            Some("Fall of Berlin"),
            Some("Battle of Iwo Jima"),
            Some("Invasion of Okinawa"),
            None,
        ],
    },
    Layout {
        ids: "campaign_aa_axis",
        name: "Axis",
        slots: &[
            None,
            Some("Airdrop on Crete"),
            Some("Battle of El Alamein"),
            Some("Battle of Suez Canal"),
            Some("Battle of Stalingrad"),
            Some("Invasion of Australia"),
            Some("Battle of Kursk"),
            Some("Defense of Normandy"),
            Some("Operation Sealion"),
            None,
            Some("Invasion of India"),
            Some("The Burning of Moscow"),
            None,
            Some("Assault on Midway"),
            Some("Invasion of Hawaii"),
            None,
        ],
    },
    Layout {
        ids: "campaign_aa_tutorial",
        name: "Tutorial",
        slots: &[Some("Mission 1"), Some("Mission 2")],
    },
];

pub(super) fn read(profile: &Path) -> Vec<Campaign> {
    let dir = profile.join("data").join("CampaignSave");
    CAMPAIGNS
        .iter()
        .map(|layout| {
            let path = dir.join(format!("{}.rcs", layout.ids));
            layout.campaign(read_record(&path))
        })
        .collect()
}

fn read_record(path: &Path) -> io::Result<Vec<u8>> {
    if !path.symlink_metadata()?.is_file() {
        return Err(io::ErrorKind::InvalidData.into());
    }
    // The largest supported record is 178 bytes. Keep malformed inputs bounded.
    let mut bytes = Vec::new();
    File::open(path)?.take(179).read_to_end(&mut bytes)?;
    Ok(bytes)
}

fn word(input: &mut &[u8]) -> Option<u32> {
    let (value, rest) = input.split_first_chunk()?;
    *input = rest;
    Some(u32::from_le_bytes(*value))
}

impl Layout {
    fn decode(&self, mut bytes: &[u8]) -> Option<Vec<bool>> {
        if word(&mut bytes)? != 0 {
            return None;
        }
        let (length, rest) = bytes.split_first_chunk()?;
        let (ids, mut bytes) =
            rest.split_at_checked(usize::from(u16::from_le_bytes(*length)) * 2)?;
        let ids: Vec<_> = ids
            .chunks_exact(2)
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .collect();
        if !String::from_utf16(&ids)
            .ok()?
            .eq_ignore_ascii_case(self.ids)
            || word(&mut bytes)? > 1
        {
            return None;
        }
        let mut complete = Vec::with_capacity(self.slots.len());
        for _ in self.slots {
            if word(&mut bytes)? != 0 {
                return None;
            }
            complete.push(match word(&mut bytes)? {
                0 | 1 => false, // open or locked
                2 => true,
                _ => return None,
            });
        }
        // Difficulty is independent of completion. A different number of
        // slots could shift a victory to the wrong mission, so require EOF.
        let _difficulty = word(&mut bytes)?;
        bytes.is_empty().then_some(complete)
    }

    fn campaign(&self, record: io::Result<Vec<u8>>) -> Campaign {
        let (complete, unreadable) = match record {
            Ok(bytes) => match self.decode(&bytes) {
                Some(states) => (states, false),
                None => (Vec::new(), true),
            },
            Err(err) => (Vec::new(), err.kind() != io::ErrorKind::NotFound),
        };
        let missions = self
            .slots
            .iter()
            .enumerate()
            .filter_map(|(i, &name)| {
                Some(Mission {
                    name: name?.to_owned(),
                    complete: complete.get(i) == Some(&true),
                })
            })
            .collect();
        Campaign {
            name: self.name.to_owned(),
            missions,
            unreadable,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(ids: &str, states: &[u32]) -> Vec<u8> {
        let mut bytes = 0u32.to_le_bytes().to_vec();
        bytes.extend((ids.encode_utf16().count() as u16).to_le_bytes());
        bytes.extend(ids.encode_utf16().flat_map(u16::to_le_bytes));
        bytes.extend(1u32.to_le_bytes());
        for state in states {
            bytes.extend(0u32.to_le_bytes());
            bytes.extend(state.to_le_bytes());
        }
        bytes.extend(1u32.to_le_bytes());
        bytes
    }

    #[test]
    fn new_profiles_have_no_confirmed_wins() {
        for (layout, count) in CAMPAIGNS.iter().zip([12, 12, 2]) {
            let campaign = layout.campaign(Err(io::ErrorKind::NotFound.into()));
            assert!(!campaign.unreadable);
            assert_eq!(campaign.missions.len(), count);
            assert!(campaign.missions.iter().all(|m| !m.complete));
            assert!(
                layout
                    .campaign(Err(io::ErrorKind::PermissionDenied.into()))
                    .unreadable
            );
        }
    }

    #[test]
    fn cinematic_slots_never_count_as_mission_wins() {
        for (layout, cinematics, victory, title) in [
            (&CAMPAIGNS[0], [0, 6, 11, 15], 12, "Fall of Berlin"),
            (&CAMPAIGNS[1], [0, 9, 12, 15], 13, "Assault on Midway"),
        ] {
            let mut states = [1; 16];
            states[1] = 0;
            for index in cinematics {
                states[index] = 2;
            }
            states[victory] = 2;
            let campaign = layout.campaign(Ok(record(layout.ids, &states)));
            assert!(!campaign.unreadable);
            let wins: Vec<_> = campaign
                .missions
                .iter()
                .filter(|m| m.complete)
                .map(|m| m.name.as_str())
                .collect();
            assert_eq!(wins, [title]);
        }
    }

    #[test]
    fn tutorial_requires_a_complete_matching_record() {
        let layout = &CAMPAIGNS[2];
        let bytes = record("CAMPAIGN_AA_TUTORIAL", &[2, 0]);
        assert_eq!(bytes.len(), 70);
        assert_eq!(layout.decode(&bytes).unwrap(), [true, false]);
        for len in 0..bytes.len() {
            assert!(layout.decode(&bytes[..len]).is_none());
        }
        for invalid in [
            record("campaign_aa_allies", &[2, 2]),
            record(layout.ids, &[2, 3]),
            record(layout.ids, &[2, 2, 2]),
        ] {
            let campaign = layout.campaign(Ok(invalid));
            assert!(campaign.unreadable);
            assert!(campaign.missions.iter().all(|m| !m.complete));
        }
    }
}
