#![forbid(unsafe_code)]

use std::collections::BTreeMap;
use std::ops::Index;

/// Ordered key-value map backing both JSON objects and TOML tables.
pub type Table = BTreeMap<String, Value>;

/// Optional TOML 1.0 date/time value (enabled via `toml-datetime` feature).
#[cfg(feature = "toml-datetime")]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Datetime {
    pub raw: String,
    pub kind: DatetimeKind,
}

#[cfg(feature = "toml-datetime")]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DatetimeKind {
    OffsetDateTime,
    LocalDateTime,
    LocalDate,
    LocalTime,
}

/// Unified dynamic value shared across JSON and TOML.
#[derive(Debug, Clone, Default, PartialEq)]
pub enum Value {
    #[default]
    Null,
    Bool(bool),
    Int(i64),
    Uint(u64),
    Float(f64),
    Str(String),
    Array(Vec<Value>),
    Table(Table),
    #[cfg(feature = "toml-datetime")]
    Datetime(Datetime),
}

static NULL_VALUE: Value = Value::Null;

impl Value {
    #[inline]
    pub fn is_null(&self) -> bool {
        matches!(self, Self::Null)
    }

    #[inline]
    pub fn is_bool(&self) -> bool {
        matches!(self, Self::Bool(_))
    }

    #[inline]
    pub fn is_str(&self) -> bool {
        matches!(self, Self::Str(_))
    }

    #[inline]
    pub fn is_array(&self) -> bool {
        matches!(self, Self::Array(_))
    }

    #[inline]
    pub fn is_table(&self) -> bool {
        matches!(self, Self::Table(_))
    }

    #[inline]
    pub fn is_object(&self) -> bool {
        self.is_table()
    }

    #[inline]
    pub fn as_bool(&self) -> Option<bool> {
        match *self {
            Self::Bool(b) => Some(b),
            _ => None,
        }
    }

    #[inline]
    pub fn as_i64(&self) -> Option<i64> {
        match *self {
            Self::Int(i) => Some(i),
            Self::Uint(u) => i64::try_from(u).ok(),
            _ => None,
        }
    }

    #[inline]
    pub fn as_u64(&self) -> Option<u64> {
        match *self {
            Self::Uint(u) => Some(u),
            Self::Int(i) => u64::try_from(i).ok(),
            _ => None,
        }
    }

    #[inline]
    pub fn as_f64(&self) -> Option<f64> {
        match *self {
            Self::Float(f) => Some(f),
            Self::Int(i) => Some(i as f64),
            Self::Uint(u) => Some(u as f64),
            _ => None,
        }
    }

    #[inline]
    pub fn as_str(&self) -> Option<&str> {
        match self {
            Self::Str(s) => Some(s.as_str()),
            _ => None,
        }
    }

    #[inline]
    pub fn as_array(&self) -> Option<&[Value]> {
        match self {
            Self::Array(a) => Some(a.as_slice()),
            _ => None,
        }
    }

    #[inline]
    pub fn as_array_mut(&mut self) -> Option<&mut Vec<Value>> {
        match self {
            Self::Array(a) => Some(a),
            _ => None,
        }
    }

    #[inline]
    pub fn as_table(&self) -> Option<&Table> {
        match self {
            Self::Table(t) => Some(t),
            _ => None,
        }
    }

    #[inline]
    pub fn as_table_mut(&mut self) -> Option<&mut Table> {
        match self {
            Self::Table(t) => Some(t),
            _ => None,
        }
    }

    /// Alias of [`Value::as_table`] for `serde_json::Value` ergonomics.
    #[inline]
    pub fn as_object(&self) -> Option<&Table> {
        self.as_table()
    }

    /// Alias of [`Value::as_table_mut`] for `serde_json::Value` ergonomics.
    #[inline]
    pub fn as_object_mut(&mut self) -> Option<&mut Table> {
        self.as_table_mut()
    }

    #[inline]
    pub fn get(&self, key: &str) -> Option<&Value> {
        self.as_table().and_then(|t| t.get(key))
    }

    #[inline]
    pub fn get_mut(&mut self, key: &str) -> Option<&mut Value> {
        self.as_table_mut().and_then(|t| t.get_mut(key))
    }

    #[inline]
    pub fn get_index(&self, idx: usize) -> Option<&Value> {
        self.as_array().and_then(|a| a.get(idx))
    }
}

impl Index<&str> for Value {
    type Output = Value;
    fn index(&self, key: &str) -> &Self::Output {
        self.get(key).unwrap_or(&NULL_VALUE)
    }
}

impl Index<usize> for Value {
    type Output = Value;
    fn index(&self, idx: usize) -> &Self::Output {
        self.get_index(idx).unwrap_or(&NULL_VALUE)
    }
}

impl From<bool> for Value {
    fn from(v: bool) -> Self {
        Self::Bool(v)
    }
}

impl From<i32> for Value {
    fn from(v: i32) -> Self {
        Self::Int(i64::from(v))
    }
}

