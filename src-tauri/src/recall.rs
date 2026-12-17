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
        }
    }

    fn from_key(k: &str) -> Option<Domain> {
        [
            Domain::Money,
            Domain::Work,
            Domain::Goal,
            Domain::Food,
            Domain::Daily,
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

/// "산 거", "산 게": bought (alone, "산" may be a mountain).
const BOUGHT: &[&str] = &["산", "산거", "산게", "산건", "산것", "산걸", "샀던"];

/// The kind of record the message asks about, when its words say so.
fn signal_of(text: &str, topic: Option<&str>) -> Option<Domain> {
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
    } else if has(MONEY) || word(&money_word) || word(&|w| BOUGHT.contains(&w)) {
        Some(Domain::Money)
    } else if has(WORK) {
        Some(Domain::Work)
    } else if topic == Some("음식")
        || word(&|w| w.starts_with('먹') || w.starts_with("마신") || w.starts_with("마셨"))
    {
        Some(Domain::Food)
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
}

impl<'a> Meaning<'a> {
    pub(super) fn new(
        load: &'a dyn Fn() -> Option<Box<dyn Embed>>,
        cache: &'a embed::Cache,
    ) -> Self {
        Meaning {
            load,
            model: std::cell::OnceCell::new(),
            cache,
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
        let vs = embed::vectors(m.cache, model, &items)?;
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
    for w in &own {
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
        .filter(|l| !l.starts_with('#') && !l.trim().is_empty())
        .filter(|l| l.contains("검색"))
        .collect();
    format!(
        "질문의 말이 들어간 기록은 없습니다. 참고로 {} 전체의 건수와 합계입니다(질문한 것만의 금액이 아님):\n{}\n질문이 이 분류 전체를 물은 것이 아니면, 물은 것의 기록은 없다고 답하세요.",
        r.said,
        heads.join("\n")
    )
}

/// The rows of `src` within the question's days, newest first (at most
/// `ROW_CAP`).
fn rows_in(c: &Connection, src: &Source, ask: &RecordAsk) -> Result<Vec<Value>> {
    let mut sql = format!("{} WHERE 1=1", src.select);
    let mut ps: Vec<rusqlite::types::Value> = Vec::new();
    if let Some(f) = ask.from.filter(|f| !open_start(*f)) {
        ps.push(rusqlite::types::Value::Text(
            f.format("%Y-%m-%d").to_string(),
        ));
        sql += &format!(" AND {} >= ?{}", src.end, ps.len());
    }
    if let Some(t) = ask.to {
        ps.push(rusqlite::types::Value::Text(
            t.format("%Y-%m-%d").to_string(),
        ));
        sql += &format!(" AND {} <= ?{}", src.date, ps.len());
    }
    sql += &format!(" ORDER BY {} DESC LIMIT {ROW_CAP}", src.date);
    db::query_json(c, &sql, &ps)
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
        for r in rows_in(c, src, ask)? {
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
    let vs = embed::vectors(meaning.cache, model, &items)?;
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
        let body: Vec<&str> = mine.iter().map(|l| l.1.as_str()).collect();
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
    // "AI 관련 목표": the goals first, searched for "AI".
    let table_word = |w: &str| source(w).is_some() || GENERIC.contains(&w);
    let named = ask.query.split_whitespace().find_map(source);
    let without = |s: &str| {
        s.split_whitespace()
            .filter(|w| !table_word(w))
            .collect::<Vec<_>>()
            .join(" ")
    };
    let mut own_ask = ask.clone();
    own_ask.query = without(&ask.query);
    own_ask.asked = without(&ask.asked);
    let Some(domain) = own_ask
        .domain
        .filter(|_| own_ask.table.is_none() && !own_ask.query.is_empty())
    else {
        return search_ask(c, ask);
    };
    let ask = &own_ask;
    let mut order: Vec<Vec<&str>> = named.map(|s| vec![s.key]).into_iter().collect();
    for tier in tiers(domain) {
        let rest: Vec<&str> = tier
            .iter()
            .copied()
            .filter(|k| named.is_none_or(|s| s.key != *k))
            .collect();
        if !rest.is_empty() {
            order.push(rest);
        }
    }
    let narrow = ask.topic.is_none();
    let own = ask.asked.split_whitespace().count();
    // A row must have all of the user's words to end the search; a topic's
    // words are alternatives.
    let need = if ask.topic.is_some() { 1 } else { own.max(1) };
    let mut args = ask.args();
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
    for tier in &order {
        let (text, note, best) = search_days_in(c, &args, &ask.days, narrow, tier)?;
        if note != "0건" {
            if best >= need {
                return Ok((text, note, args));
            }
            if partial.as_ref().is_none_or(|p| best > p.0) {
                partial = Some((best, text, note));
            }
        }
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
    if let Some((_, text, note)) = partial {
        return Ok((text, note, args));
    }
    // A follow-up keeps the days it was given ("옷은?" after "이번 달
    // 식비"): nothing in them is the answer, not rows of other dates.
    if ask.follow_up && ask.carried {
        return Ok((
            format!(
                "앞 질문의 기간({})에는 '{}'에 맞는 기록이 없습니다.",
                spans_text(&ask.days),
                ask.asked
            ),
            "0건".into(),
            args,
        ));
    }
    // Nothing anywhere: the dates may be read wrong (`search_ask` widens them).
    search_ask(c, ask)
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
}

/// What a tool entry keeps of `ask` (read back by `prior_in`).
pub(super) fn ask_json(ask: &RecordAsk) -> Value {
    let day = |d: chrono::NaiveDate| d.format("%Y-%m-%d").to_string();
    json!({
        "query": ask.query,
        "asked": ask.asked,
        "topic": ask.topic,
        "domain": ask.domain.map(Domain::key),
        "days": ask.days.iter().map(|&(f, t)| [day(f), day(t)]).collect::<Vec<_>>(),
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
    rows.into_iter().flatten().find_map(|t| {
        let list: Vec<Value> = serde_json::from_str(&t).ok()?;
        list.iter()
            .rev()
            .find(|x| x["name"] == "search_records" && x.get("ask").is_some())
            .and_then(|x| prior_of(&x["ask"]))
    })
}

/// The message asks for every date ("전체 기간", "지금까지"): days of the
/// question before are not carried.
fn all_time(text: &str) -> bool {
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
pub(super) fn ask_with(
    text: &str,
    today: chrono::NaiveDate,
    prior: Option<&Prior>,
) -> Option<RecordAsk> {
    let carry = |a: &mut RecordAsk, p: &Prior| {
        if a.days.is_empty() && !p.days.is_empty() && !all_time(text) {
            a.days = p.days.clone();
            a.from = a.days.first().map(|d| d.0);
            a.to = a.days.last().map(|d| d.1);
            a.carried = true;
        }
    };
    if let Some(mut a) = record_ask(text, today) {
        if let Some(p) = prior {
            carry(&mut a, p);
        }
        return Some(a);
    }
    let p = prior?;
    let t = text.trim();
    if about_weather(t)
        || words_of(t).len() > 8
        || !(t.ends_with('?') || t.ends_with('？') || FOLLOW.iter().any(|k| t.contains(k)))
    {
        return None;
    }
    let (own, topic) = record_words(t);
    let days = record_spans(t, today);
    if own.is_empty() && topic.is_none() && days.is_empty() && !all_time(t) {
        return None;
    }
    let fresh = !own.is_empty() || topic.is_some();
    let (query, asked, topic) = if fresh {
        let mut words = own.clone();
        for w in topic.map(topic_words).unwrap_or_default() {
            if !words.iter().any(|x| x == w) {
                words.push(w.to_string());
            }
        }
        (words.join(" "), own.join(" "), topic)
    } else {
        (p.query.clone(), p.asked.clone(), p.topic)
    };
    let mut a = RecordAsk {
        query,
        asked,
        topic,
        table: None,
        from: days.first().map(|d| d.0),
        to: days.last().map(|d| d.1),
        days,
        domain: signal_of(t, topic).or(p.domain).or(domain_of(t, topic)),
        carried: false,
        follow_up: true,
        said: t.to_string(),
    };
    carry(&mut a, p);
    (!a.query.is_empty() || !a.days.is_empty()).then_some(a)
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
        let meaning = Meaning::new(&load, &cache);
        let ask = ask_with("실적 정리 언제 했지?", today, None).unwrap();
        let (text, note, args) = search_plan(&c, &ask, Some(&meaning)).unwrap();
        assert_eq!(note, "1건", "{text}");
        assert!(text.contains("분기 보고서"), "{text}");
        assert_eq!(args["by_meaning"], true);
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
        // Nothing in November: said so, not December's rows.
        let ask = ask_with("그럼 서브웨이는?", today, Some(&prior)).unwrap();
        let (text, note, args) = search_plan(&c, &ask, None).unwrap();
        assert_eq!(note, "0건", "{text}");
        assert!(text.contains("2026-11-01 ~ 2026-11-30"), "{text}");
        assert!(args.get("from").is_some(), "{args}");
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
}
