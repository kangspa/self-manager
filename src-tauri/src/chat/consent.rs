//! Whether the user asked for, agreed to or refused a web search.

use super::*;

/// Says no or "don't" ("아니", "쓰지 마", "검색 없이", "괜찮아" as no thanks, ...).
/// Errs toward no: a wrong "no" only skips the web for one answer.
pub(super) fn refuses(text: &str) -> bool {
    // Spaces dropped: "안 됩니다" and "안됩니다" read the same.
    let t = squeezed(text);
    // Korean says no with a few endings rather than fixed words: 안 + verb
    // (안 돼/됩니다/써/해/찾아), ~면 안, ~지 마/말/않, plus words that mean no.
    let grammar = crate::literal_regex(concat!(
        "안(돼|되|됩|됨|해|하|할|함|써|쓰|씀|찾|봐|궁금)",
        "|면안|지(마|말|않)|(마세요|마요|마라|말아|말고|말자|맙시다)",
        "|아니|아뇨|싫|그만|취소(해|하자|하고|하세|하겠|하죠|할래|할게|할께|합|함|요|좀|부탁|시켜|그냥|ㄱ|ㅋ|ㅎ|ㅠ|ㅜ|$)|됐(어|고|다|습|으|네|거든|지|대)|필요(없|가없|는없)|ㄴㄴ|패스|금지|없이|빼고|않아도|않게|하면안|못하게|자제",
        // "노땡큐", "스킵", "굳이?", "마음만 받을게", "이미 봤어", "관심 없어".
        "|노땡큐|스킵|스톱|멈춰|굳이|마음만|이미(봤|알|찾|확인|검색)|관심(없|이없)|궁금하지않|몰라도",
        // "내가 볼게", "직접 찾을게": the user will look it up.
        "|(내가|제가|직접)(볼|봐|찾|확인|알아|검색)",
    ));
    let words = words_of(&text.replace('\'', ""));
    // "괜찮아(요)" alone, opening or ending the reply is "no thanks"
    // ("감사하지만 괜찮아요"); in "괜찮은 노트북" or "날씨 괜찮아?" it is not.
    let thanks_no = ["괜찮아", "괜찮아요", "괜찮습니다", "괜찮다", "괜찮"];
    let polite_no = (t.chars().count() <= 8 && t.contains("괜찮"))
        || words
            .first()
            .is_some_and(|w| thanks_no.contains(&w.as_str()))
        || (!text.contains(['?', '？'])
            && words
                .last()
                .is_some_and(|w| thanks_no.contains(&w.as_str())));
    // Short no words, as whole words ("아님" inside another word is not a no;
    // "노", "노노노" are, "노트북" is not).
    let no_word = words.iter().any(|w| {
        [
            "아냐",
            "아님",
            "아녀",
            "노노",
            "됐어",
            "됐어요",
            "놉",
            "skip",
        ]
        .contains(&w.as_str())
            || (!w.is_empty() && w.chars().all(|c| c == '노'))
    });
    let english = [
        "no", "nope", "nah", "dont", "stop", "cancel", "without", "never", "avoid",
    ];
    polite_no
        || no_word
        || grammar.is_match(&t)
        || words.iter().any(|w| english.contains(&w.as_str()))
}

/// Says not to use the internet - a "no" that is about searching ("검색하지
/// 마", "인터넷 없이", "찾지 말고", "don't search"), not any "no" in the
/// message: "전국 말고 서울 날씨" or "아니, 서울 기준으로" still wants a search.
/// Only an explicit phrase counts, since a "no" here takes the web out of
/// the answer without asking: asks to search again ("다시 검색", "아니
/// 제대로 다시 검색해봐", "no, search again"), a search asked for in its
/// own clause ("날씨 찾아봐 안 되면 말고", "다시 검색해줘 대충 말고") and
/// "if it doesn't work" ("검색 안 되면 말고") are not.
/// Used by: `answer_with` (no web in that answer), `typed_text` (such a
/// message's words do not count as typed), `affirms`, `plan_web`.
pub(super) fn refuses_web(text: &str) -> bool {
    // "웹툰" is not the web.
    let lower = text.to_lowercase().replace("웹툰", "");
    // A request ending a clause ("다시 검색해 대충 말고", "다시 찾아 대충
    // 하지 말고") ends what the search word reaches: marked with '|'. Not
    // before a helper verb ("검색해 보지 마").
    let words: Vec<&str> = lower.split_whitespace().collect();
    let mut marked = String::with_capacity(lower.len() + 8);
    for (i, w) in words.iter().enumerate() {
        marked.push_str(w);
        let core = w.trim_end_matches(|c: char| !c.is_alphanumeric());
        let ends = [
            "해",
            "해요",
            "해라",
            "하세요",
            "해주세요",
            "해봐요",
            "찾아",
            "찾아요",
        ]
        .iter()
        .any(|e| core.ends_with(e));
        let helper = words
            .get(i + 1)
            .is_some_and(|n| ["보", "봐", "주", "줘"].iter().any(|h| n.starts_with(h)));
        if ends && !helper {
            marked.push('|');
        }
        marked.push(' ');
    }
    // "네이버 말고 구글로 검색해줘": one site for another, a search asked for.
    let marked = if asks_web(text) {
        crate::literal_regex(r"(네이버|구글|google|다음)\s*(말고|말구|대신|아니고)")
            .replace_all(&marked, " ")
            .into_owned()
    } else {
        marked
    };
    let t: String = marked
        .chars()
        .filter(|c| c.is_alphanumeric() || *c == '|')
        .collect();
    // "안 되면 (말고)", "않으면": a condition, not a no.
    let t = crate::literal_regex("(안되|안돼|않으)면(말고|말구)?").replace_all(&t, "");
    // A web word followed closely by a "don't" ending, or 안 + search verb.
    // Search sites and "외부 자료" count as the web ("구글링 하지마",
    // "네이버 보지 마", "외부 자료 쓰지 마"). What lies between holds no
    // request ending (줘, 봐, 서): "찾아봐 ... 말고" asks for the search.
    let re = crate::literal_regex(concat!(
        // "검색 ㄴㄴ", "검색 싫어", "조회 안 해".
        "(검색|인터넷|웹|온라인|찾|구글|네이버|외부|google|조회)[^줘봐서|]{0,4}?",
        "(안(돼|되|됩|됨|해|하|할|함|써|쓰|씀|찾|봐)|않|지(마|말)|말(고|아|자)|마(세요|요|라)|없이|금지|필요(없|가없|는없)|됐|그만|자제|빼고|면안|ㄴㄴ|싫|노노|놉|스킵)",
        "|안(검색|찾)",
    ));
    // English (and "검색 no"): the "no" right before the web word, at most
    // two words apart ("no internet", "don't use the web"), or right after
    // it; a comma between ("no, search again") parts them.
    let english = crate::literal_regex(concat!(
        r"\b(no|nope|dont|never|without|stop|avoid)\s+(\w+\s+){0,2}?",
        r"(search|internet|web|online|google|검색|조회|인터넷)",
        r"|(search|internet|web|online|google|검색|조회|인터넷)\w*\s+(no|nope|never)\b",
    ));
    re.is_match(&t) || english.is_match(&text.to_lowercase().replace(['\'', '’'], ""))
}

