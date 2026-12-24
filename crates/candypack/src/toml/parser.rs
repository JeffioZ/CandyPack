#![forbid(unsafe_code)]

use std::collections::BTreeMap;

use crate::error::{Error, ErrorKind, Result};
use crate::util::{Cursor, check_depth, parse_hex};
use crate::value::{Table, Value};

#[derive(Default)]
struct NodeTable {
    entries: BTreeMap<String, Node>,
    /// Explicitly opened via `[header]` or defined via dotted key in parent.
    explicit: bool,
    /// Inline `{ ... }` table — immutable once closed.
    inline: bool,
    /// Created via dotted key (`a.b = 1`) — cannot be reopened as `[a]`.
    dotted: bool,
}

enum Node {
    Val(Value),
    Table(NodeTable),
    ArrayOfTables(Vec<NodeTable>),
}

impl Node {
    fn into_value(self) -> Value {
        match self {
            Node::Val(v) => v,
            Node::Table(t) => Value::Table(t.into_table()),
            Node::ArrayOfTables(arr) => Value::Array(
                arr.into_iter()
                    .map(|t| Value::Table(t.into_table()))
                    .collect(),
            ),
        }
    }
}

impl NodeTable {
    fn into_table(self) -> Table {
        let mut out = Table::new();
        for (k, v) in self.entries {
            out.insert(k, v.into_value());
        }
        out
    }
}

pub(crate) fn parse_document(input: &str) -> Result<Value> {
    let mut cur = Cursor::new(input);
    let mut root = NodeTable::default();
    // Current active table path (sequence of keys).
    let mut cur_path: Vec<String> = Vec::new();

    loop {
        skip_ws_and_comments(&mut cur)?;
        if cur.is_eof() {
            break;
        }
        match cur.peek() {
            Some(b'[') => {
                cur.advance(1);
                let is_array = if cur.peek() == Some(b'[') {
                    cur.advance(1);
                    true
                } else {
                    false
                };
                skip_inline_ws(&mut cur);
                let keys = parse_dotted_key(&mut cur)?;
                skip_inline_ws(&mut cur);
                if cur.bump() != Some(b']') {
                    return Err(cur.syntax_err("expected `]` in TOML table header"));
                }
                if is_array && cur.bump() != Some(b']') {
                    return Err(cur.syntax_err("expected `]]` in TOML array-of-tables header"));
                }
                expect_eol_or_eof(&mut cur)?;
                if is_array {
                    open_array_table(&mut root, &keys, &cur)?;
                } else {
                    open_standard_table(&mut root, &keys, &cur)?;
                }
                cur_path = keys;
            }
            Some(_) => {
                let keys = parse_dotted_key(&mut cur)?;
                skip_inline_ws(&mut cur);
                if cur.bump() != Some(b'=') {
                    return Err(cur.syntax_err("expected `=` after TOML key"));
                }
                skip_inline_ws(&mut cur);
                let node = parse_toml_value(&mut cur, 0)?;
                expect_eol_or_eof(&mut cur)?;
                let target = resolve_active_table_mut(&mut root, &cur_path)?;
                insert_dotted_key(target, &keys, node, &cur)?;
            }
            None => break,
        }
    }

    Ok(Value::Table(root.into_table()))
}

