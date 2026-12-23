use proc_macro::{Delimiter, Group, Spacing, TokenStream, TokenTree};

#[derive(Default)]
pub(crate) struct ContainerAttrs {
    pub default: bool,
    pub rename_all: Option<String>,
    pub deny_unknown_fields: bool,
    pub transparent: bool,
    pub tag: Option<String>,
    pub content: Option<String>,
    pub untagged: bool,
}

#[derive(Default)]
pub(crate) struct FieldAttrs {
    pub default: bool,
    pub default_fn: Option<String>,
    pub rename: Option<String>,
    pub aliases: Vec<String>,
    pub skip_ser: bool,
    pub skip_de: bool,
    pub skip_ser_if: Option<String>,
    pub flatten: bool,
    pub with: Option<String>,
}

#[derive(Default)]
pub(crate) struct VariantAttrs {
    pub rename: Option<String>,
    pub aliases: Vec<String>,
    pub skip: bool,
    pub other: bool,
}

pub(crate) struct Field {
    pub ident: Option<String>,
    pub ty: String,
    pub attrs: FieldAttrs,
}

pub(crate) enum VariantFields {
    Unit,
    Tuple(Vec<Field>),
    Named(Vec<Field>),
}

pub(crate) struct Variant {
    pub ident: String,
    pub fields: VariantFields,
    pub attrs: VariantAttrs,
}

pub(crate) struct GenericParam {
    pub name: String,
    pub is_type: bool,
    pub raw: String,
}

pub(crate) enum ItemKind {
    StructNamed(Vec<Field>),
    StructTuple(Vec<Field>),
    StructUnit,
    Enum(Vec<Variant>),
}

pub(crate) struct Item {
    pub name: String,
    pub generics: Vec<GenericParam>,
    pub where_clause: Option<String>,
    pub attrs: ContainerAttrs,
    pub kind: ItemKind,
}

pub(crate) fn parse_item(input: TokenStream) -> Result<Item, String> {
    let tokens: Vec<TokenTree> = input.into_iter().collect();
    let mut i = 0;

    // 1. Container attributes
    let mut attrs = ContainerAttrs::default();
    while i < tokens.len() && is_punct(&tokens[i], '#') {
        i += 1;
        if let Some(TokenTree::Group(g)) = tokens.get(i) {
            if g.delimiter() == Delimiter::Bracket {
                parse_container_attr(g, &mut attrs)?;
            }
            i += 1;
        }
    }

    // 2. Visibility (`pub`, `pub(crate)`, etc.)
    if i < tokens.len() && is_ident(&tokens[i], "pub") {
        i += 1;
        if let Some(TokenTree::Group(g)) = tokens.get(i)
            && g.delimiter() == Delimiter::Parenthesis
        {
            i += 1;
        }
    }

    // 3. Keyword (`struct` or `enum`)
    let kw = match tokens.get(i) {
        Some(TokenTree::Ident(id)) => id.to_string(),
        _ => return Err("expected `struct` or `enum`".to_string()),
    };
    if kw != "struct" && kw != "enum" {
        return Err(format!(
            "CandyPack only supports `struct` and `enum`, got `{kw}`"
        ));
    }
    i += 1;

    // 4. Item name
    let name = match tokens.get(i) {
        Some(TokenTree::Ident(id)) => id.to_string(),
        _ => return Err("expected item identifier".to_string()),
    };
    i += 1;

    // 5. Optional generics `<...>`
    let mut generics = Vec::new();
    if i < tokens.len() && is_punct(&tokens[i], '<') {
        let (parsed, next_i) = parse_generics(&tokens, i)?;
        generics = parsed;
        i = next_i;
    }

    // 6. Optional tuple struct fields before where clause, OR where clause before body
    let mut where_clause = None;
    if kw == "struct"
        && let Some(TokenTree::Group(g)) = tokens.get(i)
        && g.delimiter() == Delimiter::Parenthesis
    {
        let fields = parse_tuple_fields(g)?;
        i += 1;
        if i < tokens.len() && is_ident(&tokens[i], "where") {
            let (wc, next_i) = collect_where_clause(&tokens, i);
            where_clause = Some(wc);
            i = next_i;
        }
        let _ = i;
        return Ok(Item {
            name,
            generics,
            where_clause,
            attrs,
            kind: ItemKind::StructTuple(fields),
        });
    }

    if i < tokens.len() && is_ident(&tokens[i], "where") {
        let (wc, next_i) = collect_where_clause(&tokens, i);
        where_clause = Some(wc);
        i = next_i;
    }

    // 7. Body
    let kind = if kw == "struct" {
        match tokens.get(i) {
            Some(TokenTree::Group(g)) if g.delimiter() == Delimiter::Brace => {
                ItemKind::StructNamed(parse_named_fields(g)?)
            }
            Some(TokenTree::Punct(p)) if p.as_char() == ';' => ItemKind::StructUnit,
            _ => return Err("unexpected struct body".to_string()),
        }
    } else {
        match tokens.get(i) {
            Some(TokenTree::Group(g)) if g.delimiter() == Delimiter::Brace => {
                ItemKind::Enum(parse_enum_variants(g)?)
            }
            _ => return Err("expected `{ ... }` for enum body".to_string()),
        }
    };

    Ok(Item {
        name,
        generics,
        where_clause,
        attrs,
        kind,
    })
}