/// Words that say yes to "검색할까요?".
pub(super) const YES: &[&str] = &[
    "응",
    "웅",
    "엉",
    "어",
    "네",
    "넵",
    "넹",
    "예",
    "옙",
    "그래",
    "그래요",
    "그래줘",
    "그래줘요",
    "그러자",
    "그러죠",
    "그러세요",
    "좋아",
    "좋아요",
    "좋지",
    "좋습니다",
    "ㅇㅇ",
    "ㅇㅋ",
    "오케이",
    "오키",
    "콜",
    "물론",
    "물론이지",
    "물론이죠",
    "물론입니다",
    "당연",
    "당연하지",
    "당연하죠",
    "당연히",
    "부탁해",
    "부탁해요",
    "부탁합니다",
    "ok",
    "okay",
    "yes",
    "yeah",
    "yep",
    "sure",
    "ㅇ",
    "부탁드려",
    "부탁드려요",
    "부탁드립니다",
    "부탁할게",
    "부탁할게요",
    "알겠어",
    "알겠어요",
    "알겠습니다",
    "알았어",
    "알았어요",
    "맞아",
    "맞아요",
    "예스",
    "go",
    "ㄱ",
];

/// Yes words that may be written together with what follows ("응서울", "ㅇㅇ서울").
pub(super) const YES_GLUED: &[&str] = &["ㅇㅇ", "응", "넵", "네", "넹", "웅", "엉"];

/// Words that only ask for the search itself ("해 줘", "ㄱㄱ", "그대로 해줘").
pub(super) const DO_IT: &[&str] = &[
    "해줘",
    "해줘요",
    "해주세요",
    "해주라",
    "해줄래",
    "해봐",
    "ㄱㄱ",
    "고고",
    "부탁해",
    "부탁해요",
    "부탁합니다",
    "부탁드려요",
    "부탁드립니다",
    "부탁할게",
    "부탁할게요",
    "해보자",
    "하자",
    "진행해",
    "진행해줘",
    "진행해요",
    "진행해주세요",
    "확인해줘",
    "확인해주세요",
    "보여줘",
    "보여주세요",
    "그렇게해",
    "그렇게해줘",
    "그렇게해요",
    "그렇게해주세요",
    "그대로해",
    "그대로해줘",
    "그대로해주세요",
];

/// One word that says yes: a yes word, a repeat ("응응", "네네", "ㅇㅇㅇ"),
/// or yes + a yes or "search it" word written together ("응검색해").
pub(super) fn is_yes_word(w: &str) -> bool {
    let w = w.to_lowercase();
    let first = w.chars().next().map(|c| c.to_string()).unwrap_or_default();
    YES.contains(&w.as_str())
        || (w.chars().count() >= 2
            && w.chars().all(|c| c.to_string() == first)
            && (YES.contains(&first.as_str()) || first == "ㅇ" || first == "ㄱ"))
        || YES.iter().any(|y| {
            w.strip_prefix(y)
                .is_some_and(|r| !r.is_empty() && (YES.contains(&r) || request_word(r)))
        })
}

