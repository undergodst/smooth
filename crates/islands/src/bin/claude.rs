//! Clawd on the bar: which sessions of Claude Code are at work and which wait for an answer. A hook writes a small file for each
//! session into `sessions`; this only reads them.
use serde::Deserialize;
use serde_json::{json, Value};
use smooth_islands::art::{clawd, Mood};
use smooth_islands::{now, wt, Voice};
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::mpsc::{channel, RecvTimeoutError};
use std::time::{Duration, Instant, SystemTime};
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
    began: i64,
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
    /// What it is doing right now, in words and as `run`, `type`, `read`, `web` or `help`.
    doing: String,
    kind: String,
    /// The root of the repository it works in.
    repo: String,
    /// How much of its context is used, in per cent.
    context: u32,
    /// When its last task ended, and when a tool failed last.
    ended: i64,
    oops: i64,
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
/// How long the bar tells what has just happened.
const NEWS: i64 = 8;
/// A task shorter than this is not worth telling.
const SHORT: i64 = 10;
/// When Clawd begins to yawn, and when it falls asleep.
const BORED: i64 = 5 * 60;
const TIRED: i64 = 10 * 60;
/// Above this a context will soon be summed up.
const FULL: u32 = 75;
/// Above this Clawd begins to sweat.
const HOT: f64 = 90.0;

