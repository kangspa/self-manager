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
    /// To-dos and events, both by name ("할 일이랑 일정 알려줘").
    both: bool,
    /// It names its days.
    day: bool,
    /// Only the kind is said ("할 일은?"), or it goes on in so many words
    /// ("일정도 알려줘", "그럼 할 일 뭐 있어?"): a follow-up, after a question
    /// on some days.
    brief: bool,
    /// Only the to-dos done ("끝낸 할 일"), or only those not done ("남은 할
    /// 일"). None: both, on a named day.
    done: Option<bool>,
}

/// A plain list question, and the one way the rest of the chat reads it.
struct Plain {
    asked: Asked,
    /// "이번 주 금요일"; empty when none is named.
    day: String,
    /// "할 일 뭐야?", "남은 할 일은?", "뭐 있어?".
    rest: String,
}

/// The days a list may be asked for, in a message without spaces.
macro_rules! day_words {
    () => {
        concat!(
            "(?P<day>(?P<word>오늘|금일|내일모레|낼모레|내일|낼|명일|모레|글피|금주|차주)",
            "|(?P<date>([0-9]{1,2}월)?[0-9]{1,2}일|[0-9]{1,2}월|[0-9]{1,2}/[0-9]{1,2})",
            "|((?P<rel>이번|다다음|다음|담)한?(?P<unit>주|달)?)?(?P<wd>주말|[월화수목금토일]요일)?)",
        )
    };
}

/// Ways to say "있어?", "알려줘" and "뭐야?", without spaces.
macro_rules! there_is {
    () => {
        "(있|없)(어|나|냐|니|지|죠|어요|나요|음|더라|던가|을까|을까요|습니까|는지)"
    };
}
macro_rules! tell_me {
    () => {
        concat!(
            "(다|모두|전부|좀|한번|쭉)*(알려|보여|말해|불러|읽어|정리(좀)?해?|확인해?|찾아|나열해)",
            "(줘|줘요|줘봐|주세요|줄래|줄래요|주라|봐|봐줘|주실래요|주시겠어요",
            "|(줄|주실)수있(어|나|니|냐|나요|어요|을까|을까요|습니까))?",
        )
    };
}

/// The message without spaces and the marks around it. A mark between digits
/// stays ("1/5", "1.5"), and so does anything else, which then matches nothing.
fn squeezed_text(text: &str) -> String {
    let chars: Vec<char> = text.chars().filter(|c| !c.is_whitespace()).collect();
    let digit = |i: Option<usize>| {
        i.and_then(|i| chars.get(i))
            .is_some_and(char::is_ascii_digit)
    };
    chars
        .iter()
        .enumerate()
        .filter(|&(i, &c)| {
            let mark = "?？.!~…,^;".contains(c) && !(digit(i.checked_sub(1)) && digit(Some(i + 1)));
            let jamo = ('\u{3131}'..='\u{318E}').contains(&c);
            let sign = !c.is_ascii() && !c.is_alphanumeric();
            !(mark || jamo || sign)
        })
        .map(|(_, &c)| c)
        .collect()
}

/// The days named in `found` as `record_spans` reads them: "이번주말" ->
/// "이번 주말", "낼모레" -> "모레". None for "이번 일정", which names no days.
fn day_named(found: &regex::Captures) -> Option<String> {
    let said = |name: &str| found.name(name).map_or("", |m| m.as_str());
    let (rel, unit, wd) = (said("rel"), said("unit"), said("wd"));
    let word = match said("word") {
        "금일" => "오늘",
        "낼" | "명일" => "내일",
        "내일모레" | "낼모레" => "모레",
        "금주" => "이번 주",
        "차주" => "다음 주",
        w => w,
    };
    if !word.is_empty() {
        return Some(word.to_string());
    }
    if !said("date").is_empty() {
        return Some(said("date").replace('월', "월 ").trim_end().to_string());
    }
    if rel.is_empty() {
        return Some(wd.to_string());
    }
    let rel = if rel == "담" { "다음" } else { rel };
    match (unit, wd) {
        ("", "") => None,
        ("달", w) if !w.is_empty() => None,
        ("", w) | ("주", w @ "주말") => Some(format!("{rel} {w}")),
        (unit, w) => Some(format!("{rel} {unit} {w}").trim_end().to_string()),
    }
}