/// One word (or a word and its helper, "검색해 줘") that asks for a search
/// in the imperative: "검색해줘", "찾아봐", "알려줘", "해 주세요", "ㄱㄱ".
/// Not a mention: "찾아준", "찾아보니", "검색해도", "찾은" - nor the bare
/// nouns "검색", "조회" ("검색 ㄴㄴ" is a no).
pub(super) fn request_word(w: &str) -> bool {
    let re = crate::literal_regex(concat!(
        "^(검색|찾아|알려|알아봐|조회)(해|하|좀)?",
        "(줘|줘요|주세요|줄래|줄래요|주라|봐|봐줘|봐요|봐주세요|볼래|해|해줘|해요|해주세요|해봐|해줄래|하자|자|ㄱㄱ|ㄱ)?$",
    ));
    (re.is_match(w) && !["검색", "조회"].contains(&w)) || DO_IT.contains(&w)
}

/// Helpers that may follow a verb as their own word ("검색해 줘", "해 주세요", "검색 ㄱ").
pub(super) const HELPERS: &[&str] = &[
    "줘",
    "줘요",
    "주세요",
    "줄래",
    "주라",
    "봐",
    "봐줘",
    "봐요",
    "봐주세요",
    "해",
    "해줘",
    "해주세요",
    "좀",
    "ㄱ",
    "ㄱㄱ",
];

/// The message asks for a search in so many words (`request_word`).
pub(super) fn requests(words: &[String]) -> bool {
    words.iter().enumerate().any(|(i, w)| {
        let joined = words
            .get(i + 1)
            .filter(|n| HELPERS.contains(&n.as_str()))
            .map(|n| format!("{w}{n}"));
        request_word(w) || joined.is_some_and(|j| request_word(&j))
    })
}

/// `next` (the word after `word`) takes `word` out of the search ("서울
/// 말고", "9시가 아니라") - not "서울뿐만 아니라 부산도", which adds.
pub(super) fn swap_next(word: &str, next: &str) -> bool {
    SWAPS.contains(&next) && !(next == "아니라" && not_only(word))
}

/// `w` with a swap word glued on ("서울말고" -> "서울"), the word that is
/// taken out of the search; not "서울뿐만아니라", which adds.
pub(super) fn swap_cut(w: &str) -> Option<&str> {
    SWAPS.iter().find_map(|s| {
        w.strip_suffix(s)
            .filter(|b| !b.is_empty() && !(*s == "아니라" && not_only(b)))
    })
}

/// "X뿐만", "X만이", "X만" before "아니라": "not only X", so X stays.
pub(super) fn not_only(word: &str) -> bool {
    ["뿐만", "뿐", "만이", "만"]
        .iter()
        .any(|e| word.ends_with(e))
}

/// "X 말고 Y": the word before these is taken out of the search.
pub(super) const SWAPS: &[&str] = &[
    "제외하고",
    "아니고",
    "아니라",
    "말고",
    "빼고",
    "대신",
    "말구",
    "제외",
    "말고요",
    "말구요",
    "빼고요",
    "빼줘",
    "빼주세요",
    "제외해",
    "제외해줘",
    "제외해주세요",
];

/// Words that say no; in a "no" they are not part of what is asked.
pub(super) const NO_WORDS: &[&str] = &[
    "아니",
    "아니요",
    "아뇨",
    "아냐",
    "아니야",
    "아님",
    "아녀",
    "됐어",
    "됐어요",
    "됐고",
    "괜찮아",
    "괜찮아요",
    "괜찮습니다",
    "노노",
    "싫어",
    "싫어요",
    "ㄴㄴ",
    "no",
    "nope",
    "노",
    "놉",
    "노노노",
    "됐네",
    "됐거든",
    "스킵",
    "굳이",
    // "그게 아니라": not that (the answer).
    "아니라",
];

/// Words that put the search off or hold it ("나중에", "잠깐만", "이따가").
pub(super) const LATER: &[&str] = &[
    "나중에",
    "나중",
    "나중엔",
    "다음에",
    "담에",
    "다음번에",
    "잠깐",
    "잠깐만",
    "잠깐만요",
    "잠시",
    "잠시만",
    "잠시만요",
    "있다가",
    "좀있다",
    "좀있다가",
    "이따",
    "이따가",
    "이따요",
    "이따가요",
    "좀이따",
    "좀이따가",
    "기다려",
    "기다려봐",
    "보류",
];

/// Words that stand for the whole offer ("아니 그거 말고 그냥 뉴스", "그건 이따").
pub(super) const THAT_ONE: &[&str] = &[
    "그거",
    "그건",
    "그걸",
    "그것",
    "그것은",
    "그거는",
    "이거",
    "이건",
];

/// "Just" ("아니 그냥 뉴스"): the topic alone, without the rest of the offer.
pub(super) const JUST: &[&str] = &["그냥", "그냥요"];

/// How a reply answers a pending "검색할까요?".
#[derive(Debug, PartialEq)]
pub(super) enum Reply {
    /// Go ahead (perhaps with a new place or time: "응 서울 기준으로").
    Yes,
    /// No ("아니", "괜찮아", "됐어", "내가 볼게", "응 근데 하지 마").
    No,
    /// Something else (a new question, "고마워").
    Other,
}