fn open_standard_table(root: &mut NodeTable, path: &[String], cur: &Cursor<'_>) -> Result<()> {
    let mut tbl = root;
    for (i, seg) in path.iter().enumerate() {
        let is_last = i + 1 == path.len();
        if !tbl.entries.contains_key(seg) {
            tbl.entries
                .insert(seg.clone(), Node::Table(NodeTable::default()));
        }
        match tbl.entries.get_mut(seg).unwrap() {
            Node::Table(sub) => {
                if sub.inline {
                    return Err(cur.syntax_err("cannot extend inline table"));
                }
                if is_last {
                    if sub.explicit || sub.dotted {
                        let (l, c) = cur.line_col();
                        return Err(Error::new(
                            ErrorKind::DuplicateKey,
                            format!("duplicate table `{seg}`"),
                        )
                        .with_pos(l, c));
                    }
                    sub.explicit = true;
                }
                tbl = sub;
            }
            Node::ArrayOfTables(arr) => {
                if is_last {
                    let (l, c) = cur.line_col();
                    return Err(Error::new(
                        ErrorKind::DuplicateKey,
                        format!("cannot redefine array of tables `{seg}` as standard table"),
                    )
                    .with_pos(l, c));
                }
                tbl = arr
                    .last_mut()
                    .ok_or_else(|| cur.syntax_err("empty array of tables"))?;
            }
            Node::Val(_) => {
                let (l, c) = cur.line_col();
                return Err(Error::new(
                    ErrorKind::DuplicateKey,
                    format!("key `{seg}` already defined as non-table"),
                )
                .with_pos(l, c));
            }
        }
    }
    Ok(())
}

fn open_array_table(root: &mut NodeTable, path: &[String], cur: &Cursor<'_>) -> Result<()> {
    let mut tbl = root;
    for (i, seg) in path.iter().enumerate() {
        let is_last = i + 1 == path.len();
        if is_last {
            if !tbl.entries.contains_key(seg) {
                tbl.entries
                    .insert(seg.clone(), Node::ArrayOfTables(Vec::new()));
            }
            match tbl.entries.get_mut(seg).unwrap() {
                Node::ArrayOfTables(arr) => {
                    let entry = NodeTable {
                        explicit: true,
                        ..Default::default()
                    };
                    arr.push(entry);
                    return Ok(());
                }
                _ => {
                    let (l, c) = cur.line_col();
                    return Err(Error::new(
                        ErrorKind::DuplicateKey,
                        format!("cannot redefine `{seg}` as array of tables"),
                    )
                    .with_pos(l, c));
                }
            }
        } else {
            if !tbl.entries.contains_key(seg) {
                tbl.entries
                    .insert(seg.clone(), Node::Table(NodeTable::default()));
            }
            match tbl.entries.get_mut(seg).unwrap() {
                Node::Table(sub) => {
                    if sub.inline {
                        return Err(cur.syntax_err("cannot extend inline table"));
                    }
                    tbl = sub;
                }
                Node::ArrayOfTables(arr) => {
                    tbl = arr
                        .last_mut()
                        .ok_or_else(|| cur.syntax_err("empty array of tables"))?;
                }
                Node::Val(_) => {
                    let (l, c) = cur.line_col();
                    return Err(Error::new(
                        ErrorKind::DuplicateKey,
                        format!("key `{seg}` already defined as non-table"),
                    )
                    .with_pos(l, c));
                }
            }
        }
    }
    Ok(())
}

fn resolve_active_table_mut<'a>(
    root: &'a mut NodeTable,
    path: &[String],
) -> Result<&'a mut NodeTable> {
    let mut tbl = root;
    for seg in path {
        match tbl.entries.get_mut(seg) {
            Some(Node::Table(sub)) => tbl = sub,
            Some(Node::ArrayOfTables(arr)) => {
                tbl = arr
                    .last_mut()
                    .ok_or_else(|| Error::new(ErrorKind::Syntax, "empty array of tables"))?;
            }
            _ => return Err(Error::new(ErrorKind::Syntax, "invalid active table path")),
        }
    }
    Ok(tbl)
}

