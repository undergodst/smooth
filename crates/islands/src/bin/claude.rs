//! Clawd on the bar: which sessions of Claude Code are at work and which wait for an answer. A hook writes a small file for each
//! session into `sessions`; this only reads them.
use serde::Deserialize;
use serde_json::{json, Value};
use smooth_islands::{now, sprite, Voice};
use std::path::Path;
use std::time::Duration;

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(default)]
struct Session {
    /// `working`, `waiting` or `idle`.
    state: String,
    /// Since when, and when it was last heard of. Unix seconds.
    since: i64,
    seen: i64,
    who: String,
    folder: String,
    message: String,
}
impl Default for Session {
    fn default() -> Session {
        Session { state: "idle".into(), since: 0, seen: 0, who: "Claude".into(), folder: String::new(), message: String::new() }
    }
}

/// Nobody says when somebody stops Claude with Esc, so after this long without a word it is not working any more.
const SILENT: i64 = 15 * 60;
/// A terminal that was closed does not say so either.
const GONE: i64 = 12 * 3600;

impl Session {
    fn state(&self, now: i64) -> State {
        match self.state.as_str() {
            "waiting" => State::Waiting,
            "working" if now - self.seen < SILENT => State::Working,
            _ => State::Idle,
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum State {
    Waiting,
    Working,
    Idle,
}

fn sessions(dir: &Path, now: i64) -> Vec<Session> {
    let mut v = vec![];
    for f in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = f.path();
        if path.extension().is_none_or(|e| e != "json") {
            continue;
        }
        let Some(s) = std::fs::read(&path).ok().and_then(|b| serde_json::from_slice::<Session>(&b).ok()) else { continue };
        if now - s.seen > GONE {
            let _ = std::fs::remove_file(path);
        } else {
            v.push(s);
        }
    }
    v.sort_by(|a, b| (a.state(now), a.since, &a.folder).cmp(&(b.state(now), b.since, &b.folder)));
    v
}

/// How much of a limit is used, in per cent, and when it starts over.
#[derive(Clone, Debug, PartialEq)]
struct Limit {
    name: &'static str,
    used: f64,
    resets_at: i64,
}
/// What Smooth wrote down about the limits of one account.
fn limits(json: &str, now: i64) -> Vec<Limit> {
    let v: Value = serde_json::from_str(json).unwrap_or_default();
    [("five_hour", "5 часов"), ("seven_day", "неделя")]
        .into_iter()
        .filter_map(|(key, name)| {
            let w = v.get("rate_limits")?.get(key)?;
            let resets_at = w.get("resets_at")?.as_f64()? as i64;
            let used = w.get("used_percentage")?.as_f64()?;
            Some(Limit { name, used: if resets_at <= now { 0.0 } else { used }, resets_at })
        })
        .collect()
}
/// By account, in the order of their names: `claude.json`, `claude-2.json`.
fn accounts(dir: &Path, now: i64) -> Vec<(String, Vec<Limit>)> {
    let mut v: Vec<_> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|f| {
            let file = f.file_name().into_string().ok()?;
            let name = file.strip_prefix("claude")?.strip_suffix(".json")?;
            let name = if name.is_empty() { "Claude".into() } else { format!("Claude {}", name.strip_prefix('-')?) };
            Some((name, limits(&std::fs::read_to_string(f.path()).ok()?, now))).filter(|a| !a.1.is_empty())
        })
        .collect();
    v.sort_by(|a, b| a.0.cmp(&b.0));
    v
}

fn span(secs: i64) -> String {
    match secs.max(0) / 60 {
        0 => "меньше минуты".into(),
        m @ 1..60 => format!("{m} мин"),
        m @ 60..1440 => format!("{} ч {} мин", m / 60, m % 60),
        m => format!("{} д {} ч", m / 1440, m % 1440 / 60),
    }
}

fn clawd(state: Option<State>, tick: u64) -> Value {
    const BODY: &str = "..oooooooooo..";
    const ARMS: &str = "oooooooooooooo";
    const OPEN: &str = "..ookooookoo..";
    const NONE: &str = "..............";
    let step = tick.is_multiple_of(2);
    let (a, b) = ("..o.o....o.o..", "...o.o..o.o...");
    let rows: [&str; 11] = match state {
        // Jumps and waves.
        Some(State::Waiting) if step => ["o............o", "oooooooooooooo", OPEN, OPEN, BODY, BODY, BODY, a, a, NONE, NONE],
        Some(State::Waiting) => [NONE, NONE, BODY, OPEN, OPEN, ARMS, ARMS, BODY, BODY, a, a],
        // Runs.
        Some(State::Working) if step => [NONE, BODY, BODY, OPEN, OPEN, ARMS, BODY, BODY, BODY, a, NONE],
        Some(State::Working) => [NONE, NONE, BODY, BODY, OPEN, OPEN, ARMS, BODY, BODY, b, b],
        // Sits, and blinks now and then.
        Some(State::Idle) if !tick.is_multiple_of(12) => [NONE, NONE, BODY, BODY, OPEN, OPEN, ARMS, ARMS, BODY, a, a],
        // Asleep: nobody is there.
        _ => [NONE, NONE, BODY, BODY, BODY, "..okkoooookk..", ARMS, ARMS, BODY, a, a],
    };
    sprite(&rows, &[("o", if state == Some(State::Waiting) { "#f0a040" } else { "#d97757" }), ("k", "#1d1512")])
}

fn face(all: &[Session], accounts: &[(String, Vec<Limit>)], now: i64, tick: u64) -> Value {
    let count = |s: State| all.iter().filter(|x| x.state(now) == s).count();
    let (waiting, working) = (count(State::Waiting), count(State::Working));
    let mut text = vec![];
    if waiting > 0 {
        text.push(format!("ждёт {waiting}"));
    }
    if working > 0 {
        text.push(format!("работает {working}"));
    }
    // The limit of each account that is closest to its end.
    let fullest = |l: &[Limit]| format!("{:.0}%", l.iter().map(|l| l.used).fold(0.0, f64::max));
    if !accounts.is_empty() {
        text.push(accounts.iter().map(|a| fullest(&a.1)).collect::<Vec<_>>().join(" / "));
    }
    let mut rows: Vec<Value> = all
        .iter()
        .map(|s| {
            let for_ = span(now - s.since);
            let sub = match s.state(now) {
                State::Waiting if s.message.is_empty() => format!("ждёт ответа, {for_}"),
                State::Waiting => format!("ждёт, {for_}: {}", s.message),
                State::Working => format!("работает, {for_}"),
                State::Idle => "свободен".into(),
            };
            json!({ "title": format!("{} · {}", s.folder, s.who), "sub": sub })
        })
        .collect();
    if rows.is_empty() {
        rows.push(json!({ "title": "Clawd спит", "sub": "нет открытых сессий" }));
    }
    for (name, limits) in accounts {
        for l in limits {
            let sub = if l.resets_at > now { format!("сброс через {}", span(l.resets_at - now)) } else { "уже сброшен".into() };
            rows.push(json!({ "title": format!("{name} · {} · {:.0}%", l.name, l.used), "sub": sub, "chart": [l.used / 100.0] }));
        }
    }
    json!({ "sprite": clawd(all.first().map(|s| s.state(now)), tick), "text": text.join(" · "), "panel": rows })
}

fn main() {
    // Nobody writes to us, but the end of the input means that Smooth is gone.
    std::thread::spawn(|| {
        let _ = std::io::copy(&mut std::io::stdin(), &mut std::io::sink());
        std::process::exit(0);
    });
    let dir = Path::new("sessions");
    let _ = std::fs::create_dir_all(dir);
    let mut voice = Voice::default();
    // We run in `plugins/claude`, and the limits are in the folder of Smooth itself.
    let smooth = Path::new("../..");
    let mut known = vec![];
    for tick in 0u64.. {
        let now = now();
        let all = sessions(dir, now);
        if tick.is_multiple_of(10) {
            known = accounts(smooth, now);
        }
        voice.say(&face(&all, &known, now, tick));
        std::thread::sleep(Duration::from_millis(500));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn s(state: &str, since: i64, seen: i64) -> Session {
        Session { state: state.into(), since, seen, folder: state.into(), ..Default::default() }
    }
    #[test]
    fn who_waits_comes_first() {
        let f = face(&[s("waiting", 0, 0), s("working", 990, 990)], &[], 1000, 0);
        assert_eq!(f["text"], "ждёт 1 · работает 1");
        assert_eq!(f["panel"][0]["sub"], "ждёт ответа, 16 мин");
    }
    #[test]
    fn a_session_that_went_silent_is_not_working() {
        assert_eq!(s("working", 0, 0).state(SILENT - 1), State::Working);
        assert_eq!(s("working", 0, 0).state(SILENT), State::Idle);
        assert_eq!(s("waiting", 0, 0).state(SILENT * 2), State::Waiting);
        assert_eq!(face(&[], &[], 0, 0)["text"], "");
    }
    #[test]
    fn limits_stand_next_to_it() {
        let json = r#"{"rate_limits":{"five_hour":{"used_percentage":13,"resets_at":900},"seven_day":{"used_percentage":66.4,"resets_at":200000}},"sessions":{}}"#;
        let l = limits(json, 1000);
        assert_eq!(l.iter().map(|l| l.used).collect::<Vec<_>>(), [0.0, 66.4], "the first one has started over");
        assert_eq!((limits("nope", 0), limits("{}", 0)), (vec![], vec![]));
        let f = face(&[s("working", 990, 990)], &[("Claude".into(), l.clone()), ("Claude 2".into(), l)], 1000, 0);
        assert_eq!(f["text"], "работает 1 · 66% / 66%");
        assert_eq!((f["panel"].as_array().unwrap().len(), f["panel"][2]["sub"].as_str()), (5, Some("сброс через 2 д 7 ч")));
    }
    #[test]
    fn every_picture_has_the_same_size() {
        for state in [None, Some(State::Idle), Some(State::Working), Some(State::Waiting)] {
            for tick in 0..2 {
                let p = clawd(state, tick);
                assert!(p["rows"].as_array().unwrap().iter().all(|r| r.as_str().unwrap().len() == 14), "{state:?}");
            }
        }
    }
}