/// None when `text` (`spelled`) says anything more ("몇 시에", "제일 급한",
/// "오후", "어제"): the whole message must match, because such a word asks for
/// less than the list and the model reads it.
fn read(text: &str) -> Option<Plain> {
    let t = squeezed_text(text);
    let plain = crate::literal_regex(concat!(
        "^(?P<on>그럼|그러면|그리고|근데|그런데)?((?P<oh>아)|혹시)?(?P<me>나|난|내가|제가|저)?",
        day_words!(),
        "(하루)?(은|는|엔|에|에는|의)?((?P<i>내가|제가)|내|나의|제)?",
        "(",
        // "뭐 있어?", "뭐 해야 돼?": of a named day only.
        "(?P<whats>(뭐|머|모|뭐뭐|뭔가|무슨일|뭔일)(가|이|라도)?",
        there_is!(),
        "(좀)?(",
        tell_me!(),
        ")?)",
        "|(?P<must>(뭐|머|모|뭘|뭐뭐|뭐를|무엇을)해야(돼|되|해|하|될|할|합|됩)",
        "(지|나|냐|니|죠|요|나요|까|까요|니까|는지)?(좀)?(",
        tell_me!(),
        ")?)",
        "|(?P<open>아직|(아직)?(안|못)(끝낸|끝난|한)|미완료된?|남은|(끝내|끝나|완료하)지않은)?",
        "(?P<done>끝낸|끝난|완료한|완료된)?(?P<which>무슨|어떤)?",
        "(?P<noun>해야(할|될|하는|되는)(일|거|것|게|건)|할일|할거|할것|할게|할건",
        "|일정|스케줄|약속|체크리스트|투두리스트|투두)(목록|리스트)?",
        "((이랑|랑|하고|과|와|및)?(?P<more>할일|일정|스케줄|약속)(목록|리스트)?)?",
        "(들)?((?P<also>도)|은|는|이|가|을|를)?(좀)?",
        "((중에|중)?(?P<left>남은|(아직)?(안|못)(한|끝낸|끝난))(거|것|게|건)(은|는|이)?)?",
        "(?P<verb>(?P<what>뭐|머|모|뭐가|머가|뭔|뭔가|뭐뭐|무엇|무엇이|어떤게|어떤거|어떻게|어케)",
        "(야|여|예요|에요|이에요|이야|임|지|이지|죠|이죠|니|이니|냐|이냐|요|인가|인가요|가요|데|더라",
        "|였지|였죠|였더라|되|돼|되지|되죠|되나|되나요|되니|되냐|돼요|되요|될까|될까요|됩니까",
        "|입니까|일까|일까요|(?P<whats_there>",
        there_is!(),
        "|남았(어|나|지|니|냐|죠|어요|나요|음|더라|는지)))?",
        "|(?P<there>",
        there_is!(),
        "|남았(어|나|지|니|냐|죠|어요|나요|음|더라|는지))",
        ")?(?P<tell>(좀)?",
        tell_me!(),
        ")?",
        ")$",
    ));
    let found = plain.captures(&t)?;
    let said = |name: &str| found.name(name).map_or("", |m| m.as_str());
    let has = |name: &str| !said(name).is_empty();
    let day = has("day");
    let (noun, more, there) = (said("noun"), said("more"), said("there"));
    // "뭐 있어?" of no day may be about the talk. "할 거" is also what one says
    // of oneself ("내일 할 거", "할 거 있어").
    let bare = has("whats") || has("must");
    let loose = ["할거", "할것", "할게", "할건"].contains(&noun);
    let verb = has("verb") || has("tell");
    if (bare && !day) || (loose && !(day && verb)) {
        return None;
    }
    // "무슨 약속?", "약속?": the one just talked about.
    if !day && !verb && (has("which") || t == "약속") {
        return None;
    }
    // "월요일 일정 뭐였지?" may be the Monday gone by, which the past tense
    // tells: read as typed. "오늘 할 일이 뭐였지?" can only be today.
    let past = ["였지", "였죠", "였더라"]
        .iter()
        .any(|e| said("verb").ends_with(e));
    if past && !has("word") && !has("rel") {
        return None;
    }
    // "나 내일 약속 있어", "근데 내일 약속 있어", "내일 약속 있음", "할 일
    // 없어", "내일 할 거 있어": told, not asked. "있나", "있니" ask with no
    // mark.
    let told = has("there")
        && !has("tell")
        && !has("which")
        && !text.contains(['?', '？'])
        && !["나", "냐", "니", "까", "나요", "까요"]
            .iter()
            .any(|e| there.ends_with(e));
    let adds = ["그리고", "근데", "그런데"].contains(&said("on")) || has("oh") || has("also");
    let mine = has("me") || has("i");
    if told && (mine || adds || !day || loose || there.ends_with('음')) {
        return None;
    }
    // "일정 어떻게": to do what with it? "체크리스트가 뭐야?": what the word means.
    let cut_off = ["어떻게", "어케"].contains(&said("verb"));
    let word_asked = has("what") && !has("whats_there") && !has("tell");
    if cut_off || (word_asked && ["체크리스트", "투두리스트", "투두"].contains(&noun)) {
        return None;
    }
    let event = |w: &str| ["일정", "스케줄", "약속"].contains(&w);
    let both = !more.is_empty() && event(noun) != event(more);
    let kind = if has("whats") || both {
        Kind::Any
    } else if has("must") || !event(noun) {
        Kind::Todos
    } else {
        Kind::Events
    };
    let left = has("left") || there.starts_with('남') || said("whats_there").starts_with('남');
    let done = match (has("open") || left, has("done")) {
        (true, true) => return None,
        (true, _) => Some(false),
        (_, true) => Some(true),
        _ => None,
    };
    // "남은 일정": what is still to come, by the clock.
    if (done.is_some() && kind != Kind::Todos) || (!day && kind == Kind::Any) {
        return None;
    }
    let brief = !bare && (!verb || has("also") || has("on"));
    let name = |w: &str| {
        if event(w) {
            w.to_string()
        } else {
            "할 일".to_string()
        }
    };
    let rest = if has("whats") {
        "뭐 있어?".to_string()
    } else if has("must") {
        "뭐 해야 돼?".to_string()
    } else {
        let state = match done {
            Some(true) => "끝낸 ",
            Some(false) => "남은 ",
            None => "",
        };
        let more = if both {
            format!("이랑 {}", name(more))
        } else {
            String::new()
        };
        let end = if brief { "은?" } else { " 뭐야?" };
        format!("{state}{}{more}{end}", name(noun))
    };
    Some(Plain {
        asked: Asked {
            kind,
            both,
            day,
            brief,
            done,
        },
        day: day_named(&found)?,
        rest,
    })
}

