//! What our islands have in common: they print a line for Smooth when something has changed.
pub mod art;
pub mod wt;
use serde_json::{json, Value};
use std::io::Write;

/// Prints only what is new.
#[derive(Default)]
pub struct Voice(String);
impl Voice {
    pub fn say(&mut self, face: &Value) {
        let line = face.to_string();
        if line != self.0 {
            let mut out = std::io::stdout().lock();
            // Smooth is gone when nobody listens.
            if writeln!(out, "{line}").and_then(|_| out.flush()).is_err() {
                std::process::exit(0);
            }
            self.0 = line;
        }
    }
}

pub fn sprite(rows: &[&str], colors: &[(&str, &str)]) -> Value {
    json!({ "rows": rows, "colors": colors.iter().map(|(k, v)| (k.to_string(), json!(v))).collect::<serde_json::Map<_, _>>() })
}

pub fn now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}
