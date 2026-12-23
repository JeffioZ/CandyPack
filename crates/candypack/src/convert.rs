#![forbid(unsafe_code)]

//! 100% safe bidirectional conversion between [`Value`] and any [`Pack`] / [`Unpack`] type.

use crate::error::{Error, ErrorKind, Result};
use crate::reflect::{
    EnumDesc, EnumTagging, FIELD_FLATTEN, Pack, Peek, STRUCT_DENY_UNKNOWN, STRUCT_TUPLE, Slot,
    TypeKind, Unpack, VariantKind, unpack_root,
};
use crate::value::{Table, Value};

impl Value {
    /// Converts any [`Pack`] value into a dynamic [`Value`].
    pub fn from_typed<T: Pack>(val: &T) -> Result<Value> {
        peek_to_value(Peek::new(val))
    }

    /// Converts this [`Value`] into a strongly-typed [`Unpack`] value.
    pub fn into_typed<T: Unpack>(self) -> Result<T> {
        unpack_root(|slot| write_value_to_slot(self, slot))
    }
}

pub(crate) fn peek_to_value(peek: Peek<'_>) -> Result<Value> {
    match peek.kind() {
        TypeKind::Unit => Ok(Value::Null),
        TypeKind::Bool => Ok(Value::Bool(peek.as_bool().unwrap_or(false))),
        TypeKind::Char => Ok(Value::Str(peek.as_char().unwrap_or('\0').to_string())),
        TypeKind::I8 | TypeKind::I16 | TypeKind::I32 | TypeKind::I64 | TypeKind::Isize => {
            Ok(Value::Int(peek.as_i64().ok_or_else(|| {
                Error::new(ErrorKind::OutOfRange, "signed integer out of i64 range")
            })?))
        }
        TypeKind::U8 | TypeKind::U16 | TypeKind::U32 | TypeKind::U64 | TypeKind::Usize => {
            Ok(Value::Uint(peek.as_u64().ok_or_else(|| {
                Error::new(ErrorKind::OutOfRange, "unsigned integer out of u64 range")
            })?))
        }
        TypeKind::I128 => {
            let v = peek.as_i128().unwrap_or(0);
            i64::try_from(v)
                .map(Value::Int)
                .or_else(|_| u64::try_from(v).map(Value::Uint))
                .map_err(|_| Error::new(ErrorKind::OutOfRange, "i128 out of Value range"))
        }
        TypeKind::U128 => {
            let v = peek.as_u128().unwrap_or(0);
            u64::try_from(v)
                .map(Value::Uint)
                .map_err(|_| Error::new(ErrorKind::OutOfRange, "u128 out of Value range"))
        }
        TypeKind::F32 | TypeKind::F64 => Ok(Value::Float(peek.as_f64().unwrap_or(0.0))),
        TypeKind::String | TypeKind::CowStr => {
            Ok(Value::Str(peek.as_str().unwrap_or("").to_string()))
        }
        TypeKind::PathBuf => Ok(Value::Str(peek.as_path_str()?.to_string())),
        TypeKind::Value => Ok(peek.as_value().cloned().unwrap_or(Value::Null)),
        TypeKind::Newtype(_) => peek_to_value(peek.unwrap_newtype().unwrap()),
        TypeKind::Boxed(_) => peek_to_value(peek.unwrap_box().unwrap()),
        TypeKind::Option(_) => match peek.unwrap_option().unwrap() {
            Some(inner) => peek_to_value(inner),
            None => Ok(Value::Null),
        },
        TypeKind::List(_) => {
            let mut arr = Vec::with_capacity(peek.list_len());
            peek.for_each_list(|elem| {
                arr.push(peek_to_value(elem)?);
                Ok(())
            })?;
            Ok(Value::Array(arr))
        }
        TypeKind::Array(ad) => {
            let mut arr = Vec::with_capacity(ad.len);
            peek.for_each_array(|elem| {
                arr.push(peek_to_value(elem)?);
                Ok(())
            })?;
            Ok(Value::Array(arr))
        }
        TypeKind::Tuple(td) => {
            let mut arr = Vec::with_capacity(td.elems.len());
            peek.for_each_tuple(|elem| {
                arr.push(peek_to_value(elem)?);
                Ok(())
            })?;
            Ok(Value::Array(arr))
        }
        TypeKind::Map(_) => {
            let mut tbl = Table::new();
            peek.for_each_map(|k, v| {
                tbl.insert(k.to_string(), peek_to_value(v)?);
                Ok(())
            })?;
            Ok(Value::Table(tbl))
        }
        TypeKind::Struct(sd) => {
            if (sd.flags & STRUCT_TUPLE) != 0 {
                let mut arr = Vec::with_capacity(sd.fields.len());
                for field in sd.fields {
                    if peek.field_should_skip(field) {
                        continue;
                    }
                    let val = match peek.field_custom_ser(field) {
                        Some(res) => res?,
                        None => peek_to_value(peek.field_peek(field))?,
                    };
                    arr.push(val);
                }
                return Ok(Value::Array(arr));
            }
            let mut tbl = Table::new();
            for field in sd.fields {
                if peek.field_should_skip(field) {
                    continue;
                }
                let val = match peek.field_custom_ser(field) {
                    Some(res) => res?,
                    None => peek_to_value(peek.field_peek(field))?,
                };
                if (field.flags & FIELD_FLATTEN) != 0 {
                    if let Value::Table(sub) = val {
                        for (k, v) in sub {
                            tbl.insert(k, v);
                        }
                    } else {
                        return Err(Error::new(
                            ErrorKind::TypeMismatch,
                            format!("flattened field `{}` must serialize to a table", field.name),
                        ));
                    }
                } else {
                    tbl.insert(field.name.to_string(), val);
                }
            }
            Ok(Value::Table(tbl))
        }
        TypeKind::Enum(ed) => {
            let (idx, payload) = peek.pack_enum()?;
            let var = &ed.variants[idx];
            match ed.tagging {
                EnumTagging::External => match var.kind {
                    VariantKind::Unit => Ok(Value::Str(var.name.to_string())),
                    _ => {
                        let mut tbl = Table::new();
                        tbl.insert(var.name.to_string(), payload);
                        Ok(Value::Table(tbl))
                    }
                },
                EnumTagging::Internal { tag } => match var.kind {
                    VariantKind::Unit => {
                        let mut tbl = Table::new();
                        tbl.insert(tag.to_string(), Value::Str(var.name.to_string()));
                        Ok(Value::Table(tbl))
                    }
                    _ => {
                        if let Value::Table(mut tbl) = payload {
                            tbl.insert(tag.to_string(), Value::Str(var.name.to_string()));
                            Ok(Value::Table(tbl))
                        } else {
                            Err(Error::new(
                                ErrorKind::UnsupportedValue,
                                "internally tagged enum variant must serialize to a table",
                            ))
                        }
                    }
                },
                EnumTagging::Adjacent { tag, content } => {
                    let mut tbl = Table::new();
                    tbl.insert(tag.to_string(), Value::Str(var.name.to_string()));
                    if !matches!(var.kind, VariantKind::Unit) {
                        tbl.insert(content.to_string(), payload);
                    }
                    Ok(Value::Table(tbl))
                }
                EnumTagging::Untagged => Ok(payload),
            }
        }
    }
}