fn insert_dotted_key(
    root: &mut NodeTable,
    keys: &[String],
    val: Node,
    cur: &Cursor<'_>,
) -> Result<()> {
    let mut tbl = root;
    for (i, seg) in keys.iter().enumerate() {
        let is_last = i + 1 == keys.len();
        if is_last {
            if tbl.entries.contains_key(seg) {
                let (l, c) = cur.line_col();
                return Err(
                    Error::new(ErrorKind::DuplicateKey, format!("duplicate key `{seg}`"))
                        .with_pos(l, c),
                );
            }
            tbl.entries.insert(seg.clone(), val);
            return Ok(());
        }
        if !tbl.entries.contains_key(seg) {
            let sub = NodeTable {
                dotted: true,
                ..Default::default()
            };
            tbl.entries.insert(seg.clone(), Node::Table(sub));
        }
        match tbl.entries.get_mut(seg).unwrap() {
            Node::Table(sub) => {
                if sub.inline || sub.explicit {
                    let (l, c) = cur.line_col();
                    return Err(Error::new(
                        ErrorKind::DuplicateKey,
                        format!("cannot extend closed table `{seg}` via dotted key"),
                    )
                    .with_pos(l, c));
                }
                sub.dotted = true;
                tbl = sub;
            }
            _ => {
                let (l, c) = cur.line_col();
                return Err(Error::new(
                    ErrorKind::DuplicateKey,
                    format!("key `{seg}` already defined as non-table"),
                )
                .with_pos(l, c));
            }
        }
    }
    Ok(())
}

#[inline]
fn skip_inline_ws(cur: &mut Cursor<'_>) {
    while matches!(cur.peek(), Some(b' ' | b'\t')) {
        cur.advance(1);
    }
}

fn skip_ws_and_comments(cur: &mut Cursor<'_>) -> Result<()> {
    loop {
        match cur.peek() {
            Some(b' ' | b'\t' | b'\n') => cur.advance(1),
            Some(b'\r') => {
                cur.advance(1);
                if cur.peek() != Some(b'\n') {
                    return Err(cur.syntax_err("bare CR is not allowed in TOML"));
                }
                cur.advance(1);
            }
            Some(b'#') => {
                cur.advance(1);
                while let Some(b) = cur.peek() {
                    if b == b'\n' {
                        break;
                    }
                    if b == b'\r' {
                        if cur.peek_at(1) == Some(b'\n') {
                            break;
                        }
                        return Err(cur.syntax_err("bare CR in comment"));
                    }
                    if (b < 0x20 && b != b'\t') || b == 0x7F {
                        return Err(cur.syntax_err("control character in TOML comment"));
                    }
                    cur.advance(1);
                }
            }
            _ => return Ok(()),
        }
    }
}

fn expect_eol_or_eof(cur: &mut Cursor<'_>) -> Result<()> {
    skip_inline_ws(cur);
    match cur.peek() {
        None => Ok(()),
        Some(b'\n') => {
            cur.advance(1);
            Ok(())
        }
        Some(b'\r') => {
            cur.advance(1);
            if cur.bump() != Some(b'\n') {
                return Err(cur.syntax_err("bare CR in TOML"));
            }
            Ok(())
        }
        Some(b'#') => {
            skip_ws_and_comments(cur)?;
            Ok(())
        }
        Some(_) => Err(cur.syntax_err("expected newline or comment after TOML statement")),
    }
}

fn parse_dotted_key(cur: &mut Cursor<'_>) -> Result<Vec<String>> {
    let mut keys = Vec::with_capacity(2);
    loop {
        skip_inline_ws(cur);
        keys.push(parse_simple_key(cur)?);
        skip_inline_ws(cur);
        if cur.peek() == Some(b'.') {
            cur.advance(1);
        } else {
            break;
        }
    }
    Ok(keys)
}

fn parse_simple_key(cur: &mut Cursor<'_>) -> Result<String> {
    match cur.peek() {
        Some(b'"') => parse_basic_string(cur),
        Some(b'\'') => parse_literal_string(cur),
        Some(b) if is_bare_key_char(b) => {
            let start = cur.pos();
            while cur.peek().is_some_and(is_bare_key_char) {
                cur.advance(1);
            }
            Ok(cur.slice(start, cur.pos()).to_string())
        }
        _ => Err(cur.syntax_err("expected TOML key")),
    }
}

#[inline]
pub(crate) fn is_bare_key_char(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_' || b == b'-'
}

