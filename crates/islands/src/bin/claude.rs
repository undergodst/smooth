//! Clawd on the bar: which sessions of Claude Code are at work and which wait for an answer. A hook writes a small file for each
//! session into `sessions`; this only reads them.
use serde::Deserialize;
use serde_json::{json, Value};
use smooth_islands::{now, sprite, wt, Voice};
use std::path::Path;
use std::sync::mpsc::{channel, RecvTimeoutError};
use std::time::Duration;
use windows::Win32::System::SystemInformation::GetLocalTime;

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
struct Session {
    id: String,
    /// `working`, `waiting`, `idle` or `closed`.
    state: String,
    /// Since when, and when it was last heard of. Unix seconds.
    since: i64,
    seen: i64,
    /// `claude` or `claude-2`.
    account: String,
    /// What Claude Code calls it.
    name: String,
    cwd: String,
    distro: String,
    pid: u32,
    /// The name of its tab, if it was opened from here.
    tab: String,
    message: String,
    /// What it is doing right now.
    doing: String,
    /// Tasks finished on `day`, and the seconds they took.
    day: String,
    done: u32,
    worked: i64,
}

/// Nobody says when somebody stops Claude with Esc, so after this long without a word it is not working any more.
const SILENT: i64 = 15 * 60;
const GONE: i64 = 24 * 3600;
/// How many of those that are closed can be opened again from here.
const CLOSED: usize = 5;
/// Above this Clawd begins to sweat.
const HOT: f64 = 90.0;

