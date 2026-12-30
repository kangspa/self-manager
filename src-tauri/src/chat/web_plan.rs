//! What is searched on the web for a message, if anything.

use super::*;

/// A follow-up to a web answer. Searched again (the earlier query changed):
/// "다시 검색해 줘", or a reply of only places, times and topics ("부산은?",
/// "내일도?", "미세먼지는 어때?", "엔화 환율은?", "비 와?"). An Offer
/// (`settle` sends it once record and people words are out): a new subject for a topic that needs one ("SK하이닉스는?" after a stock
/// price), or "다시 검색해" with words the whitelist does not know. Else the
/// model answers from the earlier answer ("일본어로 번역해줘", "근처 맛집은?",
/// "엄마 내일 다시 병원 가").
pub(super) fn follow_up(text: &str, prev: &str) -> Option<WebPlan> {
    let reply = terms_of(text, false);
    let again = asks_search_again(text);
    // "다시 검색해": the query exactly as it went out - also with a reason
    // that names nothing to search ("정확히 다시 검색해줘. 내 생각보다 더
    // 추운 것 같아서").
    let only_why =
        !reply.has_tokens() && reply.out_of.is_empty() && (reply.personal || has_verb(text));
    if again && (reply.is_empty() || only_why) {
        return (!prev.trim().is_empty()).then(|| WebPlan::Search(prev.trim().to_string()));
    }
    if reply.personal {
        return None;
    }
    let base = terms_of(prev, true);
    // "그 이름 빼고 다시 검색해줘": a word to take out that is not one of the
    // query's - the app cannot tell which word is meant; the model answers.
    if reply
        .out_of
        .iter()
        .any(|w| token_of(w, true).is_none() && !base.words().contains(w))
    {
        return None;
    }
    if !reply.unknown() {
        // "내일도 그래", "오늘 날씨 좋다": said, not asked.
        if !(reply.has_tokens() || again) || (!again && (states(text) || has_verb(text))) {
            return None;
        }
        let q = combine(&base, &reply).query();
        if q.is_empty() {
            return None;
        }
        // "날씨는?" after "서울 오늘 날씨": nothing new to search; the model
        // answers from the answer before.
        return Some(if again || q != base.query() {
            WebPlan::Search(q)
        } else {
            WebPlan::Model
        });
    }
    // "출처는?", or a question with a verb about something else ("그럼 우산
    // 챙겨야 해?"): the model answers.
    if reply
        .others
        .iter()
        .any(|w| META.iter().any(|m| w.starts_with(m)))
        || (!again && has_verb(text))
    {
        return None;
    }
    let letters = text.chars().filter(|c| c.is_alphanumeric()).count();
    let short_ask =
        text.contains(['?', '？']) && reply.others.len() + reply.spots.len() == 1 && letters <= 12;
    // "강남구는?" after the weather: a district-like name, an Offer.
    ((short_ask && (base.needs_subject() || reply.fresh() || !reply.spots.is_empty())) || again)
        .then(|| WebPlan::Offer(combine(&base, &reply).query()))
}

/// A question on its own. A fresh topic asked about (not said: "오늘 날씨
/// 좋다") with a place or time is searched at once when every word that
/// would go out is whitelisted ("오늘 서울 날씨 어때?"). A personal message
/// keeps only those words ("엄마 오늘 병원 가는데 서울 날씨 어때" -> "서울
/// 오늘 날씨"), and is left to the model when the topic is about a subject
/// ("내가 산 주식 주가"). A subject the whitelist does not know ("오늘
/// 삼성전자 주가") is an Offer (`settle` sends it once record and people
/// words are out). "인터넷에서 ... 찾아줘" asks for those words.
pub(super) fn fresh_question(text: &str) -> Option<WebPlan> {
    let mut t = terms_in(text, false, asks_web(text));
    // "오늘 달러 얼마야?": the exchange rate.
    if t.topics.is_empty()
        && t.quals.iter().any(|q| CURRENCIES.contains(&q.as_str()))
        && tidy(text).contains("얼마")
    {
        t.topics.push("환율".into());
    }
    if asks_web(text) {
        let q = t.query();
        // "우리 남편 이름 검색해줘": with the personal words out, too little is left to offer.
        let thin = t.personal && !t.has_tokens() && t.others.len() + t.spots.len() < 2;
        if q.is_empty() || thin {
            return None;
        }
        // Even asked for in so many words, a query with a word the whitelist
        // does not know is an Offer, so `settle` takes record words out.
        return Some(if !t.unknown() && (t.fresh() || !t.personal) {
            WebPlan::Search(q)
        } else {
            WebPlan::Offer(q)
        });
    }
    if !t.fresh() || !asks(text) || (t.personal && (t.needs_subject() || !topic_is_asked(text))) {
        return None;
    }
    if !t.unknown() || t.personal {
        // "원달러 환율 알려줘", "날씨 어때?": all whitelisted, so the topic
        // alone may go - but not "환율이 뭐야?" (the model can say that).
        let alone = !t.personal
            && !defines(text)
            && !t
                .topics
                .iter()
                .any(|x| x == "주가" || x.starts_with("시세"));
        return (t.when_or_where() || alone).then(|| WebPlan::Search(t.whitelisted().query()));
    }
    (t.when_or_where() || !t.spots.is_empty() || t.needs_subject())
        .then(|| WebPlan::Offer(t.query()))
}

