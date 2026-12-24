//! Comprehensive Miri memory-safety & Strict Provenance stress tests.

use std::collections::{BTreeMap, HashMap};

use candypack::{CandyPack, ErrorKind, Value, json, toml};

#[derive(Debug, Default, PartialEq, CandyPack)]
#[pack(default)]
struct DefaultOverwrite {
    s1: String,
    v1: Vec<String>,
    m1: BTreeMap<String, Vec<String>>,
    opt: Option<Box<u64>>,
    zst: (),
}

#[test]
fn miri_default_duplicate_key_and_mid_error() {
    let raw = r#"{"s1":"first","s1":"second","v1":["a","b"],"v1":["c"],"opt":42,"opt":null}"#;
    let parsed: DefaultOverwrite = json::from_str(raw).unwrap();
    assert_eq!(parsed.s1, "second");
    assert_eq!(parsed.v1, vec!["c"]);
    assert_eq!(parsed.opt, None);

    let bad = r#"{"s1":"allocated","v1":["x","y"],"m1":{"k":["z"]},"opt":99,"v1":12345}"#;
    assert!(json::from_str::<DefaultOverwrite>(bad).is_err());
}

#[derive(Debug, PartialEq, CandyPack)]
struct NonDefaultComplex {
    s1: String,
    arr: [String; 3],
    pair: (String, Vec<String>),
    boxed: Box<u64>,
    map: HashMap<String, String>,
    zst: (),
}

#[test]
fn miri_non_default_partial_drop_paths() {
    let bad_arr =
        r#"{"s1":"ok","arr":["a","b",999],"pair":["p",[]],"boxed":7,"map":{},"zst":null}"#;
    assert!(json::from_str::<NonDefaultComplex>(bad_arr).is_err());

    let bad_tuple =
        r#"{"s1":"ok","arr":["a","b","c"],"pair":["p",123],"boxed":7,"map":{},"zst":null}"#;
    assert!(json::from_str::<NonDefaultComplex>(bad_tuple).is_err());

    let dup_then_fail = r#"{"s1":"first","s1":"second","arr":["a","b","c"],"boxed":"bad"}"#;
    assert!(json::from_str::<NonDefaultComplex>(dup_then_fail).is_err());

    let missing = r#"{"s1":"first","boxed":10,"map":{"k":"v"}}"#;
    assert_eq!(
        json::from_str::<NonDefaultComplex>(missing)
            .unwrap_err()
            .kind(),
        ErrorKind::MissingField
    );

    let ok = NonDefaultComplex {
        s1: "hello".into(),
        arr: ["1".into(), "2".into(), "3".into()],
        pair: ("left".into(), vec!["r1".into(), "r2".into()]),
        boxed: Box::new(999),
        map: HashMap::from([("a".into(), "b".into())]),
        zst: (),
    };
    let s = json::to_string(&ok).unwrap();
    let back: NonDefaultComplex = json::from_str(&s).unwrap();
    assert_eq!(back, ok);
}

#[derive(Debug, PartialEq, CandyPack)]
struct LargeFieldMaskStruct {
    f00: String,
    f01: String,
    f02: String,
    f03: String,
    f04: String,
    f05: String,
    f06: String,
    f07: String,
    f08: String,
    f09: String,
    f10: String,
    f11: String,
    f12: String,
    f13: String,
    f14: String,
    f15: String,
    f16: String,
    f17: String,
    f18: String,
    f19: String,
    f20: String,
    f21: String,
    f22: String,
    f23: String,
    f24: String,
    f25: String,
    f26: String,
    f27: String,
    f28: String,
    f29: String,
    f30: String,
    f31: String,
    f32: String,
    f33: String,
    f34: String,
    f35: String,
    f36: String,
    f37: String,
    f38: String,
    f39: String,
    f40: String,
    f41: String,
    f42: String,
    f43: String,
    f44: String,
    f45: String,
    f46: String,
    f47: String,
    f48: String,
    f49: String,
    f50: String,
    f51: String,
    f52: String,
    f53: String,
    f54: String,
    f55: String,
    f56: String,
    f57: String,
    f58: String,
    f59: String,
    f60: String,
    f61: String,
    f62: String,
    f63: String,
    f64: String,
    f65: String,
}

#[test]
fn miri_large_bitmask_partial_drop() {
    let raw = r#"{"f00":"zero","f64":"sixty_four","f65":"sixty_five"}"#;
    assert_eq!(
        json::from_str::<LargeFieldMaskStruct>(raw)
            .unwrap_err()
            .kind(),
        ErrorKind::MissingField
    );
}

#[derive(Debug, PartialEq, CandyPack)]
struct TreeNode {
    label: String,
    next: Option<Box<TreeNode>>,
    children: Vec<TreeNode>,
}