impl From<i64> for Value {
    fn from(v: i64) -> Self {
        Self::Int(v)
    }
}

impl From<u32> for Value {
    fn from(v: u32) -> Self {
        Self::Uint(u64::from(v))
    }
}

impl From<u64> for Value {
    fn from(v: u64) -> Self {
        Self::Uint(v)
    }
}

impl From<usize> for Value {
    fn from(v: usize) -> Self {
        Self::Uint(v as u64)
    }
}

impl From<f32> for Value {
    fn from(v: f32) -> Self {
        Self::Float(f64::from(v))
    }
}

impl From<f64> for Value {
    fn from(v: f64) -> Self {
        Self::Float(v)
    }
}

impl From<&str> for Value {
    fn from(v: &str) -> Self {
        Self::Str(v.to_string())
    }
}

impl From<String> for Value {
    fn from(v: String) -> Self {
        Self::Str(v)
    }
}

impl From<&String> for Value {
    fn from(v: &String) -> Self {
        Self::Str(v.clone())
    }
}

impl From<std::borrow::Cow<'_, str>> for Value {
    fn from(v: std::borrow::Cow<'_, str>) -> Self {
        Self::Str(v.into_owned())
    }
}

impl From<&[u8]> for Value {
    fn from(v: &[u8]) -> Self {
        Self::Array(v.iter().map(|&b| Self::Uint(u64::from(b))).collect())
    }
}

impl From<&Vec<u8>> for Value {
    fn from(v: &Vec<u8>) -> Self {
        Self::from(v.as_slice())
    }
}

impl From<Vec<Value>> for Value {
    fn from(v: Vec<Value>) -> Self {
        Self::Array(v)
    }
}

impl From<Table> for Value {
    fn from(v: Table) -> Self {
        Self::Table(v)
    }
}

impl<T: Into<Value>> From<Option<T>> for Value {
    fn from(v: Option<T>) -> Self {
        match v {
            Some(inner) => inner.into(),
            None => Self::Null,
        }
    }
}

impl<T: Clone + Into<Value>> From<&Option<T>> for Value {
    fn from(v: &Option<T>) -> Self {
        match v {
            Some(inner) => inner.clone().into(),
            None => Self::Null,
        }
    }
}

/// Lightweight JSON value construction macro (`candypack::json!`).
#[macro_export]
macro_rules! json {
    (null) => {
        $crate::Value::Null
    };
    (true) => {
        $crate::Value::Bool(true)
    };
    (false) => {
        $crate::Value::Bool(false)
    };
    ([ $($elem:tt)* ]) => {{
        let mut _arr = ::std::vec::Vec::new();
        $crate::__json_array!(_arr; $($elem)*);
        $crate::Value::Array(_arr)
    }};
    ({ $($body:tt)* }) => {{
        let mut _map = $crate::Table::new();
        $crate::__json_object!(_map; $($body)*);
        $crate::Value::Table(_map)
    }};
    ($other:expr) => {
        $crate::Value::from($other)
    };
}

#[doc(hidden)]
#[macro_export]
macro_rules! __json_array {
    ($arr:ident;) => {};
    ($arr:ident; null $(, $($rest:tt)*)?) => {
        $arr.push($crate::Value::Null);
        $($crate::__json_array!($arr; $($rest)*);)?
    };
    ($arr:ident; { $($sub:tt)* } $(, $($rest:tt)*)?) => {
        $arr.push($crate::json!({ $($sub)* }));
        $($crate::__json_array!($arr; $($rest)*);)?
    };
    ($arr:ident; [ $($sub:tt)* ] $(, $($rest:tt)*)?) => {
        $arr.push($crate::json!([ $($sub)* ]));
        $($crate::__json_array!($arr; $($rest)*);)?
    };
    ($arr:ident; $elem:expr $(, $($rest:tt)*)?) => {
        $arr.push($crate::json!($elem));
        $($crate::__json_array!($arr; $($rest)*);)?
    };
}

#[doc(hidden)]
#[macro_export]
macro_rules! __json_object {
    ($map:ident;) => {};
    ($map:ident; $key:tt : null $(, $($rest:tt)*)?) => {
        $map.insert(::std::string::String::from($key), $crate::Value::Null);
        $($crate::__json_object!($map; $($rest)*);)?
    };
    ($map:ident; $key:tt : { $($sub:tt)* } $(, $($rest:tt)*)?) => {
        $map.insert(::std::string::String::from($key), $crate::json!({ $($sub)* }));
        $($crate::__json_object!($map; $($rest)*);)?
    };
    ($map:ident; $key:tt : [ $($sub:tt)* ] $(, $($rest:tt)*)?) => {
        $map.insert(::std::string::String::from($key), $crate::json!([ $($sub)* ]));
        $($crate::__json_object!($map; $($rest)*);)?
    };
    ($map:ident; $key:tt : $val:expr $(, $($rest:tt)*)?) => {
        $map.insert(::std::string::String::from($key), $crate::json!($val));
        $($crate::__json_object!($map; $($rest)*);)?
    };
}
