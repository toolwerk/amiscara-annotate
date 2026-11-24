//! Reading helpers so that the reader accepts and rejects the same values as the JSON
//! Schema: whole numbers also in float notation (`1.0`, `1e3`), and no `null` in
//! optional fields.

use std::fmt;

use serde::de::{self, Deserialize, Deserializer, Visitor};

/// A whole number from 0 to `2^53 - 1`, also written as float (`4715.0`, `1e3`), as JSON
/// Schema counts those as integers too.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct WholeNumber(pub(crate) u64);

/// Largest whole number every JSON reader reads exactly.
pub(crate) const MAX_SAFE_INTEGER: u64 = (1 << 53) - 1;

impl<'de> Deserialize<'de> for WholeNumber {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct WholeVisitor;

        impl Visitor<'_> for WholeVisitor {
            type Value = WholeNumber;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a whole number from 0 to 2^53 - 1")
            }

            fn visit_u64<E: de::Error>(self, value: u64) -> Result<WholeNumber, E> {
                if value > MAX_SAFE_INTEGER {
                    return Err(E::custom(format!("{value} above 2^53 - 1")));
                }
                Ok(WholeNumber(value))
            }

            fn visit_i64<E: de::Error>(self, value: i64) -> Result<WholeNumber, E> {
                u64::try_from(value)
                    .map_err(|_| E::custom(format!("{value} below 0")))
                    .and_then(|value| self.visit_u64(value))
            }

            #[allow(
                clippy::cast_possible_truncation,
                clippy::cast_sign_loss,
                clippy::cast_precision_loss,
                reason = "checked: whole, from 0 and at most 2^53 - 1, so exact"
            )]
            fn visit_f64<E: de::Error>(self, value: f64) -> Result<WholeNumber, E> {
                if value.fract() != 0.0 || !(0.0..=MAX_SAFE_INTEGER as f64).contains(&value) {
                    return Err(E::custom(format!(
                        "{value} is not a whole number from 0 to 2^53 - 1"
                    )));
                }
                Ok(WholeNumber(value as u64))
            }
        }

        deserializer.deserialize_any(WholeVisitor)
    }
}

/// Reads a whole number up to `max` ([`WholeNumber`]).
pub(crate) fn whole_up_to<'de, D: Deserializer<'de>>(
    deserializer: D,
    max: u64,
) -> Result<u64, D::Error> {
    let WholeNumber(value) = WholeNumber::deserialize(deserializer)?;
    if value > max {
        return Err(de::Error::custom(format!("{value} above {max}")));
    }
    Ok(value)
}

/// `u64` up to `2^53 - 1` as [`WholeNumber`].
pub(crate) fn whole_u64<'de, D: Deserializer<'de>>(deserializer: D) -> Result<u64, D::Error> {
    whole_up_to(deserializer, MAX_SAFE_INTEGER)
}

/// `u32` as [`WholeNumber`].
pub(crate) fn whole_u32<'de, D: Deserializer<'de>>(deserializer: D) -> Result<u32, D::Error> {
    let value = whole_up_to(deserializer, u64::from(u32::MAX))?;
    u32::try_from(value).map_err(de::Error::custom)
}

/// A `u32` that also reads float notation, for arrays.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct WholeU32(pub(crate) u32);

impl<'de> Deserialize<'de> for WholeU32 {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        whole_u32(deserializer).map(Self)
    }
}

/// `[u32; 2]` with [`WholeU32`] elements.
pub(crate) fn whole_u32_pair<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<[u32; 2], D::Error> {
    let [WholeU32(a), WholeU32(b)] = <[WholeU32; 2]>::deserialize(deserializer)?;
    Ok([a, b])
}

/// An optional field that may be missing but not `null`. Use with `#[serde(default)]`.
pub(crate) fn not_null<'de, D, T>(deserializer: D) -> Result<Option<T>, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de>,
{
    T::deserialize(deserializer).map(Some)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(text: &str) -> Result<u64, serde_json::Error> {
        serde_json::from_str::<WholeNumber>(text).map(|WholeNumber(v)| v)
    }

    #[test]
    fn whole_numbers_also_in_float_notation() {
        assert_eq!(read("4715").ok(), Some(4715));
        assert_eq!(read("4715.0").ok(), Some(4715));
        assert_eq!(read("1e3").ok(), Some(1000));
        assert_eq!(read("-0.0").ok(), Some(0));
        assert_eq!(read("9007199254740991").ok(), Some(MAX_SAFE_INTEGER));
        for bad in [
            "4715.5",
            "-1",
            "9007199254740992",
            "9007199254740992.0",
            "18446744073709551616",
            "\"1\"",
            "null",
        ] {
            assert!(read(bad).is_err(), "{bad}");
        }
    }
}
