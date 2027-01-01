//! The chatbot's plan for a record question (a child module of chat.rs, so
//! it uses chat.rs's search functions directly).
//!
//! 1. Which records: the kind of question (`Domain`, from its words) gives
//!    tables in order (`tiers`): spending -> the ledger first, work -> work
//!    items, a day's doings -> diary, daily items, calendar. A table named in
//!    the question goes first. A tier that has nothing hands over to the next.
//! 2. Which words: the user's own words as typed, in every tier. When no row
//!    has them, the values the user set up (expense categories, goal
//!    categories, daily items, projects) that mean the same are tried
//!    (`resolve`): from a small list of related words (`CONCEPTS`: "옷" ->
//!    the user's "의류"), else by meaning with the embedding model
//!    (`LABEL_SETS`). Last, rows of the tables with no such values (goals,
//!    work, calendar, diary...) are compared by meaning (`semantic`).
//! 3. Which days: the message's own, else those of the record question
//!    before (`Prior`), until the user names others or asks for all of them.

use super::*;
use crate::embed::{self, Embed};
use std::cell::RefCell;
use std::collections::HashMap;

/// What kind of record a question is about.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Domain {
    /// Spending: "얼마", "샀", "금액", "사줬".
    Money,
    /// Work items, meetings, projects.
    Work,
    /// Goals.
    Goal,
    /// What was eaten (no amount asked).
    Food,
    /// What the user did, and when: diary, daily items, calendar.
    Daily,
    /// What is still to come: calendar, to-dos, bookings ("내일 일정",
    /// "할 일 뭐 남았어").
    Plan,
}

impl Domain {
    /// Its name in a stored tool entry.
    pub(super) fn key(self) -> &'static str {
        match self {
            Domain::Money => "money",
            Domain::Work => "work",
            Domain::Goal => "goal",
            Domain::Food => "food",
            Domain::Daily => "daily",
            Domain::Plan => "plan",
        }
    }

    fn from_key(k: &str) -> Option<Domain> {
        [
            Domain::Money,
            Domain::Work,
            Domain::Goal,
            Domain::Food,
            Domain::Daily,
            Domain::Plan,
        ]
        .into_iter()
        .find(|d| d.key() == k)
    }
}

/// Words that make a question one about spending.
const MONEY: &[&str] = &[
    "얼마",
    "금액",
    "돈",
    "지출",
    "결제",
    "샀",
    "구매",
    "구입",
    "비용",
    "가격",
    "값",
    "원어치",
    "카드값",
    "식비",
    "소비",
    "환불",
    "할부",
    "사줬",
    "사드렸",
    "사준",
    "사드린",
    "송금",
    "이체",
    "납부",
    "쓴돈",
    "돈썼",
    "얼마썼",
];
/// Words that make a question one about work.
const WORK: &[&str] = &[
    "업무",
    "회의",
    "미팅",
    "프로젝트",
    "보고서",
    "보고",
    "출장",
    "근무",
    "회사",
    "발표",
    "클라이언트",
    "고객사",
    "납품",
    "업체",
    "일했",
];
/// Words that make a question one about goals.
const GOAL: &[&str] = &["목표", "다짐"];

/// "가장 많이 쓴 날", "이번 달엔 덜 썼나": money, unless the message names
/// what else is written or used up.
fn spent_word(t: &str) -> bool {
    crate::literal_regex("(많이|적게|크게|덜|더|조금)(쓴|썼)").is_match(t)
        && ![
            "일기", "메모", "노트", "기록", "글", "단어", "표현", "말을", "쓴말", "앱", "폰",
            "시간", "신경", "휴가", "연차",
        ]
        .iter()
        .any(|k| t.contains(k))
}

/// "산 거", "산 게": bought (alone, "산" may be a mountain).
const BOUGHT: &[&str] = &["산", "산거", "산게", "산건", "산것", "산걸", "샀던"];

/// The kind of record the message asks about, when its words say so.
pub(super) fn signal_of(text: &str, topic: Option<&str>) -> Option<Domain> {
    let t: String = text
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect::<String>()
        .to_lowercase();
    let has = |ks: &[&str]| ks.iter().any(|k| t.contains(k));
    let words = words_of(text);
    let word = |f: &dyn Fn(&str) -> bool| {
        words
            .iter()
            .map(|w| w.trim_end_matches(['?', '？', '.', '!']))
            .any(f)
    };
    if has(GOAL) {
        Some(Domain::Goal)
    } else if has(MONEY) || spent_word(&t) || word(&money_word) || word(&|w| BOUGHT.contains(&w)) {
        Some(Domain::Money)
    } else if about_plans(text) {
        Some(Domain::Plan)
    // "어제 뭐 먹었는지 보고 겹치지 않게": eating, though 보고 is a work word.
    } else if topic == Some("음식")
        || word(&|w| w.starts_with('먹') || w.starts_with("마신") || w.starts_with("마셨"))
    {
        Some(Domain::Food)
    } else if has(WORK) {
        Some(Domain::Work)
    } else {
        None
    }
}

/// The kind of record the message asks about: a day's doings when nothing
/// else is said.
pub(super) fn domain_of(text: &str, topic: Option<&str>) -> Option<Domain> {
    Some(signal_of(text, topic).unwrap_or(Domain::Daily))
}

/// The tables of a kind of question, in the order they are searched.
pub(super) fn tiers(d: Domain) -> &'static [&'static [&'static str]] {
    match d {
        Domain::Money => &[
            &["expenses", "subscriptions"],
            &["diary", "memos", "events", "daily", "tasks"],
            &["work", "meetings", "projects", "goals", "bookings"],
        ],
        Domain::Work => &[
            &["work", "meetings", "projects"],
            &["events", "tasks", "memos", "diary", "bookings"],
            &["expenses", "subscriptions", "goals", "daily"],
        ],
        Domain::Goal => &[
            &["goals"],
            &["diary", "memos", "tasks", "work", "projects", "daily"],
            &[
                "events",
                "meetings",
                "expenses",
                "subscriptions",
                "bookings",
            ],
        ],
        Domain::Food => &[
            &["expenses", "diary", "daily", "memos", "events"],
            &[
                "tasks",
                "bookings",
                "work",
                "meetings",
                "subscriptions",
                "goals",
                "projects",
            ],
        ],
        Domain::Daily => &[
            &["diary", "daily", "events", "memos", "tasks", "bookings"],
            &["work", "meetings", "projects", "goals"],
            &["expenses", "subscriptions"],
        ],
        Domain::Plan => &[
            &["events", "tasks", "bookings"],
            &["meetings", "work", "projects", "memos", "goals"],
            &["diary", "daily", "expenses", "subscriptions"],
        ],
    }
}

/// Words that mean much the same, for matching a user's word to the values
/// they set up. A member of one character matches only that whole word
/// ("옷", "술"), except verb stems (`STEMS`), which match any form ("먹을").
const CONCEPTS: &[&[&str]] = &[
    &[
        "음식",
        "식비",
        "식사",
        "먹",
        "밥",
        "외식",
        "배달",
        "간식",
        "야식",
        "카페",
        "커피",
        "음료",
        "술",
        "식당",
        "디저트",
        "식료품",
        "장보기",
        "마트",
        "편의점",
        "먹거리",
        "먹을거",
        "먹은거",
        "끼니",
        "점심",
        "저녁",
        "아침",
        "치킨",
        "피자",
        "햄버거",
        "버거",
        "빵",
        "케이크",
        "과자",
        "라면",
        "떡볶이",
    ],
    &[
        "의류",
        "옷",
        "패션",
        "신발",
        "운동화",
        "가방",
        "잡화",
        "의복",
        "잠옷",
        "바지",
        "셔츠",
    ],
    &[
        "게임",
        "스팀",
        "닌텐도",
        "플스",
        "플레이스테이션",
        "게임기",
        "과금",
    ],
    &[
        "선물",
        "축의금",
        "조의금",
        "부조",
        "경조사",
        "경조비",
        "사줬",
        "사드렸",
        "사준",
        "기프티콘",
    ],
    &[
        "교통",
        "택시",
        "버스",
        "지하철",
        "기차",
        "ktx",
        "주유",
        "기름",
        "주차",
        "통행료",
        "교통비",
    ],
    &["정기", "구독", "정기결제", "월정액", "멤버십", "구독료"],
    &["취미", "여가", "문화", "영화", "공연", "전시", "도서", "책"],
    &[
        "굿즈",
        "덕질",
        "앨범",
        "포토카드",
        "팬굿즈",
        "콘서트",
        "피규어",
    ],
    &["건강", "운동", "헬스", "병원", "약", "약국", "의료", "진료"],
    &[
        "학습",
        "공부",
        "강의",
        "수업",
        "교육",
        "자격증",
        "시험",
        "인강",
    ],
    &[
        "주거",
        "월세",
        "관리비",
        "공과금",
        "전기",
        "가스",
        "수도",
        "통신",
        "통신비",
        "인터넷",
        "휴대폰",
    ],
    &["생활", "생필품", "생활용품", "세제", "휴지"],
    &["미용", "헤어", "미용실", "네일", "화장품"],
    &["여행", "숙소", "호텔", "항공", "비행기", "숙박"],
];
/// Verb stems among `CONCEPTS`: any word that starts with one matches.
const STEMS: &[&str] = &["먹", "사줬", "사드렸", "사준"];

/// Whether the user's word `w` is the concept word `m`.
fn means(w: &str, m: &str) -> bool {
    if STEMS.contains(&m) {
        return w.starts_with(m);
    }
    let b = bare(w);
    b == m || (m.chars().count() >= 2 && (b.starts_with(m) || w.starts_with(m)))
}

/// Whether a value the user set up (`label`) is the concept word `m`.
fn named(label: &str, m: &str) -> bool {
    let l = label.to_lowercase();
    l == m || (m.chars().count() >= 2 && l.contains(m))
}

/// The values the user set up that `w` means, by `CONCEPTS`. A group with
/// the word itself wins over one with only its start ("운동화" is clothes,
/// not "운동").
fn concept_labels(w: &str, labels: &[String]) -> Vec<String> {
    let b = bare(w);
    let exact: Vec<&[&str]> = CONCEPTS
        .iter()
        .copied()
        .filter(|g| g.iter().any(|m| b == *m || w == *m))
        .collect();
    let groups: Vec<&[&str]> = if exact.is_empty() {
        CONCEPTS
            .iter()
            .copied()
            .filter(|g| g.iter().any(|m| means(w, m)))
            .collect()
    } else {
        exact
    };
    labels
        .iter()
        .filter(|l| !l.contains(w) && groups.iter().any(|g| g.iter().any(|m| named(l, m))))
        .cloned()
        .collect()
}

/// The values the user set up: expense categories and places, goal
/// categories, daily items, projects. Archived ones too (old rows keep them).
fn user_labels(c: &Connection) -> Result<Vec<String>> {
    let mut st = c.prepare(
        "SELECT label FROM option_items WHERE set_key IN ('expense.item','expense.location','goal.category')
         UNION SELECT label FROM daily_presets
         UNION SELECT name FROM projects",
    )?;
    let labels = st
        .query_map([], |r| r.get::<_, Option<String>>(0))?
        .flatten()
        .flatten()
        .map(|l| l.trim().to_string())
        .filter(|l| !l.is_empty())
        .collect();
    Ok(labels)
}

/// The embedding model, loaded on first need (the chat answers without it
/// when it is not installed or fails to load), and the vectors' cache.
pub(super) struct Meaning<'a> {
    load: &'a dyn Fn() -> Option<Box<dyn Embed>>,
    model: std::cell::OnceCell<Option<Box<dyn Embed>>>,
    cache: &'a embed::Cache,
    /// The answer was stopped (checked between batches of rows).
    cancel: &'a AtomicBool,
}

impl<'a> Meaning<'a> {
    pub(super) fn new(
        load: &'a dyn Fn() -> Option<Box<dyn Embed>>,
        cache: &'a embed::Cache,
        cancel: &'a AtomicBool,
    ) -> Self {
        Meaning {
            load,
            model: std::cell::OnceCell::new(),
            cache,
            cancel,
        }
    }

    fn model(&self) -> Option<&dyn Embed> {
        self.model.get_or_init(|| (self.load)()).as_deref()
    }
}

/// One kind of value the user set up, as compared by meaning: named as
/// what it is ("지출 분류: 음식"), with a task saying what is looked for.
/// Bare words score 0.6 to 0.75 against almost any value ("치킨" was closer
/// to the daily item "술 마시기" than to "음식"); named and asked this way,
/// the right value stands out.
struct LabelSet {
    key: &'static str,
    sql: &'static str,
    doc: &'static str,
    task: &'static str,
}

const LABEL_SETS: &[LabelSet] = &[
    LabelSet {
        key: "expense",
        sql: "SELECT label FROM option_items WHERE set_key='expense.item'",
        doc: "지출 분류",
        task:
            "Given a word from a question about spending, find the spending category it belongs to",
    },
    LabelSet {
        key: "goal",
        sql: "SELECT label FROM option_items WHERE set_key='goal.category'",
        doc: "목표 분류",
        task: "Given a word from a question about goals, find the goal category it belongs to",
    },
    LabelSet {
        key: "daily",
        sql: "SELECT label FROM daily_presets",
        doc: "일일 관리 항목",
        task: "Given a word from a question about daily habits, find the daily habit it refers to",
    },
    LabelSet {
        key: "project",
        sql: "SELECT name FROM projects",
        doc: "프로젝트",
        task: "Given a word from a question about work, find the project it belongs to",
    },
];

/// The kinds of value a kind of question is matched against by meaning.
fn sets_of(d: Domain) -> &'static [&'static str] {
    match d {
        Domain::Money | Domain::Food => &["expense"],
        Domain::Goal => &["goal"],
        Domain::Work => &["project"],
        Domain::Daily => &["daily"],
        Domain::Plan => &[],
    }
}

/// How close the closest value must be to the user's word, and how much
/// closer than the next one, to stand for it. Measured on real categories
/// ("치킨" 0.67 to 음식 vs 0.60, "옷" 0.76 vs 0.57; "책" 0.61 vs 0.60 and
/// "택시" 0.51 stay unmatched).
const LABEL_MIN: f32 = 0.6;
const LABEL_GAP: f32 = 0.035;

/// The value that stands for a word, by its closeness to each value of one
/// kind (`LABEL_MIN`, `LABEL_GAP`).
fn pick(scores: &[f32]) -> Option<usize> {
    let mut order: Vec<usize> = (0..scores.len()).collect();
    order.sort_by(|a, b| scores[*b].total_cmp(&scores[*a]));
    let best = *order.first()?;
    let next = order.get(1).map_or(LABEL_MIN, |&i| scores[i]);
    (scores[best] >= LABEL_MIN && scores[best] - next >= LABEL_GAP).then_some(best)
}
/// How close a row must be to the question, and to the best row.
const ROW_MIN: f32 = 0.45;
const ROW_BAND: f32 = 0.06;
/// Rows compared by meaning per table (newest first) and shown.
const ROW_CAP: usize = 600;
const ROW_SHOW: usize = 8;

/// The values the user set up that the user's word `w` stands for: by
/// `CONCEPTS` among all of them (`labels`), else the closest by meaning
/// among the kinds the question is about.
fn labels_for(
    c: &Connection,
    w: &str,
    labels: &[String],
    domain: Domain,
    meaning: Option<&Meaning>,
) -> Result<Vec<String>> {
    let by_word = concept_labels(w, labels);
    if !by_word.is_empty() {
        return Ok(by_word);
    }
    let Some(m) = meaning else {
        return Ok(Vec::new());
    };
    let mut found = Vec::new();
    for set in LABEL_SETS
        .iter()
        .filter(|s| sets_of(domain).contains(&s.key))
    {
        let values: Vec<String> = c
            .prepare(set.sql)?
            .query_map([], |r| r.get::<_, Option<String>>(0))?
            .flatten()
            .flatten()
            .map(|l| l.trim().to_string())
            .filter(|l| !l.is_empty())
            .collect();
        if values.is_empty() {
            continue;
        }
        // Loaded only now: most questions never get here.
        let Some(model) = m.model() else {
            return Ok(Vec::new());
        };
        let items: Vec<(String, String)> = values
            .iter()
            .map(|l| {
                (
                    format!("label:{}:{l}", set.key),
                    format!("{}: {l}", set.doc),
                )
            })
            .collect();
        let vs = embed::vectors(m.cache, model, &items, m.cancel)?;
        let q = model.embed(&[embed::task_text(set.task, w)], false)?;
        let Some(q) = q.first() else {
            continue;
        };
        let scores: Vec<f32> = vs.iter().map(|v| embed::similarity(q, v)).collect();
        if let Some(l) = pick(&scores).map(|i| &values[i]) {
            if !l.contains(w) && !found.contains(l) {
                found.push(l.clone());
            }
        }
    }
    Ok(found)
}

/// The search words with the user's words that no row has replaced by the
/// values they stand for: (arguments, what was done, for the model).
fn resolve(
    c: &Connection,
    ask: &RecordAsk,
    args: &Value,
    meaning: Option<&Meaning>,
) -> Result<Option<Resolved>> {
    let own: Vec<&str> = ask.asked.split_whitespace().collect();
    if own.is_empty() {
        return Ok(None);
    }
    let labels = user_labels(c)?;
    let domain = ask.domain.unwrap_or(Domain::Daily);
    let mut words: Vec<String> = Vec::new();
    let mut said = Vec::new();
    let mut specific = false;
    // The search looks for no more words, and each may cost a run of the
    // embedding model.
    for w in own.iter().take(MAX_WORDS) {
        let found = labels_for(c, w, &labels, domain, meaning)?;
        if found.is_empty() {
            words.push(w.to_string());
        } else {
            // A spending category found by meaning: a thing more often than
            // a kind ("마라탕" -> "음식").
            specific |= ITEMS.contains(&bare(w).as_str())
                || (concept_labels(w, &labels).is_empty()
                    && matches!(domain, Domain::Money | Domain::Food));
            said.push(format!(
                "'{w}' 대신 설정된 분류·항목 '{}'",
                found.join("', '")
            ));
            for l in found {
                if !words.contains(&l) {
                    words.push(l);
                }
            }
        }
    }
    if said.is_empty() {
        return Ok(None);
    }
    // The topic's words stay alternatives beside them.
    for w in query_arg(args).split_whitespace() {
        if !own.contains(&w) && !words.iter().any(|x| x == w) {
            words.push(w.to_string());
        }
    }
    let mut a = args.clone();
    a["query"] = json!(words.join(" "));
    Ok(Some(Resolved {
        args: a,
        said: said.join(", "),
        specific,
    }))
}

/// `query` with each fare word as the thing paid for ("택시비" -> "택시",
/// "커피값" -> "커피"), or None when it has none.
/// Only things whose cost is called so (`FARES`): "관리비" stays as typed,
/// as "관리" would reach "피부 관리".
fn fare_query(query: &str) -> Option<String> {
    let mut changed = false;
    let words: Vec<String> = query
        .split_whitespace()
        .map(|w| {
            match ["비", "값"]
                .iter()
                .find_map(|s| w.strip_suffix(s))
                .filter(|s| FARES.contains(s))
            {
                Some(stem) => {
                    changed = true;
                    stem.to_string()
                }
                None => w.to_string(),
            }
        })
        .collect();
    changed.then(|| words.join(" "))
}

/// Things a payment row names, whose cost is said with 비 or 값
/// ("택시비", "커피값"): `fare_query`.
const FARES: &[&str] = &[
    "택시",
    "버스",
    "지하철",
    "기차",
    "주차",
    "주유",
    "기름",
    "커피",
    "술",
    "밥",
    "점심",
    "저녁",
    "아침",
    "간식",
    "병원",
    "약",
    "학원",
    "미용실",
    "택배",
    "배달",
    "숙박",
    "호텔",
    "영화",
    "책",
    "옷",
    "치킨",
    "피자",
    "과자",
    "꽃",
    "선물",
];

/// The search words with the user's words replaced (`resolve`).
struct Resolved {
    args: Value,
    /// "'옷' 대신 설정된 분류·항목 '의류'".
    said: String,
    /// A word names a thing, not a kind ("햄버거" for "음식"): the
    /// category's rows do not answer it.
    specific: bool,
}

/// Things, not kinds: a category stands in for them only as a total.
const ITEMS: &[&str] = &[
    "치킨",
    "피자",
    "햄버거",
    "버거",
    "빵",
    "케이크",
    "과자",
    "라면",
    "떡볶이",
    "커피",
    "책",
    "운동화",
    "바지",
    "셔츠",
    "잠옷",
    "신발",
    "가방",
    "피규어",
    "앨범",
    "포토카드",
    "택시",
    "버스",
    "지하철",
    "기차",
    "ktx",
    "영화",
    "공연",
    "콘서트",
    "기프티콘",
    "세제",
    "휴지",
    "화장품",
    "호텔",
    "비행기",
];

/// Rows of a stand-in category listed; more are given as a total only.
const RESOLVED_LIST: usize = 20;

/// The result of a search with a stand-in (`Resolved`): the rows when they
/// answer the question, else only each table's count and sum. A small model
/// handed 400 "음식" rows for "햄버거" names one of them a hamburger.
fn resolved_text(r: &Resolved, text: &str, n: usize) -> String {
    if !r.specific && n <= RESOLVED_LIST {
        return format!(
            "질문의 말이 들어간 기록이 없어, {}(으)로 찾은 결과입니다. 기록이 질문과 맞는지 확인하고 답하세요.\n\n{text}",
            r.said
        );
    }
    let heads: Vec<&str> = text
        .lines()
        .filter(|l| !l.starts_with("- ") && !l.trim().is_empty())
        .filter(|l| l.contains("검색"))
        .collect();
    format!(
        "질문의 말이 들어간 기록은 없습니다. 참고로 {} 전체의 건수와 합계입니다(질문한 것만의 금액이 아님):\n{}\n질문이 이 분류 전체를 물은 것이 아니면, 물은 것의 기록은 없다고 답하세요.",
        r.said,
        heads.join("\n")
    )
}

/// The rows of `src` within the question's days, newest first (at most
/// `cap`). Each span on its own ("3일하고 10일"), not the days in between.
pub(super) fn rows_in(
    c: &Connection,
    src: &Source,
    ask: &RecordAsk,
    cap: usize,
) -> Result<Vec<Value>> {
    let mut sql = format!("{} WHERE 1=1", src.select);
    let mut ps: Vec<rusqlite::types::Value> = Vec::new();
    let mut spans = Vec::new();
    for (f, t) in &ask.days {
        ps.push(rusqlite::types::Value::Text(
            t.format("%Y-%m-%d").to_string(),
        ));
        let mut one = format!("{} <= ?{}", src.date, ps.len());
        if !open_start(*f) {
            ps.push(rusqlite::types::Value::Text(
                f.format("%Y-%m-%d").to_string(),
            ));
            one += &format!(" AND {} >= ?{}", src.end, ps.len());
        }
        spans.push(format!("({one})"));
    }
    if !spans.is_empty() {
        sql += &format!(" AND ({})", spans.join(" OR "));
    }
    if src.key == "tasks" && ask.wants_open() {
        sql += &format!(
            " AND coalesce(done_at,'') {} ''",
            if done_tasks(&ask.said) { "<>" } else { "=" }
        );
    }
    if lists_overdue(src, ask) {
        if let Some(t) = ask.today {
            ps.push(rusqlite::types::Value::Text(
                t.format("%Y-%m-%d").to_string(),
            ));
            sql += &format!(
                " AND coalesce(done_at,'') = '' AND coalesce(due_at,'') <> '' AND substr(due_at,1,10) < ?{}",
                ps.len()
            );
        }
    }
    sql += &values::sql(&ask.values, src.key, &mut ps);
    sql += &format!(" ORDER BY {} DESC LIMIT {cap}", src.date);
    db::query_json(c, &sql, &ps)
}

/// `src` holds the to-dos of a question about those past their due date:
/// only these count, not every to-do of the days.
fn lists_overdue(src: &Source, ask: &RecordAsk) -> bool {
    src.key == "tasks" && ask.wants_overdue()
}

/// "가장 많이 쓴 날은 언제야?", "제일 적게 쓴 날": the days by what was spent
/// on each (the biggest first, or the smallest), which no single payment
/// tells. None when no day is asked for.
fn days_by_total(rows: &[Value], ask: &RecordAsk) -> Option<String> {
    let said: String = ask.said.chars().filter(|c| !c.is_whitespace()).collect();
    let day = crate::literal_regex(
        "날(은|이|엔|에|의|을)?($|[^가-힣]|언제|며칠|몇|뭐|얼마|알려|보여|찾)|며칠|몇일",
    )
    .is_match(&said);
    // One payment is asked for, not a day: "제일 비싼 거 언제 샀어?", "제일 크게
    // 쓴 거 언제였지", but not "제일 많이 쓴 건 며칠이야?".
    if crate::literal_regex("비싼|비쌌|큰(거|건|것|게)").is_match(&said)
        || (!day && crate::literal_regex("쓴(거|건|것|게)").is_match(&said))
    {
        return None;
    }
    let least = crate::literal_regex("적게|덜|조금").is_match(&said);
    if !(day || said.contains("언제")) || !(least || ask.by_amount) {
        return None;
    }
    let mut by: std::collections::BTreeMap<String, (i64, usize)> = Default::default();
    for r in rows {
        let day = by.entry(s(r, "d")).or_default();
        day.0 += r["amount"].as_i64().unwrap_or(0);
        day.1 += 1;
    }
    if by.len() < 2 {
        return None;
    }
    let mut days: Vec<(String, (i64, usize))> = by.into_iter().collect();
    // Stable: of equal days the earlier one first.
    if least {
        days.sort_by_key(|d| d.1 .0);
    } else {
        days.sort_by_key(|d| std::cmp::Reverse(d.1 .0));
    }
    let list: Vec<String> = days
        .iter()
        .take(5)
        .map(|(d, (sum, n))| format!("{} {} ({n}건)", with_weekday(d), won(*sum)))
        .collect();
    let order = if least {
        "적은 순, 돈을 쓴 날만"
    } else {
        "큰 순"
    };
    Some(format!("하루에 쓴 합계 ({order}): {}", list.join(", ")))
}

/// "11월이랑 12월 중에 언제 더 썼어?", "올해 달마다 얼마 썼지": what was spent in
/// each month, the newest first. None for a month or less, or for every date with
/// no month asked for.
fn by_month(rows: &[Value], ask: &RecordAsk) -> Option<String> {
    let each = crate::literal_regex(concat!(
        r"달\s?마다|월\s?별|매달|매월|달\s?별|한\s?달에|",
        // "이번 달이랑 지난달 중에 언제 더 썼어?"
        r"(언제|어느\s?달).*(더|덜|많이|적게)|비교|차이",
    ))
    .is_match(&ask.said);
    let mut by: std::collections::BTreeMap<String, (i64, usize)> = Default::default();
    for r in rows {
        let month = by.entry(s(r, "d").chars().take(7).collect()).or_default();
        month.0 += r["amount"].as_i64().unwrap_or(0);
        month.1 += 1;
    }
    let asked: i64 = ask.days.iter().map(|(f, t)| (*t - *f).num_days() + 1).sum();
    if by.len() < 2 || !(each || ask.days.len() > 1 || (45..=366).contains(&asked)) {
        return None;
    }
    let list: Vec<String> = by
        .iter()
        .rev()
        .take(24)
        .map(|(m, (sum, n))| format!("{m} {} ({n}건)", won(*sum)))
        .collect();
    Some(format!("월별 합계: {}", list.join(", ")))
}