fn parse_toml_value(cur: &mut Cursor<'_>, depth: usize) -> Result<Node> {
    check_depth(depth)?;
    let b = cur.peek().ok_or_else(|| cur.eof_err())?;
    match b {
        b'"' => {
            if cur.remaining().starts_with("\"\"\"") {
                Ok(Node::Val(Value::Str(parse_ml_basic_string(cur)?)))
            } else {
                Ok(Node::Val(Value::Str(parse_basic_string(cur)?)))
            }
        }
        b'\'' => {
            if cur.remaining().starts_with("'''") {
                Ok(Node::Val(Value::Str(parse_ml_literal_string(cur)?)))
            } else {
                Ok(Node::Val(Value::Str(parse_literal_string(cur)?)))
            }
        }
        b'[' => parse_toml_array(cur, depth + 1),
        b'{' => parse_inline_table(cur, depth + 1),
        b't' if cur.remaining().starts_with("true")
            && !cur.peek_at(4).is_some_and(is_bare_key_char) =>
        {
            cur.advance(4);
            Ok(Node::Val(Value::Bool(true)))
        }
        b'f' if cur.remaining().starts_with("false")
            && !cur.peek_at(5).is_some_and(is_bare_key_char) =>
        {
            cur.advance(5);
            Ok(Node::Val(Value::Bool(false)))
        }
        _ => Ok(Node::Val(parse_num_or_datetime(cur)?)),
    }
}

fn parse_toml_array(cur: &mut Cursor<'_>, depth: usize) -> Result<Node> {
    check_depth(depth)?;
    cur.advance(1); // '['
    let mut arr = Vec::new();
    loop {
        skip_ws_and_comments(cur)?;
        if cur.peek() == Some(b']') {
            cur.advance(1);
            return Ok(Node::Val(Value::Array(arr)));
        }
        let item = parse_toml_value(cur, depth)?.into_value();
        arr.push(item);
        skip_ws_and_comments(cur)?;
        match cur.peek() {
            Some(b',') => cur.advance(1),
            Some(b']') => {
                cur.advance(1);
                return Ok(Node::Val(Value::Array(arr)));
            }
            Some(_) => return Err(cur.syntax_err("expected `,` or `]` in TOML array")),
            None => return Err(cur.eof_err()),
        }
    }
}

fn parse_inline_table(cur: &mut Cursor<'_>, depth: usize) -> Result<Node> {
    check_depth(depth)?;
    cur.advance(1); // '{'
    skip_inline_ws(cur);
    let mut tbl = NodeTable {
        entries: BTreeMap::new(),
        explicit: true,
        inline: true,
        dotted: false,
    };
    if cur.peek() == Some(b'}') {
        cur.advance(1);
        return Ok(Node::Table(tbl));
    }
    loop {
        skip_inline_ws(cur);
        let keys = parse_dotted_key(cur)?;
        skip_inline_ws(cur);
        if cur.bump() != Some(b'=') {
            return Err(cur.syntax_err("expected `=` in TOML inline table"));
        }
        skip_inline_ws(cur);
        let val = parse_toml_value(cur, depth)?;
        insert_dotted_key(&mut tbl, &keys, val, cur)?;
        skip_inline_ws(cur);
        match cur.bump() {
            Some(b',') => {
                skip_inline_ws(cur);
                if cur.peek() == Some(b'}') {
                    return Err(
                        cur.syntax_err("trailing comma is not allowed in TOML 1.0 inline table")
                    );
                }
            }
            Some(b'}') => return Ok(Node::Table(tbl)),
            Some(_) => return Err(cur.syntax_err("expected `,` or `}` in TOML inline table")),
            None => return Err(cur.eof_err()),
        }
    }
}

fn parse_basic_string(cur: &mut Cursor<'_>) -> Result<String> {
    cur.advance(1); // '"'
    let mut out = String::new();
    loop {
        let b = cur.bump().ok_or_else(|| cur.eof_err())?;
        match b {
            b'"' => return Ok(out),
            b'\\' => parse_toml_escape(cur, &mut out)?,
            b'\n' | b'\r' => return Err(cur.syntax_err("newline not allowed in basic TOML string")),
            0x00..=0x08 | 0x0B..=0x1F | 0x7F => {
                return Err(cur.syntax_err("control character in TOML basic string"));
            }
            _ => {
                let start = cur.pos() - 1;
                let ch = cur.src()[start..]
                    .chars()
                    .next()
                    .ok_or_else(|| cur.eof_err())?;
                cur.advance(ch.len_utf8() - 1);
                out.push(ch);
            }
        }
    }
}

