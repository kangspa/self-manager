//! The search words of a message.

use super::*;

/// What a message asks about, word by word: whitelisted words by kind, and
/// the other words that name something (particles off). Fillers, yes and no
/// words, request verbs and grammar words are left out; personal words are
/// left out and noted (unless `keep_all`: a query the user already saw).
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Terms {
    pub(super) places: Vec<String>,
    pub(super) times: Vec<String>,
    pub(super) quals: Vec<String>,
    pub(super) topics: Vec<String>,
    pub(super) parts: Vec<String>,
    /// Words the whitelist does not know (a subject such as "삼성전자").
    pub(super) others: Vec<String>,
    /// Unknown words that look like a district, station or mountain
    /// ("강남구", "서울역", "한라산"): not whitelisted, but they take a place's slot.
    pub(super) spots: Vec<String>,
    /// Words the message takes out ("서울 말고").
    pub(super) out_of: Vec<String>,
    /// Whitelisted words the message uses as a person's name ("진주가
    /// 아파서", "세종이랑 오늘"): never whitelisted in a search for it.
    pub(super) names: Vec<String>,
    /// A personal word (family, health, own deeds, a name-like use) was seen.
    pub(super) personal: bool,
    /// Rain or snow is asked about.
    pub(super) rain: bool,
    /// A topic is asked "too" ("미세먼지도", "같이 알려줘"): in a yes it is
    /// added to the offered topic, not swapped for it.
    pub(super) also: bool,
}

pub(super) fn push(v: &mut Vec<String>, w: String) {
    if !v.contains(&w) {
        v.push(w);
    }
}

impl Terms {
    pub(super) fn slot(&mut self, k: Kind) -> &mut Vec<String> {
        match k {
            Kind::Place => &mut self.places,
            Kind::Time => &mut self.times,
            Kind::Qual => &mut self.quals,
            Kind::Topic => &mut self.topics,
            Kind::Part => &mut self.parts,
        }
    }

    /// Any whitelisted word (words taken out, "서울 말고", do not count).
    pub(super) fn has_tokens(&self) -> bool {
        !(self.places.is_empty()
            && self.times.is_empty()
            && self.quals.is_empty()
            && self.topics.is_empty()
            && self.parts.is_empty())
    }

    /// Nothing to change a query by: no whitelisted, unknown or taken-out word.
    pub(super) fn is_empty(&self) -> bool {
        !self.has_tokens() && !self.unknown() && self.out_of.is_empty()
    }

    /// Names a place or a time.
    pub(super) fn when_or_where(&self) -> bool {
        !self.places.is_empty() || !self.times.is_empty()
    }

    pub(super) fn game(&self) -> bool {
        (self.quals.iter().any(|q| SPORTS.contains(&q.as_str()))
            || self.parts.iter().any(|p| p == "경기"))
            && self.parts.iter().any(|p| GAME_PARTS.contains(&p.as_str()))
    }

    /// About a fresh, public topic: a topic word, rain or snow, a game's
    /// result, transit news, or traffic at a place or time.
    pub(super) fn fresh(&self) -> bool {
        !self.topics.is_empty()
            || self.quals.iter().any(|q| q == "비" || q == "눈")
            || self.game()
            || (self.quals.iter().any(|q| TRANSIT.contains(&q.as_str()))
                && self
                    .parts
                    .iter()
                    .any(|p| TRANSIT_PARTS.contains(&p.as_str())))
            || (self.quals.iter().any(|q| TRAFFIC.contains(&q.as_str())) && self.when_or_where())
    }

    /// Asks about a topic or what a topic is about (not only a place or a
    /// time with a subject: "비트코인 오늘", "서울 지금").
    pub(super) fn has_topic(&self) -> bool {
        self.fresh() || !self.topics.is_empty() || !self.quals.is_empty()
    }