#[derive(Debug, PartialEq, CandyPack)]
#[pack(untagged)]
enum UntaggedVal {
    Num(i64),
    Text(String),
    List(Vec<String>),
}

#[test]
fn miri_recursive_and_untagged_and_toml() {
    let tree = TreeNode {
        label: "root".into(),
        next: Some(Box::new(TreeNode {
            label: "sibling".into(),
            next: None,
            children: vec![],
        })),
        children: vec![
            TreeNode {
                label: "c1".into(),
                next: None,
                children: vec![],
            },
            TreeNode {
                label: "c2".into(),
                next: None,
                children: vec![TreeNode {
                    label: "leaf".into(),
                    next: None,
                    children: vec![],
                }],
            },
        ],
    };
    let j = json::to_string(&tree).unwrap();
    assert_eq!(json::from_str::<TreeNode>(&j).unwrap(), tree);

    let t = toml::to_string_pretty(&tree).unwrap();
    assert_eq!(toml::from_str::<TreeNode>(&t).unwrap(), tree);

    assert_eq!(
        json::from_str::<UntaggedVal>("42").unwrap(),
        UntaggedVal::Num(42)
    );
    assert_eq!(
        json::from_str::<UntaggedVal>("\"hi\"").unwrap(),
        UntaggedVal::Text("hi".into())
    );
    assert_eq!(
        json::from_str::<UntaggedVal>(r#"["a","b"]"#).unwrap(),
        UntaggedVal::List(vec!["a".into(), "b".into()])
    );

    let v: Value = json::from_str(r#"{"k":[1,true,null,"s",{"nested":2.5}]}"#).unwrap();
    let v_str = json::to_string(&v).unwrap();
    assert_eq!(json::from_str::<Value>(&v_str).unwrap(), v);
}

mod failing_custom_str {
    use candypack::{Error, ErrorKind, Result, Value};

    pub fn pack(s: &str) -> Result<Value> {
        Ok(Value::Str(s.to_owned()))
    }

    pub fn unpack(v: Value) -> Result<String> {
        match v {
            Value::Str(s) if s != "BOOM" => Ok(s),
            _ => Err(Error::new(ErrorKind::Custom, "rejected by custom_de")),
        }
    }
}

#[derive(Debug, Default, PartialEq, CandyPack)]
#[pack(default)]
struct DefaultWithCustom {
    items: Vec<String>,
    #[pack(with = "failing_custom_str")]
    tag: String,
    nested: DefaultOverwrite,
}

#[derive(Debug, PartialEq, CandyPack)]
struct NonDefaultWithCustom {
    #[pack(with = "failing_custom_str")]
    tag: String,
    rest: String,
}

#[derive(Debug, PartialEq, CandyPack)]
#[pack(untagged)]
enum UntaggedBacktrackMiri {
    First { a: Vec<String>, count: u32 },
    Second { b: Vec<String>, label: String },
}

#[test]
fn miri_default_mid_field_failure_no_double_drop() {
    // Previously triggered double-drop UB: `items` enters `write_list` (drops default Vec),
    // fails on element 1, and outer InitDropGuard dropped `items` a second time.
    let mid_list_fail = r#"{"items":["allocated", 123]}"#;
    assert!(json::from_str::<DefaultWithCustom>(mid_list_fail).is_err());

    // Previously triggered double-drop UB: `custom_de` dropped default `tag` then returned Err.
    let custom_fail = r#"{"items":["ok"],"tag":"BOOM"}"#;
    assert!(json::from_str::<DefaultWithCustom>(custom_fail).is_err());

    // Nested `#[pack(default)]` struct failing mid-list.
    let nested_fail = r#"{"nested":{"v1":["ok", 999]}}"#;
    assert!(json::from_str::<DefaultWithCustom>(nested_fail).is_err());

    // Non-Default struct with duplicate key + failing custom_de on second occurrence.
    let dup_custom_fail = r#"{"tag":"first","tag":"BOOM","rest":"ok"}"#;
    assert!(json::from_str::<NonDefaultWithCustom>(dup_custom_fail).is_err());

    // Untagged enum backtracking with heap-allocated fields.
    let second = r#"{"b":["x","y"],"label":"matched"}"#;
    assert_eq!(
        json::from_str::<UntaggedBacktrackMiri>(second).unwrap(),
        UntaggedBacktrackMiri::Second {
            b: vec!["x".into(), "y".into()],
            label: "matched".into(),
        }
    );
    let neither = r#"{"c":"nope"}"#;
    assert!(json::from_str::<UntaggedBacktrackMiri>(neither).is_err());
}