/// Asks what a word means or why ("환율이 뭐야?", "주가는 왜 떨어져?"):
/// general knowledge, not today's figures.
pub(super) fn defines(text: &str) -> bool {
    let t = squeezed(text);
    crate::literal_regex(
        "뭐야|뭐예요|뭐에요|뭔가요|뭔데|뜻|의미|이란|란뭐|왜|이유|원리|어떻게정해|계산",
    )
    .is_match(&t)
}

/// Web words that name where to search ("인터넷에서", "구글로").
pub(super) const WEB_SITES: &[&str] = &["인터넷", "웹", "온라인", "구글", "네이버", "google"];

/// A search verb in the imperative, its helpers joined ("검색해 줘",
/// "검색 좀 해줘", "찾아 봐"): Some(true) for 검색/서치/구글링, which say
/// "on the web" by themselves next to a web word, Some(false) for 찾아.
/// Not a mention: "찾아보니", "검색해도", "검색해서".
pub(super) fn search_verb(w: &str) -> Option<bool> {
    let search = crate::literal_regex("^(검색|서치|구글링)(을|좀)*(해|하)?(줘|줘요|주세요|줄래|줄래요|주라|봐|봐줘|봐요|봐주세요|볼래|ㄱㄱ)$");
    let find = crate::literal_regex(
        "^찾아(좀)?(줘|줘요|주세요|줄래|줄래요|주라|봐|봐줘|봐요|봐주세요|볼래|봐줄래)$",
    );
    if search.is_match(w) {
        Some(true)
    } else if find.is_match(w) {
        Some(false)
    } else {
        None
    }
}

/// The message itself asks to search the internet: a search verb in the
/// imperative with a web word naming where ("인터넷에서 아이폰 가격 검색해줘",
/// "환율 구글로 찾아봐", "인터넷 검색해 줘", "구글링 해줘"). A mention is
/// not ("인터넷에서 찾아준 탈모약", "인터넷으로 찾아보니"), and neither is a
/// web word used as a noun with 알려줘 ("구글 다니는 박민수 근황 알려줘",
/// "네이버 아이디 주인 알려줘").
pub(super) fn asks_web(text: &str) -> bool {
    let words = words_of(&tidy(text).replace("웹툰", "만화"));
    // "인터넷에서", "구글로": a web word with a particle of place or means.
    let site = |w: &str| {
        WEB_SITES.iter().any(|s| {
            w.strip_prefix(s).is_some_and(|r| {
                ["에서", "으로", "로", "에", "에서도", "으로도", "서"].contains(&r)
            })
        })
    };
    let helpers = [
        "좀",
        "해",
        "해줘",
        "해봐",
        "줘",
        "줘요",
        "주세요",
        "해주세요",
        "줄래",
        "봐",
        "봐줘",
        "봐요",
        "봐주세요",
        "볼래",
        "ㄱㄱ",
    ];
    words.iter().enumerate().any(|(i, w)| {
        // "인터넷검색해줘", "구글에서찾아줘": written together.
        let glued = WEB_SITES.iter().find_map(|s| w.strip_prefix(s)).map(|r| {
            ["에서", "으로", "로", "에"]
                .iter()
                .find_map(|p| r.strip_prefix(p))
                .unwrap_or(r)
        });
        if glued.is_some_and(|r| search_verb(r).is_some()) {
            return true;
        }
        // The verb with up to two helper words after it.
        let mut joined = w.clone();
        let mut kind = search_verb(&joined);
        for n in words.iter().skip(i + 1).take(2) {
            if kind.is_some() || !helpers.contains(&n.as_str()) {
                break;
            }
            joined.push_str(n);
            kind = search_verb(&joined);
        }
        let Some(says_search) = kind else {
            return false;
        };
        if says_search && w.starts_with("구글링") {
            return true;
        }
        // A web word naming where, before the verb or right after it.
        let near = words[..i]
            .iter()
            .chain(words.iter().skip(i + 1).take(2))
            .any(|n| site(n));
        // "인터넷 검색해줘", "구글 검색 좀 해줘".
        let noun_before = says_search && i > 0 && WEB_SITES.contains(&words[i - 1].as_str());
        near || noun_before
    })
}

