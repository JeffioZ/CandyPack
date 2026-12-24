use std::fmt::Write;

use crate::parse::{Field, Item, ItemKind, Variant, VariantFields};

pub(crate) fn generate(item: &Item, do_pack: bool, do_unpack: bool) -> Result<String, String> {
    let (impl_gen, ty_gen, where_reflect, where_pack, where_unpack) = build_generics(item);
    let mut out = String::with_capacity(2048);

    match &item.kind {
        ItemKind::StructUnit => {
            let def_fn = if item.attrs.default {
                "Some(::candypack::reflect::default_erased::<Self>)"
            } else {
                "None"
            };
            writeln!(
                out,
                "impl{impl_gen} ::candypack::reflect::Reflect for {name}{ty_gen} {where_reflect} {{
    const DESC: &'static ::candypack::reflect::TypeDesc = const {{
        &::candypack::reflect::TypeDesc {{
            name: \"{name}\",
            size: ::core::mem::size_of::<Self>(),
            align: ::core::mem::align_of::<Self>(),
            kind: ::candypack::reflect::TypeKind::Unit,
            default_in_place: {def_fn},
            drop_in_place: ::candypack::reflect::drop_erased::<Self>,
        }}
    }};
}}",
                name = item.name
            )
            .unwrap();
        }
        ItemKind::StructTuple(fields) if item.attrs.transparent => {
            if fields.len() != 1 {
                return Err("`#[pack(transparent)]` requires a single-field struct".to_string());
            }
            let inner_ty = &fields[0].ty;
            let def_fn = if item.attrs.default {
                "Some(::candypack::reflect::default_erased::<Self>)"
            } else {
                "None"
            };
            writeln!(
                out,
                "impl{impl_gen} ::candypack::reflect::Reflect for {name}{ty_gen} {where_reflect} {{
    const DESC: &'static ::candypack::reflect::TypeDesc = const {{
        assert!(
            ::core::mem::offset_of!(Self, 0) == 0
                && ::core::mem::size_of::<Self>() == ::core::mem::size_of::<{inner_ty}>()
                && ::core::mem::align_of::<Self>() == ::core::mem::align_of::<{inner_ty}>()
        );
        &::candypack::reflect::TypeDesc {{
            name: \"{name}\",
            size: ::core::mem::size_of::<Self>(),
            align: ::core::mem::align_of::<Self>(),
            kind: ::candypack::reflect::TypeKind::Newtype(::candypack::reflect::desc_of::<{inner_ty}>),
            default_in_place: {def_fn},
            drop_in_place: ::candypack::reflect::drop_erased::<Self>,
        }}
    }};
}}",
                name = item.name
            )
            .unwrap();
        }
        ItemKind::StructNamed(fields) => {
            if item.attrs.transparent {
                if fields.len() != 1 {
                    return Err("`#[pack(transparent)]` requires a single-field struct".to_string());
                }
                let inner_ty = &fields[0].ty;
                let field_ident = fields[0].ident.as_deref().unwrap();
                let def_fn = if item.attrs.default {
                    "Some(::candypack::reflect::default_erased::<Self>)"
                } else {
                    "None"
                };
                writeln!(
                    out,
                    "impl{impl_gen} ::candypack::reflect::Reflect for {name}{ty_gen} {where_reflect} {{
    const DESC: &'static ::candypack::reflect::TypeDesc = const {{
        assert!(
            ::core::mem::offset_of!(Self, {field_ident}) == 0
                && ::core::mem::size_of::<Self>() == ::core::mem::size_of::<{inner_ty}>()
                && ::core::mem::align_of::<Self>() == ::core::mem::align_of::<{inner_ty}>()
        );
        &::candypack::reflect::TypeDesc {{
            name: \"{name}\",
            size: ::core::mem::size_of::<Self>(),
            align: ::core::mem::align_of::<Self>(),
            kind: ::candypack::reflect::TypeKind::Newtype(::candypack::reflect::desc_of::<{inner_ty}>),
            default_in_place: {def_fn},
            drop_in_place: ::candypack::reflect::drop_erased::<Self>,
        }}
    }};
}}",
                    name = item.name
                )
                .unwrap();
            } else {
                gen_struct_impl(
                    &mut out,
                    item,
                    fields,
                    false,
                    &impl_gen,
                    &ty_gen,
                    &where_reflect,
                    do_pack,
                    do_unpack,
                )?;
            }
        }
        ItemKind::StructTuple(fields) => {
            gen_struct_impl(
                &mut out,
                item,
                fields,
                true,
                &impl_gen,
                &ty_gen,
                &where_reflect,
                do_pack,
                do_unpack,
            )?;
        }
        ItemKind::Enum(variants) => {
            gen_enum_impl(
                &mut out,
                item,
                variants,
                &impl_gen,
                &ty_gen,
                &where_reflect,
                do_pack,
                do_unpack,
            )?;
        }
    }

    if do_pack {
        writeln!(
            out,
            "impl{impl_gen} ::candypack::reflect::Pack for {name}{ty_gen} {where_pack} {{}}",
            name = item.name
        )
        .unwrap();
    }
    if do_unpack {
        writeln!(
            out,
            "impl{impl_gen} ::candypack::reflect::Unpack for {name}{ty_gen} {where_unpack} {{}}",
            name = item.name
        )
        .unwrap();
    }

    Ok(out)
}

