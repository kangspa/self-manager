//! A question that only asks for the user's plans ("오늘 할 일 뭐야?", "내일 뭐
//! 있어?", "이번 주 일정 정리해줘", "할 일 뭐 있어?"): the app writes the list
//! itself. There is nothing to choose or to reckon, and a small model leaves
//! whole kinds of record out: on the 2B model the to-dos were missing from 6 of
//! 8 answers to "오늘 할 일 뭐야?" and from all 12 with no day named, and a
//! stricter wording made it invent times instead.
//! Used by: `answer_with`, before the record search.

use super::recall::{rows_in, soonest_first, tasks_done_in, Domain};
use super::*;

/// Rows listed of each kind; the rest are counted.
const SHOWN: usize = 30;

/// To-dos named in a line under a list for today (`also_open`).
const ALSO_NAMED: usize = 5;

/// Days ahead for "일정 알려줘", which names none.
const AHEAD_DAYS: i64 = 30;

/// An answer shorter than this holds no list of things to do
/// (`may_hold_tasks`).
const SHORT_ANSWER: usize = 120;

/// Words for a kind of plan that the record search keeps as words to look for.
const KINDS: &[&str] = &["일정", "스케줄", "약속"];

/// Which kind the question names: it is listed first, and said to be missing
/// when there is none.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Todos,
    Events,
    /// "내일 뭐 있어?", "할 일이랑 일정 알려줘".
    Any,
}

/// What a message asks to have listed (`asked`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Asked {
    kind: Kind,
    /// It names its days.
    day: bool,
    /// Only the kind is said ("할 일은?"): a follow-up, after a question on
    /// some days.
    brief: bool,
    /// Only the to-dos done ("끝낸 할 일"), or only those not done ("남은 할
    /// 일"). None: both, on a named day.
    done: Option<bool>,
}

/// None when `text` says anything more ("몇 시에", "제일 급한", "오후", "어제"):
/// the whole message must match, because such a word asks for less than the
/// list and the model reads it.
fn asked(text: &str) -> Option<Asked> {
    let t: String = routing_text(text)
        .chars()
        .filter(|c| !c.is_whitespace() && !"?？.!~…,^;ㅋㅎㅠㅜ".contains(*c))
        .collect();
    let plain = crate::literal_regex(concat!(
        "^(그럼|그러면|혹시)?(?P<me>나|난|내가|제가)?",
        "(?P<day>오늘|내일|모레|글피|이번한?(주|달)|다음(주|달)|((이번|다음)주?)?(주말|[월화수목금토일]요일)|([0-9]{1,2}월)?[0-9]{1,2}일)?",
        "(하루)?(은|는|엔|에|에는|의)?(내가|제가|내|나의|제)?",
        "(",
        // "뭐 있어?", "뭐 해야 돼?": of a named day only.
        "(?P<whats>(뭐|뭔가|무슨일|뭔일)(가|이|라도)?(있|없)(어|나|냐|니|지|죠|어요|나요))",
        "|(?P<must>(뭐|뭘|뭐를|무엇을)해야(돼|되|해|하)(지|나|냐|니|죠|요|나요)?)",
        "|(?P<open>아직|(아직)?(안|못)(끝낸|한)|미완료된?|남은|(끝내|끝나)지않은)?(?P<done>끝낸|끝난|완료한|완료된)?",
        "(?P<noun>해야(할|될|하는|되는)(일|거|것)|할일|할거|할것|일정|스케줄|약속)",
        "((이랑|랑|하고|과|와)(?P<more>할일|일정|스케줄|약속))?(들)?(은|는|이|가|을|를|도|좀)?",
        "(?P<verb>(뭐|뭐가|뭔가|뭐뭐|무엇|어떤게|어떻게)(야|여|예요|에요|이야|임|지|이지|니|이니|냐|돼|되|되지|되나|되나요|돼요|더라|(있|없)(어|나|냐|니|지|죠|어요|나요))",
        "|(있|없)(어|나|냐|니|지|죠|어요|나요)",
        "|(다|모두|전부|좀)*(알려|보여|말해|불러|정리해?)(줘|줘요|주세요|줄래|봐)?)?",
        ")$",
    ));
    let found = plain.captures(&t)?;
    let said = |name: &str| found.name(name).map_or("", |m| m.as_str());
    let has = |name: &str| !said(name).is_empty();
    let day = has("day");
    let (noun, more, verb) = (said("noun"), said("more"), said("verb"));
    // "뭐 있어?" of no day may be about the talk. "할 거" is also what one says
    // of oneself ("내일 할 거", "할 거 있어").
    let bare = has("whats") || has("must");
    let loose = noun.starts_with("할거") || noun.starts_with("할것");
    if (bare && !day) || (loose && !(day && has("verb"))) {
        return None;
    }
    // "나 내일 약속 있어", "할 일 없어": told, not asked.
    let told = verb.starts_with(['있', '없']) && !text.contains(['?', '？']);
    if told && (has("me") || !day) {
        return None;
    }
    let todo = |w: &str| w.starts_with('할') || w.starts_with("해야");
    let kind = if has("whats") || (!more.is_empty() && todo(noun) != todo(more)) {
        Kind::Any
    } else if has("must") || todo(noun) {
        Kind::Todos
    } else {
        Kind::Events
    };
    let done = match (has("open"), has("done")) {
        (true, true) => return None,
        (true, _) => Some(false),
        (_, true) => Some(true),
        _ => None,
    };
    // "남은 일정": what is still to come, by the clock.
    if (done.is_some() && kind != Kind::Todos) || (!day && kind == Kind::Any) {
        return None;
    }
    Some(Asked {
        kind,
        day,
        brief: !bare && !has("verb"),
        done,
    })
}