/// Says not to search, whatever else it says ("하지 마", "필요 없어", "안 해도 돼").
/// Also a topic the user does not want or already knows ("뉴스 안 봐도 돼",
/// "날씨 안 궁금해", "서울 날씨는 아는데", "이미 봤어").
pub(super) fn stops_search(text: &str) -> bool {
    // "대충 하지 말고 다시 검색해": how to search, not a no.
    let t = squeezed(text).replace("대충하지", "대충");
    refuses_web(text)
        || crate::literal_regex(concat!(
            "(하지|찾지|알려주지|검색하지)(마|말)|필요(없|가없|는없)|안해도|하면안|그만|취소(해|하자|하고|하세|하겠|하죠|할래|할게|할께|합|함|요|좀|부탁|시켜|그냥|ㄱ|ㅋ|ㅎ|ㅠ|ㅜ|$)|안돼",
            "|안(봐|볼|읽|찾아)|몰라도|안궁금|궁금하지않|궁금안|관심(없|이없)|아는데|알고있|이미(봤|알|찾|확인|검색)",
        ))
        .is_match(&t)
}

/// A firm no ("됐어", "싫어", "괜찮아", "ㄴㄴ", "패스"): unlike a bare "아니",
/// it turns the offer down whatever follows ("됐어 내일", "싫어 그냥 뉴스").
pub(super) fn firm_no(text: &str) -> bool {
    let t = squeezed(text);
    crate::literal_regex("됐|괜찮|싫|ㄴㄴ|패스|필요(없|가없|는없)|노땡큐|스킵").is_match(&t)
        || words_of(text)
            .iter()
            .any(|w| ["no", "nope", "놉"].contains(&w.as_str()))
}

/// Says yes by giving leave ("검색해도 돼", "해도 돼", "그렇게 해도 괜찮아").
pub(super) fn permits(text: &str) -> bool {
    let t = squeezed(text);
    crate::literal_regex(
        "^(응|네|어|예|그래)?(검색|찾아|찾아봐|조회|그렇게|그대로)?(해|해봐)?도(돼|되|됩|좋|괜찮)",
    )
    .is_match(&t)
}

/// The last word that says something ("아니 오늘은", "아니요 지금은요 좀")
/// is a place, time or topic marked "은/는": that one is turned down
/// ("not today"), with no question asked about it.
pub(super) fn turns_down_marked(text: &str) -> bool {
    let t = tidy(text);
    if t.contains(['?', '？']) {
        return false;
    }
    let words = words_of(&t);
    let Some(last) = words.iter().rev().find(|w| {
        !["좀", "요", "좀요", "쫌"].contains(&w.as_str()) && !NO_WORDS.contains(&w.as_str())
    }) else {
        return false;
    };
    ["은", "는", "은요", "는요", "엔", "엔요"].iter().any(|p| {
        last.strip_suffix(p)
            .is_some_and(|b| token_of(b, true).is_some())
    })
}

/// Reads a reply to "검색할까요?". Yes: a yes word first ("응", "넵ㅎㅎ",
/// "물론이지", "응서울기준으로", "아 네 서울로요"); a request for the
/// search with nothing but places, times and topics around it ("서울 기준으로
/// 검색해줘", "알려줘", "검색 ㄱㄱ" - even after "아니"/"괜찮아": "아니 그냥
/// 검색해줘"); or only places, times and topics ("서울", "부산은?"). No: a
/// "don't search", or any "no" otherwise. A question back ("응?") or a new
/// question about the user's records or past is neither.
/// Used by: `plan_web`, `affirms`.
pub(super) fn reply_to_offer(text: &str) -> Reply {
    read_reply(text).0
}

/// A reply that questions or doubts the offer instead of agreeing: the
/// first word itself is a question ("응?", "네? 무슨 검색이요?"), or it
/// asks why / whether it is needed, or hesitates ("글쎄", "꺼려지는데").
pub(super) fn questions_back(text: &str) -> bool {
    // Only a yes-like or "huh" word with a question mark: "부산은?" is a pick.
    let first_q = text.split_whitespace().next().is_some_and(|w| {
        let w = w.trim_end_matches(['.', '!', '~']);
        let bare = w.trim_end_matches(['?', '？']);
        w.len() != bare.len()
            && (is_yes_word(bare)
                || ["어", "엥", "에", "뭐", "응", "네", "예", "엉"].contains(&bare))
    });
    let s: String = text.chars().filter(|c| !c.is_whitespace()).collect();
    let doubt = [
        "왜",
        "무슨",
        "뭔데",
        "뭐야",
        "뭐라고",
        "굳이",
        "꼭해야",
        "해야돼",
        "해야해",
        "해야하나",
        "해야함",
        "꼭필요",
        "필요해?",
        "필요한가",
        "꺼려",
        "꺼림",
        "모르겠",
        "글쎄",
        "고민",
        "내키",
        "그건좀",
        "좀...",
        "애매",
        "했으면좋겠",
    ]
    .iter()
    .any(|k| s.contains(k))
        // "별로야", not "시간별로".
        || words_of(text).iter().any(|w| w.starts_with("별로"));
    first_q || doubt
}

