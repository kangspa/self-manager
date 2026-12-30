//! The user says an answer was wrong.

use super::*;

/// Stands in for an earlier web-based answer when a new search is made.
pub(super) const STALE: &str = "(이전 인터넷 검색으로 한 답변: 오래된 정보라 생략)";

/// The mark before an earlier answer to a clock question in the prompt of
/// a new one (`mark_clock_answers`).
pub(super) const CLOCK_STALE: &str = "(지난 답변: 이 안의 시각은 그때 시각이고 지금 시각이 아님)";

/// The mark before the answer the user just pushed back on, in the prompt
/// (`mark_disputed`).
pub(super) const DISPUTED: &str = "(사용자가 틀렸다고 한 답변: 그대로 믿지 말고 다시 확인할 것)";

/// The message pushes back on `answer`, the answer right before: "틀렸어",
/// "오전 아니야?", "오후 아니고 오전이야", "오전이잖아", "확실해?", "다시
/// 확인해줘", "13도라고?" or "오후 7시 맞아?" (when the answer said 13도,
/// 오후 7시). Then that answer is marked in the prompt (`mark_disputed`) and,
/// if it came from a web search, the search is made again (`recheck`).
/// Not a question of its own that sounds alike: "우산 챙겨야 하는 거
/// 아니야?", "내 계산이 맞아?", "뭐라고?", "감독 바뀌었다고?" (when the
/// answer did not say so), "이따 다시 확인해볼게", "아니 괜찮아".
pub(super) fn disputes(text: &str, answer: &str) -> bool {
    static STRONG: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    static QUOTE: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    if answer.trim().is_empty() {
        return false;
    }
    let strong = STRONG.get_or_init(|| {
        crate::literal_regex(
            r"틀렸|틀린\s*(거|것|듯|데|말|답)|잘못\s*(알|말|된|됐|봤|찾|나왔)|잘못됐|말이\s*안\s*돼|말도\s*안\s*돼|아닌데|아니잖|아닌\s*것\s*같|아닌거\s*같|아닌\s*듯|아니지\s*않|확실해|확실한\s*거야|(정말|진짜)(이야|야|예요|이에요|요)?\s*[?？]|다시\s*확인해\s*(줘|줄래|주세요|봐줘|봐\s*줘|보세요|봐(\s|$|[?？.!]))|제대로\s*(확인|찾아|알아)",
        )
    });
    if strong.is_match(text) {
        return true;
    }
    let words: Vec<&str> = text
        .split_whitespace()
        .map(|w| w.trim_matches(|c: char| "\"'“”‘’?？!.,~()".contains(c)))
        .filter(|w| !w.is_empty())
        .collect();
    // A word of the answer: two letters or more, particle off ("13도까지").
    let in_answer = |w: &str| {
        let b = bare(&w.to_lowercase());
        b.chars().count() >= 2 && answer.to_lowercase().contains(&b)
    };
    // "오전 아니야?", "그게 아니야", "오후 아니고 오전이야" - not "아니야 됐어"
    // (nothing before) or "~하는 거 아니야?" (a suggestion).
    const DENY: &[&str] = &[
        "아니야",
        "아니지",
        "아니에요",
        "아니예요",
        "아닌가요",
        "아닌가",
        "아냐",
        "아니야",
        "아님",
        "아니었어",
        "아니였어",
        "아닙니까",
        "아니고",
    ];
    for (i, w) in words.iter().enumerate().skip(1) {
        if !DENY.contains(w) {
            continue;
        }
        let suggestion = i >= 2 && ["거", "것", "게", "건"].contains(&words[i - 1]);
        let corrects = *w != "아니고"
            || words.last().is_some_and(|l| {
                ["야", "요", "다", "니까", "거든"]
                    .iter()
                    .any(|e| l.ends_with(e))
            });
        if !suggestion && corrects {
            return true;
        }
    }
    // "오전이잖아", "지금 오전이잖아".
    if words.len() <= 3
        && words
            .iter()
            .any(|w| w.ends_with("잖아") || w.ends_with("잖아요"))
    {
        return true;
    }
    // "13도라고?", "13도까지 된다고?": a word of the answer, questioned.
    let quote = QUOTE.get_or_init(|| crate::literal_regex(r"(이?라고|다고|라구|다구)\s*[?？]"));
    if let Some(m) = quote.find(text) {
        let quoted = &text[..m.start()];
        let quoted = quoted
            .rsplit(['?', '？', '.', '!'])
            .next()
            .unwrap_or(quoted);
        if quoted.split_whitespace().any(in_answer) {
            return true;
        }
    }
    // "맞아?", "그거 맞아?", "오후 7시 맞아?" - not "내 계산이 맞아?".
    const RIGHT: &[&str] = &[
        "맞아",
        "맞나",
        "맞니",
        "맞아요",
        "맞지",
        "맞음",
        "맞는거야",
        "맞습니까",
    ];
    const THAT: &[&str] = &[
        "그거",
        "그게",
        "이거",
        "이게",
        "그건",
        "이건",
        "그",
        "그말",
        "말",
        "정말",
        "진짜",
        "확실히",
        "답",
        "답이",
        "답변",
        "답변이",
        "네",
        "니",
        "너",
    ];
    let right = words
        .last()
        .is_some_and(|l| RIGHT.contains(l) && text.contains(['?', '？']))
        || text.contains("맞는 거야");
    right
        && words
            .iter()
            .filter(|w| !RIGHT.contains(w) && !["맞는", "거야"].contains(w))
            .all(|w| THAT.contains(w) || in_answer(w))
}

