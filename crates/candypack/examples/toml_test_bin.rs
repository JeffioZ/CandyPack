//! Official `toml-test` CLI adapter (reads TOML from stdin, prints tagged JSON to stdout).

use std::io::Read;

use candypack::{Value, json, toml};

fn tag_value(v: &Value) -> Value {
    match v {
        Value::Null => Value::Null,
        Value::Bool(b) => {
            candypack::json!({ "type": "bool", "value": if *b { "true" } else { "false" } })
        }
        Value::Int(i) => candypack::json!({ "type": "integer", "value": i.to_string() }),
        Value::Uint(u) => candypack::json!({ "type": "integer", "value": u.to_string() }),
        Value::Float(f) => {
            let s = if f.is_nan() {
                "nan".to_string()
            } else if f.is_infinite() {
                if f.is_sign_negative() {
                    "-inf".to_string()
                } else {
                    "inf".to_string()
                }
            } else {
                format!("{f}")
            };
            candypack::json!({ "type": "float", "value": s })
        }
        Value::Str(s) => candypack::json!({ "type": "string", "value": s.clone() }),
        #[cfg(feature = "toml-datetime")]
        Value::Datetime(dt) => {
            let ty = match dt.kind {
                candypack::DatetimeKind::OffsetDateTime => "datetime",
                candypack::DatetimeKind::LocalDateTime => "datetime-local",
                candypack::DatetimeKind::LocalDate => "date-local",
                candypack::DatetimeKind::LocalTime => "time-local",
            };
            candypack::json!({ "type": ty, "value": dt.raw.clone() })
        }
        Value::Array(arr) => Value::Array(arr.iter().map(tag_value).collect()),
        Value::Table(tbl) => {
            let mut out = candypack::Table::new();
            for (k, val) in tbl {
                out.insert(k.clone(), tag_value(val));
            }
            Value::Table(out)
        }
    }
}

fn main() {
    let mut input = String::new();
    if std::io::stdin().read_to_string(&mut input).is_err() {
        std::process::exit(1);
    }
    match toml::from_str::<Value>(&input) {
        Ok(val) => {
            let tagged = tag_value(&val);
            match json::to_string_pretty(&tagged) {
                Ok(out) => println!("{out}"),
                Err(e) => {
                    eprintln!("{e}");
                    std::process::exit(1);
                }
            }
        }
        Err(e) => {
            eprintln!("{e}");
            std::process::exit(1);
        }
    }
}