/// `reply_to_offer`, and whether a yes was said in words (a yes or request
/// word) rather than read from a reply of only places, times and topics
/// ("부산은?"). After a no word only a search verb is a yes ("아니 그냥
/// 검색해줘"); "아니 그냥 알려줘" asks the model, not the web.
pub(super) fn read_reply(text: &str) -> (Reply, bool) {
    let tidy_text = tidy(text);
    let mut words = words_of(&tidy_text);
    // Openers that carry nothing ("아 네 서울로요", "음 그래 서울로").
    while words.len() > 1 && ["아", "음", "어", "엄", "흠", "으음"].contains(&words[0].as_str())
    {
        words.remove(0);
    }
    let Some(first) = words.first() else {
        return (Reply::Other, false);
    };
    // "하지 마", and a yes that puts it off ("응 근데 지금은 말고", "응 이따가",
    // "응 내일 할게", "응 생각해볼게"): no search now.
    if stops_search(text) || defers(text) {
        return (Reply::No, false);
    }
    // "네? 그건 좀...", "응 왜?", "응 꼭 해야 돼?", "응... 잘 모르겠는데":
    // a question back or a doubt, even after a yes word. Not consent.
    if questions_back(text) {
        // "굳이?" is a no, not just a question.
        return if refuses(text) {
            (Reply::No, false)
        } else {
            (Reply::Other, false)
        };
    }
    let t = terms_of(text, false);
    let no = refuses(text);
    // "응?", "검색해?": a question back, not a yes ("굳이?" is a no).
    if words.len() == 1 && tidy_text.trim_end().ends_with(['?', '？']) && !t.has_tokens() && !no {
        return (Reply::Other, false);
    }
    // "검색해도 돼", "해도 돼".
    if !no && permits(text) {
        return (Reply::Yes, true);
    }
    // "그냥 알려줘", "그냥 말해줘": just answer; only a search verb asks for the web.
    let tells = words.iter().any(|w| {
        ["알려", "말해", "답해", "설명"]
            .iter()
            .any(|v| w.starts_with(v))
    });
    if !is_yes_word(first)
        && words.iter().any(|w| JUST.contains(&w.as_str()))
        && tells
        && !requests_search(&words)
        && !t.has_tokens()
        && !t.unknown()
    {
        return (Reply::No, false);
    }
    let own = !about_records(text) && !about_own_past(text);
    let plain = own && !t.unknown() && !t.personal;
    if plain && (requests_search(&words) || (!no && requests(&words))) {
        return (Reply::Yes, true);
    }
    if is_yes_word(first) {
        // "X 말고 Y" only changes what to search; it is not a no.
        let rest = SWAPS
            .iter()
            .fold(words[1..].join(" "), |s, w| s.replace(w, " "));
        if !refuses(&rest) {
            return (Reply::Yes, true);
        }
    }
    // "아니 제대로 다시 검색하고 알려줘": the no is about the answer, and it
    // asks for the search again. A firm no ("됐어 다시 검색 안 해도 돼")
    // and a "don't search" (handled above) stay a no.
    if own && asks_search_again(text) && !firm_no(text) {
        return (Reply::Yes, true);
    }
    if no {
        return (Reply::No, false);
    }
    // "서울", "부산은?" - not "오늘 날씨 좋다" or "주가는 왜 떨어져?".
    if plain && t.has_tokens() && !states(text) && !has_verb(text) {
        return (Reply::Yes, false);
    }
    (Reply::Other, false)
}

/// A no that is about a word the reply names ("오늘은 됐어", "날씨는
/// 괜찮아", "싫어 오늘은", "아니 지금은 됐고 내일"): the user turns that
/// down; it is not a new place, time or topic to search.
pub(super) fn turns_down_named(text: &str) -> bool {
    let t = tidy(text);
    if t.contains(['?', '？']) {
        return false;
    }
    let words = words_of(&t);
    let no = |ws: &[String]| {
        let s = ws.concat();
        [
            "됐",
            "괜찮",
            "싫",
            "패스",
            "필요없",
            "필요가없",
            "필요는없",
            "안해도",
        ]
        .iter()
        .any(|k| s.contains(k))
    };
    words.iter().enumerate().any(|(i, w)| {
        let marked = ["은", "는", "은요", "는요"].iter().any(|p| {
            w.strip_suffix(p)
                .is_some_and(|b| token_of(b, true).is_some())
        });
        marked && (no(&words[i + 1..]) || (i + 1 == words.len() && no(&words[..i])))
    })
}

/// A pick of a place or time ("부산으로", "내일로", "내일 걸로", "서울 기준으로").
pub(super) fn picks(words: &[String]) -> bool {
    words.iter().any(|w| {
        (w.ends_with('로') && (classify(w, true).is_some() || date_term(w).is_some()))
            || ["걸로", "거로", "것으로", "기준", "기준으로"].contains(&w.as_str())
    })
}