    /// The topic is about a subject (a stock, a team): with a personal
    /// subject a search without it means nothing.
    pub(super) fn needs_subject(&self) -> bool {
        self.topics
            .iter()
            .any(|t| SUBJECT_TOPICS.contains(&t.as_str()))
            || (self.topics.is_empty() && self.game())
    }

    /// Words the whitelist does not know are in it.
    pub(super) fn unknown(&self) -> bool {
        !self.others.is_empty() || !self.spots.is_empty()
    }

    /// Every word that would go into the query.
    pub(super) fn words(&self) -> Vec<String> {
        [
            &self.places,
            &self.spots,
            &self.others,
            &self.times,
            &self.quals,
            &self.topics,
            &self.parts,
        ]
        .into_iter()
        .flatten()
        .cloned()
        .collect()
    }

    /// Only the whitelisted words.
    pub(super) fn whitelisted(&self) -> Terms {
        Terms {
            others: Vec::new(),
            spots: Vec::new(),
            ..self.clone()
        }
    }

    /// The query: places, subject words, times, then the topic
    /// ("서울 오늘 날씨", "삼성전자 오늘 주가"); rain or snow asks for the weather.
    pub(super) fn query(&self) -> String {
        let mut v: Vec<String> = Vec::new();
        for w in [
            &self.places,
            &self.spots,
            &self.others,
            &self.times,
            &self.quals,
            &self.topics,
            &self.parts,
        ]
        .into_iter()
        .flatten()
        {
            push(&mut v, w.clone());
        }
        let weather = [
            "날씨",
            "예보",
            "일기예보",
            "기상예보",
            "강수",
            "강수확률",
            "강수량",
        ];
        if self.quals.iter().any(|q| q == "비" || q == "눈")
            && !self.topics.iter().any(|t| weather.contains(&t.as_str()))
        {
            v.push("날씨".into());
        }
        v.join(" ")
    }
}

/// An unknown word shaped like a district, station or mountain ("강남구",
/// "서울역", "한라산") - never whitelisted; only where a place would go. Not
/// 면: "짜장면" and "늦으면" are far more common than a township.
pub(super) fn district_like(w: &str) -> bool {
    w.chars().count() >= 3
        && w.chars().all(char::is_alphanumeric)
        && ["구", "군", "역", "읍", "시", "산", "섬"]
            .iter()
            .any(|e| w.ends_with(e))
}

/// The kind of a topic: 0 weather (a place goes with it), then news, a
/// subject's price, market indices, exchange rates, oil, gold.
pub(super) fn topic_kind(t: &str) -> u8 {
    if WEATHER.iter().any(|w| t.starts_with(w)) {
        0
    } else if t.starts_with("뉴스") || t.starts_with("속보") {
        1
    } else if t == "주가" || t.starts_with("시세") {
        2
    } else if ["코스피", "코스닥", "나스닥", "다우", "증시", "주가지수"]
        .iter()
        .any(|w| t.starts_with(w))
    {
        3
    } else if t.starts_with("환율") {
        4
    } else if t.starts_with("유가") || t.starts_with("기름값") {
        5
    } else {
        6
    }
}

/// The kind of a qualifier, so a new one replaces the old of its kind.
pub(super) fn qual_group(q: &str) -> u8 {
    if CURRENCIES.contains(&q) {
        0
    } else if SPORTS.contains(&q) {
        1
    } else if TRANSIT.contains(&q) {
        2
    } else if SCOPES.contains(&q) {
        3
    } else {
        4
    }
}

/// Reads `text` into `Terms`. With `keep_all` (a query the user already saw
/// or agreed to), personal and unknown words stay as subject words.
pub(super) fn terms_of(text: &str, keep_all: bool) -> Terms {
    terms_in(text, keep_all, false)
}