pub(crate) fn write_value_to_slot(val: Value, slot: Slot<'_>) -> Result<()> {
    match slot.kind() {
        TypeKind::Value => return slot.write_value(val),
        TypeKind::Newtype(_) => return write_value_to_slot(val, slot.into_newtype()?),
        TypeKind::Boxed(_) => {
            return slot.write_box(|inner| write_value_to_slot(val.clone(), inner));
        }
        TypeKind::Option(_) => {
            return if val.is_null() {
                slot.write_none()
            } else {
                slot.write_some(|inner| write_value_to_slot(val.clone(), inner))
            };
        }
        _ => {}
    }

    match slot.kind() {
        TypeKind::Unit => match val {
            Value::Null => slot.write_unit(),
            _ => Err(Error::new(
                ErrorKind::TypeMismatch,
                "expected null for unit",
            )),
        },
        TypeKind::Bool => match val {
            Value::Bool(b) => slot.write_bool(b),
            _ => Err(Error::new(ErrorKind::TypeMismatch, "expected bool")),
        },
        TypeKind::I8
        | TypeKind::I16
        | TypeKind::I32
        | TypeKind::I64
        | TypeKind::I128
        | TypeKind::Isize
        | TypeKind::U8
        | TypeKind::U16
        | TypeKind::U32
        | TypeKind::U64
        | TypeKind::U128
        | TypeKind::Usize => match val {
            Value::Int(i) => slot.write_i64(i),
            Value::Uint(u) => slot.write_u64(u),
            _ => Err(Error::new(ErrorKind::TypeMismatch, "expected integer")),
        },
        TypeKind::F32 | TypeKind::F64 => match val {
            Value::Float(f) => slot.write_f64(f),
            Value::Int(i) => slot.write_i64(i),
            Value::Uint(u) => slot.write_u64(u),
            _ => Err(Error::new(ErrorKind::TypeMismatch, "expected number")),
        },
        TypeKind::String | TypeKind::CowStr | TypeKind::PathBuf | TypeKind::Char => match val {
            Value::Str(s) => slot.write_str(s),
            _ => Err(Error::new(ErrorKind::TypeMismatch, "expected string")),
        },
        TypeKind::List(_) => match val {
            Value::Array(arr) => slot.write_list(|lw| {
                for (i, item) in arr.into_iter().enumerate() {
                    let mut item = Some(item);
                    lw.push(|es| write_value_to_slot(item.take().unwrap(), es))
                        .map_err(|e| e.prepend_index(i))?;
                }
                Ok(())
            }),
            _ => Err(Error::new(ErrorKind::TypeMismatch, "expected array")),
        },
        TypeKind::Array(ad) => match val {
            Value::Array(arr) => {
                if arr.len() != ad.len {
                    return Err(Error::new(
                        ErrorKind::TypeMismatch,
                        format!("expected array of length {}, got {}", ad.len, arr.len()),
                    ));
                }
                let mut iter = arr.into_iter();
                slot.write_array(|i, es| {
                    write_value_to_slot(iter.next().unwrap(), es).map_err(|e| e.prepend_index(i))
                })
            }
            _ => Err(Error::new(ErrorKind::TypeMismatch, "expected array")),
        },
        TypeKind::Tuple(td) => match val {
            Value::Array(arr) => {
                if arr.len() != td.elems.len() {
                    return Err(Error::new(
                        ErrorKind::TypeMismatch,
                        format!(
                            "expected tuple of length {}, got {}",
                            td.elems.len(),
                            arr.len()
                        ),
                    ));
                }
                let mut iter = arr.into_iter();
                slot.write_tuple(|i, es| {
                    write_value_to_slot(iter.next().unwrap(), es).map_err(|e| e.prepend_index(i))
                })
            }
            _ => Err(Error::new(
                ErrorKind::TypeMismatch,
                "expected array for tuple",
            )),
        },
        TypeKind::Map(_) => match val {
            Value::Table(tbl) => slot.write_map(|mw| {
                for (k, v) in tbl {
                    let mut v = Some(v);
                    let err_key = k.clone();
                    mw.insert(k, |vs| write_value_to_slot(v.take().unwrap(), vs))
                        .map_err(|e| e.prepend_field(&err_key))?;
                }
                Ok(())
            }),
            _ => Err(Error::new(ErrorKind::TypeMismatch, "expected table/object")),
        },
        TypeKind::Struct(sd) => {
            if (sd.flags & STRUCT_TUPLE) != 0 {
                let Value::Array(arr) = val else {
                    return Err(Error::new(
                        ErrorKind::TypeMismatch,
                        "expected array for tuple struct",
                    ));
                };
                if arr.len() != sd.fields.len() {
                    return Err(Error::new(
                        ErrorKind::TypeMismatch,
                        format!(
                            "expected {} tuple fields, got {}",
                            sd.fields.len(),
                            arr.len()
                        ),
                    ));
                }
                return slot.write_struct(|sw| {
                    for (i, item) in arr.into_iter().enumerate() {
                        sw.write_field(i, |fs| write_value_to_slot(item, fs))
                            .map_err(|e| e.prepend_index(i))?;
                    }
                    Ok(())
                });
            }
            let Value::Table(tbl) = val else {
                return Err(Error::new(
                    ErrorKind::TypeMismatch,
                    "expected table/object for struct",
                ));
            };
            slot.write_struct(|sw| {
                let has_flatten = sd.fields.iter().any(|f| (f.flags & FIELD_FLATTEN) != 0);
                let mut leftover = if has_flatten {
                    Some(Table::new())
                } else {
                    None
                };
                for (k, v) in tbl {
                    if let Some(idx) = sw.find_field(&k) {
                        sw.write_field(idx, |fs| write_value_to_slot(v, fs))
                            .map_err(|e| e.prepend_field(&k))?;
                    } else if let Some(ref mut rem) = leftover {
                        rem.insert(k, v);
                    } else if (sd.flags & STRUCT_DENY_UNKNOWN) != 0 {
                        return Err(Error::new(
                            ErrorKind::UnknownField,
                            format!("unknown field `{k}`"),
                        ));
                    }
                }
                if let Some(rem) = leftover {
                    for (idx, field) in sd.fields.iter().enumerate() {
                        if (field.flags & FIELD_FLATTEN) != 0 {
                            let sub = rem.clone();
                            sw.write_field(idx, |fs| write_value_to_slot(Value::Table(sub), fs))?;
                        }
                    }
                }
                Ok(())
            })
        }
        TypeKind::Enum(ed) => write_enum_from_value(val, ed, slot),
        TypeKind::Value | TypeKind::Newtype(_) | TypeKind::Boxed(_) | TypeKind::Option(_) => {
            unreachable!()
        }
    }
}

