#![forbid(unsafe_code)]

use std::fmt::Write;

use crate::error::{Error, ErrorKind, Result};
use crate::reflect::{EnumTagging, FIELD_FLATTEN, Peek, STRUCT_TUPLE, TypeKind, VariantKind};
use crate::util::{write_escaped_str, write_json_f64};
use crate::value::Value;

fn write_indent(out: &mut String, indent: usize) {
    for _ in 0..indent {
        out.push_str("  ");
    }
}

pub(crate) fn serialize_peek(
    peek: Peek<'_>,
    out: &mut String,
    pretty: bool,
    indent: usize,
) -> Result<()> {
    match peek.kind() {
        TypeKind::Unit => {
            out.push_str("null");
            Ok(())
        }
        TypeKind::Bool => {
            out.push_str(if peek.as_bool().unwrap_or(false) {
                "true"
            } else {
                "false"
            });
            Ok(())
        }
        TypeKind::Char => {
            let mut buf = [0u8; 4];
            let s = peek.as_char().unwrap_or('\0').encode_utf8(&mut buf);
            write_escaped_str(out, s);
            Ok(())
        }
        TypeKind::I8 | TypeKind::I16 | TypeKind::I32 | TypeKind::I64 | TypeKind::Isize => {
            let v = peek.as_i64().unwrap_or(0);
            let _ = write!(out, "{v}");
            Ok(())
        }
        TypeKind::U8 | TypeKind::U16 | TypeKind::U32 | TypeKind::U64 | TypeKind::Usize => {
            let v = peek.as_u64().unwrap_or(0);
            let _ = write!(out, "{v}");
            Ok(())
        }
        TypeKind::I128 => {
            let _ = write!(out, "{}", peek.as_i128().unwrap_or(0));
            Ok(())
        }
        TypeKind::U128 => {
            let _ = write!(out, "{}", peek.as_u128().unwrap_or(0));
            Ok(())
        }
        TypeKind::F32 | TypeKind::F64 => write_json_f64(out, peek.as_f64().unwrap_or(0.0)),
        TypeKind::String | TypeKind::CowStr => {
            write_escaped_str(out, peek.as_str().unwrap_or(""));
            Ok(())
        }
        TypeKind::PathBuf => {
            write_escaped_str(out, peek.as_path_str()?);
            Ok(())
        }
        TypeKind::Value => {
            if let Some(v) = peek.as_value() {
                serialize_value(v, out, pretty, indent)
            } else {
                out.push_str("null");
                Ok(())
            }
        }
        TypeKind::Newtype(_) => serialize_peek(peek.unwrap_newtype().unwrap(), out, pretty, indent),
        TypeKind::Boxed(_) => serialize_peek(peek.unwrap_box().unwrap(), out, pretty, indent),
        TypeKind::Option(_) => match peek.unwrap_option().unwrap() {
            Some(inner) => serialize_peek(inner, out, pretty, indent),
            None => {
                out.push_str("null");
                Ok(())
            }
        },
        TypeKind::List(_) => {
            let len = peek.list_len();
            if len == 0 {
                out.push_str("[]");
                return Ok(());
            }
            out.push('[');
            let mut first = true;
            peek.for_each_list(|elem| {
                if !first {
                    out.push(',');
                }
                first = false;
                if pretty {
                    out.push('\n');
                    write_indent(out, indent + 1);
                }
                serialize_peek(elem, out, pretty, indent + 1)
            })?;
            if pretty {
                out.push('\n');
                write_indent(out, indent);
            }
            out.push(']');
            Ok(())
        }
        TypeKind::Array(ad) => {
            if ad.len == 0 {
                out.push_str("[]");
                return Ok(());
            }
            out.push('[');
            let mut first = true;
            peek.for_each_array(|elem| {
                if !first {
                    out.push(',');
                }
                first = false;
                if pretty {
                    out.push('\n');
                    write_indent(out, indent + 1);
                }
                serialize_peek(elem, out, pretty, indent + 1)
            })?;
            if pretty {
                out.push('\n');
                write_indent(out, indent);
            }
            out.push(']');
            Ok(())
        }
        TypeKind::Tuple(td) => {
            if td.elems.is_empty() {
                out.push_str("[]");
                return Ok(());
            }
            out.push('[');
            let mut first = true;
            peek.for_each_tuple(|elem| {
                if !first {
                    out.push(',');
                }
                first = false;
                if pretty {
                    out.push('\n');
                    write_indent(out, indent + 1);
                }
                serialize_peek(elem, out, pretty, indent + 1)
            })?;
            if pretty {
                out.push('\n');
                write_indent(out, indent);
            }
            out.push(']');
            Ok(())
        }
        TypeKind::Map(_) => {
            if peek.map_len() == 0 {
                out.push_str("{}");
                return Ok(());
            }
            out.push('{');
            let mut first = true;
            peek.for_each_map(|k, v| {
                if !first {
                    out.push(',');
                }
                first = false;
                if pretty {
                    out.push('\n');
                    write_indent(out, indent + 1);
                }
                write_escaped_str(out, k);
                out.push_str(if pretty { ": " } else { ":" });
                serialize_peek(v, out, pretty, indent + 1)
            })?;
            if pretty {
                out.push('\n');
                write_indent(out, indent);
            }
            out.push('}');
            Ok(())
        }
        TypeKind::Struct(sd) => {
            if (sd.flags & STRUCT_TUPLE) != 0 {
                out.push('[');
                let mut first = true;
                for field in sd.fields {
                    if peek.field_should_skip(field) {
                        continue;
                    }
                    if !first {
                        out.push(',');
                    }
                    first = false;
                    if pretty {
                        out.push('\n');
                        write_indent(out, indent + 1);
                    }
                    if let Some(res) = peek.field_custom_ser(field) {
                        serialize_value(&res?, out, pretty, indent + 1)?;
                    } else {
                        serialize_peek(peek.field_peek(field), out, pretty, indent + 1)?;
                    }
                }
                if pretty && !first {
                    out.push('\n');
                    write_indent(out, indent);
                }
                out.push(']');
                return Ok(());
            }

            out.push('{');
            let mut first = true;
            for field in sd.fields {
                if peek.field_should_skip(field) {
                    continue;
                }
                if (field.flags & FIELD_FLATTEN) != 0 {
                    let val = match peek.field_custom_ser(field) {
                        Some(res) => res?,
                        None => crate::convert::peek_to_value(peek.field_peek(field))?,
                    };
                    let Value::Table(tbl) = val else {
                        return Err(Error::new(
                            ErrorKind::TypeMismatch,
                            format!(
                                "flattened field `{}` must serialize to an object",
                                field.name
                            ),
                        ));
                    };
                    for (k, v) in &tbl {
                        if !first {
                            out.push(',');
                        }
                        first = false;
                        if pretty {
                            out.push('\n');
                            write_indent(out, indent + 1);
                        }
                        write_escaped_str(out, k);
                        out.push_str(if pretty { ": " } else { ":" });
                        serialize_value(v, out, pretty, indent + 1)?;
                    }
                    continue;
                }
                if !first {
                    out.push(',');
                }
                first = false;
                if pretty {
                    out.push('\n');
                    write_indent(out, indent + 1);
                }
                write_escaped_str(out, field.name);
                out.push_str(if pretty { ": " } else { ":" });
                if let Some(res) = peek.field_custom_ser(field) {
                    serialize_value(&res?, out, pretty, indent + 1)?;
                } else {
                    serialize_peek(peek.field_peek(field), out, pretty, indent + 1)?;
                }
            }
            if pretty && !first {
                out.push('\n');
                write_indent(out, indent);
            }
            out.push('}');
            Ok(())
        }
        TypeKind::Enum(ed) => {
            if ed.tagging == EnumTagging::External {
                let (idx, _) = peek.pack_enum()?;
                let var = &ed.variants[idx];
                if matches!(var.kind, VariantKind::Unit) {
                    write_escaped_str(out, var.name);
                    return Ok(());
                }
            }
            let v = crate::convert::peek_to_value(peek)?;
            serialize_value(&v, out, pretty, indent)
        }
    }
}