/// Whether `text` asks for a list of plans and nothing else.
/// Used by: ask.rs (`record_score`), recall.rs (`ask_routed`), web_plan.rs.
pub(super) fn asks_list(text: &str) -> bool {
    asked(text).is_some()
}

/// Whether `text` may ask for the things to do in the notes just shown:
/// "할 일은?", "해야 할 일 알려줘" after "오늘 회의 내용 정리해줘". "할 일 뭐
/// 있어?" is a question of its own.
/// Used by: recall.rs (`ask_routed`).
pub(super) fn asks_of_notes(text: &str) -> bool {
    asked(text)
        .is_some_and(|q| q.kind == Kind::Todos && !q.day && (q.brief || text.contains("해야")))
}

/// Whether the answer before (to `question`, from no records) may hold things
/// to do itself, so that a question with no day may be about them ("이사 준비
/// 뭐부터 해?" -> "해야 할 일 알려줘"): not a greeting, not the weather.
/// Used by: `answer_with`.
pub(super) fn may_hold_tasks(question: &str, answer: &str) -> bool {
    answer.chars().count() >= SHORT_ANSWER && !about_weather(question)
}

/// A list written by the app.
#[derive(Debug, PartialEq)]
pub(super) struct Listed {
    pub(super) answer: String,
    /// How many rows it is about.
    pub(super) rows: usize,
    /// What was read: the days listed, none for the whole checklist.
    pub(super) ask: RecordAsk,
}

/// The answer to `text` when all it asks for is a list of plans. None for any
/// other question, and when the asked days hold nothing (the record search
/// then looks further and the model says what it found). `talk`: the answer
/// before may hold things to do itself (`may_hold_tasks`).
pub(super) fn list(
    c: &Connection,
    text: &str,
    ask: &RecordAsk,
    talk: bool,
) -> Result<Option<Listed>> {
    let (Some(mut q), Some(today)) = (asked(text), ask.today) else {
        return Ok(None);
    };
    if ask.domain != Some(Domain::Plan) || ask.exact.is_some() || ask.table.is_some() {
        return Ok(None);
    }
    let mut ask = ask.clone();
    // A word lent by the question before ("치과") asks for less than a list.
    let said = routing_text(text);
    let own = |w: &str| KINDS.contains(&w) || said.contains(w);
    if !ask.query.split_whitespace().all(own) {
        return Ok(None);
    }
    if q.day {
        // The dates must have been read, and from this message.
        if ask.days.is_empty() || ask.carried {
            return Ok(None);
        }
    } else if talk {
        return Ok(None);
    } else if q.brief && ask.carried {
        // "할 일은?" after "이번 주 일정": of those days, unless they are over.
        if ask.days.iter().all(|d| d.1 < today) {
            return Ok(None);
        }
        q.day = true;
    }
    if q.kind == Kind::Todos && (q.done.is_some() || !q.day) {
        return todos(c, ask, q, today);
    }
    let order: &[&str] = match q.kind {
        Kind::Todos => &["tasks", "events", "work", "bookings"],
        _ if q.day => &["events", "work", "bookings", "tasks"],
        _ => {
            let to = today + chrono::Duration::days(AHEAD_DAYS);
            ask.days = vec![(today, to)];
            ask.from = Some(today);
            ask.to = Some(to);
            &["events", "work", "bookings"]
        }
    };
    let one_day = one_day(&ask);
    let mut counts: Vec<String> = Vec::new();
    let mut parts: Vec<String> = Vec::new();
    let mut named = false;
    let mut all = 0;
    for src in order.iter().filter_map(|k| source(k)) {
        let mut rows = rows_in(c, src, &ask, recall::DIGEST_CAP)?;
        match src.key {
            "events" => rows.retain(|r| lies_in(r, &ask.days)),
            // Its log entries are what was done, its phases hold the rest.
            "work" => rows.retain(|r| s(r, "kind") == "schedule"),
            // One with no due date is on no day (`also_open`).
            "tasks" => rows.retain(|r| !s(r, "due_at").is_empty()),
            _ => {}
        }
        if rows.is_empty() {
            continue;
        }
        named |= (src.key == "tasks") == (q.kind == Kind::Todos);
        all += rows.len();
        let count = format!("{} {}건", names(src.key).0, rows.len());
        parts.push(format!(
            "**{count}**\n{}",
            lines(src.key, rows, today, one_day)
        ));
        counts.push(count);
    }
    let (also, more) = match q.kind {
        Kind::Todos => also_open(c, &ask, today)?,
        _ => (String::new(), 0),
    };
    if parts.is_empty() && more == 0 {
        return Ok(None);
    }
    let mut answer = format!("{}에는", when(&ask, today));
    if !named && q.kind != Kind::Any {
        let missing = if q.kind == Kind::Todos {
            "할 일"
        } else {
            "일정"
        };
        answer += &format!(" 등록된 {missing}이 없습니다.");
    }
    if !parts.is_empty() {
        answer += &format!(
            " {}이 있습니다.\n\n{}",
            counts.join(", "),
            parts.join("\n\n")
        );
    }
    Ok(Some(Listed {
        answer: answer + &also,
        rows: all + more,
        ask,
    }))
}

