//! Whether a message asks about the records, and what exactly it asks.

use super::*;

/// A question about the user's own records ("12월 12일에 뭐 먹었지?",
/// "이창혁한테 뭐 사줬지?"), as the app searches them before the model
/// answers: a small model often answers such a question from nothing
/// instead of calling search_records.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct RecordAsk {
    /// Words to look for; empty when the dates say enough.
    pub(super) query: String,
    /// The user's own words among them, and what the rest stand for
    /// ("음식" for "음식 식비 먹"): what is shown, never the added words.
    pub(super) asked: String,
    pub(super) topic: Option<&'static str>,
    /// The table to look in first ("subscriptions" for "한 달에 얼마 내?").
    pub(super) table: Option<&'static str>,
    pub(super) from: Option<chrono::NaiveDate>,
    pub(super) to: Option<chrono::NaiveDate>,
    /// The days named, when they are apart ("3일하고 10일"): each is
    /// searched on its own, not the days in between.
    pub(super) days: Vec<Days>,
    /// What kind of record is asked about: the tables looked in first
    /// (`recall::tiers`). None: every table at once.
    pub(super) domain: Option<recall::Domain>,
    /// The days come from the record question before ("이번 달 식비" ->
    /// "음식으로 찾아봐"), not from this message.
    pub(super) carried: bool,
    /// A short follow-up to the record question before ("음식으로 찾아봐",
    /// "옷은?"), not a question of its own.
    pub(super) follow_up: bool,
    /// The model's own search made again: its arguments as it gave them
    /// (limit included), no other tables or dates tried
    /// (`recall::search_plan`).
    pub(super) exact: Option<Value>,
    /// The message itself (searched by meaning, `recall::semantic`).
    pub(super) said: String,
    /// Payments biggest first ("제일 비싼 건?", "어디에 제일 많이 썼어"),
    /// not newest first.
    pub(super) by_amount: bool,
    /// The day of the question: plans list what is still to come first.
    pub(super) today: Option<chrono::NaiveDate>,
    /// The user's time of day when asked, set by `answer_with`: today's
    /// events before it are done, after it still to come
    /// (`recall::glance`).
    pub(super) now: Option<chrono::NaiveTime>,
    /// The user's words no record has, left out of the search
    /// ("가물가물", or a shop never paid at): the block says so. Not kept
    /// in `recall::ask_json`.
    pub(super) missing: Vec<String>,
}

/// Rows shown per table for a record question.
pub(super) const RECORD_ROWS: u64 = 10;

impl RecordAsk {
    /// The `search_records` arguments.
    pub(super) fn args(&self) -> Value {
        let mut a = json!({ "query": self.query, "limit": RECORD_ROWS });
        if self.by_amount {
            a["order"] = json!("amount");
        }
        if let Some(t) = self.table {
            a["table"] = json!(t);
        }
        // An open start ("3일 이전") has no from.
        if let Some(f) = self.from.filter(|f| !open_start(*f)) {
            a["from"] = json!(f.format("%Y-%m-%d").to_string());
        }
        if let Some(t) = self.to {
            a["to"] = json!(t.format("%Y-%m-%d").to_string());
        }
        a
    }

    /// Made by `overdue_ask`: the open to-dos past their due date.
    pub(super) fn wants_overdue(&self) -> bool {
        self.table == Some("tasks") && asks_overdue(&self.said)
    }

    /// What was looked for, as the user would say it ("'이창혁 선물',
    /// 2026-12-01 ~ 2026-12-16", "음식, 2026-12-15").
    /// `wide`: the days had nothing, so every date was searched.
    pub(super) fn described(&self, wide: bool) -> String {
        let mut d = Vec::new();
        if !self.asked.is_empty() {
            d.push(format!("'{}'", self.asked));
        }
        d.extend(self.topic.map(str::to_string));
        let overdue = self.wants_overdue();
        if overdue {
            d.push("기한 지난 할 일".into());
        }
        if wide {
            d.push("날짜 무관".into());
        } else {
            // "Up to yesterday" is what overdue means.
            let days = self.days.iter().filter(|s| !(overdue && open_start(s.0)));
            d.extend(days.map(|&s| span_text(s)));
            if self.carried && !self.days.is_empty() {
                d.push("앞 질문의 기간".into());
            }
        }
        d.join(", ")
    }
}

/// The start of a span with no start ("3일 이전": from long ago).
pub(super) fn open_start(d: chrono::NaiveDate) -> bool {
    use chrono::Datelike;
    d.year() <= 1900
}

/// A span as shown: "2026-12-05", "2026-12-01 ~ 2026-12-10", "~ 2026-12-02".
pub(super) fn span_text((f, t): Days) -> String {
    if open_start(f) {
        format!("~ {t}")
    } else if f == t {
        f.to_string()
    } else {
        format!("{f} ~ {t}")
    }
}

/// A word in the past tense: a syllable ending in ㅆ ("먹었지", "사줬지",
/// "샀어", "언제였지"), but not 있 or 겠 ("있어", "하겠지").
pub(super) fn past_word(w: &str) -> bool {
    w.chars()
        .any(|c| jong(c) == Some(20) && !['있', '겠'].contains(&c))
}