/// What `text` asks to have listed, if that is all it asks.
fn asked(text: &str) -> Option<Asked> {
    Some(read(&spelled(text))?.asked)
}

/// A plain list question said the one way the rest of the chat reads ("오늘의
/// 할일이 뭐였지" -> "오늘 할 일 뭐야?"). None for any other message.
/// Used by: ask.rs (`routing_text`), which hands in `spelled` text.
pub(super) fn plain_form(text: &str) -> Option<String> {
    let p = read(text)?;
    Some(format!("{} {}", p.day, p.rest).trim_start().to_string())
}

/// The day of a message that names nothing else: "내일은?", "그럼 다음 주는
/// 어때?".
fn only_day(text: &str) -> Option<String> {
    let t = squeezed_text(&spelled(text));
    let re = crate::literal_regex(concat!(
        "^(그럼|그러면|그리고|근데|그런데)?(아)?",
        day_words!(),
        "(은|는|엔|에는|도|요)?(어때|어때요|어떤데|어떻게돼)?$",
    ));
    day_named(&re.captures(&t)?).filter(|d| !d.is_empty())
}

/// "내일은?" right after "오늘 할 일 뭐야?": the same question for that day
/// ("내일 할 일 뭐야?"). "5일은?" after "이번 달 일정" is of that month and
/// "화요일은?" after "이번 주 월요일 일정" of that week. `days`: those of the
/// question before.
/// Used by: recall.rs (`ask_routed`).
pub(super) fn same_for_day(before: &str, days: &[Days], text: &str) -> Option<String> {
    use chrono::Datelike;
    let day = only_day(text)?;
    let p = read(&spelled(before)).filter(|p| p.asked.done != Some(true))?;
    let in_month = p.day.ends_with('달') || p.day.contains(|c: char| c.is_ascii_digit());
    let of_month = crate::literal_regex("^[0-9]+일$").is_match(&day);
    let weekday = day.ends_with("요일") || day == "주말";
    let week = ["이번 주", "다음 주", "다다음 주"]
        .into_iter()
        .find(|w| p.day.starts_with(w));
    let day = match (week, days.first()) {
        (Some(week), _) if weekday && !day.contains(' ') => match day.as_str() {
            "주말" => format!("{week}말"),
            d => format!("{week} {d}"),
        },
        (_, Some(d)) if of_month && in_month => format!("{}월 {day}", d.0.month()),
        _ => day,
    };
    Some(format!("{day} {}", p.rest))
}