/// Asks plainly to search again ("다시 검색해", "새로 찾아 줘", "재검색").
pub(super) fn asks_search_again(text: &str) -> bool {
    let t = squeezed(text);
    // "다시 제대로 검색해", "다시 한번 찾아봐": a word or two of how between.
    crate::literal_regex(concat!(
        "(다시|새로|한번더)(한번|좀|제대로|정확히|정확하게|똑바로|꼼꼼히|자세히|잘){0,2}",
        "(검색|찾|알아봐|조회)|재(검색|조회)|검색(다시|한번더|새로)",
    ))
    .is_match(&t)
}

/// What may follow a record word in the same word and leave it that word.
pub(super) const KEY_TAILS: &[&str] = &[
    "", "은", "는", "이", "가", "을", "를", "도", "만", "요", "은요", "는요", "이요", "랑", "이랑",
    "와", "과", "에", "에서", "에는", "로", "으로", "좀", "야", "이야",
];

/// `w` (one lowercased word) is `key` plus at most a tail from `KEY_TAILS`;
/// with `inside`, `key` may also end a longer word.
pub(super) fn key_in(w: &str, key: &str, inside: bool) -> bool {
    w.match_indices(key)
        .any(|(i, _)| (i == 0 || inside) && KEY_TAILS.contains(&&w[i + key.len()..]))
}

/// Record words (`about_records`); a word starting with one, or ending
/// with one plus a particle ("이번달지출은"), is about the records.
pub(super) const RECORD_WORDS: &[&str] = &[
    "기록",
    "내역",
    "가계부",
    "지출",
    // Only ever the user's own spending: "11월 식비 얼마야?".
    "식비",
    "카드값",
    "구독",
    "정기결제",
    "메모",
    "할일",
    "일정",
    "캘린더",
    "업무",
    "프로젝트",
    "회의",
    "일기",
    "목표",
    "데일리",
    "습관",
    "타임테이블",
    "예약",
];

/// Words that start like a record word but are not one ("일기예보" is weather).
pub(super) const NOT_RECORD: &[&str] =
    &["일기예보", "일기도", "일정한", "일정하", "일정량", "기록적"];

/// `t` holds such a word; "일정하고 할 일" is 일정 with 하고.
pub(super) fn not_record(t: &str) -> bool {
    let t = t.replace("일정하고", "일정이랑");
    NOT_RECORD.iter().any(|x| t.contains(x))
}

/// The message is about the user's own records (search_records, not the web).
/// Matched by word, not inside other words: "내일기온" is not "일기".
pub(super) fn about_records(text: &str) -> bool {
    let t = squeezed(text);
    let record = |w: &str| {
        !not_record(w)
            && RECORD_WORDS
                .iter()
                .any(|k| w.starts_with(k) || key_in(w, k, true))
    };
    t.contains("할일")
        || words_of(text)
            .iter()
            .any(|w| record(w) || source(w).is_some())
}

/// The message asks about the user's own past: past tense ("얼마였지",
/// "뭐 했지", "샀어", "어땠어"), or a past time with an amount or a deed
/// ("어제 산 우유 얼마", "지난주에 뭐 했"). The web knows nothing of it,
/// and its words are private.
pub(super) fn about_own_past(text: &str) -> bool {
    let t = squeezed(text);
    let words = words_of(text);
    let past_verb =
        crate::literal_regex("(였|었|았|했|땠)(지|어|나|니|냐|던|더라|는지|을까|는데|고|다|음)|샀");
    let past_time = words.iter().any(|w| {
        [
            "어제",
            "그제",
            "그저께",
            "지난",
            "작년",
            "저번",
            "아까",
            "예전",
            "옛날",
        ]
        .iter()
        .any(|k| w.starts_with(k))
    });
    let deed = [
        "얼마",
        "뭐했",
        "뭘했",
        "뭐하",
        "뭐샀",
        "뭘샀",
        "어디갔",
        "먹었",
        "썼",
    ]
    .iter()
    .any(|k| t.contains(k))
        || words.iter().any(|w| w == "산");
    past_verb.is_match(&t) || (past_time && deed)
}

