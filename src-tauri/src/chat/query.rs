//! The text of a web query.

use super::*;

/// What to do with a web_search the model calls on its own.
#[derive(Debug, PartialEq)]
pub(super) enum ModelSearch {
    /// Send this (every word whitelisted, typed by the user, or in a query
    /// the user saw).
    Go(String),
    /// Words beyond those, personal words the user did not type taken out.
    /// Versions up to 0.4.5 asked first; now it is sent, at most
    /// `MAX_UNVETTED` per answer (`ready_query`, `admit`).
    Offer(String),
    /// Do not search: with the words that must not go out taken out,
    /// nothing worth searching is left.
    Skip,
}

/// Words a person would not type into a search box: "properly", "again",
/// question and guess words, request verbs.
pub(super) const QUERY_NOISE: &[&str] = &[
    "제대로",
    "정확히",
    "정확하게",
    "확실히",
    "확실하게",
    "똑바로",
    "꼼꼼히",
    "자세히",
    "자세하게",
    "다시",
    "새로",
    "재검색",
    "좀",
    "한번",
    "한번더",
    "것",
    "거",
    "듯",
    "같아",
    "같은",
    "같애",
    "기준",
    "기준으로",
    "검색",
    "검색어",
    "따로",
    "please",
    "again",
];

/// The message asks the time or date here and now ("현재 시각", "지금이 몇
/// 시야", "오늘은 무슨 요일이야", "몇 시야?" alone): the app's clock answers
/// that, not a search. Not the time of something ("회의 몇 시 몇 분에
/// 시작해?", "지금 몇 시간 남았어?"), not being free ("지금 시간 없어"),
/// not a word that only starts the same ("시간표", "시간당", "날짜로 된
/// 메모"), and not another country's time ("뉴욕은 지금 몇 시야?"), which
/// the clock here does not tell.
pub(super) fn asks_clock(text: &str) -> bool {
    static ASK: std::sync::OnceLock<&'static regex::Regex> = std::sync::OnceLock::new();
    static ALONE: std::sync::OnceLock<&'static regex::Regex> = std::sync::OnceLock::new();
    // Group 1: the clock word; 2: what is glued to it; 3: the next word.
    let ask = ASK.get_or_init(|| {
        crate::literal_regex(
            r"(?:현재|지금|오늘)(?:이|은|는)?\s*(시각|시간|몇\s*시|날짜|며칠|몇\s*일|몇\s*월|무슨\s*요일)([^\s?？.,!]*)[?？.,!]*(?:\s+([^\s?？.,!]+))?",
        )
    });
    let alone = ALONE.get_or_init(|| {
        crate::literal_regex(
            r"^\s*몇\s*시\s*(?:몇\s*분)?\s*(?:이야|야|예요|에요|지|니|임|인가요|일까|쯤이야|쯤)?\s*[?？.!]*\s*$",
        )
    });
    // After "시간" / "날짜": a particle or nothing ("시간이랑", "날짜는").
    const PARTICLES: &[&str] = &[
        "",
        "이",
        "은",
        "는",
        "을",
        "를",
        "가",
        "이랑",
        "랑",
        "과",
        "와",
        "하고",
        "도",
        "좀",
        "야",
        "이야",
        "이에요",
        "이요",
        "은요",
        "는요",
    ];
    // Next words that make it about something else ("시간 없어", "날짜
    // 메모").
    const ELSE: &[&str] = &[
        "없", "있", "남", "부족", "많", "걸", "괜찮", "돼", "되", "안", "내", "메모", "일정",
        "기록", "파일", "문서",
    ];
    let words = words_of(text);
    if text.contains("시차")
        || words
            .iter()
            .any(|w| ABROAD.contains(&base_word(w).as_str()) || ABROAD.contains(&w.as_str()))
    {
        return false;
    }
    if alone.is_match(text) {
        return true;
    }
    ask.captures_iter(text).any(|c| {
        let word: String = c[1].split_whitespace().collect();
        let glued = c.get(2).map_or("", |m| m.as_str());
        let next = c.get(3).map_or("", |m| m.as_str());
        let after_else = ELSE.iter().any(|e| next.starts_with(e));
        // "오늘 몇 시", "오늘 시간": the time of something today.
        let from_today = c[0].starts_with("오늘");
        match word.as_str() {
            // "지금 몇 시에 가?", "몇 시간", "몇 시부터": not the clock.
            "몇시" => {
                !from_today
                    && !["간", "에", "부터", "까지", "쯤에", "로"]
                        .iter()
                        .any(|s| glued.starts_with(s))
            }
            "시간" => !from_today && PARTICLES.contains(&glued) && !after_else,
            "날짜" => PARTICLES.contains(&glued) && !after_else,
            // "시각장애인", "시각화": not the time ("시각정보" may be).
            "시각" => ![
                "장애",
                "화",
                "디자인",
                "예술",
                "효과",
                "자료",
                "언어",
                "매체",
                "적",
            ]
            .iter()
            .any(|s| glued.starts_with(s)),
            // "며칠째 비 와?", "며칠 동안", "며칠 남았어": how many days. The
            // next word whole: "오늘 며칠이야? 전화해야 돼" asks the date.
            "며칠" | "몇일" => {
                !["째", "간", "동안", "만", "전", "뒤", "후"]
                    .iter()
                    .any(|s| glued.starts_with(s))
                    && !next.starts_with("남")
                    && ![
                        "째",
                        "동안",
                        "전",
                        "전에",
                        "전부터",
                        "뒤",
                        "뒤에",
                        "후",
                        "후에",
                    ]
                    .contains(&next)
            }
            // "몇 월", "무슨 요일".
            _ => true,
        }
    })
}

