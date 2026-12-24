#![forbid(unsafe_code)]

use std::borrow::Cow;

use crate::error::{Error, ErrorKind, Result};
use crate::reflect::{
    EnumTagging, FIELD_FLATTEN, STRUCT_DENY_UNKNOWN, STRUCT_TUPLE, Slot, TypeKind,
};
use crate::util::{Cursor, check_depth, parse_hex};
use crate::value::{Table, Value};

pub(crate) fn deserialize_str(input: &str, slot: Slot<'_>) -> Result<()> {
    let mut cur = Cursor::new(input);
    skip_ws(&mut cur);
    parse_into_slot(&mut cur, slot, 0)?;
    skip_ws(&mut cur);
    if !cur.is_eof() {
        return Err(cur.syntax_err("trailing characters after JSON value"));
    }
    Ok(())
}

#[inline]
fn skip_ws(cur: &mut Cursor<'_>) {
    while let Some(b) = cur.peek() {
        if matches!(b, b' ' | b'\t' | b'\n' | b'\r') {
            cur.advance(1);
        } else {
            break;
        }
    }
}

fn parse_into_slot(cur: &mut Cursor<'_>, slot: Slot<'_>, depth: usize) -> Result<()> {
    check_depth(depth)?;
    skip_ws(cur);

    // Unwrap transparent wrappers and options first.
    match slot.kind() {
        TypeKind::Newtype(_) => return parse_into_slot(cur, slot.into_newtype()?, depth),
        TypeKind::Boxed(_) => return slot.write_box(|inner| parse_into_slot(cur, inner, depth)),
        TypeKind::Option(_) => {
            if cur.remaining().starts_with("null")
                && !cur.peek_at(4).is_some_and(|b| b.is_ascii_alphanumeric())
            {
                cur.advance(4);
                return slot.write_none();
            }
            return slot.write_some(|inner| parse_into_slot(cur, inner, depth));
        }
        TypeKind::Value => {
            let v = parse_value(cur, depth)?;
            return slot.write_value(v);
        }
        TypeKind::Enum(ed) => {
            // Fast path for external unit enum from string; otherwise buffer single JSON value.
            if ed.tagging == EnumTagging::External && cur.peek() == Some(b'"') {
                let s = parse_string(cur)?;
                let idx = ed
                    .variants
                    .iter()
                    .position(|v| {
                        !v.skip && (v.name == s.as_ref() || v.aliases.contains(&s.as_ref()))
                    })
                    .or_else(|| ed.variants.iter().position(|v| v.is_other))
                    .ok_or_else(|| {
                        let (l, c) = cur.line_col();
                        Error::new(ErrorKind::UnknownVariant, format!("unknown variant `{s}`"))
                            .with_pos(l, c)
                    })?;
                return slot.write_enum_variant(idx, Value::Null);
            }
            let v = parse_value(cur, depth)?;
            return crate::convert::write_value_to_slot(v, slot);
        }
        TypeKind::Struct(sd)
            if (sd.flags & STRUCT_TUPLE) == 0
                && sd.fields.iter().any(|f| (f.flags & FIELD_FLATTEN) != 0) =>
        {
            let v = parse_value(cur, depth)?;
            return crate::convert::write_value_to_slot(v, slot);
        }
        _ => {}
    }

    let b = cur.peek().ok_or_else(|| cur.eof_err())?;
    let (line, col) = cur.line_col();

    match b {
        b'n' => {
            expect_lit(cur, b"null")?;
            slot.write_unit().map_err(|e| e.with_pos(line, col))
        }
        b't' => {
            expect_lit(cur, b"true")?;
            slot.write_bool(true).map_err(|e| e.with_pos(line, col))
        }
        b'f' => {
            expect_lit(cur, b"false")?;
            slot.write_bool(false).map_err(|e| e.with_pos(line, col))
        }
        b'"' => {
            let s = parse_string(cur)?;
            slot.write_str(s.into_owned())
                .map_err(|e| e.with_pos(line, col))
        }
        b'-' | b'0'..=b'9' => match parse_number(cur)? {
            JsonNum::Int(i) => slot.write_i64(i).map_err(|e| e.with_pos(line, col)),
            JsonNum::Uint(u) => slot.write_u64(u).map_err(|e| e.with_pos(line, col)),
            JsonNum::I128(i) => slot.write_i128(i).map_err(|e| e.with_pos(line, col)),
            JsonNum::U128(u) => slot.write_u128(u).map_err(|e| e.with_pos(line, col)),
            JsonNum::Float(f) => slot.write_f64(f).map_err(|e| e.with_pos(line, col)),
        },
        b'[' => parse_array_into_slot(cur, slot, depth + 1),
        b'{' => parse_object_into_slot(cur, slot, depth + 1),
        _ => Err(cur.syntax_err("unexpected token in JSON")),
    }
}

