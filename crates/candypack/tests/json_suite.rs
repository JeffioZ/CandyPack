//! RFC 8259 / JSONTestSuite compliance corpus tests (must-accept `y_*` & must-reject `n_*`).

use candypack::{Value, json};

#[test]
fn json_test_suite_must_accept() {
    let valid_cases: &[&str] = &[
        // Arrays
        "[]",
        "[[]]",
        "[1, 2, 3]",
        "[null, true, false, \"\", 0, -0, 1e10, 1E-10]",
        " [ 1 , 2 ] ",
        // Objects
        "{}",
        r#"{"a":[]}"#,
        r#"{"a":"b","a":"c"}"#,
        r#"{"":0}"#,
        r#"{"min":-1.0e+28,"max":1.0e+28}"#,
        // Numbers
        "0",
        "-0",
        "1234567890",
        "-9223372036854775808",
        "9223372036854775807",
        "18446744073709551615",
        "0.0",
        "-0.0",
        "1e0",
        "1E+0",
        "1e-0",
        "123.456e-78",
        "0.4e0066",
        // Strings & escapes
        r#""""#,
        r#""\"\\\/\b\f\n\r\t""#,
        r#""\u0000\u001f\u0020\u007f""#,
        r#""\u0061\u0062\u0063""#,
        r#""\uD834\uDD1E""#, // G clef U+1D11E
        r#""\uD83D\uDE00""#, // 😀
        r#""中文日本語한국어🚀""#,
        // Scalars at root (RFC 8259)
        "true",
        "false",
        "null",
        "\"hello\"",
        "42",
    ];

    for (i, case) in valid_cases.iter().enumerate() {
        let res = json::from_str::<Value>(case);
        assert!(res.is_ok(), "y_case #{i} failed for {case:?}: {res:?}");
    }
}

#[test]
fn json_test_suite_must_reject() {
    let invalid_cases: &[&str] = &[
        // Empty / whitespace only
        "",
        "   \t\r\n  ",
        // Leading/trailing issues
        "[1,]",
        "[,1]",
        "[1,,2]",
        "[,]",
        "[1 2]",
        "[1",
        "]",
        r#"{"a":1,}"#,
        r#"{,"a":1}"#,
        r#"{"a" 1}"#,
        r#"{"a":}"#,
        r#"{:1}"#,
        r#"{a:1}"#,
        r#"{'a':1}"#,
        "{",
        "}",
        // Numbers
        "+1",
        "+0",
        "01",
        "-01",
        "00",
        ".5",
        "-.5",
        "1.",
        "-1.",
        "1e",
        "1E",
        "1e+",
        "1e-",
        "1.e1",
        "0x10",
        "NaN",
        "Infinity",
        "-Infinity",
        "inf",
        "-",
        "--1",
        // Strings
        "\"unterminated",
        "'single quoted'",
        "\"raw\nnewline\"",
        "\"raw\ttab\"",
        "\"raw\x00nul\"",
        "\"raw\x1fctrl\"",
        r#""\a""#,
        r#""\x41""#,
        r#""\u123""#,
        r#""\u123g""#,
        r#""\uD800""#,       // lone high surrogate
        r#""\uDBFF""#,       // lone high surrogate
        r#""\uDC00""#,       // lone low surrogate
        r#""\uDFFF""#,       // lone low surrogate
        r#""\uD800\u0041""#, // high surrogate followed by non-surrogate
        r#""\uD800\uD800""#, // two high surrogates
        r#""\uDC00\uD800""#, // reversed surrogate pair
        // Literals & trailing tokens
        "True",
        "False",
        "Null",
        "nul",
        "tru",
        "fals",
        "true false",
        "{}{}",
        "[][] ",
        "123 456",
        "/* comment */ 1",
        "// comment\n1",
    ];

    for (i, case) in invalid_cases.iter().enumerate() {
        let res = json::from_str::<Value>(case);
        assert!(
            res.is_err(),
            "n_case #{i} unexpectedly succeeded for {case:?}: {res:?}"
        );
    }

    // Invalid UTF-8 bytes via from_slice
    assert!(json::from_slice::<Value>(&[0x22, 0xFF, 0x22]).is_err());
}
