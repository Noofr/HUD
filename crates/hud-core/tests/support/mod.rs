#![allow(dead_code)]
//! Shared helpers: golden/fixture loading and order-free JSON comparison.
use serde_json::Value;
use std::path::PathBuf;

pub const NOW: f64 = 1796256000.0;

fn tests_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests")
}

pub fn fixture(case: &str) -> PathBuf {
    tests_dir().join("fixtures/transcripts").join(format!("{case}.jsonl"))
}

pub fn golden(file: &str) -> serde_json::Map<String, Value> {
    let text = std::fs::read_to_string(tests_dir().join("golden").join(file)).unwrap();
    match serde_json::from_str(&text).unwrap() {
        Value::Object(m) => m,
        _ => panic!("golden file must be an object"),
    }
}

/// `v` without what sessions say since there are other agents, which the golden files do not have.
pub fn as_before(mut v: Value) -> Value {
    match &mut v {
        Value::Object(o) => {
            assert!(o.remove("agent").is_none_or(|a| a == "claude"));
            assert!(o.remove("depth").is_none_or(|d| d == 1));
            for k in ["agent_name", "model", "usage_by_agent"] {
                o.remove(k);
            }
            o.values_mut().for_each(|x| *x = as_before(x.take()));
        }
        Value::Array(a) => a.iter_mut().for_each(|x| *x = as_before(x.take())),
        _ => {}
    }
    v
}

/// Numbers compare as f64, object keys are order-free, arrays are ordered.
pub fn json_eq(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => x.as_f64() == y.as_f64(),
        (Value::Array(x), Value::Array(y)) => x.len() == y.len() && x.iter().zip(y).all(|(p, q)| json_eq(p, q)),
        (Value::Object(x), Value::Object(y)) => {
            x.len() == y.len() && x.iter().all(|(k, v)| y.get(k).is_some_and(|w| json_eq(v, w)))
        }
        _ => a == b,
    }
}