fn parse_array_into_slot(cur: &mut Cursor<'_>, slot: Slot<'_>, depth: usize) -> Result<()> {
    check_depth(depth)?;
    cur.advance(1); // '['
    skip_ws(cur);
    let (line, col) = cur.line_col();

    match slot.kind() {
        TypeKind::List(_) => slot.write_list(|lw| {
            if cur.peek() == Some(b']') {
                cur.advance(1);
                return Ok(());
            }
            let mut idx = 0usize;
            loop {
                lw.push(|es| parse_into_slot(cur, es, depth))
                    .map_err(|e| e.prepend_index(idx))?;
                idx += 1;
                skip_ws(cur);
                match cur.bump() {
                    Some(b',') => skip_ws(cur),
                    Some(b']') => return Ok(()),
                    Some(_) => return Err(cur.syntax_err("expected `,` or `]` in JSON array")),
                    None => return Err(cur.eof_err()),
                }
            }
        }),
        TypeKind::Array(ad) => {
            let expected = ad.len;
            slot.write_array(|i, es| {
                if i > 0 {
                    skip_ws(cur);
                    if cur.bump() != Some(b',') {
                        return Err(cur.syntax_err("expected `,` in JSON array"));
                    }
                    skip_ws(cur);
                }
                parse_into_slot(cur, es, depth).map_err(|e| e.prepend_index(i))
            })?;
            skip_ws(cur);
            if expected == 0 && cur.peek() == Some(b']') {
                cur.advance(1);
                Ok(())
            } else if cur.bump() == Some(b']') {
                Ok(())
            } else {
                Err(cur.syntax_err("expected `]` (array length mismatch)"))
            }
        }
        TypeKind::Tuple(td) => {
            let expected = td.elems.len();
            slot.write_tuple(|i, es| {
                if i > 0 {
                    skip_ws(cur);
                    if cur.bump() != Some(b',') {
                        return Err(cur.syntax_err("expected `,` in JSON tuple"));
                    }
                    skip_ws(cur);
                }
                parse_into_slot(cur, es, depth).map_err(|e| e.prepend_index(i))
            })?;
            skip_ws(cur);
            if expected == 0 && cur.peek() == Some(b']') {
                cur.advance(1);
                Ok(())
            } else if cur.bump() == Some(b']') {
                Ok(())
            } else {
                Err(cur.syntax_err("expected `]` (tuple length mismatch)"))
            }
        }
        TypeKind::Struct(sd) if (sd.flags & STRUCT_TUPLE) != 0 => {
            let expected = sd.fields.len();
            slot.write_struct(|sw| {
                for i in 0..expected {
                    if i > 0 {
                        skip_ws(cur);
                        if cur.bump() != Some(b',') {
                            return Err(cur.syntax_err("expected `,` in JSON tuple struct"));
                        }
                        skip_ws(cur);
                    }
                    sw.write_field(i, |fs| parse_into_slot(cur, fs, depth))
                        .map_err(|e| e.prepend_index(i))?;
                }
                Ok(())
            })?;
            skip_ws(cur);
            if cur.bump() != Some(b']') {
                return Err(cur.syntax_err("expected `]` after tuple struct"));
            }
            Ok(())
        }
        _ => Err(Error::new(ErrorKind::TypeMismatch, "unexpected JSON array").with_pos(line, col)),
    }
}