fn parse_generics(
    tokens: &[TokenTree],
    start: usize,
) -> Result<(Vec<GenericParam>, usize), String> {
    let mut i = start + 1; // skip '<'
    let mut depth = 1usize;
    let mut params = Vec::new();
    let mut cur: Vec<TokenTree> = Vec::new();
    while i < tokens.len() && depth > 0 {
        if is_punct(&tokens[i], '<') {
            depth += 1;
            cur.push(tokens[i].clone());
        } else if is_punct(&tokens[i], '>') {
            depth -= 1;
            if depth == 0 {
                if !cur.is_empty() {
                    params.push(build_generic_param(&cur)?);
                }
                i += 1;
                break;
            }
            cur.push(tokens[i].clone());
        } else if depth == 1 && is_punct(&tokens[i], ',') {
            if !cur.is_empty() {
                params.push(build_generic_param(&cur)?);
                cur.clear();
            }
        } else {
            cur.push(tokens[i].clone());
        }
        i += 1;
    }
    Ok((params, i))
}

fn build_generic_param(toks: &[TokenTree]) -> Result<GenericParam, String> {
    let raw = tokens_to_string(toks);
    if is_punct(&toks[0], '\'') {
        return Err("CandyPack derive does not support lifetime parameters".to_string());
    }
    if is_ident(&toks[0], "const") {
        let name = match toks.get(1) {
            Some(TokenTree::Ident(id)) => id.to_string(),
            _ => return Err("expected const generic parameter name".to_string()),
        };
        Ok(GenericParam {
            name,
            is_type: false,
            raw,
        })
    } else if let Some(TokenTree::Ident(id)) = toks.first() {
        Ok(GenericParam {
            name: id.to_string(),
            is_type: true,
            raw,
        })
    } else {
        Err(format!("unsupported generic parameter `{raw}`"))
    }
}

fn collect_where_clause(tokens: &[TokenTree], start: usize) -> (String, usize) {
    let mut i = start + 1;
    let mut buf = Vec::new();
    while i < tokens.len() {
        if matches!(&tokens[i], TokenTree::Group(g) if g.delimiter() == Delimiter::Brace)
            || is_punct(&tokens[i], ';')
        {
            break;
        }
        buf.push(tokens[i].clone());
        i += 1;
    }
    (tokens_to_string(&buf), i)
}

fn parse_named_fields(group: &Group) -> Result<Vec<Field>, String> {
    let tokens: Vec<TokenTree> = group.stream().into_iter().collect();
    let mut i = 0;
    let mut fields = Vec::new();
    while i < tokens.len() {
        let mut attrs = FieldAttrs::default();
        while i < tokens.len() && is_punct(&tokens[i], '#') {
            i += 1;
            if let Some(TokenTree::Group(g)) = tokens.get(i) {
                if g.delimiter() == Delimiter::Bracket {
                    parse_field_attr(g, &mut attrs)?;
                }
                i += 1;
            }
        }
        if i >= tokens.len() {
            break;
        }
        if is_ident(&tokens[i], "pub") {
            i += 1;
            if let Some(TokenTree::Group(g)) = tokens.get(i)
                && g.delimiter() == Delimiter::Parenthesis
            {
                i += 1;
            }
        }
        let ident = match tokens.get(i) {
            Some(TokenTree::Ident(id)) => id.to_string(),
            _ => return Err("expected field name".to_string()),
        };
        i += 1;
        if i >= tokens.len() || !is_punct(&tokens[i], ':') {
            return Err(format!("expected `:` after field `{ident}`"));
        }
        i += 1;
        let (ty, next_i) = collect_type_until_comma(&tokens, i);
        i = next_i;
        fields.push(Field {
            ident: Some(ident),
            ty,
            attrs,
        });
    }
    Ok(fields)
}