/// A month or year said from today, with its particle off ("다음달",
/// "작년에"), and how many it is away. None: another word.
fn relative(w: &str, words: &[(&str, i32)]) -> Option<i32> {
    PARTICLES
        .iter()
        .filter_map(|p| w.strip_suffix(p))
        .find_map(|b| words.iter().find(|(name, _)| *name == b))
        .map(|(_, k)| *k)
}

/// The year, month and day of a query's date (`day` or `month` is given):
/// what is left out is taken so that the date is the one nearest `today`
/// ("1월 1일" on December 30 is next year's), a month alone this year's
/// unless one of the two nearest lies across the new year. `month_off`,
/// `year_off`: "다음달", "작년" said with it. None: no such date.
fn full_date(
    (year, month, day): (Option<u32>, Option<u32>, Option<u32>),
    (year_off, month_off): (Option<i32>, Option<i32>),
    today: chrono::NaiveDate,
) -> Option<(i32, u32)> {
    use chrono::{Datelike, Months, NaiveDate};
    let first = today.with_day(1)?;
    let month_at = |k: i32| {
        if k < 0 {
            first.checked_sub_months(Months::new(k.unsigned_abs()))
        } else {
            first.checked_add_months(Months::new(k.unsigned_abs()))
        }
    };
    let year = year
        .map(|y| y as i32)
        .or(year_off.map(|k| today.year() + k));
    let on = |y: i32, m: u32| day.and_then(|d| NaiveDate::from_ymd_opt(y, m, d));
    match (year, month) {
        (Some(y), Some(m)) => Some((y, m)),
        (None, Some(m)) if day.is_some() => {
            let near = [-1, 0, 1].into_iter();
            let near = near.filter_map(|k| on(today.year() + k, m));
            nearest_day(near, today).map(|d| (d.year(), m))
        }
        (None, Some(m)) => {
            let (m0, now) = (m as i32, today.month() as i32);
            let k = if m0 + 12 - now <= 2 {
                1
            } else if now + 12 - m0 <= 2 {
                -1
            } else {
                0
            };
            Some((today.year() + k, m))
        }
        (_, None) => {
            if let Some(k) = month_off {
                let at = month_at(k)?;
                return Some((year.unwrap_or(at.year()), at.month()));
            }
            if year.is_some() {
                return None;
            }
            let near = [-1, 0, 1].into_iter().filter_map(month_at);
            let near = near.filter_map(|mo| on(mo.year(), mo.month()));
            nearest_day(near, today).map(|d| (d.year(), d.month()))
        }
    }
}

/// Most words a query keeps (a full date counts as one).
pub(super) const QUERY_WORDS: usize = 6;