/// Deeds said with a past form that has no ㅆ ("먹은 게 언제야", "산 거").
pub(super) const DONE_FORMS: &[&str] = &[
    "산",
    "간",
    "한",
    "본",
    "준",
    "낸",
    "쓴",
    "받은",
    "만든",
    "먹은",
    "샀던",
    "갔던",
    "했던",
    "마신",
    "마셨던",
    "탄",
    "읽은",
    "들은",
    "만난",
    "배운",
    "산거",
    "산게",
    "산건",
    "본게",
    "본거",
    "본건",
    "간거",
    "간게",
    "간건",
];

/// Question words; a word starting with one is not looked for.
pub(super) const ASK_WORDS: &[&str] = &[
    "뭐", "뭘", "뭔", "무엇", "무슨", "언제", "얼마", "어디", "누구", "누가", "몇", "어떤", "어떻",
    "어땠",
];

/// The message asks about the user's own records or past: a record word
/// (`about_records`), the past tense (`about_own_past`), a question with a
/// deed ("서브웨이 먹은 게 언제야", "선물 산 거 있어?"), or what is paid each month
/// ("넷플릭스 한 달에 얼마 내?").
#[cfg(test)]
pub(super) fn asks_records(text: &str) -> bool {
    record_score(text) >= RECORD_SCORE
}

/// The score at which a message is a record question (`record_score`).
pub(super) const RECORD_SCORE: i32 = 4;