impl Session {
    fn state(&self, now: i64) -> State {
        match self.state.as_str() {
            "waiting" => State::Waiting,
            "working" if now - self.seen < SILENT => State::Working,
            "closed" => State::Closed,
            _ => State::Idle,
        }
    }
    fn folder(&self) -> &str {
        self.cwd.rsplit('/').next().filter(|s| !s.is_empty()).unwrap_or("/")
    }
    fn title(&self) -> &str {
        if self.name.is_empty() {
            self.folder()
        } else {
            &self.name
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum State {
    Waiting,
    Working,
    Idle,
    Closed,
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
    // Among those that rest, the latest first.
    let key = |s: &Session| (s.state(now), if s.state(now) < State::Idle { s.since } else { -s.seen });
    v.sort_by(|a, b| key(a).cmp(&key(b)).then_with(|| a.id.cmp(&b.id)));
    v
}

fn today() -> String {
    let t = unsafe { GetLocalTime() };
    format!("{:04}-{:02}-{:02}", t.wYear, t.wMonth, t.wDay)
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
struct Account {
    /// `claude` or `claude-2`, as in the file of its limits.
    id: String,
    name: String,
    limits: Vec<Limit>,
}
impl Account {
    /// The limit that is closest to its end.
    fn fullest(&self) -> f64 {
        self.limits.iter().map(|l| l.used).fold(0.0, f64::max)
    }
}
/// By account, in the order of their names: `claude.json`, `claude-2.json`.
fn accounts(dir: &Path, now: i64) -> Vec<Account> {
    let mut v: Vec<_> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|f| {
            let file = f.file_name().into_string().ok()?;
            let id = file.strip_suffix(".json")?;
            let rest = id.strip_prefix("claude")?;
            let name = if rest.is_empty() { "Claude".into() } else { format!("Claude {}", rest.strip_prefix('-')?) };
            Some(Account { id: id.into(), name, limits: limits(&std::fs::read_to_string(f.path()).ok()?, now) }).filter(|a| !a.limits.is_empty())
        })
        .collect();
    v.sort_by(|a, b| a.id.cmp(&b.id));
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

/// `hot`: a limit is nearly used up, and it sweats.
fn clawd(state: Option<State>, hot: bool, tick: u64) -> Value {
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
        // Asleep, or a blink.
        _ => [NONE, NONE, BODY, BODY, BODY, "..okkoooookk..", ARMS, ARMS, BODY, a, a],
    };
    let mut rows = rows.map(String::from);
    if hot {
        // Next to the head, where no picture has anything else.
        let drop = if step { 2 } else { 3 };
        for y in [drop, drop + 1] {
            if rows[y].ends_with('.') {
                rows[y].replace_range(13..14, "s");
            }
        }
    }
    let rows: Vec<&str> = rows.iter().map(String::as_str).collect();
    sprite(&rows, &[("o", if state == Some(State::Waiting) { "#f0a040" } else { "#d97757" }), ("k", "#1d1512"), ("s", "#6cc4ff")])
}

fn face(all: &[Session], accounts: &[Account], chosen: &str, today: &str, now: i64, tick: u64) -> Value {
    let count = |s: State| all.iter().filter(|x| x.state(now) == s).count();
    let (waiting, working) = (count(State::Waiting), count(State::Working));
    let mut text = vec![];
    if waiting > 0 {
        text.push(format!("ждёт {waiting}"));
    }
    if working > 0 {
        text.push(format!("работает {working}"));
    }
    if !accounts.is_empty() {
        text.push(accounts.iter().map(|a| format!("{:.0}%", a.fullest())).collect::<Vec<_>>().join(" / "));
    }
    let state = all.first().map(|s| s.state(now)).filter(|s| *s != State::Closed);
    let hot = accounts.iter().any(|a| a.fullest() >= HOT);
    let mood = match state {
        Some(State::Waiting) => "Ждёт тебя",
        Some(State::Working) if hot => "Работает, но лимит почти всё",
        Some(State::Working) => "Работает",
        _ if hot => "Лимит почти всё",
        Some(_) => "Отдыхает",
        None => "Спит",
    };
    let (done, worked) = all.iter().filter(|s| s.day == today).fold((0, 0), |n, s| (n.0 + s.done, n.1 + s.worked));
    let day = if done == 0 { "сегодня задач ещё не было".into() } else { format!("сегодня задач: {done}, в работе {}", span(worked)) };

    let mut rows: Vec<Value> = vec![];
    for l in accounts.iter().filter(|a| a.id == chosen).flat_map(|a| &a.limits) {
        let sub = if l.resets_at > now { format!("сброс через {}", span(l.resets_at - now)) } else { "уже сброшен".into() };
        rows.push(json!({ "title": format!("{} · {:.0}%", capital(l.name), l.used), "sub": sub, "chart": [l.used / 100.0] }));
    }
    let mut group = |name: &str, of: &mut dyn Iterator<Item = &Session>| {
        let mut first = true;
        for s in of {
            if std::mem::take(&mut first) {
                rows.push(json!({ "title": name, "caption": true }));
            }
            let time = span(now - s.since);
            let (mark, what) = match s.state(now) {
                State::Waiting => ("#f0a040", format!("ждёт {time}{}", after(": ", &s.message))),
                State::Working => ("#3fb96a", format!("{time}{}", after(" · ", &s.doing))),
                State::Idle => ("#8a8a8a", "свободен".into()),
                State::Closed => ("", format!("закрыта {time} назад")),
            };
            let who = accounts.iter().find(|a| a.id == s.account).map_or("Claude", |a| &a.name);
            let place = if s.name.is_empty() { who.into() } else { format!("{} · {who}", s.folder()) };
            rows.push(json!({ "title": s.title(), "sub": format!("{what} · {place}"), "mark": mark, "id": format!("open:{}", s.id) }));
        }
    };
    group("Задачи", &mut all.iter().filter(|s| s.state(now) != State::Closed));
    group("Недавние", &mut all.iter().filter(|s| s.state(now) == State::Closed).take(CLOSED));

    let tab = |a: &Account| json!({ "text": format!("{} · {:.0}%", a.name, a.fullest()), "id": format!("account:{}", a.id), "on": a.id == chosen });
    let name = accounts.iter().find(|a| a.id == chosen).map_or("Claude", |a| &a.name);
    json!({
        "sprite": clawd(state, hot, tick),
        "text": text.join(" · "),
        "head": { "sprite": clawd(state, hot, tick), "title": mood, "sub": day },
        "tabs": if accounts.len() > 1 { accounts.iter().map(tab).collect() } else { vec![] },
        "button": { "text": format!("Новая сессия, {name}"), "id": "new" },
        "panel": rows,
    })
}
fn after(between: &str, s: &str) -> String {
    if s.is_empty() {
        String::new()
    } else {
        format!("{between}{s}")
    }
}
fn capital(s: &str) -> String {
    let mut c = s.chars();
    c.next().map_or(String::new(), |f| f.to_uppercase().chain(c).collect())
}

/// The command of an account; `claude2` is a small script that sets `CLAUDE_CONFIG_DIR`.
fn program(account: &str) -> &'static str {
    if account == "claude-2" {
        "claude2"
    } else {
        "claude"
    }
}
/// To the tab where it is open. One that was closed is opened again.
fn enter(s: &Session) {
    let id = s.id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') && wt::plain(&s.id);
    if !(id && wt::plain(&s.cwd) && wt::plain(&s.distro)) {
        return;
    }
    if s.state != "closed" && wt::alive(&s.distro, s.pid) {
        wt::go(if s.tab.is_empty() { &s.name } else { &s.tab });
    } else {
        wt::open(&s.distro, &s.cwd, s.title(), &format!("{} --resume {}", program(&s.account), s.id));
    }
}

const CHOSEN: &str = "account.txt";

fn main() {
    let (tx, clicks) = channel();
    std::thread::spawn(move || {
        for l in std::io::stdin().lines().map_while(Result::ok) {
            let what = serde_json::from_str::<Value>(&l).ok().and_then(|v| Some(v.get("click")?.as_str()?.to_string()));
            if what.is_some_and(|w| tx.send(w).is_err()) {
                break;
            }
        }
        // The end of the input means that Smooth is gone.
        std::process::exit(0);
    });
    let dir = Path::new("sessions");
    let _ = std::fs::create_dir_all(dir);
    let mut voice = Voice::default();
    // We run in `plugins/claude`, and the limits are in the folder of Smooth itself.
    let smooth = Path::new("../..");
    let mut known = vec![];
    let mut chosen = std::fs::read_to_string(CHOSEN).unwrap_or_default();
    for tick in 0u64.. {
        let now = now();
        let all = sessions(dir, now);
        if tick.is_multiple_of(10) {
            known = accounts(smooth, now);
        }
        if !known.iter().any(|a| a.id == chosen) {
            chosen = known.first().map_or("claude".into(), |a| a.id.clone());
        }
        voice.say(&face(&all, &known, &chosen, &today(), now, tick));
        match clicks.recv_timeout(Duration::from_millis(500)) {
            Ok(w) => match w.split_once(':') {
                Some(("account", a)) => {
                    chosen = a.into();
                    let _ = std::fs::write(CHOSEN, a);
                }
                Some(("open", id)) => {
                    if let Some(s) = all.iter().find(|s| s.id == id) {
                        enter(s);
                    }
                }
                _ if w == "new" => {
                    let distro = all.iter().map(|s| s.distro.as_str()).find(|d| wt::plain(d)).unwrap_or("Ubuntu-26.04");
                    let t = unsafe { GetLocalTime() };
                    // The time tells one from another.
                    let title = format!("{} {:02}.{:02}.{:02}", if chosen == "claude-2" { "Claude 2" } else { "Claude" }, t.wHour, t.wMinute, t.wSecond);
                    wt::open(distro, "~", &title, program(&chosen));
                }
                _ => {}
            },
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn s(state: &str, since: i64, seen: i64) -> Session {
        Session { id: state.into(), state: state.into(), since, seen, cwd: format!("/home/{state}"), account: "claude".into(), ..Default::default() }
    }
    fn account(id: &str, used: f64) -> Account {
        Account { id: id.into(), name: id.into(), limits: vec![Limit { name: "неделя", used, resets_at: 200_000 }] }
    }
    #[test]
    fn a_session_that_went_silent_is_not_working() {
        assert_eq!(s("working", 0, 0).state(SILENT - 1), State::Working);
        assert_eq!(s("working", 0, 0).state(SILENT), State::Idle);
        assert_eq!(s("waiting", 0, 0).state(SILENT * 2), State::Waiting);
        assert_eq!(face(&[], &[], "", "", 0, 0)["text"], "");
    }
    #[test]
    fn limits_that_are_over_start_at_zero() {
        let json = r#"{"rate_limits":{"five_hour":{"used_percentage":13,"resets_at":900},"seven_day":{"used_percentage":66.4,"resets_at":200000}},"sessions":{}}"#;
        assert_eq!(limits(json, 1000).iter().map(|l| l.used).collect::<Vec<_>>(), [0.0, 66.4]);
        assert_eq!((limits("nope", 0), limits("{}", 0)), (vec![], vec![]));
    }
    #[test]
    fn the_panel_has_the_chosen_account_and_all_tasks() {
        let mut day = s("closed", 900, 900);
        (day.day, day.done, day.worked) = ("d".into(), 3, 600);
        let mut busy = s("working", 700, 990);
        busy.doing = "правит bar.rs".into();
        let f = face(&[s("waiting", 40, 40), busy, day], &[account("claude", 66.4), account("claude-2", 19.0)], "claude-2", "d", 1000, 0);
        assert_eq!(f["text"], "ждёт 1 · работает 1 · 66% / 19%");
        assert_eq!(f["head"]["sub"], "сегодня задач: 3, в работе 10 мин");
        assert_eq!((f["tabs"][0]["on"].as_bool(), f["tabs"][1]["on"].as_bool()), (Some(false), Some(true)));
        let rows: Vec<_> = f["panel"].as_array().unwrap().iter().map(|r| r["title"].as_str().unwrap()).collect();
        assert_eq!(rows, ["Неделя · 19%", "Задачи", "waiting", "working", "Недавние", "closed"]);
        assert_eq!(f["panel"][3]["sub"], "5 мин · правит bar.rs · claude");
        assert_eq!(f["panel"][5]["id"], "open:closed");
    }
    #[test]
    fn every_picture_has_the_same_size() {
        for state in [None, Some(State::Idle), Some(State::Working), Some(State::Waiting)] {
            for (tick, hot) in [(0, false), (1, false), (0, true), (1, true)] {
                let p = clawd(state, hot, tick);
                assert!(p["rows"].as_array().unwrap().iter().all(|r| r.as_str().unwrap().len() == 14), "{state:?}");
                assert_eq!(p["rows"].to_string().contains('s'), hot, "{state:?}");
            }
        }
    }
}