/// To-dos alone: those not done (all of them when no day is named), or those
/// done, latest first.
fn todos(
    c: &Connection,
    mut ask: RecordAsk,
    q: Asked,
    today: chrono::NaiveDate,
) -> Result<Option<Listed>> {
    let Some(src) = source("tasks") else {
        return Ok(None);
    };
    let done = q.done == Some(true);
    if !q.day {
        ask.days.clear();
        ask.from = None;
        ask.to = None;
    }
    let mut rows = if q.day && done {
        tasks_done_in(c, &ask)?
    } else {
        rows_in(c, src, &ask, recall::DIGEST_CAP)?
    };
    rows.retain(|r| s(r, "done_at").is_empty() != done);
    let (mut also, mut more) = (String::new(), 0);
    if done {
        let at = |r: &Value| (s(r, "done_on"), r["done_at"].as_i64().unwrap_or(0));
        rows.sort_by_key(|r| std::cmp::Reverse(at(r)));
    } else if q.day {
        rows.retain(|r| !s(r, "due_at").is_empty());
        (also, more) = also_open(c, &ask, today)?;
    }
    let n = rows.len();
    let of = when(&ask, today);
    let head = match (q.day, done, n) {
        // The whole checklist was read: nothing further to search.
        (false, false, 0) => "끝내지 않은 할 일이 없습니다.".to_string(),
        (true, false, 0) if more > 0 => format!("{of}에는 끝내지 않은 할 일이 없습니다."),
        (_, _, 0) => return Ok(None),
        (false, false, _) => format!("끝내지 않은 할 일은 {n}건입니다."),
        (true, false, _) => format!("{of}의 할 일 가운데 끝내지 않은 것은 {n}건입니다."),
        (false, true, _) => format!("끝낸 할 일은 {n}건입니다. 최근에 끝낸 것부터 적습니다."),
        (true, true, _) => format!("{of}에 끝낸 할 일은 {n}건입니다."),
    };
    let list = lines("tasks", rows, today, one_day(&ask));
    let answer = format!("{head}\n\n{list}");
    Ok(Some(Listed {
        answer: format!("{}{also}", answer.trim_end()),
        rows: n + more,
        ask,
    }))
}

/// Under a list for days that hold today: the open to-dos on none of those
/// days that are still to be done, due before them or with no due date. The
/// lines, and how many to-dos they are about.
fn also_open(c: &Connection, ask: &RecordAsk, today: chrono::NaiveDate) -> Result<(String, usize)> {
    let now = ask.days.iter().any(|d| d.0 <= today && today <= d.1);
    let Some(src) = source("tasks").filter(|_| now) else {
        return Ok((String::new(), 0));
    };
    let from = ask.days.iter().map(|d| d.0).min().unwrap_or(today);
    let from = from.format("%Y-%m-%d").to_string();
    let mut whole = ask.clone();
    whole.days.clear();
    let mut rows = rows_in(c, src, &whole, recall::DIGEST_CAP)?;
    rows.retain(|r| s(r, "done_at").is_empty() && s(r, "due_at") < from);
    let n = rows.len();
    let (undated, late): (Vec<Value>, Vec<Value>) = soonest_first("tasks", rows, Some(today))
        .into_iter()
        .partition(|r| s(r, "due_at").is_empty());
    let mut out = String::new();
    for (what, rows) in [("그 전에 기한이 지난", late), ("기한이 없는", undated)] {
        if rows.is_empty() {
            continue;
        }
        let named = rows.iter().take(ALSO_NAMED).map(|r| words(r, "title"));
        out += &format!(
            "\n\n{what} 할 일도 {}건 있습니다: {}",
            rows.len(),
            named.collect::<Vec<_>>().join(", ")
        );
        if rows.len() > ALSO_NAMED {
            out += &format!(" 외 {}건", rows.len() - ALSO_NAMED);
        }
    }
    Ok((out, n))
}