/// `terms_of`; with `keep_typed`, health, money and life-event words the user
/// typed stay as subject words too ("인터넷에서 강남 피부과 추천 검색해줘"),
/// but not words for people, own deeds and numbers.
pub(super) fn terms_in(text: &str, keep_all: bool, keep_typed: bool) -> Terms {
    let tidy_text = tidy(text);
    let rain = rain_or_snow(&tidy_text);
    let raw = words_of(&tidy_text);
    // In a query already shown, 비 and 눈 are rain and snow only beside a
    // weather word ("내일 비 날씨"); "가수 비 오늘 뉴스" and "눈 건강
    // 영양제" keep them as the words they are.
    let as_rain = if keep_all {
        raw.iter().any(|w| {
            classify(w, false).is_some_and(|v| {
                v.iter()
                    .any(|(k, x)| *k == Kind::Topic && WEATHER.contains(&x.as_str()))
            })
        })
    } else {
        rain
    };
    let also = raw
        .iter()
        .any(|w| ["같이", "함께", "그리고", "까지"].contains(&w.as_str()));
    let phone = phone_number(&tidy_text);
    let mut t = Terms {
        rain,
        also,
        ..Default::default()
    };
    // In a personal message, "경주랑 데이트" or "수원이랑 약속" is a person.
    let personal_msg = !keep_all && (phone || raw.iter().any(|w| personal(w)));
    let hurry = |n: Option<&String>| {
        n.is_some_and(|n| ["바로", "당장", "당장은", "빨리", "얼른"].contains(&n.as_str()))
    };
    // The kind of the word before (a figure word counts only after a topic).
    let mut prev_kind: Option<Kind> = None;
    // The word after a guess ending ("것" of "추울 것 같아") is grammar too.
    let mut after_guess = false;
    let mut i = 0;
    while i < raw.len() {
        let at = i;
        i += 1;
        let before_kind = prev_kind.take();
        let mut w = raw[at].clone();
        if std::mem::take(&mut after_guess) && !keep_all {
            continue;
        }
        // "이번 주", "다음 주는" -> one time word.
        if ["이번", "다음", "담", "요번"].contains(&w.as_str()) {
            if let Some(n) = raw.get(at + 1) {
                let joined = format!("{w}{n}");
                if classify(&joined, false).is_some_and(|v| v.len() == 1 && v[0].0 == Kind::Time) {
                    w = joined;
                    i += 1;
                }
            }
        }
        if !keep_all && personal(&w) {
            t.personal = true;
            if !keep_typed
                || people_word(&w)
                || DEEDS.contains(&w.as_str())
                || w.chars().any(|c| c.is_ascii_digit())
            {
                continue;
            }
        }
        let swap_word = SWAPS.contains(&w.as_str());
        let unlisted = classify(&w, as_rain).is_none();
        // "사도 될까", "1000달러면 얼마야": a condition, not a subject.
        let condition = unlisted
            && !keep_all
            && ((w.ends_with('도') || w.ends_with('면'))
                && raw
                    .get(at + 1)
                    .is_some_and(|n| ["될", "돼", "되", "괜찮"].iter().any(|k| n.starts_with(k)))
                || (w.ends_with('면') && w.chars().any(|c| c.is_ascii_digit())));
        // "구글 검색해줘": the web, not the company.
        let site_noun = WEB_SITES.contains(&w.as_str())
            && raw
                .get(at + 1)
                .is_some_and(|n| n.starts_with("검색") || search_verb(n).is_some());
        // "010 1234 5678": a phone number in groups.
        if !keep_all && phone && w.starts_with(|c: char| c.is_ascii_digit()) {
            t.personal = true;
            continue;
        }
        let skip = swap_word
            || site_noun
            || FILLERS.contains(&w.as_str())
            || (unlisted && FILLERS.contains(&bare(&w).as_str()))
            || NO_WORDS.contains(&w.as_str())
            || is_yes_word(&w)
            || request_word(&w)
            || (rain && RAIN_VERBS.contains(&w.as_str()))
            || condition
            || (!keep_all && (verbish(&w) || predicate(&w)) && unlisted)
            // "간대", "가는데": going, not a subject.
            || (!keep_all && unlisted && GO_DO.contains(&w.as_str()))
            // "지금 당장", "바로 지금": right away, not a time to search for.
            || (!keep_all && w == "지금" && (hurry(raw.get(at + 1)) || (at > 0 && hurry(raw.get(at - 1)))))
            // "어떨", "어떨지", "어땠어": how it is, asked.
            || (!keep_all && unlisted && asking_word(&w));
        if skip {
            continue;
        }
        // "추울 것 같아", "더울 거야", "좋을 듯": a guess, not a subject.
        if !keep_all && unlisted && guess_form(&w, raw.get(at + 1), raw.get(at + 2)) {
            after_guess = true;
            continue;
        }
        // "11일", "12월에", "2026년": a date is a time - except in a personal
        // message ("엄마 생일 3월 15일"), where it is the user's own.
        if unlisted {
            if let Some(d) = date_term(&w) {
                if personal_msg {
                    t.personal = true;
                } else if raw.get(at + 1).is_some_and(|n| swap_next(&w, n)) {
                    push(&mut t.out_of, d);
                } else {
                    push(&mut t.times, d);
                }
                prev_kind = Some(Kind::Time);
                continue;
            }
        }
        // "진주한테", "세종에게": a person (a place does not take these).
        if !keep_all {
            let stem = TO_PERSON
                .iter()
                .find_map(|p| w.strip_suffix(p))
                .filter(|s| !s.is_empty());
            if let Some(toks) = stem.and_then(|s| classify(s, as_rain)).filter(|v| {
                v.iter()
                    .any(|(k, x)| *k == Kind::Place || NAME_LIKE.contains(&x.as_str()))
            }) {
                for (_, v) in toks {
                    push(&mut t.names, v);
                }
                t.personal = true;
                continue;
            }
        }
        // A swap word glued on: "서울말고" takes 서울 out, "서울뿐만아니라"
        // keeps it.
        let glued = SWAPS
            .iter()
            .find_map(|s| w.strip_suffix(s).filter(|b| !b.is_empty()));
        let swapped = swap_cut(&w).is_some() || raw.get(at + 1).is_some_and(|n| swap_next(&w, n));
        let word = glued.unwrap_or(&w);
        // "이번 주가 바쁘다", "2주가 지나서": a week, not a stock price.
        let week = word.starts_with("주가")
            && at > 0
            && (WEEK_LEADS.contains(&raw[at - 1].as_str())
                || raw[at - 1].ends_with(|c: char| c.is_ascii_digit()));
        if week {
            continue;
        }
        match classify(word, as_rain) {
            Some(toks) => {
                let comes_with = ["이랑", "랑", "하고", "와", "과"]
                    .iter()
                    .any(|p| word.ends_with(p));
                // "진주랑 같이 가": someone to go with.
                let with = comes_with
                    && raw
                        .get(at + 1)
                        .is_some_and(|n| ["같이", "함께"].contains(&n.as_str()));
                let life = raw
                    .get(at + 1)
                    .is_some_and(|n| NAME_NEXT.iter().any(|k| n.starts_with(k)))
                    || (personal_msg
                        && (comes_with || ["한테", "에게"].iter().any(|p| word.ends_with(p))));
                // "세종이랑 오늘 날씨", "진주와 내일 부산": someone, unless another
                // place or topic follows ("서울이랑 부산", "날씨랑 미세먼지").
                let listed_next = raw
                    .get(at + 1)
                    .and_then(|n| classify(n, as_rain))
                    .is_some_and(|v| v.iter().any(|(k, _)| *k != Kind::Time));
                let marked = |ps: &[&str]| {
                    toks.len() == 1
                        && ps
                            .iter()
                            .any(|p| word.strip_suffix(p) == Some(toks[0].1.as_str()))
                };
                // The first word after it that is not a time, a place or
                // "어디", and whether a place or "어디" (where to go) came first.
                let mut dest = false;
                let next_act = raw[at + 1..].iter().find(|n| {
                    let kinds = classify(n, as_rain);
                    let time_or_place = kinds.as_ref().is_some_and(|v| {
                        v.iter().all(|(k, _)| matches!(k, Kind::Time | Kind::Place))
                    });
                    if (time_or_place
                        && kinds
                            .as_ref()
                            .is_some_and(|v| v.iter().any(|(k, _)| *k == Kind::Place)))
                        || n.starts_with("어디")
                    {
                        dest = true;
                    }
                    !(time_or_place || n.starts_with("어디"))
                });
                let goes = |n: &String| {
                    GO_DO.contains(&n.as_str()) || NAME_NEXT.iter().any(|k| n.starts_with(k))
                };
                // "진주가 내일 부산 가는데", "강수가 해고됐대": the one who goes or
                // does; "진주는 내일 부산 가" (somewhere else); "진주를 오늘
                // 만나는데": the one met.
                let acts = (marked(&["이", "가"])
                    && next_act.is_some_and(|n| personal(n) || goes(n)))
                    || (marked(&["은", "는"])
                        && next_act.is_some_and(|n| {
                            NAME_NEXT.iter().any(|k| n.starts_with(k))
                                || (dest && GO_DO.contains(&n.as_str()))
                        }))
                    || (marked(&["을", "를"])
                        && next_act.is_some_and(|n| {
                            NAME_NEXT.iter().chain(MEET).any(|k| n.starts_with(k))
                        }));
                // "진주야 오늘 날씨 어때": called by name.
                let vocative = at == 0 && raw.len() > 1 && marked(&["야"]);
                // "진주 님", "세종 씨"; "진주 언니", "내 친구 진주": a given name
                // with a title, or after a word for a person.
                let given = toks.len() == 1 && GIVEN_NAMES.contains(&toks[0].1.as_str());
                let title = |n: &String, list: &[&str]| {
                    list.iter().any(|ti| {
                        n == ti
                            || n.strip_prefix(ti)
                                .is_some_and(|r| PERSONAL_TAILS.contains(&r))
                    })
                };
                let honored = raw
                    .get(at + 1)
                    .is_some_and(|n| title(n, &["님", "씨"]) || (given && title(n, TITLES)));
                let after_person = given && at > 0 && PEOPLE.contains(&raw[at - 1].as_str());
                // Only places and topic words that are also given names can be a person here.
                let name_like = toks
                    .iter()
                    .any(|(k, v)| *k == Kind::Place || NAME_LIKE.contains(&v.as_str()));
                let named = !keep_all
                    && toks.iter().any(|(k, _)| *k != Kind::Time)
                    && (with
                        || life
                        || (name_like
                            && ((comes_with && !listed_next) || acts || vocative || honored))
                        || after_person);
                if named {
                    for (_, v) in &toks {
                        push(&mut t.names, v.clone());
                    }
                    if with || life || personal_msg {
                        // "진주가 아파서", "강수랑 병원": a person in the user's
                        // life; left out, like other personal words.
                        t.personal = true;
                    } else {
                        // A name the whitelist does not know: makes the query an
                        // Offer (`settle` sends it once record words are out).
                        push(
                            &mut t.others,
                            toks.iter().map(|(_, v)| v.as_str()).collect::<String>(),
                        );
                    }
                    continue;
                }
                // "미세먼지도": that topic too.
                if toks.iter().any(|(k, v)| *k == Kind::Topic && v != word)
                    && (word.ends_with('도') || word.ends_with("도요"))
                {
                    t.also = true;
                }
                prev_kind = toks.last().map(|(k, _)| *k);
                for (k, v) in toks {
                    if swapped {
                        push(&mut t.out_of, v);
                    } else {
                        push(t.slot(k), v);
                    }
                }
            }
            None => {
                let b = bare(word);
                if swapped {
                    push(&mut t.out_of, b);
                } else if TOPIC_TAILS.contains(&b.as_str())
                    && matches!(before_kind, Some(Kind::Topic | Kind::Qual))
                {
                    // "미세먼지 농도", "프로야구 순위".
                    push(&mut t.parts, b);
                } else if district_like(&b) {
                    push(&mut t.spots, b);
                } else if !b.is_empty() {
                    push(&mut t.others, b);
                }
            }
        }
    }
    t
}