fn parse_object_into_slot(cur: &mut Cursor<'_>, slot: Slot<'_>, depth: usize) -> Result<()> {
    check_depth(depth)?;
    cur.advance(1); // '{'
    skip_ws(cur);
    let (line, col) = cur.line_col();

    match slot.kind() {
        TypeKind::Map(_) => slot.write_map(|mw| {
            if cur.peek() == Some(b'}') {
                cur.advance(1);
                return Ok(());
            }
            loop {
                skip_ws(cur);
                if cur.peek() != Some(b'"') {
                    return Err(cur.syntax_err("expected string key in JSON object"));
                }
                let key = parse_string(cur)?.into_owned();
                skip_ws(cur);
                if cur.bump() != Some(b':') {
                    return Err(cur.syntax_err("expected `:` after JSON object key"));
                }
                skip_ws(cur);
                let err_key = key.clone();
                mw.insert(key, |vs| parse_into_slot(cur, vs, depth))
                    .map_err(|e| e.prepend_field(&err_key))?;
                skip_ws(cur);
                match cur.bump() {
                    Some(b',') => skip_ws(cur),
                    Some(b'}') => return Ok(()),
                    Some(_) => return Err(cur.syntax_err("expected `,` or `}` in JSON object")),
                    None => return Err(cur.eof_err()),
                }
            }
        }),
        TypeKind::Struct(sd) if (sd.flags & STRUCT_TUPLE) == 0 => slot.write_struct(|sw| {
            if cur.peek() == Some(b'}') {
                cur.advance(1);
                return Ok(());
            }
            loop {
                skip_ws(cur);
                if cur.peek() != Some(b'"') {
                    return Err(cur.syntax_err("expected string key in JSON object"));
                }
                let key = parse_string(cur)?;
                skip_ws(cur);
                if cur.bump() != Some(b':') {
                    return Err(cur.syntax_err("expected `:` after JSON object key"));
                }
                skip_ws(cur);
                if let Some(idx) = sw.find_field(&key) {
                    sw.write_field(idx, |fs| parse_into_slot(cur, fs, depth))
                        .map_err(|e| e.prepend_field(&key))?;
                } else if (sd.flags & STRUCT_DENY_UNKNOWN) != 0 {
                    let (l, c) = cur.line_col();
                    return Err(Error::new(
                        ErrorKind::UnknownField,
                        format!("unknown field `{key}`"),
                    )
                    .with_pos(l, c));
                } else {
                    skip_value(cur, depth)?;
                }
                skip_ws(cur);
                match cur.bump() {
                    Some(b',') => skip_ws(cur),
                    Some(b'}') => return Ok(()),
                    Some(_) => return Err(cur.syntax_err("expected `,` or `}` in JSON object")),
                    None => return Err(cur.eof_err()),
                }
            }
        }),
        _ => Err(Error::new(ErrorKind::TypeMismatch, "unexpected JSON object").with_pos(line, col)),
    }
}