/// What a kind of row is called, and the screen that shows it.
fn names(key: &str) -> (&'static str, &'static str) {
    match key {
        "tasks" => ("할 일", "체크리스트"),
        "events" => ("일정", "일정"),
        "work" => ("업무 일정", "업무"),
        _ => ("타임테이블", "타임테이블"),
    }
}

/// Whether the asked days are one day.
fn one_day(ask: &RecordAsk) -> bool {
    matches!(ask.days[..], [(from, to)] if from == to)
}

/// The asked days as the answer names them: "오늘 2026-12-31 (목)",
/// "2026-12-28 (월) ~ 2027-01-03 (일)".
fn when(ask: &RecordAsk, today: chrono::NaiveDate) -> String {
    let day = |d: chrono::NaiveDate| with_weekday(&d.format("%Y-%m-%d").to_string());
    let spans: Vec<String> = ask
        .days
        .iter()
        .map(|&(from, to)| {
            if from != to {
                return format!("{} ~ {}", day(from), day(to));
            }
            let name = match (from - today).num_days() {
                0 => "오늘 ",
                1 => "내일 ",
                _ => "",
            };
            format!("{name}{}", day(from))
        })
        .collect();
    spans.join(", ")
}

/// Whether an event is on one of `days`. One that ends at midnight was over
/// the day before, as the calendar screen shows it.
fn lies_in(r: &Value, days: &[Days]) -> bool {
    let day = |v: &str| chrono::NaiveDate::parse_from_str(v.get(..10)?, "%Y-%m-%d").ok();
    let (start, end) = (s(r, "start_at"), s(r, "end_at"));
    let Some(from) = day(&start) else {
        return true;
    };
    let mut to = day(&end).unwrap_or(from).max(from);
    if to > from && end.get(11..16) == Some("00:00") {
        to = to.pred_opt().unwrap_or(to);
    }
    days.iter().any(|(f, t)| from <= *t && to >= *f)
}

/// The first `SHOWN` of `rows` as a list, and how many more there are. When
/// they are too many, those still to come are the ones shown.
fn lines(key: &str, rows: Vec<Value>, today: chrono::NaiveDate, one_day: bool) -> String {
    let more = rows.len().saturating_sub(SHOWN);
    // Done ones alone come sorted already (`todos`).
    let mut rows = if key == "tasks" && rows.iter().all(|r| !s(r, "done_at").is_empty()) {
        rows
    } else {
        soonest_first(key, rows, Some(today))
    };
    rows.truncate(SHOWN);
    if key != "tasks" {
        rows.sort_by_key(|r| (s(r, "d"), s(r, "start_at"), s(r, "start_time")));
    }
    let mut out: Vec<String> = rows.iter().map(|r| line(key, r, today, one_day)).collect();
    if more > 0 {
        out.push(format!("- 외 {more}건은 {} 화면에 있습니다.", names(key).1));
    }
    out.join("\n")
}

/// A field of a row on one line, not too long.
fn words(r: &Value, k: &str) -> String {
    let text = s(r, k).split_whitespace().collect::<Vec<_>>().join(" ");
    if text.is_empty() && k == "title" {
        return "(제목 없음)".to_string();
    }
    clip(&text, 200)
}

/// "2026-12-31..." as "12/31 (목)", the way the screens write a day; with its
/// year ("2025/12/20 (토)") when it is half a year away or more.
fn short_day(v: &str, today: chrono::NaiveDate) -> String {
    use chrono::Datelike;
    let day = v.get(..10).unwrap_or(v);
    let full = with_weekday(day);
    let Ok(d) = chrono::NaiveDate::parse_from_str(day, "%Y-%m-%d") else {
        return full;
    };
    let year = if (d - today).num_days().abs() > 180 {
        format!("{}/", d.year())
    } else {
        String::new()
    };
    let weekday = full.get(10..).unwrap_or("");
    format!("{year}{}/{}{weekday}", d.month(), d.day())
}