/// The message asks something or asks for something, rather than saying
/// something: a question mark, a request or question ending ("어때",
/// "알려줘", "올까", "얼마야"), or a bare topic ("오늘 서울 날씨"). "오늘
/// 날씨 좋다", "날씨 때문에 우울해", "뉴스 보기 싫어" only say something.
pub(super) fn asks(text: &str) -> bool {
    let t = tidy(text);
    if t.contains(['?', '？']) {
        return true;
    }
    let words = words_of(&t);
    let Some(last) = words.last() else {
        return false;
    };
    // "추우니까", "좋구나" say why or what is felt; "어떻습니까" asks.
    let because = ["니까", "니까요"]
        .iter()
        .find_map(|e| last.strip_suffix(e))
        .is_some_and(|s| s.chars().last().and_then(jong) != Some(17));
    if because || last.ends_with("구나") {
        return false;
    }
    // "비 와" asks; "강수가 집에 와" says; "비 온대" passes on what was said.
    let rain_ask =
        rain_or_snow(&t) && RAIN_VERBS.contains(&last.as_str()) && !last.starts_with("온대");
    classify(last, true).is_some()
        || rain_ask
        || ASK_ENDS.iter().any(|e| last.ends_with(e))
        || request_word(last)
        || ["검색", "조회"].contains(&last.as_str())
        || TOPIC_TAILS.contains(&bare(last).as_str())
}