pub(crate) fn parse_value(cur: &mut Cursor<'_>, depth: usize) -> Result<Value> {
    check_depth(depth)?;
    skip_ws(cur);
    let b = cur.peek().ok_or_else(|| cur.eof_err())?;
    match b {
        b'n' => {
            expect_lit(cur, b"null")?;
            Ok(Value::Null)
        }
        b't' => {
            expect_lit(cur, b"true")?;
            Ok(Value::Bool(true))
        }
        b'f' => {
            expect_lit(cur, b"false")?;
            Ok(Value::Bool(false))
        }
        b'"' => Ok(Value::Str(parse_string(cur)?.into_owned())),
        b'-' | b'0'..=b'9' => match parse_number(cur)? {
            JsonNum::Int(i) => Ok(Value::Int(i)),
            JsonNum::Uint(u) => Ok(Value::Uint(u)),
            JsonNum::I128(i) => Ok(Value::Float(i as f64)),
            JsonNum::U128(u) => Ok(Value::Float(u as f64)),
            JsonNum::Float(f) => Ok(Value::Float(f)),
        },
        b'[' => {
            cur.advance(1);
            skip_ws(cur);
            let mut arr = Vec::new();
            if cur.peek() == Some(b']') {
                cur.advance(1);
                return Ok(Value::Array(arr));
            }
            loop {
                arr.push(parse_value(cur, depth + 1)?);
                skip_ws(cur);
                match cur.bump() {
                    Some(b',') => skip_ws(cur),
                    Some(b']') => return Ok(Value::Array(arr)),
                    Some(_) => return Err(cur.syntax_err("expected `,` or `]` in JSON array")),
                    None => return Err(cur.eof_err()),
                }
            }
        }
        b'{' => {
            cur.advance(1);
            skip_ws(cur);
            let mut tbl = Table::new();
            if cur.peek() == Some(b'}') {
                cur.advance(1);
                return Ok(Value::Table(tbl));
            }
            loop {
                skip_ws(cur);
                if cur.peek() != Some(b'"') {
                    return Err(cur.syntax_err("expected string key in JSON object"));
                }
                let k = parse_string(cur)?.into_owned();
                skip_ws(cur);
                if cur.bump() != Some(b':') {
                    return Err(cur.syntax_err("expected `:` after JSON key"));
                }
                let v = parse_value(cur, depth + 1)?;
                tbl.insert(k, v);
                skip_ws(cur);
                match cur.bump() {
                    Some(b',') => skip_ws(cur),
                    Some(b'}') => return Ok(Value::Table(tbl)),
                    Some(_) => return Err(cur.syntax_err("expected `,` or `}` in JSON object")),
                    None => return Err(cur.eof_err()),
                }
            }
        }
        _ => Err(cur.syntax_err("unexpected character in JSON")),
    }
}

fn skip_value(cur: &mut Cursor<'_>, depth: usize) -> Result<()> {
    check_depth(depth)?;
    skip_ws(cur);
    let b = cur.peek().ok_or_else(|| cur.eof_err())?;
    match b {
        b'n' => expect_lit(cur, b"null"),
        b't' => expect_lit(cur, b"true"),
        b'f' => expect_lit(cur, b"false"),
        b'"' => skip_string(cur),
        b'-' | b'0'..=b'9' => {
            let _ = parse_number(cur)?;
            Ok(())
        }
        b'[' => {
            cur.advance(1);
            skip_ws(cur);
            if cur.peek() == Some(b']') {
                cur.advance(1);
                return Ok(());
            }
            loop {
                skip_value(cur, depth + 1)?;
                skip_ws(cur);
                match cur.bump() {
                    Some(b',') => skip_ws(cur),
                    Some(b']') => return Ok(()),
                    Some(_) => return Err(cur.syntax_err("expected `,` or `]` in JSON array")),
                    None => return Err(cur.eof_err()),
                }
            }
        }
        b'{' => {
            cur.advance(1);
            skip_ws(cur);
            if cur.peek() == Some(b'}') {
                cur.advance(1);
                return Ok(());
            }
            loop {
                skip_ws(cur);
                if cur.peek() != Some(b'"') {
                    return Err(cur.syntax_err("expected string key in JSON object"));
                }
                skip_string(cur)?;
                skip_ws(cur);
                if cur.bump() != Some(b':') {
                    return Err(cur.syntax_err("expected `:` after JSON key"));
                }
                skip_value(cur, depth + 1)?;
                skip_ws(cur);
                match cur.bump() {
                    Some(b',') => skip_ws(cur),
                    Some(b'}') => return Ok(()),
                    Some(_) => return Err(cur.syntax_err("expected `,` or `}` in JSON object")),
                    None => return Err(cur.eof_err()),
                }
            }
        }
        _ => Err(cur.syntax_err("unexpected character in JSON")),
    }
}