/// One row of the list. `one_day`: the day is said above, so only what lies
/// on another one names it.
fn line(key: &str, r: &Value, today: chrono::NaiveDate, one_day: bool) -> String {
    let time = |v: &str| v.get(11..16).map(str::to_string);
    let short_day = |v: &str| short_day(v, today);
    let d = s(r, "d");
    match key {
        "tasks" => {
            let title = words(r, "title");
            let due = s(r, "due_at");
            if !s(r, "done_at").is_empty() {
                let on = s(r, "done_on");
                let on = if one_day || on.is_empty() {
                    String::new()
                } else {
                    format!("{} ", short_day(&on))
                };
                return format!("- {title} · {on}완료");
            }
            if due.is_empty() {
                return format!("- {title}");
            }
            let at = time(&due).unwrap_or_default();
            let on = if one_day && !at.is_empty() {
                String::new()
            } else {
                short_day(&due)
            };
            let late = due.get(..10) < Some(today.format("%Y-%m-%d").to_string().as_str());
            let late = if late { " 지남" } else { "" };
            format!("- {title} · 마감 {}{late}", format!("{on} {at}").trim())
        }
        "events" => {
            let (start, end) = (s(r, "start_at"), s(r, "end_at"));
            let last = end.get(..10).unwrap_or(&d);
            let all_day = r["all_day"].as_i64() == Some(1);
            let at = |v: &str| if all_day { None } else { time(v) };
            let mut span = Vec::new();
            if last != d {
                // Over several days: both ends in full.
                let point = |v: &str| {
                    format!("{} {}", short_day(v), at(v).unwrap_or_default())
                        .trim()
                        .to_string()
                };
                span.push(format!("{} ~ {}", point(&start), point(&end)));
            } else {
                if !one_day {
                    span.push(short_day(&d));
                }
                span.push(match (at(&start), at(&end)) {
                    (Some(a), Some(b)) if a != b => format!("{a} ~ {b}"),
                    (Some(a), _) => a,
                    _ => "종일".to_string(),
                });
            }
            let place = words(r, "location");
            let place = if place.is_empty() {
                place
            } else {
                format!(" · {place}")
            };
            format!("- {} {}{place}", span.join(" "), words(r, "title"))
        }
        "work" => {
            let end = Some(s(r, "end_date")).filter(|e| !e.is_empty() && *e != d);
            let on = match end {
                Some(end) => format!("{} ~ {} ", short_day(&d), short_day(&end)),
                None if one_day => String::new(),
                None => format!("{} ", short_day(&d)),
            };
            let status = words(r, "status");
            let status = if status.is_empty() {
                status
            } else {
                format!(" · {status}")
            };
            format!("- {on}{}{status}", words(r, "title"))
        }
        _ => {
            let on = if one_day {
                String::new()
            } else {
                format!("{} ", short_day(&d))
            };
            let (from, to) = (s(r, "start_time"), s(r, "end_time"));
            let line = format!("- {on}{from} ~ {to} {}", words(r, "memo"));
            line.trim_end().to_string()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn day(s: &str) -> chrono::NaiveDate {
        chrono::NaiveDate::parse_from_str(s, "%Y-%m-%d").unwrap()
    }

    fn db() -> Connection {
        let c = crate::db::open_conn(std::path::Path::new(":memory:")).unwrap();
        c.execute_batch(
            "INSERT INTO tasks(id,title,due_at,done_at) VALUES
               (1,'세금 신고서 내기','2026-12-31T09:00',NULL),
               (2,'택배 반품하기','2026-12-31',NULL),
               (3,'화분 물 주기','2026-12-31T08:00','2026-12-30T21:00'),
               (4,'형광등 갈기','2027-01-01T09:00',NULL),
               (5,'여권 갱신','2026-12-20',NULL),
               (6,'베란다 정리',NULL,NULL);
             INSERT INTO work_logs(id,date,end_date,kind,status,title) VALUES
               (1,'2027-01-01','2027-01-02','schedule','예정','고객사 방문'),
               (2,'2026-12-31',NULL,'log',NULL,'보고서 작성');
             INSERT INTO events(id,title,start_at,end_at,all_day,location) VALUES
               (1,'팀 저녁 식사','2026-12-31T18:00','2026-12-31T20:00',0,'합정'),
               (2,'치과 검진','2026-12-31T13:00','2026-12-31T14:00',0,NULL),
               (3,'야간 점검','2026-12-30T22:00','2026-12-31T00:00',0,NULL),
               (4,'겨울 여행','2026-12-30','2027-01-02',1,NULL),
               (5,'엄마 생신 모임','2027-01-01','2027-01-01',1,NULL);
             INSERT INTO bookings(id,date,start_time,end_time,memo) VALUES
               (1,'2026-12-31','15:00','16:00','스터디룸'),
               (2,'2026-12-31','09:00','10:00','헬스장 PT');",
        )
        .unwrap();
        c
    }

    fn after(c: &Connection, before: &str, q: &str, talk: bool) -> Option<String> {
        let today = day("2026-12-31");
        let before = recall::ask_with(before, today, None);
        let prior = before.and_then(|a| recall::prior_of(&recall::ask_json(&a)));
        let ask = recall::ask_with(q, today, prior.as_ref())?;
        list(c, q, &ask, talk).unwrap().map(|l| l.answer)
    }

    fn answer(c: &Connection, q: &str) -> Option<String> {
        after(c, "", q, false)
    }

    #[test]
    fn a_day_is_listed_whole_with_the_asked_kind_first() {
        let c = db();
        assert_eq!(
            answer(&c, "오늘 할 일 뭐야?").unwrap(),
            "오늘 2026-12-31 (목)에는 할 일 3건, 일정 3건, 타임테이블 2건이 있습니다.\n\n\
             **할 일 3건**\n\
             - 택배 반품하기 · 마감 12/31 (목)\n\
             - 세금 신고서 내기 · 마감 09:00\n\
             - 화분 물 주기 · 완료\n\n\
             **일정 3건**\n\
             - 12/30 (수) ~ 1/2 (토) 겨울 여행\n\
             - 13:00 ~ 14:00 치과 검진\n\
             - 18:00 ~ 20:00 팀 저녁 식사 · 합정\n\n\
             **타임테이블 2건**\n\
             - 09:00 ~ 10:00 헬스장 PT\n\
             - 15:00 ~ 16:00 스터디룸\n\n\
             그 전에 기한이 지난 할 일도 1건 있습니다: 여권 갱신\n\n\
             기한이 없는 할 일도 1건 있습니다: 베란다 정리"
        );
        assert_eq!(
            answer(&c, "내일 뭐 있어?").unwrap(),
            "내일 2027-01-01 (금)에는 일정 2건, 업무 일정 1건, 할 일 1건이 있습니다.\n\n\
             **일정 2건**\n\
             - 12/30 (수) ~ 1/2 (토) 겨울 여행\n\
             - 종일 엄마 생신 모임\n\n\
             **업무 일정 1건**\n\
             - 1/1 (금) ~ 1/2 (토) 고객사 방문 · 예정\n\n\
             **할 일 1건**\n\
             - 형광등 갈기 · 마감 09:00"
        );
    }

    #[test]
    fn a_week_names_each_day() {
        for q in ["이번 주 일정 정리해줘", "이번 한 주 일정 알려줘"] {
            let a = answer(&db(), q).unwrap();
            assert!(
                a.starts_with("2026-12-28 (월) ~ 2027-01-03 (일)에는 일정 5건, 업무 일정 1건, 타임테이블 2건, 할 일 4건이 있습니다."),
                "{a}"
            );
            for l in [
                "- 12/30 (수) 22:00 ~ 12/31 (목) 00:00 야간 점검",
                "- 12/31 (목) 13:00 ~ 14:00 치과 검진",
                "- 1/1 (금) 종일 엄마 생신 모임",
                "- 12/31 (목) 09:00 ~ 10:00 헬스장 PT",
                "- 형광등 갈기 · 마감 1/1 (금) 09:00",
            ] {
                assert!(a.lines().any(|x| x == l), "{l}\n{a}");
            }
        }
    }

    #[test]
    fn a_kind_with_nothing_is_said_to_have_nothing() {
        let c = db();
        // Nothing of that day, but some still to be done.
        c.execute_batch(
            "DELETE FROM events; DELETE FROM bookings; DELETE FROM work_logs;
             DELETE FROM tasks WHERE due_at LIKE '2026-12-31%';",
        )
        .unwrap();
        let also = "\n\n그 전에 기한이 지난 할 일도 1건 있습니다: 여권 갱신\n\n\
             기한이 없는 할 일도 1건 있습니다: 베란다 정리";
        assert_eq!(
            answer(&c, "오늘 할 일 뭐야?").unwrap(),
            format!("오늘 2026-12-31 (목)에는 등록된 할 일이 없습니다.{also}")
        );
        assert_eq!(
            answer(&c, "오늘 남은 할 일 뭐야?").unwrap(),
            format!("오늘 2026-12-31 (목)에는 끝내지 않은 할 일이 없습니다.{also}")
        );
        let c = db();
        c.execute("DELETE FROM tasks", []).unwrap();
        let a = answer(&c, "오늘 할 일 있어?").unwrap();
        assert!(
            a.starts_with("오늘 2026-12-31 (목)에는 등록된 할 일이 없습니다. 일정 3건, 타임테이블 2건이 있습니다."),
            "{a}"
        );
        assert_eq!(
            answer(&c, "할 일 뭐 있어?").unwrap(),
            "끝내지 않은 할 일이 없습니다."
        );
        // The days hold nothing: the search looks further (a memo).
        c.execute_batch("DELETE FROM events; DELETE FROM bookings; DELETE FROM work_logs;")
            .unwrap();
        assert_eq!(answer(&c, "오늘 할 일 있어?"), None);
        assert_eq!(answer(&c, "일정 알려줘"), None);
    }

    #[test]
    fn with_no_day_the_open_to_dos_or_the_coming_events_are_listed() {
        let c = db();
        let open = "끝내지 않은 할 일은 5건입니다.\n\n\
             - 여권 갱신 · 마감 12/20 (일) 지남\n\
             - 택배 반품하기 · 마감 12/31 (목)\n\
             - 세금 신고서 내기 · 마감 12/31 (목) 09:00\n\
             - 형광등 갈기 · 마감 1/1 (금) 09:00\n\
             - 베란다 정리";
        for q in [
            "할 일 뭐야?",
            "할 일 뭐 있어?",
            "해야 할 일 알려줘",
            "안 끝낸 할 일 알려줘",
            "남은 할 일 뭐야?",
            "미완료 할 일 보여줘",
            "할 일 정리해줘",
            "남은 할 일 정리해줘",
        ] {
            assert_eq!(answer(&c, q).as_deref(), Some(open), "{q}");
        }
        assert_eq!(
            answer(&c, "끝낸 할 일 뭐 있어?").unwrap(),
            "끝낸 할 일은 1건입니다. 최근에 끝낸 것부터 적습니다.\n\n- 화분 물 주기 · 12/30 (수) 완료"
        );
        assert_eq!(answer(&c, "오늘 끝낸 할 일 뭐야?"), None);
        assert_eq!(
            answer(&c, "오늘 남은 할 일 뭐야?").unwrap(),
            "오늘 2026-12-31 (목)의 할 일 가운데 끝내지 않은 것은 2건입니다.\n\n\
             - 택배 반품하기 · 마감 12/31 (목)\n\
             - 세금 신고서 내기 · 마감 09:00\n\n\
             그 전에 기한이 지난 할 일도 1건 있습니다: 여권 갱신\n\n\
             기한이 없는 할 일도 1건 있습니다: 베란다 정리"
        );
        for q in ["일정 알려줘", "약속 있어?", "스케쥴 알려줘"] {
            let a = answer(&c, q).unwrap_or_else(|| panic!("{q}"));
            assert!(
                a.starts_with("2026-12-31 (목) ~ 2027-01-30 (토)에는 일정 4건, 업무 일정 1건, 타임테이블 2건이 있습니다."),
                "{q}: {a}"
            );
        }
    }

    #[test]
    fn done_to_dos_come_latest_first_and_far_days_name_their_year() {
        let c = db();
        c.execute_batch(
            "DELETE FROM tasks;
             INSERT INTO tasks(title,due_at,done_at) VALUES
               ('세금 신고','2026-12-05','2026-12-05T10:00'),
               ('장보기',NULL,'2026-12-31T10:00'),
               ('여권 갱신','2026-12-20','2026-12-18T10:00'),
               ('연말 정산',NULL,'2024-12-30T10:00'),
               ('비자 연장','2025-12-20',NULL);",
        )
        .unwrap();
        assert_eq!(
            answer(&c, "끝낸 할 일 뭐 있어?").unwrap(),
            "끝낸 할 일은 4건입니다. 최근에 끝낸 것부터 적습니다.\n\n\
             - 장보기 · 12/31 (목) 완료\n\
             - 여권 갱신 · 12/18 (금) 완료\n\
             - 세금 신고 · 12/5 (토) 완료\n\
             - 연말 정산 · 2024/12/30 (월) 완료"
        );
        assert_eq!(
            answer(&c, "할 일 뭐 있어?").unwrap(),
            "끝내지 않은 할 일은 1건입니다.\n\n- 비자 연장 · 마감 2025/12/20 (토) 지남"
        );
    }

    #[test]
    fn an_event_under_way_is_shown_before_later_ones() {
        let c = db();
        for i in 0..40 {
            c.execute(
                "INSERT INTO events(title,start_at,end_at,all_day) VALUES (?1,'2027-01-20T10:00','2027-01-20T11:00',0)",
                [format!("수업 {i}")],
            )
            .unwrap();
        }
        let a = answer(&c, "일정 알려줘").unwrap();
        assert!(
            a.contains("**일정 44건**\n- 12/30 (수) ~ 1/2 (토) 겨울 여행\n"),
            "{a}"
        );
        assert!(a.contains("- 외 14건은 일정 화면에 있습니다."), "{a}");
    }

    #[test]
    fn what_was_said_before_counts_for_a_question_with_no_day() {
        let c = db();
        // Of the days just asked about.
        let a = after(&c, "내일 일정 알려줘", "할 일은?", false).unwrap();
        assert!(a.starts_with("내일 2027-01-01 (금)에는 할 일 1건"), "{a}");
        let a = after(&c, "이번 주 일정 알려줘", "그럼 할 일은?", false).unwrap();
        assert!(
            a.starts_with("2026-12-28 (월) ~ 2027-01-03 (일)에는 할 일 4건"),
            "{a}"
        );
        // A weekday after a question on a week is that week's.
        let a = after(&c, "다음 주 일정 알려줘", "금요일에 할 일 있어?", false);
        assert_eq!(a, None, "2027-01-08 holds nothing");
        c.execute_batch("INSERT INTO tasks(title,due_at) VALUES ('보고서','2027-01-08')")
            .unwrap();
        for q in [
            "금요일에 할 일 있어?",
            "그럼 금요일 일정은?",
            "금요일엔 뭐 있어?",
        ] {
            let a = after(&c, "다음 주 일정 알려줘", q, false).unwrap();
            assert!(a.starts_with("2027-01-08 (금)에는"), "{q}: {a}");
            assert!(a.contains("- 보고서 · 마감 1/8 (금)"), "{q}: {a}");
        }
        c.execute_batch("DELETE FROM tasks WHERE title='보고서'")
            .unwrap();
        // Those days are over, or a word is lent as well: for the model.
        assert_eq!(after(&c, "지난주 일정 알려줘", "할 일은?", false), None);
        let mut lent = recall::ask_with("일정은?", day("2026-12-31"), None).unwrap();
        lent.query = "치과 일정".into();
        assert_eq!(list(&c, "일정은?", &lent, false).unwrap(), None);
        // A whole question of its own, after one on something else.
        let a = after(&c, "이번 달 얼마 썼어?", "해야 할 일 뭐 있어?", false).unwrap();
        assert!(a.starts_with("끝내지 않은 할 일은 5건입니다."), "{a}");
        // The to-dos of a meeting just summed up are in its note.
        for q in ["할 일은?", "해야 할 일 알려줘"] {
            assert_eq!(after(&c, "오늘 회의 내용 정리해줘", q, false), None, "{q}");
        }
        assert!(after(&c, "오늘 회의 내용 정리해줘", "내일 할 일은?", false).is_some());
        // After an answer that read no records it may be about that; a named
        // day is not.
        assert_eq!(after(&c, "", "해야 할 일 알려줘", true), None);
        assert!(after(&c, "", "내일 할 일 알려줘", true).is_some());
    }

    #[test]
    fn a_greeting_or_the_weather_holds_nothing_to_do() {
        let long = "이사 준비는 이렇게 하세요. ".repeat(20);
        assert!(may_hold_tasks("이사 준비 뭐부터 해?", &long));
        assert!(!may_hold_tasks("안녕", "안녕하세요! 무엇을 도와드릴까요?"));
        assert!(!may_hold_tasks("오늘 서울 날씨 어때?", &long));
    }

    #[test]
    fn a_long_list_counts_the_rest() {
        let c = db();
        for i in 0..40 {
            c.execute(
                "INSERT INTO tasks(title,due_at) VALUES (?1,'2027-01-01T10:00')",
                [format!("일감 {i}")],
            )
            .unwrap();
        }
        let a = answer(&c, "내일 할 일 알려줘").unwrap();
        assert!(a.contains("**할 일 41건**"), "{a}");
        assert!(a.contains("- 외 11건은 체크리스트 화면에 있습니다."), "{a}");
        assert_eq!(a.matches("일감 ").count(), 29, "{a}");
    }

    #[test]
    fn only_plain_list_questions_are_taken_from_the_model() {
        use Kind::*;
        for (q, kind, day) in [
            ("오늘 할 일 뭐야?", Todos, true),
            ("오늘 뭐 해야 돼?", Todos, true),
            ("나 내일 뭐 해야 하지", Todos, true),
            ("이번 주 해야 할 일 알려줘", Todos, true),
            ("오늘 할 거 있어?", Todos, true),
            ("내일 일정 알려줘", Events, true),
            ("담주 스케줄 어떻게 돼?", Events, true),
            ("금요일에 약속 있어?", Events, true),
            ("오늘 일정은?", Events, true),
            ("내일 뭐 있어?", Any, true),
            ("다음 주는 뭐 있어?", Any, true),
            ("1월 3일에 뭐 있어", Any, true),
            ("오늘 할 일이랑 일정 알려줘", Any, true),
            ("할 일은?", Todos, false),
            ("일정 뭐 있어?", Events, false),
            ("오늘 할 일 정리해줘", Todos, true),
            ("이번 주 해야 되는 일 정리해줘", Todos, true),
            ("내일 스케쥴 알려줘", Events, true),
            ("나 내일 약속 있어?", Events, true),
            ("내일 약속 있어", Events, true),
            ("할 일 없어?", Todos, false),
        ] {
            let a = asked(q).unwrap_or_else(|| panic!("{q}"));
            assert_eq!((a.kind, a.day, a.done), (kind, day, None), "{q}");
        }
        for q in [
            "내일 할 거야",
            "내일 할 거",
            "내일 할게",
            "할 거 있어",
            "할 일 없어",
            "약속 있어",
            "나 내일 약속 있어",
            "나 오늘 할 일 없어",
            "오늘 할 일 다 했어?",
            "오늘 할 일 몇 개야?",
            "오늘 제일 급한 할 일 뭐야?",
            "오늘 완료할 일 뭐야?",
            "오늘 뭐부터 해야 돼?",
            "오늘 남은 일정 뭐 있어?",
            "내일 몇 시에 약속 있어?",
            "내일 오후 일정 알려줘",
            "내일 일정 추가해줘",
            "내일 일정 바꿔줘",
            "어제 일정 알려줘",
            "오늘 뭐 했지?",
            "오늘 뉴스 뭐 있어?",
            "이번 주말에 축제 뭐 있어?",
            "이번 달 일정 요약해줘",
            "오늘 뭐 먹지?",
            "오늘 회의 일정 알려줘",
            "밀린 할 일 뭐야?",
            "뭐 있어?",
            "뭐 해야 돼?",
        ] {
            assert_eq!(asked(q), None, "{q}");
        }
    }
}