/// A reply (yes or no) that puts the search off, holds it, or leaves it to
/// the user: "나중에", "잠깐만", "이따가" (unless it asks about a topic then:
/// "이따 비 와?"); a first-person "will" (ㄹ게: "아니 내일 다시 물어볼게",
/// "아니 날씨 앱으로 볼게", "응 생각해볼게", "검색은 내가 할게") unless it
/// only picks a place or time ("아니 부산으로 할게"); "do it then" ("싫어
/// 내일 해", "저녁에 해줘"); "again" at a time ("아니 내일 다시"); a time
/// with 에 alone ("아니 주말에", "아니 저녁에"); a time taken out with none
/// in its place ("응 근데 지금은 말고", "아니 아침 말고"); "그건 다음주".
pub(super) fn defers(text: &str) -> bool {
    let tidy_text = tidy(text);
    let words = words_of(&tidy_text);
    let t = terms_of(text, false);
    let will = |w: &str| {
        // "부탁할게" is a yes; "기다릴게" waits for the answer.
        !is_yes_word(w) && !w.starts_with("기다릴") && will_form(w)
    };
    // Nothing but a time (no place, topic or subject): the time says when to
    // do it, not what to search.
    let time_only = !t.times.is_empty()
        && t.places.is_empty()
        && t.spots.is_empty()
        && t.topics.is_empty()
        && t.quals.is_empty()
        && t.others.is_empty();
    // "아니 지금 말고 나중에", "응 잠깐만", "응 이따가": later, not now.
    let later_time = |w: &str| {
        [
            "이따",
            "이따가",
            "이따요",
            "이따가요",
            "있다가",
            "좀이따",
            "좀이따가",
        ]
        .contains(&w)
    };
    let later = |w: &str| {
        LATER.contains(&w)
            || LATER.contains(&bare(w).as_str())
            || ["나중", "잠깐", "잠시만"].iter().any(|p| w.starts_with(p))
    };
    if words
        .iter()
        .any(|w| later(w) && !(later_time(w) && t.fresh()))
    {
        return true;
    }
    let picks = picks(&words);
    // "응 근데 지금은 말고", "아니 아침 말고": now is turned down, no time given.
    if t.out_of.iter().any(|w| TIMES.contains(&w.as_str())) && t.times.is_empty() {
        return true;
    }
    // "아니 그건 다음주": that one, at another time.
    if words.iter().any(|w| THAT_ONE.contains(&w.as_str())) && time_only {
        return true;
    }
    // "아니 주말에", "응 저녁에", "아니 월요일에": at that time (not "주말엔?").
    let at_time = words.iter().any(|w| {
        ["에", "에요", "엔"]
            .iter()
            .any(|p| w.strip_suffix(p).is_some_and(|b| TIMES.contains(&b)))
    });
    if at_time && time_only && !tidy_text.contains(['?', '？']) {
        return true;
    }
    // "아니 내일 다시", "아니 주말에 다시 와서": again, some other time.
    let again = words.iter().any(|w| w == "다시");
    if again
        && !requests(&words)
        && t.places.is_empty()
        && t.topics.is_empty()
        && t.quals.is_empty()
        // "아니 그게 아니라 다시 검색": a no to the answer, search now.
        && (!t.times.is_empty() || (refuses(text) && !asks_search_again(text)))
    {
        return true;
    }
    // "싫어 내일 해", "저녁에 해줘": do it then (not "내일로 해": a pick).
    let do_then = words.iter().any(|w| {
        [
            "해",
            "해요",
            "하자",
            "할래",
            "합시다",
            "해줘",
            "해줘요",
            "해주세요",
            "해봐",
        ]
        .contains(&w.as_str())
    }) && time_only
        && !picks;
    if do_then {
        return true;
    }
    let future: Vec<&String> = words.iter().filter(|w| will(w)).collect();
    if future.is_empty() {
        return false;
    }
    // "볼게", "찾을게", "확인할게": the user will look it up.
    let looks = future.iter().any(|w| {
        ["볼", "찾을", "확인할", "검색할"]
            .iter()
            .any(|v| w.contains(v))
    });
    looks || !picks
}

/// The message asks for a search with a search verb ("검색해줘", "찾아봐",
/// "조회해줘"), not only "알려줘".
pub(super) fn requests_search(words: &[String]) -> bool {
    let search = |s: &str| {
        request_word(s)
            && ["검색", "찾아", "조회", "알아봐"]
                .iter()
                .any(|k| s.starts_with(k))
    };
    words.iter().enumerate().any(|(i, w)| {
        let joined = words
            .get(i + 1)
            .filter(|n| HELPERS.contains(&n.as_str()))
            .map(|n| format!("{w}{n}"));
        search(w) || joined.is_some_and(|j| search(&j))
    })
}

/// A yes to "이 검색어로 검색할까요?" (`reply_to_offer`).
/// Used by: `answer_with` (the agreed query may go out once), tests.
pub(super) fn affirms(text: &str) -> bool {
    reply_to_offer(text) == Reply::Yes
}

