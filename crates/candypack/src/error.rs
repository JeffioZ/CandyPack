#![forbid(unsafe_code)]

use std::fmt;

/// Category of a serialization or deserialization error.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ErrorKind {
    Syntax,
    Eof,
    TypeMismatch,
    OutOfRange,
    MissingField,
    UnknownField,
    UnknownVariant,
    DuplicateKey,
    DepthExceeded,
    NonFiniteFloat,
    InvalidUtf8,
    UnsupportedValue,
    Custom,
}

/// Unified error type returned by all CandyPack JSON, TOML, and Value operations.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Error {
    kind: ErrorKind,
    message: String,
    line: Option<usize>,
    col: Option<usize>,
    path: String,
}

impl Error {
    pub fn new(kind: ErrorKind, message: impl Into<String>) -> Self {
        Self {
            kind,
            message: message.into(),
            line: None,
            col: None,
            path: String::new(),
        }
    }

    pub fn syntax(message: impl Into<String>, line: usize, col: usize) -> Self {
        Self {
            kind: ErrorKind::Syntax,
            message: message.into(),
            line: Some(line),
            col: Some(col),
            path: String::new(),
        }
    }

    pub fn eof(line: usize, col: usize) -> Self {
        Self {
            kind: ErrorKind::Eof,
            message: "unexpected end of input".to_string(),
            line: Some(line),
            col: Some(col),
            path: String::new(),
        }
    }

    pub fn custom(message: impl Into<String>) -> Self {
        Self::new(ErrorKind::Custom, message)
    }

    pub fn with_pos(mut self, line: usize, col: usize) -> Self {
        if self.line.is_none() {
            self.line = Some(line);
            self.col = Some(col);
        }
        self
    }

    pub fn prepend_field(mut self, field: &str) -> Self {
        if self.path.is_empty() {
            self.path.push_str(field);
        } else if self.path.starts_with('[') {
            self.path.insert_str(0, field);
        } else {
            self.path.insert(0, '.');
            self.path.insert_str(0, field);
        }
        self
    }

    pub fn prepend_index(mut self, index: usize) -> Self {
        let prefix = format!("[{index}]");
        if self.path.is_empty() || self.path.starts_with('[') {
            self.path.insert_str(0, &prefix);
        } else {
            self.path.insert(0, '.');
            self.path.insert_str(0, &prefix);
        }
        self
    }

    pub fn kind(&self) -> ErrorKind {
        self.kind
    }

    pub fn line(&self) -> Option<usize> {
        self.line
    }

    pub fn col(&self) -> Option<usize> {
        self.col
    }

    pub fn path(&self) -> &str {
        &self.path
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if !self.path.is_empty() {
            write!(f, "{}: ", self.path)?;
        }
        f.write_str(&self.message)?;
        if let (Some(line), Some(col)) = (self.line, self.col) {
            write!(f, " at line {line}, column {col}")?;
        }
        Ok(())
    }
}

impl std::error::Error for Error {}

pub type Result<T> = std::result::Result<T, Error>;