/// How much a message sounds like a question about the user's own records:
/// a period (+2), the user (+1), a kind of record or of the user's doings
/// (+3), a deed of the user's ("산 거", "본 게", +3) or a past tense (+2), a
/// look back ("정리", "요약", "어땠어", +2), plans ("할 일", "해야", +2), a
/// question (+1); weather, news, the bot itself, thanks (-5) and advice
/// ("~하는 법", "좋아?", "추천", -3) count against it. Each kind counts
/// once. "오늘 하루 정리 좀 해줘" 7, "나 요즘 어때" 5, "다음주 바쁘냐" 5,
/// "회의록 잘 쓰는 법" 0, "일기 쓰는 게 정신건강에 좋아?" 1.
pub(super) fn record_score(text: &str) -> i32 {
    let words = words_of(text);
    let compact: String = text
        .to_lowercase()
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect();
    let has = |ks: &[&str]| ks.iter().any(|k| compact.contains(k));
    let word_starts = |ks: &[&str]| words.iter().any(|w| ks.iter().any(|k| w.starts_with(k)));
    let last = words
        .last()
        .map_or("", |w| w.trim_end_matches(['?', '？', '.', '!', '~']));
    let mut score = 0;
    // A period: one named (any day will do to see that one is), or "요즘".
    let named = chrono::NaiveDate::from_ymd_opt(2026, 6, 15)
        .is_some_and(|d| !record_spans(text, d).is_empty());
    if named || has(&["요즘", "요새", "최근", "근래", "아까", "방금"]) {
        score += 2;
    }
    if words.iter().any(|w| {
        [
            "나",
            "난",
            "내",
            "내가",
            "나는",
            "나도",
            "제가",
            "저",
            "저는",
            "제",
            "나한테",
            "내꺼",
        ]
        .contains(&w.as_str())
    }) {
        score += 1;
    }
    // "이번 달 먹는 데 쓴 금액 알려줘": the user's own spending.
    let spent =
        crate::literal_regex(r"(에|데)\s*쓴|쓴\s*(돈|금액)|지출\s*(금액|액|내역)|소비\s*(금액|액)")
            .is_match(text);
    // "커피에 얼마나 쓰냐": spending, said with 쓰다.
    let spends =
        crate::literal_regex(r"(얼마|돈|많이|크게|제일).{0,6}(쓰|썼|쓴)").is_match(&compact);
    let short = words
        .iter()
        .any(|w| ["돈", "잠", "카드"].iter().any(|k| key_in(w, k, false)));
    if about_records(text) || spent || spends || short || monthly(&compact) || has(LIFE_WORDS) {
        score += 3;
    }
    let deed = words.iter().any(|w| {
        let w = w.trim_end_matches(['?', '？', '.', '!']);
        DONE_FORMS.contains(&w)
            || ["먹", "샀", "사줬", "사준", "마셨", "다녀", "만났", "갔었", "갔던", "간적", "본적"]
                .iter()
                .any(|k| w.starts_with(k))
            // "선물 준거", "보낸게", "시킨게", "카카오페이로 나간거".
            || ["줬", "준거", "준게", "준적", "보낸", "시킨", "시켰", "나간", "뛰었", "뛴거"]
                .iter()
                .any(|k| w.starts_with(k))
            // "와이파이 비번 메모해둔거": something the user put down.
            || ["해둔", "해놓", "해놨", "적어둔", "적어놓", "써둔", "써놓"]
                .iter()
                .any(|k| w.contains(k))
    });
    // A past tense that recalls ("언제 했었지?", "갈았더라", "만났나"): the
    // user's own past, as much as a deed.
    let recalls = past_word(last)
        && ["지", "더라", "던가", "나", "니", "는지"]
            .iter()
            .any(|e| last.ends_with(e));
    if deed || recalls {
        score += 3;
    } else if about_own_past(text)
        || words.iter().any(|w| past_word(w))
        // "책 몇 권째더라": 더라 recalls what the user did, past tense or not.
        || words.iter().any(|w| {
            let w = w.trim_end_matches(['?', '？', '.', '!', '~']);
            w.chars().count() >= 3 && ["더라", "던가"].iter().any(|e| w.ends_with(e))
        })
    {
        score += 2;
    }
    if has(&[
        "정리",
        "요약",
        "결산",
        "돌아보",
        "어땠",
        "어때",
        "설명",
        "하이라이트",
        "패턴",
        "이룬",
        "비교",
        "보고용",
        "총정리",
    ]) {
        score += 2;
    }
    if has(&[
        "할일",
        "할거",
        "할것",
        "해야",
        "예정",
        "약속",
        "잡혀",
        "잡힌",
        "마감",
        "남은",
        "남았",
        "바쁘",
        "바빠",
        "바빴",
        "스케줄",
        "못한",
        "못했",
        "까먹",
        "몇시까지",
    ]) {
        score += 2;
    }
    // "내일 뭐 있어?", but not "코엑스 전시 이번 주말에 뭐 있어?".
    if (whats_on(text) && record_words(text).0.is_empty()) || plans::asks_list(text) {
        score += 2;
    }
    // "요즘 옷 너무 사는듯", "택시 습관적으로 타는거 같음": a habit of the
    // user's, which the records show.
    if crate::literal_regex("는듯|는거같|는것같|는거갈|는편").is_match(&compact) {
        score += 2;
    }
    let asking = text.contains(['?', '？'])
        || words
            .iter()
            .any(|w| ASK_WORDS.iter().any(|q| w.starts_with(q)))
        || ["냐", "까", "지", "래", "더라", "던가", "는지", "나", "냐고"]
            .iter()
            .any(|e| last.chars().count() >= 2 && last.ends_with(e))
        || word_starts(&["알려", "보여", "말해", "찾아", "봐줘", "확인해"]);
    if asking {
        score += 1;
    }
    // "테슬라 주가", "애플주가"; not "자주가나", "맥주가", "지난 주가", "한 주가".
    let stock = words.iter().enumerate().any(|(i, w)| {
        let week = |p: &str| {
            let leads = [
                "한", "두", "세", "네", "몇", "지난", "이번", "다음", "저번", "요번", "담", "매",
            ];
            leads.iter().any(|k| p.ends_with(k))
        };
        match w.find("주가") {
            Some(0) => !words[..i].last().is_some_and(|p| week(p)),
            // "젤자주가던 카페": 자주, but "삼성전자주가".
            Some(at) => {
                let p = &w[..at];
                p.chars().count() > 1 && !week(p) && (!p.ends_with('자') || p.ends_with("전자"))
            }
            None => false,
        }
    });
    // "오늘비와?", "내일기온": weather written together with a day. Word by
    // word: "회비와 선물값" and "전기온수매트" only hold the same letters.
    let glued_weather = words.iter().any(|w| {
        let r = ["오늘", "내일", "어제", "모레", "지금", "주말"]
            .iter()
            .find_map(|d| w.strip_prefix(d))
            .unwrap_or(w);
        ["비온", "비와", "비오나", "비올", "눈와", "눈온"]
            .iter()
            .any(|k| r.starts_with(k))
            || (w.contains("기온") && !w.contains("전기온"))
    });
    if about_weather(text)
        || glued_weather
        || stock
        || has(&[
            "뉴스",
            "주식",
            "코스피",
            "코스닥",
            "환율",
            "비트코인",
            "고마",
            "감사",
            "안녕",
            "수있",
            "할수있",
            "가능해",
            "가능한",
            "몇도",
            "미세먼지",
        ])
    {
        score -= 5;
    }
    if has(&[
        "하는법",
        "는법",
        "방법",
        "추천",
        "팁",
        "좋아?",
        "좋은가",
        "좋을까",
        "좋냐",
        "좋은지",
        "뭐가좋",
        "할만한",
        "할만한거",
        "란뭐",
        "이란",
        "뜻이",
        "의미가",
        "증상",
        "원래",
    ]) || [
        "을까",
        "할까",
        "갈까",
        "살까",
        "먹을까",
        "좋아",
        "좋대",
        "어케해",
        "어떻게해",
        "올까",
        "될까",
        "걸릴까",
        // "간식 뭐 먹지", "내일 뭐 입지": what to do next, not what was done.
        "먹지",
        "입지",
    ]
    .iter()
    .any(|e| last.ends_with(e))
        || general_ask(text, true)
    {
        score -= 3;
    }
    score
}

/// "내일 뭐 있어?", "주말에 뭐 있지": what the days hold ("오늘 뭐 있는 날이야"
/// asks what day it is).
pub(super) fn whats_on(text: &str) -> bool {
    let t: String = text.chars().filter(|c| !c.is_whitespace()).collect();
    crate::literal_regex(
        "(오늘|내일|모레|글피|주말|요일|이번주|다음주|담주|이번달|다음달|담달|[0-9]일)(은|는|엔|에|에는|에도|도)?(뭐|뭔가|무슨일|뭔일)(가|이|라도)?(있(어|나|냐|니|지|었|을까|는지|습|음)|없(어|나|냐|니|지|었|을까|는지))",
    )
    .is_match(&t)
}