fn parse_tuple_fields(group: &Group) -> Result<Vec<Field>, String> {
    let tokens: Vec<TokenTree> = group.stream().into_iter().collect();
    let mut i = 0;
    let mut fields = Vec::new();
    while i < tokens.len() {
        let mut attrs = FieldAttrs::default();
        while i < tokens.len() && is_punct(&tokens[i], '#') {
            i += 1;
            if let Some(TokenTree::Group(g)) = tokens.get(i) {
                if g.delimiter() == Delimiter::Bracket {
                    parse_field_attr(g, &mut attrs)?;
                }
                i += 1;
            }
        }
        if i >= tokens.len() {
            break;
        }
        if is_ident(&tokens[i], "pub") {
            i += 1;
            if let Some(TokenTree::Group(g)) = tokens.get(i)
                && g.delimiter() == Delimiter::Parenthesis
            {
                i += 1;
            }
        }
        let (ty, next_i) = collect_type_until_comma(&tokens, i);
        i = next_i;
        fields.push(Field {
            ident: None,
            ty,
            attrs,
        });
    }
    Ok(fields)
}

fn parse_enum_variants(group: &Group) -> Result<Vec<Variant>, String> {
    let tokens: Vec<TokenTree> = group.stream().into_iter().collect();
    let mut i = 0;
    let mut variants = Vec::new();
    while i < tokens.len() {
        let mut attrs = VariantAttrs::default();
        while i < tokens.len() && is_punct(&tokens[i], '#') {
            i += 1;
            if let Some(TokenTree::Group(g)) = tokens.get(i) {
                if g.delimiter() == Delimiter::Bracket {
                    parse_variant_attr(g, &mut attrs)?;
                }
                i += 1;
            }
        }
        if i >= tokens.len() {
            break;
        }
        let ident = match tokens.get(i) {
            Some(TokenTree::Ident(id)) => id.to_string(),
            _ => return Err("expected enum variant identifier".to_string()),
        };
        i += 1;
        let fields = match tokens.get(i) {
            Some(TokenTree::Group(g)) if g.delimiter() == Delimiter::Parenthesis => {
                i += 1;
                VariantFields::Tuple(parse_tuple_fields(g)?)
            }
            Some(TokenTree::Group(g)) if g.delimiter() == Delimiter::Brace => {
                i += 1;
                VariantFields::Named(parse_named_fields(g)?)
            }
            _ => VariantFields::Unit,
        };
        // Skip optional discriminant (`= 1`) and trailing comma.
        while i < tokens.len() && !is_punct(&tokens[i], ',') {
            i += 1;
        }
        if i < tokens.len() && is_punct(&tokens[i], ',') {
            i += 1;
        }
        variants.push(Variant {
            ident,
            fields,
            attrs,
        });
    }
    Ok(variants)
}

fn collect_type_until_comma(tokens: &[TokenTree], start: usize) -> (String, usize) {
    let mut i = start;
    let mut angle_depth = 0usize;
    let mut buf = Vec::new();
    while i < tokens.len() {
        if is_punct(&tokens[i], '<') {
            angle_depth += 1;
        } else if is_punct(&tokens[i], '>') && angle_depth > 0 {
            angle_depth -= 1;
        } else if angle_depth == 0 && is_punct(&tokens[i], ',') {
            i += 1;
            break;
        }
        buf.push(tokens[i].clone());
        i += 1;
    }
    (tokens_to_string(&buf), i)
}

// ============================================================================
// Attribute parsers (`#[pack(...)]`)
// ============================================================================