/// Any of the words will do, not all of them in a row: "병원이나 약국 간 거", "맥주
/// 막걸리 소주 같은 거".
fn either(ask: &RecordAsk) -> bool {
    let words: Vec<&str> = ask.asked.split_whitespace().collect();
    let or = crate::literal_regex(r"(\p{L}+?)(?:이나|나|\s또는|\s혹은|\s아니면)\s(\p{L}+)");
    let pair = or
        .captures_iter(&ask.said)
        .any(|c| words.contains(&&c[1]) && words.iter().any(|w| c[2].starts_with(w)));
    let listed = crate::literal_regex(r"같은\s?(거|것)(들)?(\s\S+)?\s*[?？]?$").is_match(&ask.said);
    pair || (listed && words.len() > 2)
}

/// Rows of one table a digest lists; the rest are counted.
const DIGEST_ROWS: usize = 8;
/// Over every table ("나 요즘 어때"): fewer rows each, each line cut, so
/// the diary, the daily items and the goals still fit under the question.
const DIGEST_ROWS_ALL: usize = 4;
const DIGEST_LINE: usize = 140;
/// Of the rows with a value the message names ("접수 완료"): those are what
/// was asked for, so more of them.
const VALUE_ROWS: usize = 20;
/// Tables of short rows: asked for alone, as many of them are listed.
const SHORT_ROWS: &[&str] = &["goals", "subscriptions", "tasks", "events"];
/// Rows a digest counts and sums per table: far past `ROW_CAP`, so a year's
/// ledger totals in full; past it the head says the total is partial.
pub(super) const DIGEST_CAP: usize = 50_000;

/// The tables a digest of `ask` covers: the one named, else the first tier
/// of its kind; a day's doings (or no kind): every table.
fn digest_tables(ask: &RecordAsk, named: Option<&'static str>) -> Vec<&'static str> {
    if let Some(t) = named.or(ask.table) {
        return vec![t];
    }
    match ask.domain {
        None | Some(Domain::Daily) => Vec::new(),
        Some(d) => tiers(d).first().map(|t| t.to_vec()).unwrap_or_default(),
    }
}

/// The asked days' records at a glance, for a question with no word to
/// look for ("이번 주 어땠어?", "요즘 돈 어디에 많이 썼어?"): each table's
/// count; the ledger's total, its categories and biggest payments; on how
/// many days each daily item was done; up to `DIGEST_ROWS` rows of each
/// table (newest first; plans soonest first). `only`: the tables (all
/// when empty). Returns (text, rows in all).
fn digest(c: &Connection, ask: &RecordAsk, only: &[&str]) -> Result<(String, usize)> {
    let mut parts = Vec::new();
    let mut all = 0;
    let every = only.is_empty();
    let per = if every {
        DIGEST_ROWS_ALL
    } else if !ask.values.is_empty() || matches!(only, [k] if SHORT_ROWS.contains(k)) {
        VALUE_ROWS
    } else if newest_first(&ask.said) {
        RECORD_ROWS as usize
    } else {
        DIGEST_ROWS
    };
    let mut sum_up = Glance::default();
    // Ids of the to-dos listed by due date, so one also found by the day it
    // was done is counted once.
    let mut seen_tasks: std::collections::HashSet<String> = std::collections::HashSet::new();
    // Over every table, subscriptions stay out: an active one lies on
    // every day, so "오늘 한 일" would list Netflix (measured). Asked for
    // by name or kind, they are `only`.
    for src in SOURCES
        .iter()
        .filter(|s| only.contains(&s.key) || (only.is_empty() && s.key != "subscriptions"))
    {
        let mut rows = rows_in(c, src, ask, DIGEST_CAP)?;
        // Over every table, a goal only from the day it was set: one still
        // running is no part of what "오늘 한 일" lists. Asked for by kind,
        // every goal running in those days.
        if every && src.key == "goals" && !ask.days.is_empty() {
            let day = |d: chrono::NaiveDate| d.format("%Y-%m-%d").to_string();
            let spans: Vec<(String, String)> =
                ask.days.iter().map(|(f, t)| (day(*f), day(*t))).collect();
            rows.retain(|r| {
                let d = s(r, "d");
                spans.iter().any(|(f, t)| *f <= d && d <= *t)
            });
        }
        if rows.is_empty() {
            continue;
        }
        if every {
            sum_up.add(src.key, &rows, ask);
            if src.key == "tasks" {
                seen_tasks.extend(rows.iter().map(|r| s(r, "id")));
            }
        }
        let partial = rows.len() >= DIGEST_CAP;
        if ask.domain == Some(Domain::Plan) {
            rows = soonest_first(src.key, rows, ask.today);
        }
        let n = rows.len();
        all += n;
        let mut head = if lists_overdue(src, ask) {
            format!("기한 지난 할 일: {n}건")
        } else if src.key == "tasks" && ask.wants_open() {
            let which = if done_tasks(&ask.said) {
                "끝낸"
            } else {
                "끝내지 않은"
            };
            format!("{which} 할 일: 모두 {n}건")
        } else if partial {
            format!("{}: 최근 {n}건 기준", src.label)
        } else {
            format!("{}: {n}건", src.label)
        };
        let mut lines: Vec<String> = Vec::new();
        let amount = |r: &Value| r["amount"].as_i64().unwrap_or(0);
        // "상태별로 얼마씩 있어?", "구매 완료랑 접수 완료 금액", "목표 몇 개 중에 몇 개
        // 완료했어?": each on its own.
        let by_state = ask.values.len() > 1 || ask.said.contains("상태") || src.key == "goals";
        if !every && by_state {
            lines.extend(each(src, &rows, "상태", "status"));
        }
        // "현금이랑 카드 각각 얼마야?"
        if !every && values::several_places(&ask.values) {
            lines.extend(each(src, &rows, "구매처", "loc"));
        }
        match src.key {
            "expenses" => {
                head += &format!(", 금액 합계 {}", won(rows.iter().map(amount).sum()));
                let mut by: Vec<(String, i64, usize)> = Vec::new();
                for r in &rows {
                    let k = Some(s(r, "item"))
                        .filter(|k| !k.is_empty())
                        .unwrap_or_else(|| "분류 없음".into());
                    match by.iter_mut().find(|b| b.0 == k) {
                        Some(b) => {
                            b.1 += amount(r);
                            b.2 += 1;
                        }
                        None => by.push((k, amount(r), 1)),
                    }
                }
                by.sort_by_key(|b| std::cmp::Reverse(b.1));
                lines.extend(by_month(&rows, ask));
                lines.extend(days_by_total(&rows, ask));
                if by.len() > 1 {
                    let list: Vec<String> = by
                        .iter()
                        .take(8)
                        .map(|(k, v, n)| format!("{k} {} ({n}건)", won(*v)))
                        .collect();
                    lines.push(format!("분류별 합계: {}", list.join(", ")));
                }
                if n > per && !ask.by_amount && newest_first(&ask.said) {
                    lines.push(format!("최신 순 {}건:", n.min(per)));
                } else if ask.by_amount || n > per {
                    rows.sort_by_key(|r| std::cmp::Reverse(amount(r)));
                    lines.push(format!("금액 큰 순 {}건:", n.min(per)));
                }
            }
            // "목표 총 몇 개고 완료는 몇 개야?"
            "goals" if !ask.values.is_empty() => {
                let (kind, _) = values::kind_and_state(&ask.values);
                let of = values::said(&kind);
                let free = RecordAsk {
                    values: kind,
                    ..ask.clone()
                };
                let n = rows_in(c, src, &free, DIGEST_CAP)?.len();
                head += &format!(" ({} {n}건)", format!("{of} 목표는 모두").trim());
            }
            "subscriptions" => {
                let on = |r: &Value| r["active"].as_i64().unwrap_or(0) != 0;
                let paid: Vec<&Value> = rows.iter().filter(|r| on(r)).collect();
                head += &format!(
                    " (지금 쓰는 것 {}건, 한 달에 {}",
                    paid.len(),
                    won(paid.iter().map(|r| monthly_cost(r)).sum())
                );
                head += &match n - paid.len() {
                    0 => ")".to_string(),
                    off => format!("; 해지한 것 {off}건)"),
                };
                // "해지한 구독 뭐 있어?": those first.
                let stopped = crate::literal_regex("해지|끊은|끊었|취소").is_match(&ask.said);
                rows.sort_by_key(|r| on(r) == stopped);
            }
            "daily" => {
                let mut by: Vec<(String, usize)> = Vec::new();
                // Two notes on one item in a day, or one ticked on two
                // devices, are one day.
                let mut counted: HashSet<(String, String)> = HashSet::new();
                for r in &rows {
                    let done = r["done"].as_i64().unwrap_or(0) != 0
                        || r["done"].as_bool().unwrap_or(false)
                        || !s(r, "value").is_empty();
                    let k = daily_label(r);
                    if !done || !counted.insert((k.clone(), s(r, "d"))) {
                        continue;
                    }
                    match by.iter_mut().find(|b| b.0 == k) {
                        Some(b) => b.1 += 1,
                        None => by.push((k, 1)),
                    }
                }
                if !by.is_empty() {
                    let list: Vec<String> = by.iter().map(|(k, n)| format!("{k} {n}일")).collect();
                    lines.push(format!("항목별 한 날: {}", list.join(", ")));
                }
                // "일일 관리에 등록해 둔 항목 뭐야?": those never done as well.
                if !every {
                    let sql = "SELECT label FROM daily_presets WHERE archived=0 ORDER BY sort, id";
                    let set = db::query_json(c, sql, &[])?;
                    let set: Vec<String> = set.iter().map(|r| s(r, "label")).collect();
                    lines.push(format!("등록한 항목: {}", set.join(", ")));
                }
            }
            _ => {}
        }
        if n > per {
            head += &format!(" ({per}건만 표시)");
        }
        lines.extend(rows.iter().take(per).map(|r| {
            let line = tidy_row(&describe(src, r));
            if every {
                clip(&line, DIGEST_LINE)
            } else {
                line
            }
        }));
        parts.push(format!("{head}\n{}", lines.join("\n")));
    }
    if every {
        let done = tasks_done_in(c, ask)?;
        // Counted too: a day whose only record is a to-do finished then
        // (due another day) still has something to show.
        all += done
            .iter()
            .filter(|r| !seen_tasks.contains(&s(r, "id")))
            .count();
        sum_up.add("tasks_done", &done, ask);
    }
    if let Some(top) = sum_up.text(ask) {
        parts.insert(0, top);
    }
    Ok((parts.join("\n\n"), all))
}

/// What a subscription costs a month; one that is stopped, nothing.
pub(super) fn monthly_cost(r: &Value) -> i64 {
    let amount = r["amount"].as_i64().unwrap_or(0);
    match r["cycle"].as_str() {
        _ if r["active"].as_i64().unwrap_or(0) == 0 => 0,
        Some("yearly") => amount / 12,
        Some("weekly") => amount * 52 / 12,
        _ => amount,
    }
}

/// How many of `rows` have each value of `column` (`name`: what it is called),
/// and their sum for payments. None when they have not two or more.
fn each(src: &Source, rows: &[Value], name: &str, column: &str) -> Option<String> {
    let mut by: Vec<(String, i64, usize)> = Vec::new();
    for r in rows.iter().filter(|r| r.get(column).is_some()) {
        let k = Some(s(r, column))
            .filter(|k| !k.is_empty())
            .unwrap_or_else(|| format!("{name} 없음"));
        let amount = r["amount"].as_i64().unwrap_or(0);
        match by.iter_mut().find(|b| b.0 == k) {
            Some(b) => {
                b.1 += amount;
                b.2 += 1;
            }
            None => by.push((k, amount, 1)),
        }
    }
    by.sort_by_key(|b| std::cmp::Reverse(b.2));
    let list: Vec<String> = by
        .iter()
        .map(|(k, sum, n)| match src.key {
            "expenses" => format!("{k} {} ({n}건)", won(*sum)),
            _ => format!("{k} {n}건"),
        })
        .collect();
    (by.len() > 1).then(|| format!("{name}별: {}", list.join(", ")))
}

/// To-dos finished within `ask`'s first to last day (by `done_on`, the
/// local day of done_at), whatever day they were due or made: "오늘 한
/// 일" holds a to-do due next week but done today.
pub(super) fn tasks_done_in(c: &Connection, ask: &RecordAsk) -> Result<Vec<Value>> {
    let Some(src) = SOURCES.iter().find(|s| s.key == "tasks") else {
        return Ok(Vec::new());
    };
    let sql = format!(
        "SELECT * FROM ({}) WHERE done_on >= ?1 AND done_on <= ?2 ORDER BY done_at DESC LIMIT {ROW_CAP}",
        src.select
    );
    let day = |d: chrono::NaiveDate| rusqlite::types::Value::Text(d.format("%Y-%m-%d").to_string());
    // Each span on its own ("3일하고 10일"): the gap between them is never
    // read, so it can neither show nor crowd out the asked days.
    let mut out: Vec<Value> = Vec::new();
    for (from, to) in &ask.days {
        for r in db::query_json(c, &sql, &[day(*from), day(*to)])? {
            // Spans may overlap: each to-do once.
            if !out.iter().any(|o| o["id"] == r["id"]) {
                out.push(r);
            }
        }
    }
    out.sort_by_key(|r| std::cmp::Reverse(r["done_at"].as_i64().unwrap_or(0)));
    out.truncate(ROW_CAP);
    Ok(out)
}

/// Where an event stands at the time of the question.
#[derive(Debug, PartialEq)]
enum When {
    Over,
    Going,
    Ahead,
    Unknown,
}

/// An event from `start` to `end` ("2026-12-18T10:00", or a day alone
/// for all-day ones; `end` may be empty) against the asked day and time:
/// over only once it has ended, so one still running is not "done".
fn event_when(start: &str, end: &str, ask: &RecordAsk) -> When {
    let Some(today) = ask.today else {
        return When::Unknown;
    };
    let at = |v: &str, last: bool| -> Option<chrono::NaiveDateTime> {
        if let Some(Ok(t)) = v
            .get(..16)
            .map(|t| chrono::NaiveDateTime::parse_from_str(t, "%Y-%m-%dT%H:%M"))
        {
            return Some(t);
        }
        let d = chrono::NaiveDate::parse_from_str(v.get(..10)?, "%Y-%m-%d").ok()?;
        // A day alone lasts the whole day.
        if last {
            d.and_hms_opt(23, 59, 59)
        } else {
            d.and_hms_opt(0, 0, 0)
        }
    };
    let Some(from) = at(start, false) else {
        return When::Unknown;
    };
    let to = at(end, true).unwrap_or(if start.len() > 10 {
        from
    } else {
        at(start, true).unwrap_or(from)
    });
    // No time of day: today's own events cannot be told apart.
    let now = match ask.now {
        Some(n) => today.and_time(n),
        None => {
            return if from.date() > today {
                When::Ahead
            } else if to.date() < today {
                When::Over
            } else {
                When::Unknown
            };
        }
    };
    if from > now {
        When::Ahead
    } else if to > now {
        When::Going
    } else {
        When::Over
    }
}

/// The name of a daily item; a note written on no item has none.
fn daily_label(r: &Value) -> String {
    Some(s(r, "label"))
        .filter(|l| !l.is_empty())
        .unwrap_or_else(|| "메모".into())
}

/// Letters of a daily note a glance keeps.
const GLANCE_NOTE: usize = 60;

/// Items a glance names per line; the rest are counted.
const GLANCE_ITEMS: usize = 8;

/// Payments counted, their total, and each category's total.
type Spent = (usize, i64, Vec<(String, i64)>);

/// The days of a digest over every table, in the words an answer uses:
/// what was done, what is still to come, the to-dos left open and the
/// money spent. A small model handed eleven tables of rows answers "오늘
/// 한 일" with the one row marked 완료 (measured); this it can copy.
#[derive(Default)]
struct Glance {
    done: Vec<String>,
    ahead: Vec<String>,
    /// Events begun and not yet over ("진행 중"), never "한 일".
    going: Vec<String>,
    /// Events with no day to tell them by (no `today`).
    events: Vec<String>,
    open: Vec<String>,
    /// (payments, total, (category, total) biggest first).
    spent: Option<Spent>,
}

impl Glance {
    /// What the rows of table `key` add, newest first as `rows_in` gives
    /// them.
    fn add(&mut self, key: &str, rows: &[Value], ask: &RecordAsk) {
        let one_day = ask.days.len() == 1 && ask.days[0].0 == ask.days[0].1;
        // "12-17 " before an item when the days are more than one.
        let on = |r: &Value| {
            let d = s(r, "d");
            if one_day || d.len() < 10 {
                String::new()
            } else {
                format!("{} ", &d[5..10])
            }
        };
        // A date ("2026-12-18...") within the asked days (any, with none).
        let in_days = |v: &str| {
            v.get(..10)
                .and_then(|d| chrono::NaiveDate::parse_from_str(d, "%Y-%m-%d").ok())
                .is_some_and(|d| {
                    ask.days.is_empty() || ask.days.iter().any(|x| x.0 <= d && d <= x.1)
                })
        };
        let short = |v: &str| {
            if one_day {
                String::new()
            } else {
                v.get(5..10).map(|d| format!("{d} ")).unwrap_or_default()
            }
        };
        for r in rows {
            match key {
                // To-dos finished on the days, found by that day
                // (`tasks_done_in`), whatever day they were due.
                "tasks_done" => {
                    let done_on = s(r, "done_on");
                    if in_days(&done_on) {
                        self.done.push(format!(
                            "{}할 일 '{}' 끝냄",
                            short(&done_on),
                            s(r, "title")
                        ));
                    }
                }
                // To-dos due on the days: only the open ones; the finished
                // come from "tasks_done".
                "tasks" => {
                    let title = s(r, "title");
                    if !s(r, "done_at").is_empty() {
                        continue;
                    } else {
                        let due = s(r, "due_at");
                        let due = due
                            .get(..10)
                            .map(|d| format!(" (마감 {d})"))
                            .unwrap_or_default();
                        self.open.push(format!("{title}{due}"));
                    }
                }
                "daily" => {
                    let done = r["done"].as_i64().unwrap_or(0) != 0
                        || r["done"].as_bool().unwrap_or(false)
                        || !s(r, "value").is_empty();
                    if done {
                        // Stored as the editor's blocks: the words only.
                        let note = rich_plain(&s(r, "note"));
                        let note = note.split_whitespace().collect::<Vec<_>>().join(" ");
                        let item = format!("{}{}", on(r), daily_label(r));
                        if !note.is_empty() {
                            self.done
                                .push(format!("{item}({})", clip(&note, GLANCE_NOTE)));
                        } else if !self.done.contains(&item) {
                            // Once, though ticked on two devices.
                            self.done.push(item);
                        }
                    }
                }
                "work" => {
                    let title = s(r, "title");
                    // Finished by its last day: done only when that day is
                    // one of the asked days.
                    let end = Some(s(r, "end_date"))
                        .filter(|e| !e.is_empty())
                        .unwrap_or_else(|| s(r, "d"));
                    if s(r, "status") == "완료" {
                        if in_days(&end) {
                            self.done.push(format!("{}업무 '{title}'", short(&end)));
                        }
                    } else if !s(r, "status").is_empty() {
                        self.open
                            .push(format!("업무 '{title}' ({})", s(r, "status")));
                    }
                }
                "meetings" => self.done.push(format!("{}회의 '{}'", on(r), s(r, "title"))),
                "events" => {
                    let start = s(r, "start_at");
                    let time = |v: &str| v.get(11..16).map(str::to_string);
                    let at = match (time(&start), time(&s(r, "end_at"))) {
                        (Some(a), Some(b)) => format!(" {a}~{b}"),
                        (Some(a), None) => format!(" {a}"),
                        _ => String::new(),
                    };
                    let place = s(r, "location");
                    let place = if place.is_empty() {
                        place
                    } else {
                        format!(", {place}")
                    };
                    let item = format!("{}'{}'{at}{place}", on(r), s(r, "title"));
                    match event_when(&start, &s(r, "end_at"), ask) {
                        When::Ahead => self.ahead.push(item),
                        When::Going => self.going.push(item),
                        When::Over => self.done.push(format!("일정 {item}")),
                        When::Unknown => self.events.push(item),
                    }
                }
                "expenses" => {
                    let amount = r["amount"].as_i64().unwrap_or(0);
                    let item = Some(s(r, "item"))
                        .filter(|k| !k.is_empty())
                        .unwrap_or_else(|| "분류 없음".into());
                    let (n, total, by) = self.spent.get_or_insert_with(|| (0, 0, Vec::new()));
                    *n += 1;
                    *total += amount;
                    match by.iter_mut().find(|b| b.0 == item) {
                        Some(b) => b.1 += amount,
                        None => by.push((item, amount)),
                    }
                }
                _ => {}
            }
        }
    }

    /// The glance as the digest's first part; None when it holds nothing.
    fn text(mut self, ask: &RecordAsk) -> Option<String> {
        let list = |v: &[String]| {
            let mut s = v
                .iter()
                .take(GLANCE_ITEMS)
                .cloned()
                .collect::<Vec<_>>()
                .join(", ");
            if v.len() > GLANCE_ITEMS {
                s += &format!(" 외 {}건", v.len() - GLANCE_ITEMS);
            }
            s
        };
        let mut lines = Vec::new();
        if !self.done.is_empty() {
            lines.push(format!("- 한 일: {}", list(&self.done)));
        }
        if !self.going.is_empty() {
            lines.push(format!("- 지금 진행 중인 일정: {}", list(&self.going)));
        }
        if !self.ahead.is_empty() {
            // Soonest first: the rows came newest first.
            self.ahead.reverse();
            lines.push(format!("- 아직 남은 일정: {}", list(&self.ahead)));
        }
        if !self.events.is_empty() {
            lines.push(format!("- 일정: {}", list(&self.events)));
        }
        if !self.open.is_empty() {
            lines.push(format!("- 끝내지 않은 할 일: {}", list(&self.open)));
        }
        if let Some((n, total, mut by)) = self.spent {
            by.sort_by_key(|b| std::cmp::Reverse(b.1));
            let top: Vec<String> = by
                .iter()
                .take(4)
                .map(|(k, v)| format!("{k} {}", won(*v)))
                .collect();
            lines.push(format!(
                "- 쓴 돈: {n}건, 합계 {} ({})",
                won(total),
                top.join(", ")
            ));
        }
        if lines.is_empty() {
            return None;
        }
        let when = if ask.days.is_empty() {
            "날짜 무관".to_string()
        } else {
            spans_text(&ask.days)
        };
        let now = match (ask.now, ask.today) {
            (Some(n), Some(t)) if ask.days.iter().any(|d| d.0 <= t && t <= d.1) => {
                format!(", 지금 {} 기준", n.format("%H:%M"))
            }
            _ => String::new(),
        };
        Some(format!("한눈에 보기 ({when}{now}):\n{}", lines.join("\n")))
    }
}

/// Rows of a plan question in the order to read them: open to-dos by due
/// date (none: last), then done ones; events and the rest not over before
/// `today`, soonest first, then the past, latest first. `rows` comes newest
/// first.
pub(super) fn soonest_first(
    key: &str,
    mut rows: Vec<Value>,
    today: Option<chrono::NaiveDate>,
) -> Vec<Value> {
    // An event's or a work item's last day: one under way is not past.
    let day = |r: &Value| {
        let end = Some(s(r, "end_at")).filter(|e| !e.is_empty());
        let end = end.unwrap_or_else(|| s(r, "end_date"));
        s(r, "d").max(end.get(..10).unwrap_or("").to_string())
    };
    let now = today.map(|t| t.format("%Y-%m-%d").to_string());
    if key == "tasks" {
        // Stable sort: within a group the order stays newest first.
        rows.sort_by(|a, b| {
            let rank = |r: &Value| {
                let done = !s(r, "done_at").is_empty();
                let due = s(r, "due_at");
                (done, due.is_empty(), if done { String::new() } else { due })
            };
            rank(a).cmp(&rank(b))
        });
        return rows;
    }
    let Some(now) = now else {
        rows.reverse();
        return rows;
    };
    let (mut ahead, past): (Vec<Value>, Vec<Value>) = rows.into_iter().partition(|r| day(r) >= now);
    ahead.reverse();
    ahead.extend(past);
    ahead
}

/// The paragraph before a digest's rows: `lead` (what was not found, if
/// anything), what the rows are, and the guide to the model, which
/// `rows_answer` leaves out of what the user reads. One place, so the tests
/// read what the app writes.
pub(super) fn digest_head(lead: &str, when: &str) -> String {
    format!(
        "{lead}아래는 {when}의 기록을 종류별로 모은 것입니다. 이 안에서 물은 것에 맞는 내용을 골라 답하고, 맞는 것이 없으면 없다고 짧게 말하세요. 이 안내 문장은 답에 옮기지 않습니다."
    )
}

/// `digest` as a search result: (text, note, arguments), or None when the
/// days have no rows in those tables.
fn digest_result(
    c: &Connection,
    ask: &RecordAsk,
    only: &[&str],
    lead: &str,
) -> Result<Option<(String, String, Value)>> {
    let (body, n) = digest(c, ask, only)?;
    if n == 0 {
        return Ok(None);
    }
    let mut args = ask.args();
    args["query"] = json!("");
    args["digest"] = json!(true);
    if let [t] = only {
        args["table"] = json!(t);
    }
    let when = if ask.days.is_empty() {
        "날짜 무관".to_string()
    } else {
        spans_text(&ask.days)
    };
    let mut head = if ask.wants_overdue() {
        // "~ 2026-12-30의 기록" reads as the day the to-dos were due.
        "아래는 기한 지난 할 일을 모은 것입니다. 이 안내 문장은 답에 옮기지 않습니다.".to_string()
    } else if !ask.values.is_empty() {
        let of = if ask.days.is_empty() {
            "전체 기간"
        } else {
            &when
        };
        format!(
            "{lead}{of}의 {} 기록 중 {} 것을 모두 찾은 결과입니다.",
            only.first().and_then(|t| source(t)).map_or("", |s| s.label),
            values::said(&ask.values)
        )
    } else {
        digest_head(lead, &when)
    };
    if body.starts_with("한눈에 보기") {
        head += " 한 일·남은 일정·쓴 돈을 물으면 맨 위 '한눈에 보기'를 바탕으로 답하세요.";
    }
    Ok(Some((format!("{head}\n\n{body}"), format!("{n}건"), args)))
}

/// A row's line without its id and date: what it says, for the model to
/// compare with the question.
fn content(line: &str) -> String {
    line.split(" | ").skip(1).collect::<Vec<_>>().join(" | ")
}

/// Rows of the tables `only` closest in meaning to the message: (text for
/// the model, rows). None when the model is missing or nothing is close.
fn semantic(
    c: &Connection,
    ask: &RecordAsk,
    meaning: &Meaning,
    only: &[&str],
) -> Result<Option<(String, usize)>> {
    let Some(model) = meaning.model() else {
        return Ok(None);
    };
    let mut lines: Vec<(&Source, String, i64)> = Vec::new();
    for src in SOURCES.iter().filter(|s| only.contains(&s.key)) {
        for r in rows_in(c, src, ask, ROW_CAP)? {
            let line = describe(src, &r);
            let amount = if src.key == "expenses" {
                r["amount"].as_i64().unwrap_or(0)
            } else {
                0
            };
            lines.push((src, line, amount));
        }
    }
    if lines.is_empty() {
        return Ok(None);
    }
    let items: Vec<(String, String)> = lines
        .iter()
        .map(|(src, line, _)| {
            let id = line.split_whitespace().next().unwrap_or("").to_string();
            (format!("{}:{id}", src.key), content(line))
        })
        .collect();
    let vs = embed::vectors(meaning.cache, model, &items, meaning.cancel)?;
    let q = model.embed(std::slice::from_ref(&ask.said), true)?;
    let Some(q) = q.first() else {
        return Ok(None);
    };
    let mut scored: Vec<(f32, usize)> = vs
        .iter()
        .enumerate()
        .map(|(i, v)| (embed::similarity(q, v), i))
        .collect();
    scored.sort_by(|a, b| b.0.total_cmp(&a.0));
    let best = scored.first().map_or(0.0, |s| s.0);
    let keep: Vec<usize> = scored
        .iter()
        .take_while(|(s, _)| *s >= ROW_MIN && *s >= best - ROW_BAND)
        .take(ROW_SHOW)
        .map(|(_, i)| *i)
        .collect();
    if keep.is_empty() {
        return Ok(None);
    }
    let mut parts = Vec::new();
    for src in SOURCES.iter().filter(|s| only.contains(&s.key)) {
        let mine: Vec<&(&Source, String, i64)> = keep
            .iter()
            .map(|&i| &lines[i])
            .filter(|l| l.0.key == src.key)
            .collect();
        if mine.is_empty() {
            continue;
        }
        let mut head = format!("{} 검색 (뜻으로): {}건", src.label, mine.len());
        if src.key == "expenses" {
            head += &format!(", 금액 합계 {}", won(mine.iter().map(|l| l.2).sum()));
        }
        let body: Vec<String> = mine.iter().map(|l| tidy_row(&l.1)).collect();
        parts.push(format!("{head}\n{}", body.join("\n")));
    }
    Ok(Some((
        format!(
            "질문의 말이 그대로 들어간 기록이 없어, 뜻이 가까운 기록을 찾은 결과입니다. 질문과 맞는 기록만 골라 답하고, 맞는 것이 없으면 없다고 답하세요.\n\n{}",
            parts.join("\n\n")
        ),
        keep.len(),
    )))
}

/// Tables whose rows are compared by meaning: those with no values set up
/// to match a word against (the ledger has its categories, daily items
/// their names), and few enough rows to embed on a phone.
const MEANING_TABLES: &[&str] = &[
    "goals", "work", "meetings", "projects", "events", "tasks", "memos", "diary", "bookings",
];

/// The record search for `ask`, by the plan above. Returns (text for the
/// model, note, the arguments used). A month's payments, or a question
/// with only a table's name or no words: every table at once, as
/// `search_ask` does.
pub(super) fn search_plan(
    c: &Connection,
    ask: &RecordAsk,
    meaning: Option<&Meaning>,
) -> Result<(String, String, Value)> {
    let (mut text, mut note, mut args) = plan(c, ask, meaning)?;
    // "이번달 목표 150 넘은거아님?", "나 이번달 좀 막쓰나?": the spending and the
    // goal it is set against side by side.
    let check = goal_check(&ask.said);
    if !check.is_empty() && !ask.days.is_empty() && ask.exact.is_none() && ask.values.is_empty() {
        let mut bare_ask = ask.clone();
        bare_ask.query.clear();
        bare_ask.asked.clear();
        bare_ask.topic = None;
        if args["digest"] == json!(true) {
            // A digest of the days: only those tables. Over every table the
            // goal is one short line among the day's plans and work, and
            // the models answered with those (measured). What the digest
            // said first ("질문의 말('넘은거아님')이 그대로 들어간 기록은
            // 없습니다. 참고로 ") stays.
            let lead = text
                .split_once("아래는 ")
                .map(|(l, _)| l)
                .filter(|l| l.ends_with("참고로 "))
                .unwrap_or("")
                .to_string();
            if let Some(r) = digest_result(c, &bare_ask, check, &lead)? {
                (text, note, args) = r;
            }
        } else {
            // Rows found by the words: the tables they leave out after them.
            // The spending by the same words ("택시 목표 넘었어?": the taxi
            // rides), never every payment, whose total would read as theirs.
            for key in check {
                let Some(src) = SOURCES.iter().find(|s| s.key == *key) else {
                    continue;
                };
                if text.lines().any(|l| l.starts_with(src.label)) {
                    continue;
                }
                if *key == "expenses" {
                    let (found, n, _) =
                        search_days_in(c, &args, &ask.days, ask.topic.is_none(), &[key])?;
                    if n != "0건" {
                        let body = found.split_once("\n\n").map_or(found.as_str(), |b| b.1);
                        text += &format!("\n\n{body}");
                        continue;
                    }
                    // No payment has the words ("저축 목표 달성 가능?"): every
                    // payment of the days, said to be that.
                    let (body, n) = digest(c, &bare_ask, &[key])?;
                    if n > 0 {
                        text += &format!(
                            "\n\n질문의 말이 들어간 지출은 없어, 그 기간의 지출 전체를 함께 보입니다.\n{body}"
                        );
                    }
                    continue;
                }
                let (body, n) = digest(c, &bare_ask, &[key])?;
                if n > 0 {
                    text += &format!("\n\n{body}");
                }
            }
        }
    }
    // "메가커피 다이소 얼마 썼어" with 다이소 in no record: the rows found by the
    // other words are not an answer about it. Only a name-like word is
    // said ("다이소", not "근데", "한참", "떨려"): the rest is how people
    // talk, and a line on it would only be copied into the answer.
    let names: Vec<String> = ask
        .missing
        .iter()
        .filter(|w| name_like(w))
        .map(|w| format!("'{w}'"))
        .collect();
    if names.is_empty() {
        return Ok((text, note, args));
    }
    Ok((
        format!("참고로 질문의 말 중 {}은(는) 어떤 기록에도 없어 빼고 찾았습니다. 아래 기록에 없는 것은 기록이 없다고 답하세요.\n\n{text}", names.join(", ")),
        note,
        args,
    ))
}

/// The tables a question that checks a goal needs side by side: spending
/// against a goal ("목표 150 넘은거아님?", "막쓰나?", "예산 남았어?") needs
/// both; whether a goal is kept ("주3회 목표 지키고 있나") needs the daily
/// records too. None for other questions.
fn goal_check(said: &str) -> &'static [&'static str] {
    let t: String = said.chars().filter(|c| !c.is_whitespace()).collect();
    let has = |ks: &[&str]| ks.iter().any(|k| t.contains(k));
    let goal = has(GOAL) || t.contains("예산");
    let money = has(&[
        "넘", "초과", "오버", "지출", "돈", "썼", "쓴", "소비", "만원", "예산", "저축", "절약",
    ]);
    // "많이 썼어" alone may be writing ("일기 어떤 얘기 많이 썼어"), and "젤
    // 많이 쓴 데" asks for the biggest, not whether it is too much.
    let overspent = has(&["막쓰", "막썼", "과소비", "펑펑", "아껴", "절약"])
        || (has(&["많이쓰", "많이썼", "너무쓰", "너무썼"])
            && has(&["돈", "지출", "소비", "카드", "결제"])
            && !has(&["제일", "젤", "가장"]));
    let kept = has(&[
        "지키",
        "지켜",
        "달성",
        "잘하",
        "하고있",
        "되고있",
        "어떻게되",
    ]);
    if (goal && money) || overspent {
        &["expenses", "goals"]
    } else if goal && kept {
        &["goals", "daily"]
    } else {
        &[]
    }
}