/// `q` written the way a person types it into a search box: the time
/// first, then the place, then the subject ("서울 오늘 날씨" -> "오늘 서울
/// 날씨"); dates in full ("11일", "12/11", "2026-12-11" -> "2026년 12월
/// 11일", the year and month the ones nearest `today` when left out, or the
/// ones "다음달", "내년" say), replacing "오늘" and the like; question, guess and filler words out ("어떨", "제대로",
/// "다시"); numbers the user did not type (`typed`: their messages) out -
/// they came from an earlier search result ("최고기온 13 도"); repeated
/// words once; at most `QUERY_WORDS` words.
pub(super) fn natural_query(q: &str, typed: &str, today: chrono::NaiveDate) -> String {
    use chrono::Datelike;
    let mut typed_numbers = digit_groups(&spell_dates(typed));
    // "1,500달러" is 1500 in a query (`words_of`), not 1 and 500.
    typed_numbers.extend(words_of(typed).iter().flat_map(|w| digit_groups(w)));
    // `typed` starts with the message being answered.
    let first = typed.lines().next().unwrap_or("");
    let clock_asked = asks_clock(first);
    let near = if clock_asked {
        clock_near(first)
    } else {
        Vec::new()
    };
    let (mut year, mut month, mut day) = (None::<u32>, None::<u32>, None::<u32>);
    let (mut times, mut places, mut rest) = (Vec::new(), Vec::new(), Vec::new());
    let mut dropped_number = false;
    const MONTHS: &[(&str, i32)] = &[
        ("다음달", 1),
        ("담달", 1),
        ("이번달", 0),
        ("지난달", -1),
        ("저번달", -1),
    ];
    const YEARS: &[(&str, i32)] = &[("내년", 1), ("올해", 0), ("작년", -1)];
    // "다음 달 3일" -> "다음달 3일" (not "이번 달러 환율").
    let spelled = crate::literal_regex(r"(^|\s)(다음|이번|지난|저번)\s+달($|\s|에|의|은)")
        .replace_all(&spell_dates(q), "${1}${2}달${3}")
        .into_owned();
    let trim = |raw: &str| -> String {
        raw.trim_matches(|c: char| "\"'“”‘’?？!.,~()[]{}".contains(c))
            .to_string()
    };
    // Which parts of a date are written: "다음달", "내년" are part of the
    // date only when they fill in a missing one ("다음달 축제" stays).
    let written: Vec<String> = spelled
        .split_whitespace()
        .filter_map(|raw| {
            let w = trim(raw).to_lowercase();
            date_term(&w).or_else(|| {
                (w.len() == 4 && w.chars().all(|c| c.is_ascii_digit()) && date_word(&w))
                    .then(|| format!("{w}년"))
            })
        })
        .collect();
    let has = |unit: char| written.iter().any(|d| d.ends_with(unit));
    let (mut year_off, mut month_off) = (None::<i32>, None::<i32>);
    for raw in spelled.split_whitespace() {
        let tok = trim(raw);
        let tok = tok.as_str();
        let w = tok.to_lowercase();
        if w.is_empty() {
            continue;
        }
        let after_number = std::mem::take(&mut dropped_number);
        let num_of = |s: &str| s.parse::<u32>().ok();
        // A date in words: kept whatever its numbers (today's date is the
        // model's to add).
        if let Some(d) = date_term(&w) {
            let n = num_of(d.trim_end_matches(['년', '월', '일']));
            if d.ends_with('년') {
                year = year.or(n);
            } else if d.ends_with('월') {
                month = month.or(n);
            } else {
                day = day.or(n);
            }
            continue;
        }
        if w.len() == 4 && w.chars().all(|c| c.is_ascii_digit()) && date_word(&w) {
            year = year.or(num_of(&w));
            continue;
        }
        if let Some(k) = relative(&w, MONTHS).filter(|_| has('일') && !has('월')) {
            month_off = month_off.or(Some(k));
            continue;
        }
        if let Some(k) = relative(&w, YEARS).filter(|_| has('월') && !has('년')) {
            year_off = year_off.or(Some(k));
            continue;
        }
        if QUERY_NOISE.contains(&w.as_str())
            || asking_word(&w)
            || request_word(&w)
            || (clock_asked && clock_word(&w, &near))
        {
            continue;
        }
        // A number the user did not type, and its unit left alone after it.
        if w.chars().any(|c| c.is_ascii_digit())
            && !digit_groups(&w).iter().all(|d| typed_numbers.contains(d))
        {
            dropped_number = true;
            continue;
        }
        if ["도", "℃", "°", "°c", "%", "도씨"].contains(&w.as_str())
            || (after_number && ["원", "달러", "엔", "점", "포인트"].contains(&w.as_str()))
        {
            continue;
        }
        match classify(&w, true) {
            Some(v) => {
                for (k, x) in v {
                    match k {
                        Kind::Time => times.push(x),
                        Kind::Place => places.push(x),
                        _ => rest.push(if x == w { tok.to_string() } else { x }),
                    }
                }
            }
            None if place_form(&w) || district_like(&w) => places.push(tok.to_string()),
            None => rest.push(tok.to_string()),
        }
    }
    let mut out: Vec<String> = Vec::new();
    // A date that does not exist ("2월 31일") as it was said.
    let (y, m) = full_date((year, month, day), (year_off, month_off), today).unwrap_or((
        year.map_or(today.year(), |y| y as i32),
        month.unwrap_or(today.month()),
    ));
    let date = match (year, month, day) {
        (_, _, Some(d)) => Some(format!("{y}년 {m}월 {d}일")),
        (_, Some(_), None) => Some(format!("{y}년 {m}월")),
        (Some(y), None, None) => Some(format!("{y}년")),
        (None, None, None) => None,
    };
    if day.is_some() {
        times.retain(|t| !DAY_WORDS.contains(&t.as_str()));
    }
    out.extend(date);
    for w in times.into_iter().chain(places).chain(rest) {
        if !out.iter().any(|o| o.to_lowercase() == w.to_lowercase()) {
            out.push(w);
        }
    }
    out.truncate(QUERY_WORDS);
    out.join(" ")
}

