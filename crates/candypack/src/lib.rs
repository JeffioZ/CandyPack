//! **CandyPack** — ultra-compact, zero-monomorphization-bloat TOML + JSON
//! reflection serialization library.

pub mod convert;
pub mod error;
#[cfg(feature = "json")]
pub mod json;
pub mod reflect;
#[cfg(feature = "toml")]
pub mod toml;
mod util;
pub mod value;

#[cfg(feature = "derive")]
pub use candypack_derive::{CandyPack, Pack, Unpack};
pub use error::{Error, ErrorKind, Result};
pub use reflect::{Pack, Peek, Reflect, Slot, Unpack};
#[cfg(feature = "toml-datetime")]
pub use value::{Datetime, DatetimeKind};
pub use value::{Table, Value};