/// A word that looks like the name of a thing ("다이소", "와이파이"), not
/// the way a sentence ends ("넘은거아님", "죽겠네") or a short one.
fn name_like(w: &str) -> bool {
    const ENDS: &str = "다요네지고임음됨듯거게냐나래까야어아해죠바남함셈걸데더라면서님둔는은던별쥬";
    w.chars().count() >= 3 && w.chars().last().is_some_and(|e| !ENDS.contains(e))
}

fn plan(
    c: &Connection,
    ask: &RecordAsk,
    meaning: Option<&Meaning>,
) -> Result<(String, String, Value)> {
    // The model's own search again: its arguments as they were, made as
    // the tool makes it.
    if let Some(args) = &ask.exact {
        let mut args = args.clone();
        if ask.by_amount {
            args["order"] = json!("amount");
        }
        let (text, note) = search_records_in(c, &args, true)?;
        return Ok((text, note, args));
    }
    // "AI 관련 목표": the goals first, searched for "AI".
    // "그때 기분 어땠는지": 기분 names a field every diary row has (its
    // label is not searched), not a word to look for.
    let table_word = |w: &str| {
        source(w).is_some() || GENERIC.contains(&w) || ["기분", "내용", "금액"].contains(&w)
    };
    // "기분은 대체로 어땠는데": the mood is in the diary only.
    let named = ask.query.split_whitespace().find_map(source).or_else(|| {
        ask.query
            .split_whitespace()
            .any(|w| w == "기분")
            .then(|| source("일기"))
            .flatten()
    });
    let without = |s: &str| {
        s.split_whitespace()
            .filter(|w| !table_word(w))
            .collect::<Vec<_>>()
            .join(" ")
    };
    let mut own_ask = ask.clone();
    own_ask.query = without(&ask.query);
    own_ask.asked = without(&ask.asked);
    if let Some(named) = ask.values.first() {
        return plan_values(c, &own_ask, named.value.field.table);
    }
    // No word to look for ("이번 주 어땠어?", "지출 정리해 줘", "내일 일정"):
    // the days at a glance, in the tables of the kind asked about, else in
    // all of them. With neither days nor a kind there is nothing to show.
    if own_ask.query.is_empty() && own_ask.topic.is_none() {
        let only = digest_tables(&own_ask, named.map(|s| s.key));
        if !own_ask.days.is_empty() || !only.is_empty() {
            if let Some(r) = digest_result(c, &own_ask, &only, "")? {
                return Ok(r);
            }
            if own_ask.wants_open() {
                let none = match done_tasks(&own_ask.said) {
                    true => "끝낸 할 일은 없습니다.",
                    false => "끝내지 않은 할 일은 없습니다.",
                };
                return Ok((none.into(), "0건".into(), own_ask.args()));
            }
            if own_ask.wants_overdue() {
                // Days named: there may be others, due before them.
                let named = own_ask.days.first().is_some_and(|d| !open_start(d.0));
                let none = if named {
                    "물은 기간에 마감이었던 할 일 중 끝내지 않은 것은 없습니다."
                } else {
                    "기한이 지났는데 끝내지 않은 할 일은 없습니다."
                };
                return Ok((none.into(), "0건".into(), own_ask.args()));
            }
            if !only.is_empty() && !own_ask.days.is_empty() {
                let lead = "물은 종류의 기록은 그 기간에 없습니다. 참고로 ";
                if let Some(r) = digest_result(c, &own_ask, &[], lead)? {
                    return Ok(r);
                }
            }
        }
    }
    let Some(domain) = own_ask
        .domain
        .filter(|_| own_ask.table.is_none() && !own_ask.query.is_empty())
    else {
        return search_ask(c, ask);
    };
    let ask = &own_ask;
    let mut order: Vec<Vec<&str>> = named.map(|s| vec![s.key]).into_iter().collect();
    // "넷플릭스 구독료 얼마 냈어": the payments as well.
    let paid = crate::literal_regex("냈|썼|총|지금까지").is_match(&ask.said);
    if let Some(first) = order
        .first_mut()
        .filter(|o| paid && **o == ["subscriptions"])
    {
        first.push("expenses");
    }
    if !ask.named_in.is_empty() {
        order.push(ask.named_in.clone());
    }
    for tier in tiers(domain) {
        let rest: Vec<&str> = tier
            .iter()
            .copied()
            .filter(|k| !order.iter().flatten().any(|o| o == k))
            .collect();
        if !rest.is_empty() {
            order.push(rest);
        }
    }
    let own = ask.asked.split_whitespace().count();
    let mut args = ask.args();
    // "병원비 약값 나간 거", "별다방 도넛 합쳐서 얼마": of each, unless a row has
    // them all.
    let added = crate::literal_regex(
        r"합쳐|합치|합해|둘\s?다|\p{L}(비|값|료)(랑|이랑|하고)?\s\p{L}+(비|값|료)(\s|$)",
    );
    let each = ask.topic.is_none() && own > 1 && added.is_match(&ask.said) && {
        let every: Vec<&str> = order.iter().flatten().copied().collect();
        search_days_in(c, &args, &ask.days, true, &every)?.2 < own
    };
    let narrow = ask.topic.is_none() && !each && !either(ask);
    // A row must have all of the user's words to end the search; a topic's
    // words are alternatives, as are those of `either`.
    let need = if narrow { own.max(1) } else { 1 };
    // A topic with the user's own names for it ("외식", "배달" for food).
    if let Some(t) = ask.topic {
        let mut words: Vec<String> = query_arg(&args)
            .split_whitespace()
            .map(str::to_string)
            .collect();
        for l in concept_labels(t, &user_labels(c)?) {
            if !words.contains(&l) {
                words.push(l);
            }
        }
        args["query"] = json!(words.join(" "));
    }
    // The user's words as typed, in every tier, before any value stands in
    // for them: a row that has "치킨" beats every row of the category "음식".
    let mut partial: Option<(usize, String, String)> = None;
    // Tiers with every word, in order. A few rows in the first ("택시": one
    // goal) leave the next tiers in too (the taxi rides in the ledger).
    // Only for a thing with no kind said: a category's words ("먹") or a
    // kind asked about ("지출") already say where to look.
    // A table named ("일기에서 엄마 얘기") is a kind said too.
    let open_kind = ask.topic.is_none() && domain == Domain::Daily && named.is_none();
    let mut hits: Vec<(String, usize)> = Vec::new();
    for tier in &order {
        let found: usize = hits.iter().map(|h| h.1).sum();
        if !hits.is_empty() && (!open_kind || found >= FEW_HITS) {
            break;
        }
        let (text, note, best) = search_days_in(c, &args, &ask.days, narrow, tier)?;
        if note != "0건" {
            if best >= need {
                hits.push((text, count_of(&note)));
                continue;
            }
            if partial.as_ref().is_none_or(|p| best > p.0) {
                partial = Some((best, text, note));
            }
        }
    }
    if !hits.is_empty() {
        let total: usize = hits.iter().map(|h| h.1).sum();
        // "영어 공부에 쓴 돈": only a goal has the words.
        let unpaid = domain == Domain::Money
            && named.is_none()
            && ask.named_in.is_empty()
            && !hits[0].0.contains("가계부")
            && !hits[0].0.contains("정기 결제");
        let lead = if unpaid {
            format!(
                "가계부와 정기 결제에는 '{}' 기록이 없습니다. 아래는 다른 기록에서 찾은 것입니다.\n\n",
                ask.asked
            )
        } else {
            String::new()
        };
        let text = hits
            .into_iter()
            .enumerate()
            .map(|(i, (t, _))| match t.split_once("\n\n") {
                // One head for all: "기록에서 검색한 결과입니다."
                Some((_, body)) if i > 0 => body.to_string(),
                _ => t,
            })
            .collect::<Vec<_>>()
            .join("\n\n");
        return Ok((format!("{lead}{text}"), format!("{total}건"), args));
    }
    // A question of its own ("콰삭킹 누구한테 사줬지?") with days only from
    // the question before: its words at any date come before a category
    // stand-in within those days, which would answer something else.
    if ask.carried && !ask.follow_up && own > 0 {
        let mut wide = args.clone();
        if let Some(o) = wide.as_object_mut() {
            o.remove("from");
            o.remove("to");
        }
        for tier in &order {
            let (text, note, best) = search_days_in(c, &wide, &[], narrow, tier)?;
            if note != "0건" && best >= need {
                let when = spans_text(&ask.days);
                return Ok((
                    format!("앞 질문의 기간({when})에는 맞는 기록이 없어, 날짜와 상관없이 찾은 결과입니다. 기록에 적힌 날짜를 확인하고 답하세요.\n\n{text}"),
                    note,
                    wide,
                ));
            }
        }
    }
    // "택시비" no row has: the ledger's rows name the ride ("출근 택시"). Only
    // after the word as typed found nothing, and only in the ledger, so
    // "관리비" does not reach "프로젝트 관리".
    if let Some(fares) = fare_query(&query_arg(&args)) {
        let mut a = args.clone();
        a["query"] = json!(fares);
        let (text, note, best) = search_days_in(c, &a, &ask.days, narrow, &["expenses"])?;
        if note != "0건" && best >= need {
            return Ok((
                format!("질문의 말('{}')이 그대로 들어간 기록이 없어 '{fares}'(으)로 가계부를 찾은 결과입니다. 물은 것과 맞는 기록만 골라 답하세요.\n\n{text}", query_arg(&args)),
                note,
                a,
            ));
        }
    }
    // "별다방 커피" when no row has both: the shop's rows, not every payment of
    // the category that stands for 커피.
    let thing = |w: &str| !a_kind(w) && source(w).is_none();
    if let Some((1, _, _)) = partial
        .as_ref()
        .filter(|_| ask.asked.split_whitespace().any(thing))
    {
        if let Some((lead, Some((text, note, a)))) = in_part(c, ask, &args, &order, 1)? {
            return Ok((format!("{lead}\n\n{text}"), note, a));
        }
    }
    if let Some(r) = resolve(c, ask, &args, meaning)? {
        for tier in &order {
            let (text, note, _) = search_days_in(c, &r.args, &ask.days, false, tier)?;
            let n: usize = note.trim_end_matches('건').parse().unwrap_or(0);
            if n > 0 {
                return Ok((resolved_text(&r, &text, n), note, r.args));
            }
        }
    }
    // By meaning, over those tables at once: closeness is comparable across
    // them, and a weak match in an early table must not hide a close one in
    // a later.
    if own > 0 {
        if let Some(m) = meaning {
            let all: Vec<&str> = order
                .iter()
                .flatten()
                .copied()
                .filter(|k| MEANING_TABLES.contains(k))
                .collect();
            if let Some((text, n)) = semantic(c, ask, m, &all)? {
                let mut a = args.clone();
                a["by_meaning"] = json!(true);
                return Ok((text, format!("{n}건"), a));
            }
        }
    }
    if let Some((best, text, note)) = partial {
        return Ok(match in_part(c, ask, &args, &order, best)? {
            Some((lead, Some((text, note, a)))) => (format!("{lead}\n\n{text}"), note, a),
            Some((lead, None)) => (format!("{lead}\n\n{text}"), note, args),
            None => (text, note, args),
        });
    }
    // A follow-up keeps the days it was given ("옷은?" after "이번 달
    // 식비"): nothing in them is the answer, not rows of other dates. Those
    // days at a glance go with it: the words may be the user's way of
    // saying something the rows put otherwise ("회식도 포함된 거야?").
    if ask.follow_up && ask.carried {
        let none = format!(
            "앞 질문의 기간({})에는 '{}'에 맞는 기록이 없습니다.",
            spans_text(&ask.days),
            ask.asked
        );
        let only = digest_tables(ask, named.map(|s| s.key));
        let lead = format!("{none} 참고로 ");
        return Ok(digest_result(c, ask, &only, &lead)?.unwrap_or((none, "0건".into(), args)));
    }
    // Nothing anywhere: the dates may be read wrong (`search_ask` widens them).
    let (text, note, args) = search_ask(c, ask)?;
    if note != "0건" || ask.days.is_empty() {
        return Ok((text, note, args));
    }
    // The words are in no row: the days at a glance, said so, rather than
    // only "없음" for a question those rows may still answer.
    let only = digest_tables(ask, named.map(|s| s.key));
    let lead = format!(
        "질문의 말('{}')이 그대로 들어간 기록은 없습니다. 참고로 ",
        ask.asked
    );
    Ok(digest_result(c, ask, &only, &lead)?.unwrap_or((text, note, args)))
}

/// (text, note, arguments) of a search.
type Searched = (String, String, Value);

/// What to say before rows that have only some of the user's words ("김밥천국
/// 라면": no row has both), and, when they have one word each, the rows of the
/// word fewest have, which says the most. None for a single word. `order`: the
/// tables, as `plan` searched them; `best`: the most words a row has.
fn in_part(
    c: &Connection,
    ask: &RecordAsk,
    args: &Value,
    order: &[Vec<&str>],
    best: usize,
) -> Result<Option<(String, Option<Searched>)>> {
    let words: Vec<&str> = ask.asked.split_whitespace().take(MAX_WORDS).collect();
    if words.len() < 2 || ask.topic.is_some() {
        return Ok(None);
    }
    let none = format!(
        "'{}'이(가) 모두 들어간 기록은 없습니다.",
        words.join("', '")
    );
    if best > 1 {
        let lead =
            format!("{none} 아래는 그중 일부만 들어간 기록이니, 물은 것과 맞을 때만 쓰세요.");
        return Ok(Some((lead, None)));
    }
    let mut each: Vec<(&str, usize, Searched)> = Vec::new();
    for w in words {
        let mut a = args.clone();
        a["query"] = json!(w);
        for tier in order {
            let (text, note, _) = search_days_in(c, &a, &ask.days, false, tier)?;
            if note != "0건" {
                each.push((w, count_of(&note), (text, note, a)));
                break;
            }
        }
    }
    let counts: Vec<String> = each
        .iter()
        .map(|e| format!("'{}' {}건", e.0, e.1))
        .collect();
    // A kind of thing ("커피") says less than a name.
    let Some((w, _, found)) = each.into_iter().min_by_key(|e| (a_kind(e.0), e.1)) else {
        return Ok(None);
    };
    let lead = format!(
        "{none} 하나씩 찾으면 {}입니다. 아래는 '{w}'의 기록이니, 물은 것과 맞을 때만 쓰세요.",
        counts.join(", ")
    );
    Ok(Some((lead, Some(found))))
}

/// The search for the values a message names ("접수 완료 상태인 금액"): the rows
/// of `table` that have them, every one counted and summed. Other words of
/// the message choose among those; the days asked about, when nothing is in
/// them, give way to every date. Either is said.
fn plan_values(
    c: &Connection,
    ask: &RecordAsk,
    table: &'static str,
) -> Result<(String, String, Value)> {
    let only = [table];
    let mut lead = String::new();
    if !ask.query.is_empty() {
        let args = ask.args();
        let (text, note, _) = search_days_in(c, &args, &ask.days, ask.topic.is_none(), &only)?;
        if note != "0건" {
            return Ok((text, note, args));
        }
        // "접수 완료된 다이소 금액" when 다이소 is in another state: its rows,
        // as they are.
        let mut free = args.clone();
        if let Some(o) = free.as_object_mut() {
            o.remove("values");
        }
        let (text, note, _) = search_days_in(c, &free, &ask.days, ask.topic.is_none(), &only)?;
        let what = values::said(&ask.values);
        if note != "0건" {
            return Ok((
                format!("'{}' 기록 중 {what} 것은 없습니다. 참고로 그와 상관없이 찾은 결과입니다.\n\n{text}", ask.asked),
                note,
                free,
            ));
        }
        if !ask.asked.is_empty() {
            lead = format!(
                "'{}'이(가) 들어간 기록은 그 가운데 없습니다. 참고로 ",
                ask.asked
            );
        }
    }
    if let Some(r) = digest_result(c, ask, &only, &lead)? {
        return Ok(r);
    }
    let what = values::said(&ask.values);
    if !ask.days.is_empty() {
        let wide = RecordAsk {
            days: Vec::new(),
            from: None,
            to: None,
            ..ask.clone()
        };
        let lead = format!(
            "{}에는 {what} 기록이 없습니다. 참고로 ",
            spans_text(&ask.days)
        );
        if let Some(r) = digest_result(c, &wide, &only, &lead)? {
            return Ok(r);
        }
    }
    Ok((format!("{what} 기록이 없습니다."), "0건".into(), ask.args()))
}

/// Spans as shown, joined: "2026-12-01 ~ 2026-12-16, 2026-12-20".
fn spans_text(days: &[Days]) -> String {
    days.iter()
        .map(|&s| span_text(s))
        .collect::<Vec<_>>()
        .join(", ")
}

/// The record question before, as its answer's tool entry kept it: what a
/// follow-up leaves out is taken from it.
#[derive(Debug, Clone, Default, PartialEq)]
pub(super) struct Prior {
    query: String,
    asked: String,
    topic: Option<&'static str>,
    domain: Option<Domain>,
    days: Vec<Days>,
    /// The table it was made in, if one.
    table: Option<&'static str>,
    /// How it was searched (`RecordAsk`'s fields of the same names), for
    /// making the same search again.
    carried: bool,
    follow_up: bool,
    exact: Option<Value>,
    said: String,
    by_amount: bool,
    values: Vec<values::Named>,
    phrases: Vec<String>,
    named_in: Vec<&'static str>,
    /// Answers since it: 0 when it is the answer right before.
    age: usize,
}

impl Prior {
    /// About a meeting's or a memo's text, which may have things to do in it:
    /// not "노트북 얼마 주고 샀지?" and not "오늘 회의 있어?".
    fn of_notes(&self) -> bool {
        let t: String = self.said.chars().filter(|c| !c.is_whitespace()).collect();
        let t = crate::literal_regex("노트북|메모리|회의(비|실)").replace_all(&t, "");
        let whether = crate::literal_regex(
            "(회의|미팅)(가|이|은|는|도|일정)?(뭐|또|더|몇개)?(있(어|나|냐|니|지)|없|잡혀|잡힌|몇시|언제)",
        );
        !matches!(self.domain, Some(Domain::Plan | Domain::Money))
            && ["회의", "미팅", "메모", "노트"]
                .iter()
                .any(|k| t.contains(k))
            && !whether.is_match(&t)
    }

    /// The days a plain list question goes on with ("할 일은?"). A period of
    /// "이번 주 지출" was read up to today: for plans it is the whole week. Days
    /// nobody named, and the time gone by, are no days to list plans for.
    fn plan_days(&self, today: chrono::NaiveDate) -> Vec<Days> {
        let read = record_spans(&self.said, today);
        if read.is_empty() && !self.carried && self.exact.is_none() {
            return Vec::new();
        }
        let plan = self.domain == Some(Domain::Plan);
        // "이번 주 지출", "식비는?" on a Monday: the week as far as it went.
        if self.carried && !plan && read.is_empty() && self.days == [(today, today)] {
            return Vec::new();
        }
        // Made longer, never moved: "5일 식비" is the 5th gone by.
        let whole = record_spans(&format!("{} 일정", self.said), today);
        let same_start = whole.iter().map(|d| d.0).eq(self.days.iter().map(|d| d.0));
        let mut days = if !self.carried && read == self.days && same_start {
            whole
        } else {
            self.days.clone()
        };
        // "최근 지출": a month gone by, up to today. "올해 지출": no list.
        let gone = |d: &Days| d.0 < today && d.1 == today && !self.said.contains("이번");
        days.retain(|d| plan || !(gone(d) || (d.1 - d.0).num_days() > 31));
        // "금요일까지 할 일": from today on.
        days.retain(|d| !open_start(d.0) || d.1 >= today);
        for d in days.iter_mut().filter(|d| open_start(d.0)) {
            d.0 = today;
        }
        days
    }

    /// The search itself again ("다시 알려줘"): every field as it was, so
    /// the plan takes the same steps (and the model's own search, `exact`,
    /// is made with its arguments only).
    fn repeat(&self, today: chrono::NaiveDate) -> RecordAsk {
        RecordAsk {
            today: Some(today),
            query: self.query.clone(),
            asked: self.asked.clone(),
            topic: self.topic,
            table: self.table,
            from: self.days.first().map(|d| d.0),
            to: self.days.last().map(|d| d.1),
            days: self.days.clone(),
            domain: self.domain,
            carried: self.carried,
            follow_up: self.follow_up,
            exact: self.exact.clone(),
            said: self.said.clone(),
            by_amount: self.by_amount,
            values: self.values.clone(),
            phrases: self.phrases.clone(),
            named_in: self.named_in.clone(),
            ..RecordAsk::default()
        }
    }
}