/// Whether `text` asks for a list of plans and nothing else.
/// Used by: ask.rs (`record_score`), recall.rs (`ask_routed`), web_plan.rs.
pub(super) fn asks_list(text: &str) -> bool {
    asked(text).is_some()
}

/// Whether `text`, a plain list question, goes on from the one before ("할
/// 일은?", "일정도 알려줘"): of its days, when it names none.
/// Used by: recall.rs (`ask_routed`).
pub(super) fn goes_on(text: &str) -> bool {
    asked(text).is_some_and(|q| q.brief)
}

/// "주말에는 뭐 있어?": after a web search it may be about what was searched.
/// Used by: web_plan.rs.
pub(super) fn asks_whats_on(text: &str) -> bool {
    asked(text).is_some_and(|q| q.kind == Kind::Any && !q.both)
}

/// "1월 일정은?": after a search for a concert's dates it may be about those.
/// Not "내 일정은?".
/// Used by: web_plan.rs.
pub(super) fn asks_events_on(text: &str) -> bool {
    let mine = text
        .split_whitespace()
        .any(|w| ["내", "제", "나의"].contains(&w));
    !mine && asked(text).is_some_and(|q| q.kind == Kind::Events && q.brief)
}

/// Whether `text` may ask for the things to do in the notes just shown:
/// "할 일은?", "해야 할 일 알려줘", "할 일 정리해줘" after "오늘 회의 내용
/// 정리해줘". "할 일 뭐 있어?" and "체크리스트 보여줘" are questions of their
/// own.
/// Used by: recall.rs (`ask_routed`).
pub(super) fn asks_of_notes(text: &str) -> bool {
    let has = |words: &[&str]| words.iter().any(|w| text.contains(w));
    let told_to = has(&["정리", "알려"]) && !has(&["있", "체크리스트", "목록", "리스트"]);
    asked(text).is_some_and(|q| {
        q.kind == Kind::Todos && !q.day && (q.brief || told_to || text.contains("해야"))
    })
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
    /// What the next question goes on from: no days when none were named.
    pub(super) next: RecordAsk,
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
    // "내일은?" was read together with the list question before.
    let asked = asked(text).or_else(|| only_day(text).and_then(|_| asked(&ask.said)));
    let (Some(mut q), Some(today)) = (asked, ask.today) else {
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
    let mut next = ask.clone();
    if !q.day {
        no_days(&mut next);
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
    let (mut tasks, mut plans) = (false, false);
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
        tasks |= src.key == "tasks";
        plans |= src.key != "tasks";
        all += rows.len();
        let count = format!("{} {}건", names(src.key).0, rows.len());
        parts.push(format!(
            "**{count}**\n{}",
            lines(src.key, rows, today, one_day)
        ));
        counts.push(count);
    }
    let (also, more) = match q.kind {
        Kind::Todos | Kind::Any => also_open(c, &ask, today)?,
        Kind::Events => (String::new(), 0),
    };
    if parts.is_empty() && more == 0 {
        return Ok(None);
    }
    let mut answer = format!("{}에는", when(&ask, today));
    // What was asked for by name and is not there.
    let missing = match q.kind {
        Kind::Todos => (!tasks).then_some("할 일"),
        Kind::Events => (!plans).then_some("일정"),
        Kind::Any if !tasks && !plans => Some("일정과 할 일"),
        Kind::Any if q.both && !tasks => Some("할 일"),
        Kind::Any if q.both && !plans => Some("일정"),
        Kind::Any => None,
    };
    if let Some(missing) = missing {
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
        next,
    }))
}

