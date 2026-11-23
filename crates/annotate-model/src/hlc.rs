//! Hybrid Logical Clock: orders changes of all devices, also with a wrong wall clock.
//!
//! Written as `[millis, counter, "device"]`. Times are passed in by the caller; this
//! crate never reads the system time.

use std::fmt;

use serde::de::{self, IgnoredAny, SeqAccess, Visitor};
use serde::ser::SerializeTuple;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::id::DeviceId;
use crate::serde_util::{WholeNumber, WholeU32};

/// Largest millisecond value of a clock, `2^53 - 1`, so that every JSON reader reads the
/// number exactly.
pub const MAX_HLC_MILLIS: u64 = (1 << 53) - 1;

/// One time of the clock. Orders by milliseconds, then counter, then device id, so two
/// changes never have the same place.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Hlc {
    /// Milliseconds since 1970, from the wall clock or taken over from a later change.
    pub millis: u64,
    /// Counts changes within the same millisecond.
    pub counter: u32,
    /// The device that made the change.
    pub device: DeviceId,
}

impl Serialize for Hlc {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut tuple = serializer.serialize_tuple(3)?;
        tuple.serialize_element(&self.millis)?;
        tuple.serialize_element(&self.counter)?;
        tuple.serialize_element(&self.device)?;
        tuple.end()
    }
}

impl<'de> Deserialize<'de> for Hlc {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct HlcVisitor;

        impl<'de> Visitor<'de> for HlcVisitor {
            type Value = Hlc;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("an array [millis, counter, device]")
            }

            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Hlc, A::Error> {
                // Whole numbers also in float notation, as the JSON Schema takes them.
                let WholeNumber(millis) = seq
                    .next_element()?
                    .ok_or_else(|| de::Error::invalid_length(0, &self))?;
                let WholeU32(counter) = seq
                    .next_element()?
                    .ok_or_else(|| de::Error::invalid_length(1, &self))?;
                let device: DeviceId = seq
                    .next_element()?
                    .ok_or_else(|| de::Error::invalid_length(2, &self))?;
                if seq.next_element::<IgnoredAny>()?.is_some() {
                    return Err(de::Error::invalid_length(4, &self));
                }
                if millis > MAX_HLC_MILLIS {
                    return Err(de::Error::custom(format!(
                        "clock milliseconds {millis} above 2^53 - 1"
                    )));
                }
                Ok(Hlc {
                    millis,
                    counter,
                    device,
                })
            }
        }

        deserializer.deserialize_seq(HlcVisitor)
    }
}

/// Error of the clock.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HlcError {
    /// The time would exceed [`MAX_HLC_MILLIS`].
    OutOfRange,
}

impl fmt::Display for HlcError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::OutOfRange => f.write_str("clock time above 2^53 - 1 milliseconds"),
        }
    }
}

impl std::error::Error for HlcError {}

/// The clock of one device. Gives each own change a time later than every change it has
/// written or observed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HlcClock {
    device: DeviceId,
    /// Milliseconds and counter of the latest time, `None` before the first change.
    last: Option<(u64, u32)>,
}

impl HlcClock {
    /// A clock for a device without earlier changes.
    #[must_use]
    pub const fn new(device: DeviceId) -> Self {
        Self { device, last: None }
    }

    /// Continues after `last`, the time of the device's latest change (for example the
    /// last line of its own log). The clock belongs to `last.device`.
    #[must_use]
    pub const fn resume(last: Hlc) -> Self {
        Self {
            device: last.device,
            last: Some((last.millis, last.counter)),
        }
    }

    /// The device of this clock.
    #[must_use]
    pub const fn device(&self) -> DeviceId {
        self.device
    }

    /// The latest time given out or observed, `None` before the first.
    #[must_use]
    pub fn last(&self) -> Option<Hlc> {
        self.last.map(|(millis, counter)| Hlc {
            millis,
            counter,
            device: self.device,
        })
    }

