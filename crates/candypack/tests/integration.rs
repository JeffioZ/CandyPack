use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use candypack::{CandyPack, ErrorKind, Pack, Table, Unpack, Value, json, toml};

// ============================================================================
// 1. Full feature & attribute coverage (CandyKit-aligned + generic + recursive)
// ============================================================================

fn default_true() -> bool {
    true
}

fn default_port() -> u16 {
    8080
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, CandyPack)]
#[pack(rename_all = "snake_case")]
enum Action {
    #[default]
    Sleep,
    ScreenOff,
    LockWorkstation,
    #[pack(alias = "reboot")]
    Restart,
    #[pack(other)]
    Unknown,
}

#[derive(Debug, Clone, Default, PartialEq, CandyPack)]
#[pack(default)]
struct NestedRule {
    pub id: String,
    #[pack(default = "default_true")]
    pub enabled: bool,
    #[pack(rename = "match")]
    pub match_expr: String,
    #[pack(skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
    #[pack(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, CandyPack)]
#[pack(default)]
struct AppConfig {
    pub schema_version: u32,
    #[pack(default = "default_port")]
    pub port: u16,
    pub action: Action,
    #[pack(skip_serializing_if = "String::is_empty")]
    pub token: String,
    #[pack(skip_serializing_if = "BTreeMap::is_empty")]
    pub extensions: BTreeMap<String, Value>,
    pub rules: Vec<NestedRule>,
}

#[test]
fn candypack_toml_and_json_roundtrip() {
    let mut cfg = AppConfig {
        schema_version: 4,
        port: 9090,
        action: Action::LockWorkstation,
        token: String::new(),
        extensions: BTreeMap::new(),
        rules: vec![
            NestedRule {
                id: "r1".into(),
                enabled: true,
                match_expr: "*.exe".into(),
                tags: vec!["work".into(), "focus".into()],
                note: Some("hello\nworld \"quoted\" 🦀".into()),
            },
            NestedRule {
                id: "r2".into(),
                enabled: false,
                match_expr: "code.exe".into(),
                tags: vec![],
                note: None,
            },
        ],
    };
    cfg.extensions.insert(
        "plugin_a".into(),
        candypack::json!({ "flag": true, "n": 42 }),
    );

    // JSON round-trip (compact & pretty)
    let j = json::to_string(&cfg).unwrap();
    assert!(!j.contains("\"token\"")); // skipped because empty
    assert!(!j.contains("\"note\":null"));
    let from_j: AppConfig = json::from_str(&j).unwrap();
    assert_eq!(from_j, cfg);

    let jp = json::to_string_pretty(&cfg).unwrap();
    let from_jp: AppConfig = json::from_str(&jp).unwrap();
    assert_eq!(from_jp, cfg);

    // TOML round-trip
    let t = toml::to_string_pretty(&cfg).unwrap();
    assert!(t.contains("action = \"lock_workstation\""));
    assert!(t.contains("[[rules]]"));
    let from_t: AppConfig = toml::from_str(&t).unwrap();
    assert_eq!(from_t, cfg);

    // Alias & other fallback on enum
    let aliased: AppConfig = toml::from_str("action = \"reboot\"\n").unwrap();
    assert_eq!(aliased.action, Action::Restart);
    assert_eq!(aliased.port, 8080); // default_port applied

    let fallback: AppConfig = toml::from_str("action = \"future_mode\"\n").unwrap();
    assert_eq!(fallback.action, Action::Unknown);
}

// ============================================================================
// 2. Non-Default MaybeUninit + DropGuard safety (no leaks on mid-parse error!)
// ============================================================================

static LIVE_DROPS: AtomicUsize = AtomicUsize::new(0);

#[derive(Debug, PartialEq)]
struct DropTracker(String);

impl DropTracker {
    fn new(s: String) -> Self {
        LIVE_DROPS.fetch_add(1, Ordering::SeqCst);
        Self(s)
    }
}

impl Drop for DropTracker {
    fn drop(&mut self) {
        LIVE_DROPS.fetch_sub(1, Ordering::SeqCst);
    }
}

mod tracker_codec {
    use super::DropTracker;
    use candypack::{Error, ErrorKind, Result, Value};