/// What a tool entry keeps of `ask` (read back by `prior_in`).
pub(super) fn ask_json(ask: &RecordAsk) -> Value {
    let day = |d: chrono::NaiveDate| d.format("%Y-%m-%d").to_string();
    json!({
        "query": ask.query,
        "asked": ask.asked,
        "topic": ask.topic,
        "domain": ask.domain.map(Domain::key),
        "table": ask.table,
        "days": ask.days.iter().map(|&(f, t)| [day(f), day(t)]).collect::<Vec<_>>(),
        "carried": ask.carried,
        "follow_up": ask.follow_up,
        "exact": ask.exact,
        "said": ask.said,
        "by_amount": ask.by_amount,
        "values": values::to_json(&ask.values),
        "phrases": ask.phrases,
        "named_in": ask.named_in,
    })
}

/// The same for a search the model made itself (`search_records`
/// arguments): its words, table and days as it gave them.
pub(super) fn args_json(args: &Value) -> Value {
    let (from, to) = (valid_date(&args["from"]), valid_date(&args["to"]));
    let days: Vec<[String; 2]> = if from.is_none() && to.is_none() {
        Vec::new()
    } else {
        // An open side: from long ago (`open_start`), or on and on.
        vec![[
            from.unwrap_or_else(|| "1900-01-01".into()),
            to.unwrap_or_else(|| "9999-12-31".into()),
        ]]
    };
    let query = query_arg(args);
    json!({
        "query": query,
        "asked": query,
        "topic": null,
        "domain": null,
        "table": source(args["table"].as_str().unwrap_or("")).map(|s| s.key),
        "days": days,
        "exact": args,
    })
}

pub(super) fn prior_of(v: &Value) -> Option<Prior> {
    let day = |x: &Value| {
        x.as_str()
            .and_then(|s| chrono::NaiveDate::parse_from_str(s, "%Y-%m-%d").ok())
    };
    let days = v["days"]
        .as_array()?
        .iter()
        .filter_map(|p| Some((day(&p[0])?, day(&p[1])?)))
        .collect();
    Some(Prior {
        query: v["query"].as_str().unwrap_or("").to_string(),
        asked: v["asked"].as_str().unwrap_or("").to_string(),
        topic: match v["topic"].as_str() {
            Some("음식") => Some("음식"),
            Some("선물") => Some("선물"),
            _ => None,
        },
        domain: v["domain"].as_str().and_then(Domain::from_key),
        days,
        table: source(v["table"].as_str().unwrap_or("")).map(|s| s.key),
        carried: v["carried"].as_bool().unwrap_or(false),
        follow_up: v["follow_up"].as_bool().unwrap_or(false),
        exact: v.get("exact").filter(|x| x.is_object()).cloned(),
        said: v["said"].as_str().unwrap_or("").to_string(),
        by_amount: v["by_amount"].as_bool().unwrap_or(false),
        values: values::from_json(&v["values"]),
        phrases: serde_json::from_value(v["phrases"].clone()).unwrap_or_default(),
        named_in: v["named_in"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|k| Some(source(k.as_str()?)?.key))
            .collect(),
        age: 0,
    })
}

/// The newest record question of the conversation `sid` (among its last
/// answers), if any.
pub(super) fn prior_in(c: &Connection, sid: i64) -> Option<Prior> {
    let mut st = c
        .prepare(
            "SELECT tools_json FROM chat_messages WHERE session_id=?1 AND role='assistant'
             ORDER BY created_at DESC, id DESC LIMIT 20",
        )
        .ok()?;
    let rows: Vec<Option<String>> = st.query_map([sid], |r| r.get(0)).ok()?.flatten().collect();
    prior_among(rows.into_iter().map(|t| t.unwrap_or_default()))
}

/// `prior_in` over the answers' tool lists (JSON text), newest first. In
/// an answer the app's own search goes before the model's, whose words may
/// be anything ("일이 뭔지 알아"). Only the last `PRIOR_AGE` answers count:
/// a follow-up does not pick up a question from far back.
fn prior_among(lists: impl Iterator<Item = String>) -> Option<Prior> {
    lists.take(PRIOR_AGE).enumerate().find_map(|(age, t)| {
        let list: Vec<Value> = serde_json::from_str(&t).ok()?;
        let records = || {
            list.iter()
                .filter(|x| x["name"] == "search_records" && x.get("ask").is_some())
        };
        let mut p = records()
            .find(|x| x["ask"]["by"] != "model")
            .or_else(|| records().next_back())
            .and_then(|x| prior_of(&x["ask"]))?;
        p.age = age;
        Some(p)
    })
}

/// Answers back that a follow-up may lean on (0: the one right before).
const PRIOR_AGE: usize = 3;

/// The message asks for every date ("전체 기간", "지금까지"): days of the
/// question before are not carried.
pub(super) fn all_time(text: &str) -> bool {
    let t: String = text.chars().filter(|c| !c.is_whitespace()).collect();
    [
        "전체기간",
        "모든기간",
        "전기간",
        "지금까지",
        "여태",
        "통틀어",
        "날짜상관",
        "기간상관",
        "날짜무관",
        "기간무관",
        "처음부터",
        "전부다",
        "역대",
    ]
    .iter()
    .any(|k| t.contains(k))
}

/// Words that make a short message a follow-up to the record question
/// before ("음식으로 찾아봐", "그럼 선물은?", "지난달은?").
const FOLLOW: &[&str] = &[
    "으로",
    "로 ",
    "다시",
    "말고",
    "대신",
    "그럼",
    "그러면",
    "기준",
    "찾아",
    "검색",
    "알려",
    "보여",
    "확인",
    "은?",
    "는?",
    "도?",
];

/// The record question of `text`, with what it leaves out taken from the
/// record question before (`prior`): its days, unless the message names its
/// own or asks for all; and for a short follow-up that is no record
/// question by itself, its words or kind as well.
#[cfg(test)]
pub(super) fn ask_with(
    text: &str,
    today: chrono::NaiveDate,
    prior: Option<&Prior>,
) -> Option<RecordAsk> {
    // No records to look in: every word may be in some text, none named.
    ask_with_records(text, today, prior, &|_| Seen::InText)
}

/// Different words of one message looked up in the records. A lookup reads
/// every table, and a pasted article has hundreds of words.
const MAX_LOOKUPS: usize = 40;

/// `ask_with`, where `known` says where a word is in the user's records
/// (`seen_in_records`).
#[cfg(test)]
pub(super) fn ask_with_records(
    text: &str,
    today: chrono::NaiveDate,
    prior: Option<&Prior>,
    known: &dyn Fn(&str) -> Seen,
) -> Option<RecordAsk> {
    ask_known(text, today, prior, known, 0)
}

/// "치과 언제갔더라" names a thing written down, so it asks about the records
/// though it says little else. Each word is looked up once (`known`); past
/// `MAX_LOOKUPS` words the rest count as in some text. `named`: what it adds to
/// `record_score` that the message asks about a record by its name (`titles`).
fn ask_known(
    text: &str,
    today: chrono::NaiveDate,
    prior: Option<&Prior>,
    known: &dyn Fn(&str) -> Seen,
    named: i32,
) -> Option<RecordAsk> {
    let memo: RefCell<HashMap<String, Seen>> = RefCell::new(HashMap::new());
    let known = &|w: &str| {
        if let Some(seen) = memo.borrow().get(w) {
            return *seen;
        }
        if memo.borrow().len() >= MAX_LOOKUPS {
            return Seen::InText;
        }
        let seen = known(w);
        memo.borrow_mut().insert(w.to_string(), seen);
        seen
    };
    let mut a = ask_routed(text, today, prior, known, named)?;
    // "아 근데 꽃 샀나" after a question on tomorrow: what was done is in no
    // day still to come; the days lent by the question before go.
    let said = routing_text(text);
    let done = [
        "샀", "했", "갔", "먹었", "봤", "왔", "줬", "냈", "썼", "탔", "받았",
    ]
    .iter()
    .any(|k| said.contains(k));
    if done
        && a.exact.is_none()
        && !a.days.is_empty()
        && a.days.iter().all(|d| d.0 > today)
        && record_spans(&said, today).is_empty()
    {
        a.days.clear();
        a.from = None;
        a.to = None;
        a.carried = false;
        default_days(&mut a, &said, today);
    }
    if a.exact.is_none() {
        a.query = only_found(&a.query, known).0;
        let (asked, missing) = only_found(&a.asked, known);
        a.asked = asked;
        a.missing = missing;
    }
    Some(a)
}

/// What every row of the ledger or of the goals is, or has: said with a value
/// or after a question, it is no word to look for ("접수 완료인 결제", "장소는?").
pub(super) const OF_ROWS: &str = concat!(
    r"^(결제|지출|구매|소비|물건|상품|데이터|항목|상태|분류|품목|카테고리|구매처|결제처|등록|표시|설정|저장|지정|",
    r"처리|적힌|적혀|되어|돼|장소|시간|시각|날짜|위치|주소|결제일|기한|마감|가격|금액|지출액|비용|요금|메모|주문|",
    r"시작|도착|나가|빠져|거래|사용|이용|누적|뜨는|뜬|나오는)",
);

/// Nothing in `text` but how the rows are to be shown or summed: no word to
/// look for, no kind of record of its own.
fn only_asks(text: &str) -> bool {
    let (own, topic) = record_words(text);
    topic.is_none()
        && own
            .iter()
            .all(|w| crate::literal_regex(OF_ROWS).is_match(w) || GENERIC.contains(&w.as_str()))
}

/// `text` asks for rows or their sum ("보여줘", "총액", "몇 건", "빼고").
fn asks_rows(text: &str, today: chrono::NaiveDate) -> bool {
    !record_spans(text, today).is_empty()
        || crate::literal_regex(concat!(
            r"얼마|총|합계|합쳐|합치|몇\s*(건|개|번)|보여|알려|찾아|골라|목록|리스트|내역|전부|모두|",
            r"뭐\s*(있|샀)|(거|것|게|건)\s*(있|없|뭐)|쓴|산\s*거|나간|결제|빼고|빼구|말고|말구|제외|만($|[\s?])",
        ))
        .is_match(text)
}

/// `text` speaks of what the user did or paid: days, a payment, a past form
/// ("샀", "먹었": any syllable closed by ㅆ but "있" and "겠").
fn of_own_rows(text: &str, today: chrono::NaiveDate) -> bool {
    let past = |c: char| {
        let at = u32::from(c).wrapping_sub(0xAC00);
        at < 11_172 && at % 28 == 20 && !"있겠".contains(c)
    };
    text.chars().any(past)
        || !record_spans(text, today).is_empty()
        || crate::literal_regex(concat!(
            r"지출|결제|내역|가계부|목표|합계|총액|합쳐|합치|쓴|낸|나간|시킨|주문한|구매한|구입한|보낸|먹은|마신|",
            // "굿즈에 얼마 꼴아박음": spent, however it is put.
            r"에(다가?)?\s*(총\s*)?얼마|",
            r"(^|\s)산\s*(거|것|건|게|\S*\s)",
        ))
        .is_match(text)
}

/// "이번 달 말고 지난달 지출": the days that are not meant are left out, when
/// others are named.
fn meant_days(text: &str, today: chrono::NaiveDate) -> String {
    let other = crate::literal_regex(concat!(
        r"((이번|지난|저번|다음)\s*(달|주|해)|올해|작년|재작년|어제|오늘|그제|\d+월|\d{4}년)",
        r"(은|는|에|꺼|거)?\s*(말고|말구|빼고|아니고|아니라)\s*(는\s*)?",
    ));
    let rest = other.replace_all(text, " ").into_owned();
    let meant = if rest != text && !record_spans(&rest, today).is_empty() {
        rest
    } else {
        text.to_string()
    };
    // "12월꺼만", "지난달 거는": the days, and nothing to look for.
    crate::literal_regex(concat!(
        r"((?:이번|지난|저번|지지난)\s*(?:달|주)|올해|작년|재작년|어제|오늘|그제|\d+월|\d+일|\d{4}년)",
        r"\s*(?:꺼|거|것)(?:만|는|은|도|를)?($|[\s?？.!])",
    ))
    .replace_all(&meant, "$1 $2")
    .into_owned()
}

/// The question before (`p`) put another way, with no word of its own: "목록으로
/// 보여줘", "몇 건이야?", "비싼 순으로", "11월에는 얼마였는데?", and of one record
/// "장소는?", "언제 샀지?". The same search again, for the days named now.
fn same_again(text: &str, p: &Prior, today: chrono::NaiveDate) -> Option<RecordAsk> {
    let named = !p.phrases.is_empty() || !p.named_in.is_empty();
    let kept = named || !p.values.is_empty() || !p.asked.is_empty();
    // "가장 최근 거 뭐야?": the newest of those, not of the last days.
    let days = match newest_first(text) {
        true => Vec::new(),
        false => record_spans(text, today),
    };
    let put = crate::literal_regex(concat!(
        r"목록|리스트|하나씩|하나하나|내역|몇\s*(건|개|번)|[개갯건]수|총|합|순으로|순서|정렬|비싼|자세히|표로|얼마|금액|전부|별로|",
        r"(가장|제일|젤)\s*최근|마지막",
    ));
    let of_one = crate::literal_regex(
        r"장소|시간|날짜|위치|주소|어디|언제|몇\s*시|결제일|기한|상태|얼마|가격|내용|며칠|몇\s*일|빠져|카테고리|분류|구매처|결제처|뭐로|뭘로|무엇으로|무슨\s*카드",
    );
    // "지출 목록 보여줘", "일정은?": another kind of record is a question of
    // its own.
    let kind = words_of(text).iter().any(|w| source(&bare(w)).is_some())
        || signal_of(text, None)
            .is_some_and(|d| !matches!(d, Domain::Money) && Some(d) != p.domain)
        || plans::asks_list(text)
        || about_plans(text);
    let asks = (put.is_match(text) && (kept || p.domain == Some(Domain::Money)))
        || (kept && of_one.is_match(text) && !by_amount(text))
        || (kept && !days.is_empty());
    if kind || !asks || !only_asks(text) || (!days.is_empty() && !kept) {
        return None;
    }
    let mut a = p.repeat(today);
    a.by_amount |= by_amount(text);
    if newest_first(text) {
        a.by_amount = false;
        a.said += " 가장 최근";
    }
    a.follow_up = true;
    if !days.is_empty() {
        a.exact = None;
        a.carried = false;
        a.days = if sums_up(text) {
            join_days(&p.days, days)
        } else {
            days
        };
    } else if all_time(text) {
        a.days.clear();
    }
    a.from = a.days.first().map(|d| d.0);
    a.to = a.days.last().map(|d| d.1);
    Some(a)
}

/// "가장 최근 거 뭐야?", "마지막으로 산 거": the newest payment, not the biggest.
fn newest_first(text: &str) -> bool {
    crate::literal_regex(r"(가장|제일|젤)\s*최근|마지막|최신\s*순|최근\s*순").is_match(text)
}

/// Added to what was asked before ("물품 준비 중까지 합치면?", "배송중도").
fn sums_up(text: &str) -> bool {
    crate::literal_regex(r"합치|합쳐|더하|더해|까지|포함|\p{L}도\s*[?？]*$").is_match(text)
}

fn join_days(before: &[Days], now: Vec<Days>) -> Vec<Days> {
    let mut days: Vec<Days> = before.iter().copied().chain(now).collect();
    days.sort();
    days.dedup();
    days
}

/// `ask_known` for a message that may name values of `set` ("접수 완료") or
/// records by their names ("민수 형 결혼식"), in quotes or not. Those are read
/// first, each as one thing; the rest of the message gives the days, the other
/// words and what it goes on from.
/// Used by: `answer_with`.
pub(super) fn ask_naming(
    text: &str,
    today: chrono::NaiveDate,
    prior: Option<&Prior>,
    known: &dyn Fn(&str) -> Seen,
    set: &[values::SetValue],
    names: &titles::Names,
) -> Option<RecordAsk> {
    if outside(text) {
        return None;
    }
    // Each word is looked up once, here and below.
    let memo: RefCell<HashMap<String, Seen>> = RefCell::new(HashMap::new());
    let known = &|w: &str| {
        if let Some(seen) = memo.borrow().get(w) {
            return *seen;
        }
        let seen = known(w);
        memo.borrow_mut().insert(w.to_string(), seen);
        seen
    };
    let text = meant_days(&wording::dated(text, today), today);
    let (text, prices) = values::prices(&paid_for(&text, known));
    let near = prior.filter(|p| p.age < PRIOR_AGE);
    // "완료된 건?" after a question on goals.
    let before = near.and_then(|p| match p.domain? {
        Domain::Money | Domain::Food => Some("expenses"),
        Domain::Goal => Some("goals"),
        _ => None,
    });
    let table_of = |text: &str| match prices.is_empty() {
        true => values::table_said(text),
        false => Some("expenses"),
    };
    let values_in = |text: &str| {
        let held: Vec<String> = titles::find(text, names, today)
            .into_iter()
            .filter(titles::Title::is_own)
            // "별그룹 굿즈에 쓴 돈": those of the category, not only the one
            // whose name has both words.
            .filter(|t| !(t.is_part() && values::ends_in_sort(&t.typed, set)))
            .map(|t| t.typed)
            .collect();
        let read = |table: Option<&str>| values::find(text, set, table, &held);
        let own = table_of(text);
        let mut said = read(own.or(before));
        if own.is_none() {
            // "게임 좋아해?" after a question on payments is no category of them.
            if before.is_some() && !refers_back(text) && !only_asks(&said.rest) {
                said = read(None);
            }
            // "의류 전부 보여줘", "12월 현금 빼고": a value, and rows asked for.
            if said.values.is_empty() && asks_rows(text, today) {
                let of = crate::literal_regex(
                    r"(진행\s*중인|예정인|(^|\s)완료(한|된|했던))\s*(거|것|게|건|게임|공부)",
                )
                .is_match(text);
                let lone = read(Some(if of { "goals" } else { "expenses" }));
                if only_asks(&lone.rest) {
                    said = lone;
                }
            }
        }
        said
    };
    // "논문 요약 앱 목표 진행중이야?": asks whether it is, of one thing named.
    let whether = |said: &mut values::Said| {
        if values::asks_whether(text.as_str(), &said.values) && !only_asks(&said.rest) {
            said.values.clear();
        }
    };
    // The values as they were typed ("끝낸 목표", "접수완료된거"); what is left,
    // or a message without any, in plain words.
    let mut said = values_in(&text);
    whether(&mut said);
    let typed = text.clone();
    let text = match said.values.is_empty() {
        true => wording::plain(&typed, known, set, names),
        false => typed.clone(),
    };
    if said.values.is_empty() && text != typed {
        said = values_in(&text);
        whether(&mut said);
    } else if !said.values.is_empty() {
        said.rest = wording::plain(&said.rest, known, set, names);
    }
    let text = text.as_str();
    let own = table_of(text);
    let priced = !prices.is_empty();
    said.values.extend(prices);
    // "안 끝난 거 뭐 있지", "아직 못 한 일": the open to-dos. "끝낸 할 일 있어?":
    // those done.
    let undone = r"^(내가\s*)?(아직\s*)?(안|못)\s*(끝난|끝낸|한)\s*(거|것|게|건|일)";
    let open =
        own.is_none() && before.is_none() && crate::literal_regex(undone).is_match(text.trim());
    if said.values.is_empty()
        && (open || done_tasks(&typed))
        && record_spans(text, today).is_empty()
        && record_words(text).0.iter().all(|w| source(w).is_some())
    {
        return Some(RecordAsk {
            table: Some("tasks"),
            domain: Some(Domain::Plan),
            said: typed,
            today: Some(today),
            ..RecordAsk::default()
        });
    }
    // "3만원 이하 선물 골라줘" with no payments talked of: something to buy.
    let pick = crate::literal_regex(r"골라|추천|추려");
    if priced && before.is_none() && pick.is_match(text) && !of_own_rows(text, today) {
        return None;
    }
    // "구매 완료가 무슨 뜻이야?": about the word, not the rows.
    if !said.values.is_empty()
        && crate::literal_regex("무슨\\s*(뜻|의미|말)|뜻이|의미가").is_match(text)
    {
        return None;
    }
    let by_state = crate::literal_regex(r"상태\s*별").is_match(text);
    let (rest, quoted) = values::join_quoted(&said.rest, today, &|w| known(w) != Seen::No);
    let titles = titles::find(&rest, names, today);
    let own_title = titles.iter().any(titles::Title::is_own);
    if said.values.is_empty() && !by_state && !own_title {
        let again = near.filter(|p| p.age == 0);
        if let Some(a) = again.and_then(|p| same_again(text, p, today)) {
            return Some(a);
        }
    }
    // Enough by itself, and what the name takes off is given back ("주가
    // 예측 앱 언제까지야?" is not about shares).
    let named = titles
        .iter()
        .filter(|t| t.asked_about(&rest))
        .map(|t| RECORD_SCORE - record_score(&t.typed).min(0))
        .max()
        .unwrap_or(0);
    let valued = !said.values.is_empty();
    // Nothing but the values: the words around them say how to show the rows.
    let plain = valued && !own_title && only_asks(&rest);
    // A price or a category may be of anything ("1000만원 이상 증여하면 세금
    // 얼마야?", "음식은 얼마나 씹어야 해?"); a state or a place is the user's own.
    let told = by_state
        || plain
        || before.is_some()
        || said.values.iter().any(|n| n.value.is_own())
        || of_own_rows(text, today)
        || record_words(&rest).0.iter().all(|w| known(w) != Seen::No);
    let mut a = match ask_known(&rest, today, prior, known, named).filter(|_| !plain) {
        Some(a) => a,
        // "'접수 완료' 뭐 있어?", "상태별로 얼마씩 있어?": what the rows hold,
        // though little else says so.
        None if (valued || by_state) && told => record_ask_scored(&rest, today, RECORD_SCORE)?,
        None => return None,
    };
    if plain {
        a.query.clear();
        a.asked.clear();
    }
    // A name in quotes is looked for whatever it reads like.
    for q in &quoted {
        let one: String = q.split(' ').collect();
        if !a.query.split_whitespace().any(|w| w.contains(&one)) {
            a.query = format!("{one} {}", a.query).trim().to_string();
            a.asked = format!("{one} {}", a.asked).trim().to_string();
        }
    }
    a.quoted = quoted;
    // "음악앱 구독료", "넷플릭스 요금": what is asked of the record named, not a
    // word in it.
    let fee =
        crate::literal_regex("^(구독료|구독비|이용료|요금|월정액|가격|값|비용|정기|정기결제)$");
    let fees_off = |words: &str| {
        let left: Vec<&str> = words
            .split_whitespace()
            .filter(|w| !fee.is_match(w))
            .collect();
        if left.is_empty() {
            words.to_string()
        } else {
            left.join(" ")
        }
    };
    if !titles.is_empty() {
        a.query = fees_off(&a.query);
        a.asked = fees_off(&a.asked);
    }
    for t in titles.iter().filter(|t| t.is_own()) {
        a.missing.retain(|w| !t.has(w));
        if !t.found_by.is_empty() {
            // Words said apart: as they stand in the name.
            let others = a.asked.split_whitespace().filter(|w| !t.has(w));
            let others: Vec<String> = others.map(str::to_string).collect();
            a.asked = [t.found_by.clone(), others].concat().join(" ");
            a.query = a.asked.clone();
        } else if named > 0 && a.topic.is_none() && !a.query.split_whitespace().any(|w| t.has(w)) {
            // "할 일 정리": every word of the name was read as filler.
            a.query = format!("{} {}", t.letters[0], a.query).trim().to_string();
            a.asked = format!("{} {}", t.letters[0], a.asked).trim().to_string();
        }
        a.phrases.extend(t.letters.iter().cloned());
    }
    // One record's whole name and nothing else to look for: that record.
    if let [t] = &titles.iter().filter(|t| t.is_own()).collect::<Vec<_>>()[..] {
        let more = |w: &str| {
            !t.has(w)
                && !crate::literal_regex(OF_ROWS).is_match(w)
                && !crate::literal_regex("^(구독|이용료|값|돈|정기|상황|내용|진행|클리어)")
                    .is_match(w)
                && source(w).is_none()
                && !GENERIC.contains(&w)
        };
        if !t.whole.is_empty() && !a.asked.split_whitespace().any(more) {
            // "11월 교통비": the month is of the name.
            if record_spans(&rest.replace(&t.typed, " "), today).is_empty() && !a.carried {
                a.days.clear();
                a.from = None;
                a.to = None;
            }
            let own: Vec<&str> = a.asked.split_whitespace().filter(|w| t.has(w)).collect();
            if !own.is_empty() {
                a.asked = own.join(" ");
                a.query = a.asked.clone();
                a.topic = None;
            }
            // Where it is looked for first, unless another kind is asked about
            // ("민수 형 결혼식에 얼마 썼어?": the ledger).
            let kind = signal_of(&rest, None).map(|d| tiers(d)[0]);
            a.named_in = t.whole.clone();
            a.named_in
                .retain(|k| kind.is_none_or(|tables| tables.contains(k)));
        }
    }
    // "넷플릭스 구독료 얼마야": what it costs a month, before what was paid.
    if crate::literal_regex(r"구독\s*[료비]|월정액").is_match(text)
        && !crate::literal_regex("냈|썼|총|지금까지|여태|합").is_match(text)
        && titles.iter().any(|t| t.is_of("subscriptions"))
    {
        a.named_in = vec!["subscriptions"];
    }
    if !valued && !by_state {
        // "음식값 총액", "우리은행으로 낸 것만", "별다방만 골라줘": of those rows still.
        let one_name = crate::literal_regex(
            r"^\S*\p{L}만\s*((좀|다|따로)\s*)?(보여|알려|골라|추려|보면)\S*[?？.!\s]*$",
        );
        let of = near.filter(|p| p.age == 0 && !p.values.is_empty() && before.is_some());
        if let Some(p) = of.filter(|_| one_name.is_match(text.trim()) && !a.asked.is_empty()) {
            a.values = p.values.clone();
            a.follow_up = true;
        }
        return Some(a);
    }
    let table = said
        .values
        .first()
        .map(|n| n.value.field.table)
        .or(own)
        .filter(|t| *t == "goals")
        .unwrap_or("expenses");
    let of_before = near.filter(|_| before == Some(table));
    // Days nobody named (`default_days`): every row in that state is meant, or
    // those of the days asked about before.
    let recent = ["최근", "요즘", "요새", "근래"]
        .iter()
        .any(|k| rest.contains(k));
    let spans = record_spans(&rest, today);
    if spans.is_empty() && !recent {
        let lent = of_before.filter(|_| !all_time(text)).map(|p| &p.days);
        a.days = lent.cloned().unwrap_or_default();
        a.carried = !a.days.is_empty();
    } else if let Some(p) = of_before.filter(|_| sums_up(text) && !spans.is_empty()) {
        a.days = join_days(&p.days, spans);
    }
    a.from = a.days.first().map(|d| d.0);
    a.to = a.days.last().map(|d| d.1);
    a.domain = Some(match table {
        "goals" => Domain::Goal,
        _ => Domain::Money,
    });
    // The values say their table; "상태별로" alone is given it.
    a.table = by_state.then_some(table);
    a.exact = None;
    a.named_in.retain(|k| *k == table);
    // Words of the value itself, from a question an earlier version took
    // apart ("가계부 접수"), and words no record has: the state says what is
    // asked for, so one is left out even when it is the only one
    // (`only_found` keeps it then).
    let whole: Vec<String> = said
        .values
        .iter()
        .map(|n| n.value.label.to_lowercase().split_whitespace().collect())
        .collect();
    let nowhere = |w: &str| {
        w.chars().count() >= 2
            && source(w).is_none()
            && !GENERIC.contains(&w)
            && known(w) == Seen::No
    };
    let keep = |words: &str, gone: &mut Vec<String>| {
        let mut kept = Vec::new();
        for w in words.split_whitespace() {
            if whole.iter().any(|l| l.contains(&w.to_lowercase()))
                || crate::literal_regex(OF_ROWS).is_match(w)
            {
                continue;
            }
            if nowhere(w) {
                gone.push(w.to_string());
            } else {
                kept.push(w);
            }
        }
        kept.join(" ")
    };
    a.asked = keep(&a.asked, &mut a.missing);
    // A topic's own words ("식비") are alternatives, known or not.
    if a.topic.is_none() {
        a.query = keep(&a.query, &mut Vec::new());
    }
    // "그중에 게임만", "음식은 빼고", "배송완료는?": of the rows asked for just
    // before. "음식에 얼마 썼어?" is a question of its own.
    let whole_question =
        crate::literal_regex(r"썼|쓴|샀|산\s|냈|낸\s|결제(했|한)|나갔").is_match(&rest);
    let only =
        crate::literal_regex(r"(거|것|건|꺼)만\s*((좀|다)\s*)?((보여|알려|골라)\S*)?[?？.!\s]*$");
    let leans = refers_back(text)
        || only.is_match(text)
        || (said.set_apart && !whole_question)
        // "그럼 5만원 이상은?"
        || (priced && only_asks(&rest) && !whole_question)
        || !rest.chars().any(char::is_alphanumeric);
    match of_before.filter(|p| leans && (p.age == 0 || refers_back(text))) {
        Some(p) => {
            a.values = values::gone_on(&p.values, &said.values, sums_up(text));
            a.follow_up = true;
            a.by_amount |= p.by_amount;
            if a.asked.is_empty() && p.exact.is_none() {
                a.asked = keep(&p.asked, &mut Vec::new());
                a.query = a.asked.clone();
                a.phrases = p.phrases.clone();
            }
        }
        None => a.values = said.values,
    }
    Some(a)
}