fn parse_ml_basic_string(cur: &mut Cursor<'_>) -> Result<String> {
    cur.advance(3); // '"""'
    // Trim immediate newline right after opening delimiter.
    if cur.peek() == Some(b'\n') {
        cur.advance(1);
    } else if cur.peek() == Some(b'\r') && cur.peek_at(1) == Some(b'\n') {
        cur.advance(2);
    }
    let mut out = String::new();
    loop {
        if cur.remaining().starts_with("\"\"\"") {
            cur.advance(3);
            // Up to 2 extra quotes immediately before closing `"""` are part of content.
            let mut extra = 0;
            while cur.peek() == Some(b'"') && extra < 2 {
                cur.advance(1);
                out.push('"');
                extra += 1;
            }
            return Ok(out);
        }
        let b = cur.bump().ok_or_else(|| cur.eof_err())?;
        match b {
            b'\\' => {
                // Line-ending backslash trims whitespace and newlines.
                let save = cur.pos();
                skip_inline_ws(cur);
                if matches!(cur.peek(), Some(b'\n' | b'\r')) {
                    while let Some(wb) = cur.peek() {
                        if matches!(wb, b' ' | b'\t' | b'\n') {
                            cur.advance(1);
                        } else if wb == b'\r' && cur.peek_at(1) == Some(b'\n') {
                            cur.advance(2);
                        } else {
                            break;
                        }
                    }
                } else {
                    cur.set_pos(save);
                    parse_toml_escape(cur, &mut out)?;
                }
            }
            b'\r' => {
                if cur.bump() != Some(b'\n') {
                    return Err(cur.syntax_err("bare CR in multiline basic string"));
                }
                out.push('\n');
            }
            b'\n' => out.push('\n'),
            0x00..=0x08 | 0x0B..=0x1F | 0x7F => {
                return Err(cur.syntax_err("control character in multiline basic string"));
            }
            _ => {
                let start = cur.pos() - 1;
                let ch = cur.src()[start..]
                    .chars()
                    .next()
                    .ok_or_else(|| cur.eof_err())?;
                cur.advance(ch.len_utf8() - 1);
                out.push(ch);
            }
        }
    }
}

fn parse_toml_escape(cur: &mut Cursor<'_>, out: &mut String) -> Result<()> {
    let esc = cur.bump().ok_or_else(|| cur.eof_err())?;
    match esc {
        b'b' => out.push('\u{08}'),
        b't' => out.push('\t'),
        b'n' => out.push('\n'),
        b'f' => out.push('\u{0C}'),
        b'r' => out.push('\r'),
        b'"' => out.push('"'),
        b'\\' => out.push('\\'),
        b'u' => {
            let cp = parse_hex(cur, 4)?;
            let ch = char::from_u32(cp)
                .ok_or_else(|| cur.syntax_err("invalid unicode scalar in \\u escape"))?;
            out.push(ch);
        }
        b'U' => {
            let cp = parse_hex(cur, 8)?;
            let ch = char::from_u32(cp)
                .ok_or_else(|| cur.syntax_err("invalid unicode scalar in \\U escape"))?;
            out.push(ch);
        }
        _ => return Err(cur.syntax_err("invalid escape sequence in TOML string")),
    }
    Ok(())
}

fn parse_literal_string(cur: &mut Cursor<'_>) -> Result<String> {
    cur.advance(1); // '\''
    let start = cur.pos();
    loop {
        let b = cur.bump().ok_or_else(|| cur.eof_err())?;
        match b {
            b'\'' => return Ok(cur.slice(start, cur.pos() - 1).to_string()),
            b'\n' | b'\r' => return Err(cur.syntax_err("newline in literal TOML string")),
            0x00..=0x08 | 0x0B..=0x1F | 0x7F => {
                return Err(cur.syntax_err("control character in literal TOML string"));
            }
            _ => {}
        }
    }
}