fn find_variant(ed: &'static EnumDesc, name: &str) -> Option<usize> {
    ed.variants
        .iter()
        .position(|v| !v.skip && (v.name == name || v.aliases.contains(&name)))
        .or_else(|| ed.variants.iter().position(|v| v.is_other))
}

fn write_enum_from_value(val: Value, ed: &'static EnumDesc, slot: Slot<'_>) -> Result<()> {
    match ed.tagging {
        EnumTagging::External => match val {
            Value::Str(s) => {
                let idx = find_variant(ed, &s).ok_or_else(|| {
                    Error::new(ErrorKind::UnknownVariant, format!("unknown variant `{s}`"))
                })?;
                slot.write_enum_variant(idx, Value::Null)
            }
            Value::Table(tbl) if tbl.len() == 1 => {
                let (k, payload) = tbl.into_iter().next().unwrap();
                let idx = find_variant(ed, &k).ok_or_else(|| {
                    Error::new(ErrorKind::UnknownVariant, format!("unknown variant `{k}`"))
                })?;
                slot.write_enum_variant(idx, payload)
            }
            _ => Err(Error::new(
                ErrorKind::TypeMismatch,
                "expected string or single-key table for enum",
            )),
        },
        EnumTagging::Internal { tag } => {
            let Value::Table(mut tbl) = val else {
                return Err(Error::new(
                    ErrorKind::TypeMismatch,
                    "expected table for internally tagged enum",
                ));
            };
            let tag_val = tbl.remove(tag).ok_or_else(|| {
                Error::new(
                    ErrorKind::MissingField,
                    format!("missing enum tag field `{tag}`"),
                )
            })?;
            let Value::Str(name) = tag_val else {
                return Err(Error::new(
                    ErrorKind::TypeMismatch,
                    format!("enum tag `{tag}` must be a string"),
                ));
            };
            let idx = find_variant(ed, &name).ok_or_else(|| {
                Error::new(
                    ErrorKind::UnknownVariant,
                    format!("unknown variant `{name}`"),
                )
            })?;
            slot.write_enum_variant(idx, Value::Table(tbl))
        }
        EnumTagging::Adjacent { tag, content } => {
            let Value::Table(mut tbl) = val else {
                return Err(Error::new(
                    ErrorKind::TypeMismatch,
                    "expected table for adjacently tagged enum",
                ));
            };
            let tag_val = tbl.remove(tag).ok_or_else(|| {
                Error::new(
                    ErrorKind::MissingField,
                    format!("missing enum tag field `{tag}`"),
                )
            })?;
            let Value::Str(name) = tag_val else {
                return Err(Error::new(
                    ErrorKind::TypeMismatch,
                    format!("enum tag `{tag}` must be a string"),
                ));
            };
            let idx = find_variant(ed, &name).ok_or_else(|| {
                Error::new(
                    ErrorKind::UnknownVariant,
                    format!("unknown variant `{name}`"),
                )
            })?;
            let payload = tbl.remove(content).unwrap_or(Value::Null);
            slot.write_enum_variant(idx, payload)
        }
        EnumTagging::Untagged => {
            for (idx, var) in ed.variants.iter().enumerate() {
                if var.skip {
                    continue;
                }
                let shape_ok = match (&val, var.kind) {
                    (Value::Null, VariantKind::Unit) => true,
                    (Value::Table(_), VariantKind::Struct(_)) => true,
                    (Value::Array(_), VariantKind::Tuple(_)) => true,
                    (v, VariantKind::Newtype(inner)) => value_matches_kind(v, &inner().kind),
                    _ => false,
                };
                if shape_ok {
                    return slot.write_enum_variant(idx, val);
                }
            }
            Err(Error::new(
                ErrorKind::TypeMismatch,
                "data did not match any variant of untagged enum",
            ))
        }
    }
}