/// The search after a yes: the held query (the user saw it), or the query
/// searched before, or else the earlier question, changed by the reply
/// (`combine_with`; subject words in the reply are added, not swapped,
/// except a new subject for a topic that needs one: "응 애플로" after
/// "삼성전자 오늘 주가"). A yes that changes nothing sends the shown query
/// exactly as it was shown. It goes out at once only when every word is one
/// the user saw in a query or on the whitelist; otherwise it is an Offer,
/// which `settle` sends once record and people words are out (the model's
/// own "검색할까요?" never showed it: "우리 딸 김지민 ...") - or, when the earlier question has no
/// topic to search ("오늘 비트코인 얼마야", "지금 서울 몇도야"), left to
/// the model, whose own search is vetted (`vet_model_search`).
pub(super) fn agreed(text: &str, before: &Before) -> Option<WebPlan> {
    let mut reply = terms_of(text, false);
    // "응 출처도 알려줘", "응 링크도": about the answer, not the search.
    reply
        .others
        .retain(|w| !META.iter().any(|m| w.starts_with(m)));
    // "응, 정확히 다시 검색해서 알려줘. 내 생각보다 온도가 더 높다고 나와서":
    // a request to search again, and the rest says why, not what to search
    // (no place, time or topic; a sentence of its own or the user's view).
    if asks_search_again(text)
        && !reply.has_tokens()
        && reply.out_of.is_empty()
        && (reply.personal || has_verb(text))
    {
        reply = Terms::default();
    }
    let shown = before.held.as_ref().or(before.searched.as_ref());
    if reply.is_empty() {
        // The model asked again after its own search: what it would search
        // next is its own call (and vetted), not a rerun of the last query.
        // "다시 검색해줘" still asks for that query again.
        if before.held.is_none()
            && before.asked
            && before.searched.is_some()
            && !asks_search_again(text)
        {
            return Some(WebPlan::Model);
        }
        // A plain yes ("응", "네 감사합니다", "응 표로 정리해줘"): the query
        // exactly as it was shown.
        if let Some(q) = shown.filter(|q| !q.trim().is_empty()) {
            return Some(WebPlan::Search(q.trim().to_string()));
        }
    }
    let (base, seen) = match shown {
        Some(s) => (terms_of(s, true), true),
        None => (
            terms_of(before.prev_question.as_deref().unwrap_or(""), false),
            false,
        ),
    };
    // "응 이름은 빼고", "응 개인정보는 빼고", "응 걔는 빼고": a word to take
    // out that is not a word of the query - the app cannot tell which word
    // the user means, so nothing goes out.
    if reply
        .out_of
        .iter()
        .any(|w| token_of(w, true).is_none() && !base.words().contains(w))
    {
        return Some(WebPlan::Declined);
    }
    // "응 뉴스만", "그냥 뉴스만 검색해줘": the topic alone, without the subject.
    if reply.others.is_empty() && only_topic(text, &reply) {
        let m = combine(&base.whitelisted(), &reply);
        return Some(if m.fresh() && !subjectless(&m) {
            WebPlan::Search(m.query())
        } else {
            WebPlan::Declined
        });
    }
    // "응 미세먼지도" after an offered stock price: the search agreed to goes
    // now; the other topic is left to the model (a whitelisted search it may
    // make). After the model's own ask the new topic is what it asks about.
    let other_kind = reply.also
        && !base.topics.is_empty()
        && reply
            .topics
            .iter()
            .any(|t| !base.topics.iter().any(|b| topic_kind(b) == topic_kind(t)));
    if let Some(q) = before
        .held
        .as_ref()
        .filter(|q| other_kind && !q.trim().is_empty())
    {
        return Some(WebPlan::Search(q.trim().to_string()));
    }
    // "응 애플로" after "삼성전자 오늘 주가": the new subject replaces the old
    // ("응 sk하이닉스도" adds it).
    let too = words_of(&tidy(text)).iter().any(|w| {
        w.strip_suffix('도')
            .is_some_and(|b| reply.others.iter().any(|o| o == b))
    });
    let swap = base.needs_subject() && !reply.others.is_empty() && !reply.also && !too;
    let m = combine_with(&base, &reply, swap);
    let q = m.query();
    if q.is_empty() {
        return None;
    }
    if reply.unknown() {
        return Some(WebPlan::Offer(q));
    }
    if seen {
        return Some(WebPlan::Search(q));
    }
    // The model asked in its own words: the earlier question was never shown.
    // Its personal subject is out, so a subject's price means nothing.
    if base.personal && !reply.fresh() && m.needs_subject() && !m.unknown() {
        return Some(WebPlan::Model);
    }
    if !m.unknown() {
        return Some(if m.has_topic() {
            WebPlan::Search(q)
        } else {
            WebPlan::Model
        });
    }
    // One unknown word with only a place or time ("비트코인 오늘"): no query
    // worth showing; the model may search, vetted.
    let lone = !m.has_topic() && m.parts.is_empty() && m.others.len() + m.spots.len() < 2;
    // "강남 피부과 가격 비교" and a yes to the model's own ask: without the
    // words left out as personal it is another question, so the model writes
    // the query (vetted), not the app.
    let prev = before.prev_question.as_deref().unwrap_or("");
    let lost = base.personal && terms_in(prev, false, true).others != base.others;
    Some(if lone || lost {
        WebPlan::Model
    } else {
        WebPlan::Offer(q)
    })
}

/// The reply asks for a topic alone, without the rest of the offer: "그냥"
/// ("아니 그냥 뉴스"), the topic with 만 ("뉴스만"), or the offer as a whole
/// turned down before it ("아니 그거 말고 뉴스", "그건 됐고 뉴스").
pub(super) fn only_topic(text: &str, reply: &Terms) -> bool {
    let words = words_of(&tidy(text));
    let topic_only = |w: &String| {
        w.strip_suffix('만')
            .is_some_and(|b| token_of(b, true).is_some_and(|(k, _)| k == Kind::Topic))
    };
    !reply.topics.is_empty()
        && words
            .iter()
            .any(|w| JUST.contains(&w.as_str()) || THAT_ONE.contains(&w.as_str()) || topic_only(w))
}

/// A price or game with no subject left ("주가", "오늘 시세"): nothing worth
/// searching. News alone ("뉴스", "오늘 뉴스") is.
pub(super) fn subjectless(m: &Terms) -> bool {
    m.needs_subject() && !m.unknown() && !m.topics.iter().any(|t| topic_kind(t) == 1)
}