/// Endings of a last word that asks ("어때", "올까", "알려줘", "얼마야").
pub(super) const ASK_ENDS: &[&str] = &[
    "까",
    "까요",
    "니",
    "냐",
    "나요",
    "나",
    "래",
    "래요",
    "줘",
    "줘요",
    "주세요",
    "주라",
    "줄래",
    "어때",
    "어때요",
    "는지",
    "을지",
    "던가",
    "는가",
    "인가",
    "가요",
    "봐",
    "봐요",
    "볼래",
    "알려",
    "궁금",
    "궁금해",
    "궁금해요",
    "얼마",
    "얼마야",
    "얼마예요",
    "얼마에요",
    "뭐야",
    "몇도",
    "몇도야",
    "어떻게",
    "어떤지",
    "어떄",
    "있어",
    "있어요",
    "있나",
    "ㄱㄱ",
    "몇이야",
    "몇이에요",
    "몇이지",
    "어디쯤이야",
];

/// The message says something rather than asks: "내일도 그래", "오늘 날씨
/// 좋다" (no question mark, and its last word is a statement or a verb form
/// that does not ask).
pub(super) fn states(text: &str) -> bool {
    let t = tidy(text);
    if t.contains(['?', '？']) {
        return false;
    }
    let words = words_of(&t);
    let Some(last) = words.last() else {
        return false;
    };
    STATEMENTS.contains(&last.as_str())
        || (!asks(text) && verbish(last) && classify(last, true).is_none())
}