/// A query made ready to go out with 🌐 on. Never asked about: written the
/// way a person types it (`natural_query`), with words taken out only
/// where they must not or need not go: words from the user's records the
/// user did not type (`leaks`), and pronouns and words for the user's people
/// (`people_word`) where they are noise: a pronoun ("내가"), one the user
/// did not type, or one next to a fresh topic at a place or time ("엄마
/// 서울 날씨" -> "서울 날씨"). Anything else the user typed in the chat
/// stays, names, numbers and words for their people included ("남편 김민준
/// 뉴스 찾아줘" -> "남편 김민준 뉴스", "엄마 선물 추천"). Returns `Go` when
/// every word left is whitelisted, typed or was in a query the user saw,
/// `Offer` when some are not (it may go out, but only `MAX_UNVETTED` such
/// searches per answer), and `Skip` when nothing worth searching is left:
/// record words out and one word or none left ("설화수 영업시간" from the
/// records -> "영업시간"), or only whitelisted words left that ask nothing
/// alone ("엄마 오늘" with "엄마" not typed -> "오늘").
/// Words the message takes out ("김철수 말고") are left out too.
/// `typed`: the message and the user's earlier messages, one per line.
/// `leaks`: words of `natural_query(q, typed, today)` from the records.
pub(super) fn ready_query(
    q: &str,
    typed: &str,
    seen: &[String],
    leaks: &[String],
    today: chrono::NaiveDate,
) -> ModelSearch {
    let q = natural_query(q, typed, today);
    let tokens: Vec<&str> = q.split_whitespace().collect();
    // Date words that only spell out what the message itself says ("다음달
    // 3일" -> "2027년 1월 3일") are the user's, in the records or not.
    let said_date: Vec<String> = words_of(&natural_query(
        typed.lines().next().unwrap_or(""),
        typed,
        today,
    ))
    .into_iter()
    .filter(|w| date_word(w))
    .collect();
    let leaked = |t: &str| {
        words_of(t)
            .iter()
            .any(|w| leaks.contains(w) && !said_date.contains(w))
    };
    // Words the message takes out ("김철수 말고 이영희 뉴스"): typed, but
    // the user asked to leave them out. `typed` starts with the message.
    let taken_out = typed
        .lines()
        .next()
        .map(|l| terms_of(l, true).out_of)
        .unwrap_or_default();
    let unwanted = |t: &str| {
        words_of(t)
            .iter()
            .any(|w| taken_out.contains(&base_word(w)))
    };
    let people = |t: &str| {
        let w = words_of(t);
        !w.is_empty() && w.iter().all(|w| people_word(w))
    };
    let mut by_user = Privacy::default();
    for line in typed.lines() {
        by_user.typed(line);
    }
    // A word for one of the user's people they typed ("엄마" of "엄마한테"),
    // not a pronoun.
    let theirs = |t: &str| {
        words_of(t)
            .iter()
            .all(|w| !pronoun(w) && by_user.said_person(w))
    };
    // Without the people words the query still asks about a fresh topic at
    // a place or time ("엄마 서울 날씨" -> "서울 날씨"): they are noise there.
    let rest: Vec<&str> = tokens
        .iter()
        .copied()
        .filter(|t| !leaked(t) && !unwanted(t) && !people(t))
        .collect();
    let plain = worth_alone(&rest.join(" "));
    let kept: Vec<&str> = tokens
        .iter()
        .copied()
        .filter(|t| !leaked(t) && !unwanted(t) && (!people(t) || (theirs(t) && !plain)))
        .collect();
    let removed = kept.len() < tokens.len();
    // A record word out and one word left ("설화수 영업시간" -> "영업시간"):
    // that word is about the record, and says nothing alone.
    if kept.len() <= 1 && tokens.iter().any(|t| leaked(t)) {
        return ModelSearch::Skip;
    }
    let spelled = |x: &str| Some(natural_query(x, typed, today)).filter(|x| !x.is_empty());
    match vet_model_search(&kept.join(" "), typed, seen) {
        // Only whitelisted words left after taking some out: the same
        // worth rule as `vet_model_search` uses for its own removals.
        ModelSearch::Go(x) if removed && !terms_of(&x, false).unknown() && !worth_alone(&x) => {
            ModelSearch::Skip
        }
        ModelSearch::Go(x) => spelled(&x).map_or(ModelSearch::Skip, ModelSearch::Go),
        ModelSearch::Offer(x) => spelled(&x).map_or(ModelSearch::Skip, ModelSearch::Offer),
        ModelSearch::Skip => ModelSearch::Skip,
    }
}