fn parse_ml_literal_string(cur: &mut Cursor<'_>) -> Result<String> {
    cur.advance(3); // '''
    if cur.peek() == Some(b'\n') {
        cur.advance(1);
    } else if cur.peek() == Some(b'\r') && cur.peek_at(1) == Some(b'\n') {
        cur.advance(2);
    }
    let mut out = String::new();
    loop {
        if cur.remaining().starts_with("'''") {
            cur.advance(3);
            let mut extra = 0;
            while cur.peek() == Some(b'\'') && extra < 2 {
                cur.advance(1);
                out.push('\'');
                extra += 1;
            }
            return Ok(out);
        }
        let b = cur.bump().ok_or_else(|| cur.eof_err())?;
        match b {
            b'\r' => {
                if cur.bump() != Some(b'\n') {
                    return Err(cur.syntax_err("bare CR in multiline literal string"));
                }
                out.push('\n');
            }
            0x00..=0x08 | 0x0B..=0x1F | 0x7F => {
                return Err(cur.syntax_err("control character in multiline literal string"));
            }
            _ => {
                let start = cur.pos() - 1;
                let ch = cur.src()[start..]
                    .chars()
                    .next()
                    .ok_or_else(|| cur.eof_err())?;
                cur.advance(ch.len_utf8() - 1);
                out.push(ch);
            }
        }
    }
}

fn parse_num_or_datetime(cur: &mut Cursor<'_>) -> Result<Value> {
    let start = cur.pos();
    // Scan token up to TOML value delimiter.
    while let Some(b) = cur.peek() {
        if matches!(b, b' ' | b'\t' | b'\n' | b'\r' | b',' | b']' | b'}' | b'#') {
            break;
        }
        cur.advance(1);
    }
    #[cfg_attr(not(feature = "toml-datetime"), allow(unused_mut))]
    let mut token = cur.slice(start, cur.pos());
    if token.is_empty() {
        return Err(cur.syntax_err("expected TOML value"));
    }

    // Optional TOML datetime support when feature enabled (also allow space between date & time).
    #[cfg(feature = "toml-datetime")]
    {
        if looks_like_date(token) && cur.peek() == Some(b' ') {
            let save = cur.pos();
            cur.advance(1);
            let tstart = cur.pos();
            while let Some(b) = cur.peek() {
                if matches!(b, b' ' | b'\t' | b'\n' | b'\r' | b',' | b']' | b'}' | b'#') {
                    break;
                }
                cur.advance(1);
            }
            let next_tok = cur.slice(tstart, cur.pos());
            if next_tok.len() >= 8 && next_tok.as_bytes()[2] == b':' {
                token = cur.slice(start, cur.pos());
            } else {
                cur.set_pos(save);
            }
        }
        if let Some(dt) = parse_datetime(token) {
            return Ok(Value::Datetime(dt));
        }
    }

    // Special float literals
    match token {
        "inf" | "+inf" => return Ok(Value::Float(f64::INFINITY)),
        "-inf" => return Ok(Value::Float(f64::NEG_INFINITY)),
        "nan" | "+nan" | "-nan" => return Ok(Value::Float(f64::NAN)),
        _ => {}
    }

    // Radix integers (hex / oct / bin) — no sign allowed in TOML 1.0
    if let Some(rest) = token.strip_prefix("0x") {
        let clean = strip_underscores(rest, 16, cur)?;
        let v = i64::from_str_radix(&clean, 16)
            .map_err(|_| cur.syntax_err("hex integer out of i64 range"))?;
        return Ok(Value::Int(v));
    }
    if let Some(rest) = token.strip_prefix("0o") {
        let clean = strip_underscores(rest, 8, cur)?;
        let v = i64::from_str_radix(&clean, 8)
            .map_err(|_| cur.syntax_err("octal integer out of i64 range"))?;
        return Ok(Value::Int(v));
    }
    if let Some(rest) = token.strip_prefix("0b") {
        let clean = strip_underscores(rest, 2, cur)?;
        let v = i64::from_str_radix(&clean, 2)
            .map_err(|_| cur.syntax_err("binary integer out of i64 range"))?;
        return Ok(Value::Int(v));
    }

    // Decimal integer or float
    let is_float = token.contains('.') || token.contains('e') || token.contains('E');
    if is_float {
        let clean = validate_and_strip_float(token, cur)?;
        let f = clean
            .parse::<f64>()
            .map_err(|_| cur.syntax_err("invalid TOML float"))?;
        Ok(Value::Float(f))
    } else {
        let (sign, digits) = if let Some(r) = token.strip_prefix('+') {
            ("+", r)
        } else if let Some(r) = token.strip_prefix('-') {
            ("-", r)
        } else {
            ("", token)
        };
        if digits.len() > 1 && digits.starts_with('0') {
            return Err(cur.syntax_err("leading zeros not allowed in TOML integer"));
        }
        let clean = strip_underscores(digits, 10, cur)?;
        let full = if sign == "-" {
            format!("-{clean}")
        } else {
            clean
        };
        let v = full
            .parse::<i64>()
            .map_err(|_| cur.syntax_err("TOML integer out of i64 range"))?;
        Ok(Value::Int(v))
    }
}