/// A question for general knowledge or a word of comfort, not about the
/// records ("오메가3 빈속에 먹어도됨?", "그날 비오면 어카지", "그거 누가
/// 쓴거임", "위로 한마디만", "성수동 요즘 뭐 핫함?"). With `strong` false,
/// also what holds for people at large or what is reckoned from the answer
/// before ("요즘 축의금 보통 얼마함", "끊으면 일년에 얼마 굳음"), which a
/// question of its own may still ask of the records ("보통 커피 얼마 써?").
pub(super) fn general_ask(text: &str, strong: bool) -> bool {
    let t: String = text.chars().filter(|c| !c.is_whitespace()).collect();
    // Phrases, not bare words: "응원봉 산 거", "작가 사인회", "내일 챙겨야 할
    // 거" are about the records.
    let sure = crate::literal_regex(
        "(어|아|해|여)도(됨|돼|되)|어카지|어떡하지|어떻게하지|어쩌지|어케하지|핫함|핫한|맛있냐|맛있음\\?|위로(좀|해|한마디|해줘|해주|가필요)|응원(좀|해줘|한마디|해주)|힘내|누가쓴|(작가|저자)(가|는)?누구|우산.{0,4}(챙|가져|들고)|어케하는|어떻게하는|보통얼마(함|해|내|하)",
    );
    let loose =
        crate::literal_regex("보통|원래|일반적|(올|될|걸릴|나올)까|굳음|굳어|굳냐|아낄수|일어나야");
    sure.is_match(&t) || (!strong && loose.is_match(&t))
}

/// Words for the user's own doings and records beyond the table names
/// ("돈 얼마 썼어", "오늘 머햇냐", "어제 카드 긁은 거", "운동 몇 번 했지").
pub(super) const LIFE_WORDS: &[&str] = &[
    "결제",
    "교통비",
    "커피값",
    "술값",
    "택시비",
    "밥값",
    "점심값",
    "카드값",
    "한일",
    "뭐했",
    "뭐햇",
    "머했",
    "머햇",
    "뭐하고",
    "뭐하면서",
    "운동",
    "수면",
    "몸무게",
    "체중",
    "기분",
    "맡은",
    "적어둔",
    "적어놓",
    "써둔",
    "써놓",
    "메모해",
    "저장해",
    "구독",
    "예약",
    "택배",
];

/// `text` as the record routing reads it: casual spellings made standard
/// ("머햇지" -> "뭐했지", "담주" -> "다음주", "수욜" -> "수요일") and a day
/// or a family word glued to the next word split off ("오늘머햇지나" ->
/// "오늘 뭐했지나", "엄마생신" -> "엄마 생신"). The model still reads the
/// message as typed.
/// A plain list question comes out the one way it is read (`plans`).
/// Used by: `recall::ask_with`.
pub(super) fn routing_text(text: &str) -> String {
    let t = spelled(text);
    plans::plain_form(&t).unwrap_or(t)
}

/// `routing_text` before a plain list question is made one sentence.
/// Used by: plans.rs.
pub(super) fn spelled(text: &str) -> String {
    // Word starts glued to what follows ("오늘머햇지나"), unless a particle
    // follows ("오늘은", "엄마한테").
    const HEADS: &[&str] = &[
        "엊그제",
        "그저께",
        "오늘",
        "어제",
        "그제",
        "내일",
        "모레",
        "이번주",
        "지난주",
        "저번주",
        "다음주",
        "이번달",
        "지난달",
        "저번달",
        "다음달",
        "부모님",
        "할머니",
        "할아버지",
        "엄마",
        "아빠",
    ];
    const TAILS: &[&str] = &[
        "은", "는", "이", "가", "도", "에", "엔", "의", "만", "랑", "이랑", "하고", "한테", "께",
        "까지", "부터", "꺼", "거", "자", "보다", "처럼", "께서", "내내", "동안", "중", "밤",
        "아침", "점심", "저녁", "오전", "오후",
    ];
    let text = &text.replace("스케쥴", "스케줄");
    // Whole words, and word starts.
    const WORDS: &[(&str, &str)] = &[
        ("젤", "제일"),
        ("넘", "너무"),
        ("머", "뭐"),
        ("어케", "어떻게"),
        ("어캄", "어떻게"),
        ("왤케", "왜이렇게"),
        // "낼 몇시 어디더라": tomorrow (on its own; "낼게" stays).
        ("낼", "내일"),
    ];
    const STARTS: &[(&str, &str)] = &[
        ("요번", "이번"),
        ("요새", "요즘"),
        ("담주", "다음주"),
        ("담달", "다음달"),
        ("그담", "그다음"),
        ("월욜", "월요일"),
        ("화욜", "화요일"),
        ("수욜", "수요일"),
        ("목욜", "목요일"),
        ("금욜", "금요일"),
        ("토욜", "토요일"),
        ("일욜", "일요일"),
        ("머했", "뭐했"),
        ("머햇", "뭐햇"),
        ("머하", "뭐하"),
        ("머먹", "뭐먹"),
        ("머샀", "뭐샀"),
        ("머삿", "뭐삿"),
        ("머사", "뭐사"),
        ("머줬", "뭐줬"),
        ("머였", "뭐였"),
        ("머엿", "뭐엿"),
        ("머임", "뭐임"),
    ];
    let jamo = |c: char| ('\u{3131}'..='\u{318E}').contains(&c);
    let mut words: Vec<String> = Vec::new();
    for w in text.split_whitespace() {
        // "ㄴㄴ 지난주 신한": no; "ㅋㅋ수진이": laughter glued to the word.
        if !w.is_empty() && w.chars().all(|c| c == 'ㄴ') && w.chars().count() >= 2 {
            words.push("아니".to_string());
            continue;
        }
        let w = w.trim_matches(jamo);
        if w.is_empty() {
            continue;
        }
        // Only before a question or a deed ("오늘머햇지", "엄마생신"): a name
        // such as "내일배움카드" or "그제서야" stays whole.
        const NEXT: &[&str] = &[
            "뭐",
            "머",
            "뭘",
            "몇",
            "어디",
            "누구",
            "언제",
            "얼마",
            "했",
            "햇",
            "한",
            "하",
            "갔",
            "갓",
            "먹",
            "어땠",
            "어땟",
            "어떻",
            "샀",
            "삿",
            "산",
            "간",
            "왔",
            "왓",
            "온",
            "일정",
            "약속",
            "스케줄",
            "생신",
            "생일",
            "선물",
            "저녁",
            "점심",
            "아침",
            "기분",
            "지출",
            "돈",
        ];
        let split = HEADS.iter().find_map(|h| {
            let rest = w.strip_prefix(h)?;
            let hangul = rest
                .chars()
                .take_while(|c| ('가'..='힣').contains(c))
                .count();
            (hangul >= 2
                && !TAILS.iter().any(|t| rest.starts_with(t))
                && NEXT.iter().any(|n| rest.starts_with(n)))
            .then_some((*h, rest))
        });
        match split {
            Some((h, rest)) => {
                words.push(h.to_string());
                words.push(rest.to_string());
            }
            None => words.push(w.to_string()),
        }
    }
    // Whole words by their start: "장본거" -> "장보기". Only these forms: a
    // name such as "장보람" or "장보고" stays as typed.
    const WHOLE: &[(&str, &str)] = &[
        ("장본거", "장보기"),
        ("장본게", "장보기"),
        ("장봤", "장보기"),
    ];
    let n = words.len();
    let words = words.into_iter().enumerate().map(|(i, w)| {
        if let Some((_, to)) = WORDS.iter().find(|(from, _)| w == *from) {
            return (*to).to_string();
        }
        if let Some((_, to)) = WHOLE.iter().find(|(from, _)| w.starts_with(from)) {
            return (*to).to_string();
        }
        // "꽃은 삼?": 샀음, at the end of a question.
        if i + 1 == n && i > 0 && w == "삼?" {
            return "샀음?".to_string();
        }
        match STARTS
            .iter()
            .find_map(|(from, to)| Some((*to, w.strip_prefix(from)?)))
        {
            Some((to, rest)) => format!("{to}{rest}"),
            None => w,
        }
    });
    let joined = words.collect::<Vec<_>>().join(" ");
    past_tense(&joined)
}