/// Searches per answer whose words are not all whitelisted or seen
/// (`ModelSearch::Offer`): the app's own (an offer `settle` turned into a
/// search) and the model's together. Versions up to 0.4.5 asked before
/// each; with 🌐 on the user's question counts as asking for one.
pub(super) const MAX_UNVETTED: usize = 1;

/// The query a model search made ready (`ready_query`) sends, if any:
/// `Go` always; `Offer` while `unvetted` (searches of that kind already
/// sent in this answer) is below `MAX_UNVETTED`, counting it; else none.
/// Used by: `answer_with`.
pub(super) fn admit(ready: ModelSearch, unvetted: &mut usize) -> Option<String> {
    match ready {
        ModelSearch::Go(q) => Some(q),
        ModelSearch::Offer(q) if *unvetted < MAX_UNVETTED => {
            *unvetted += 1;
            Some(q)
        }
        ModelSearch::Offer(_) | ModelSearch::Skip => None,
    }
}

/// The app's own plan as it is carried out with 🌐 on: a search goes out
/// written the way a person types it; an offer is never asked about any
/// more - it becomes a search with the words that must not go out taken
/// out (`ready_query`), or is left to the model when nothing worth
/// searching is left. (`WebPlan::Offer` stays in `plan_web` for what it
/// says: the query has words beyond the whitelist.) `leaks`: as for
/// `ready_query`. An offer made a search counts against `MAX_UNVETTED`
/// (`answer_with`).
pub(super) fn settle(
    plan: WebPlan,
    typed: &str,
    seen: &[String],
    leaks: &[String],
    today: chrono::NaiveDate,
) -> WebPlan {
    match plan {
        WebPlan::Search(q) => {
            let q = natural_query(&q, typed, today);
            if q.is_empty() {
                WebPlan::Model
            } else {
                WebPlan::Search(q)
            }
        }
        WebPlan::Offer(q) => match ready_query(&q, typed, seen, leaks, today) {
            ModelSearch::Go(x) | ModelSearch::Offer(x) => WebPlan::Search(x),
            ModelSearch::Skip => WebPlan::Model,
        },
        p => p,
    }
}

/// Whitelisted words left once private ones are out are worth sending only
/// if they still ask about a fresh topic at a place or time ("엄마 서울
/// 날씨" -> "서울 날씨"); "엄마 오늘" is nothing, and "이혼 뉴스" -> "뉴스"
/// or "임신 날씨" -> "날씨" is not what was asked.
pub(super) fn worth_alone(q: &str) -> bool {
    let t = terms_of(q, false);
    !q.trim().is_empty() && t.fresh() && (t.when_or_where() || !t.quals.is_empty())
}