fn value_matches_kind(val: &Value, kind: &TypeKind) -> bool {
    match kind {
        TypeKind::Value => true,
        TypeKind::Newtype(inner) => value_matches_kind(val, &inner().kind),
        TypeKind::Boxed(bd) => value_matches_kind(val, &(bd.inner)().kind),
        TypeKind::Option(od) => val.is_null() || value_matches_kind(val, &(od.inner)().kind),
        TypeKind::Unit => val.is_null(),
        TypeKind::Bool => matches!(val, Value::Bool(_)),
        TypeKind::I8
        | TypeKind::I16
        | TypeKind::I32
        | TypeKind::I64
        | TypeKind::I128
        | TypeKind::Isize
        | TypeKind::U8
        | TypeKind::U16
        | TypeKind::U32
        | TypeKind::U64
        | TypeKind::U128
        | TypeKind::Usize => matches!(val, Value::Int(_) | Value::Uint(_)),
        TypeKind::F32 | TypeKind::F64 => {
            matches!(val, Value::Float(_) | Value::Int(_) | Value::Uint(_))
        }
        TypeKind::String | TypeKind::CowStr | TypeKind::PathBuf | TypeKind::Char => {
            matches!(val, Value::Str(_))
        }
        TypeKind::List(_) | TypeKind::Array(_) | TypeKind::Tuple(_) => {
            matches!(val, Value::Array(_))
        }
        TypeKind::Map(_) => matches!(val, Value::Table(_)),
        TypeKind::Struct(sd) => {
            if (sd.flags & STRUCT_TUPLE) != 0 {
                matches!(val, Value::Array(_))
            } else {
                matches!(val, Value::Table(_))
            }
        }
        TypeKind::Enum(_) => matches!(val, Value::Str(_) | Value::Table(_)),
    }
}