#[allow(clippy::too_many_arguments)]
fn gen_struct_impl(
    out: &mut String,
    item: &Item,
    fields: &[Field],
    is_tuple: bool,
    impl_gen: &str,
    ty_gen: &str,
    where_reflect: &str,
    do_pack: bool,
    do_unpack: bool,
) -> Result<(), String> {
    let mut sflags = 0u16;
    if item.attrs.default {
        sflags |= 1 << 0; // STRUCT_HAS_DEFAULT
    }
    if item.attrs.deny_unknown_fields {
        sflags |= 1 << 1; // STRUCT_DENY_UNKNOWN
    }
    if is_tuple {
        sflags |= 1 << 2; // STRUCT_TUPLE
    }
    let def_fn = if item.attrs.default {
        "Some(::candypack::reflect::default_erased::<Self>)"
    } else {
        "None"
    };

    let mut fields_code = String::new();
    for (idx, f) in fields.iter().enumerate() {
        let raw_name = f.ident.as_deref().map(strip_raw_ident).unwrap_or_default();
        let ser_name = if let Some(ref r) = f.attrs.rename {
            r.clone()
        } else if let Some(ref rule) = item.attrs.rename_all {
            apply_rename_all(raw_name, rule)?
        } else if is_tuple {
            idx.to_string()
        } else {
            raw_name.to_string()
        };
        let mut fflags = 0u16;
        if f.attrs.skip_ser {
            fflags |= 1 << 0;
        }
        if f.attrs.skip_de {
            fflags |= 1 << 1;
        }
        if f.attrs.flatten {
            fflags |= 1 << 2;
        }
        if f.attrs.default {
            fflags |= 1 << 3;
        }
        let offset_expr = if is_tuple {
            format!("::core::mem::offset_of!(Self, {idx})")
        } else {
            format!(
                "::core::mem::offset_of!(Self, {})",
                f.ident.as_ref().unwrap()
            )
        };
        let aliases_code = format!(
            "&[{}]",
            f.attrs
                .aliases
                .iter()
                .map(|a| format!("\"{}\"", escape_rust(a)))
                .collect::<Vec<_>>()
                .join(", ")
        );
        let ty = &f.ty;
        let turbo = if item.generics.is_empty() {
            String::new()
        } else {
            format!("::{ty_gen}")
        };
        let default_fn_code = if let Some(ref df) = f.attrs.default_fn {
            format!(
                "Some({{ unsafe fn _def{idx}{impl_gen}(p: ::candypack::reflect::PtrUninit<'_>) {where_reflect} {{ let _ = p.write::<{ty}>({df}()); }} _def{idx}{turbo} }})"
            )
        } else {
            "None".to_string()
        };
        let skip_if_code = if do_pack && let Some(ref sf) = f.attrs.skip_ser_if {
            format!(
                "Some({{ unsafe fn _skip{idx}{impl_gen}(p: ::candypack::reflect::PtrConst<'_>) -> bool {where_reflect} {{ {sf}(p.as_ref::<{ty}>()) }} _skip{idx}{turbo} }})"
            )
        } else {
            "None".to_string()
        };
        let custom_ser_code = if do_pack && let Some(ref wm) = f.attrs.with {
            format!(
                "Some({{ unsafe fn _cser{idx}{impl_gen}(p: ::candypack::reflect::PtrConst<'_>) -> ::candypack::Result<::candypack::Value> {where_reflect} {{ {wm}::pack(p.as_ref::<{ty}>()) }} _cser{idx}{turbo} }})"
            )
        } else {
            "None".to_string()
        };
        let custom_de_code = if do_unpack && let Some(ref wm) = f.attrs.with {
            format!(
                "Some({{ unsafe fn _cde{idx}{impl_gen}(v: ::candypack::Value, p: ::candypack::reflect::PtrUninit<'_>) -> ::candypack::Result<()> {where_reflect} {{ let val: {ty} = {wm}::unpack(v)?; let _ = p.write(val); Ok(()) }} _cde{idx}{turbo} }})"
            )
        } else {
            "None".to_string()
        };

        let ty_ref_code = if f.attrs.with.is_some() {
            format!("::candypack::reflect::opaque_desc_of::<{ty}>")
        } else {
            format!("::candypack::reflect::desc_of::<{ty}>")
        };

        writeln!(
            fields_code,
            "                ::candypack::reflect::FieldDesc {{
                    name: \"{ser_name}\",
                    aliases: {aliases_code},
                    offset: {offset_expr},
                    ty: {ty_ref_code},
                    flags: {fflags},
                    default_fn: {default_fn_code},
                    skip_ser_if: {skip_if_code},
                    custom_ser: {custom_ser_code},
                    custom_de: {custom_de_code},
                }},",
            ser_name = escape_rust(&ser_name),
        )
        .unwrap();
    }

    writeln!(
        out,
        "impl{impl_gen} ::candypack::reflect::Reflect for {name}{ty_gen} {where_reflect} {{
    const DESC: &'static ::candypack::reflect::TypeDesc = const {{
        &::candypack::reflect::TypeDesc {{
            name: \"{name}\",
            size: ::core::mem::size_of::<Self>(),
            align: ::core::mem::align_of::<Self>(),
            kind: ::candypack::reflect::TypeKind::Struct(&::candypack::reflect::StructDesc {{
                fields: &[
{fields_code}                ],
                flags: {sflags},
            }}),
            default_in_place: {def_fn},
            drop_in_place: ::candypack::reflect::drop_erased::<Self>,
        }}
    }};
}}",
        name = item.name
    )
    .unwrap();
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn gen_enum_impl(
    out: &mut String,
    item: &Item,
    variants: &[Variant],
    impl_gen: &str,
    ty_gen: &str,
    where_reflect: &str,
    do_pack: bool,
    do_unpack: bool,
) -> Result<(), String> {
    let tagging_code = if item.attrs.untagged {
        if item.attrs.tag.is_some() || item.attrs.content.is_some() {
            return Err("`untagged` cannot be combined with `tag` or `content`".to_string());
        }
        "::candypack::reflect::EnumTagging::Untagged".to_string()
    } else if let Some(ref tag) = item.attrs.tag {
        if let Some(ref content) = item.attrs.content {
            format!(
                "::candypack::reflect::EnumTagging::Adjacent {{ tag: \"{}\", content: \"{}\" }}",
                escape_rust(tag),
                escape_rust(content)
            )
        } else {
            format!(
                "::candypack::reflect::EnumTagging::Internal {{ tag: \"{}\" }}",
                escape_rust(tag)
            )
        }
    } else {
        "::candypack::reflect::EnumTagging::External".to_string()
    };

    let mut vars_meta = String::new();
    let mut pack_arms = String::new();
    let mut unpack_arms = String::new();

    for (idx, v) in variants.iter().enumerate() {
        let ser_name = if let Some(ref r) = v.attrs.rename {
            r.clone()
        } else if let Some(ref rule) = item.attrs.rename_all {
            apply_rename_all(&v.ident, rule)?
        } else {
            v.ident.clone()
        };
        let aliases_code = format!(
            "&[{}]",
            v.attrs
                .aliases
                .iter()
                .map(|a| format!("\"{}\"", escape_rust(a)))
                .collect::<Vec<_>>()
                .join(", ")
        );
        let vkind_code = match &v.fields {
            VariantFields::Unit => "::candypack::reflect::VariantKind::Unit".to_string(),
            VariantFields::Tuple(fs) if fs.len() == 1 => {
                format!(
                    "::candypack::reflect::VariantKind::Newtype(::candypack::reflect::desc_of::<{}>)",
                    fs[0].ty
                )
            }
            VariantFields::Tuple(fs) => {
                let list = fs
                    .iter()
                    .map(|f| format!("::candypack::reflect::desc_of::<{}>", f.ty))
                    .collect::<Vec<_>>()
                    .join(", ");
                format!("::candypack::reflect::VariantKind::Tuple(&[{list}])")
            }
            VariantFields::Named(_) => "::candypack::reflect::VariantKind::Struct(&[])".to_string(),
        };

        writeln!(
            vars_meta,
            "                ::candypack::reflect::VariantDesc {{
                    name: \"{ser_name}\",
                    aliases: {aliases_code},
                    kind: {vkind_code},
                    skip: {skip},
                    is_other: {is_other},
                }},",
            ser_name = escape_rust(&ser_name),
            skip = v.attrs.skip,
            is_other = v.attrs.other,
        )
        .unwrap();

        let vident = &v.ident;
        let enum_path = if item.generics.is_empty() {
            item.name.clone()
        } else {
            format!("{}::{ty_gen}", item.name)
        };
        match &v.fields {
            VariantFields::Unit => {
                writeln!(
                    pack_arms,
                    "                {enum_path}::{vident} => Ok(({idx}, ::candypack::Value::Null)),"
                )
                .unwrap();
                writeln!(
                    unpack_arms,
                    "                {idx} => {{ let _ = _out.write({enum_path}::{vident}); Ok(()) }}"
                )
                .unwrap();
            }
            VariantFields::Tuple(fs) if fs.len() == 1 => {
                let ty = &fs[0].ty;
                writeln!(
                    pack_arms,
                    "                {enum_path}::{vident}(_v0) => Ok(({idx}, ::candypack::reflect::__peek_to_value(_v0)?)),"
                )
                .unwrap();
                writeln!(
                    unpack_arms,
                    "                {idx} => {{ let _v0: {ty} = ::candypack::reflect::__value_to_typed(_payload)?; let _ = _out.write({enum_path}::{vident}(_v0)); Ok(()) }}"
                )
                .unwrap();
            }
            VariantFields::Tuple(fs) => {
                let bindings = (0..fs.len())
                    .map(|k| format!("_v{k}"))
                    .collect::<Vec<_>>()
                    .join(", ");
                let pushes = (0..fs.len())
                    .map(|k| format!("_arr.push(::candypack::reflect::__peek_to_value(_v{k})?);"))
                    .collect::<Vec<_>>()
                    .join(" ");
                writeln!(
                    pack_arms,
                    "                {enum_path}::{vident}({bindings}) => {{ let mut _arr = ::std::vec::Vec::new(); {pushes} Ok(({idx}, ::candypack::Value::Array(_arr))) }}"
                )
                .unwrap();
                let mut pops = String::new();
                for (k, f) in fs.iter().enumerate() {
                    write!(
                        pops,
                        "let _v{k}: {} = ::candypack::reflect::__value_to_typed(_it.next().ok_or_else(|| ::candypack::Error::new(::candypack::ErrorKind::TypeMismatch, \"tuple variant length mismatch\"))?)?; ",
                        f.ty
                    )
                    .unwrap();
                }
                writeln!(
                    unpack_arms,
                    "                {idx} => {{ let ::candypack::Value::Array(_arr) = _payload else {{ return Err(::candypack::Error::new(::candypack::ErrorKind::TypeMismatch, \"expected array for tuple variant\")); }}; let mut _it = _arr.into_iter(); {pops} let _ = _out.write({enum_path}::{vident}({bindings})); Ok(()) }}"
                )
                .unwrap();
            }
            VariantFields::Named(fs) => {
                let bindings = fs
                    .iter()
                    .map(|f| f.ident.as_deref().unwrap())
                    .collect::<Vec<_>>()
                    .join(", ");
                let mut inserts = String::new();
                let mut reads = String::new();
                for f in fs {
                    let fid = f.ident.as_deref().unwrap();
                    let raw_fname = strip_raw_ident(fid);
                    let fname_owned = if let Some(ref r) = f.attrs.rename {
                        r.clone()
                    } else if let Some(ref rule) = item.attrs.rename_all {
                        apply_rename_all(raw_fname, rule)?
                    } else {
                        raw_fname.to_string()
                    };
                    let fname = escape_rust(&fname_owned);
                    if !f.attrs.skip_ser {
                        if let Some(ref sf) = f.attrs.skip_ser_if {
                            write!(
                                inserts,
                                "if !{sf}({fid}) {{ _tbl.insert(::std::string::String::from(\"{fname}\"), ::candypack::reflect::__peek_to_value({fid})?); }} "
                            )
                            .unwrap();
                        } else {
                            write!(
                                inserts,
                                "_tbl.insert(::std::string::String::from(\"{fname}\"), ::candypack::reflect::__peek_to_value({fid})?); "
                            )
                            .unwrap();
                        }
                    }
                    let ty = &f.ty;
                    if f.attrs.skip_de {
                        if let Some(ref df) = f.attrs.default_fn {
                            write!(reads, "let {fid}: {ty} = {df}(); ").unwrap();
                        } else {
                            write!(
                                reads,
                                "let {fid}: {ty} = ::core::default::Default::default(); "
                            )
                            .unwrap();
                        }
                    } else {
                        let mut lookup = format!("_tbl.remove(\"{fname}\")");
                        for alias in &f.attrs.aliases {
                            write!(
                                lookup,
                                ".or_else(|| _tbl.remove(\"{}\"))",
                                escape_rust(alias)
                            )
                            .unwrap();
                        }
                        if let Some(ref df) = f.attrs.default_fn {
                            write!(
                                reads,
                                "let {fid}: {ty} = match {lookup} {{ Some(_v) => ::candypack::reflect::__value_to_typed(_v)?, None => {df}() }}; "
                            )
                            .unwrap();
                        } else if f.attrs.default {
                            write!(
                                reads,
                                "let {fid}: {ty} = match {lookup} {{ Some(_v) => ::candypack::reflect::__value_to_typed(_v)?, None => ::core::default::Default::default() }}; "
                            )
                            .unwrap();
                        } else {
                            write!(
                                reads,
                                "let {fid}: {ty} = match {lookup} {{ Some(_v) => ::candypack::reflect::__value_to_typed(_v)?, None => ::candypack::reflect::__missing_field_or_none(\"{fname}\")? }}; "
                            )
                            .unwrap();
                        }
                    }
                }
                writeln!(
                    pack_arms,
                    "                {enum_path}::{vident} {{ {bindings} }} => {{ let mut _tbl = ::candypack::Table::new(); {inserts} Ok(({idx}, ::candypack::Value::Table(_tbl))) }}"
                )
                .unwrap();
                writeln!(
                    unpack_arms,
                    "                {idx} => {{ let ::candypack::Value::Table(mut _tbl) = _payload else {{ return Err(::candypack::Error::new(::candypack::ErrorKind::TypeMismatch, \"expected table for struct variant\")); }}; {reads} let _ = _out.write({enum_path}::{vident} {{ {bindings} }}); Ok(()) }}"
                )
                .unwrap();
            }
        }
    }

    let def_fn = if item.attrs.default {
        "Some(::candypack::reflect::default_erased::<Self>)"
    } else {
        "None"
    };

    let enum_ty = format!("{}{ty_gen}", item.name);
    let turbo = if item.generics.is_empty() {
        String::new()
    } else {
        format!("::{ty_gen}")
    };
    let pack_fn = if do_pack {
        format!(
            "Some({{
                unsafe fn _pack_var{impl_gen}(p: ::candypack::reflect::PtrConst<'_>) -> ::candypack::Result<(usize, ::candypack::Value)> {where_reflect} {{
                    match p.as_ref::<{enum_ty}>() {{
{pack_arms}                    }}
                }}
                _pack_var{turbo}
            }})"
        )
    } else {
        "None".to_string()
    };

    let unpack_fn = if do_unpack {
        format!(
            "Some({{
                unsafe fn _unpack_var{impl_gen}(_idx: usize, _payload: ::candypack::Value, _out: ::candypack::reflect::PtrUninit<'_>) -> ::candypack::Result<()> {where_reflect} {{
                    match _idx {{
{unpack_arms}                        _ => Err(::candypack::Error::new(::candypack::ErrorKind::UnknownVariant, \"invalid variant index\")),
                    }}
                }}
                _unpack_var{turbo}
            }})"
        )
    } else {
        "None".to_string()
    };

    writeln!(
        out,
        "impl{impl_gen} ::candypack::reflect::Reflect for {name}{ty_gen} {where_reflect} {{
    const DESC: &'static ::candypack::reflect::TypeDesc = const {{
        &::candypack::reflect::TypeDesc {{
            name: \"{name}\",
            size: ::core::mem::size_of::<Self>(),
            align: ::core::mem::align_of::<Self>(),
            kind: ::candypack::reflect::TypeKind::Enum(&::candypack::reflect::EnumDesc {{
                tagging: {tagging_code},
                variants: &[
{vars_meta}                ],
                pack_variant: {pack_fn},
                unpack_variant: {unpack_fn},
            }}),
            default_in_place: {def_fn},
            drop_in_place: ::candypack::reflect::drop_erased::<Self>,
        }}
    }};
}}",
        name = item.name
    )
    .unwrap();
    Ok(())
}