/// The message is about the clock here and now: it asks it (`asks_clock`),
/// or it pushes back (`disputed`) with a time word on the answer to
/// `asked`, a clock question ("오전 아니야?", "오후 7시라고?"). A push-back
/// on the rest of that answer ("비 안 온다고?") is not.
pub(super) fn about_clock(text: &str, disputed: bool, asked: &str) -> bool {
    static TIME: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let time = TIME.get_or_init(|| {
        crate::literal_regex(r"오전|오후|새벽|시각|요일|날짜|며칠|몇\s*시|\d+\s*시|\d+\s*분")
    });
    asks_clock(text) || (disputed && asks_clock(asked) && time.is_match(text))
}

/// The message brings in the user's private life ("엄마가 병원 가는 날이라",
/// "월급 들어온 날"): a `personal` word other than a bare "나", "제가",
/// "우리" - "나 지금 밖인데 비 와" is about the weather.
pub(super) fn private_life(text: &str) -> bool {
    const PRONOUNS: &[&str] = &["나", "내", "제", "저", "우리", "저희"];
    let pronoun = |w: &str| {
        ["난", "전", "날"].contains(&w)
            || PERSONAL_TAILS
                .iter()
                .any(|t| w.strip_suffix(t).is_some_and(|b| PRONOUNS.contains(&b)))
    };
    words_of(text).iter().any(|w| personal(w) && !pronoun(w))
}

/// The message says what was said or kept before ("내가 아까 말했잖아",
/// "전에 얘기했잖아", "적어 놨는데"), or corrects how the question was taken
/// ("그거 물어본 거 아닌데", "질문을 잘못 이해했어", "그런 뜻이 아니야"):
/// a push-back like that is about this chat or the user's notes, which a
/// search cannot check (`recheck`). Not
/// what the user sees or remembers of the world ("나 지금 밖인데 비 와,
/// 확실해?", "제 기억엔 13도 아니었는데"), which a fresh search can.
pub(super) fn about_self(text: &str) -> bool {
    static SAID: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    static WHO: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    static ASKED: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let asked = ASKED.get_or_init(|| {
        crate::literal_regex(
            r"물어본|물어 본|물어봤|물은\s*(거|것|건|게)|질문(을|은|이|의)?\s*(잘못|그게|그거|제대로)|원한\s*(거|것|건|게)|원하는\s*(거|것|건|게)|잘못\s*이해|이해를?\s*잘못|이해\s*못|못\s*알아들|잘못\s*알아들|잘못\s*들었|(그런|그|무슨)\s*말\s*안\s*했|그런 뜻|뜻이 아니|뜻으로 말|의미가 아니|그 얘기가 아니|그 얘기 아니",
        )
    });
    if asked.is_match(text) {
        return true;
    }
    let said = SAID.get_or_init(|| {
        crate::literal_regex(
            r"말했|얘기했|말한\s*(거|것|게|건|대로)|얘기한\s*(거|것|게|건|대로)|알려줬|적어\s*(놨|뒀|둔)|써\s*(놨|뒀|둔)|저장해\s*(놨|뒀|둔)|저장했|기록했",
        )
    });
    // Who said it, or when: "내가", "제가", "아까", "전에", "지난번".
    let who = WHO.get_or_init(|| {
        crate::literal_regex(
            r"(^|\s)(내가|제가|나|저|우리|저희|난|전)(\s|$)|아까|전에|지난번|예전에",
        )
    });
    said.is_match(text) && who.is_match(text)
}