/// Whether a question is in the past tense: a syllable ending in ㅆ ("했",
/// "갔", "먹었", "삿나" typed for "샀나"), but not 있 ("있는거 같은데") or
/// 겠 ("하겠지").
pub(super) fn says_past(text: &str) -> bool {
    past_word(&past_tense(text))
}

/// Whether a bare 주말 not begun yet means the coming one: only with no
/// sign of what was done (`says_done`) and a sign of what is ahead, plans
/// ("주말 일정", "주말에 뭐 까먹은거 있는거 같은데") or 있 ("주말에 뭐
/// 있더라"). Otherwise ("주말 지출", "주말에 산 거") the one just gone, as
/// spending and doings are in the past.
pub(super) fn weekend_ahead(text: &str) -> bool {
    if says_done(text) {
        return false;
    }
    let t: String = text.chars().filter(|c| !c.is_whitespace()).collect();
    [
        "일정",
        "약속",
        "계획",
        "예정",
        "뭐해",
        "뭐하지",
        "할거",
        "할일",
        "해야",
        "가야",
        "갈거",
        "까먹",
        "잊",
        "챙겨",
        "준비",
        "있",
    ]
    .iter()
    .any(|k| t.contains(k))
}

/// Whether a question is about what was done: the past tense ("먹었지"), a
/// thing done ("주말에 산 거", "쇼핑한 거 정리해야 하는데") or spending ("주말
/// 결제 있어?"), whatever else it says. A thing forgotten ("까먹은거 있는거
/// 같은데") is no thing done.
pub(super) fn says_done(text: &str) -> bool {
    let t: String = past_tense(text)
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect();
    let spent = [
        "결제",
        "지출",
        "쇼핑",
        "구매",
        "주문",
        "돈",
        "얼마",
        "카드",
        "내역",
        "가계부",
        "영수증",
    ]
    .iter()
    .any(|k| t.contains(k));
    // Forgotten, and how a thing is ("같은거", "많은거"): no thing done.
    let rest = [
        "까먹은",
        "잊은",
        "잊어버린",
        "같은",
        "많은",
        "좋은",
        "싫은",
        "작은",
        "적은",
        "괜찮은",
    ]
    .iter()
    .fold(t.clone(), |s, f| s.replace(f, ""));
    // "주말에 끝낸 할 일", not "안 끝낸 할 일".
    let finished = crate::literal_regex("(안|못)?(끝낸|끝난|완료한|완료된)할일")
        .captures(&t)
        .is_some_and(|c| c.get(1).is_none());
    says_past(&t) || spent || finished || done_thing(&rest)
}