fn build_generics(item: &Item) -> (String, String, String, String, String) {
    if item.generics.is_empty() {
        let wc = item
            .where_clause
            .as_ref()
            .map(|w| format!("where {w}"))
            .unwrap_or_default();
        return (String::new(), String::new(), wc.clone(), wc.clone(), wc);
    }
    let impl_gen = format!(
        "<{}>",
        item.generics
            .iter()
            .map(|g| g.raw.as_str())
            .collect::<Vec<_>>()
            .join(", ")
    );
    let ty_gen = format!(
        "<{}>",
        item.generics
            .iter()
            .map(|g| g.name.as_str())
            .collect::<Vec<_>>()
            .join(", ")
    );
    let make_where = |bound: &str| {
        let mut parts: Vec<String> = item
            .generics
            .iter()
            .filter(|g| g.is_type)
            .map(|g| format!("{}: {bound}", g.name))
            .collect();
        if let Some(ref w) = item.where_clause {
            parts.push(w.clone());
        }
        if parts.is_empty() {
            String::new()
        } else {
            format!("where {}", parts.join(", "))
        }
    };
    (
        impl_gen,
        ty_gen,
        make_where("::candypack::reflect::Reflect"),
        make_where("::candypack::reflect::Pack"),
        make_where("::candypack::reflect::Unpack"),
    )
}