/// How much of a search the model starts is vetted: `Go` when every word
/// is whitelisted (a place, a time, a fresh topic, a date, a filler), was
/// typed by the user in this chat (`text`: their messages, one per line;
/// words a message takes out, "김철수 말고", do not count), or was in a
/// query the user saw and did not turn down (`seen`: `seen_before`, and
/// searches made in this answer). Otherwise personal words and long
/// numbers the user did not type are taken out ("이혼" the model added),
/// and what is left is `Offer`ed, or dropped when it asks nothing.
/// Used by: `ready_query`.
pub(super) fn vet_model_search(query: &str, text: &str, seen: &[String]) -> ModelSearch {
    let rain = rain_or_snow(&tidy(text))
        || seen.iter().any(|s| {
            terms_of(s, true)
                .quals
                .iter()
                .any(|q| q == "비" || q == "눈")
        });
    let seen_words: Vec<String> = seen.iter().flat_map(|s| words_of(s)).collect();
    let mut by_user = Privacy::default();
    for line in text.lines() {
        by_user.typed(line);
    }
    // Also the stem of a word typed with an ending ("결혼" of "결혼한대").
    let typed = |w: &str| {
        by_user.said.contains(w)
            || by_user.said.contains(&bare(w))
            || (w.chars().count() >= 2 && by_user.said.iter().any(|s| s.starts_with(w)))
            || by_user.said_person(w)
    };
    let listed = |w: &str| classify(w, rain).is_some() || place_form(w) || unit_word(w);
    let topic_word = |w: &str| {
        classify(w, rain)
            .is_some_and(|v| v.iter().any(|(k, _)| matches!(k, Kind::Topic | Kind::Qual)))
    };
    // Every word seen, typed, whitelisted, a date or a filler; a figure
    // word ("농도", "헤드라인") only right after a topic.
    let all_ok = |toks: &[&str]| {
        let mut after_topic = false;
        toks.iter().all(|t| {
            if date_token(t) {
                after_topic = false;
                return true;
            }
            words_of(t).iter().all(|w| {
                let good = seen_words.contains(w)
                    || typed(w)
                    || listed(w)
                    || date_word(w)
                    || (FILLERS.contains(&w.as_str()) && !WEB_SITES.contains(&w.as_str()))
                    || (after_topic && TOPIC_TAILS.contains(&w.as_str()));
                after_topic = topic_word(w) || (after_topic && TOPIC_TAILS.contains(&w.as_str()));
                good
            })
        })
    };
    let tokens: Vec<&str> = query
        .split_whitespace()
        .filter(|t| !words_of(t).is_empty())
        .collect();
    if tokens.is_empty() {
        return ModelSearch::Skip;
    }
    if all_ok(&tokens) {
        return ModelSearch::Go(tokens.join(" "));
    }
    let phone = phone_number(query);
    let kept: Vec<&str> = tokens
        .iter()
        .copied()
        .filter(|t| {
            !words_of(t).iter().any(|w| {
                !typed(w)
                    && (personal(w)
                        || personal(&bare(w))
                        || (phone && w.chars().any(|c| c.is_ascii_digit())))
            })
        })
        .collect();
    let q = kept.join(" ");
    if all_ok(&kept) {
        // Only vetted words left: worth sending if the user typed one that
        // is not whitelisted ("김민준"), or if they still ask about a fresh
        // topic at a place or time ("서울 날씨"); "오늘" alone is nothing,
        // and "이혼 뉴스" -> "뉴스" is not what was asked.
        let own = kept
            .iter()
            .flat_map(|t| words_of(t))
            .any(|w| typed(&w) && !listed(&w) && !date_word(&w));
        return if !q.is_empty() && (own || worth_alone(&q)) {
            ModelSearch::Go(q)
        } else {
            ModelSearch::Skip
        };
    }
    ModelSearch::Offer(q)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(s: &str) -> chrono::NaiveDate {
        chrono::NaiveDate::parse_from_str(s, "%Y-%m-%d").unwrap()
    }

    #[test]
    fn a_date_left_open_is_the_nearest_one() {
        for (today, q, want) in [
            (
                "2026-12-30",
                "1월 1일 서울 일출",
                "2027년 1월 1일 서울 일출",
            ),
            ("2026-12-30", "1일 서울 날씨", "2027년 1월 1일 서울 날씨"),
            (
                "2026-12-30",
                "다음달 3일 서울 날씨",
                "2027년 1월 3일 서울 날씨",
            ),
            (
                "2026-12-30",
                "다음 달 3일 서울 날씨",
                "2027년 1월 3일 서울 날씨",
            ),
            (
                "2026-12-30",
                "지난달 3일 서울 날씨",
                "2026년 11월 3일 서울 날씨",
            ),
            (
                "2026-12-30",
                "내년 1월 1일 일출 시간",
                "2027년 1월 1일 일출 시간",
            ),
            (
                "2026-12-30",
                "작년 12월 25일 서울 날씨",
                "2025년 12월 25일 서울 날씨",
            ),
            ("2026-12-30", "2월 축제", "2027년 2월 축제"),
            ("2026-12-30", "6월 축제", "2026년 6월 축제"),
            (
                "2027-01-03",
                "12월 25일 서울 날씨",
                "2026년 12월 25일 서울 날씨",
            ),
            ("2027-01-03", "31일 서울 날씨", "2026년 12월 31일 서울 날씨"),
            ("2027-01-03", "12월 축제", "2026년 12월 축제"),
            // As before.
            ("2026-12-16", "11일 서울 날씨", "2026년 12월 11일 서울 날씨"),
            ("2026-12-16", "12월 축제", "2026년 12월 축제"),
            ("2026-12-16", "2026년 2월 31일 날씨", "2026년 2월 31일 날씨"),
            // No date to complete: kept as typed.
            ("2026-12-30", "내년 최저임금", "내년 최저임금"),
            ("2026-12-30", "다음 달 축제", "다음달 축제"),
            ("2026-12-30", "이번 달러 환율", "이번 달러 환율"),
        ] {
            let once = natural_query(q, q, d(today));
            assert_eq!(once, want, "{q} @{today}");
            assert_eq!(natural_query(&once, q, d(today)), want, "twice: {q}");
        }
    }

    #[test]
    fn a_date_the_message_says_goes_out_whole() {
        let typed = "다음달 3일 서울 날씨 알려줘";
        let mut p = Privacy::default();
        p.typed(typed);
        p.dated(d("2026-12-30"));
        p.read("2027년 1월 3일 병원 예약");
        let q = "다음달 3일 서울 날씨";
        let leaks = p.check(&natural_query(q, typed, d("2026-12-30")));
        assert_eq!(
            ready_query(q, typed, &[], &leaks, d("2026-12-30")),
            ModelSearch::Go("2027년 1월 3일 서울 날씨".into())
        );
    }

    #[test]
    fn numbers_typed_with_separators_are_typed() {
        let today = d("2026-12-16");
        assert_eq!(
            natural_query("1500달러 환율", "인터넷에서 1,500달러 환율 찾아줘", today),
            "1500달러 환율"
        );
        assert_eq!(
            natural_query("16500원 선물", "16,500원 선물 추천", today),
            "16500원 선물"
        );
        assert_eq!(natural_query("16500원 선물", "선물 추천", today), "선물");
    }

    #[test]
    fn words_that_only_start_like_the_clock() {
        for t in [
            "현재 시각장애인 지원 제도 알려줘",
            "현재 시각화 라이브러리 뭐가 좋아?",
            "지금 며칠째 비 오는 거야?",
            "오늘 며칠 남았어?",
            "지금 며칠 동안 비 왔어?",
        ] {
            assert!(!asks_clock(t), "{t}");
        }
        for t in [
            "현재 시각 알려줘",
            "현재 시각정보",
            "오늘 며칠이야? 전화해야 돼",
            "오늘이 며칠이야?",
            "오늘 몇 월이야?",
        ] {
            assert!(asks_clock(t), "{t}");
        }
    }

    #[test]
    fn a_word_like_a_pronoun_stays_in_the_query() {
        let today = d("2026-12-16");
        assert_eq!(
            ready_query("손흥민 나이", "손흥민 몇 살이야? 검색해줘", &[], &[], today),
            ModelSearch::Offer("손흥민 나이".into())
        );
        assert_eq!(
            ready_query("남자 내의 추천", "남자 내의 추천해줘", &[], &[], today),
            ModelSearch::Go("남자 내의 추천".into())
        );
    }
}
