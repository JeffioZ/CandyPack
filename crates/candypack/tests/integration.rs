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