    /// The time for a new own change, with `wall_ms` as the current wall clock in
    /// milliseconds. Never earlier than the previous time, even if the wall clock went
    /// back. On error the clock stays unchanged.
    ///
    /// # Errors
    ///
    /// [`HlcError::OutOfRange`] if the time would exceed [`MAX_HLC_MILLIS`].
    pub fn tick(&mut self, wall_ms: u64) -> Result<Hlc, HlcError> {
        let next = match self.last {
            Some((millis, counter)) if millis >= wall_ms => bump(millis, counter),
            _ => (wall_ms, 0),
        };
        self.set(next)
    }

    /// Takes over the time of an accepted change of another device, so that every later
    /// own change orders after it (receive rule of the clock). The caller passes only
    /// changes it applies; lines too far in the future are filtered before (data concept,
    /// section 6.2). On error the clock stays unchanged.
    ///
    /// # Errors
    ///
    /// [`HlcError::OutOfRange`] if the time would exceed [`MAX_HLC_MILLIS`].
    pub fn observe(&mut self, remote: &Hlc, wall_ms: u64) -> Result<(), HlcError> {
        let (last_millis, last_counter) = self.last.unwrap_or((0, 0));
        let millis = last_millis.max(remote.millis).max(wall_ms);
        let has_last = self.last.is_some();
        let next = if has_last && millis == last_millis && millis == remote.millis {
            bump(millis, last_counter.max(remote.counter))
        } else if has_last && millis == last_millis {
            bump(millis, last_counter)
        } else if millis == remote.millis {
            bump(millis, remote.counter)
        } else {
            (millis, 0)
        };
        self.set(next).map(|_| ())
    }

    fn set(&mut self, (millis, counter): (u64, u32)) -> Result<Hlc, HlcError> {
        if millis > MAX_HLC_MILLIS {
            return Err(HlcError::OutOfRange);
        }
        self.last = Some((millis, counter));
        Ok(Hlc {
            millis,
            counter,
            device: self.device,
        })
    }
}