/// The message starts a question of its own after a push-back ("틀렸어.
/// 근데 손흥민은?"): that question is answered, not the answer before
/// searched again (`recheck`).
pub(super) fn moves_on(text: &str) -> bool {
    static ON: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    ON.get_or_init(|| {
        crate::literal_regex(r"(^|[\s.,!?？])(근데|그런데|그나저나|그건 그렇고|그리고)\s")
    })
    .is_match(text)
}

/// A push-back on an answer made from a web search ("13도라고? 너무
/// 높은데"): that search again, so the answer is checked on fresh results,
/// with the places, times and topics the message adds ("13도까지 된다고?
/// 서울 수도권쪽으로만"). The words of the push-back itself ("된다고", the
/// questioned "13도") stay out. A plain follow-up `plan_web` already made
/// ("서울 기준으로 다시") is kept, and so is a question of its own after
/// the push-back ("틀렸어. 근데 비트코인 시세는?": `moves_on`, or an offer
/// on another subject than the search). The numbers of the search stay
/// ("2호선 운행 상황").
/// Used by: `answer_with`.
pub(super) fn recheck(
    plan: WebPlan,
    before: &Before,
    disputed: bool,
    text: &str,
    today: chrono::NaiveDate,
) -> WebPlan {
    let Some(q) = before
        .searched
        .as_deref()
        .map(str::trim)
        .filter(|q| !q.is_empty())
    else {
        return plan;
    };
    let same_subject = |o: &str| {
        let kinds: Vec<u8> = terms_of(q, false)
            .topics
            .iter()
            .map(|t| topic_kind(t))
            .collect();
        terms_of(o, false)
            .topics
            .iter()
            .any(|t| kinds.contains(&topic_kind(t)))
    };
    // A push-back that brings in the user's records or private life ("틀렸어,
    // 내 일정엔 3시 회의야") is the model's to check, never a search.
    let again = disputed
        && !moves_on(text)
        && !about_records(text)
        && !private_life(text)
        && !about_self(text)
        && match &plan {
            WebPlan::Model => true,
            WebPlan::Offer(o) => same_subject(o),
            _ => false,
        };
    if !again {
        return plan;
    }
    let t = terms_of(text, false);
    let had = words_of(q);
    let added: Vec<String> = [t.times, t.places, t.spots, t.quals, t.topics, t.parts]
        .concat()
        .into_iter()
        .filter(|w| !had.contains(w))
        .collect();
    // The search's own numbers count as typed, so they stay.
    WebPlan::Search(natural_query(
        &format!("{} {q}", added.join(" ")),
        &format!("{text}\n{q}"),
        today,
    ))
}

/// The last answer in `turns` before the message being answered (the last
/// turn), marked as one the user pushed back on (`DISPUTED`), its words
/// kept. Only the prompt changes.
/// Used by: `answer_with` (when the message `disputes`).
pub(super) fn mark_disputed(turns: &mut [(String, String)]) {
    let last_user = turns.len().saturating_sub(1);
    if let Some(t) = turns[..last_user]
        .iter_mut()
        .rev()
        .find(|t| t.0 == "assistant")
    {
        t.1 = format!("{DISPUTED}\n{}", t.1);
    }
}