/// The words of a search that some record holds: a row must have all the
/// user's words, so one no row has ("큰일남", "가물가물") finds nothing.
/// "꽃은", "팀장님": the word without its particle when that is found.
/// Words of a kind or a category, and short ones that cannot be told,
/// stay. Returns (the words, those left out). With none of them found in
/// a record, the words as they were: "다이소 지출" must not become every
/// payment, but a search for 다이소 that finds none.
/// `w` is a category or a word of one ("커피", "식비"), not the name of a thing.
fn a_kind(w: &str) -> bool {
    CONCEPTS.iter().any(|g| g.iter().any(|m| means(w, m)))
}

/// "보험료", "보험비": what is paid for ("보험"), when records are named by it and
/// none by the word itself. Not "관리비", which is no 관리 of anything.
fn paid_for(text: &str, known: &dyn Fn(&str) -> Seen) -> String {
    let fee = crate::literal_regex(r"^(\p{L}{2,}?)[료비](는|가|도|만|를|로)?$");
    let thing = |w: &str| -> Option<String> {
        let s = fee
            .captures(w.trim_end_matches(['?', '？']))?
            .get(1)?
            .as_str();
        let whole: String = w.chars().take(s.chars().count() + 1).collect();
        let told = !["관리", "배송"].contains(&s) && !a_kind(&whole);
        (told && known(&whole) == Seen::No && known(s) == Seen::Named).then(|| s.to_string())
    };
    let words: Vec<String> = text
        .split_whitespace()
        .map(|w| thing(w).unwrap_or_else(|| w.to_string()))
        .collect();
    words.join(" ")
}

fn only_found(query: &str, known: &dyn Fn(&str) -> Seen) -> (String, Vec<String>) {
    // Whether a row has it can be told (not "꽃", "ai": too short).
    let found = |w: &str| {
        let short_latin = w.len() <= 3 && w.chars().all(|c| c.is_ascii_alphanumeric());
        w.chars().count() < 2 || short_latin || ONE_SYLLABLE.contains(&w) || known(w) != Seen::No
    };
    // "약국서": "서" as in "에서".
    const TAILS: &[&str] = &[
        "에서", "으로", "이랑", "한테", "하고", "은", "는", "이", "가", "을", "를", "도", "만",
        "에", "서", "로", "랑", "님", "께",
    ];
    let kind = |w: &str| source(w).is_some() || GENERIC.contains(&w) || a_kind(w);
    // Only the name of a kind of record or a category ("지출", "음식",
    // "목표"), which the search reads as where to look, not what to find;
    // "메가커피", "약국" are things.
    let names_kind = |w: &str| {
        source(w).is_some()
            || GENERIC.contains(&w)
            || [
                "기분", "내용", "금액", "결제", "지출", "구매", "돈", "식비", "비용", "소비",
                "쇼핑",
            ]
            .contains(&w)
            || CONCEPTS.iter().any(|g| g.first() == Some(&w))
    };
    let mut kept: Vec<String> = Vec::new();
    let mut missing: Vec<String> = Vec::new();
    // A thing found: a word of two syllables or more, or one of one ("책"),
    // which says little, so it is enough only when no name was left out
    // ("집" for "집 와이파이 비번" is not the Wi-Fi).
    let (mut long_found, mut short_found) = (false, false);
    let mut found_thing = |w: &str| {
        if ONE_SYLLABLE.contains(&w) {
            short_found |= known(w) != Seen::No;
        } else {
            long_found |= known(w) != Seen::No && !names_kind(w);
        }
    };
    for w in query.split_whitespace() {
        let stem = TAILS
            .iter()
            .filter_map(|t| w.strip_suffix(t))
            .find(|s| ONE_SYLLABLE.contains(s) || (s.chars().count() >= 2 && found(s)));
        if found(w) {
            // Seen in a row, not only too short to tell, and a thing of its
            // own: "지출" in a row says nothing of "다이소 지출".
            found_thing(w);
            kept.push(w.to_string());
        } else if let Some(s) = stem {
            // Found as the user said it, a particle off ("약국서").
            found_thing(s);
            kept.push(s.to_string());
        } else if kind(w) {
            kept.push(w.to_string());
        } else {
            missing.push(w.to_string());
        }
    }
    let any_found = long_found || (short_found && !missing.iter().any(|w| name_like(w)));
    if !any_found {
        return (query.to_string(), Vec::new());
    }
    (kept.join(" "), missing)
}

/// Words that point at the days before those just asked about ("그전주말").
const BEFORE_WORDS: &[&str] = &["그전", "그앞", "그이전"];

/// Words that set something against the usual ("평소에 비하면"). Not 보통,
/// which as often asks how a thing is done ("보험 갱신 보통 어케 해").
const USUAL: &[&str] = &["평소", "평상시", "평균"];

/// "그전주말은", "그 전날은", "그전달은", "그 전엔?": the days before `prior`
/// (the week, day or month before, or as long as it was before it). Only
/// when the words are a period of their own with no more than a particle
/// after them: "그전부터 사고싶던 신발", "그 앞 카페", "그전에 산 거" are not
/// about other days.
fn before_prior(t: &str, prior: &[Days], said: &str) -> Option<Vec<Days>> {
    use chrono::{Duration, Months};
    let compact: String = t
        .chars()
        .filter(|c| !c.is_whitespace() && !"?？.!~ㅋㅎ".contains(*c))
        .collect();
    let rest = BEFORE_WORDS
        .iter()
        .find_map(|k| compact.strip_prefix(k))
        .or_else(|| {
            // "아 그전주말은", "그럼 그 전날은": a word before it.
            ["아", "그럼", "그러면", "글면", "음", "그리고", "글고"]
                .iter()
                .find_map(|l| compact.strip_prefix(l))
                .and_then(|r| BEFORE_WORDS.iter().find_map(|k| r.strip_prefix(k)))
        })?;
    let (unit, tail) = ["주말", "주", "날", "달"]
        .iter()
        .find_map(|u| rest.strip_prefix(u).map(|r| (*u, r)))
        .unwrap_or(("", rest));
    if ![
        "", "은", "는", "에", "엔", "에는", "도", "꺼", "거", "것", "이랑", "하고",
    ]
    .contains(&tail)
    {
        return None;
    }
    let (&(from, _), &(_, to)) = (prior.first()?, prior.last()?);
    // Every date up to then ("지금까지"): there are no days before it.
    if open_start(from) {
        return None;
    }
    // Each span moved on its own: "1일이랑 15일" before is "11월 30일이랑
    // 14일", not the days between.
    let back = |d: Duration| prior.iter().map(|&(f, t)| (f - d, t - d)).collect();
    Some(if unit.starts_with('주') {
        back(Duration::days(7))
    } else if unit == "날" {
        back(Duration::days(1))
    } else if unit == "달" {
        let mut out = Vec::new();
        for &(f, t) in prior {
            let nf = f.checked_sub_months(Months::new(1))?;
            // A month ("이번달", "11월", one day long on the 1st, or a whole
            // month) before: the whole month before. Days ("12월 1일",
            // "오늘" on the 1st, "1일부터 3일까지"): those days a month
            // before.
            let month_end = f
                .checked_add_months(Months::new(1))
                .and_then(|n| n.pred_opt());
            let whole =
                chrono::Datelike::day(&f) == 1 && (month_end == Some(t) || said_month(said));
            let nt = if whole {
                f.pred_opt()?
            } else {
                t.checked_sub_months(Months::new(1))?
            };
            out.push((nf, nt));
        }
        out
    } else {
        back(to - from + Duration::days(1))
    })
}

/// Whether a question named a month, not a day: "이번달", "지난달", "11월"
/// (not "11월 3일", "12월 1일부터").
fn said_month(said: &str) -> bool {
    let t: String = said.chars().filter(|c| !c.is_whitespace()).collect();
    let chars: Vec<char> = t.chars().collect();
    // A day named ("이번달 1일", "지난달 첫날", "말일"): days, not a month.
    let day = chars
        .windows(2)
        .any(|w| w[0].is_ascii_digit() && w[1] == '일')
        || ["첫날", "첫째날", "초하루", "말일", "마지막날", "그믐"]
            .iter()
            .any(|k| t.contains(k));
    if day {
        return false;
    }
    if [
        "이번달",
        "요번달",
        "이달",
        "지난달",
        "저번달",
        "다음달",
        "담달",
        "한달",
    ]
    .iter()
    .any(|k| t.contains(k))
    {
        return true;
    }
    // "11월" with no day after it.
    chars.iter().enumerate().any(|(i, &c)| {
        c == '월'
            && i > 0
            && chars[i - 1].is_ascii_digit()
            && !chars.get(i + 1).is_some_and(|n| n.is_ascii_digit())
    })
}

/// A bare 주말 ("주말은") after a question about a whole week: the weekend
/// in those days, not the one nearest today; after one about days ahead
/// ("내일 일정 있나"): the coming weekend.
fn weekend_of(t: &str, prior: &[Days], today: chrono::NaiveDate) -> Option<Days> {
    use chrono::{Datelike, Duration, Weekday};
    let compact: String = t.chars().filter(|c| !c.is_whitespace()).collect();
    let at = compact.find("주말")?;
    let before = &compact[..at];
    let named = [
        "주",
        "지난",
        "이번",
        "다음",
        "저번",
        "요번",
        "지지난",
        "저저번",
    ]
    .iter()
    .chain(BEFORE_WORDS)
    .any(|k| before.ends_with(k));
    let (from, to) = match prior {
        [d] => *d,
        _ => return None,
    };
    if named || compact[at..].starts_with("주말마다") {
        return None;
    }
    // "주말에 산 거": what was done, so not days ahead.
    if from > today && (to - from).num_days() < 6 && !says_done(t) {
        // On a Saturday or Sunday, the weekend under way.
        let monday = today - Duration::days(i64::from(today.weekday().num_days_from_monday()));
        let sat = monday + Duration::days(5);
        return Some((sat, sat + Duration::days(1)));
    }
    // A week ("다음주"), not a month, whose first weekend says little.
    if !(6..=8).contains(&(to - from).num_days()) {
        return None;
    }
    let sat = from
        .iter_days()
        .take_while(|d| *d <= to)
        .find(|d| d.weekday() == Weekday::Sat)?;
    Some((sat, (sat + Duration::days(1)).min(to)))
}

/// Bare weekdays ("금요일은?", "월요일이랑 수요일엔 뭐 있어?") after a question
/// about one whole week ("다음 주 일정"): those of that week. `days`: what
/// `record_spans` reads in `t`.
fn weekdays_of(t: &str, days: &[Days], prior: &[Days]) -> Option<Vec<Days>> {
    use chrono::{Datelike, Duration, Weekday};
    let &[(from, to)] = prior else {
        return None;
    };
    let compact: String = t.chars().filter(|c| !c.is_whitespace()).collect();
    let bare = !days.is_empty()
        && compact.matches("요일").count() == days.len()
        && days.iter().all(|d| d.0 == d.1)
        && !crate::literal_regex("주|지난|이번|다음|저번|요번|담|[0-9]|마다").is_match(&compact);
    if !bare || from.weekday() != Weekday::Mon || (to - from).num_days() != 6 {
        return None;
    }
    let mut out: Vec<Days> = days
        .iter()
        .map(|d| from + Duration::days(i64::from(d.0.weekday().num_days_from_monday())))
        .map(|d| (d, d))
        .collect();
    out.sort();
    Some(out)
}

fn ask_routed(
    text: &str,
    today: chrono::NaiveDate,
    prior: Option<&Prior>,
    known: &dyn Fn(&str) -> Seen,
    named: i32,
) -> Option<RecordAsk> {
    // Only a question of the last few answers is gone on from.
    let prior = prior.filter(|p| p.age < PRIOR_AGE);
    let typed = text;
    // "오늘머햇지나": read as "오늘 뭐했지나". "내일은?" right after a list of
    // plans: the same list for that day.
    let routed = prior
        .filter(|p| p.age == 0)
        .and_then(|p| plans::same_for_day(&p.said, &p.days, text))
        .unwrap_or_else(|| routing_text(text));
    let text = routed.as_str();
    let carry = |a: &mut RecordAsk, p: &Prior| {
        if plans::asks_list(text) {
            let days = p.plan_days(today);
            if a.days.is_empty() && !days.is_empty() && plans::goes_on(text) {
                a.from = days.first().map(|d| d.0);
                a.to = days.last().map(|d| d.1);
                a.days = days;
                a.carried = true;
            }
            return;
        }
        // The days of payments are none of the goals' ("11월 음식 얼마야" then
        // "진행 중인 목표는?").
        let goals = |d: Option<Domain>| d == Some(Domain::Goal);
        if goals(a.domain) != goals(p.domain) && signal_of(text, a.topic).is_some() {
            return;
        }
        // "밀린 할 일 뭐야?" then "그럼 일정은?": "up to yesterday" came with
        // the first question, nobody named it.
        let own = asks_overdue(&p.said)
            && p.days.first().is_some_and(|d| open_start(d.0))
            && !refers_back(text);
        if a.days.is_empty() && !p.days.is_empty() && !own && !all_time(text) {
            a.days = p.days.clone();
            a.from = a.days.first().map(|d| d.0);
            a.to = a.days.last().map(|d| d.1);
            a.carried = true;
        }
    };
    // "걍 메가만 갔으면 얼마 아꼈냐", "그럼 남은날 하루에 얼마씩 쓰면됨":
    // reckoned from the answer before, which the history holds.
    if prior.is_some() && reckons(text) {
        return None;
    }
    // "우리 어디까지 얘기했지": about this conversation, which the history
    // already holds; no records. Only when it names nothing to look for: a
    // word, a date or a topic makes it a record search after all.
    if about_chat(text, today) {
        return None;
    }
    // "할 일은?" after "오늘 회의 내용 정리해줘": those in the notes just shown.
    if let Some(p) = prior.filter(|p| p.age == 0 && p.of_notes()) {
        if plans::asks_of_notes(typed) {
            return Some(p.repeat(today));
        }
    }
    // A word the records name counts only with some sign of the user's own
    // life already (a day, a deed, the past): "파이썬 리스트 정렬 알려줘" with
    // a to-do "파이썬 공부", or "너는 커피 좋아해?", stays a question of its
    // own.
    let to_bot = text
        .split_whitespace()
        .any(|w| ["너는", "넌", "너도", "니는", "너가", "니가", "네가"].contains(&w));
    let score = record_score(text);
    let held = || record_words(text).0.iter().any(|w| known(w) == Seen::Named);
    // "레이저 키보드 사고 싶다고 적은 거 가격": every word is in some record. One
    // that is in none tells a general question ("대방어 제철이 언제야").
    let all_held = || {
        let of_rows = crate::literal_regex(OF_ROWS);
        let words = record_words(text).0;
        // "파이썬 리스트 정렬 알려줘": one word of theirs, and to be taught.
        let taught = crate::literal_regex(
            r"(알려|설명|추천|가르쳐)\S*[\s?？.!]*$|(뭐|무엇)(야|임|지|예요|에요)[\s?？.!]*$",
        );
        (words.len() > 1 || !taught.is_match(text))
            && words
                .iter()
                .all(|w| of_rows.is_match(w) || source(w).is_some() || known(w) != Seen::No)
    };
    let bonus = if named > 0 && !to_bot {
        named
    } else if !to_bot && score >= KNOWN_BASE && held() {
        KNOWN_SCORE
    } else if !to_bot && score >= 0 && held() && (of_own_doings(text) || all_held()) {
        RECORD_SCORE - score
    } else {
        0
    };
    if let Some(mut a) = record_ask_scored(text, today, bonus) {
        // "아까 일기 얘기로 돌아가서 그때 기분", "아까 그거 언제였지": 아까
        // points at the talk, not at a time of today.
        let back = refers_back(text) || text.contains("돌아가");
        // "그 중에 이번 달 건 얼마야?": of those in the state asked about.
        if let Some(p) = prior.filter(|_| back) {
            a.values = p.values.clone();
        }
        let said_days = crate::literal_regex("아까|방금").replace_all(text, " ");
        if back && record_spans(&said_days, today).is_empty() {
            a.days.clear();
            a.from = None;
            a.to = None;
        }
        if let Some(p) = prior {
            carry(&mut a, p);
            // "다음 주 일정" then "주말엔 뭐 있어?", "금요일에 약속 있어?": those of
            // that week.
            let list = plans::asks_list(text);
            let listing = (whats_on(text) && a.asked.is_empty()) || list;
            // "금요일에 약속 있어?" after "지난주 지출" is the coming Friday,
            // after "지난주 일정" the one of that week.
            let over = list && p.domain != Some(Domain::Plan) && p.days.iter().all(|d| d.1 < today);
            if listing && a.topic.is_none() && !over {
                let there = weekend_of(text, &p.days, today)
                    .map(|w| vec![w])
                    .or_else(|| weekdays_of(text, &a.days, &p.days));
                if let Some(days) = there {
                    a.from = days.first().map(|d| d.0);
                    a.to = days.last().map(|d| d.1);
                    a.days = days;
                }
            }
            // "어디에 젤 많이 썼어" after "요즘 돈 너무 많이 쓰는 거 같은데":
            // with the days carried and no kind of its own, the kind before.
            if a.carried && signal_of(text, a.topic).is_none() {
                a.domain = p.domain.or(a.domain);
            }
            // "그 중에 제일 비싼 거 얼마였어?", "그거 어디서 결제한 거야": the
            // rows before (biggest first), not a search for "결제".
            let plain = a.topic.is_none()
                && a.asked
                    .split_whitespace()
                    .all(|w| GENERIC.contains(&w) || ["결제", "지출", "구매", "돈"].contains(&w));
            if plain && a.days == p.days && refers_back(text) {
                let mut r = p.repeat(today);
                r.by_amount |= a.by_amount;
                return Some(r);
            }
        } else if a.days.is_empty() && a.asked.is_empty() && back {
            // "아까 그거 언제였지" with nothing before: ask what is meant.
            return None;
        }
        default_days(&mut a, text, today);
        return Some(a);
    }
    let p = prior?;
    let t = text.trim();
    // A pointer back ("그 중에", "거기서", "그거") or a short reply right
    // after a record answer ("줄일 만한 거 있나", "좀 더 자세히") goes on
    // from it; weather, news, the bot itself or thanks do not.
    let points = refers_back(t) || by_amount(t);
    let words = words_of(t);
    // Signs of going on: a question ("병원은 몇 시야", "없다고? 분명 탔는데"),
    // a word of the search ("다시", "말고"), a topic switched to ("지출은",
    // "아빠꺼는"), a correction ("아니 있잖아 헬스 갔었는데").
    // A topic word: "지출은", "카드값도", or "젤 싸게 먹은날은" ending a short one.
    let topic_word = |w: &String| {
        w.chars().count() >= 2 && (w.ends_with('은') || w.ends_with('는') || w.ends_with('도'))
    };
    let topic_at = words.first().filter(|w| topic_word(w)).or(words
        .last()
        .filter(|w| words.len() <= 3 && !w.ends_with('도') && topic_word(w)));
    // Signs any question has ("제주도 맛집 어디야?", "파이썬은 왜 느려",
    // "왜케 피곤하냐"): the thread goes on only if the words are heard of.
    let asked_only = t.contains(['?', '？'])
        || words
            .iter()
            .any(|w| ASK_WORDS.iter().any(|q| w.starts_with(q)))
        || t.contains('왜')
        || topic_at.is_some()
        // "산거 잘 먹고있냐", "머플러 주면 되나": asked with an ending.
        || words.last().is_some_and(|w| {
            w.chars().count() >= 2
                && ["냐", "니", "나", "까", "임", "됨", "던가"]
                    .iter()
                    .any(|e| w.ends_with(e))
        });
    // Signs that point back at the answer before: "아빠꺼는", "그건",
    // "그전주말은", a word of the search or a correction.
    let marked = FOLLOW.iter().any(|k| t.contains(k))
        || topic_at.is_some_and(|w| {
            // "그건", "그때는", "그전주말은" ("그림은", "그룹은" are things);
            // "아빠꺼는", "산거는" ("건강은", "거실은" are things).
            let stem: String = w.chars().take(w.chars().count() - 1).collect();
            ["그거", "그것", "그건", "그때", "그전", "그날", "그다음", "그주", "그달", "그해"]
                .iter()
                .any(|k| w.starts_with(k))
                || (stem.chars().count() >= 2
                    && ["꺼", "거", "것"].iter().any(|k| stem.ends_with(k)))
        })
        || t.starts_with("아니")
        // "담주는 좀 나음?": the same question for other days.
        || words.iter().any(|w| {
            (w.ends_with('은') || w.ends_with('는')) && !record_spans(w, today).is_empty()
        })
        || [
            "있잖아",
            "분명",
            "위주",
            "치면",
            "빼고",
            "빼면",
            "포함",
            "제외",
            // "평소에 비하면", "수진이 축의금보다 적네": set against it.
            "비하면",
            "비해",
            "보다",
            "대비",
            "그다음",
        ]
        .iter()
        .any(|k| t.contains(k))
        || only_some(&words);
    let follow_word = marked || asked_only;
    if about_weather(t)
        || general_ask(t, false)
        || record_score(t) < 0
        || words.len() > 8
        || !(follow_word || points || p.age == 0)
    {
        return None;
    }
    let (mut own, topic) = record_words(t);
    let mut days = record_spans(t, today);
    // "그전주말은", "그 전날은": the days before those asked about just now,
    // not before today.
    if let Some(back) = before_prior(t, &p.days, &p.said) {
        own.retain(|w| !BEFORE_WORDS.iter().any(|k| w.starts_with(k)));
        days = back;
    } else if let Some(w) = weekend_of(t, &p.days, today) {
        // "다음주 일정" then "주말은": that week's weekend.
        days = vec![w];
    } else if let Some(d) = weekdays_of(t, &days, &p.days) {
        days = d;
    }
    // "평소에 비하면", "보통 얼마 썼는데": set against the usual, so the past
    // month, not only the days asked about.
    if own.iter().any(|w| USUAL.contains(&w.as_str())) {
        own.retain(|w| !USUAL.contains(&w.as_str()));
        if days.is_empty() {
            days = vec![(today - chrono::Duration::days(30), today)];
        }
    }
    // "아니 검색만 하지말고 알려달라고": nothing new, the same search again;
    // only that of the answer right before, not one further back.
    let again = p.age == 0
        && ["다시", "알려", "보여", "말해", "뭐했", "그래서"]
            .iter()
            .any(|k| t.contains(k));
    let jamo = |c: char| ('\u{3131}'..='\u{318E}').contains(&c);
    let casual = ["고마", "감사", "알겠", "됐어", "오케이", "그렇구나", "수고"]
        .iter()
        .any(|k| t.contains(k))
        || t.chars().all(|c| jamo(c) || !c.is_alphanumeric());
    let nothing_new = own.is_empty() && topic.is_none() && days.is_empty() && !all_time(t);
    if nothing_new && (casual || !(again || points || follow_word || p.age == 0)) {
        return None;
    }
    // "업무 쪽만 알려줘", "그 중에 메모만": the search before, in that table.
    let tables: Vec<&'static str> = own
        .iter()
        .filter_map(|w| source(w))
        .map(|s| s.key)
        .collect();
    if let [table] = tables[..] {
        if own
            .iter()
            .all(|w| source(w).is_some() || GENERIC.contains(&w.as_str()))
        {
            let mut a = p.repeat(today);
            a.exact = None;
            a.table = Some(table);
            a.follow_up = true;
            a.by_amount |= by_amount(t);
            if !days.is_empty() {
                a.days = days;
                a.from = a.days.first().map(|d| d.0);
                a.to = a.days.last().map(|d| d.1);
                a.carried = false;
            }
            return Some(a);
        }
    }
    let fresh = !own.is_empty() || topic.is_some();
    // New words with no sign of going on ("우산 챙겨야 되나"): a message of
    // its own, not about these records.
    if fresh && !(follow_word || points) {
        return None;
    }
    // "제주도 맛집 어디임" after a question on coffee: new words that are in
    // no record, a kind of record or a category, asked as any question
    // would be. Not with a sign of going on ("회식도 포함된거야?", "아빠꺼는")
    // or when the user insists ("아니 분명 있는데").
    let unheard = |w: &String| {
        w.chars().count() >= 2
            && !ONE_SYLLABLE.contains(&w.as_str())
            && source(w).is_none()
            && !GENERIC.contains(&w.as_str())
            && !CONCEPTS.iter().any(|g| g.iter().any(|m| means(w, m)))
            && known(w) == Seen::No
    };
    let insists = t.starts_with("아니")
        || ["있잖아", "분명", "다시", "말고", "대신"]
            .iter()
            .any(|k| t.contains(k));
    if !marked
        && topic.is_none()
        && !own.is_empty()
        && own.iter().all(unheard)
        && !points
        && !insists
    {
        return None;
    }
    // "다시 찾아봐", "없다고? 분명 탔는데", "카카오T로 된 거 다시 찾아봐": the
    // user says the records hold more. Look wider, keeping the words before.
    let compact: String = t.chars().filter(|c| !c.is_whitespace()).collect();
    let retry = [
        "다시찾",
        "다시검색",
        "다시봐",
        "다시확인",
        "더찾아",
        "잘찾아",
        "제대로찾",
        "분명",
        "있잖아",
        "확실히",
    ]
    .iter()
    .any(|k| compact.contains(k));
    // "그거 아닌데 집꺼", "아니 그거 말고 디자인팀이랑 한 거": the same
    // search, told more.
    // "야근땜에 탄거만 치면": some of what was found, so the words before go
    // along too.
    // Only with a thing looked for before ("택시"), not a kind of record
    // ("회의"), which a word of its own finds better alone.
    let thing_before = p
        .query
        .split_whitespace()
        .any(|w| source(w).is_none() && !GENERIC.contains(&w));
    let narrowed = retry
        || compact.contains("아닌데")
        || (compact.starts_with("아니") && compact.contains("말고"))
        || (only_some(&words) && thing_before);
    let widen = |a: &mut RecordAsk| {
        if !retry || a.days.is_empty() {
            return;
        }
        let month = today - chrono::Duration::days(30);
        let from = a.days.first().map_or(month, |d| d.0.min(month));
        let to = a.days.last().map_or(today, |d| d.1.max(today));
        // Wider than the days before: no longer "앞 질문의 기간".
        if a.days != [(from, to)] {
            a.carried = false;
        }
        a.days = vec![(from, to)];
        a.from = Some(from);
        a.to = Some(to);
        a.exact = None;
    };
    // The same search again: as it was made, so it finds what it found
    // ("그 중에 제일 비싼 건?": the same rows, the biggest first).
    if !fresh && days.is_empty() && !all_time(t) {
        let mut a = p.repeat(today);
        a.by_amount |= by_amount(t);
        widen(&mut a);
        return (!a.query.is_empty()
            || !a.days.is_empty()
            || a.table.is_some()
            || a.domain.is_some_and(|d| d != Domain::Daily))
        .then_some(a);
    }
    let (query, asked, topic) = if fresh {
        let mut words = own.clone();
        for w in topic.map(topic_words).unwrap_or_default() {
            if !words.iter().any(|x| x == w) {
                words.push(w.to_string());
            }
        }
        // The words before go along as alternatives, not as words a row
        // must have (`asked`): "카카오T" may be nowhere, the taxi rides are.
        if narrowed {
            for w in p.query.split_whitespace() {
                if !words.iter().any(|x| x == w) {
                    words.push(w.to_string());
                }
            }
        }
        let topic = if narrowed { topic.or(p.topic) } else { topic };
        (words.join(" "), own.join(" "), topic)
    } else {
        (p.query.clone(), p.asked.clone(), p.topic)
    };
    let mut a = RecordAsk {
        query,
        asked,
        topic,
        // The same search again keeps its table; new words, any table.
        table: if fresh { None } else { p.table },
        from: days.first().map(|d| d.0),
        to: days.last().map(|d| d.1),
        days,
        domain: signal_of(t, topic).or(p.domain).or(domain_of(t, topic)),
        carried: false,
        follow_up: true,
        exact: None,
        said: t.to_string(),
        by_amount: by_amount(t) || (!fresh && p.by_amount),
        today: Some(today),
        // "지난달은?" after "이번 달 접수 완료 금액": of the same state still.
        // "선물은?" asks for something else.
        values: if fresh && !narrowed && !only_some(&words) {
            Vec::new()
        } else {
            p.values.clone()
        },
        ..RecordAsk::default()
    };
    carry(&mut a, p);
    // Only days carried over: a period the user named stays as named.
    if a.carried {
        widen(&mut a);
    }
    (!a.query.is_empty() || !a.days.is_empty()).then_some(a)
}

