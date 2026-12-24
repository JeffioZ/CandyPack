#![forbid(unsafe_code)]

#[cfg(any(feature = "json", feature = "toml"))]
use crate::error::{Error, ErrorKind, Result};

/// Maximum nesting depth allowed when parsing JSON or TOML to prevent stack overflow.
#[cfg(any(feature = "json", feature = "toml"))]
pub const MAX_DEPTH: usize = 128;

/// Byte cursor over a UTF-8 string slice with lazy line/column computation.
#[cfg(any(feature = "json", feature = "toml"))]
#[derive(Clone, Copy)]
pub(crate) struct Cursor<'a> {
    src: &'a str,
    bytes: &'a [u8],
    pos: usize,
}

#[cfg(any(feature = "json", feature = "toml"))]
impl<'a> Cursor<'a> {
    #[inline]
    pub fn new(src: &'a str) -> Self {
        Self {
            src,
            bytes: src.as_bytes(),
            pos: 0,
        }
    }

    #[inline]
    pub fn src(&self) -> &'a str {
        self.src
    }

    #[inline]
    pub fn pos(&self) -> usize {
        self.pos
    }

    #[cfg(feature = "toml")]
    #[inline]
    pub fn set_pos(&mut self, pos: usize) {
        self.pos = pos;
    }

    #[inline]
    pub fn remaining(&self) -> &'a str {
        &self.src[self.pos..]
    }

    #[inline]
    pub fn is_eof(&self) -> bool {
        self.pos >= self.bytes.len()
    }

    #[inline]
    pub fn peek(&self) -> Option<u8> {
        self.bytes.get(self.pos).copied()
    }

    #[inline]
    pub fn peek_at(&self, offset: usize) -> Option<u8> {
        self.bytes.get(self.pos + offset).copied()
    }

    #[inline]
    pub fn bump(&mut self) -> Option<u8> {
        let b = self.bytes.get(self.pos).copied()?;
        self.pos += 1;
        Some(b)
    }

    #[inline]
    pub fn advance(&mut self, n: usize) {
        self.pos += n;
    }

    #[inline]
    pub fn slice(&self, start: usize, end: usize) -> &'a str {
        &self.src[start..end]
    }

    /// Computes 1-based `(line, col)` lazily on error paths so the hot path stays fast.
    pub fn line_col(&self) -> (usize, usize) {
        let mut line = 1usize;
        let mut col = 1usize;
        let prefix = &self.src[..self.pos.min(self.src.len())];
        for ch in prefix.chars() {
            if ch == '\n' {
                line += 1;
                col = 1;
            } else {
                col += 1;
            }
        }
        (line, col)
    }

    pub fn syntax_err(&self, msg: impl Into<String>) -> Error {
        let (line, col) = self.line_col();
        Error::syntax(msg, line, col)
    }

    pub fn eof_err(&self) -> Error {
        let (line, col) = self.line_col();
        Error::eof(line, col)
    }
}

/// Parses 4 or 8 hex digits into a `u32`.
#[cfg(any(feature = "json", feature = "toml"))]
pub(crate) fn parse_hex(cur: &mut Cursor<'_>, digits: usize) -> Result<u32> {
    let mut val = 0u32;
    for _ in 0..digits {
        let b = cur.bump().ok_or_else(|| cur.eof_err())?;
        let d = match b {
            b'0'..=b'9' => (b - b'0') as u32,
            b'a'..=b'f' => (b - b'a' + 10) as u32,
            b'A'..=b'F' => (b - b'A' + 10) as u32,
            _ => return Err(cur.syntax_err("invalid hex digit in unicode escape")),
        };
        val = (val << 4) | d;
    }
    Ok(val)
}

/// Writes a JSON/TOML-escaped quoted string into `out`.
#[cfg(any(feature = "json", feature = "toml"))]
pub(crate) fn write_escaped_str(out: &mut String, s: &str) {
    out.push('"');
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\u{08}' => out.push_str("\\b"),
            '\u{0C}' => out.push_str("\\f"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 || c as u32 == 0x7F => {
                use std::fmt::Write;
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

/// Checks recursion depth against `MAX_DEPTH`.
#[cfg(any(feature = "json", feature = "toml"))]
#[inline]
pub(crate) fn check_depth(depth: usize) -> Result<()> {
    if depth > MAX_DEPTH {
        Err(Error::new(
            ErrorKind::DepthExceeded,
            "maximum nesting depth exceeded",
        ))
    } else {
        Ok(())
    }
}

/// Formats a finite `f64` for JSON (rejects NaN/Inf).
#[cfg(feature = "json")]
pub(crate) fn write_json_f64(out: &mut String, v: f64) -> Result<()> {
    if !v.is_finite() {
        return Err(Error::new(
            ErrorKind::NonFiniteFloat,
            "JSON does not support NaN or Infinity",
        ));
    }
    use std::fmt::Write;
    let _ = write!(out, "{v}");
    Ok(())
}

/// Formats an `f64` for TOML (supports `nan`/`inf`/`-inf`; ensures finite integer-like floats have `.0`).
#[cfg(feature = "toml")]
pub(crate) fn write_toml_f64(out: &mut String, v: f64) {
    if v.is_nan() {
        out.push_str("nan");
    } else if v.is_infinite() {
        if v.is_sign_negative() {
            out.push_str("-inf");
        } else {
            out.push_str("inf");
        }
    } else {
        use std::fmt::Write;
        let start = out.len();
        let _ = write!(out, "{v}");
        let written = &out[start..];
        if !written.contains('.') && !written.contains('e') && !written.contains('E') {
            out.push_str(".0");
        }
    }
}