fn strip_raw_ident(s: &str) -> &str {
    s.strip_prefix("r#").unwrap_or(s)
}

fn escape_rust(s: &str) -> String {
    s.replace('\\', "\\\\").replace('"', "\\\"")
}

fn apply_rename_all(ident: &str, rule: &str) -> Result<String, String> {
    let words = split_words(ident);
    match rule {
        "snake_case" => Ok(words.join("_")),
        "SCREAMING_SNAKE_CASE" => Ok(words.join("_").to_ascii_uppercase()),
        "kebab-case" => Ok(words.join("-")),
        "lowercase" => Ok(words.join("")),
        "PascalCase" => Ok(words
            .iter()
            .map(|w| capitalize(w))
            .collect::<Vec<_>>()
            .join("")),
        "camelCase" => {
            let mut out = String::new();
            for (i, w) in words.iter().enumerate() {
                if i == 0 {
                    out.push_str(w);
                } else {
                    out.push_str(&capitalize(w));
                }
            }
            Ok(out)
        }
        other => Err(format!("unsupported `rename_all = \"{other}\"`")),
    }
}

fn split_words(ident: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut cur = String::new();
    let chars: Vec<char> = ident.chars().collect();
    for (i, &ch) in chars.iter().enumerate() {
        if ch == '_' || ch == '-' {
            if !cur.is_empty() {
                words.push(mem_take_lower(&mut cur));
            }
            continue;
        }
        if ch.is_ascii_uppercase() && !cur.is_empty() {
            let prev_lower = i > 0 && chars[i - 1].is_ascii_lowercase();
            let next_lower = i + 1 < chars.len() && chars[i + 1].is_ascii_lowercase();
            if prev_lower || next_lower {
                words.push(mem_take_lower(&mut cur));
            }
        }
        cur.push(ch);
    }
    if !cur.is_empty() {
        words.push(mem_take_lower(&mut cur));
    }
    words
}

fn mem_take_lower(s: &mut String) -> String {
    let t = s.to_ascii_lowercase();
    s.clear();
    t
}

fn capitalize(w: &str) -> String {
    let mut c = w.chars();
    match c.next() {
        None => String::new(),
        Some(first) => first.to_ascii_uppercase().to_string() + c.as_str(),
    }
}