/// Rows found in the tables of a kind of question below which the next
/// tables are searched too (`search_plan`).
const FEW_HITS: usize = 10;

/// The count of a search note ("12건" -> 12).
fn count_of(note: &str) -> usize {
    note.trim_end_matches('건').parse().unwrap_or(0)
}

/// What a word found in the user's records adds to `record_score`: as much
/// as a kind of record named.
const KNOWN_SCORE: i32 = 3;

/// The `record_score` a message needs for `KNOWN_SCORE` to count: more than
/// a question alone.
const KNOWN_BASE: i32 = 2;

/// How far a thing has come, how often it was done or what it came to
/// ("젤다 다 깬 날짜", "피자 몇 번 시켰나", "적금 매달 며칠에 나가"): of a thing the
/// records name, only the user's own doings are asked so.
fn of_own_doings(text: &str) -> bool {
    crate::literal_regex(concat!(
        r"진행\s*중|클리어\s*(함|했|한)|(다|언제|아직|못|안)\s*(깬|깼|끝났|끝난|끝냈)|몇\s*번(\s*(이나|갔|했|샀|시|먹|탔|봤)|이|$|\s*[?？])|",
        r"(매달|매월|다달이).*(나가|나감|빠져|며칠|몇\s*일|얼마)|총액|합계|세어\s*(봐|줘)",
    ))
    .is_match(text)
}

/// "끝낸 할 일 있어?", "완료한 할 일": to-dos done, not those still open.
fn done_tasks(text: &str) -> bool {
    let done = crate::literal_regex(concat!(
        r"(안|못)?\s*(끝낸|끝난|끝냈던|완료한|완료된|다\s?한)\s*(할\s*일|투두|체크리스트)|",
        r"(할\s*일|투두|체크리스트)\s*(중에?\s*)?(안|못)?\s*(끝낸|끝난|완료한|완료된|다\s?한)",
    ));
    let read = done.captures(text);
    read.is_some_and(|c| c.get(1).is_none() && c.get(5).is_none())
}

/// Where a word stands in the user's records (`seen_in_records`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Seen {
    /// Nowhere, or too short to tell.
    No,
    /// Only in longer text: a diary, a memo's body ("머플러" in a gift list).
    InText,
    /// In a name, title or label ("치과 진료", "카카오페이").
    Named,
}

/// Where `word` is in the rows the search reads (`SOURCES`): a thing the
/// user wrote down ("치과", "향수", "카카오페이"). A word of one letter, a
/// short Latin one ("차" in "녹차", "ai" in "gmail") or a number says too
/// little to tell, as the search matches those only whole.
pub(super) fn seen_in_records(c: &Connection, word: &str) -> Seen {
    let n = word.chars().count();
    let short_latin = word.len() <= 3 && word.chars().all(|ch| ch.is_ascii_alphanumeric());
    // "책": somewhere in a row ("책상" too, so never a name), enough to
    // know it is worth looking for.
    if ONE_SYLLABLE.contains(&word) {
        return if in_columns(c, word, true) || in_columns(c, word, false) {
            Seen::InText
        } else {
            Seen::No
        };
    }
    if n < 2 || short_latin {
        return Seen::No;
    }
    if in_columns(c, word, true) {
        Seen::Named
    } else if in_columns(c, word, false) {
        Seen::InText
    } else {
        Seen::No
    }
}

/// Whether `word` (or the full name of a short one) is in the names,
/// titles and labels of a row (`named`), or in its longer text.
fn in_columns(c: &Connection, word: &str, named: bool) -> bool {
    let n = word.chars().count();
    // The word, and its other names when it is a short one.
    let likes: Vec<String> = std::iter::once(&word)
        .chain(long_names(word))
        .map(|w| format!("%{}%", w.trim_start_matches('^')))
        .collect();
    // Names, titles and labels: long text ("좋아" in a diary) says nothing.
    const LONG: &[&str] = &[
        "memo",
        "body",
        "note",
        "raw_text",
        "content",
        "text",
        "description",
        "summary",
        "transcript",
        "detail",
        "comment",
        "summary_md",
        "transcript_json",
        "values_json",
    ];
    SOURCES.iter().any(|s| {
        let cols: Vec<&str> = s
            .search
            .iter()
            .copied()
            .filter(|col| LONG.iter().any(|l| col.ends_with(l)) != named)
            .collect();
        if cols.is_empty() {
            return false;
        }
        // Spacing aside for a longer word, as the search does.
        let cond = cols
            .iter()
            .map(|col| {
                let mut any = format!("{col} LIKE ?1");
                for i in 2..=likes.len() {
                    any += &format!(" OR {col} LIKE ?{i}");
                }
                if n >= LOOSE_LETTERS {
                    any += &format!(" OR replace({col}, ' ', '') LIKE ?1");
                }
                any
            })
            .collect::<Vec<_>>()
            .join(" OR ");
        let sql = format!("SELECT 1 FROM ({} WHERE ({cond})) LIMIT 1", s.select);
        // No row (or a table missing in an older file): not found. As many
        // values as the SQL has places for, or every word is "not found".
        c.query_row(&sql, rusqlite::params_from_iter(&likes), |_| Ok(()))
            .is_ok()
    })
}

/// The message asks about this conversation ("우리 어디까지 얘기했지",
/// "아까 뭐라고 했지", "방금 무슨 말이야"), which the history holds, and
/// names nothing to look for: no word ("엄마가 뭐라고 했지", "어제 회의에서
/// 무슨 얘기했지"), no date but 아까/방금, no search asked for ("기록에서
/// 찾아줘").
fn about_chat(text: &str, today: chrono::NaiveDate) -> bool {
    let t: String = text.chars().filter(|c| !c.is_whitespace()).collect();
    let talk = crate::literal_regex(
        "뭐라고?(했|그랬|하셨|말했|한거|하는)|무슨말|뭔말|한말|말한거|말했던거|물어봤|물어본거|어디까지(얘기|이야기|말)|무슨(얘기|이야기)(했|하고|하던|중)|뭔(얘기|이야기)(했|하고|하던|중)",
    );
    if !talk.is_match(&t)
        || ["기록", "찾아", "검색", "조회"]
            .iter()
            .any(|k| t.contains(k))
    {
        return false;
    }
    // "아까 수진이꺼 뭐라했지 너가": what the bot said, whatever it was about
    // ("너 내가 어제 뭐라고 했는지 기억나?" asks what the user said).
    if text
        .split_whitespace()
        .any(|w| ["너가", "니가", "네가"].contains(&w))
    {
        return true;
    }
    let (own, topic) = record_words(text);
    let said = crate::literal_regex("아까|방금|조금 ?전").replace_all(text, " ");
    own.is_empty() && topic.is_none() && record_spans(&said, today).is_empty()
}

/// A sum made on what was said ("갔으면 얼마 아꼈냐", "하루에 얼마씩
/// 쓰면됨", "둘다 끊으면 일년에 얼마 굳음"), not a search.
fn reckons(text: &str) -> bool {
    let t: String = text.chars().filter(|c| !c.is_whitespace()).collect();
    // Not "하면 돼" of a to-do ("언제까지 제출하면 되지?").
    crate::literal_regex(
        "(갔|했|샀|먹었|탔|끊었|안했)으면|얼마아꼈|아꼈냐|아꼈을|아낄수|굳음|굳어|굳냐|굳는|씩쓰면|쓰면(됨|돼)",
    )
    .is_match(&t)
}

/// A word with 만 for "only" ("탄거만", "음식만"): some of what was found
/// before. Not 만 of a number ("10만", "백만") or of "그만", "오랜만".
fn only_some<S: AsRef<str>>(words: &[S]) -> bool {
    words.iter().any(|w| {
        let w = w.as_ref();
        let Some(stem) = w.strip_suffix('만') else {
            return false;
        };
        let last = stem.chars().last();
        stem.chars().count() >= 1
            && !last.is_some_and(|c| c.is_ascii_digit() || "십백천억".contains(c))
            && !["그", "이", "오랜", "얼마", "조", "만"].contains(&stem)
    })
}