/// The message has a verb beyond fillers, requests and rain verbs ("주가는
/// 왜 떨어져?", "오늘 날씨 좋다"): it says or asks something more than
/// places, times and topics.
pub(super) fn has_verb(text: &str) -> bool {
    let t = tidy(text);
    let rain = rain_or_snow(&t);
    words_of(&t).iter().any(|w| {
        let quiet = FILLERS.contains(&w.as_str())
            || FILLERS.contains(&bare(w).as_str())
            || request_word(w)
            || is_yes_word(w)
            || NO_WORDS.contains(&w.as_str())
            || (rain && RAIN_VERBS.contains(&w.as_str()));
        !quiet && classify(w, rain).is_none() && (verbish(w) || predicate(w))
    })
}

/// In a personal message, the fresh topic is what is asked: nothing but
/// fillers and request words follow its last whitelisted word, and at most
/// a question word ends it ("엄마 병원 가는데 서울 날씨 어때?"). "오늘
/// 날씨 좋아서 남편이랑 나가볼까" and "날씨가 오늘 추운데 엄마 수술 잘
/// 될까" ask about something else.
pub(super) fn topic_is_asked(text: &str) -> bool {
    let t = tidy(text);
    let rain = rain_or_snow(&t);
    let raw = words_of(&t);
    let Some(i) = raw
        .iter()
        .rposition(|w| !personal(w) && classify(w, rain).is_some())
    else {
        return false;
    };
    let tail = &raw[i + 1..];
    tail.iter().enumerate().all(|(j, w)| {
        let empty = FILLERS.contains(&w.as_str())
            || FILLERS.contains(&bare(w).as_str())
            || request_word(w)
            || (rain && RAIN_VERBS.contains(&w.as_str()))
            || TOPIC_TAILS.contains(&bare(w).as_str())
            // "날씨가 어떨 것 같아?": asked how it will be.
            || asking_word(w)
            || ["같아", "같아요", "같애", "같니", "같은데"].contains(&w.as_str());
        // "좋으래", "춥대": passed on, not asked.
        let told = STATEMENTS.contains(&w.as_str())
            || ["으래", "대", "대요", "더라", "던데", "다던데"]
                .iter()
                .any(|e| w.ends_with(e));
        empty
            || (j + 1 == tail.len()
                && !personal(w)
                && !told
                && ASK_ENDS.iter().any(|e| w.ends_with(e)))
    })
}

