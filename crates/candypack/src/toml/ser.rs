#![forbid(unsafe_code)]

use std::fmt::Write;

use crate::error::{Error, ErrorKind, Result};
use crate::toml::parser::is_bare_key_char;
use crate::util::{write_escaped_str, write_toml_f64};
use crate::value::{Table, Value};

pub(crate) fn serialize_document(val: &Value) -> Result<String> {
    let Value::Table(tbl) = val else {
        return Err(Error::new(
            ErrorKind::UnsupportedValue,
            "TOML root value must be a table/struct",
        ));
    };
    let mut out = String::with_capacity(256);
    let mut path = Vec::new();
    write_table(tbl, &mut path, &mut out, false)?;
    Ok(out)
}

fn write_key(out: &mut String, key: &str) {
    if !key.is_empty() && key.bytes().all(is_bare_key_char) {
        out.push_str(key);
    } else {
        write_escaped_str(out, key);
    }
}

fn write_header_path(out: &mut String, path: &[&str]) {
    for (i, seg) in path.iter().enumerate() {
        if i > 0 {
            out.push('.');
        }
        write_key(out, seg);
    }
}

fn is_array_of_tables(arr: &[Value]) -> bool {
    !arr.is_empty() && arr.iter().all(|v| matches!(v, Value::Table(_)))
}

fn write_table<'a>(
    tbl: &'a Table,
    path: &mut Vec<&'a str>,
    out: &mut String,
    emit_header: bool,
) -> Result<()> {
    let has_direct_scalars = tbl.values().any(|v| match v {
        Value::Null | Value::Table(_) => false,
        Value::Array(a) => !is_array_of_tables(a),
        _ => true,
    });
    let has_subtables = tbl.values().any(|v| match v {
        Value::Table(_) => true,
        Value::Array(a) => is_array_of_tables(a),
        _ => false,
    });

    if emit_header && (has_direct_scalars || !has_subtables) {
        if !out.is_empty() {
            out.push('\n');
        }
        out.push('[');
        write_header_path(out, path);
        out.push_str("]\n");
    }

    // Pass 1: Scalars and inline arrays.
    for (k, v) in tbl {
        match v {
            Value::Null | Value::Table(_) => continue,
            Value::Array(a) if is_array_of_tables(a) => continue,
            _ => {
                write_key(out, k);
                out.push_str(" = ");
                write_inline_value(v, out)?;
                out.push('\n');
            }
        }
    }

    // Pass 2: Standard subtables and arrays of tables.
    for (k, v) in tbl {
        match v {
            Value::Table(sub) => {
                path.push(k.as_str());
                write_table(sub, path, out, true)?;
                path.pop();
            }
            Value::Array(arr) if is_array_of_tables(arr) => {
                path.push(k.as_str());
                for item in arr {
                    if let Value::Table(sub) = item {
                        if !out.is_empty() {
                            out.push('\n');
                        }
                        out.push_str("[[");
                        write_header_path(out, path);
                        out.push_str("]]\n");
                        write_table(sub, path, out, false)?;
                    }
                }
                path.pop();
            }
            _ => {}
        }
    }
    Ok(())
}

fn write_inline_value(val: &Value, out: &mut String) -> Result<()> {
    match val {
        Value::Null => {
            return Err(Error::new(
                ErrorKind::UnsupportedValue,
                "TOML does not support null values inside arrays",
            ));
        }
        Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        Value::Int(i) => {
            let _ = write!(out, "{i}");
        }
        Value::Uint(u) => {
            if *u > i64::MAX as u64 {
                return Err(Error::new(
                    ErrorKind::OutOfRange,
                    "u64 exceeds TOML signed i64::MAX",
                ));
            }
            let _ = write!(out, "{u}");
        }
        Value::Float(f) => write_toml_f64(out, *f),
        Value::Str(s) => write_escaped_str(out, s),
        #[cfg(feature = "toml-datetime")]
        Value::Datetime(dt) => out.push_str(&dt.raw),
        Value::Array(arr) => {
            out.push('[');
            for (i, item) in arr.iter().enumerate() {
                if i > 0 {
                    out.push_str(", ");
                }
                write_inline_value(item, out)?;
            }
            out.push(']');
        }
        Value::Table(tbl) => {
            out.push('{');
            let mut first = true;
            for (k, v) in tbl {
                if v.is_null() {
                    continue;
                }
                if !first {
                    out.push_str(", ");
                }
                first = false;
                write_key(out, k);
                out.push_str(" = ");
                write_inline_value(v, out)?;
            }
            out.push('}');
        }
    }
    Ok(())
}