fn skip_string(cur: &mut Cursor<'_>) -> Result<()> {
    if cur.bump() != Some(b'"') {
        return Err(cur.syntax_err("expected `\"`"));
    }
    loop {
        let b = cur.bump().ok_or_else(|| cur.eof_err())?;
        match b {
            b'"' => return Ok(()),
            0x00..=0x1F => {
                return Err(cur.syntax_err("unescaped control character in JSON string"));
            }
            b'\\' => {
                let esc = cur.bump().ok_or_else(|| cur.eof_err())?;
                match esc {
                    b'"' | b'\\' | b'/' | b'b' | b'f' | b'n' | b'r' | b't' => {}
                    b'u' => {
                        let code = parse_hex(cur, 4)?;
                        if (0xD800..=0xDBFF).contains(&code) {
                            if cur.bump() != Some(b'\\') || cur.bump() != Some(b'u') {
                                return Err(
                                    cur.syntax_err("missing low surrogate in UTF-16 escape")
                                );
                            }
                            let low = parse_hex(cur, 4)?;
                            if !(0xDC00..=0xDFFF).contains(&low) {
                                return Err(
                                    cur.syntax_err("invalid low surrogate in UTF-16 escape")
                                );
                            }
                        } else if (0xDC00..=0xDFFF).contains(&code) {
                            return Err(cur.syntax_err("lone low surrogate in JSON string"));
                        }
                    }
                    _ => return Err(cur.syntax_err("invalid escape sequence in JSON string")),
                }
            }
            _ => {}
        }
    }
}

fn expect_lit(cur: &mut Cursor<'_>, lit: &[u8]) -> Result<()> {
    if cur.remaining().as_bytes().starts_with(lit) {
        cur.advance(lit.len());
        Ok(())
    } else {
        Err(cur.syntax_err("invalid JSON literal"))
    }
}

fn parse_string<'a>(cur: &mut Cursor<'a>) -> Result<Cow<'a, str>> {
    if cur.bump() != Some(b'"') {
        return Err(cur.syntax_err("expected `\"`"));
    }
    let start = cur.pos();
    // Zero-copy fast scan when no escape is present.
    while let Some(b) = cur.peek() {
        match b {
            b'"' => {
                let s = cur.slice(start, cur.pos());
                cur.advance(1);
                return Ok(Cow::Borrowed(s));
            }
            b'\\' => break,
            0x00..=0x1F => {
                return Err(cur.syntax_err("unescaped control character in JSON string"));
            }
            _ => cur.advance(1),
        }
    }
    if cur.is_eof() {
        return Err(cur.eof_err());
    }

    let mut out = String::from(cur.slice(start, cur.pos()));
    loop {
        let b = cur.bump().ok_or_else(|| cur.eof_err())?;
        match b {
            b'"' => return Ok(Cow::Owned(out)),
            0x00..=0x1F => {
                return Err(cur.syntax_err("unescaped control character in JSON string"));
            }
            b'\\' => {
                let esc = cur.bump().ok_or_else(|| cur.eof_err())?;
                match esc {
                    b'"' => out.push('"'),
                    b'\\' => out.push('\\'),
                    b'/' => out.push('/'),
                    b'b' => out.push('\u{08}'),
                    b'f' => out.push('\u{0C}'),
                    b'n' => out.push('\n'),
                    b'r' => out.push('\r'),
                    b't' => out.push('\t'),
                    b'u' => {
                        let code = parse_hex(cur, 4)?;
                        if (0xD800..=0xDBFF).contains(&code) {
                            if cur.bump() != Some(b'\\') || cur.bump() != Some(b'u') {
                                return Err(
                                    cur.syntax_err("missing low surrogate in UTF-16 escape")
                                );
                            }
                            let low = parse_hex(cur, 4)?;
                            if !(0xDC00..=0xDFFF).contains(&low) {
                                return Err(
                                    cur.syntax_err("invalid low surrogate in UTF-16 escape")
                                );
                            }
                            let cp = 0x10000 + ((code - 0xD800) << 10) + (low - 0xDC00);
                            let ch = char::from_u32(cp)
                                .ok_or_else(|| cur.syntax_err("invalid unicode scalar"))?;
                            out.push(ch);
                        } else if (0xDC00..=0xDFFF).contains(&code) {
                            return Err(cur.syntax_err("lone low surrogate in JSON string"));
                        } else {
                            let ch = char::from_u32(code)
                                .ok_or_else(|| cur.syntax_err("invalid unicode scalar"))?;
                            out.push(ch);
                        }
                    }
                    _ => return Err(cur.syntax_err("invalid escape sequence in JSON string")),
                }
            }
            _ => {
                // Consume full UTF-8 character safely.
                let ch_start = cur.pos() - 1;
                let ch = cur.src()[ch_start..]
                    .chars()
                    .next()
                    .ok_or_else(|| cur.eof_err())?;
                cur.advance(ch.len_utf8() - 1);
                out.push(ch);
            }
        }
    }
}

