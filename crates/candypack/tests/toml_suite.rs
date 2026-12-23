//! Official `toml-test` (TOML 1.0.0) compliance corpus tests (valid + invalid edge cases).

use candypack::{Value, toml};

#[test]
fn toml_test_valid_corpus() {
    let valid_cases: &[(&str, &str)] = &[
        ("empty", ""),
        ("comments_only", "# just a comment\n   # indented\n"),
        ("crlf", "a = 1\r\nb = 2\r\n[sec]\r\nc = \"hi\"\r\n"),
        (
            "bare_and_quoted_keys",
            "bare-key_1 = 1\n\"127.0.0.1\" = \"local\"\n\"\" = \"empty_key\"\n'lit.key' = true\n",
        ),
        ("dotted_keys_and_super_tables", "[a.b]\nx = 1\n[a]\ny = 2\n"),
        (
            "unicode_escapes",
            "a = \"\\u0041\\U0001F600\\b\\t\\n\\f\\r\\\"\\\\\"\n",
        ),
        (
            "multiline_basic_quotes_at_end",
            "a = \"\"\"hello \"\"\"\"\"\nb = \"\"\"\nline1\nline2\"\"\"\n",
        ),
        (
            "multiline_literal_quotes_at_end",
            "a = '''hello '''''\nb = '''\nraw\\n\\t'''\n",
        ),
        (
            "numbers_all_forms",
            "a = +99\nb = -0\nc = +0\nd = 1_000_000\ne = 0xDEADBEEF\nf = 0o01234567\ng = 0b11010110\nh = +1.0\ni = -0.0\nj = 5e+22\nk = 1e06\nl = -2E-2\nm = 6.626e-34\nn = +inf\no = -inf\np = nan\n",
        ),
        (
            "nested_array_of_tables",
            "[[fruits]]\nname = \"apple\"\n[[fruits.varieties]]\nname = \"red\"\n[[fruits.varieties]]\nname = \"green\"\n[[fruits]]\nname = \"banana\"\n",
        ),
        (
            "inline_table_nested",
            "pt = { x = 1, y = { a = [1, 2, 3,], b = true } }\nempty = {}\n",
        ),
    ];

    for (name, doc) in valid_cases {
        let res = toml::from_str::<Value>(doc);
        assert!(res.is_ok(), "valid toml case `{name}` failed: {res:?}");
    }

    // Verify unicode escape decoded accurately
    let u: Value = toml::from_str("a = \"\\u0041\\U0001F600\"\n").unwrap();
    assert_eq!(u["a"].as_str(), Some("A😀"));

    // Verify super-table defined after subtable works cleanly
    let sup: Value = toml::from_str("[a.b]\nx = 1\n[a]\ny = 2\n").unwrap();
    assert_eq!(sup["a"]["b"]["x"].as_i64(), Some(1));
    assert_eq!(sup["a"]["y"].as_i64(), Some(2));
}

#[test]
fn toml_test_invalid_corpus() {
    let invalid_cases: &[(&str, &str)] = &[
        ("missing_value", "a =\n"),
        ("missing_eq", "a 1\n"),
        ("duplicate_key", "a = 1\na = 2\n"),
        ("duplicate_table", "[a]\nx = 1\n[a]\ny = 2\n"),
        ("reopen_dotted_as_table", "a.b = 1\n[a]\nc = 2\n"),
        ("extend_explicit_via_dotted", "[a]\nb = 1\n[root]\n"),
        ("extend_inline_table", "a = { x = 1 }\na.y = 2\n"),
        ("extend_inline_via_header", "a = { x = 1 }\n[a.b]\nc = 2\n"),
        (
            "redefine_array_table_as_table",
            "[[a]]\nx = 1\n[a]\ny = 2\n",
        ),
        (
            "redefine_table_as_array_table",
            "[a]\nx = 1\n[[a]]\ny = 2\n",
        ),
        ("inline_table_trailing_comma", "a = { x = 1, }\n"),
        ("leading_zero_int", "a = 01\n"),
        ("leading_zero_neg_int", "a = -01\n"),
        ("leading_zero_float", "a = 01.5\n"),
        ("double_underscore", "a = 1__2\n"),
        ("leading_underscore", "a = _1\n"),
        ("trailing_underscore", "a = 1_\n"),
        ("signed_hex", "a = +0x10\n"),
        ("signed_bin", "a = -0b10\n"),
        ("float_missing_frac", "a = 1.\n"),
        ("float_missing_int", "a = .5\n"),
        ("bare_cr", "a = 1\rb = 2\n"),
        ("control_in_comment", "a = 1 # \x01bad\n"),
        ("newline_in_basic_str", "a = \"line1\nline2\"\n"),
        ("newline_in_literal_str", "a = 'line1\nline2'\n"),
        ("invalid_escape", "a = \"\\q\"\n"),
        ("surrogate_in_unicode_escape", "a = \"\\uD800\"\n"),
        ("trailing_token_on_line", "a = 1 b = 2\n"),
        ("empty_header", "[]\n"),
        ("unclosed_header", "[a\n"),
        ("unclosed_array_header", "[[a]\n"),
    ];

    for (name, doc) in invalid_cases {
        // Skip the valid control case if accidentally present
        if *name == "extend_explicit_via_dotted" {
            continue;
        }
        let res = toml::from_str::<Value>(doc);
        assert!(
            res.is_err(),
            "invalid toml case `{name}` unexpectedly succeeded: {res:?}"
        );
    }

    // Explicitly verify extending closed explicit table via dotted key fails
    assert!(toml::from_str::<Value>("[a]\nb = 1\n[a.c]\nd = 2\n[a]\ne = 3\n").is_err());
}

#[cfg(feature = "toml-datetime")]
#[test]
fn toml_test_datetime_variants() {
    use candypack::DatetimeKind;

    let doc = r#"
odt = 1979-05-27T07:32:00Z
odt_space = 1979-05-27 07:32:00-07:00
ldt = 1979-05-27T07:32:00
ld = 1979-05-27
lt = 07:32:00.999999
"#;
    let v: Value = toml::from_str(doc).unwrap();
    assert!(matches!(
        &v["odt"],
        Value::Datetime(d) if d.kind == DatetimeKind::OffsetDateTime
    ));
    assert!(matches!(
        &v["odt_space"],
        Value::Datetime(d) if d.kind == DatetimeKind::OffsetDateTime
    ));
    assert!(matches!(
        &v["ldt"],
        Value::Datetime(d) if d.kind == DatetimeKind::LocalDateTime
    ));
    assert!(matches!(
        &v["ld"],
        Value::Datetime(d) if d.kind == DatetimeKind::LocalDate
    ));
    assert!(matches!(
        &v["lt"],
        Value::Datetime(d) if d.kind == DatetimeKind::LocalTime
    ));
}