fn strip_underscores(s: &str, radix: u32, cur: &Cursor<'_>) -> Result<String> {
    if s.is_empty() || s.starts_with('_') || s.ends_with('_') {
        return Err(cur.syntax_err("invalid underscore placement in TOML number"));
    }
    let mut out = String::with_capacity(s.len());
    let mut prev_underscore = false;
    for ch in s.chars() {
        if ch == '_' {
            if prev_underscore {
                return Err(cur.syntax_err("consecutive underscores in TOML number"));
            }
            prev_underscore = true;
        } else if ch.is_digit(radix) {
            prev_underscore = false;
            out.push(ch);
        } else {
            return Err(cur.syntax_err("invalid digit in TOML number"));
        }
    }
    Ok(out)
}

fn validate_and_strip_float(token: &str, cur: &Cursor<'_>) -> Result<String> {
    let bytes = token.as_bytes();
    let mut out = String::with_capacity(token.len());
    let mut i = 0;
    if matches!(bytes.get(i), Some(b'+' | b'-')) {
        out.push(bytes[i] as char);
        i += 1;
    }
    // Integer part
    let int_start = i;
    while i < bytes.len() && (bytes[i].is_ascii_digit() || bytes[i] == b'_') {
        i += 1;
    }
    let int_part = &token[int_start..i];
    if int_part.is_empty() || (int_part.len() > 1 && int_part.starts_with('0')) {
        return Err(cur.syntax_err("invalid integer part in TOML float"));
    }
    out.push_str(&strip_underscores(int_part, 10, cur)?);

    // Optional fractional part
    if bytes.get(i) == Some(&b'.') {
        out.push('.');
        i += 1;
        let frac_start = i;
        while i < bytes.len() && (bytes[i].is_ascii_digit() || bytes[i] == b'_') {
            i += 1;
        }
        let frac_part = &token[frac_start..i];
        out.push_str(&strip_underscores(frac_part, 10, cur)?);
    }

    // Optional exponent
    if matches!(bytes.get(i), Some(b'e' | b'E')) {
        out.push('e');
        i += 1;
        if matches!(bytes.get(i), Some(b'+' | b'-')) {
            out.push(bytes[i] as char);
            i += 1;
        }
        let exp_start = i;
        while i < bytes.len() && (bytes[i].is_ascii_digit() || bytes[i] == b'_') {
            i += 1;
        }
        let exp_part = &token[exp_start..i];
        out.push_str(&strip_underscores(exp_part, 10, cur)?);
    }

    if i != bytes.len() {
        return Err(cur.syntax_err("invalid trailing characters in TOML float"));
    }
    Ok(out)
}

