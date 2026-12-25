//! Conversions between model values and what SQLite stores.

use crate::{Result, StoreError};
use serde::{Serialize, de::DeserializeOwned, de::Error as _};

pub(crate) fn to_json<T: Serialize + ?Sized>(value: &T) -> Result<String> {
    Ok(serde_json::to_string(value)?)
}

pub(crate) fn from_json<T: DeserializeOwned>(text: &str) -> Result<T> {
    Ok(serde_json::from_str(text)?)
}

/// The `snake_case` name serde gives a unit enum variant, e.g. `needs_approval`.
pub(crate) fn tag<T: Serialize>(value: &T) -> Result<String> {
    match serde_json::to_value(value)? {
        serde_json::Value::String(name) => Ok(name),
        other => Err(corrupt(format!(
            "expected a plain variant name, got {other}"
        ))),
    }
}

/// A name this version does not know is an error here, not an `Unknown` to work with.
pub(crate) fn untag<T: Serialize + DeserializeOwned>(name: &str) -> Result<T> {
    let value = serde_json::from_value(serde_json::Value::String(name.to_owned()))?;
    if rustycrew_proto::version::is_known(&value) {
        Ok(value)
    } else {
        Err(corrupt(format!("{name} is not known to this version")))
    }
}

/// A stored value that cannot be turned back into the model.
pub(crate) fn corrupt(message: impl std::fmt::Display) -> StoreError {
    StoreError::Decode(serde_json::Error::custom(message))
}

/// SQLite integers are signed 64 bits. Larger values are saturated, not wrapped.
pub(crate) fn db_int(value: u64) -> i64 {
    i64::try_from(value).unwrap_or(i64::MAX)
}

pub(crate) fn from_db_int(column: &str, value: i64) -> Result<u64> {
    u64::try_from(value).map_err(|_| corrupt(format!("{column} is negative: {value}")))
}

pub(crate) fn new_id() -> String {
    uuid::Uuid::new_v4().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustycrew_proto::ThreadStatus;

    #[test]
    fn variant_names_round_trip() {
        assert_eq!(
            tag(&ThreadStatus::NeedsApproval).expect("tag"),
            "needs_approval"
        );
        let back: ThreadStatus = untag("needs_approval").expect("untag");
        assert_eq!(back, ThreadStatus::NeedsApproval);
    }

    #[test]
    fn an_unknown_variant_is_a_decode_error() {
        let err = untag::<ThreadStatus>("sleeping").expect_err("unknown");
        assert!(matches!(err, StoreError::Decode(_)));
    }

    #[test]
    fn big_numbers_saturate() {
        assert_eq!(db_int(u64::MAX), i64::MAX);
        assert_eq!(db_int(5), 5);
        assert!(from_db_int("size", -1).is_err());
    }
}