/// What the conversation left open before the message being answered.
#[derive(Default, Debug)]
pub(super) struct Before {
    /// The search the app held back to ask about (`held_query` on the answer
    /// right before). Only versions up to 0.4.5 write it; their answers may
    /// still arrive through sync, so a reply to one is still read.
    pub(super) held: Option<String>,
    /// The answer right before asked, in its own words, whether to search.
    pub(super) asked: bool,
    /// The query of the web search the answer right before made, if any.
    pub(super) searched: Option<String>,
    /// The user's message before that answer.
    pub(super) prev_question: Option<String>,
}

/// What to do about the web before the model reads the question.
#[derive(Debug, PartialEq)]
pub(super) enum WebPlan {
    /// Search this now (in code, not left to the model) and hand the model
    /// the fresh results. Only whitelisted words, or words the user saw in
    /// a query and agreed to.
    Search(String),
    /// A search with words beyond the whitelist. Versions up to 0.4.5
    /// showed this exact query and asked first; now it goes out once the
    /// words that must not are taken out (`settle`).
    Offer(String),
    /// The reply turned the search down: no web this time.
    Declined,
    /// Leave it to the model.
    Model,
}

/// The reply removes or narrows something ("이름 빼고", "그 사람 말고",
/// "실명 지우고", "이름은 넣지 말고", "학교폭력만"). What it removes is often
/// named only indirectly, so no earlier query is safe to reuse unasked.
pub(super) fn takes_out(text: &str) -> bool {
    let s: String = text.chars().filter(|c| !c.is_whitespace()).collect();
    let removes = [
        "빼",
        "말고",
        "말구",
        "제외",
        "지우",
        "지워",
        "넣지",
        "없이",
        "아니고",
        "대신",
        "가려",
        "숨겨",
    ]
    .iter()
    .any(|k| s.contains(k));
    let narrows = words_of(&tidy(text)).iter().any(|w| {
        let w = w.trim_end_matches(['?', '？', '.', '!', '~']);
        ["만", "만요"]
            .iter()
            .any(|p| w.strip_suffix(p).is_some_and(|b| b.chars().count() >= 2))
    });
    removes || narrows
}

/// Queries a search the model starts may reuse the words of, before this
/// answer searches anything: the one searched before (it went out, and the
/// user saw it) - unless the message (`text`) turns it down ("아니 그거
/// 말고 오늘 날씨", "됐어", "나중에"); words it takes out ("김민준은 빼고")
/// are left out. A held query counts only through what the reply agreed to:
/// the plan's own search, added once it is sent. So after "아니 그거 말고
/// 오늘 날씨" or "오늘 날씨 어때?" the held "김민준 학교폭력 뉴스" is not one
/// of them, while after "응" or "응 내일로" the search sent carries its words.
/// Used by: `answer_with`.
pub(super) fn seen_before(prior: &Before, text: &str) -> Vec<String> {
    // "X 말고 Y" alone only takes X out; "그거 말고", "아니", "됐어" turn the
    // whole query down.
    let words = words_of(&tidy(text));
    let that_out = words.iter().enumerate().any(|(i, w)| {
        THAT_ONE.iter().any(|t| {
            w.strip_prefix(t).is_some_and(|r| SWAPS.contains(&r))
                || (w == t
                    && words
                        .get(i + 1)
                        .is_some_and(|n| SWAPS.contains(&n.as_str())))
        })
    });
    let unswapped = SWAPS
        .iter()
        .fold(text.to_string(), |s, w| s.replace(w, " "));
    if that_out || refuses(&unswapped) || stops_search(text) || defers(text) || takes_out(text) {
        return Vec::new();
    }
    let out = terms_of(text, false).out_of;
    prior
        .searched
        .iter()
        .map(|q| {
            q.split_whitespace()
                .filter(|w| !out.contains(&base_word(&w.to_lowercase())))
                .collect::<Vec<_>>()
                .join(" ")
        })
        .filter(|q| !q.is_empty())
        .collect()
}