/// The message points back at what was said before ("그 중에 제일 비싼
/// 건?", "거기서 음식만", "그거 언제였지?").
fn refers_back(text: &str) -> bool {
    let t: String = text.chars().filter(|c| !c.is_whitespace()).collect();
    [
        "그거",
        "그게",
        "그건",
        "그걸",
        "그것",
        "거기",
        "그중",
        "그날",
        "그때",
        "그주",
        "그사람",
        "걔",
        "아까그",
        "방금그",
        "위에",
        "첫번째",
        "두번째",
        "마지막거",
    ]
    .iter()
    .any(|k| t.contains(k))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn day(s: &str) -> chrono::NaiveDate {
        chrono::NaiveDate::parse_from_str(s, "%Y-%m-%d").unwrap()
    }

    /// A ledger with the user's own categories, a diary and a work item.
    fn db() -> Connection {
        let c = crate::db::open_conn(std::path::Path::new(":memory:")).unwrap();
        c.execute_batch(
            "INSERT INTO option_items(id,set_key,label,sort) VALUES
               (101,'expense.item','음식',1),(102,'expense.item','의류',2),(103,'expense.item','선물',3),
               (104,'expense.item','외식',4);
             INSERT INTO expenses(id,name,amount,purchased_at,item_id) VALUES
               (1,'콰삭킹',25000,'2026-12-03',101),
               (2,'서브웨이',9000,'2026-12-10',101),
               (3,'김밥천국',7000,'2026-11-20',101),
               (4,'유니클로 바지',39000,'2026-12-05',102),
               (5,'파스타집',18000,'2026-12-12',104),
               (6,'고딩 모임 회비',30000,'2026-10-02',NULL);
             UPDATE expenses SET memo='고딩 모임 술값' WHERE id=6;
             INSERT INTO diary_entries(id,date,values_json) VALUES (1,'2026-12-10','{\"body\":\"서브웨이 먹고 산책\"}');
             INSERT INTO work_logs(id,date,title) VALUES (1,'2026-12-08','분기 보고서 작성');
             INSERT INTO option_items(id,set_key,label,sort) VALUES (201,'goal.category','AI',1);
             INSERT INTO goals(id,title,category_id,start_date) VALUES (1,'음성 인식 사이트',201,'2026-11-29');
             INSERT INTO expenses(id,name,amount,purchased_at,item_id) VALUES
               (7,'Portraits 전시회',17000,'2026-03-15',NULL),
               (8,'데스커 책상',123480,'2026-10-03',NULL),
               (9,'이창혁 선물 치킨',20500,'2026-12-04',103);",
        )
        .unwrap();
        c
    }

    #[test]
    fn spending_questions_look_in_the_ledger_with_the_users_categories() {
        let c = db();
        let today = day("2026-12-16");
        // "먹는 데 쓴 금액": the ledger only, the user's food categories
        // ("음식", "외식"), this month.
        let ask = ask_with("이번 달 동안 먹는 데 쓴 금액을 알려줘.", today, None).unwrap();
        assert_eq!(ask.domain, Some(Domain::Money));
        assert_eq!(ask.topic, Some("음식"), "{ask:?}");
        assert_eq!(ask.query, "음식 식비 먹", "{ask:?}");
        let (text, note, _) = search_plan(&c, &ask, None).unwrap();
        assert_eq!(note, "3건", "{text}");
        assert!(text.contains("금액 합계 52,000원"), "{text}");
        assert!(!text.contains("산책"), "the diary is not spending: {text}");
        // A word no row has, for a category the user set up.
        let ask = ask_with("이번 달에 옷 산 거 얼마야?", today, None).unwrap();
        let (text, note, _) = search_plan(&c, &ask, None).unwrap();
        assert_eq!(note, "1건", "{text}");
        assert!(text.contains("'옷' 대신 설정된 분류·항목 '의류'"), "{text}");
        assert!(text.contains("유니클로"), "{text}");
    }

    #[test]
    fn a_vague_follow_up_goes_on_from_the_talk() {
        let today = day("2026-12-18");
        let prior = |q: &str| {
            let a = ask_with(q, today, None).unwrap();
            prior_of(&ask_json(&a)).unwrap()
        };
        // About the talk itself, or pointing back at nothing: no search.
        let week = prior("이번주 어땠는지 요약해줘");
        // Plain questions about the talk: answered from the history.
        for q in [
            "우리 어디까지 얘기했지",
            "아까 내가 뭐라고 했지",
            "아까 뭐라고 했지?",
            "방금 너가 뭐라고 한거야",
            "아까 내가 뭐 물어봤지",
            "아까 내가 뭐라고 했는지 다시 보여줘",
            "우리 무슨 얘기 하고 있었지",
        ] {
            assert!(about_chat(q, today), "{q}");
            assert_eq!(ask_with(q, today, Some(&week)), None, "{q}");
            assert_eq!(ask_with(q, today, None), None, "{q}");
        }
        // The same words about a meeting or a person are record questions.
        for q in [
            "어제 회의에서 무슨 얘기했지",
            "우리 팀 회의에서 무슨 얘기 했었지",
            "엄마가 뭐라고 했지",
            "지난주 미팅 대화 내용 정리해줘",
            "우리 엄마 얘기 적어둔거 있어?",
            "우리 집 와이파이 얘기했던 메모",
            "우리 무슨 얘기 적어놨었지 여행 관련해서",
            "내가 아까 산 거 얼마였지",
            "아까 내가 뭐라고 했는지 기록에서 찾아줘",
            "우리 어디까지 얘기했는지 검색해봐",
        ] {
            assert!(!about_chat(q, today), "{q}");
        }
        // A date or a word in it: a record search, chat phrase or not.
        assert!(ask_with("우리 어디까지 얘기했지 지난주 지출", today, Some(&week)).is_some());
        assert!(ask_with("어제 회의에서 무슨 얘기했지", today, Some(&week)).is_some());
        assert_eq!(ask_with("아까 그거 언제였지", today, None), None);
        // No days of its own: the week before, not a month of default.
        let a = ask_with("제일 바빴던 날이 언제야", today, Some(&week)).unwrap();
        assert!(a.carried);
        assert_eq!(a.from, Some(day("2026-12-14")));
        // "그거 어디서 결제한 거야": the rows before, not a search for 결제.
        let month = prior("이번달 지출 내역 보여줘");
        let a = ask_with("그거 어디서 결제한거야", today, Some(&month)).unwrap();
        assert_eq!(a.days, month.days);
        // "다시 찾아봐": the same words over the past month.
        let yday = prior("어제 운동했나?");
        let mut gym = prior("어제 운동했나?");
        gym.query = "헬스".into();
        gym.asked = "헬스".into();
        let a = ask_with("다시 찾아봐", today, Some(&gym)).unwrap();
        assert_eq!(a.query, "헬스");
        assert_eq!(a.from, Some(day("2026-11-18")));
        // A correction adds to the words before.
        let taxi = prior("최근에 택시비 얼마나 나왔어");
        assert!(taxi.query.contains("택시"));
        let a = ask_with("카카오T로 된거 다시 찾아봐", today, Some(&taxi)).unwrap();
        assert!(
            a.query.contains("카카오t") && a.query.contains("택시"),
            "{a:?}"
        );
        assert!(!a.query.contains("된거"), "{a:?}");
        // "저녁엔?": the same day again, not a search for food.
        let a = ask_with("저녁엔?", today, Some(&yday)).unwrap();
        assert_eq!((a.query.as_str(), a.days.clone()), ("", yday.days.clone()));
    }

    /// Asked after a question on another day, whose days must not come along.
    #[test]
    fn overdue_to_dos_are_the_open_ones_due_before_today() {
        let c = db();
        let today = day("2026-12-16");
        c.execute_batch(
            "INSERT INTO tasks(id,title,due_at,done_at) VALUES
               (1,'여권 갱신','2026-12-10',NULL),(2,'전기요금 내기','2026-10-01',NULL),
               (3,'책 반납','2026-12-11',1765500000000),(4,'선물 고르기','2026-12-20',NULL),
               (5,'오늘 마감 보고','2026-12-16',NULL),(6,'언젠가 할 일',NULL,NULL);",
        )
        .unwrap();
        let tomorrow = ask_with("내일 일정 뭐야?", today, None).unwrap();
        let prior = prior_of(&ask_json(&tomorrow)).unwrap();
        for q in [
            "아직 안 끝낸 할 일 중에 기한 지난 것 있어?",
            "기한 지난 할 일 알려줘",
            "마감 지난 거 뭐 있어?",
            "밀린 할 일 뭐야?",
        ] {
            for p in [None, Some(&prior)] {
                let ask = ask_with(q, today, p).unwrap();
                let (text, note, _) = search_plan(&c, &ask, None).unwrap();
                assert_eq!(note, "2건", "{q}: {text}");
                assert_eq!(ask.described(false), "기한 지난 할 일", "{q}");
                assert!(
                    text.contains("여권 갱신") && text.contains("전기요금 내기"),
                    "{q}: {text}"
                );
                assert!(!ask.carried, "{q}");
            }
        }
        c.execute("DELETE FROM tasks WHERE id < 3", []).unwrap();
        let ask = ask_with("밀린 할 일 뭐야?", today, None).unwrap();
        let (text, note, _) = search_plan(&c, &ask, None).unwrap();
        assert_eq!(
            (text.as_str(), note.as_str()),
            ("기한이 지났는데 끝내지 않은 할 일은 없습니다.", "0건")
        );
        // Days named: only those are told of.
        c.execute(
            "INSERT INTO tasks(id,title,due_at) VALUES (9,'옛 할 일','2026-11-02')",
            [],
        )
        .unwrap();
        let ask = ask_with("지난주 밀린 할 일 뭐야?", today, None).unwrap();
        let (text, _, _) = search_plan(&c, &ask, None).unwrap();
        assert!(text.starts_with("물은 기간에"), "{text}");
        // "Up to yesterday" is not carried on to the next question.
        let late = ask_with("밀린 할 일 뭐야?", today, None).unwrap();
        let late = prior_of(&ask_json(&late)).unwrap();
        for q in ["그럼 일정은?", "할 일 다 보여줘", "얼마 썼어?"] {
            let ask = ask_with(q, today, Some(&late)).unwrap();
            assert!(!ask.carried, "{q}: {ask:?}");
            assert!(ask.to.is_none_or(|t| t >= today), "{q}: {ask:?}");
        }
        let ask = ask_with("그럼 내일은?", today, Some(&late)).unwrap();
        assert!(!lists_overdue(source("할 일").unwrap(), &ask), "{ask:?}");
        for q in [
            "유통기한 지난 우유 언제 샀지?",
            "밀린 일기 쓰기",
            "밀린 월세 얼마야?",
        ] {
            assert!(!asks_overdue(q), "{q}");
        }
        // A thing named is still looked for.
        let ask = ask_with("여권 기한 지난 거 언제였지?", today, None).unwrap();
        assert!(ask.query.contains("여권"), "{ask:?}");
    }

    #[test]
    fn the_day_most_was_spent_on_is_told_by_its_total() {
        let c = db();
        let today = day("2026-12-16");
        // 12-04 and 12-10 have two payments each, 12-05 the biggest one.
        c.execute_batch(
            "INSERT INTO expenses(id,name,amount,purchased_at) VALUES
               (20,'택시',21000,'2026-12-04'),(21,'커피',4000,'2026-12-10');",
        )
        .unwrap();
        for (q, first) in [
            (
                "이번 달에 가장 많이 쓴 날은 언제야?",
                "2026-12-04 (금) 41,500원 (2건)",
            ),
            (
                "이번 달 제일 많이 쓴 날이 언제고 뭐에 쓴 거야?",
                "2026-12-04 (금) 41,500원 (2건)",
            ),
            (
                "이번 달에 돈 제일 많이 쓴 건 며칠이야?",
                "2026-12-04 (금) 41,500원 (2건)",
            ),
            (
                "이번 달 제일 적게 쓴 날이 언제지?",
                "2026-12-10 (목) 13,000원 (2건)",
            ),
        ] {
            let ask = ask_with(q, today, None).unwrap();
            assert_eq!(ask.domain, Some(Domain::Money), "{q}");
            let (text, _, _) = search_plan(&c, &ask, None).unwrap();
            let line = text.lines().find(|l| l.starts_with("하루에 쓴 합계"));
            let list = line.and_then(|l| l.split_once("): ")).map(|l| l.1);
            assert!(list.is_some_and(|l| l.starts_with(first)), "{q}: {text}");
        }
        for q in [
            "일기를 가장 많이 쓴 날은?",
            "시간을 제일 많이 쓴 업무",
            "내가 요즘 제일 많이 쓴 말 알려줘",
            "핸드폰 제일 많이 쓴 날은 언제야?",
        ] {
            assert_ne!(signal_of(q, None), Some(Domain::Money), "{q}");
        }
        for q in [
            "이번 달 제일 비싼 거 뭐였어?",
            "이번 달 제일 비싼 거 언제 샀어?",
            "이번 달 제일 크게 쓴 거 언제였지?",
        ] {
            let ask = ask_with(q, today, None).unwrap();
            let (text, _, _) = search_plan(&c, &ask, None).unwrap();
            assert!(!text.contains("하루에 쓴 합계"), "{q}: {text}");
        }
    }

    #[test]
    fn a_fare_is_looked_for_as_what_was_paid_for() {
        assert_eq!(fare_query("택시비").as_deref(), Some("택시"));
        assert_eq!(
            fare_query("카카오t 택시비").as_deref(),
            Some("카카오t 택시")
        );
        assert_eq!(fare_query("커피값 메가").as_deref(), Some("커피 메가"));
        // Two letters stay: 식비, 회비 are the words themselves.
        assert_eq!(fare_query("식비"), None);
        assert_eq!(fare_query("택시"), None);
        // Not the cost of a thing paid for: as typed only.
        assert_eq!(fare_query("관리비"), None);
        assert_eq!(fare_query("생활비"), None);
        assert_eq!(fare_query("경조사비"), None);
    }

    #[test]
    fn plans_list_what_is_still_to_come_first() {
        let today = day("2026-12-18");
        let row = |d: &str, due: &str, done: &str| json!({"d": d, "due_at": due, "done_at": done});
        // Newest first, as `rows_in` gives them.
        let tasks = vec![
            row("2026-12-26", "2026-12-26", ""),
            row("2026-12-19", "2026-12-19", ""),
            row("2026-12-18", "2026-12-18", "2026-12-18"),
            row("2026-12-02", "", ""),
        ];
        let order: Vec<String> = soonest_first("tasks", tasks, Some(today))
            .iter()
            .map(|r| s(r, "d"))
            .collect();
        assert_eq!(
            order,
            ["2026-12-19", "2026-12-26", "2026-12-02", "2026-12-18"]
        );
        let events = vec![
            row("2026-12-24", "", ""),
            row("2026-12-19", "", ""),
            row("2026-12-10", "", ""),
        ];
        let order: Vec<String> = soonest_first("events", events, Some(today))
            .iter()
            .map(|r| s(r, "d"))
            .collect();
        assert_eq!(order, ["2026-12-19", "2026-12-24", "2026-12-10"]);
    }

    #[test]
    fn a_follow_up_keeps_the_days_and_the_kind_of_question() {
        let c = db();
        let today = day("2026-12-16");
        let first = ask_with("이번 달 동안 먹는 데 쓴 금액을 알려줘.", today, None).unwrap();
        let prior = prior_of(&ask_json(&first)).unwrap();
        assert_eq!(prior.domain, Some(Domain::Money));
        // "음식으로 찾아봐": December still, the ledger still.
        let ask = ask_with("음식으로 찾아봐", today, Some(&prior)).unwrap();
        assert!(ask.carried);
        assert_eq!(ask.from, Some(day("2026-12-01")));
        assert_eq!(ask.domain, Some(Domain::Money));
        let (text, note, _) = search_plan(&c, &ask, None).unwrap();
        assert_eq!(note, "2건", "{text}");
        assert!(!text.contains("김밥천국"), "November is out: {text}");
        assert!(ask.described(false).contains("앞 질문의 기간"));
        // New days only: the words of the question before.
        let ask = ask_with("지난달은?", today, Some(&prior)).unwrap();
        assert!(!ask.carried);
        assert_eq!(ask.from, Some(day("2026-11-01")));
        assert_eq!(ask.topic, Some("음식"));
        // A new question with its own days, and one asking for all of them.
        let ask = ask_with("지난주에 뭐 먹었지?", today, Some(&prior)).unwrap();
        assert!(!ask.carried);
        // "지금까지": from any date up to today.
        let ask = ask_with("지금까지 식비 얼마야?", today, Some(&prior)).unwrap();
        assert!(!ask.carried);
        assert!(ask.from.is_some_and(open_start), "{ask:?}");
        let ask = ask_with("전체 기간으로 다시 찾아봐", today, Some(&prior)).unwrap();
        assert!(ask.days.is_empty() && !ask.carried, "{ask:?}");
        assert_eq!(ask.topic, Some("음식"));
        // "아니 검색만 하지말고 알려달라고": the same search again.
        // Every field as it was: the plan takes the same steps.
        let ask = ask_with("아니 검색만 하지말고 알려달라고", today, Some(&prior)).unwrap();
        assert_eq!(ask, first);
        // A search the model made itself is repeated as it was.
        let own_search = prior_of(&args_json(&json!({
            "query": "출장",
            "table": "work",
            "limit": 3,
            "from": "2026-12-01",
            "to": "2026-12-16",
        })))
        .unwrap();
        let ask = ask_with("다시 알려줘", today, Some(&own_search)).unwrap();
        assert_eq!(ask.query, "출장");
        assert_eq!(ask.table, Some("work"));
        assert_eq!(ask.from, Some(day("2026-12-01")));
        assert_eq!(ask.to, Some(day("2026-12-16")));
        // Made as it was: nothing in the work items then, nothing now (no
        // other tables, no other dates).
        let (text, note, args) = search_plan(&c, &ask, None).unwrap();
        assert_eq!(note, "0건", "{text}");
        assert_eq!(args["table"], "work");
        assert_eq!(args["from"], "2026-12-01");
        assert_eq!(args["limit"], 3, "the model's own limit");
        // A table with no words or days is a search too.
        let only_table = prior_of(&args_json(&json!({ "table": "work" }))).unwrap();
        let ask = ask_with("다시 보여줘", today, Some(&only_table)).unwrap();
        let (text, _, _) = search_plan(&c, &ask, None).unwrap();
        assert!(text.contains("분기 보고서"), "{text}");
        // Not a search from answers further back.
        let old = Prior {
            age: 3,
            ..prior.clone()
        };
        assert!(ask_with("아니 검색만 하지말고 알려달라고", today, Some(&old)).is_none());
        // Not a follow-up: thanks, the weather.
        assert!(ask_with("고마워", today, Some(&prior)).is_none());
        assert!(ask_with("그럼 내일 날씨는?", today, Some(&prior)).is_none());
    }

    #[test]
    fn a_kind_of_record_hands_over_to_the_next_tables() {
        let c = db();
        let today = day("2026-12-16");
        // A day's doings: diary first; the ledger has the meeting.
        let ask = ask_with("고딩 모임 언제 했었지?", today, None).unwrap();
        assert_eq!(ask.domain, Some(Domain::Daily));
        let (text, note, _) = search_plan(&c, &ask, None).unwrap();
        assert_eq!(note, "1건", "{text}");
        assert!(text.contains("2026-10-02"), "{text}");
        // Work: the work items first.
        let ask = ask_with("보고서 작성 언제 했지?", today, None).unwrap();
        assert_eq!(ask.domain, Some(Domain::Work));
        let (text, _, _) = search_plan(&c, &ask, None).unwrap();
        assert!(text.contains("분기 보고서"), "{text}");
    }

    /// Embeds by a fixed list of meanings: words of one meaning point the
    /// same way.
    struct Fake;
    impl Embed for Fake {
        fn embed(&self, texts: &[String], _query: bool) -> Result<Vec<Vec<f32>>> {
            const MEANINGS: &[&[&str]] = &[&["실적", "보고서"], &["바지", "유니클로"]];
            Ok(texts
                .iter()
                .map(|t| {
                    // Anything else points along the last axis.
                    let mut v = vec![0f32; MEANINGS.len() + 1];
                    for (i, m) in MEANINGS.iter().enumerate() {
                        if m.iter().any(|w| t.contains(w)) {
                            v[i] = 1.0;
                        }
                    }
                    if v.iter().all(|x| *x == 0.0) {
                        v[MEANINGS.len()] = 1.0;
                    }
                    let n = v.iter().map(|x| x * x).sum::<f32>().sqrt();
                    v.iter().map(|x| x / n).collect()
                })
                .collect())
        }
        fn name(&self) -> &str {
            "fake"
        }
    }

    #[test]
    fn rows_are_found_by_meaning_when_no_word_matches() {
        let c = db();
        let today = day("2026-12-16");
        let cache = embed::Cache::in_memory().unwrap();
        let load = || Some(Box::new(Fake) as Box<dyn Embed>);
        let go = AtomicBool::new(false);
        let meaning = Meaning::new(&load, &cache, &go);
        let ask = ask_with("실적 정리 언제 했지?", today, None).unwrap();
        let (text, note, args) = search_plan(&c, &ask, Some(&meaning)).unwrap();
        assert_eq!(note, "1건", "{text}");
        assert!(text.contains("분기 보고서"), "{text}");
        assert_eq!(args["by_meaning"], true);
        // Stopped: an error, never "no such record".
        let stop = AtomicBool::new(true);
        let empty = embed::Cache::in_memory().unwrap();
        let stopped = search_plan(&c, &ask, Some(&Meaning::new(&load, &empty, &stop)));
        assert!(stopped.is_err_and(|e| e.to_string() == llm::CANCELLED));
        // No value the user set up stands for "실적": all are as far.
        assert!(!text.contains("대신 설정된"), "{text}");
        // Without the model: nothing to go by.
        let (_, note, _) = search_plan(&c, &ask, None).unwrap();
        assert_eq!(note, "0건");
    }

    #[test]
    fn the_users_words_are_tried_everywhere_before_a_category() {
        let c = db();
        let today = day("2026-12-16");
        // "치킨" is in a gift's name: that row, not every food row.
        let ask = ask_with("치킨 먹은 게 언제였지?", today, None).unwrap();
        assert_eq!(ask.domain, Some(Domain::Food));
        let (text, note, _) = search_plan(&c, &ask, None).unwrap();
        assert_eq!(note, "1건", "{text}");
        assert!(text.contains("이창혁"), "{text}");
        // "먹을 거에": the food topic, not the word "거에".
        let ask = ask_with("먹을 거에 쓴 금액 얼마야?", today, None).unwrap();
        assert_eq!(ask.topic, Some("음식"), "{ask:?}");
        assert_eq!(ask.domain, Some(Domain::Money));
        // "산 거": spending.
        let ask = ask_with("이번 달에 선물 산 거 있어?", today, None).unwrap();
        assert_eq!(ask.domain, Some(Domain::Money));
        assert!(ask_with("커피 마신 거 이번 달에 얼마야?", today, None).is_some());
    }

    #[test]
    fn a_named_table_goes_first_and_short_words_match_whole() {
        let c = db();
        let today = day("2026-12-16");
        let ask = ask_with("AI 관련 목표 뭐 있었지?", today, None).unwrap();
        let (text, _, _) = search_plan(&c, &ask, None).unwrap();
        assert!(text.contains("음성 인식"), "{text}");
        assert!(
            !text.contains("Portraits"),
            "'ai' is not in 'portraits': {text}"
        );
        let ask = ask_with("책 산 거 얼마야?", today, None).unwrap();
        let (text, _, _) = search_plan(&c, &ask, None).unwrap();
        assert!(!text.contains("책상"), "{text}");
        // A thing with no row of its own: its category only as a total.
        let ask = ask_with("햄버거 먹은 날 언제야?", today, None).unwrap();
        let (text, _, _) = search_plan(&c, &ask, None).unwrap();
        assert!(text.contains("기록은 없습니다"), "{text}");
        assert!(text.contains("음식"), "{text}");
        assert!(
            !text.contains("서브웨이"),
            "no food row as the hamburger: {text}"
        );
        assert!(has_word("겨울 옷을 샀다", "옷") && has_word("고딩 모임 술값", "술"));
        assert!(!has_word("잠옷", "옷") && !has_word("예약", "약"));
        assert!(has_word("bhc콰삭킹", "bhc") && has_word("서브웨이 먹었다", "먹"));
    }

    #[test]
    fn a_new_question_finds_its_words_outside_the_days_carried_over() {
        let c = db();
        c.execute(
            "INSERT INTO expenses(id,name,amount,purchased_at,item_id) VALUES (10,'겨울 코트',90000,'2026-11-10',102)",
            [],
        )
        .unwrap();
        let today = day("2026-12-16");
        let first = ask_with("지난달 식비 얼마야?", today, None).unwrap();
        let prior = prior_of(&ask_json(&first)).unwrap();
        // November carried over; the trousers are of December. Not the
        // November coat in their category.
        let ask = ask_with("유니클로 바지 언제 샀지?", today, Some(&prior)).unwrap();
        assert!(ask.carried && !ask.follow_up, "{ask:?}");
        let (text, _, args) = search_plan(&c, &ask, None).unwrap();
        assert!(text.contains("유니클로 바지"), "{text}");
        assert!(!text.contains("겨울 코트"), "{text}");
        assert!(args.get("from").is_none(), "{args}");
        // A short follow-up keeps the days: "의류" in November.
        let ask = ask_with("그럼 바지는?", today, Some(&prior)).unwrap();
        assert!(ask.follow_up);
        let (text, _, _) = search_plan(&c, &ask, None).unwrap();
        assert!(!text.contains("유니클로"), "{text}");
        // Nothing in November: said so, with November's rows, not
        // December's.
        let ask = ask_with("그럼 서브웨이는?", today, Some(&prior)).unwrap();
        let (text, _, args) = search_plan(&c, &ask, None).unwrap();
        assert!(
            text.contains("기간(2026-11-01 ~ 2026-11-30)에는 '서브웨이'에 맞는 기록이 없습니다"),
            "{text}"
        );
        assert!(!text.contains("2026-12-10"), "{text}");
        assert!(args.get("from").is_some(), "{args}");
    }

    #[test]
    fn a_glance_says_what_was_done_and_what_is_still_to_come() {
        let today = day("2026-12-18");
        let mut ask = ask_with("오늘 내가 한 일이 뭔지 알아?", today, None).unwrap();
        ask.now = chrono::NaiveTime::from_hms_opt(15, 0, 0);
        let mut g = Glance::default();
        g.add(
            "events",
            &[
                json!({"d": "2026-12-18", "title": "팀 송년회", "start_at": "2026-12-18T19:00", "end_at": "2026-12-18T22:00", "location": "을지로"}),
                json!({"d": "2026-12-18", "title": "디자인 리뷰", "start_at": "2026-12-18T10:00", "end_at": "2026-12-18T11:30", "location": ""}),
            ],
            &ask,
        );
        // Begun and not over: going on, not done.
        g.add(
            "events",
            &[
                json!({"d": "2026-12-18", "title": "워크숍", "start_at": "2026-12-18T14:00", "end_at": "2026-12-18T16:00", "location": ""}),
            ],
            &ask,
        );
        // To-dos as the app stores them (done_at: Unix milliseconds, as
        // `Date.now()`), read by the tasks query itself.
        let c = db();
        c.execute_batch(
            "INSERT INTO tasks(id,title,due_at,done_at,created_at,updated_at) VALUES
             (71,'선물 사기','2026-12-18',CAST(strftime('%s','2026-12-18 12:40','utc') AS INTEGER)*1000,0,0),
             (72,'보험 갱신','2026-12-20',NULL,0,0),
             (73,'서류 내기','2026-12-18',CAST(strftime('%s','2026-12-10 09:00','utc') AS INTEGER)*1000,0,0),
             (74,'발표 준비','2026-12-25',CAST(strftime('%s','2026-12-18 09:30','utc') AS INTEGER)*1000,0,0);",
        )
        .unwrap();
        let tasks = SOURCES.iter().find(|s| s.key == "tasks").unwrap();
        let mut wide = ask.clone();
        wide.days = vec![(day("2026-12-01"), day("2026-12-31"))];
        wide.from = Some(day("2026-12-01"));
        wide.to = Some(day("2026-12-31"));
        g.add("tasks", &rows_in(&c, tasks, &wide, 100).unwrap(), &ask);
        // Done today though due next week: found by the day it was done.
        g.add("tasks_done", &tasks_done_in(&c, &ask).unwrap(), &ask);
        g.add(
            "work",
            &[
                json!({"d": "2026-12-18", "end_date": null, "status": "완료", "title": "디자인 리뷰"}),
                json!({"d": "2026-12-01", "end_date": "2026-12-12", "status": "완료", "title": "API 설계"}),
            ],
            &ask,
        );
        g.add(
            "daily",
            &[json!({"d": "2026-12-18", "label": "운동", "done": 1, "value": null, "note": "러닝 5km"})],
            &ask,
        );
        g.add(
            "expenses",
            &[
                json!({"d": "2026-12-18", "amount": 45000, "item": "선물"}),
                json!({"d": "2026-12-18", "amount": 15000, "item": "음식"}),
            ],
            &ask,
        );
        let t = g.text(&ask).unwrap();
        assert!(
            t.starts_with("한눈에 보기 (2026-12-18, 지금 15:00 기준):"),
            "{t}"
        );
        assert!(
            t.contains(
                "- 한 일: 일정 '디자인 리뷰' 10:00~11:30, 할 일 '선물 사기' 끝냄, 할 일 '발표 준비' 끝냄, 업무 '디자인 리뷰', 운동(러닝 5km)"
            ),
            "{t}"
        );
        assert!(
            t.contains("- 지금 진행 중인 일정: '워크숍' 14:00~16:00"),
            "{t}"
        );
        assert!(!t.contains("서류 내기") && !t.contains("API 설계"), "{t}");
        assert!(
            t.contains("- 아직 남은 일정: '팀 송년회' 19:00~22:00, 을지로"),
            "{t}"
        );
        assert!(
            t.contains("- 끝내지 않은 할 일: 보험 갱신 (마감 2026-12-20)"),
            "{t}"
        );
        assert!(
            t.contains("- 쓴 돈: 2건, 합계 60,000원 (선물 45,000원, 음식 15,000원)"),
            "{t}"
        );
        // Nothing worth a glance: none.
        assert!(Glance::default().text(&ask).is_none());
        // A trip from yesterday to tomorrow is going on; an all-day event
        // today is going on all day; ended yesterday, over.
        assert_eq!(event_when("2026-12-17", "2026-12-19", &ask), When::Going);
        assert_eq!(event_when("2026-12-18", "", &ask), When::Going);
        assert_eq!(
            event_when("2026-12-16T09:00", "2026-12-17T18:00", &ask),
            When::Over
        );
        assert_eq!(event_when("2026-12-18T15:30", "", &ask), When::Ahead);
        // No time of day: today's events are not sorted at all.
        ask.now = None;
        assert_eq!(
            event_when("2026-12-18T10:00", "2026-12-18T11:30", &ask),
            When::Unknown
        );
        assert_eq!(event_when("2026-12-19T10:00", "", &ask), When::Ahead);
    }

    #[test]
    fn a_daily_note_is_read_as_text_and_a_day_counts_once() {
        let c = db();
        let note = json!([{ "id": "a", "type": "paragraph", "props": { "textColor": "default" },
            "content": [{ "type": "text", "text": "러닝  5km" }], "children": [] }])
        .to_string();
        c.execute_batch(
            "INSERT INTO daily_presets(id,label,kind) VALUES (901,'운동','memo'),(902,'약','check');",
        )
        .unwrap();
        for (id, preset, note) in [
            (901, Some(901), note.as_str()),
            (902, Some(901), "스트레칭"),
            (903, None, "비가 왔다"),
            // One check, ticked on two devices.
            (904, Some(902), ""),
            (905, Some(902), ""),
        ] {
            c.execute(
                "INSERT INTO daily_logs(id,date,preset_id,done,note) VALUES (?1,'2026-12-18',?2,1,?3)",
                rusqlite::params![id, preset, note],
            )
            .unwrap();
        }
        let today = day("2026-12-18");
        let ask = ask_with("오늘 뭐 했지?", today, None).unwrap();
        let (text, _, _) = search_plan(&c, &ask, None).unwrap();
        assert!(text.contains("운동(러닝 5km)"), "{text}");
        assert!(text.contains("메모(비가 왔다)"), "{text}");
        assert!(
            !text.contains("paragraph") && !text.contains("textColor"),
            "{text}"
        );
        let head = text.lines().find(|l| l.starts_with("- 한 일")).unwrap();
        assert_eq!(head.matches('약').count(), 1, "{head}");
        let days = text.lines().find(|l| l.contains("항목별 한 날")).unwrap();
        for one in ["운동 1일", "약 1일", "메모 1일"] {
            assert!(days.contains(one), "{days}");
        }
    }

    #[test]
    fn two_days_asked_leave_out_the_days_between() {
        let c = db();
        c.execute_batch(
            "INSERT INTO work_logs(id,date,end_date,title) VALUES
               (31,'2026-12-09','2026-12-11','매장 공사'),(32,'2026-12-05','2026-12-07','창고 정리');
             INSERT INTO goals(id,title,start_date) VALUES
               (31,'물 마시기','2026-12-06'),(32,'일찍 자기','2026-12-10');",
        )
        .unwrap();
        let today = day("2026-12-16");
        let ask = ask_with("12월 3일하고 10일에 얼마 썼어?", today, None).unwrap();
        assert_eq!(ask.days.len(), 2, "{:?}", ask.days);
        let (text, _, _) = search_plan(&c, &ask, None).unwrap();
        // 콰삭킹 and 서브웨이, not 치킨 (4th) or 바지 (5th).
        assert!(text.contains("가계부: 2건, 금액 합계 34,000원"), "{text}");
        assert!(
            !text.contains("유니클로") && !text.contains("이창혁"),
            "{text}"
        );
        let ask = ask_with("12월 3일하고 10일에 뭐 했지?", today, None).unwrap();
        assert_eq!(ask.days.len(), 2, "{:?}", ask.days);
        let (text, _, _) = search_plan(&c, &ask, None).unwrap();
        // Work that spans one of the days, and a goal set on one.
        assert!(
            text.contains("매장 공사") && text.contains("일찍 자기"),
            "{text}"
        );
        assert!(
            !text.contains("창고 정리") && !text.contains("물 마시기"),
            "{text}"
        );
        // Everything up to a day: no first day.
        let mut ask = ask_with("오늘 얼마 썼어?", today, None).unwrap();
        ask.days = vec![(day("1900-01-01"), day("2026-11-30"))];
        let src = source("expenses").unwrap();
        let ids: Vec<String> = rows_in(&c, src, &ask, 100)
            .unwrap()
            .iter()
            .map(|r| s(r, "id"))
            .collect();
        assert_eq!(ids, ["3", "8", "6", "7"]);
    }

    #[test]
    fn each_word_is_looked_up_once_and_a_long_text_not_without_end() {
        let today = day("2026-12-16");
        let asked = RefCell::new(Vec::<String>::new());
        let known = |w: &str| {
            asked.borrow_mut().push(w.to_string());
            if w == "치과" {
                Seen::Named
            } else {
                Seen::No
            }
        };
        assert!(
            ask_with_records("지난달 치과 가물가물 언제 갔더라", today, None, &known).is_some()
        );
        let mut words = asked.take();
        let n = words.len();
        words.sort();
        words.dedup();
        assert_eq!(words.len(), n, "{words:?}");
        let long: String = (0..500)
            .map(|i| {
                let c = |k: u32| char::from_u32(0xAC00 + (i * 37 + k * 991) % 11172).unwrap();
                format!("{}{}{} ", c(1), c(2), c(3))
            })
            .collect();
        ask_with_records(&format!("어제 {long} 뭐 샀지?"), today, None, &known);
        let n = asked.borrow().len();
        assert!((1..=MAX_LOOKUPS).contains(&n), "{n}");
        // The lookup itself finds a short name by its full one, too.
        let c = db();
        c.execute_batch("INSERT INTO expenses(id,name,amount,purchased_at) VALUES (31,'스타벅스 강남',5000,'2026-12-01')")
            .unwrap();
        assert_eq!(seen_in_records(&c, "스벅"), Seen::Named);
    }

    #[test]
    fn a_day_with_only_a_finished_to_do_still_has_a_glance() {
        let c = db();
        c.execute_batch(
            "INSERT INTO tasks(id,title,due_at,done_at,created_at,updated_at) VALUES
             (81,'세금 신고','2025-03-31',CAST(strftime('%s','2025-03-03 11:00','utc') AS INTEGER)*1000,0,0);",
        )
        .unwrap();
        let ask = ask_with("2025년 3월 3일에 뭐 했지", day("2026-12-18"), None).unwrap();
        let (text, n) = digest(&c, &ask, &[]).unwrap();
        assert_eq!(n, 1, "{text}");
        assert!(text.contains("- 한 일: 할 일 '세금 신고' 끝냄"), "{text}");
        // Days asked apart: one done in the gap is neither shown nor counted.
        let mut apart = ask.clone();
        apart.days = vec![
            (day("2025-03-01"), day("2025-03-01")),
            (day("2025-03-05"), day("2025-03-05")),
        ];
        assert!(tasks_done_in(&c, &apart).unwrap().is_empty());
        apart.days.push((day("2025-03-03"), day("2025-03-03")));
        assert_eq!(tasks_done_in(&c, &apart).unwrap().len(), 1);
    }

    #[test]
    fn a_digest_totals_every_row_past_the_search_cap() {
        let c = db();
        c.execute_batch(
            "INSERT INTO expenses(id,name,amount,purchased_at,item_id)
             WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i+1 FROM n WHERE i<700)
             SELECT 5000+i, '분식 '||i, 1000, '2025-01-01', 101 FROM n;",
        )
        .unwrap();
        let today = chrono::NaiveDate::from_ymd_opt(2026, 12, 18).unwrap();
        let ask = ask_with("2025년 1월 1일 지출 정리해줘", today, None).unwrap();
        // 700 rows: past `ROW_CAP` (600), which once capped the digest.
        let (text, n) = digest(&c, &ask, &["expenses"]).unwrap();
        assert_eq!(n, 700, "{text}");
        assert!(
            text.contains("가계부: 700건, 금액 합계 700,000원"),
            "{text}"
        );
    }

    #[test]
    fn totals_count_every_row_not_only_the_first_read() {
        let c = db();
        c.execute_batch(
            "INSERT INTO expenses(id,name,amount,purchased_at,item_id)
             WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i+1 FROM n WHERE i<450)
             SELECT 1000+i, '분식 '||i, 1000, '2025-01-01', 101 FROM n;",
        )
        .unwrap();
        let args = json!({ "query": "음식", "table": "expenses" });
        let (text, note) = search_records_in(&c, &args, true).unwrap();
        assert_eq!(note, "453건", "{text}");
        assert!(text.contains("금액 합계 491,000원"), "{text}");
    }

    #[test]
    fn a_value_stands_for_a_word_only_when_clearly_closest() {
        // Measured: "치킨" to 음식 0.668, 굿즈 0.597; "책" 0.606 vs 0.598.
        assert_eq!(pick(&[0.597, 0.668, 0.564]), Some(1));
        assert_eq!(pick(&[0.606, 0.598]), None);
        assert_eq!(pick(&[0.511, 0.502]), None);
        assert_eq!(pick(&[0.7]), Some(0));
        assert_eq!(pick(&[]), None);
    }

    #[test]
    fn only_some_of_the_last_search_narrows_it() {
        let today = day("2026-12-18");
        let first = ask_with("나 택시 습관적으로 타는거 같음..", today, None).unwrap();
        assert_eq!(first.query, "택시");
        let prior = prior_of(&ask_json(&first));
        // "야근땜에 탄거만 치면": the taxi rides on late-work days.
        let next = ask_with("야근땜에 탄거만 치면", today, prior.as_ref()).unwrap();
        assert!(next.query.contains("택시"), "{}", next.query);
        assert!(next.query.contains("야근"), "{}", next.query);
        assert!(only_some(&["음식만"]));
        assert!(!only_some(&["10만", "그만", "오랜만"]));
    }

    #[test]
    fn a_word_the_records_hold_makes_a_record_question() {
        let c = db();
        let today = day("2026-12-16");
        // Names, titles, labels; not long text (the diary's "산책").
        assert_eq!(seen_in_records(&c, "서브웨이"), Seen::Named);
        assert_eq!(seen_in_records(&c, "외식"), Seen::Named);
        assert_eq!(seen_in_records(&c, "산책"), Seen::InText);
        assert_eq!(seen_in_records(&c, "16"), Seen::No);
        assert_eq!(seen_in_records(&c, "제주"), Seen::No);
        // "서브웨이 요즘 자주가나" says little else: a record question only
        // because the ledger has 서브웨이.
        let t = "서브웨이 요즘 자주가나";
        assert!(ask_with(t, today, None).is_none());
        let a = ask_with_records(t, today, None, &|w| seen_in_records(&c, w)).unwrap();
        assert_eq!(a.query, "서브웨이");
        // Advice is not, whatever it names.
        let t = "파스타집 가면 뭐 시켜야 맛있냐";
        assert!(ask_with_records(t, today, None, &|w| seen_in_records(&c, w)).is_none());
    }

    /// The app's search of `text`, as `answer_with` makes it: (what the model
    /// reads, the search to go on from).
    fn asked(c: &Connection, text: &str, prior: Option<&Prior>) -> (String, Option<Prior>) {
        let set = values::all(c).unwrap();
        let known = |w: &str| seen_in_records(c, w);
        let today = day("2026-12-16");
        match ask_naming(text, today, prior, &known, &set, &titles::all(c)) {
            Some(a) => (search_plan(c, &a, None).unwrap().0, prior_of(&ask_json(&a))),
            None => ("기록 질문이 아님".into(), None),
        }
    }

    #[test]
    fn a_state_of_two_words_is_counted_and_gone_on_from() {
        let c = db();
        c.execute_batch(
            "INSERT INTO option_items(id,set_key,label,sort) VALUES
               (301,'expense.status','접수 완료',1),(302,'expense.status','구매 완료',2);
             UPDATE expenses SET status_id=301 WHERE id IN (1,6);
             UPDATE expenses SET status_id=302 WHERE id IN (2,4,5);",
        )
        .unwrap();
        // Each goes on from the one before in its talk.
        let talks: [&[(&str, &str)]; 3] = [
            &[
                (
                    "내 가계부에서 접수 완료 상태인 금액의 총합을 알려줘",
                    "2건, 금액 합계 55,000원",
                ),
                (
                    "아니 데이터가 존재할 텐데 다시 확인해줘",
                    "2건, 금액 합계 55,000원",
                ),
                ("이번 달만 보면?", "1건, 금액 합계 25,000원"),
                ("그럼 구매 완료는?", "3건, 금액 합계 66,000원"),
                ("그중에 음식만", "1건, 금액 합계 9,000원"),
                // In no such row: those it is in, whatever their state.
                ("구매 완료된 콰삭킹 얼마야", "콰삭킹 | 25,000원"),
            ],
            &[
                ("접수완료 얼마야", "2건, 금액 합계 55,000원"),
                ("음식은 빼고", "1건, 금액 합계 30,000원"),
                ("목록으로 보여줘", "1건, 금액 합계 30,000원"),
                // Nothing of it: not what is to eat next.
                ("저녁 뭐 먹지", "기록 질문이 아님"),
            ],
            &[
                ("접수완료 얼마야", "2건, 금액 합계 55,000원"),
                ("콰삭킹만 골라줘", "상태 '접수 완료' '콰삭킹': 1건"),
            ],
        ];
        for talk in talks {
            let mut prior = None;
            for (text, want) in talk {
                let (found, next) = asked(&c, text, prior.as_ref());
                assert!(found.contains(want), "{text}: {found}");
                prior = next;
            }
        }
        // The model's own search, which splits nothing either.
        let args = json!({ "query": "접수 완료", "table": "expenses" });
        let (found, note) = search_records_in(&c, &args, true).unwrap();
        assert_eq!(note, "2건", "{found}");
    }

    /// What one is asked in everyday words, with no quotes, and what is not of
    /// the records though their words are in it.
    #[test]
    fn everyday_wording_finds_what_is_meant() {
        let c = db();
        c.execute_batch(
            "INSERT INTO subscriptions(name,amount,day,active) VALUES
               ('음악앱 구독',9000,5,1),('한빛 튼튼 건강보험',30000,7,1),('옛 잡지',5000,1,0);
             INSERT INTO memos(title,body) VALUES ('키보드 후보','레이저 키보드 15만원');
             INSERT INTO tasks(title,due_at,done_at) VALUES
               ('이삿짐 싸기','2027-05-01',NULL),('우유 사기','2026-12-15',1765000000000);
             INSERT INTO expenses(name,amount,purchased_at) VALUES
               ('별다방 라떼',4000,'2026-12-11'),('별다방 크로플',6000,'2026-12-13'),
               ('동네 도넛',3000,'2026-12-14'),('골목 생맥주',5000,'2026-12-10'),
               ('눈사랑안과',20000,'2026-12-09'),('새봄 약국',7000,'2026-12-09'),
               ('헤어별빛',25000,'2026-07-01'),('헤어 스프레이',9000,'2026-07-01'),('남성 커트',20000,'2026-07-02'),
               ('플리츠 스커트',39000,'2026-07-03'),('머리끈',3000,'2026-07-04'),
               ('레드와인',8000,'2026-07-05'),('환급 신청하고 산 우표',500,'2026-07-06');
             INSERT INTO memos(title,body) VALUES ('고양이 예방접종','봄');
             INSERT INTO option_items(id,set_key,label,sort) VALUES
               (401,'expense.item','굿즈',1),(402,'expense.location','현금',1),
               (403,'expense.location','카드',2);
             INSERT INTO expenses(name,amount,purchased_at,item_id,location_id) VALUES
               ('별그룹 굿즈 모음',50000,'2025-12-25',401,402),
               ('별그룹 열쇠고리',8000,'2025-08-02',401,403);",
        )
        .unwrap();
        for (text, want) in [
            // No payment has both words: said so, with those of the rarer one.
            (
                "별다방 도넛 얼마였지",
                "'별다방' 2건, '도넛' 1건입니다. 아래는 '도넛'의",
            ),
            ("보험료 얼마야", "한빛 튼튼 건강보험 | 30,000원"),
            ("한빛 건강보험 얼마 나가", "지금 한 달에 30,000원"),
            (
                "구독료 다 합치면 얼마야",
                "지금 쓰는 것 2건, 한 달에 39,000원; 해지한 것 1건",
            ),
            // Due in five months, and the one done is not of them.
            ("할 일 몇 개야?", "끝내지 않은 할 일: 모두 1건"),
            ("안 끝난 거 뭐 있지", "끝내지 않은 할 일: 모두 1건"),
            ("끝낸 할일 있음?", "끝낸 할 일: 모두 1건"),
            ("해지한 구독 뭐 있어", "해지한 것 1건)\n- 옛 잡지"),
            ("지금 구독중인거 다 합치면 얼마냐", "한 달에 39,000원"),
            ("여태 쓴 돈", "가계부: 24건"),
            // Kinds of things, by what a receipt says of them.
            ("술 얼마나 샀어", "골목 생맥주"),
            ("별다방 도넛 합쳐서 몇번 샀어", "3건, 금액 합계 13,000원"),
            ("병원이나 약국 간거 있었나", "2건, 금액 합계 27,000원"),
            (
                "작년 8월이랑 12월 중에 언제 더 썼어",
                "월별 합계: 2025-12 50,000원 (1건), 2025-08 8,000원 (1건)",
            ),
            ("작년에 달마다 얼마 썼지", "월별 합계: 2025-12"),
            ("가장 최근에 산거 한개만", "최신 순"),
            ("12/9부터 12/10까지 쓴거 중에 제일 큰거", "금액 큰 순"),
            // Words of the question, none of them in a row.
            ("작년 크리스마스날 뭐 샀는지 기억 안남", "별그룹 굿즈 모음"),
            ("별그룹 굿즈에 쓴 돈", "2건, 금액 합계 58,000원"),
            ("만원 이하로 산 굿즈 있나", "가계부: 1건, 금액 합계 8,000원"),
            (
                "현금이랑 카드로 긁은거 각각 얼마",
                "구매처별: 현금 50,000원 (1건), 카드 8,000원 (1건)",
            ),
            ("도넛 시켜먹은거 몇번인지 세어봐", "'도넛': 1건"),
            ("음성 인식에 쓴 돈 있어?", "가계부와 정기 결제에는"),
            ("식비 11월꺼 얼마야", "1건, 금액 합계 7,000원"),
            ("음악앱 어떻게 해지해?", "기록 질문이 아님"),
            ("음식 먹으면 왜 졸려?", "기록 질문이 아님"),
            ("도넛 땡기네", "기록 질문이 아님"),
            // Of things in general, whatever price or category is in it.
            ("1000만원 이상 증여하면 세금 얼마야?", "기록 질문이 아님"),
            ("음식은 얼마나 씹어야 해?", "기록 질문이 아님"),
            ("음식에 얼마나 꼴아박음", "3건, 금액 합계 41,000원"),
            ("3만원 이하 선물 골라줘", "기록 질문이 아님"),
            // A kind by other names, not by what is merely spelled with one.
            ("미용실에 얼마 썼어", "'미용실': 2건, 금액 합계 45,000원"),
            ("술에 쓴 돈", "'술': 3건, 금액 합계 43,000원"),
            // One noun twice is no name of two words.
            (
                "고양이가 물을 안 마셔 고양이는 물을 얼마나 마셔야 해?",
                "기록 질문이 아님",
            ),
            // Nothing but words of the records, and a word of none.
            ("레이저 키보드 적은거 가격", "레이저 키보드 15만원"),
            ("보험을 너무 많이 든거 같은데 몇개지", "한빛 튼튼 건강보험"),
            ("도넛 반죽 비율이 뭐야", "기록 질문이 아님"),
            ("건강보험 결제일", "정기 결제 검색 '건강보험': 1건"),
        ] {
            let found = asked(&c, text, None).0;
            assert!(found.contains(want), "{text}: {found}");
        }
    }

    #[test]
    fn goals_are_counted_with_the_whole_they_are_part_of() {
        let c = db();
        c.execute_batch(
            "INSERT INTO option_items(id,set_key,label,sort) VALUES
               (501,'goal.status','예정',1),(502,'goal.status','완료',2),(503,'goal.category','게임',2);
             UPDATE goals SET status_id=501;
             INSERT INTO goals(title,body,category_id,status_id) VALUES
               ('별 모으기','지금까지: 3건',503,502),('동굴 탈출',NULL,503,501),
               ('탑 오르기',NULL,503,501),('책 읽기',NULL,NULL,502);",
        )
        .unwrap();
        for (text, want) in [
            (
                "목표 총 몇개고 완료는 몇개야",
                "목표는 모두 5개이고, 그중 상태가 '완료'인 것은 2개입니다.",
            ),
            // Of the games, not of every goal.
            (
                "게임 목표 총 몇개고 완료는 몇개야",
                "분류가 '게임'인 목표는 모두 3개이고, 그중 상태가 '완료'인 것은 1개입니다.",
            ),
            (
                "게임 목표 몇개야",
                "목표는 모두 5개이고, 그중 분류가 '게임'인 것은 3개입니다.",
            ),
            ("목표 몇개 중에 몇개 완료했어", "상태별: 예정 3건, 완료 2건"),
        ] {
            let set = values::all(&c).unwrap();
            let known = |w: &str| seen_in_records(&c, w);
            let names = titles::all(&c);
            let a = ask_naming(text, day("2026-12-16"), None, &known, &set, &names).unwrap();
            let found = search_plan(&c, &a, None).unwrap().0;
            let block = record_block(&a, text, &found, true, false);
            assert!(block.contains(want), "{text}: {block}");
        }
    }

    #[test]
    fn a_record_named_in_a_question_comes_first() {
        let c = db();
        c.execute_batch(
            "INSERT INTO events(title,start_at) VALUES ('민수 형 결혼식','2026-12-20T13:00');
             INSERT INTO goals(title,end_date) VALUES ('주가 알림 앱','2027-03-31');
             INSERT INTO expenses(name,amount,purchased_at) VALUES
               ('11월 교통비',62000,'2026-12-02'),('교통비 환급',1000,'2026-11-20'),
               ('별다방 점심',9000,'2026-11-01'),('점심 별다방',8000,'2026-12-01');",
        )
        .unwrap();
        for (text, first) in [
            ("민수형 결혼식 언제야?", "민수 형 결혼식"),
            // Not about shares.
            ("주가 알림 앱 언제까지야?", "주가 알림 앱"),
            // The month is of the name, not when it was paid.
            ("11월 교통비 얼마였지", "11월 교통비"),
            ("별다방 점심 얼마 주고 샀더라", "별다방 점심"),
        ] {
            let found = asked(&c, text, None).0;
            let row = found.lines().find(|l| l.starts_with("- "));
            assert!(row.is_some_and(|l| l.contains(first)), "{text}: {found}");
        }
    }

    #[test]
    fn a_sum_on_the_answer_before_is_no_search() {
        let today = day("2026-12-18");
        let first = ask_with("메가커피랑 스벅 이번달에 얼마 썼어", today, None).unwrap();
        let prior = prior_of(&ask_json(&first));
        for t in [
            "걍 메가만 갔으면 얼마 아꼈냐 대충",
            "그럼 남은날 하루에 얼마씩 쓰면됨",
        ] {
            assert!(ask_with(t, today, prior.as_ref()).is_none(), "{t}");
        }
        // General questions after a record answer.
        for t in [
            "오메가3 빈속에 먹어도됨?",
            "요즘 친구 결혼식 축의금 보통 얼마함",
            "잠만 성수동 요즘 뭐 핫함?",
            "보험 갱신 보통 어케 하는거야",
            "ㅇㅇ 수욜 진짜 빡셌음 위로좀",
        ] {
            assert!(ask_with(t, today, prior.as_ref()).is_none(), "{t}");
        }
    }

    #[test]
    fn new_words_no_record_holds_are_a_question_of_their_own() {
        let today = day("2026-12-18");
        let first = ask_with("이번달 커피 얼마 썼어?", today, None).unwrap();
        let prior = prior_of(&ask_json(&first));
        let none = |_: &str| Seen::No;
        let named = |_: &str| Seen::Named;
        let python = |w: &str| match w {
            "파이썬" | "커피" => Seen::Named,
            _ => Seen::No,
        };
        for t in [
            "제주도 맛집 어디임",
            "제주도 맛집 어디야?",
            "파이썬은 왜 느려",
            "동지가 언제야 올해",
            "그림은 어떻게 그려?",
            "그룹은 뭐가 좋아?",
        ] {
            assert!(
                ask_with_records(t, today, prior.as_ref(), &none).is_none(),
                "{t}"
            );
        }
        let t = "제주도 맛집 어디임";
        assert!(ask_with_records(t, today, prior.as_ref(), &named).is_some());
        // A category word, or the user insisting, still goes on.
        let t = "그럼 바지는?";
        assert!(ask_with_records(t, today, prior.as_ref(), &none).is_some());
        let t = "아니 분명 메가커피 갔는데";
        assert!(ask_with_records(t, today, prior.as_ref(), &none).is_some());
        // A sign of going on beyond a bare question word keeps the thread.
        for t in [
            "회식도 포함된거야?",
            "아빠꺼는",
            "젤 싸게 먹은날은",
            "그니까ㅡㅡ 담주는 좀 나음?",
        ] {
            assert!(
                ask_with_records(t, today, prior.as_ref(), &none).is_some(),
                "{t}"
            );
        }
        // A to-do's "하면 되지" is no sum on the answer before.
        let t = "그럼 오늘 할 일 뭐부터 하면 돼?";
        assert!(ask_with(t, today, prior.as_ref()).is_some());
        // "너" asking what the user said is still the records.
        let t = "너 혹시 지난주 회의에서 무슨 얘기 했는지 알아?";
        assert!(ask_with(t, today, None).is_some());
        // A known word with only a question to go on, or asked of the bot.
        for t in ["파이썬 리스트 정렬 알려줘", "너는 커피 좋아해?"] {
            assert!(ask_with_records(t, today, None, &python).is_none(), "{t}");
        }
    }

    #[test]
    fn a_goal_still_running_is_found_but_not_listed_as_done() {
        let c = db();
        c.execute_batch(
            "INSERT INTO goals(id,title,summary,start_date,end_date) VALUES
               (3,'주 3회 운동하기','헬스나 러닝','2026-11-01','2026-12-31');",
        )
        .unwrap();
        let (text, note) = search_records_in(
            &c,
            &json!({ "query": "러닝", "from": "2026-12-01", "to": "2026-12-18" }),
            true,
        )
        .unwrap();
        assert!(text.contains("주 3회 운동하기"), "{note} {text}");
        let a = ask_with("오늘 뭐했어", day("2026-12-18"), None).unwrap();
        let (text, _) = digest(&c, &a, &[]).unwrap();
        assert!(!text.contains("주 3회 운동하기"), "{text}");
        let (text, _) = digest(&c, &a, &["goals"]).unwrap();
        assert!(text.contains("주 3회 운동하기"), "{text}");
    }

    #[test]
    fn what_was_done_is_not_looked_for_in_days_to_come() {
        let today = day("2026-12-18");
        let first = ask_with("내일 일정 뭐야", today, None).unwrap();
        assert!(first.days.iter().all(|d| d.0 > today), "{first:?}");
        let prior = prior_of(&ask_json(&first));
        let a = ask_with("아 근데 꽃 삿나", today, prior.as_ref()).unwrap();
        assert!(a.days.iter().all(|d| d.0 <= today), "{a:?}");
        // Asked of those days still, it keeps them.
        let a = ask_with("거기 몇시까지 가?", today, prior.as_ref()).unwrap();
        assert!(a.days.iter().all(|d| d.0 > today), "{a:?}");
    }

    #[test]
    fn days_are_read_against_the_days_talked_about() {
        let today = day("2026-12-18");
        let span = |a: &str, b: &str| vec![(day(a), day(b))];
        let next = |first: &str, then: &str| {
            let first = ask_with(first, today, None).unwrap();
            let prior = prior_of(&ask_json(&first));
            ask_with(then, today, prior.as_ref()).unwrap()
        };
        // The weekend before the one asked about, not before today.
        let a = next("지난 주말에 돈 얼마 썼어", "그전주말은");
        assert_eq!(a.days, span("2026-12-05", "2026-12-06"));
        assert!(!a.query.contains("그전"), "{a:?}");
        let a = next("그저께 일기 뭐라고 썼지", "그 전날은?");
        assert_eq!(a.days, span("2026-12-15", "2026-12-15"));
        let a = next("이번달 지출", "그전달은");
        assert_eq!(a.days, span("2026-11-01", "2026-11-30"));
        // Each day asked about moves on its own.
        let a = next("12월 1일이랑 15일 일기 뭐 썼지", "그 전날은");
        assert_eq!(
            a.days,
            vec![
                (day("2026-11-30"), day("2026-11-30")),
                (day("2026-12-14"), day("2026-12-14"))
            ]
        );
        // A month before single days: those days, not whole months.
        let a = next("12월 1일이랑 15일 일기 뭐 썼지", "그전달은");
        assert_eq!(
            a.days,
            vec![
                (day("2026-11-01"), day("2026-11-01")),
                (day("2026-11-15"), day("2026-11-15"))
            ]
        );
        // This month on its 1st (one day so far): still the month before.
        let first_day = day("2026-12-01");
        let first = ask_with("이번달 지출", first_day, None).unwrap();
        assert_eq!(first.days, span("2026-12-01", "2026-12-01"));
        let prior = prior_of(&ask_json(&first));
        let a = ask_with("그전달은", first_day, prior.as_ref()).unwrap();
        assert_eq!(a.days, span("2026-11-01", "2026-11-30"));
        // Days named on the 1st, or from it, stay days.
        for (q, from, to) in [
            ("오늘 일기 뭐 썼지", "2026-11-01", "2026-11-01"),
            ("12월 1일 일기 뭐 썼지", "2026-11-01", "2026-11-01"),
            ("이번달 1일 일기 뭐 썼지", "2026-11-01", "2026-11-01"),
            ("12월 1일부터 3일까지 지출", "2026-11-01", "2026-11-03"),
        ] {
            let on = if q.contains("부터") {
                today
            } else {
                first_day
            };
            let first = ask_with(q, on, None).unwrap();
            let prior = prior_of(&ask_json(&first));
            let a = ask_with("그전달은", on, prior.as_ref()).unwrap();
            assert_eq!(a.days, span(from, to), "{q}");
        }
        // Before every date up to now there is nothing to move to.
        let first = ask_with("지금까지 택시 얼마 탔어", today, None).unwrap();
        let prior = prior_of(&ask_json(&first));
        let a = ask_with("그전엔", today, prior.as_ref());
        assert!(
            a.as_ref()
                .is_none_or(|a| a.days.iter().all(|d| d.0 >= day("1900-01-01"))),
            "{a:?}"
        );
        // On a Sunday, after tomorrow's plans, the weekend under way.
        let sunday = day("2026-12-20");
        let first = ask_with("내일 일정 있나", sunday, None).unwrap();
        let prior = prior_of(&ask_json(&first));
        let a = ask_with("주말은", sunday, prior.as_ref()).unwrap();
        assert_eq!(a.days, span("2026-12-19", "2026-12-20"));
        // 그전 that is not a period of its own moves nothing.
        for then in ["그전부터 사고싶던 신발 샀나", "그 앞 카페에서 얼마 썼지"]
        {
            let first = ask_with("지난 주말에 돈 얼마 썼어", today, None).unwrap();
            let prior = prior_of(&ask_json(&first));
            let a = ask_with(then, today, prior.as_ref());
            assert!(
                a.as_ref()
                    .is_none_or(|a| a.days != span("2026-12-05", "2026-12-06")),
                "{then}: {a:?}"
            );
        }
        // The weekend of the week talked about; after days ahead, the
        // coming one, unless asked what was done.
        let a = next("다음 주 일정 알려줘", "주말엔 뭐 있어?");
        assert_eq!(a.days, span("2026-12-26", "2026-12-27"));
        assert_eq!(a.domain, Some(Domain::Plan));
        for then in ["금요일엔 뭐 있어?", "금요일은?"] {
            let a = next("다음 주 일정 알려줘", then);
            assert_eq!(a.days, span("2026-12-25", "2026-12-25"), "{then}");
        }
        let a = next("지지난주 뭐 했어?", "금요일은?");
        assert_eq!(a.days, span("2026-12-04", "2026-12-04"));
        let a = next("다음 주 일정 알려줘", "이번 주 금요일은?");
        assert_eq!(a.days, span("2026-12-18", "2026-12-18"));
        let a = next("내일 일정 있나", "주말은");
        assert_eq!(a.days, span("2026-12-19", "2026-12-20"));
        for then in ["주말에 산 거 있나", "주말 결제 있어?"] {
            let a = next("내일 일정 있나", then);
            assert_eq!(a.days, span("2026-12-12", "2026-12-13"), "{then}");
        }
        // Set against the usual: the past month.
        let a = next("오늘 점심 얼마 썼어", "평소에 비하면");
        assert_eq!(a.days, span("2026-11-18", "2026-12-18"));
        assert!(!a.query.contains("평소"), "{a:?}");
    }

    #[test]
    fn a_goal_is_checked_with_what_it_is_about() {
        assert_eq!(
            goal_check("그럼 이번달 목표 150 넘은거아님?"),
            ["expenses", "goals"]
        );
        assert_eq!(goal_check("나 이번달 좀 막쓰나?"), ["expenses", "goals"]);
        assert_eq!(
            goal_check("목표 주3회엿나 그거 지키고있는거임?"),
            ["goals", "daily"]
        );
        assert!(goal_check("올해 목표 뭐였지").is_empty());
        assert!(goal_check("어제 돈 얼마 썼어").is_empty());
        assert_eq!(
            goal_check("이번달 저축 목표 달성 가능?"),
            ["expenses", "goals"]
        );
        assert_eq!(
            goal_check("요즘 돈 너무 많이 쓰는거 같은데"),
            ["expenses", "goals"]
        );
        // Writing a lot, and the biggest spending, are not checks.
        assert!(goal_check("지난달 일기 대충 어떤 얘기 많이 썼어").is_empty());
        assert!(goal_check("요즘 내가 뭐에 돈 제일 많이 쓰는지 알아?").is_empty());
    }

    #[test]
    fn words_no_record_holds_are_not_searched_for() {
        let known = |w: &str| match w {
            "향수" | "약국" | "팀장" => Seen::Named,
            "꽃" | "집" | "책" => Seen::InText,
            _ => Seen::No,
        };
        let words = |q: &str| only_found(q, &known);
        let w = |s: &str, m: &[&str]| (s.to_string(), m.iter().map(|x| x.to_string()).collect());
        assert_eq!(
            words("향수 브랜드 가물가물"),
            w("향수", &["브랜드", "가물가물"])
        );
        // Without the particle, when that is found.
        assert_eq!(words("약국서"), w("약국", &[]));
        assert_eq!(words("꽃은"), w("꽃", &[]));
        // A shop no record has, with only a kind word besides: the words as
        // they were, so the search finds none rather than every payment.
        assert_eq!(words("다이소 지출"), w("다이소 지출", &[]));
        assert_eq!(words("큰일남"), w("큰일남", &[]));
        // A word of one syllable is no stand-in for a name left out.
        assert_eq!(words("집 와이파이 비번"), w("집 와이파이 비번", &[]));
        assert_eq!(words("책 다읽 안나"), w("책", &["다읽", "안나"]));
    }

    #[test]
    fn the_block_says_which_words_no_record_has() {
        let c = db();
        c.execute_batch(
            "INSERT INTO expenses(id,name,amount,purchased_at) VALUES
               (30,'메가커피 아메리카노',2000,'2026-12-10');",
        )
        .unwrap();
        let known = |w: &str| seen_in_records(&c, w);
        let today = day("2026-12-18");
        let a = ask_with_records("메가커피 다이소 얼마 썼어", today, None, &known).unwrap();
        assert_eq!(
            a.missing,
            vec!["다이소".to_string()],
            "{a:?} {:?} {:?}",
            known("메가커피"),
            known("다이소")
        );
        let (text, _, _) = search_plan(&c, &a, None).unwrap();
        assert!(text.starts_with("참고로 질문의 말 중 '다이소'"), "{text}");
        // Only a shop no record has: searched for as it is, nothing found.
        // A kind word the records hold ("지출" in a row) is no thing found:
        // still a search for 다이소, not every payment.
        c.execute(
            "INSERT INTO expenses(id,name,amount,purchased_at,memo) VALUES (31,'관리비',90000,'2026-12-05','지출 정리')",
            [],
        )
        .unwrap();
        assert_ne!(known("지출"), Seen::No);
        for t in ["이번달 다이소 얼마 썼어", "이번달 다이소 지출"] {
            let a = ask_with_records(t, today, None, &known).unwrap();
            assert!(
                a.missing.is_empty() && a.query.contains("다이소"),
                "{t}: {a:?}"
            );
        }
    }

    #[test]
    fn a_thing_with_no_kind_is_looked_for_past_the_first_tables() {
        let c = db();
        c.execute_batch(
            "INSERT INTO goals(id,title,start_date) VALUES (2,'택시 줄이기','2026-12-01');
             INSERT INTO expenses(id,name,amount,purchased_at) VALUES
               (20,'야근 택시',14200,'2026-12-04'),
               (21,'크리스마스 이브 케이크',32000,'2026-12-15');",
        )
        .unwrap();
        let today = day("2026-12-16");
        // One goal has 택시; the rides are in the ledger, further on.
        let a = ask_with("나 택시 습관적으로 타는거 같음..", today, None).unwrap();
        assert_eq!(a.query, "택시");
        let (text, note, _) = search_plan(&c, &a, None).unwrap();
        assert!(
            text.contains("택시 줄이기") && text.contains("야근 택시"),
            "{text}"
        );
        assert_eq!(note, "2건");
        assert_eq!(
            text.matches("기록에서 검색한 결과입니다.").count(),
            1,
            "{text}"
        );
        // Spacing aside: "크리스마스이브" finds "크리스마스 이브".
        let a = ask_with("크리스마스이브에 뭐 샀더라", today, None).unwrap();
        let (text, _, _) = search_plan(&c, &a, None).unwrap();
        assert!(text.contains("케이크"), "{text}");
    }

    #[test]
    fn spending_is_shown_with_the_goal_it_is_set_against() {
        let c = db();
        c.execute_batch(
            "INSERT INTO goals(id,title,start_date,end_date) VALUES
               (3,'12월 지출 150만원 이하','2026-12-01','2026-12-31');
             INSERT INTO events(id,title,start_at,end_at) VALUES
               (4,'주간 회의','2026-12-16T10:00','2026-12-16T11:00');
             INSERT INTO expenses(id,name,amount,purchased_at) VALUES
               (30,'점심 초밥',15000,'2026-12-15');",
        )
        .unwrap();
        let today = day("2026-12-18");
        for q in ["나 이번달 좀 막쓰나?", "이번달 목표 150 넘은거아님?"] {
            let a = ask_with(q, today, None).unwrap();
            let (text, _, _) = search_plan(&c, &a, None).unwrap();
            assert!(
                text.contains("150만원 이하") && text.contains("점심 초밥"),
                "{q}: {text}"
            );
            // The week's plans are not what was asked.
            assert!(!text.contains("주간 회의"), "{q}: {text}");
        }
        // A goal about one thing: that thing's spending, not every payment.
        c.execute_batch(
            "INSERT INTO goals(id,title,start_date,end_date) VALUES
               (5,'택시 줄이기','2026-12-01','2026-12-31');
             INSERT INTO expenses(id,name,amount,purchased_at) VALUES
               (31,'야근 택시',14200,'2026-12-11');",
        )
        .unwrap();
        let a = ask_with("이번달 택시 목표 넘었어?", today, None).unwrap();
        let (text, _, _) = search_plan(&c, &a, None).unwrap();
        assert!(
            text.contains("택시 줄이기") && text.contains("야근 택시"),
            "{text}"
        );
        assert!(!text.contains("점심 초밥"), "{text}");
        // A goal no payment is named for: every payment, said to be that.
        let a = ask_with("이번달 저축 목표 달성 가능?", today, None).unwrap();
        let (text, _, _) = search_plan(&c, &a, None).unwrap();
        // (Either note: no row with the words, or no payment with them.)
        assert!(
            (text.contains("그 기간의 지출 전체")
                || text.contains("그대로 들어간 기록은 없습니다"))
                && text.contains("점심 초밥"),
            "{text}"
        );
    }
}