impl Session {
    fn state(&self, now: i64) -> State {
        match self.state.as_str() {
            "waiting" => State::Waiting,
            "working" if now - self.seen < SILENT => State::Working,
            "closed" => State::Closed,
            "failed" if now - self.since < NEWS => State::Failed,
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
    Failed,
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
    short: &'static str,
    used: f64,
    resets_at: i64,
}
/// What Smooth wrote down about the limits of one account.
fn limits(json: &str, now: i64) -> Vec<Limit> {
    let v: Value = serde_json::from_str(json).unwrap_or_default();
    [("five_hour", "5 часов", "5ч"), ("seven_day", "неделя", "нед")]
        .into_iter()
        .filter_map(|(key, name, short)| {
            let w = v.get("rate_limits")?.get(key)?;
            let resets_at = w.get("resets_at")?.as_f64()? as i64;
            let used = w.get("used_percentage")?.as_f64()?;
            Some(Limit { name, short, used: if resets_at <= now { 0.0 } else { used }, resets_at })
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

/// A tool that may not run without a yes, or a question. The hook writes it and waits for an answer next to it.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
struct Ask {
    id: String,
    session: String,
    tool: String,
    input: Value,
    at: i64,
}
/// What is asked, and the name and the description of each answer.
type Question = (String, Vec<(String, String)>);
impl Ask {
    fn str(&self, key: &str) -> &str {
        self.input.get(key).and_then(Value::as_str).unwrap_or_default()
    }
    /// All of what it wants to do, or `None` if that cannot be shown whole. What you cannot read you should not allow from here.
    fn what(&self) -> Option<String> {
        let s = match self.tool.as_str() {
            "Bash" | "Monitor" => self.str("command").to_string(),
            "Write" => format!("{}\n\n{}", self.str("file_path"), self.str("content")),
            "Edit" => format!("{}\n\nбыло:\n{}\n\nстанет:\n{}", self.str("file_path"), self.str("old_string"), self.str("new_string")),
            "WebFetch" => self.str("url").to_string(),
            "ExitPlanMode" | "AskUserQuestion" => return None,
            _ => serde_json::to_string_pretty(&self.input).ok()?,
        };
        // Letters that are not seen, or turn the others around, can make a command look like another one.
        let hidden = |c: char| matches!(c, '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{2069}' | '\u{feff}') || c.is_control() && c != '\n' && c != '\t';
        (!s.trim().is_empty() && s.chars().count() <= 1500 && !s.contains(hidden)).then_some(s)
    }
    /// Its questions, if each has one answer and all of them fit on buttons.
    fn questions(&self) -> Option<Vec<Question>> {
        let s = |v: &Value, k: &str| v.get(k).and_then(Value::as_str).unwrap_or_default().to_string();
        let all = self.input.get("questions")?.as_array()?;
        let one = |q: &Value| {
            let options: Vec<_> = q.get("options")?.as_array()?.iter().map(|o| (s(o, "label"), s(o, "description"))).collect();
            let many = q.get("multiSelect").and_then(Value::as_bool).unwrap_or(false);
            (!many && (1..=4).contains(&options.len()) && options.iter().all(|o| !o.0.is_empty() && o.0.chars().count() <= 80)).then(|| (s(q, "question"), options))
        };
        all.iter().map(one).collect::<Option<Vec<_>>>().filter(|v| !v.is_empty())
    }
    fn title(&self) -> String {
        match self.tool.as_str() {
            "Bash" | "Monitor" => "Выполнить команду?".into(),
            "Write" => "Записать файл?".into(),
            "Edit" => "Изменить файл?".into(),
            "WebFetch" => "Открыть сайт?".into(),
            "ExitPlanMode" => "План готов, посмотри его".into(),
            "AskUserQuestion" => "Есть вопрос".into(),
            t => format!("Разрешить {t}?"),
        }
    }
}

/// The questions that are open, how long each has been in sight, and the answers given so far.
#[derive(Default)]
struct Asks {
    /// The time of the file, and when we saw that time first. The hook changes it as long as it waits.
    beat: HashMap<String, (SystemTime, Instant)>,
    first: HashMap<String, Instant>,
    answers: HashMap<String, serde_json::Map<String, Value>>,
    open: Vec<Ask>,
}
/// A hook that was ended leaves its question behind.
const DEAD: Duration = Duration::from_secs(8);
/// A button that has just appeared under the pointer was not meant.
const CALM: Duration = Duration::from_millis(1200);
const ASKS: &str = "asks";

impl Asks {
    fn read(&mut self) {
        let mut open = vec![];
        for f in std::fs::read_dir(ASKS).into_iter().flatten().flatten() {
            let path = f.path();
            if path.extension().is_none_or(|e| e != "json") {
                continue;
            }
            let Some(at) = f.metadata().ok().and_then(|m| m.modified().ok()) else { continue };
            let Some(a) = std::fs::read(&path).ok().and_then(|b| serde_json::from_slice::<Ask>(&b).ok()) else { continue };
            if path.file_stem().is_none_or(|s| s != a.id.as_str()) {
                continue;
            }
            let b = self.beat.entry(a.id.clone()).or_insert((at, Instant::now()));
            if b.0 != at {
                *b = (at, Instant::now());
            }
            if b.1.elapsed() < DEAD {
                open.push(a);
            } else {
                let _ = std::fs::remove_file(path);
            }
        }
        open.sort_by(|a, b| (a.at, &a.id).cmp(&(b.at, &b.id)));
        let ids: HashSet<String> = open.iter().map(|a| a.id.clone()).collect();
        self.beat.retain(|k, _| ids.contains(k));
        self.first.retain(|k, _| ids.contains(k));
        self.answers.retain(|k, _| ids.contains(k));
        for id in ids {
            self.first.entry(id).or_insert_with(Instant::now);
        }
        self.open = open;
    }
    /// The question that comes next, and its number.
    fn next(&self, a: &Ask) -> Option<(usize, Question)> {
        let given = self.answers.get(&a.id);
        a.questions()?.into_iter().enumerate().find(|(_, q)| given.is_none_or(|g| !g.contains_key(&q.0)))
    }
    fn click(&mut self, id: &str, what: &str) {
        let Some(a) = self.open.iter().find(|a| a.id == id).cloned() else { return };
        if self.first.get(id).is_none_or(|t| t.elapsed() < CALM) {
            return;
        }
        let said = match what {
            "deny" => json!({ "behavior": "deny" }),
            "allow" if a.what().is_some() => json!({ "behavior": "allow" }),
            _ => {
                // `question.option`, so that a second click on the same place does not answer the next one.
                let Some((q, o)) = what.split_once('.').and_then(|(q, o)| Some((q.parse::<usize>().ok()?, o.parse::<usize>().ok()?))) else { return };
                let Some((n, (question, options))) = self.next(&a) else { return };
                let Some(label) = options.get(o).filter(|_| q == n) else { return };
                self.answers.entry(a.id.clone()).or_default().insert(question, json!(label.0));
                if self.next(&a).is_some() {
                    self.first.insert(a.id.clone(), Instant::now());
                    return;
                }
                json!({ "answers": self.answers[&a.id] })
            }
        };
        let to = Path::new(ASKS).join(format!("{id}.answer"));
        let new = to.with_extension("new");
        if std::fs::write(&new, said.to_string()).and_then(|_| std::fs::rename(&new, &to)).is_ok() {
            self.open.retain(|x| x.id != id);
        }
    }
    fn row(&self, a: &Ask, who: &str) -> Value {
        let terminal = json!({ "text": "В терминал", "id": format!("open:{}", a.session) });
        let mut row = json!({ "title": a.title(), "sub": who, "mark": "#f0a040" });
        if let Some((n, (question, options))) = self.next(a) {
            let about: Vec<String> = options.iter().filter(|o| !o.1.is_empty()).map(|o| format!("{}: {}", o.0, o.1)).collect();
            row["text"] = json!([vec![question], about].concat().join("\n"));
            let mut buttons: Vec<Value> = options.iter().enumerate().map(|(i, o)| json!({ "text": o.0, "id": format!("ask:{}:{n}.{i}", a.id) })).collect();
            buttons.push(terminal);
            row["buttons"] = json!(buttons);
        } else if let Some(what) = a.what() {
            row["text"] = json!(what);
            row["buttons"] = json!([
                { "text": "Разрешить", "id": format!("ask:{}:allow", a.id), "on": true },
                { "text": "Отклонить", "id": format!("ask:{}:deny", a.id) },
                terminal,
            ]);
        } else {
            row["text"] = json!("Целиком сюда не помещается, ответь в терминале.");
            row["buttons"] = json!([terminal]);
        }
        row
    }
}

/// What Clawd does, and what the bar says next to it. `None`: nothing new, so there is room for the limits.
fn mood(all: &[Session], asks: &[Ask], now: i64) -> (Mood, Option<String>) {
    let name = |id: &str| all.iter().find(|s| s.id == id).map_or("Claude", |s| s.title()).to_string();
    if let Some(a) = asks.first() {
        return (Mood::Waiting, Some(format!("Нужен ответ: {}", name(&a.session))));
    }
    let of = |s: State| all.iter().find(|x| x.state(now) == s);
    if let Some(s) = of(State::Waiting) {
        return (Mood::Waiting, Some(format!("Ждёт тебя: {}", s.title())));
    }
    if let Some(s) = of(State::Failed) {
        return (Mood::Sad, Some(format!("Сбой: {}", s.title())));
    }
    let done = all.iter().filter(|s| s.state(now) == State::Idle && now - s.ended < NEWS).max_by_key(|s| s.ended);
    if let Some(s) = done {
        return (Mood::Happy, (s.ended - s.began >= SHORT).then(|| format!("Готово: {}", s.title())));
    }
    // The one that did something last.
    if let Some(s) = all.iter().filter(|s| s.state(now) == State::Working).max_by_key(|s| s.seen) {
        let m = match s.kind.as_str() {
            _ if now - s.oops < 3 => Mood::Oops,
            "type" => Mood::Type,
            "read" => Mood::Read,
            "web" => Mood::Web,
            "help" => Mood::Help,
            _ => Mood::Run,
        };
        return (m, None);
    }
    let quiet = all.iter().filter(|s| s.state(now) == State::Idle).map(|s| now - s.seen).min();
    let m = match quiet {
        Some(t) if t < BORED => Mood::Idle,
        Some(t) if t < TIRED => Mood::Yawn,
        _ => Mood::Asleep,
    };
    (m, None)
}

/// Repositories in which more than one session is open.
fn crowded(all: &[Session], now: i64) -> HashSet<&str> {
    let mut seen = HashSet::new();
    all.iter().filter(|s| s.state(now) != State::Closed && !s.repo.is_empty()).filter(|s| !seen.insert(s.repo.as_str())).map(|s| s.repo.as_str()).collect()
}

struct View<'a> {
    all: &'a [Session],
    asks: &'a Asks,
    accounts: &'a [Account],
    chosen: &'a str,
    today: &'a str,
    now: i64,
    tick: u64,
}

fn face(v: &View) -> (Value, Mood) {
    let (all, now) = (v.all, v.now);
    let chosen = v.accounts.iter().find(|a| a.id == v.chosen);
    let (mood, news) = mood(all, &v.asks.open, now);
    let hot = v.accounts.iter().any(|a| a.fullest() >= HOT);
    // Five hours first, then the week.
    let limits = || chosen.map_or(String::new(), |a| a.limits.iter().map(|l| format!("{} {:.0}%", l.short, l.used)).collect::<Vec<_>>().join(" · "));
    let picture = clawd(mood, hot, v.tick);

    let (done, worked) = all.iter().filter(|s| s.day == v.today).fold((0, 0), |n, s| (n.0 + s.done, n.1 + s.worked));
    let day = if done == 0 { "сегодня задач ещё не было".into() } else { format!("сегодня задач: {done}, в работе {}", span(worked)) };
    let title = match mood {
        Mood::Waiting => "Нужен ты",
        Mood::Happy => "Готово!",
        Mood::Sad => "Что-то сломалось",
        Mood::Oops => "Ой",
        _ if hot => "Лимит почти всё",
        Mood::Run | Mood::Type | Mood::Read | Mood::Web | Mood::Help => "В деле",
        Mood::Idle => "На связи",
        Mood::Yawn => "Скучает",
        Mood::Asleep => "Спит",
    };

    let who = |s: &Session| v.accounts.iter().find(|a| a.id == s.account).map_or("Claude", |a| &a.name).to_string();
    let mut rows: Vec<Value> = vec![];
    for a in &v.asks.open {
        let from = all.iter().find(|s| s.id == a.session).map_or("Claude".into(), |s| format!("{} · {}", s.title(), who(s)));
        rows.push(v.asks.row(a, &from));
    }
    for l in chosen.iter().flat_map(|a| &a.limits) {
        let sub = if l.resets_at > now { format!("сброс через {}", span(l.resets_at - now)) } else { "уже сброшен".into() };
        rows.push(json!({ "title": format!("{} · {:.0}%", capital(l.name), l.used), "sub": sub, "chart": [l.used / 100.0] }));
    }
    let crowded = crowded(all, now);
    let mut group = |name: &str, of: &mut dyn Iterator<Item = &Session>| {
        let mut first = true;
        for s in of {
            if std::mem::take(&mut first) {
                rows.push(json!({ "title": name, "caption": true }));
            }
            let time = span(now - s.since);
            let state = s.state(now);
            let (mark, what) = match state {
                State::Waiting => ("#f0a040", format!("ждёт {time}{}", after(": ", &s.message))),
                State::Failed => ("#f0506e", format!("сбой{}", after(": ", &s.message))),
                State::Working => ("#3fb96a", format!("{time}{}", after(" · ", &s.doing))),
                State::Idle => ("#8a8a8a", "свободен".into()),
                State::Closed => ("", format!("закрыта {time} назад")),
            };
            let place = if s.name.is_empty() { who(s) } else { format!("{} · {}", s.folder(), who(s)) };
            let mut more = vec![];
            if state != State::Closed && crowded.contains(s.repo.as_str()) {
                more.push("в этой папке не одна сессия".to_string());
            }
            if state != State::Closed && s.context >= FULL {
                more.push(format!("контекст заполнен на {}%, скоро сожмётся", s.context));
            }
            let full = if state != State::Closed && (1..FULL).contains(&s.context) { format!(" · контекст {}%", s.context) } else { String::new() };
            let mut row = json!({ "title": s.title(), "sub": format!("{what} · {place}{full}"), "mark": mark, "id": format!("open:{}", s.id) });
            if !more.is_empty() {
                row["text"] = json!(more.join(" · "));
            }
            rows.push(row);
        }
    };
    group("Задачи", &mut all.iter().filter(|s| s.state(now) != State::Closed));
    group("Недавние", &mut all.iter().filter(|s| s.state(now) == State::Closed).take(CLOSED));

    let tab = |a: &Account| json!({ "text": a.name, "id": format!("account:{}", a.id), "on": a.id == v.chosen });
    let face = json!({
        "sprite": picture,
        "text": news.map_or_else(limits, |n| short(&n, 34)),
        "head": { "sprite": picture, "title": title, "sub": day },
        "tabs": if v.accounts.len() > 1 { v.accounts.iter().map(tab).collect() } else { vec![] },
        "button": { "text": format!("Новая сессия, {}", chosen.map_or("Claude", |a| &a.name)), "id": "new" },
        "panel": rows,
    });
    (face, mood)
}
fn short(s: &str, most: usize) -> String {
    if s.chars().count() <= most {
        s.into()
    } else {
        s.chars().take(most - 1).collect::<String>().trim_end().to_string() + "…"
    }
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
    if std::env::args().nth(1).is_some_and(|a| a == "--pictures") {
        let all: Vec<Value> = Mood::ALL.iter().map(|m| json!({ "mood": format!("{m:?}"), "frames": (0..8).map(|t| clawd(*m, false, t)).collect::<Vec<_>>() })).collect();
        return println!("{}", json!(all));
    }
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
    let mut asks = Asks::default();
    let mut read = None::<Instant>;
    let mut all = vec![];
    let mut chosen = std::fs::read_to_string(CHOSEN).unwrap_or_default();
    for tick in 0u64.. {
        let now = now();
        if read.is_none_or(|t| t.elapsed() > Duration::from_millis(450)) {
            read = Some(Instant::now());
            all = sessions(dir, now);
            asks.read();
        }
        if tick.is_multiple_of(10) {
            known = accounts(smooth, now);
        }
        if !known.iter().any(|a| a.id == chosen) {
            chosen = known.first().map_or("claude".into(), |a| a.id.clone());
        }
        let (said, mood) = face(&View { all: &all, asks: &asks, accounts: &known, chosen: &chosen, today: &today(), now, tick });
        voice.say(&said);
        match clicks.recv_timeout(Duration::from_millis(mood.pace())) {
            Ok(w) => match w.split_once(':') {
                Some(("account", a)) => {
                    chosen = a.into();
                    let _ = std::fs::write(CHOSEN, a);
                }
                Some(("ask", rest)) => {
                    if let Some((id, what)) = rest.split_once(':') {
                        asks.click(id, what);
                    }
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
    fn account(id: &str, five: f64, week: f64) -> Account {
        let l = |name, short, used| Limit { name, short, used, resets_at: 200_000 };
        Account { id: id.into(), name: id.into(), limits: vec![l("5 часов", "5ч", five), l("неделя", "нед", week)] }
    }
    fn show(all: &[Session], asks: &Asks, accounts: &[Account], now: i64) -> Value {
        face(&View { all, asks, accounts, chosen: "claude", today: "d", now, tick: 0 }).0
    }
    fn ask(tool: &str, input: Value) -> Ask {
        Ask { id: "a".into(), session: "waiting".into(), tool: tool.into(), input, at: 0 }
    }
    #[test]
    fn a_session_that_went_silent_is_not_working() {
        assert_eq!(s("working", 0, 0).state(SILENT - 1), State::Working);
        assert_eq!(s("working", 0, 0).state(SILENT), State::Idle);
        assert_eq!(s("waiting", 0, 0).state(SILENT * 2), State::Waiting);
        assert_eq!(s("failed", 0, 0).state(NEWS), State::Idle);
    }
    #[test]
    fn limits_that_are_over_start_at_zero() {
        let json = r#"{"rate_limits":{"five_hour":{"used_percentage":13,"resets_at":900},"seven_day":{"used_percentage":66.4,"resets_at":200000}},"sessions":{}}"#;
        assert_eq!(limits(json, 1000).iter().map(|l| l.used).collect::<Vec<_>>(), [0.0, 66.4]);
        assert_eq!((limits("nope", 0), limits("{}", 0)), (vec![], vec![]));
    }
    #[test]
    fn the_bar_has_the_limits_until_there_is_news() {
        let (none, two) = (Asks::default(), [account("claude", 25.0, 66.4), account("claude-2", 1.0, 2.0)]);
        assert_eq!(show(&[s("working", 990, 990)], &none, &two, 1000)["text"], "5ч 25% · нед 66%");
        let mut done = s("idle", 995, 995);
        (done.began, done.ended) = (900, 995);
        assert_eq!(show(&[done.clone()], &none, &two, 1000)["text"], "Готово: idle");
        assert_eq!(show(&[done.clone()], &none, &two, 1000 + NEWS)["text"], "5ч 25% · нед 66%");
        done.began = 994;
        assert_eq!(mood(&[done], &[], 1000), (Mood::Happy, None));
        assert_eq!(show(&[s("waiting", 0, 0), s("working", 990, 990)], &none, &two, 1000)["text"], "Ждёт тебя: waiting");
        assert_eq!(short("абвгд", 4), "абв…");
    }
    #[test]
    fn it_does_what_the_session_does() {
        let mut w = s("working", 990, 990);
        for (kind, m) in [("type", Mood::Type), ("read", Mood::Read), ("web", Mood::Web), ("help", Mood::Help), ("", Mood::Run)] {
            w.kind = kind.into();
            assert_eq!(mood(&[w.clone()], &[], 1000).0, m);
        }
        w.oops = 999;
        assert_eq!(mood(&[w], &[], 1000).0, Mood::Oops);
        assert_eq!(mood(&[s("idle", 0, 0)], &[], BORED).0, Mood::Yawn);
        assert_eq!(mood(&[s("idle", 0, 0)], &[], TIRED).0, Mood::Asleep);
        assert_eq!(mood(&[], &[], 0).0, Mood::Asleep);
    }
    #[test]
    fn two_in_one_repository_are_told() {
        let (mut a, mut b, mut c) = (s("working", 990, 990), s("idle", 900, 900), s("closed", 900, 900));
        (a.repo, b.repo, c.repo, a.context) = ("/r".into(), "/r".into(), "/q".into(), 80);
        assert_eq!(crowded(&[a.clone(), b.clone(), c], 1000), HashSet::from(["/r"]));
        let f = show(&[a, b.clone()], &Asks::default(), &[], 1000);
        assert_eq!(f["panel"][1]["text"], "в этой папке не одна сессия · контекст заполнен на 80%, скоро сожмётся");
        assert!(show(&[b], &Asks::default(), &[], 1000)["panel"][1].get("text").is_none());
    }
    #[test]
    fn only_what_is_seen_whole_can_be_allowed() {
        let allowed = |a: &Ask| Asks::default().row(a, "").to_string().contains(":allow");
        assert!(allowed(&ask("Bash", json!({ "command": "ls\n-la" }))));
        assert!(allowed(&ask("mcp__x__y", json!({ "a": 1 }))));
        for bad in ["x".repeat(1501), "ls \u{202e}fr- mr".into(), "ls\u{200b}".into(), "a\rb".into(), " ".into()] {
            assert!(!allowed(&ask("Bash", json!({ "command": bad }))), "{bad:?}");
        }
        assert!(!allowed(&ask("ExitPlanMode", json!({ "plan": "p" }))));
    }
    #[test]
    fn questions_come_one_by_one() {
        let q = |t: &str| json!({ "question": t, "options": [{ "label": "да", "description": "x" }, { "label": "нет" }], "multiSelect": false });
        let a = ask("AskUserQuestion", json!({ "questions": [q("первый?"), q("второй?")] }));
        let mut all = Asks { open: vec![a.clone()], ..Default::default() };
        assert_eq!(all.row(&a, "")["buttons"][1]["id"], "ask:a:0.1");
        // Too soon after it has appeared.
        all.first.insert("a".into(), Instant::now());
        all.click("a", "0.1");
        assert_eq!(all.next(&a).unwrap().0, 0);
        all.first.insert("a".into(), Instant::now() - CALM);
        all.click("a", "0.1");
        assert_eq!((all.next(&a).unwrap().0, &all.answers["a"]["первый?"]), (1, &json!("нет")));
        let many = ask("AskUserQuestion", json!({ "questions": [{ "question": "?", "options": [{ "label": "a" }], "multiSelect": true }] }));
        assert!(many.questions().is_none());
    }
}
