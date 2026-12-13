//! Original element Mind memory of targets its move could not reach: the
//! list at Mind+1B0 (head) / +1B4 (tail) of 0x18-byte records (+0 target
//! GTID, +4 world time, +8 other GTID, +C/+10 point, +14 next).
//!
//! * `530E00(object)`: the object's GTID (0 for null) is in the list,
//!   searched from the head ([`remembered`]).
//! * `532840(object, other)`: unless remembered, `530ED0` pushes a record
//!   at the head with the object's GTID (0 for null), the world time
//!   (`[B36534]+E0`), the other's GTID (0 for null) and the other's +20/+24
//!   or the null point `[B279C0]` ([`remember`]).
use serde::{Deserialize, Serialize};

/// One record of the list.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct UnreachableRecord {
    pub gtid: u32,
    pub time: u32,
    pub other: u32,
    pub point: [u32; 2],
}

/// `530E00`: `gtid` (the object's +14, 0 for a null object) is remembered.
pub fn remembered(list: &[UnreachableRecord], gtid: u32) -> bool {
    list.iter().any(|r| r.gtid == gtid)
}

/// 531DE0..531EAC. A target is available again after the timeout, when
/// the specific thing in the way disappears, or when that thing has moved
/// more than one ground unit. A tile collision has no thing to monitor.
pub fn expire(
    list: &mut Vec<UnreachableRecord>,
    now: f32,
    seconds: f32,
    mut position: impl FnMut(u32) -> Option<[u32; 2]>,
) {
    list.retain(|r| {
        // The x87 comparison uses the sum before a binary32 store. The
        // entry survives at the exact expiry time and distance boundary.
        if f64::from(f32::from_bits(r.time)) + f64::from(seconds) < f64::from(now) {
            return false;
        }
        if r.other == 0 {
            return true;
        }
        let Some(point) = position(r.other) else { return false };
        let [x, y] = point.map(|v| f64::from(f32::from_bits(v)));
        let [ox, oy] = r.point.map(|v| f64::from(f32::from_bits(v)));
        (x - ox) * (x - ox) + (y - oy) * (y - oy) <= 1.0
    });
}

#[test]
fn blocked_routes_reopen_on_motion_removal_or_timeout() {
    let mut list = Vec::new();
    let start = 10.0_f32.to_bits();
    for (target, other) in [(9, 1), (10, 2), (11, 3)] {
        remember(&mut list, target, start, Some((other, [0; 2])), [0; 2]);
    }
    remember(&mut list, 12, start, None, [0; 2]);
    expire(&mut list, 15.0, 5.0, |id| match id {
        1 => Some([1.0_f32.to_bits(), 0]),
        2 => Some([0.8_f32.to_bits(); 2]),
        3 => None,
        _ => panic!("a tile has no object"),
    });
    assert!(remembered(&list, 9));
    assert!(!remembered(&list, 10));
    assert!(!remembered(&list, 11));
    assert!(remembered(&list, 12));
    expire(&mut list, 15.0625, 5.0, |_| unreachable!());
    assert!(list.is_empty());
}

/// `532840(object, other)`. `list` is head first; `other` is the other
/// object's GTID and +20/+24 position.
pub fn remember(
    list: &mut Vec<UnreachableRecord>,
    gtid: u32,
    now: u32,
    other: Option<(u32, [u32; 2])>,
    null_point: [u32; 2],
) {
    if remembered(list, gtid) {
        return;
    }
    let (other, point) = other.unwrap_or((0, null_point));
    list.insert(
        0,
        UnreachableRecord {
            gtid,
            time: now,
            other,
            point,
        },
    );
}