fn no_days(ask: &mut RecordAsk) {
    ask.days.clear();
    ask.from = None;
    ask.to = None;
    ask.carried = false;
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
        no_days(&mut ask);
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
        next: ask.clone(),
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
fn lines(key: &str, mut rows: Vec<Value>, today: chrono::NaiveDate, one_day: bool) -> String {
    let more = rows.len().saturating_sub(SHOWN);
    if key == "tasks" && more > 0 {
        // To be done from today on, soonest first; then the latest overdue.
        let now = today.format("%Y-%m-%d").to_string();
        let (open, done): (Vec<Value>, Vec<Value>) =
            rows.into_iter().partition(|r| s(r, "done_at").is_empty());
        let (dated, undated): (Vec<Value>, Vec<Value>) = soonest_first(key, open, Some(today))
            .into_iter()
            .partition(|r| !s(r, "due_at").is_empty());
        let (late, mut kept): (Vec<Value>, Vec<Value>) =
            dated.into_iter().partition(|r| s(r, "due_at") < now);
        kept.extend(late.into_iter().rev());
        kept.extend(undated);
        kept.extend(done);
        kept.truncate(SHOWN);
        rows = kept;
    }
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

/// A field of a row on one line, not too long. The chat screen reads "*" as a
/// mark of its own, so "우유*2, 계란*3" gets a sign that only looks like it.
fn words(r: &Value, k: &str) -> String {
    let text = s(r, k).split_whitespace().collect::<Vec<_>>().join(" ");
    if text.is_empty() && k == "title" {
        return "(제목 없음)".to_string();
    }
    clip(&text.replace('*', "＊"), 200)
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
        for q in [
            "할 일은?",
            "해야 할 일 알려줘",
            "할 일 정리해줘",
            "할 일 알려줘",
        ] {
            assert_eq!(after(&c, "오늘 회의 내용 정리해줘", q, false), None, "{q}");
        }
        assert!(after(&c, "오늘 회의 내용 정리해줘", "내일 할 일은?", false).is_some());
        // After an answer that read no records it may be about that; a named
        // day is not.
        assert_eq!(after(&c, "", "해야 할 일 알려줘", true), None);
        assert!(after(&c, "", "내일 할 일 알려줘", true).is_some());
    }

    #[test]
    fn a_question_goes_on_from_the_days_a_person_named() {
        let c = db();
        let week = "2026-12-28 (월) ~ 2027-01-03 (일)에는";
        let coming = "2026-12-31 (목) ~ 2027-01-30 (토)에는 일정 4건";
        let open = "끝내지 않은 할 일은 5건입니다.";
        let tomorrow = "내일 2027-01-01 (금)에는";
        for (before, q, start) in [
            // A period read up to today for spending is whole for plans.
            ("이번 주 지출 알려줘", "일정은?", week),
            ("이번 주 지출 알려줘", "그럼 할 일은?", week),
            // A time gone by, or days nobody named, are no days for plans.
            ("최근 지출 알려줘", "일정은?", coming),
            ("돈 어디에 제일 많이 썼어?", "할 일은?", open),
            ("제일 급한 할 일 뭐야?", "일정은?", coming),
            ("올해 얼마 썼어?", "할 일은?", open),
            // "~까지" has no first day.
            (
                "오늘까지 할 일 뭐야?",
                "일정은?",
                "오늘 2026-12-31 (목)에는 일정 3건",
            ),
            (
                "금요일까지 해야 할 일 알려줘",
                "일정은?",
                "2026-12-31 (목) ~ 2027-01-01 (금)에는 일정 4건",
            ),
            // "도" and "그럼" go on from the day before.
            ("내일 할 일 알려줘", "일정도 알려줘", tomorrow),
            ("내일 일정 알려줘", "할 일도 알려줘", tomorrow),
            ("내일 일정 알려줘", "그럼 할 일은 뭐 있어?", tomorrow),
            ("내일 일정 알려줘", "할 일 뭐 있어?", open),
            // The coming Friday, not the one of last week.
            ("지난주 지출 알려줘", "금요일에 약속 있어?", tomorrow),
            (
                "지난주 지출 알려줘",
                "주말에 약속 있어?",
                "2027-01-02 (토) ~ 2027-01-03 (일)에는",
            ),
            // Only another day is said: the same list for it.
            (
                "오늘 할 일 뭐야?",
                "내일은?",
                "내일 2027-01-01 (금)에는 할 일 1건",
            ),
            (
                "오늘 할 일 뭐야?",
                "그럼 이번 주는 어때?",
                "2026-12-28 (월) ~ 2027-01-03 (일)에는 할 일 4건",
            ),
            (
                "할 일 뭐 있어?",
                "내일은?",
                "내일 2027-01-01 (금)에는 할 일 1건",
            ),
            (
                "이번 주 일정 알려줘",
                "금요일은?",
                "내일 2027-01-01 (금)에는 일정 2건",
            ),
            // Not about a note.
            ("노트북 얼마 주고 샀지?", "할 일은?", open),
            (
                "오늘 회의 있어?",
                "할 일은?",
                "오늘 2026-12-31 (목)에는 할 일 3건",
            ),
        ] {
            let a = after(&c, before, q, false).unwrap_or_else(|| panic!("{before} >> {q}"));
            assert!(a.starts_with(start), "{before} >> {q}: {a}");
        }
        assert_eq!(after(&c, "어제 회의 메모 보여줘", "할 일은?", false), None);
        // The days kept for the next question are those a person named.
        let ask = recall::ask_with("일정 알려줘", day("2026-12-31"), None).unwrap();
        let l = list(&c, "일정 알려줘", &ask, false).unwrap().unwrap();
        assert!(!l.ask.days.is_empty() && l.next.days.is_empty());
        let ask = recall::ask_with("내일 일정 알려줘", day("2026-12-31"), None).unwrap();
        let l = list(&c, "내일 일정 알려줘", &ask, false).unwrap().unwrap();
        assert_eq!(l.next.days, l.ask.days);
    }

    #[test]
    fn a_day_said_alone_stays_in_the_month_or_week_talked_about() {
        let read = |today: &str, talk: &[&str]| {
            let today = day(today);
            let mut prior = None;
            let mut days = Vec::new();
            for q in talk {
                let a = recall::ask_with(q, today, prior.as_ref()).unwrap();
                prior = recall::prior_of(&recall::ask_json(&a));
                days = a.days;
            }
            let [(from, to)] = days[..] else {
                return format!("{days:?}");
            };
            if from == to {
                from.to_string()
            } else {
                format!("{from} {to}")
            }
        };
        for (today, talk, want) in [
            (
                "2026-12-31",
                &["이번 달 일정 알려줘", "5일은?"][..],
                "2026-12-05",
            ),
            (
                "2026-12-31",
                &["12월 5일 일정 알려줘", "6일은?"],
                "2026-12-06",
            ),
            (
                "2026-12-31",
                &["다음 달 일정 알려줘", "20일은?"],
                "2027-01-20",
            ),
            (
                "2026-12-31",
                &["이번 주 월요일 일정 알려줘", "화요일은?"],
                "2026-12-29",
            ),
            (
                "2026-12-28",
                &["다음 주 월요일 일정 알려줘", "화요일은?"],
                "2027-01-05",
            ),
            (
                "2026-12-28",
                &["다음 주 일정 알려줘", "주말은?"],
                "2027-01-09 2027-01-10",
            ),
            ("2026-12-31", &["오늘 일정 알려줘", "5일은?"], "2027-01-05"),
            // Two weeks on, with a weekday too.
            (
                "2026-12-31",
                &["다다음 주 일정 알려줘"],
                "2027-01-11 2027-01-17",
            ),
            (
                "2026-12-31",
                &["다다음 주 금요일 일정 알려줘"],
                "2027-01-15",
            ),
            (
                "2026-12-31",
                &["다다음 주말 일정 알려줘"],
                "2027-01-16 2027-01-17",
            ),
            ("2026-12-31", &["다음 주 금요일 일정 알려줘"], "2027-01-08"),
            // A day gone by stays the one gone by.
            ("2026-12-31", &["5일 식비 알려줘", "일정은?"], "2026-12-05"),
            (
                "2026-12-28",
                &["금요일 일기 보여줘", "일정은?"],
                "2026-12-25",
            ),
            (
                "2026-12-31",
                &["지난주 일정 알려줘", "금요일 일정은?"],
                "2026-12-25",
            ),
            (
                "2026-12-31",
                &["지난주 지출 알려줘", "금요일 일정은?"],
                "2027-01-01",
            ),
            ("2026-12-28", &["월요일 일정 뭐였지?"], "2026-12-28"),
            ("2026-12-31", &["월요일 일정 뭐였지?"], "2026-12-28"),
            (
                "2026-12-28",
                &["주말에 끝낸 할 일 뭐야?"],
                "2026-12-26 2026-12-27",
            ),
            ("2026-12-31", &["5일에 끝낸 할 일 뭐야?"], "2026-12-05"),
            // The week as far as it went is no week for plans.
            (
                "2026-12-28",
                &["이번 주 지출 알려줘", "식비는?", "일정은?"],
                "[]",
            ),
            (
                "2026-12-28",
                &["이번 주 지출 알려줘", "일정은?"],
                "2026-12-28 2027-01-03",
            ),
        ] {
            assert_eq!(read(today, talk), want, "{today} {talk:?}");
        }
    }

    #[test]
    fn both_kinds_asked_for_are_both_answered() {
        let c = db();
        c.execute_batch("DELETE FROM tasks WHERE due_at LIKE '2026-12-31%'")
            .unwrap();
        let also = "그 전에 기한이 지난 할 일도 1건 있습니다: 여권 갱신";
        let a = answer(&c, "오늘 할 일이랑 일정 알려줘").unwrap();
        assert!(
            a.starts_with("오늘 2026-12-31 (목)에는 등록된 할 일이 없습니다. 일정 3건, 타임테이블 2건이 있습니다."),
            "{a}"
        );
        assert!(a.contains(also), "{a}");
        let a = answer(&c, "오늘 뭐 있어?").unwrap();
        assert!(a.starts_with("오늘 2026-12-31 (목)에는 일정 3건"), "{a}");
        assert!(a.contains(also), "{a}");
        c.execute_batch("DELETE FROM events; DELETE FROM bookings;")
            .unwrap();
        let a = answer(&c, "오늘 뭐 있어?").unwrap();
        assert!(
            a.starts_with("오늘 2026-12-31 (목)에는 등록된 일정과 할 일이 없습니다.\n\n그 전에"),
            "{a}"
        );
    }

    #[test]
    fn overdue_to_dos_do_not_push_out_todays() {
        let c = db();
        for i in 0..35 {
            c.execute(
                "INSERT INTO tasks(title,due_at) VALUES (?1,?2)",
                rusqlite::params![format!("밀린 일 {i}"), format!("2026-11-{:02}", i % 28 + 1)],
            )
            .unwrap();
        }
        let a = answer(&c, "할 일 뭐 있어?").unwrap();
        assert!(a.starts_with("끝내지 않은 할 일은 40건입니다."), "{a}");
        for w in [
            "택배 반품하기",
            "세금 신고서 내기",
            "형광등 갈기",
            "여권 갱신",
        ] {
            assert!(a.contains(w), "{w}\n{a}");
        }
        assert!(a.contains("- 외 10건은 체크리스트 화면에 있습니다."), "{a}");
        assert!(a.find("밀린 일 27") < a.find("형광등 갈기"), "by day: {a}");
    }

    #[test]
    fn a_star_in_a_title_stays() {
        let c = db();
        c.execute_batch(
            "DELETE FROM tasks; INSERT INTO tasks(title) VALUES ('우유*2'),('계란*3');",
        )
        .unwrap();
        let a = answer(&c, "오늘 할 일 뭐야?").unwrap();
        assert!(a.contains("우유＊2") && a.contains("계란＊3"), "{a}");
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
        // However it is typed, one sentence is read.
        for (plain, typed) in [
            (
                "오늘 할 일 뭐야?",
                &[
                    "오늘의 할 일 알려줘",
                    "오늘할일 뭐야?",
                    "오늘해야할일 알려줘",
                    "오늘 할 게 뭐야?",
                    "오늘 할 게 뭐 있어?",
                    "오늘 할 건 뭐야?",
                    "오늘 해야 할 게 뭐야?",
                    "오늘 할 일 알려줄 수 있어?",
                    "오늘 할 일이 뭔가요?",
                    "오늘 할 일이 뭐죠?",
                    "오늘 할 일은 무엇인가요?",
                    "오늘 할 일이 뭐였지?",
                    "오늘 할 일 머야?",
                    "오늘 할 일 모야",
                    "오늘 할 일 목록 보여줘",
                    "오늘 내 할 일 좀 알려주세요",
                ][..],
            ),
            (
                "오늘 할 일은?",
                &["오늘의 할일은?", "오늘 할 일도 알려줘"][..],
            ),
            (
                "내일 일정 뭐야?",
                &[
                    "내일 일정 알려줄 수 있어?",
                    "내일 무슨 일정 있어",
                    "내일 일정 확인해줘",
                    "내일 일정 있는지 알려줘",
                    "내일일정 어떻게 되죠?",
                    "내일 일정 있음?",
                    "내일 일정 있더라?",
                    "내일 일정 보여줄래요?",
                ],
            ),
            (
                "내일 약속 뭐야?",
                &["나 내일 약속 있나요", "나 내일 약속 있나"],
            ),
            (
                "모레 일정 뭐야?",
                &["내일모레 일정 알려줘", "낼모레 일정 뭐임"],
            ),
            ("글피 일정 뭐야?", &["글피 일정 알려줘"]),
            ("1월 일정 뭐야?", &["1월 일정 알려줘"]),
            ("1월 5일 일정 뭐야?", &["1월5일 일정 알려줘"]),
            ("1/5 일정 뭐야?", &["1/5 일정 알려줘"]),
            ("금요일 일정 뭐야?", &["금요일일정 알려줘"]),
            ("토요일 약속 뭐야?", &["토요일약속 있어?"]),
            (
                "이번 주 할 일 뭐야?",
                &["이번주할일 뭐야?", "금주 할 일 알려줘"],
            ),
            (
                "다음 주 할 일 뭐야?",
                &["다음주할일 알려줘", "담주 할일 보여줘"],
            ),
            ("다다음 주 일정 뭐야?", &["다다음주 일정 알려줘"]),
            ("이번 달 할 일 뭐야?", &["이번달할일 알려줘"]),
            (
                "이번 주말 일정 뭐야?",
                &["이번주말일정 알려줘", "이번 주 주말 일정 알려줘"],
            ),
            ("주말 일정 뭐야?", &["주말일정 알려줘"]),
            ("다음 주 월요일 일정 뭐야?", &["담주 월욜 일정 알려줘"]),
            (
                "할 일 뭐야?",
                &["할 일 목록 보여줘", "체크리스트 보여줘", "할 일 있나"],
            ),
            ("일정 뭐야?", &["일정이 뭐죠?", "일정 있나요", "일정 있니"]),
            (
                "남은 할 일 뭐야?",
                &[
                    "할 일 뭐 남았어?",
                    "안 끝난 할 일 알려줘",
                    "할 일 중에 안 한 거 뭐야?",
                    "할 일 남은 거 있어?",
                ],
            ),
            ("오늘 남은 할 일 뭐야?", &["오늘 할 일 남은 거 있어?"]),
            (
                "할 일은?",
                &["그럼 할 일은 뭐 있어?", "할 일도 알려줘", "할 일"],
            ),
            ("일정은?", &["일정도 알려줘", "그리고 일정도"]),
            (
                "오늘 일정이랑 할 일 뭐야?",
                &["오늘 일정하고 할 일 알려줘", "오늘 일정, 할 일 알려줘"],
            ),
            (
                "오늘 뭐 해야 돼?",
                &[
                    "오늘 뭐 해야 할까?",
                    "오늘 뭘 해야 하는지 알려줘",
                    "오늘 뭐해야돼",
                ],
            ),
            (
                "내일 뭐 있어?",
                &["내일 뭐 있더라?", "내일 모있어", "내일 뭐 있는지 알려줘"],
            ),
        ] {
            assert_eq!(routing_text(plain), plain);
            for q in typed {
                assert_eq!(routing_text(q), plain, "{q}");
                let same = |t: &str| asked(t).map(|a| (a.kind, a.both, a.day, a.brief, a.done));
                assert_eq!(same(q), same(plain), "{q}");
                assert!(record_score(&routing_text(q)) >= 4, "{q}");
            }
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
            "내일 할 거 있어",
            "내일 할게 있어",
            "할 일 남았어",
            "이번 일정 뭐야?",
            "다음 일정 뭐야?",
            "체크리스트가 뭐야?",
            "체크리스트 만들어줘",
            "일정 어떻게",
            "할 일 다 끝냈어?",
            "할 일 체크해줘",
            "PT 일정 알려줘",
            "1.5 일정 알려줘",
            "내일 일정 몇 개 남았어?",
            "오늘까지 할 일 뭐야?",
            "이번 달 금요일 일정 알려줘",
            "오늘의집 일정 알려줘",
            "월요일 일정 뭐였지?",
            "3일 일정이 뭐였지?",
            "일정이 뭐였지?",
            "근데 내일 약속 있어",
            "아 내일 약속 있어",
            "그리고 내일 약속도 있어",
            "내일 약속 있음",
            "내일은 내가 약속이 있어",
            "오늘 할 일이 남았어 그리고",
            "무슨 약속?",
            "어떤 일정?",
            "약속?",
        ] {
            assert_eq!(asked(q), None, "{q}");
        }
    }
}