/// A done thing in `t` (no spaces): a syllable ending in ㄴ (not 는) before
/// 거, 것, 돈... ("산거", "쓴돈", "먹은거"). Not before 데, which is as often
/// "같은데", "뭔데".
pub(super) fn done_thing(t: &str) -> bool {
    let chars: Vec<char> = t.chars().collect();
    chars
        .windows(2)
        .any(|w| jong(w[0]) == Some(4) && w[0] != '는' && "거것게건걸돈곳".contains(w[1]))
}

/// "햇더라", "뛰엇지", "삿나": a past tense typed with ㅅ for ㅆ, made right
/// ("했더라", "뛰었지", "샀나") when an ending follows.
pub(super) fn past_tense(text: &str) -> String {
    // Syllables that are a past tense with ㅆ.
    const PAST: &str = "했었였았샀갔됐봤왔줬졌땠썼났쌌냈탔셨겼렸켰쳤혔섰웠꼈있";
    let chars: Vec<char> = text.chars().collect();
    let syllable = |c: char| ('가'..='힣').contains(&c);
    chars
        .iter()
        .enumerate()
        .map(|(i, &c)| {
            let Some(&next) = chars.get(i + 1) else {
                return c;
            };
            if !syllable(c) || !syllable(next) {
                return c;
            }
            // Final ㅅ (19) before the first letter of an ending ("햇살",
            // "탓에", "버섯전골", "다섯달" stay).
            let ending = "지더다던데네나냐니는습어었엇음을으".contains(next);
            let noun = i > 0
                && ["버섯", "다섯", "여섯"].iter().any(|n| {
                    let mut s = String::new();
                    s.push(chars[i - 1]);
                    s.push(c);
                    s == *n
                });
            if jong(c) != Some(19) || !ending || noun {
                return c;
            }
            match char::from_u32(c as u32 + 1) {
                Some(p) if PAST.contains(p) => p,
                _ => c,
            }
        })
        .collect()
}

/// The record search to make before the model answers a question about
/// the user's own records (`asks_records`): its words and dates. None for
/// other questions, or when nothing is left to look for.
/// `record_ask_open` with `default_days`, as `recall::ask_with` makes it
/// with no question before.
#[cfg(test)]
pub(super) fn record_ask(text: &str, today: chrono::NaiveDate) -> Option<RecordAsk> {
    let mut a = record_ask_open(text, today)?;
    default_days(&mut a, text, today);
    Some(a)
}

/// A record question with no date and no word to look for ("진짜 아무것도
/// 안 했나", "점심 보통 얼마 쓰지"): what was done today, or else the past
/// month, rather than no search at all. Only once the question before had
/// its chance to lend its days (`recall::ask_with`).
pub(super) fn default_days(a: &mut RecordAsk, text: &str, today: chrono::NaiveDate) {
    if !a.days.is_empty() || !a.asked.is_empty() {
        return;
    }
    // "해야 될 거 뭐 있어?": a month either side (open to-dos with no due
    // date count from when they were made).
    if about_plans(text) {
        let (from, to) = (
            today - chrono::Duration::days(30),
            today + chrono::Duration::days(30),
        );
        a.days = vec![(from, to)];
        a.from = Some(from);
        a.to = Some(to);
        return;
    }
    if !a.query.is_empty() {
        return;
    }
    let t: String = text.chars().filter(|c| !c.is_whitespace()).collect();
    let today_only = ["했", "한게", "한거", "한일", "햇"]
        .iter()
        .any(|k| t.contains(k))
        && !["보통", "평균", "자주", "주로", "맨날", "매일"]
            .iter()
            .any(|k| t.contains(k));
    let start = if today_only {
        today
    } else {
        today - chrono::Duration::days(30)
    };
    a.days = vec![(start, today)];
    a.from = Some(start);
    a.to = Some(today);
}

/// `record_ask` with no days made up: `None` days and words when the
/// message names neither.
#[cfg(test)]
pub(super) fn record_ask_open(text: &str, today: chrono::NaiveDate) -> Option<RecordAsk> {
    record_ask_scored(text, today, 0)
}

/// `record_ask_open` with `bonus` added to the message's `record_score`:
/// a word of it the user's records hold ("치과", "향수").
pub(super) fn record_ask_scored(
    text: &str,
    today: chrono::NaiveDate,
    bonus: i32,
) -> Option<RecordAsk> {
    // Before the score: "마감 지난 거 있어?" has no other sign of the records.
    // "기한 지난 거 먹어도 돼?" asks for advice.
    if asks_overdue(text) && !general_ask(text, true) {
        let (own, topic) = record_words(text);
        if topic.is_none() && own.iter().all(|w| late_word(w)) {
            return overdue_ask(text, today, &record_spans(text, today));
        }
    }
    if record_score(text) + bonus < RECORD_SCORE || about_weather(text) || general_ask(text, true) {
        return None;
    }
    let (own, topic) = record_words(text);
    let mut words = own.clone();
    for w in topic.map(topic_words).unwrap_or_default() {
        if !words.iter().any(|x| x == w) {
            words.push(w.to_string());
        }
    }
    let mut days = record_spans(text, today);
    // "최근에 뭐 샀지?" with nothing else to go by: the past month.
    if days.is_empty()
        && own.is_empty()
        && ["최근", "요즘", "요새", "근래"]
            .iter()
            .any(|k| text.contains(k))
    {
        days.push((today - chrono::Duration::days(30), today));
    }
    let (from, to) = (days.first().map(|d| d.0), days.last().map(|d| d.1));
    Some(RecordAsk {
        query: words.join(" "),
        asked: own.join(" "),
        topic,
        table: monthly(text).then_some("subscriptions"),
        from,
        to,
        days,
        domain: recall::domain_of(text, topic),
        carried: false,
        follow_up: false,
        exact: None,
        said: text.to_string(),
        by_amount: by_amount(text),
        today: Some(today),
        now: None,
        missing: Vec::new(),
    })
}