pub(crate) fn serialize_value(
    val: &Value,
    out: &mut String,
    pretty: bool,
    indent: usize,
) -> Result<()> {
    match val {
        Value::Null => out.push_str("null"),
        Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        Value::Int(i) => {
            let _ = write!(out, "{i}");
        }
        Value::Uint(u) => {
            let _ = write!(out, "{u}");
        }
        Value::Float(f) => write_json_f64(out, *f)?,
        Value::Str(s) => write_escaped_str(out, s),
        #[cfg(feature = "toml-datetime")]
        Value::Datetime(dt) => write_escaped_str(out, &dt.raw),
        Value::Array(arr) => {
            if arr.is_empty() {
                out.push_str("[]");
                return Ok(());
            }
            out.push('[');
            for (i, item) in arr.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                if pretty {
                    out.push('\n');
                    write_indent(out, indent + 1);
                }
                serialize_value(item, out, pretty, indent + 1)?;
            }
            if pretty {
                out.push('\n');
                write_indent(out, indent);
            }
            out.push(']');
        }
        Value::Table(tbl) => {
            if tbl.is_empty() {
                out.push_str("{}");
                return Ok(());
            }
            out.push('{');
            for (i, (k, v)) in tbl.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                if pretty {
                    out.push('\n');
                    write_indent(out, indent + 1);
                }
                write_escaped_str(out, k);
                out.push_str(if pretty { ": " } else { ":" });
                serialize_value(v, out, pretty, indent + 1)?;
            }
            if pretty {
                out.push('\n');
                write_indent(out, indent);
            }
            out.push('}');
        }
    }
    Ok(())
}