/// The next counter in the same millisecond; on overflow the next millisecond.
fn bump(millis: u64, counter: u32) -> (u64, u32) {
    match counter.checked_add(1) {
        Some(next) => (millis, next),
        None => (millis.saturating_add(1), 0),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn device(last: u8) -> DeviceId {
        format!("01937b00-0000-7000-8000-0000000000{last:02x}")
            .parse()
            .expect("device")
    }

    fn hlc(millis: u64, counter: u32, dev: u8) -> Hlc {
        Hlc {
            millis,
            counter,
            device: device(dev),
        }
    }

    #[test]
    fn orders_by_millis_then_counter_then_device() {
        let mut times = vec![
            hlc(2, 0, 1),
            hlc(1, 5, 2),
            hlc(1, 5, 1),
            hlc(1, 0, 9),
            hlc(2, 1, 0),
        ];
        times.sort();
        assert_eq!(
            times,
            vec![
                hlc(1, 0, 9),
                hlc(1, 5, 1),
                hlc(1, 5, 2),
                hlc(2, 0, 1),
                hlc(2, 1, 0),
            ]
        );
    }

    #[test]
    fn writes_and_reads_as_array() {
        let time = hlc(1_763_647_542_118, 3, 10);
        let json = serde_json::to_string(&time).expect("json");
        assert_eq!(
            json,
            r#"[1763647542118,3,"01937b00-0000-7000-8000-00000000000a"]"#
        );
        assert_eq!(serde_json::from_str::<Hlc>(&json).expect("back"), time);
    }

    #[test]
    fn reading_rejects_wrong_shape_and_range() {
        for text in [
            r#"[1,2]"#,
            r#"[1,2,"01937b00-0000-7000-8000-00000000000a",4]"#,
            r#"[9007199254740992,0,"01937b00-0000-7000-8000-00000000000a"]"#,
            r#"[-1,0,"01937b00-0000-7000-8000-00000000000a"]"#,
            r#"[1,4294967296,"01937b00-0000-7000-8000-00000000000a"]"#,
            r#"[1,0,"urn:uuid:01937b00-0000-7000-8000-00000000000a"]"#,
            r#"{"millis":1,"counter":0,"device":"01937b00-0000-7000-8000-00000000000a"}"#,
        ] {
            assert!(serde_json::from_str::<Hlc>(text).is_err(), "{text}");
        }
        assert!(
            serde_json::from_str::<Hlc>(
                r#"[9007199254740991,0,"01937b00-0000-7000-8000-00000000000a"]"#
            )
            .is_ok()
        );
    }

    #[test]
    fn tick_follows_the_wall_clock() {
        let mut clock = HlcClock::new(device(1));
        assert_eq!(clock.last(), None);
        assert_eq!(clock.tick(100), Ok(hlc(100, 0, 1)));
        assert_eq!(clock.tick(100), Ok(hlc(100, 1, 1)));
        assert_eq!(clock.tick(105), Ok(hlc(105, 0, 1)));
        assert_eq!(clock.last(), Some(hlc(105, 0, 1)));
    }

    #[test]
    fn tick_never_goes_back_when_the_wall_clock_does() {
        let mut clock = HlcClock::new(device(1));
        let first = clock.tick(1_000).expect("first");
        let second = clock.tick(10).expect("second");
        assert_eq!(second, hlc(1_000, 1, 1));
        assert!(second > first);
    }

    #[test]
    fn counter_overflow_moves_to_the_next_millisecond() {
        let mut clock = HlcClock::resume(hlc(50, u32::MAX, 1));
        assert_eq!(clock.tick(50), Ok(hlc(51, 0, 1)));
    }

    #[test]
    fn out_of_range_keeps_the_clock() {
        let mut clock = HlcClock::new(device(1));
        assert_eq!(clock.tick(MAX_HLC_MILLIS + 1), Err(HlcError::OutOfRange));
        assert_eq!(clock.last(), None);
        let mut full = HlcClock::resume(hlc(MAX_HLC_MILLIS, u32::MAX, 1));
        assert_eq!(full.tick(0), Err(HlcError::OutOfRange));
        assert_eq!(full.last(), Some(hlc(MAX_HLC_MILLIS, u32::MAX, 1)));
        let mut observer = HlcClock::new(device(1));
        assert_eq!(
            observer.observe(&hlc(MAX_HLC_MILLIS, u32::MAX, 2), 0),
            Err(HlcError::OutOfRange)
        );
        assert_eq!(observer.last(), None);
    }

    #[test]
    fn observe_orders_later_changes_after_the_remote_one() {
        // Remote ahead of the own clock and the wall clock.
        let mut clock = HlcClock::new(device(1));
        clock.tick(100).expect("tick");
        let remote = hlc(500, 7, 2);
        clock.observe(&remote, 200).expect("observe");
        assert_eq!(clock.last(), Some(hlc(500, 8, 1)));
        let next = clock.tick(200).expect("next");
        assert!(next > remote);
        assert_eq!(next, hlc(500, 9, 1));

        // Same millisecond as the own clock: the larger counter wins.
        let mut same = HlcClock::resume(hlc(500, 3, 1));
        same.observe(&hlc(500, 10, 2), 0).expect("observe");
        assert_eq!(same.last(), Some(hlc(500, 11, 1)));

        // Own clock ahead: only the counter moves.
        let mut ahead = HlcClock::resume(hlc(900, 2, 1));
        ahead.observe(&hlc(500, 10, 2), 0).expect("observe");
        assert_eq!(ahead.last(), Some(hlc(900, 3, 1)));

        // Wall clock ahead of both: counter starts at 0.
        let mut wall = HlcClock::resume(hlc(100, 2, 1));
        wall.observe(&hlc(200, 10, 2), 300).expect("observe");
        assert_eq!(wall.last(), Some(hlc(300, 0, 1)));
        assert!(wall.tick(300).expect("tick") > hlc(200, 10, 2));
    }

    #[test]
    fn observe_on_a_new_clock_takes_the_remote_time() {
        let mut clock = HlcClock::new(device(1));
        clock.observe(&hlc(0, 4, 2), 0).expect("observe");
        assert_eq!(clock.last(), Some(hlc(0, 5, 1)));
    }
}