#[cfg(feature = "toml-datetime")]
fn looks_like_date(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() == 10
        && b[4] == b'-'
        && b[7] == b'-'
        && b[0..4].iter().all(u8::is_ascii_digit)
        && b[5..7].iter().all(u8::is_ascii_digit)
        && b[8..10].iter().all(u8::is_ascii_digit)
}

#[cfg(feature = "toml-datetime")]
fn parse_2digits(b: &[u8]) -> Option<u8> {
    if b.len() == 2 && b[0].is_ascii_digit() && b[1].is_ascii_digit() {
        Some((b[0] - b'0') * 10 + (b[1] - b'0'))
    } else {
        None
    }
}

#[cfg(feature = "toml-datetime")]
fn is_valid_date(s: &str) -> bool {
    let b = s.as_bytes();
    if b.len() != 10 || b[4] != b'-' || b[7] != b'-' || !b[0..4].iter().all(u8::is_ascii_digit) {
        return false;
    }
    let year: u16 = match s[0..4].parse() {
        Ok(y) => y,
        Err(_) => return false,
    };
    let (Some(month), Some(day)) = (parse_2digits(&b[5..7]), parse_2digits(&b[8..10])) else {
        return false;
    };
    let leap = (year % 4 == 0 && year % 100 != 0) || year % 400 == 0;
    let max_day = match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => {
            if leap {
                29
            } else {
                28
            }
        }
        _ => return false,
    };
    (1..=max_day).contains(&day)
}

#[cfg(feature = "toml-datetime")]
fn parse_time_prefix(s: &str) -> Option<&str> {
    let b = s.as_bytes();
    if b.len() < 8 || b[2] != b':' || b[5] != b':' {
        return None;
    }
    let (Some(h), Some(m), Some(sec)) = (
        parse_2digits(&b[0..2]),
        parse_2digits(&b[3..5]),
        parse_2digits(&b[6..8]),
    ) else {
        return None;
    };
    if h > 23 || m > 59 || sec > 60 {
        return None;
    }
    let mut i = 8;
    if b.get(i) == Some(&b'.') {
        i += 1;
        let frac_start = i;
        while i < b.len() && b[i].is_ascii_digit() {
            i += 1;
        }
        if i == frac_start {
            return None;
        }
    }
    Some(&s[i..])
}

#[cfg(feature = "toml-datetime")]
fn is_valid_offset(s: &str) -> bool {
    let b = s.as_bytes();
    if b == b"Z" || b == b"z" {
        return true;
    }
    if b.len() == 6 && matches!(b[0], b'+' | b'-') && b[3] == b':' {
        if let (Some(h), Some(m)) = (parse_2digits(&b[1..3]), parse_2digits(&b[4..6])) {
            return h <= 23 && m <= 59;
        }
    }
    false
}

#[cfg(feature = "toml-datetime")]
fn parse_datetime(s: &str) -> Option<crate::value::Datetime> {
    use crate::value::{Datetime, DatetimeKind};
    if is_valid_date(s) {
        return Some(Datetime {
            raw: s.to_string(),
            kind: DatetimeKind::LocalDate,
        });
    }
    if let Some(rem) = parse_time_prefix(s) {
        if rem.is_empty() {
            return Some(Datetime {
                raw: s.to_string(),
                kind: DatetimeKind::LocalTime,
            });
        }
    }
    let b = s.as_bytes();
    if b.len() >= 19 && is_valid_date(&s[..10]) && matches!(b[10], b'T' | b't' | b' ') {
        if let Some(rem) = parse_time_prefix(&s[11..]) {
            if rem.is_empty() {
                return Some(Datetime {
                    raw: s.to_string(),
                    kind: DatetimeKind::LocalDateTime,
                });
            }
            if is_valid_offset(rem) {
                return Some(Datetime {
                    raw: s.to_string(),
                    kind: DatetimeKind::OffsetDateTime,
                });
            }
        }
    }
    None
}
