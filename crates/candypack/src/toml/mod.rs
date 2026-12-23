#![forbid(unsafe_code)]

//! TOML 1.0.0 compliant serializer and deserializer.

mod parser;
mod ser;

use crate::error::Result;
use crate::reflect::{Pack, Peek, Unpack, unpack_root};

/// Deserializes a TOML 1.0.0 document into any [`Unpack`] type.
pub fn from_str<T: Unpack>(input: &str) -> Result<T> {
    let val = parser::parse_document(input)?;
    unpack_root(|slot| crate::convert::write_value_to_slot(val, slot))
}

/// Serializes any [`Pack`] value into a TOML string.
pub fn to_string<T: Pack>(value: &T) -> Result<String> {
    to_string_pretty(value)
}

/// Serializes any [`Pack`] value into a clean, human-readable TOML document
/// (scalars first, `[tables]` and `[[array_of_tables]]` after).
pub fn to_string_pretty<T: Pack>(value: &T) -> Result<String> {
    let val = crate::convert::peek_to_value(Peek::new(value))?;
    ser::serialize_document(&val)
}
