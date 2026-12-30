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

/// Overdue to-dos named under a list for today.
const OVERDUE_NAMED: usize = 5;

/// Days ahead for "일정 알려줘", which names none.
const AHEAD_DAYS: i64 = 30;

/// Words for a kind of plan that the record search keeps as words to look for.
const KINDS: &[&str] = &["일정", "스케줄", "스케쥴", "약속"];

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
        "^(그럼|그러면|혹시)?(나|난|내가|제가)?",
        "(?P<day>오늘|내일|모레|글피|이번한?(주|달)|다음(주|달)|((이번|다음)주?)?(주말|[월화수목금토일]요일)|([0-9]{1,2}월)?[0-9]{1,2}일)?",
        "(하루)?(은|는|엔|에|에는|의)?(내가|제가|내|나의|제)?",
        "(",
        // "뭐 있어?", "뭐 해야 돼?": of a named day only.
        "(?P<bare>(뭐|뭔가|무슨일|뭔일)(가|이|라도)?(있|없)(어|나|냐|니|지|죠|어요|나요)",
        "|(뭐|뭘|뭐를|무엇을)해야(돼|되|해|하)(지|나|냐|니|죠|요|나요)?)",
        "|(?P<open>아직|(아직)?(안|못)(끝낸|한)|미완료된?|남은|(끝내|끝나)지않은)?(?P<done>끝낸|끝난|완료한|완료된)?",
        "(해야(할|될|하는|되는)(일|거|것)|할일|할거|할것|일정|스케줄|스케쥴|약속)",
        "((이랑|랑|하고|과|와)(할일|일정|스케줄|스케쥴|약속))?(들)?(은|는|이|가|을|를|도|좀)?",
        "(?P<verb>(뭐|뭐가|뭔가|뭐뭐|무엇|어떤게|어떻게)(야|여|예요|에요|이야|임|지|이지|니|이니|냐|돼|되|되지|되나|되나요|돼요|더라|(있|없)(어|나|냐|니|지|죠|어요|나요))",
        "|(있|없)(어|나|냐|니|지|죠|어요|나요)",
        "|(다|모두|전부|좀)*(알려|보여|말해|불러|정리해?)(줘|줘요|주세요|줄래|봐)?)?",
        ")$",
    ));
    let found = plain.captures(&t)?;
    let has = |name: &str| found.name(name).is_some();
    let says = |ks: &[&str]| ks.iter().any(|k| t.contains(k));
    let day = has("day");
    // "뭐 있어?" of no day may be about the talk. "할 거" is also what one says
    // of oneself ("내일 할 거", "할 거 있어").
    let loose = says(&["할거", "할것"]) && !t.contains("해야");
    if (has("bare") && !day) || (loose && !(day && has("verb"))) {
        return None;
    }
    let kind = match (says(&["할일", "할거", "할것", "해야"]), says(KINDS)) {
        (true, false) => Kind::Todos,
        (false, true) => Kind::Events,
        _ => Kind::Any,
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
    let brief = !has("bare") && !has("verb");
    Some(Asked {
        kind,
        day,
        brief,
        done,
    })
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
/// before was not about the records, so a question that names no day may be
/// about that ("이사 준비" -> "해야 할 일 알려줘").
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
    let own = |w: &str| KINDS.contains(&w) || text.contains(w);
    if !ask.query.split_whitespace().all(own) {
        return Ok(None);
    }
    if q.day {
        // The dates must have been read, and from this message.
        if ask.days.is_empty() || ask.carried {
            return Ok(None);
        }
    } else if q.brief && ask.carried {
        // "할 일은?" after "이번 주 일정": of those days, unless they are over.
        if ask.days.iter().all(|d| d.1 < today) {
            return Ok(None);
        }
        q.day = true;
    } else if talk {
        return Ok(None);
    }
    if q.kind == Kind::Todos && (q.done.is_some() || !q.day) {
        return todos(c, ask, q, today);
    }
    let order: &[&str] = match q.kind {
        Kind::Todos => &["tasks", "events", "bookings"],
        _ if q.day => &["events", "bookings", "tasks"],
        _ => {
            let to = today + chrono::Duration::days(AHEAD_DAYS);
            ask.days = vec![(today, to)];
            ask.from = Some(today);
            ask.to = Some(to);
            &["events", "bookings"]
        }
    };
    let one_day = one_day(&ask);
    let mut counts: Vec<String> = Vec::new();
    let mut parts: Vec<String> = Vec::new();
    let mut named = false;
    let mut all = 0;
    for src in order.iter().filter_map(|k| source(k)) {
        let mut rows = rows_in(c, src, &ask, recall::DIGEST_CAP)?;
        if src.key == "events" {
            rows.retain(|r| lies_in(r, &ask.days));
        }
        if rows.is_empty() {
            continue;
        }
        let label = match src.key {
            "tasks" => "할 일",
            "events" => "일정",
            _ => "타임테이블",
        };
        named |= (src.key == "tasks") == (q.kind == Kind::Todos);
        all += rows.len();
        let count = format!("{label} {}건", rows.len());
        parts.push(format!(
            "**{count}**\n{}",
            lines(src.key, rows, today, one_day)
        ));
        counts.push(count);
    }
    if parts.is_empty() {
        return Ok(None);
    }
    let mut head = format!("{}에는", when(&ask, today));
    if !named && q.kind != Kind::Any {
        let missing = if q.kind == Kind::Todos {
            "할 일"
        } else {
            "일정"
        };
        head += &format!(" 등록된 {missing}이 없습니다.");
    }
    let mut answer = format!(
        "{head} {}이 있습니다.\n\n{}",
        counts.join(", "),
        parts.join("\n\n")
    );
    if q.kind == Kind::Todos && ask.days.iter().any(|d| d.0 <= today && today <= d.1) {
        answer += &overdue_note(c, &ask, today)?;
    }
    Ok(Some(Listed {
        answer,
        rows: all,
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
    if done {
        rows.sort_by_key(|r| std::cmp::Reverse(s(r, "done_on")));
    }
    let n = rows.len();
    let of = when(&ask, today);
    let head = match (q.day, done, n) {
        // The whole checklist was read: nothing further to search.
        (false, false, 0) => "끝내지 않은 할 일이 없습니다.".to_string(),
        (_, _, 0) => return Ok(None),
        (false, false, _) => format!("끝내지 않은 할 일은 {n}건입니다."),
        (true, false, _) => format!("{of}의 할 일 가운데 끝내지 않은 것은 {n}건입니다."),
        (false, true, _) => format!("끝낸 할 일은 {n}건입니다. 최근에 끝낸 것부터 적습니다."),
        (true, true, _) => format!("{of}에 끝낸 할 일은 {n}건입니다."),
    };
    let list = lines("tasks", rows, today, one_day(&ask));
    Ok(Some(Listed {
        answer: format!("{head}\n\n{list}").trim_end().to_string(),
        rows: n,
        ask,
    }))
}

/// Open to-dos due before the asked days, under a list for today: they are
/// still to be done, though on none of its days.
fn overdue_note(c: &Connection, ask: &RecordAsk, today: chrono::NaiveDate) -> Result<String> {
    let Some(src) = source("tasks") else {
        return Ok(String::new());
    };
    let from = ask.days.iter().map(|d| d.0).min().unwrap_or(today);
    let from = from.min(today).format("%Y-%m-%d").to_string();
    let mut all = ask.clone();
    all.days.clear();
    let mut rows = rows_in(c, src, &all, recall::DIGEST_CAP)?;
    rows.retain(|r| {
        let due = s(r, "due_at");
        s(r, "done_at").is_empty() && !due.is_empty() && due < from
    });
    if rows.is_empty() {
        return Ok(String::new());
    }
    let n = rows.len();
    let names: Vec<String> = soonest_first("tasks", rows, Some(today))
        .iter()
        .take(OVERDUE_NAMED)
        .map(|r| words(r, "title"))
        .collect();
    let more = match n.saturating_sub(OVERDUE_NAMED) {
        0 => String::new(),
        m => format!(" 외 {m}건"),
    };
    Ok(format!(
        "\n\n그 전에 기한이 지난 할 일도 {n}건 있습니다: {}{more}",
        names.join(", ")
    ))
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
    // Done ones come sorted already (`todos`), and stay so: the sort is stable.
    let mut rows = soonest_first(key, rows, Some(today));
    rows.truncate(SHOWN);
    if key != "tasks" {
        rows.sort_by_key(|r| (s(r, "d"), s(r, "start_at"), s(r, "start_time")));
    }
    let mut out: Vec<String> = rows.iter().map(|r| line(key, r, today, one_day)).collect();
    if more > 0 {
        let screen = match key {
            "tasks" => "체크리스트",
            "events" => "일정",
            _ => "타임테이블",
        };
        out.push(format!("- 외 {more}건은 {screen} 화면에 있습니다."));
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

/// "2026-12-31..." as "12/31 (목)", the way the screens write a day.
fn short_day(v: &str) -> String {
    let full = with_weekday(v.get(..10).unwrap_or(v));
    match (full.get(5..7), full.get(8..10), full.get(10..)) {
        (Some(m), Some(d), Some(weekday)) => format!(
            "{}/{}{weekday}",
            m.trim_start_matches('0'),
            d.trim_start_matches('0')
        ),
        _ => full,
    }
}

/// One row of the list. `one_day`: the day is said above, so only what lies
/// on another one names it.
fn line(key: &str, r: &Value, today: chrono::NaiveDate, one_day: bool) -> String {
    let time = |v: &str| v.get(11..16).map(str::to_string);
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
               (5,'여권 갱신','2026-12-20',NULL);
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
             그 전에 기한이 지난 할 일도 1건 있습니다: 여권 갱신"
        );
        assert_eq!(
            answer(&c, "내일 뭐 있어?").unwrap(),
            "내일 2027-01-01 (금)에는 일정 2건, 할 일 1건이 있습니다.\n\n\
             **일정 2건**\n\
             - 12/30 (수) ~ 1/2 (토) 겨울 여행\n\
             - 종일 엄마 생신 모임\n\n\
             **할 일 1건**\n\
             - 형광등 갈기 · 마감 09:00"
        );
    }

    #[test]
    fn a_week_names_each_day() {
        for q in ["이번 주 일정 정리해줘", "이번 한 주 일정 알려줘"] {
            let a = answer(&db(), q).unwrap();
            assert!(
                a.starts_with("2026-12-28 (월) ~ 2027-01-03 (일)에는 일정 5건, 타임테이블 2건, 할 일 4건이 있습니다."),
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
        c.execute_batch("DELETE FROM events; DELETE FROM bookings;")
            .unwrap();
        assert_eq!(answer(&c, "오늘 할 일 있어?"), None);
        assert_eq!(answer(&c, "일정 알려줘"), None);
    }

    #[test]
    fn with_no_day_the_open_to_dos_or_the_coming_events_are_listed() {
        let c = db();
        let open = "끝내지 않은 할 일은 4건입니다.\n\n\
             - 여권 갱신 · 마감 12/20 (일) 지남\n\
             - 택배 반품하기 · 마감 12/31 (목)\n\
             - 세금 신고서 내기 · 마감 12/31 (목) 09:00\n\
             - 형광등 갈기 · 마감 1/1 (금) 09:00";
        for q in [
            "할 일 뭐야?",
            "할 일 뭐 있어?",
            "해야 할 일 알려줘",
            "안 끝낸 할 일 알려줘",
            "남은 할 일 뭐야?",
            "미완료 할 일 보여줘",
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
             - 세금 신고서 내기 · 마감 09:00"
        );
        let a = answer(&c, "일정 알려줘").unwrap();
        assert!(
            a.starts_with(
                "2026-12-31 (목) ~ 2027-01-30 (토)에는 일정 4건, 타임테이블 2건이 있습니다."
            ),
            "{a}"
        );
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
        // Those days are over, or a word is lent as well: for the model.
        assert_eq!(after(&c, "지난주 일정 알려줘", "할 일은?", false), None);
        let mut lent = recall::ask_with("일정은?", day("2026-12-31"), None).unwrap();
        lent.query = "치과 일정".into();
        assert_eq!(list(&c, "일정은?", &lent, false).unwrap(), None);
        // A whole question of its own, after one on something else.
        let a = after(&c, "이번 달 얼마 썼어?", "해야 할 일 뭐 있어?", false).unwrap();
        assert!(a.starts_with("끝내지 않은 할 일은 4건입니다."), "{a}");
        // After an answer that read no records it may be about that; a named
        // day is not.
        assert_eq!(after(&c, "", "해야 할 일 알려줘", true), None);
        assert!(after(&c, "", "내일 할 일 알려줘", true).is_some());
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
        ] {
            let a = asked(q).unwrap_or_else(|| panic!("{q}"));
            assert_eq!((a.kind, a.day, a.done), (kind, day, None), "{q}");
        }
        for q in [
            "내일 할 거야",
            "내일 할 거",
            "내일 할게",
            "할 거 있어",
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
