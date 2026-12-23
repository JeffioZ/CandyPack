#![forbid(unsafe_code)]

//! RFC 8259 compliant JSON serializer and deserializer.

mod de;
mod ser;

use crate::error::{Error, ErrorKind, Result};
use crate::reflect::{Pack, Peek, Unpack, unpack_root};

/// Deserializes a JSON string into any [`Unpack`] type.
pub fn from_str<T: Unpack>(input: &str) -> Result<T> {
    unpack_root(|slot| de::deserialize_str(input, slot))
}

/// Deserializes a UTF-8 JSON byte slice into any [`Unpack`] type.
pub fn from_slice<T: Unpack>(input: &[u8]) -> Result<T> {
    let s = std::str::from_utf8(input)
        .map_err(|_| Error::new(ErrorKind::InvalidUtf8, "input is not valid UTF-8"))?;
    from_str(s)
}

/// Serializes any [`Pack`] value into a compact JSON string.
pub fn to_string<T: Pack>(value: &T) -> Result<String> {
    let mut out = String::with_capacity(128);
    ser::serialize_peek(Peek::new(value), &mut out, false, 0)?;
    Ok(out)
}

/// Serializes any [`Pack`] value into a 2-space indented pretty JSON string.
pub fn to_string_pretty<T: Pack>(value: &T) -> Result<String> {
    let mut out = String::with_capacity(256);
    ser::serialize_peek(Peek::new(value), &mut out, true, 0)?;
    Ok(out)
}

/// Serializes any [`Pack`] value into a compact UTF-8 JSON byte vector.
pub fn to_vec<T: Pack>(value: &T) -> Result<Vec<u8>> {
    Ok(to_string(value)?.into_bytes())
}

#[cfg(feature = "io")]
pub fn from_reader<R: std::io::Read, T: Unpack>(mut reader: R) -> Result<T> {
    let mut buf = String::new();
    reader
        .read_to_string(&mut buf)
        .map_err(|e| Error::custom(e.to_string()))?;
    from_str(&buf)
}

#[cfg(feature = "io")]
pub fn to_writer<W: std::io::Write, T: Pack>(mut writer: W, value: &T) -> Result<()> {
    let s = to_string(value)?;
    writer
        .write_all(s.as_bytes())
        .map_err(|e| Error::custom(e.to_string()))
}

#[cfg(feature = "io")]
pub fn to_writer_pretty<W: std::io::Write, T: Pack>(mut writer: W, value: &T) -> Result<()> {
    let s = to_string_pretty(value)?;
    writer
        .write_all(s.as_bytes())
        .map_err(|e| Error::custom(e.to_string()))
}