/// A "no" that only moves the offered search: "아니 서울 기준으로", "아니
/// 부산 날씨", "아니 서울 말고 부산". The reply may hold nothing but places,
/// times and topics, and the offered topic keeps only its whitelisted words
/// (the user said no to the rest) - unless the reply takes one word out of
/// a query the user saw ("아니 오늘 말고 내일": the rest stays), or the
/// topic needs the subject the user saw ("아니 내일" after "삼성전자 오늘
/// 주가"). A new subject in place of one taken out is an Offer ("아니
/// 삼성전자 말고 sk하이닉스"). "싫어 내일 엄마 병원 가야 돼", "검색하지 말고
/// 알려줘", "아니 서울 말고", "오늘은 됐어" and "내일 다시 물어볼게" are a no.
pub(super) fn redirect(text: &str, before: &Before) -> Option<WebPlan> {
    // "검색하지 말고 알려줘", "인터넷 쓰지 말고": a no to the web itself.
    if stops_search(text) || refuses_web(text) || turns_down_named(text) || defers(text) {
        return None;
    }
    let reply = terms_of(text, false);
    let shown = before.held.clone().or_else(|| before.searched.clone());
    let full = match &shown {
        Some(s) => terms_of(s, true),
        None => terms_of(before.prev_question.as_deref().unwrap_or(""), false),
    };
    // A firm no ("됐어 내일", "싫어 그냥 뉴스") turns the whole offer down.
    // Only a whole new question of its own, every word whitelisted, is
    // searched - on its own words ("됐고 서울 날씨나 알려줘", "됐고 환율은?").
    if firm_no(text) {
        let other_topic = reply
            .topics
            .iter()
            .any(|t| !full.topics.iter().any(|b| topic_kind(b) == topic_kind(t)));
        let own_question = reply.fresh()
            && !reply.unknown()
            && !reply.personal
            && reply.out_of.is_empty()
            && (reply.when_or_where() || other_topic);
        return own_question.then(|| WebPlan::Search(reply.query()));
    }
    // "아니 오늘은", "아니 지금은 좀": not then (not "아니 오늘 말고 내일은").
    if reply.out_of.is_empty() && turns_down_marked(text) {
        return None;
    }
    let swapped = reply.unknown() && !reply.out_of.is_empty();
    // "아니 서울 말고" names nothing new: a no.
    if reply.personal || (reply.unknown() && !swapped) || !(reply.has_tokens() || swapped) {
        return None;
    }
    if swapped {
        // Only in place of a subject of that query ("아니 삼성전자 말고 sk하이닉스"
        // after a weather offer names nothing of it: a no).
        if full.personal
            || !reply
                .out_of
                .iter()
                .any(|w| full.others.contains(w) || full.spots.contains(w))
        {
            return None;
        }
        let q = combine(&full, &reply).query();
        return (!q.is_empty()).then_some(WebPlan::Offer(q));
    }
    // "아니 그거 말고 그냥 뉴스", "아니 뉴스만": the topic alone; the subject
    // turned down goes with the rest of the offer.
    let alone = only_topic(text, &reply);
    // A "no" that changes nothing ("아니 오늘" after "박지훈 오늘 뉴스") stays
    // a no - unless it picks ("아니 서울 기준으로": that one, then).
    let chosen = picks(&words_of(&tidy(text)));
    let same = |q: &str| {
        !chosen
            && shown
                .as_deref()
                .is_some_and(|s| terms_of(s, true).query() == q)
    };
    let whole = combine(&full, &reply);
    // "아니 오늘 말고 내일" or "아니 내일" after "삼성전자 오늘 주가": only 오늘
    // is turned down; the rest of the query the user saw stays.
    if shown.is_some()
        && !alone
        && (!reply.out_of.is_empty() || (whole.needs_subject() && whole.unknown()))
    {
        let q = whole.query();
        if !whole.fresh() || same(&q) {
            return None;
        }
        // The user said no to the offer, so its subject is no longer agreed
        // to: a changed query that keeps non-whitelisted words is an Offer
        // (`settle` sends it once record and people words are out).
        return Some(if whole.unknown() {
            WebPlan::Offer(q)
        } else {
            WebPlan::Search(q)
        });
    }
    let m = combine(&full.whitelisted(), &reply);
    if alone && subjectless(&m) {
        return None;
    }
    // A subject's topic whose subject the user never saw as a query: an Offer.
    if shown.is_none()
        && !alone
        && m.needs_subject()
        && !m.unknown()
        && whole.unknown()
        && whole.needs_subject()
    {
        return (!full.personal).then(|| WebPlan::Offer(whole.query()));
    }
    let q = m.query();
    (m.fresh() && !same(&q)).then_some(WebPlan::Search(q))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_yes_does_not_search_half_the_question() {
        let asked = |q: &str| Before {
            asked: true,
            prev_question: Some(q.into()),
            ..Default::default()
        };
        assert_eq!(
            agreed("응", &asked("강남 피부과 가격 비교")),
            Some(WebPlan::Model)
        );
        // Nothing left out, or a topic that stands alone: as before.
        assert_eq!(
            agreed("응", &asked("강남 맛집 가격 비교")),
            Some(WebPlan::Offer("강남 맛집 가격 비교".into()))
        );
        assert_eq!(
            agreed("응", &asked("엄마 병원 가는데 서울 날씨 어때?")),
            Some(WebPlan::Search("서울 날씨".into()))
        );
    }

    #[test]
    fn by_the_hour_is_no_doubt() {
        for t in ["응 시간별로 알려줘", "네 지역별로 검색해줘"] {
            assert_eq!(reply_to_offer(t), Reply::Yes, "{t}");
        }
        for t in ["응 별로 안 내키는데", "별로야", "별로인데"] {
            assert_ne!(reply_to_offer(t), Reply::Yes, "{t}");
        }
    }
}