/// A word as it would go into a query: a whitelisted word without its
/// particle ("서울로" -> "서울"), else `bare`.
/// Used by: `Privacy::typed` (words the message takes out).
pub(super) fn base_word(w: &str) -> String {
    match classify(w, true) {
        Some(v) if v.len() == 1 => v[0].1.clone(),
        _ => bare(w),
    }
}

/// `base` (the query offered or searched) changed by a follow-up: what the
/// follow-up takes out goes, and its places, times, topics and subject words
/// replace those of `base`; a currency, sport or transit word replaces the
/// one of its kind ("엔화는?" after a dollar rate). A follow-up that is a
/// whole question of its own ("부산 날씨 알려줘") stands alone.
pub(super) fn combine(base: &Terms, reply: &Terms) -> Terms {
    combine_with(base, reply, true)
}

/// `combine`; with `!replace`, the reply's subject words are added to the
/// base's instead of replacing them (a yes that adds detail: "응 근처로").
pub(super) fn combine_with(base: &Terms, reply: &Terms, replace: bool) -> Terms {
    // A yes that asks for a topic of the same kind too ("응 미세먼지도"
    // after the weather): added to the offered one.
    let adds = !replace
        && reply.also
        && !reply.topics.is_empty()
        && reply
            .topics
            .iter()
            .all(|t| base.topics.iter().any(|b| topic_kind(b) == topic_kind(t)));
    if reply.fresh() && reply.when_or_where() && !adds {
        return reply.clone();
    }
    let mut m = base.clone();
    for v in [
        &mut m.places,
        &mut m.spots,
        &mut m.times,
        &mut m.quals,
        &mut m.topics,
        &mut m.parts,
        &mut m.others,
    ] {
        v.retain(|w| !reply.out_of.contains(w));
    }
    let weather = !base.topics.is_empty() && base.topics.iter().all(|t| topic_kind(t) == 0);
    // "비 와?" after a stock price or "제주도 맛집": a switch to the weather.
    // Only the place and the time carry over.
    if reply.topics.is_empty() && reply.quals.iter().any(|q| q == "비" || q == "눈") && !weather {
        m.others.clear();
        m.topics.clear();
        m.parts.clear();
        m.quals.clear();
    }
    // A topic of another kind ("환율은?" after the weather, "날씨는?" after
    // "제주도 맛집"): only the time carries over, and the place only to the
    // weather. Two subject topics share the subject ("삼성전자 주가" ->
    // "뉴스는?").
    if !reply.topics.is_empty()
        && !adds
        && reply
            .topics
            .iter()
            .any(|t| !base.topics.iter().any(|b| topic_kind(b) == topic_kind(t)))
    {
        let subjects = |v: &[String]| v.iter().all(|t| SUBJECT_TOPICS.contains(&t.as_str()));
        // "주가는?" after "삼성전자 신제품" keeps 삼성전자.
        if !(subjects(&base.topics) && subjects(&reply.topics)) {
            m.others.clear();
        }
        // "뉴스는?" after "제주도 맛집": news about what was searched, place and all.
        let about_it = base.topics.is_empty() && subjects(&reply.topics) && !reply.unknown();
        if !about_it && !reply.topics.iter().all(|t| topic_kind(t) == 0) {
            m.places.clear();
            m.spots.clear();
        }
        m.quals.clear();
        m.parts.clear();
    }
    // "달러는?", "교통은?", "야구는?" after another fresh topic: the old
    // topic and subject go; "달러" asks for the exchange rate, and the place
    // stays only for transit after the weather.
    let new_group = reply
        .quals
        .iter()
        .map(|q| qual_group(q))
        .find(|g| *g <= 2 && !base.quals.iter().any(|b| qual_group(b) == *g));
    // In a yes it only moves the offered query ("응 달러로" after a coin
    // price), unless that was the weather.
    if let Some(g) =
        new_group.filter(|_| reply.topics.is_empty() && !reply.rain && (replace || weather))
    {
        // The exchange rate already, or a price asked in dollars.
        if !(g == 0 && base.topics.iter().any(|t| matches!(topic_kind(t), 2 | 4))) {
            // The old topic's words go, currencies and sports too ("축구
            // 결과는?" after a dollar rate is not about dollars).
            m.topics.clear();
            m.others.clear();
            m.parts.clear();
            m.quals.clear();
            if g == 0 {
                m.topics.push("환율".into());
            }
            if !(g == 2 && weather) {
                m.places.clear();
                m.spots.clear();
            }
        }
    }
    // A new place replaces the old place and spot; a spot alone narrows the
    // place ("서울" + "강남구는?" -> "서울 강남구").
    if !reply.places.is_empty() {
        m.places = reply.places.clone();
        m.spots.clear();
    }
    if !reply.spots.is_empty() {
        m.spots = reply.spots.clone();
    }
    if !reply.times.is_empty() {
        m.times = reply.times.clone();
    }
    if replace && !reply.others.is_empty() {
        m.others.clear();
    }
    for w in &reply.others {
        push(&mut m.others, w.clone());
    }
    if adds {
        for t in &reply.topics {
            push(&mut m.topics, t.clone());
        }
    } else if !reply.topics.is_empty() {
        m.topics = reply.topics.clone();
        // "미세먼지는?" after "서울 오늘 비 날씨": the rain goes with the old topic.
        if !reply.rain {
            m.quals.retain(|q| q != "비" && q != "눈");
        }
    }
    for q in &reply.quals {
        let g = qual_group(q);
        m.quals.retain(|x| qual_group(x) != g);
    }
    for q in &reply.quals {
        push(&mut m.quals, q.clone());
    }
    for p in &reply.parts {
        push(&mut m.parts, p.clone());
    }
    m.rain |= reply.rain;
    m.personal = reply.personal;
    m
}

/// The query for a search the user asked for: the earlier `topic` (a query
/// the user saw) changed by `reply` (`combine`).
/// "오늘 날씨" + "응, 서울 기준으로 다시 알려줘" -> "서울 오늘 날씨".
#[cfg(test)]
pub(super) fn build_query(topic: &str, reply: &str) -> String {
    combine(&terms_of(topic, true), &terms_of(reply, false)).query()
}