fn extract_pack_items(bracket: &Group) -> Option<Vec<(String, Option<String>)>> {
    let toks: Vec<TokenTree> = bracket.stream().into_iter().collect();
    if toks.len() < 2 || !is_ident(&toks[0], "pack") {
        return None;
    }
    let TokenTree::Group(inner) = &toks[1] else {
        return None;
    };
    if inner.delimiter() != Delimiter::Parenthesis {
        return None;
    }
    let itoks: Vec<TokenTree> = inner.stream().into_iter().collect();
    let mut res = Vec::new();
    let mut i = 0;
    while i < itoks.len() {
        let key = match itoks.get(i) {
            Some(TokenTree::Ident(id)) => id.to_string(),
            _ => {
                i += 1;
                continue;
            }
        };
        i += 1;
        let val = if i < itoks.len() && is_punct(&itoks[i], '=') {
            i += 1;
            let raw = match itoks.get(i) {
                Some(TokenTree::Literal(lit)) => unquote_str(&lit.to_string()),
                Some(other) => Some(other.to_string()),
                None => None,
            };
            i += 1;
            raw
        } else {
            None
        };
        if i < itoks.len() && is_punct(&itoks[i], ',') {
            i += 1;
        }
        res.push((key, val));
    }
    Some(res)
}

fn parse_container_attr(bracket: &Group, out: &mut ContainerAttrs) -> Result<(), String> {
    let Some(items) = extract_pack_items(bracket) else {
        return Ok(());
    };
    for (k, v) in items {
        match k.as_str() {
            "default" => out.default = true,
            "deny_unknown_fields" => out.deny_unknown_fields = true,
            "transparent" => out.transparent = true,
            "untagged" => out.untagged = true,
            "rename_all" => {
                out.rename_all = Some(v.ok_or("`rename_all` requires a string literal")?);
            }
            "tag" => {
                out.tag = Some(v.ok_or("`tag` requires a string literal")?);
            }
            "content" => {
                out.content = Some(v.ok_or("`content` requires a string literal")?);
            }
            other => return Err(format!("unknown container attribute `#[pack({other})]`")),
        }
    }
    Ok(())
}

fn parse_field_attr(bracket: &Group, out: &mut FieldAttrs) -> Result<(), String> {
    let Some(items) = extract_pack_items(bracket) else {
        return Ok(());
    };
    for (k, v) in items {
        match k.as_str() {
            "default" => {
                out.default = true;
                if let Some(fn_path) = v {
                    out.default_fn = Some(fn_path);
                }
            }
            "rename" => out.rename = Some(v.ok_or("`rename` requires a string literal")?),
            "alias" => out
                .aliases
                .push(v.ok_or("`alias` requires a string literal")?),
            "skip" => {
                out.skip_ser = true;
                out.skip_de = true;
            }
            "skip_serializing" => out.skip_ser = true,
            "skip_deserializing" => out.skip_de = true,
            "skip_serializing_if" => {
                out.skip_ser_if = Some(v.ok_or("`skip_serializing_if` requires a function path")?);
            }
            "flatten" => out.flatten = true,
            "with" => out.with = Some(v.ok_or("`with` requires a module path")?),
            other => return Err(format!("unknown field attribute `#[pack({other})]`")),
        }
    }
    Ok(())
}

fn parse_variant_attr(bracket: &Group, out: &mut VariantAttrs) -> Result<(), String> {
    let Some(items) = extract_pack_items(bracket) else {
        return Ok(());
    };
    for (k, v) in items {
        match k.as_str() {
            "rename" => out.rename = Some(v.ok_or("`rename` requires a string literal")?),
            "alias" => out
                .aliases
                .push(v.ok_or("`alias` requires a string literal")?),
            "skip" => out.skip = true,
            "other" => out.other = true,
            other => return Err(format!("unknown variant attribute `#[pack({other})]`")),
        }
    }
    Ok(())
}

fn unquote_str(lit: &str) -> Option<String> {
    let s = lit.strip_prefix('"')?.strip_suffix('"')?;
    Some(s.replace("\\\"", "\"").replace("\\\\", "\\"))
}

fn is_ident(tt: &TokenTree, name: &str) -> bool {
    matches!(tt, TokenTree::Ident(id) if id.to_string() == name)
}

fn is_punct(tt: &TokenTree, ch: char) -> bool {
    matches!(tt, TokenTree::Punct(p) if p.as_char() == ch)
}

fn tokens_to_string(toks: &[TokenTree]) -> String {
    let mut out = String::new();
    for tt in toks {
        out.push_str(&tt.to_string());
        if !matches!(tt, TokenTree::Punct(p) if p.spacing() == Spacing::Joint) {
            out.push(' ');
        }
    }
    out.trim().to_string()
}