    pub fn pack(v: &DropTracker) -> Result<Value> {
        Ok(Value::Str(v.0.clone()))
    }
    pub fn unpack(v: Value) -> Result<DropTracker> {
        match v {
            Value::Str(s) => Ok(DropTracker::new(s)),
            _ => Err(Error::new(ErrorKind::TypeMismatch, "expected string")),
        }
    }
}

#[derive(Debug, CandyPack)]
#[pack(deny_unknown_fields)]
struct NonDefaultStruct {
    #[pack(with = "tracker_codec")]
    a: DropTracker,
    #[pack(with = "tracker_codec")]
    b: DropTracker,
    required_num: u32,
}

#[test]
fn non_default_drop_guard_cleans_up_on_error() {
    let before = LIVE_DROPS.load(Ordering::SeqCst);

    // Fails on `required_num` (type mismatch) AFTER `a` and `b` were initialized!
    let res: candypack::Result<NonDefaultStruct> =
        json::from_str(r#"{"a":"one","b":"two","required_num":"not_a_number"}"#);
    assert!(res.is_err());
    assert_eq!(
        LIVE_DROPS.load(Ordering::SeqCst),
        before,
        "initialized fields must be dropped on parse failure"
    );

    // Fails on missing required field AFTER `a` was initialized!
    let res2: candypack::Result<NonDefaultStruct> = json::from_str(r#"{"a":"only_a"}"#);
    assert_eq!(res2.unwrap_err().kind(), ErrorKind::MissingField);
    assert_eq!(LIVE_DROPS.load(Ordering::SeqCst), before);

    // Fails on unknown field (`deny_unknown_fields`)
    let res3: candypack::Result<NonDefaultStruct> =
        json::from_str(r#"{"a":"x","b":"y","required_num":1,"extra":true}"#);
    assert_eq!(res3.unwrap_err().kind(), ErrorKind::UnknownField);
    assert_eq!(LIVE_DROPS.load(Ordering::SeqCst), before);

    // Valid round-trip
    let ok: NonDefaultStruct =
        json::from_str(r#"{"a":"alpha","b":"beta","required_num":7}"#).unwrap();
    assert_eq!(ok.a.0, "alpha");
    assert_eq!(ok.b.0, "beta");
    assert_eq!(ok.required_num, 7);
    let encoded = json::to_string(&ok).unwrap();
    assert_eq!(encoded, r#"{"a":"alpha","b":"beta","required_num":7}"#);
    drop(ok);
    assert_eq!(LIVE_DROPS.load(Ordering::SeqCst), before);
}

// ============================================================================
// 3. Recursive Box<T>, Generics, Transparent, Flatten, Data Enums
// ============================================================================

#[derive(Debug, PartialEq, CandyPack)]
struct Node {
    val: i32,
    next: Option<Box<Node>>,
}

#[derive(Debug, PartialEq, CandyPack)]
struct Wrapper<T> {
    inner: T,
}

#[derive(Debug, PartialEq, CandyPack)]
#[pack(transparent)]
struct UserId(u64);

#[derive(Debug, Default, PartialEq, CandyPack)]
#[pack(default)]
struct Meta {
    author: String,
    version: u32,
}

#[derive(Debug, Default, PartialEq, CandyPack)]
#[pack(default)]
struct FlattenedDoc {
    title: String,
    #[pack(flatten)]
    meta: Meta,
}

#[derive(Debug, PartialEq, CandyPack)]
#[pack(tag = "kind", rename_all = "snake_case")]
enum TaggedEvent {
    Ping,
    Move { x: i32, y: i32 },
}

#[derive(Debug, PartialEq, CandyPack)]
#[pack(tag = "t", content = "c", rename_all = "snake_case")]
enum AdjacentEvent {
    Empty,
    Payload(String),
    Pair(i32, bool),
}

#[test]
fn recursive_generic_transparent_flatten_and_enums() {
    // Recursive Box<Node>
    let list = Node {
        val: 1,
        next: Some(Box::new(Node {
            val: 2,
            next: Some(Box::new(Node { val: 3, next: None })),
        })),
    };
    let s = json::to_string(&list).unwrap();
    assert_eq!(json::from_str::<Node>(&s).unwrap(), list);

    // Generic Wrapper<T>
    let w = Wrapper {
        inner: UserId(123456),
    };
    let ws = json::to_string(&w).unwrap();
    assert_eq!(ws, r#"{"inner":123456}"#);
    assert_eq!(json::from_str::<Wrapper<UserId>>(&ws).unwrap(), w);

    // Flatten (both JSON and TOML)
    let doc = FlattenedDoc {
        title: "Guide".into(),
        meta: Meta {
            author: "Jeffio".into(),
            version: 2,
        },
    };
    let dj = json::to_string(&doc).unwrap();
    assert_eq!(dj, r#"{"title":"Guide","author":"Jeffio","version":2}"#);
    assert_eq!(json::from_str::<FlattenedDoc>(&dj).unwrap(), doc);
    let dt = toml::to_string_pretty(&doc).unwrap();
    assert_eq!(toml::from_str::<FlattenedDoc>(&dt).unwrap(), doc);

    // Internally tagged enum (tag can appear AFTER payload fields in JSON!)
    let ev: TaggedEvent = json::from_str(r#"{"y":20,"x":10,"kind":"move"}"#).unwrap();
    assert_eq!(ev, TaggedEvent::Move { x: 10, y: 20 });
    let ev_s = json::to_string(&ev).unwrap();
    assert_eq!(json::from_str::<TaggedEvent>(&ev_s).unwrap(), ev);

    let ping: TaggedEvent = json::from_str(r#"{"kind":"ping"}"#).unwrap();
    assert_eq!(ping, TaggedEvent::Ping);

    // Adjacently tagged enum
    let adj = AdjacentEvent::Pair(9, true);
    let adj_s = json::to_string(&adj).unwrap();
    assert_eq!(json::from_str::<AdjacentEvent>(&adj_s).unwrap(), adj);
}

// ============================================================================
// 4. Unidirectional Pack / Unpack + Collections + PathBuf + Fixed Arrays
// ============================================================================

#[derive(Debug, Default, PartialEq, Unpack)]
#[pack(default)]
struct ReadOnlyLegacy {
    old_key: String,
}

#[derive(Debug, Pack)]
struct WriteOnlyReport {
    status: String,
    code: u16,
}

#[derive(Debug, Default, PartialEq, CandyPack)]
#[pack(default)]
struct Collections {
    arr: [u8; 3],
    pair: (String, i32),
    set: BTreeSet<String>,
    hset: HashSet<i32>,
    hmap: HashMap<String, i32>,
    path: PathBuf,
}

#[test]
fn unidirectional_and_collections() {
    let legacy: ReadOnlyLegacy = toml::from_str("old_key = \"v3\"\n").unwrap();
    assert_eq!(legacy.old_key, "v3");

    let rep = WriteOnlyReport {
        status: "ok".into(),
        code: 200,
    };
    assert_eq!(
        json::to_string(&rep).unwrap(),
        r#"{"status":"ok","code":200}"#
    );

    let mut c = Collections {
        arr: [1, 2, 3],
        pair: ("k".into(), -5),
        set: BTreeSet::from(["a".into(), "b".into()]),
        hset: HashSet::from([10]),
        hmap: HashMap::from([("x".into(), 99)]),
        path: PathBuf::from("C:/CandyKit/config.toml"),
    };
    let s = json::to_string(&c).unwrap();
    let back: Collections = json::from_str(&s).unwrap();
    assert_eq!(back, c);
    c.arr = [4, 5, 6];
    assert_ne!(back, c);
}

// ============================================================================
// 5. RFC 8259 JSON & TOML 1.0.0 strict edge-case compliance tests
// ============================================================================

#[test]
fn json_rfc8259_strict_edge_cases() {
    // Surrogate pair (U+1F600 😀)
    let emoji: String = json::from_str(r#""\uD83D\uDE00""#).unwrap();
    assert_eq!(emoji, "😀");

    // Reject lone high/low surrogates
    assert!(json::from_str::<String>(r#""\uD83D""#).is_err());
    assert!(json::from_str::<String>(r#""\uDE00""#).is_err());

    // Reject leading zeros, trailing commas, unescaped control chars, trailing garbage
    assert!(json::from_str::<Value>("01").is_err());
    assert!(json::from_str::<Value>("-01").is_err());
    assert!(json::from_str::<Value>("[1,2,]").is_err());
    assert!(json::from_str::<Value>(r#"{"a":1,}"#).is_err());
    assert!(json::from_str::<Value>("\"a\nb\"").is_err());
    assert!(json::from_str::<Value>("123 extra").is_err());
    assert!(json::from_str::<Value>("1.").is_err());
    assert!(json::from_str::<Value>("1e+").is_err());

    // Reject NaN/Inf on JSON serialize
    assert_eq!(
        json::to_string(&f64::NAN).unwrap_err().kind(),
        ErrorKind::NonFiniteFloat
    );
    assert_eq!(
        json::to_string(&f64::INFINITY).unwrap_err().kind(),
        ErrorKind::NonFiniteFloat
    );

    // Reject excessive nesting depth (no stack overflow!)
    let deep = "[".repeat(200) + &"]".repeat(200);
    assert_eq!(
        json::from_str::<Value>(&deep).unwrap_err().kind(),
        ErrorKind::DepthExceeded
    );

    // Value::from_typed / into_typed + json! macro
    let v = candypack::json!({
        "ok": true,
        "nums": [1, 2, 3],
        "nested": { "msg": "hi" }
    });
    assert_eq!(v["nested"]["msg"].as_str(), Some("hi"));
    assert_eq!(v["nums"][1].as_i64(), Some(2));
    assert!(v["missing"].is_null());
}

#[test]
fn toml_1_0_strict_edge_cases() {
    let doc = r#"
# Comment
title = "CandyPack"
hex = 0xdead_beef
oct = 0o755
bin = 0b1010_0101
flt = 1_000.5e-1
inf_v = inf
neg_inf = -inf
nan_v = nan
ml_basic = """
hello \
   world ""quoted"""""
ml_lit = '''
C:\Users\Test\path'''
dotted.a.b = 42
inline = { k1 = "v1", k2 = [1, 2, 3,] }

[[items]]
name = "first"

[[items]]
name = "second"
"#;
    let v: Value = toml::from_str(doc).unwrap();
    assert_eq!(v["title"].as_str(), Some("CandyPack"));
    assert_eq!(v["hex"].as_i64(), Some(0xdead_beef));
    assert_eq!(v["oct"].as_i64(), Some(0o755));
    assert_eq!(v["bin"].as_i64(), Some(0b1010_0101));
    assert_eq!(v["flt"].as_f64(), Some(100.05));
    assert!(v["inf_v"].as_f64().unwrap().is_infinite());
    assert!(v["nan_v"].as_f64().unwrap().is_nan());
    assert_eq!(v["ml_basic"].as_str(), Some("hello world \"\"quoted\"\""));
    assert_eq!(v["ml_lit"].as_str(), Some(r"C:\Users\Test\path"));
    assert_eq!(v["dotted"]["a"]["b"].as_i64(), Some(42));
    assert_eq!(v["inline"]["k1"].as_str(), Some("v1"));
    assert_eq!(v["items"][1]["name"].as_str(), Some("second"));

    // Conflict / duplicate key / immutable inline table rejections
    assert_eq!(
        toml::from_str::<Value>("a = 1\na = 2\n")
            .unwrap_err()
            .kind(),
        ErrorKind::DuplicateKey
    );
    assert_eq!(
        toml::from_str::<Value>("[a]\nx = 1\n[a]\ny = 2\n")
            .unwrap_err()
            .kind(),
        ErrorKind::DuplicateKey
    );
    assert_eq!(
        toml::from_str::<Value>("a.b = 1\n[a]\nc = 2\n")
            .unwrap_err()
            .kind(),
        ErrorKind::DuplicateKey
    );
    assert!(toml::from_str::<Value>("a = { x = 1 }\na.y = 2\n").is_err());
    assert!(toml::from_str::<Value>("a = { x = 1, }\n").is_err());
    assert!(toml::from_str::<Value>("n = 01\n").is_err());
    assert!(toml::from_str::<Value>("n = 1__2\n").is_err());

    // u64 > i64::MAX must fail cleanly in TOML serialization
    let mut t = Table::new();
    t.insert("big".into(), Value::Uint(u64::MAX));
    assert_eq!(
        toml::to_string(&Value::Table(t)).unwrap_err().kind(),
        ErrorKind::OutOfRange
    );
}

mod generic_with_helper {
    use candypack::{Result, Value};

    pub fn pack<T: candypack::Reflect>(v: &T) -> Result<Value> {
        candypack::reflect::__peek_to_value(v)
    }

    pub fn unpack<T: candypack::Reflect>(v: Value) -> Result<T> {
        candypack::reflect::__value_to_typed(v)
    }
}

fn default_label() -> String {
    "fallback".to_string()
}

#[derive(Debug, PartialEq, CandyPack)]
struct GenericEnvelope<T> {
    #[pack(default = "default_label")]
    #[pack(skip_serializing_if = "String::is_empty")]
    label: String,
    #[pack(with = "generic_with_helper")]
    payload: T,
}

#[derive(Debug, PartialEq, CandyPack)]
#[pack(rename_all = "snake_case")]
enum GenericResp<T> {
    Ok(T),
    ErrMsg {
        #[pack(alias = "err_code")]
        code: u32,
        detail: Option<String>,
        #[pack(skip)]
        internal: bool,
    },
}

#[derive(Debug, PartialEq, CandyPack)]
#[pack(untagged)]
enum UntaggedMulti {
    Small(u8),
    Big(i64),
    Alpha { a: i32 },
    Beta { b: String },
}

#[derive(Debug, PartialEq, CandyPack)]
struct BigIntsAndTuple {
    quad: (i32, String, bool, u8),
    neg_big: i128,
    pos_big: u128,
}

#[test]
fn v1_0_2_regression_suite() {
    // 1. Generic struct with default_fn + skip_serializing_if + with
    let g: GenericEnvelope<Vec<u32>> = json::from_str(r#"{"payload":[1,2,3]}"#).unwrap();
    assert_eq!(g.label, "fallback");
    assert_eq!(g.payload, vec![1, 2, 3]);
    let g_empty = GenericEnvelope {
        label: String::new(),
        payload: 42u32,
    };
    assert_eq!(json::to_string(&g_empty).unwrap(), r#"{"payload":42}"#);

    // 2. Generic enum + struct variant Option default + alias + skip
    let r1 = GenericResp::Ok(vec!["a".to_string(), "b".to_string()]);
    let r1_json = json::to_string(&r1).unwrap();
    assert_eq!(
        json::from_str::<GenericResp<Vec<String>>>(&r1_json).unwrap(),
        r1
    );

    let r2: GenericResp<i32> = json::from_str(r#"{"err_msg":{"err_code":404}}"#).unwrap();
    assert_eq!(
        r2,
        GenericResp::ErrMsg {
            code: 404,
            detail: None,
            internal: false,
        }
    );

    // 3. Untagged enum backtracking across same-shape variants
    assert_eq!(
        json::from_str::<UntaggedMulti>("7").unwrap(),
        UntaggedMulti::Small(7)
    );
    assert_eq!(
        json::from_str::<UntaggedMulti>("100000").unwrap(),
        UntaggedMulti::Big(100000)
    );
    assert_eq!(
        json::from_str::<UntaggedMulti>(r#"{"a":9}"#).unwrap(),
        UntaggedMulti::Alpha { a: 9 }
    );
    assert_eq!(
        json::from_str::<UntaggedMulti>(r#"{"b":"hi"}"#).unwrap(),
        UntaggedMulti::Beta { b: "hi".into() }
    );

    // 4. json! macro with null and nested objects/arrays inside arrays
    let jv = candypack::json!({
        "empty": null,
        "list": [null, {"k": 1}, [2, null, "x"]],
    });
    assert!(jv["empty"].is_null());
    assert!(jv["list"][0].is_null());
    assert_eq!(jv["list"][1]["k"].as_i64(), Some(1));
    assert_eq!(jv["list"][2][2].as_str(), Some("x"));

    // 5. TOML DEL (0x7F) round-trip
    let mut del_tbl = Table::new();
    del_tbl.insert("s".into(), Value::Str("a\x7fb".into()));
    let del_toml = toml::to_string(&Value::Table(del_tbl.clone())).unwrap();
    assert!(del_toml.contains("\\u007f"));
    assert_eq!(
        toml::from_str::<Value>(&del_toml).unwrap(),
        Value::Table(del_tbl)
    );

    // 6. Zero-alloc JSON skip_value over deeply nested unknown fields
    let with_unknown =
        r#"{"unknown":{"a":[1,true,false,null,"esc\"\\\u0020\uD83D\uDE00"],"b":{}},"a":5}"#;
    assert_eq!(
        json::from_str::<UntaggedMulti>(with_unknown).unwrap(),
        UntaggedMulti::Alpha { a: 5 }
    );

    // 7. 4-tuple + i128/u128 JSON round-trip
    let big = BigIntsAndTuple {
        quad: (-5, "ok".into(), true, 255),
        neg_big: i128::MIN,
        pos_big: u128::MAX,
    };
    let big_json = json::to_string(&big).unwrap();
    assert_eq!(json::from_str::<BigIntsAndTuple>(&big_json).unwrap(), big);

    // 8. Strict TOML datetime validation when feature enabled
    #[cfg(feature = "toml-datetime")]
    {
        let valid = "d = 2024-02-29\nt = 23:59:59.123\ndt = 2024-02-29T12:34:56+08:00\n";
        let dv: Value = toml::from_str(valid).unwrap();
        assert!(matches!(dv["d"], Value::Datetime(_)));
        assert!(matches!(dv["t"], Value::Datetime(_)));
        assert!(matches!(dv["dt"], Value::Datetime(_)));

        assert!(toml::from_str::<Value>("d = 2023-02-29\n").is_err());
        assert!(toml::from_str::<Value>("d = 9999-99-99\n").is_err());
        assert!(toml::from_str::<Value>("t = 25:00:00\n").is_err());
        assert!(toml::from_str::<Value>("dt = 2024-02-29T12:00:00abc\n").is_err());
    }
}