enum JsonNum {
    Int(i64),
    Uint(u64),
    I128(i128),
    U128(u128),
    Float(f64),
}

fn parse_number(cur: &mut Cursor<'_>) -> Result<JsonNum> {
    let start = cur.pos();
    let neg = if cur.peek() == Some(b'-') {
        cur.advance(1);
        true
    } else {
        false
    };
    match cur.peek() {
        Some(b'0') => {
            cur.advance(1);
            if matches!(cur.peek(), Some(b'0'..=b'9')) {
                return Err(cur.syntax_err("leading zeros are not allowed in JSON numbers"));
            }
        }
        Some(b'1'..=b'9') => {
            cur.advance(1);
            while matches!(cur.peek(), Some(b'0'..=b'9')) {
                cur.advance(1);
            }
        }
        _ => return Err(cur.syntax_err("invalid JSON number")),
    }
    let mut is_float = false;
    if cur.peek() == Some(b'.') {
        is_float = true;
        cur.advance(1);
        if !matches!(cur.peek(), Some(b'0'..=b'9')) {
            return Err(cur.syntax_err("expected digit after decimal point"));
        }
        while matches!(cur.peek(), Some(b'0'..=b'9')) {
            cur.advance(1);
        }
    }
    if matches!(cur.peek(), Some(b'e' | b'E')) {
        is_float = true;
        cur.advance(1);
        if matches!(cur.peek(), Some(b'+' | b'-')) {
            cur.advance(1);
        }
        if !matches!(cur.peek(), Some(b'0'..=b'9')) {
            return Err(cur.syntax_err("expected digit in exponent"));
        }
        while matches!(cur.peek(), Some(b'0'..=b'9')) {
            cur.advance(1);
        }
    }
    let slice = cur.slice(start, cur.pos());
    if !is_float {
        if neg {
            if let Ok(i) = slice.parse::<i64>() {
                return Ok(JsonNum::Int(i));
            }
            if let Ok(i) = slice.parse::<i128>() {
                return Ok(JsonNum::I128(i));
            }
        } else if let Ok(i) = slice.parse::<i64>() {
            return Ok(JsonNum::Int(i));
        } else if let Ok(u) = slice.parse::<u64>() {
            return Ok(JsonNum::Uint(u));
        } else if let Ok(u) = slice.parse::<u128>() {
            return Ok(JsonNum::U128(u));
        }
    }
    let f = slice
        .parse::<f64>()
        .map_err(|_| cur.syntax_err("invalid floating-point number"))?;
    if !f.is_finite() {
        return Err(Error::new(
            ErrorKind::OutOfRange,
            "JSON number overflows f64",
        ));
    }
    Ok(JsonNum::Float(f))
}