/// The web search of the answer right before, if it was for a subject of its
/// own ("코엑스 전시"), not the weather or the news.
fn subject_searched(before: &Before) -> Option<&str> {
    before
        .searched
        .as_deref()
        .filter(|q| !about_weather(q) && terms_of(q, true).unknown())
}

/// "1월 일정은?" right after "임영웅 콘서트 일정 검색해줘": about that, not a
/// question for the user's records.
/// Used by: `answer_with`.
pub(super) fn of_searched_dates(text: &str, before: &Before) -> bool {
    subject_searched(before).is_some_and(|q| q.contains("일정") || q.contains("스케줄"))
        && plans::asks_events_on(text)
}

/// Decides, in code, whether this message gets a web search before the
/// model answers - a 2B model cannot be trusted to search when it should,
/// or to read "응, 서울 기준으로" as a yes. A search of whitelisted words
/// (places, time words, fresh topics such as 날씨/환율/뉴스 - `Terms`) or
/// words the user saw in a query is `WebPlan::Search`; one with other words
/// is `WebPlan::Offer`, which `settle` sends (with 🌐 on) once personal and
/// record words are out - nothing is asked first.
/// 1. A reply to a pending "검색할까요?" (the model's own ask, or a query an
///    older version held: `reply_to_offer`): yes -> the offered query
///    changed by the reply (`agreed`; "아니 제대로 다시 검색해줘" is a yes);
///    no -> declined, unless it only moves the search ("아니 서울
///    기준으로": `redirect`).
/// 2. A "no internet" message -> no search.
/// 3. Records or the user's own past -> never searched.
/// 4. A follow-up to a web answer (`follow_up`): "부산은?", "내일도?",
///    "다시 검색해 줘" search again; "일본어로 번역해줘" does not.
/// 5. A question that needs today's information (`fresh_question`).
/// 6. Any other reply to the app's ask -> declined; else the model decides.
///
/// Used by: `answer_with`.
pub(super) fn plan_web(text: &str, before: &Before) -> WebPlan {
    // "내일 뭐 있어?" after the weather: the user's plans, not tomorrow's. But
    // "주말에는 뭐 있어?" after an exhibition was searched is about that.
    let on_subject = subject_searched(before).is_some() && plans::asks_whats_on(text);
    let plans_asked = plans::asks_list(text) && !on_subject;
    let own =
        !text.contains("http") && !about_records(text) && !about_own_past(text) && !plans_asked;
    // A question for the plans is no reply to "검색해 드릴까요?".
    let pending = (before.held.is_some() || before.asked) && !plans_asked;
    if pending {
        let (reply, said_yes) = read_reply(text);
        match reply {
            Reply::Yes => {
                if let Some(p) = agreed(text, before) {
                    // "부산은?", "뉴스는?" with no yes word, to an offer with
                    // words beyond the whitelist: kept an Offer, so `settle`
                    // vets it; only answers from 0.4.5 or older hold a query.
                    if let WebPlan::Search(q) = &p {
                        if !said_yes && before.held.is_some() && terms_of(q, true).unknown() {
                            return WebPlan::Offer(q.clone());
                        }
                    }
                    return p;
                }
            }
            Reply::No => {
                return if own {
                    redirect(text, before).unwrap_or(WebPlan::Declined)
                } else {
                    WebPlan::Declined
                }
            }
            Reply::Other => {}
        }
    }
    let fallback = if before.held.is_some() {
        WebPlan::Declined
    } else {
        WebPlan::Model
    };
    if refuses_web(text) {
        return if pending {
            WebPlan::Declined
        } else {
            WebPlan::Model
        };
    }
    if !own {
        return fallback;
    }
    if let Some(p) = before
        .searched
        .as_deref()
        .and_then(|prev| follow_up(text, prev))
    {
        return p;
    }
    fresh_question(text).unwrap_or(fallback)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn offer(q: &str) -> WebPlan {
        WebPlan::Offer(q.into())
    }

    #[test]
    fn an_explicit_search_keeps_the_words_typed() {
        let none = Before::default();
        for (t, q) in [
            ("인터넷에서 강남 피부과 추천 검색해줘", "강남 피부과 추천"),
            ("인터넷에서 자동차 보험 비교 검색해줘", "자동차 보험 비교"),
            ("인터넷에서 감기 약 추천 찾아줘", "감기 약 추천"),
            ("구글에서 손예진 배우 나이 찾아줘", "손예진 배우 나이"),
        ] {
            assert_eq!(plan_web(t, &none), offer(q), "{t}");
        }
        // Not asked for in so many words: as before.
        assert_eq!(
            plan_web("엄마 병원 가는데 서울 날씨 어때?", &none),
            WebPlan::Search("서울 날씨".into())
        );
        // People and phone numbers stay out.
        assert_eq!(
            plan_web("인터넷에서 우리 남편 이름 검색해줘", &none),
            WebPlan::Model
        );
    }

    #[test]
    fn food_and_conditions_are_no_places() {
        let after = Before {
            searched: Some("서울 오늘 날씨".into()),
            ..Default::default()
        };
        for t in ["점심 짜장면 어때?", "늦으면?", "취소되면?", "비빔면은?"] {
            assert_eq!(plan_web(t, &after), WebPlan::Model, "{t}");
        }
        for t in ["내일 뭐 있어?", "주말에 뭐 있어?", "내일 할 일은?"] {
            assert_eq!(plan_web(t, &after), WebPlan::Model, "{t}");
        }
        assert_eq!(
            plan_web("내일은?", &after),
            WebPlan::Search("서울 내일 날씨".into())
        );
        assert_eq!(
            plan_web("강남구는?", &after),
            offer("서울 강남구 오늘 날씨")
        );
    }

    #[test]
    fn a_question_for_the_plans_is_not_searched_unless_it_goes_on() {
        // "다른 지역도 검색해 드릴까요?": no reply to it.
        let offered = Before {
            searched: Some("서울 오늘 날씨".into()),
            asked: true,
            ..Default::default()
        };
        for t in ["내일 뭐 있어?", "내일 할 일은?", "내일 일정 알려줘"] {
            assert_eq!(plan_web(t, &offered), WebPlan::Model, "{t}");
        }
        // After a search for exhibitions "뭐 있어?" is about those.
        let shows = Before {
            searched: Some("코엑스 전시".into()),
            ..Default::default()
        };
        assert_ne!(plan_web("주말에는 뭐 있어?", &shows), WebPlan::Model);
        assert_eq!(plan_web("주말 일정 알려줘", &shows), WebPlan::Model);
        // Whose dates "1월 일정은?" is about.
        let concert = Before {
            searched: Some("임영웅 콘서트 일정".into()),
            ..Default::default()
        };
        assert!(of_searched_dates("1월 일정은?", &concert));
        for t in ["내 일정은?", "할 일은?", "1월 일정 알려줘", "식비는?"] {
            assert!(!of_searched_dates(t, &concert), "{t}");
        }
        for b in [&shows, &offered, &Before::default()] {
            assert!(!of_searched_dates("1월 일정은?", b));
        }
    }

    #[test]
    fn a_remark_about_the_weather_is_not_searched() {
        let none = Before::default();
        for t in [
            "오늘 서울 날씨 추우니까",
            "오늘 서울 날씨 추우니까요",
            "오늘 서울 날씨 좋구나",
        ] {
            assert_eq!(plan_web(t, &none), WebPlan::Model, "{t}");
        }
        for t in [
            "오늘 서울 날씨 어떻습니까",
            "오늘 서울 날씨 춥습니까",
            "오늘 서울 날씨 추울까",
            "오늘 서울 날씨 추우니까?",
        ] {
            assert_eq!(
                plan_web(t, &none),
                WebPlan::Search("서울 오늘 날씨".into()),
                "{t}"
            );
        }
    }

    #[test]
    fn cancelling_something_else_is_no_refusal() {
        let asked = Before {
            asked: true,
            prev_question: Some("서울 오늘 날씨".into()),
            ..Default::default()
        };
        assert_eq!(plan_web("KTX 취소 수수료 알려줘", &asked), WebPlan::Model);
        for t in [
            "취소해줘",
            "취소",
            "아 취소",
            "검색 취소",
            "검색 취소해줘",
            "취소합니다",
            "취소하세요",
            "취소 그냥 알려줘",
            "취소ㅋㅋ",
        ] {
            assert_eq!(plan_web(t, &asked), WebPlan::Declined, "{t}");
        }
    }
}