/// The message asks about what is still to come ("이번 주 일정", "할 일 뭐
/// 남았어", "다음 주 바쁘냐", "금요일에 뭐 있어", not "금요일에 뭐 있었지").
pub(super) fn about_plans(text: &str) -> bool {
    let t: String = text.chars().filter(|c| !c.is_whitespace()).collect();
    let on = whats_on(text) && !says_past(text);
    !not_record(&t)
        && (on
            || [
                "일정",
                "할일",
                "할거",
                "할것",
                "해야",
                "예정",
                "약속",
                "예약",
                "계획",
                "잡혀",
                "잡힌",
                "마감",
                "남은",
                "남았",
                "바쁘",
                "바빠",
                "스케줄",
                "내일",
                "모레",
                "글피",
                "다음주",
                "담주",
                "다음달",
                "담달",
            ]
            .iter()
            .any(|k| t.contains(k)))
}

/// The message asks for to-dos past their due date ("기한 지난 거 있어?",
/// "밀린 할 일 뭐야"), not for what else runs out ("유통기한 지난 우유").
pub(super) fn asks_overdue(text: &str) -> bool {
    let t: String = text.chars().filter(|c| !c.is_whitespace()).collect();
    // "마감이 지난주 금요일이었던 할 일": 지난 there begins a date. "기한
    // 지났으면 어떻게 돼?": what if, no list.
    let t = crate::literal_regex("지난(주|달|해|번|[월화수목금토일]요일)").replace_all(&t, " ");
    ![
        "유통기한",
        "소비기한",
        "유효기",
        "사용기한",
        "지났으면",
        "넘겼으면",
    ]
    .iter()
    .any(|k| t.contains(k))
        && crate::literal_regex(concat!(
            "(기한|마감일?|기일)(이|을|은|도)?(벌써|이미)?(지난|지났|지나버|넘긴|넘겼|넘은|놓친)",
            "|밀린(할일|할거|할것|거|것|게|일(이|은|들|도|뭐|있|좀|알려|보여|$))",
        ))
        .is_match(&t)
}

/// The words `asks_overdue` stands for: nothing to look for in a row.
fn late_word(w: &str) -> bool {
    [
        "기한",
        "마감",
        "기일",
        "지난",
        "지났",
        "넘긴",
        "넘겼",
        "넘은",
        "놓친",
        "밀린",
        "아직",
        "벌써",
        "이미",
        "끝낸",
        "끝내",
        "안끝",
        "못끝",
        "안한",
        "못한",
        "미완료",
        "할일",
        "일",
    ]
    .iter()
    .any(|k| w.strip_prefix(k).is_some_and(|r| r.chars().count() <= 2))
        || GENERIC.contains(&w)
}

/// The to-dos due before today, or in `days` as far as they are past. Days
/// that begin today or later ("오늘 밀린 할 일", "이번 주" on a Monday) say when
/// it is asked, not when they were due.
fn overdue_ask(text: &str, today: chrono::NaiveDate, days: &[Days]) -> Option<RecordAsk> {
    let yesterday = today.pred_opt()?;
    let mut days: Vec<Days> = days
        .iter()
        .filter(|d| d.0 <= yesterday)
        .map(|d| (d.0, d.1.min(yesterday)))
        .collect();
    if days.is_empty() {
        days.push((chrono::NaiveDate::from_ymd_opt(1900, 1, 1)?, yesterday));
    }
    Some(RecordAsk {
        query: String::new(),
        asked: String::new(),
        topic: None,
        table: Some("tasks"),
        from: days.first().map(|d| d.0),
        to: days.last().map(|d| d.1),
        days,
        domain: Some(recall::Domain::Plan),
        carried: false,
        follow_up: false,
        exact: None,
        said: text.to_string(),
        by_amount: false,
        today: Some(today),
        now: None,
        missing: Vec::new(),
    })
}

/// The message asks for the biggest payments ("제일 비싼 건?", "어디에 젤
/// 많이 썼어", "11월에 제일 크게 쓴 거").
pub(super) fn by_amount(text: &str) -> bool {
    let t: String = text.chars().filter(|c| !c.is_whitespace()).collect();
    crate::literal_regex(
        r"(제일|가장|젤|최고로|많이|크게)(비싼|비쌌|많이|크게|큰|돈)|비싼거|비싼건|비싼게|비싼것|최고액|큰돈|큰지출|많이쓴|많이썼|크게쓴|크게썼|돈많이",
    )
    .is_match(&t)
}

/// The message asks about the weather ("어제 비 왔어?", "지난주 기온"), not
/// a record. "눈" alone may be the eye ("눈 수술"), so rain and snow count
/// only before a verb of falling.
pub(super) fn about_weather(text: &str) -> bool {
    let words = words_of(text);
    words
        .iter()
        .any(|w| WEATHER.iter().any(|x| w.starts_with(x)))
        || words.windows(2).any(|p| {
            ["비", "눈", "소나기"].contains(&p[0].as_str())
                && ["오", "와", "왔", "온", "내리", "내린", "내렸"]
                    .iter()
                    .any(|v| p[1].starts_with(v))
        })
}

/// The message asks what is paid each month ("넷플릭스 한 달에 얼마 내?").
pub(super) fn monthly(text: &str) -> bool {
    let compact: String = text.chars().filter(|c| !c.is_whitespace()).collect();
    ["한달에", "매달", "매월", "달마다"]
        .iter()
        .any(|k| compact.contains(k))
        && compact.contains("얼마")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn weather_letters_inside_other_words_are_no_weather() {
        for q in [
            "전기온수매트 언제 샀지?",
            "모임 회비와 선물값 얼마였지?",
            "발표 준비와 회의 언제 했지",
            "이번 달 식비와 교통비 얼마 썼어?",
        ] {
            assert!(asks_records(q), "{q}: {}", record_score(q));
        }
        for q in [
            "오늘비와?",
            "내일비오나",
            "내일기온",
            "서울기온 어때?",
            "지난주기온 어땠어?",
            "어제눈온거 맞아?",
        ] {
            assert!(record_score(q) < RECORD_SCORE, "{q}: {}", record_score(q));
        }
    }

    #[test]
    fn what_a_day_holds_is_a_record_question() {
        for q in [
            "내일 뭐 있어?",
            "주말에 뭐 있지",
            "금요일에 뭐 있어",
            "25일에 뭐 있나",
            "다음 주는 뭐 있어?",
            "지난 주가 어땠지",
            "지난 한 주가 어땠지",
            "지난달에 젤자주가던 카페 어디였지?",
        ] {
            assert!(asks_records(q), "{q}: {}", record_score(q));
        }
        for q in [
            "오늘 뭐 있는 날이야?",
            "내일 뉴스 뭐 있어?",
            "넷플릭스에 뭐 있어?",
            "코엑스 전시 이번 주말에 뭐 있어?",
            "오늘 삼성전자 주가 알려줘",
            "오늘 삼성전자주가 어때?",
            "오늘 애플주가 어때?",
        ] {
            assert!(!asks_records(q), "{q}: {}", record_score(q));
        }
    }

    #[test]
    fn past_a_deadline_is_a_list_only_when_one_is_asked_for() {
        let today = chrono::NaiveDate::from_ymd_opt(2026, 12, 16).unwrap();
        for q in [
            "기한 지난 거 먹어도 돼?",
            "기한 지났으면 어떻게 돼?",
            "마감 지났는데 어떡하지?",
        ] {
            assert!(record_ask_scored(q, today, 0).is_none(), "{q}");
        }
        for q in [
            "마감이 지난주 금요일이었던 할 일 뭐였지?",
            "기한이 지난달이었던 할 일",
        ] {
            assert!(!asks_overdue(q), "{q}");
        }
        assert!(asks_overdue("지난주에 기한 지난 할 일 알려줘"));
        // Asked for "now": every one of them, not only yesterday's.
        for (q, from) in [
            ("오늘 밀린 할 일 뭐야?", "1900-01-01"),
            ("오늘 기준 기한 지난 할 일 알려줘", "1900-01-01"),
            ("이번 주 밀린 할 일 뭐야?", "2026-12-14"),
            ("지난주 밀린 할 일 뭐야?", "2026-12-07"),
        ] {
            let ask = record_ask_scored(q, today, 0).unwrap();
            assert_eq!(ask.from.unwrap().to_string(), from, "{q}");
            assert!(ask.to.unwrap() < today, "{q}");
        }
        let monday = chrono::NaiveDate::from_ymd_opt(2026, 12, 14).unwrap();
        let ask = record_ask_scored("이번 주 밀린 할 일 뭐야?", monday, 0).unwrap();
        assert_eq!(ask.from.unwrap().to_string(), "1900-01-01");
    }

    #[test]
    fn a_length_is_no_word_to_look_for() {
        for q in [
            "지난 한 주를 정리해줘",
            "지난 한 달을 통틀어 얼마 썼어?",
            "지난 두 달새 얼마 썼어?",
            "이번 달 제일 조금 쓴 날이 언제야?",
        ] {
            assert!(record_words(q).0.is_empty(), "{q}: {:?}", record_words(q));
        }
        assert_eq!(record_words("맥주를 언제 마셨지?").0, ["맥주"]);
        // A person of that name.
        assert_eq!(record_words("한주를 언제 만났지?").0, ["한주"]);
        assert!(record_words("이번 한주를 정리해줘").0.is_empty());
        assert!(record_words("다음 주는 뭐 있어?").0.is_empty());
        assert!(record_words("작년 초가 어땠지?").0.is_empty());
        // What is to be done is no word to look for.
        for q in [
            "오늘 뭐 해야 돼?",
            "해야 할 일 뭐 있어?",
            "내일 바빠?",
            "오늘 마감인 거 뭐야?",
            "안 끝낸 할 일 알려줘",
            "이번 주 남은 할 일 보여줘",
        ] {
            let words = record_words(q).0;
            assert!(words.is_empty(), "{q}: {words:?}");
        }
        assert_eq!(record_words("끝낸 할 일 뭐 있어?").0, ["끝낸"]);
    }
}
