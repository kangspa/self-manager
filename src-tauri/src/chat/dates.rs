//! Korean dates and periods in a message.

use super::*;

/// A span of days, first and last included.
pub(super) type Days = (chrono::NaiveDate, chrono::NaiveDate);

/// A part of a month at the start of `after` ("초", "중순", "말에"):
/// (its length in bytes, first day, last day; 31 for the month's end).
/// `ends`: whether a typed word ended that many bytes in ("11월 말 지출", not
/// "11월 말고"), which the joined text alone does not tell.
pub(super) fn month_part(after: &str, ends: impl Fn(usize) -> bool) -> Option<(usize, u32, u32)> {
    [
        ("초순", 1, 10),
        ("상순", 1, 10),
        ("중순", 11, 20),
        ("하순", 21, 31),
        ("말일", 31, 31),
        ("마지막날", 31, 31),
        ("첫날", 1, 1),
        ("초중순", 1, 20),
        ("중하순", 11, 31),
        ("월초", 1, 10),
        ("월말", 21, 31),
        ("첫째주", 1, 7),
        ("첫주", 1, 7),
        ("둘째주", 8, 14),
        ("셋째주", 15, 21),
        ("넷째주", 22, 28),
        ("다섯째주", 29, 31),
        ("마지막주", 25, 31),
        ("초", 1, 10),
        ("말", 21, 31),
    ]
    .iter()
    .find(|(p, _, _)| {
        after
            .strip_prefix(p)
            .is_some_and(|r| date_end(r) || ends(p.len()))
    })
    .map(|(p, lo, hi)| (p.len(), *lo, *hi))
}

/// A word that is only a part of a month ("초에", "중순", "말부터") or a
/// time of day ("7시", "5시간", "30분"): read by `record_spans`, never in
/// a row's text.
pub(super) fn time_word(w: &str) -> bool {
    if month_part(w, |_| false).is_some_and(|(len, _, _)| {
        let r = &w[len..];
        ["", "에", "엔", "쯤", "경", "께", "부터", "까지", "에는"].contains(&r)
    }) {
        return true;
    }
    let unit = w.trim_start_matches(|c: char| c.is_ascii_digit());
    unit.len() < w.len()
        && ["시간", "시", "분", "초"].iter().any(|u| {
            unit.strip_prefix(u)
                .is_some_and(|r| ["", "에", "쯤", "경", "전", "전에", "동안"].contains(&r))
        })
}

/// Whether the text right after a date word lets it be one: nothing,
/// not a syllable, a particle, or a word that goes on a date ("말부터",
/// "주말에", "어제저녁", "3일동안"); so "주말농장", "봄동", "말고", "초밥",
/// "오늘의집" and "5일장" are not dates.
pub(super) fn date_end(after: &str) -> bool {
    const GOES_ON: &[&str] = &[
        "동안", "내내", "마다", "들어", "전", "후", "이래", "사이", "중", "부터", "까지", "저녁",
        "밤", "아침", "점심", "새벽", "낮", "오전", "오후", "날", "때", "과", "와", "랑", "하고",
        "이나", "나", "만", "보다", "보단", "오늘", "어제", "하루",
    ];
    after
        .chars()
        .next()
        .is_none_or(|c| !('가'..='힣').contains(&c) || "에엔쯤부까경께로은는이도의".contains(c))
        || GOES_ON.iter().any(|g| after.starts_with(g))
}

/// "오늘의집", "이달의 소녀": names, not dates ("11월의 식비" is a date).
pub(super) fn named_of(word: &str, after: &str) -> bool {
    matches!(word, "오늘" | "이달") && after.starts_with('의')
}

/// The question's text as `record_spans` reads it, with where its words
/// ended: dates spelled out, short ranges written out ("3~5일" ->
/// "3일~5일", "월~수요일" -> "월요일~수요일", "3, 4일" -> "3일,4일"), a
/// trip's length ("3박 4일") taken out, then each word without
/// "쯤"/"무렵"/"즈음" and with "월달" as "월", the words joined without
/// spaces. Returns (the text, the byte offsets where a word ended).
pub(super) fn date_text(text: &str) -> (String, Vec<usize>) {
    let mut s = spell_dates(&full_days(text));
    for (re, to) in [
        (r"(\d{1,2})\s*~\s*(\d{1,2})\s*월", "${1}월~${2}월"),
        (r"(\d{1,2})\s*~\s*(\d{1,2})\s*일", "${1}일~${2}일"),
        (r"(\d{1,2})\s*,\s*(\d{1,2})\s*일", "${1}일,${2}일"),
        (
            r"([월화수목금토일])\s*~\s*([월화수목금토일])요일",
            "${1}요일~${2}요일",
        ),
        (r"\d{1,2}\s*박\s*\d{1,2}\s*일", " "),
    ] {
        s = crate::literal_regex(re).replace_all(&s, to).into_owned();
    }
    let mut out = String::with_capacity(s.len());
    let mut ends = Vec::new();
    for w in s.split_whitespace() {
        let mut w = w.replace("월달", "월");
        for x in ["쯤", "무렵", "즈음"] {
            w = w.replace(x, "");
        }
        out.push_str(&w);
        ends.push(out.len());
    }
    (out, ends)
}

/// What a date found in a question may be moved by when a range ends
/// before it starts ("11월 28일부터 3일까지", "11월부터 2월까지").
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Shift {
    /// Fixed by a year or week the user named.
    None,
    /// A day with no month of its own: to the next month.
    Month,
    /// A month with no year of its own: a year.
    Year,
    /// A month with no year that was still to come, so taken as last
    /// year's: back to this year first.
    Rolled,
    /// A weekday with no week of its own: to the next week.
    Week,
    /// A length with no date ("3일 동안"): up to today, dropped when the
    /// question names a date it goes with ("어제 하루 동안").
    Lasting,
}

/// The one of `days` nearest `today`, the later one on a tie.
pub(super) fn nearest_day(
    days: impl Iterator<Item = chrono::NaiveDate>,
    today: chrono::NaiveDate,
) -> Option<chrono::NaiveDate> {
    days.min_by_key(|d| ((*d - today).num_days().abs(), *d < today))
}

/// The days a record question names, each span on its own, sorted, the
/// overlapping or touching ones joined: "12월 12일", "11월", "5일",
/// "오늘", "어제", "엊그제", "지난주", "지지난주", "지난 수요일", "주말",
/// "지난주 후반", "이번 달", "올해", "작년 12월", "25년 3월", "작년 말",
/// "지난 상반기", "지난달 5일", "11월 말", "11월 첫째 주", "3일 전", "한 달
/// 전", "1년 전 오늘", "며칠 전", "최근 일주일", "최근", "3일부터 10일까지",
/// "11월부터 2월까지", "12월 3일 이전", "5일 전후"... A date with no year
/// that would be after `today` is last year's (the question is about the
/// past), but one asked about plans ("12월 25일 일정", "금요일에 약속 있어?")
/// is the nearest or the coming one. "다음 금요일" is next week's, never the
/// one of this week. A date word counts only where its word ends or goes on as a date
/// (`date_end`): "오늘의집", "지난 해외여행", "저번 주유" are not dates.
pub(super) fn record_spans(text: &str, today: chrono::NaiveDate) -> Vec<Days> {
    spans_in(text, today, true)
}

/// `record_spans`; `nested` lets "오늘은 지금까지" look for a date before
/// "지금까지" by one more call, which itself never goes deeper (else
/// "지금까지" said many times takes exponential time).
pub(super) fn spans_in(text: &str, today: chrono::NaiveDate, nested: bool) -> Vec<Days> {
    use chrono::{Datelike, Duration, Months, NaiveDate};
    // "이번 한 주 일정": this week.
    let text = &crate::literal_regex(r"이번\s*한\s*(주|달)").replace_all(text, "이번 $1");
    let (compact, ends) = date_text(text);
    // A date word ending at `e` ends there or goes on as a date. 가 and 이 only
    // at a word's end: "이번 주가 어땠지", not "작년 초가을".
    let ends_ok = |e: usize| {
        ends.contains(&e)
            || date_end(&compact[e..])
            || ["가", "이"]
                .iter()
                .any(|p| compact[e..].starts_with(p) && ends.contains(&(e + p.len())))
    };
    // The rest of the typed word `e` falls in.
    let rest_of_word = |e: usize| {
        let end = ends.iter().find(|&&x| x >= e).copied();
        &compact[e..end.unwrap_or(compact.len())]
    };
    // A question about plans ("이번 주 일정", "이번 달 할 일") looks to the
    // end of the week, month or year; one about the past up to today.
    let ahead = about_plans(text);
    // Its dates with no year or week of their own are still to come, unless
    // it is about what was done ("12월 1일에 예약한 거").
    let coming = ahead && !says_done(text);
    let ymd = |y: i32, m: u32, d: u32| NaiveDate::from_ymd_opt(y, m, d);
    let month_end = |y: i32, m: u32| {
        let (ny, nm) = if m == 12 { (y + 1, 1) } else { (y, m + 1) };
        ymd(ny, nm, 1).and_then(|d| d.pred_opt())
    };
    let month_of = |d: NaiveDate| ymd(d.year(), d.month(), 1).zip(month_end(d.year(), d.month()));
    // Days `lo..=hi` of a month, cut to the month's end.
    let part_of = |y: i32, m: u32, lo: u32, hi: u32| {
        let last = month_end(y, m).map_or(28, |d| d.day());
        ymd(y, m, lo.min(last)).zip(ymd(y, m, hi.min(last)))
    };
    let monday = today - Duration::days(today.weekday().num_days_from_monday() as i64);
    let first = today.with_day(1).unwrap_or(today);
    let last_month_end = first.pred_opt().unwrap_or(today);
    let two_months_end = last_month_end
        .with_day(1)
        .and_then(|d| d.pred_opt())
        .unwrap_or(today);
    let next_month_start = month_end(today.year(), today.month())
        .and_then(|e| e.succ_opt())
        .unwrap_or(today);
    // Months said from today, the longer name first: a day in each.
    let months = [
        ("지지난달", two_months_end),
        ("저저번달", two_months_end),
        ("지난달", last_month_end),
        ("저번달", last_month_end),
        ("이번달", today),
        ("요번달", today),
        ("이달", today),
        ("다음달", next_month_start),
        ("담달", next_month_start),
    ];
    // Every date named: where it starts and ends in `compact`, its days,
    // how a range may move it. A later pattern skips text an earlier one
    // took.
    let mut items: Vec<(usize, usize, Days, Shift)> = Vec::new();
    fn free(items: &[(usize, usize, Days, Shift)], s: usize, e: usize) -> bool {
        items.iter().all(|&(a, b, _, _)| e <= a || b <= s)
    }

    // An amount of time: "3일", "2주", "한 달", "석 달", "이틀", "일주일".
    // Korean numbers only before 주/달/개월/해: "세일" is a sale.
    macro_rules! amount_re {
        () => { r"(?:(\d{1,3})(일|주일|주|달|개월|년|해)|(한|두|세|석|네|넉|다섯|여섯|일곱|여덟|아홉|열)(주일|주|달|개월|해)|(하루|이틀|사흘|나흘|열흘|보름|일주일|반년))" };
    }
    let amount = |c: &regex::Captures, g: usize| -> Option<(i64, String)> {
        if let (Some(n), Some(u)) = (c.get(g), c.get(g + 1)) {
            return Some((n.as_str().parse().ok()?, u.as_str().to_string()));
        }
        if let (Some(n), Some(u)) = (c.get(g + 2), c.get(g + 3)) {
            let n = match n.as_str() {
                "한" => 1,
                "두" => 2,
                "세" | "석" => 3,
                "네" | "넉" => 4,
                "다섯" => 5,
                "여섯" => 6,
                "일곱" => 7,
                "여덟" => 8,
                "아홉" => 9,
                _ => 10,
            };
            return Some((n, u.as_str().to_string()));
        }
        let (n, u) = match c.get(g + 4)?.as_str() {
            "하루" => (1, "일"),
            "이틀" => (2, "일"),
            "사흘" => (3, "일"),
            "나흘" => (4, "일"),
            "열흘" => (10, "일"),
            "보름" => (15, "일"),
            "일주일" => (1, "주"),
            _ => (6, "개월"),
        };
        Some((n, u.to_string()))
    };
    // The day `n` units before today.
    let back = |n: i64, unit: &str| -> Option<NaiveDate> {
        match unit {
            "일" => Some(today - Duration::days(n)),
            "주" | "주일" => Some(today - Duration::days(7 * n)),
            "달" | "개월" => today.checked_sub_months(Months::new(n as u32)),
            _ => today.checked_sub_months(Months::new(12 * n as u32)),
        }
    };
    // Not after a month or more digits: "12월 3일 동안", "12월 3일 전에"
    // are about the 3rd.
    let after_date = |s: usize| {
        compact[..s]
            .chars()
            .next_back()
            .is_some_and(|b| b == '월' || b.is_ascii_digit())
    };

    // "작년 이맘때" (two weeks either side of the day a year ago), "작년
    // 오늘", "작년 이번 달", "지난주 오늘", "요 며칠" / "최근 며칠" (the past
    // week), "며칠 전" (the week before today), "얼마 전" (the past month),
    // "5시간 전" (today or yesterday), "아까", "지금" (today).
    let near_re = crate::literal_regex(
        r"(재작년|작년|지난해)(이맘때|이맘|오늘|이번달|이달)|(지난주|저번주)오늘|(요|최근|요즘|요새|지난)(며칠|몇일|몇칠)|(며칠|몇일|몇칠)(전|사이)|얼마전|(\d{1,2})(시간|분)전|아까(?:전)?|방금(?:전)?|지금|현재",
    );
    let mut dated_before = false;
    for c in near_re.captures_iter(&compact) {
        let Some(m) = c.get(0) else { continue };
        if !ends_ok(m.end()) || !free(&items, m.start(), m.end()) {
            continue;
        }
        // "지금" only ends a range ("12월 1일부터 지금까지"): alone, "지금 사는
        // 집" is not about today.
        if matches!(m.as_str(), "지금" | "현재")
            && !compact[m.end()..].starts_with("까지")
            && !compact[m.end()..].starts_with("부터")
            && !compact[..m.start()].ends_with("부터")
        {
            continue;
        }
        // "오늘은 지금까지", "이번달 지금까지": so far within the date named,
        // not every day up to now. Not the end of a range ("12월 1일~지금까지",
        // "1일에서 지금까지", "1일부터 지금까지").
        let before = &compact[..m.start()];
        if matches!(m.as_str(), "지금" | "현재")
            && compact[m.end()..].starts_with("까지")
            && !before.contains("부터")
            && !["~", "-", "에서", "에서~"]
                .iter()
                .any(|k| before.ends_with(k))
            && nested
            && (dated_before || {
                // A date once found before stays before every later match.
                dated_before = !spans_in(before, today, false).is_empty();
                dated_before
            })
        {
            continue;
        }
        let span = if let (Some(y), Some(w)) = (c.get(1), c.get(2)) {
            let k = if y.as_str() == "재작년" { 24 } else { 12 };
            today
                .checked_sub_months(Months::new(k))
                .and_then(|d| match w.as_str() {
                    "오늘" => Some((d, d)),
                    "이번달" | "이달" => month_of(d),
                    _ => Some((d - Duration::days(14), d + Duration::days(14))),
                })
        } else if c.get(3).is_some() {
            Some((today - Duration::days(7), today - Duration::days(7)))
        } else if c.get(4).is_some() || c.get(7).is_some_and(|w| w.as_str() == "사이") {
            Some((today - Duration::days(7), today))
        } else if c.get(6).is_some() {
            Some((today - Duration::days(7), today - Duration::days(1)))
        } else if m.as_str() == "얼마전" {
            Some((today - Duration::days(30), today))
        } else if c.get(8).is_some() {
            Some((today - Duration::days(1), today))
        } else {
            Some((today, today))
        };
        if let Some(s) = span {
            items.push((m.start(), m.end(), s, Shift::None));
        }
    }

    // "금요일", "지난주 금요일", "지난 수요일", "지지난 수요일", "2주 전
    // 주말", "지난주 평일", "이번 주초", "지난주 후반": those days, not the
    // whole week. A bare day after one with a week stays in that week ("지난주
    // 월요일부터 수요일까지"); alone, the latest one begun by today. 평일,
    // 주중, 주초, 중반 and 후반 need a week.
    let day_re = crate::literal_regex(
        r"(지지난주|저저번주|지난주|저번주|이번주|요번주|다다음주|다다음|다음주|담주|(\d{1,2})주전|지지난|저저번|지난|저번|이번|요번|다음|담)?(?:([월화수목금토일])요일|(주말|평일|주중|주초|중반|후반))",
    );
    let mut prev_week = None;
    // The last day that took its own coming week, and that week's Monday.
    let mut last_own: Option<(i64, NaiveDate)> = None;
    for c in day_re.captures_iter(&compact) {
        let Some(m) = c.get(0) else { continue };
        // "주말마다": every weekend, not one.
        // "그전주말": before the days talked about, which the thread knows.
        if !ends_ok(m.end())
            || !free(&items, m.start(), m.end())
            || compact[m.end()..].starts_with("마다")
            || (c.get(1).is_none()
                && ["그전", "그앞", "그이전"]
                    .iter()
                    .any(|k| compact[..m.start()].ends_with(k)))
        {
            continue;
        }
        let part = c.get(4).map(|w| w.as_str());
        let lead = c.get(1).map(|w| w.as_str()).filter(|w| {
            // "상담 금요일", "부담 주말": the end of another word.
            !w.starts_with('담') || m.start() == 0 || ends.contains(&m.start())
        });
        let next_week = matches!(lead, Some("다음주" | "담주" | "다음" | "담"));
        // "다음 주 중에": any day of that week, weekend included.
        if next_week && part == Some("주중") {
            continue;
        }
        let (lo, hi) = match (c.get(3), part) {
            (Some(d), _) => {
                let i = "월화수목금토일"
                    .chars()
                    .position(|x| x.to_string() == d.as_str())
                    .unwrap_or(0) as i64;
                (i, i)
            }
            (None, Some("주말")) => (5, 6),
            (None, Some("주초")) => (0, 1),
            (None, Some("중반")) => (2, 3),
            (None, Some("후반")) => (3, 6),
            _ => (0, 4),
        };
        // "지난 수요일": the latest one before today; "지지난": the one
        // before that.
        let latest_before = if monday + Duration::days(lo) < today {
            monday
        } else {
            monday - Duration::days(7)
        };
        let named = match lead {
            _ if next_week => Some(monday + Duration::days(7)),
            Some("다다음주" | "다다음") => Some(monday + Duration::days(14)),
            Some("지지난주" | "저저번주") => Some(monday - Duration::days(14)),
            Some("지난주" | "저번주") => Some(monday - Duration::days(7)),
            Some("이번주" | "요번주" | "이번" | "요번") => Some(monday),
            Some("지난" | "저번") if c.get(3).is_some() => Some(latest_before),
            Some("지난" | "저번") => Some(monday - Duration::days(7)),
            Some("지지난" | "저저번") if c.get(3).is_some() => {
                Some(latest_before - Duration::days(7))
            }
            Some("지지난" | "저저번") => Some(monday - Duration::days(14)),
            Some(_) => c
                .get(2)
                .and_then(|n| n.as_str().parse::<i64>().ok())
                .map(|n| monday - Duration::days(7 * n)),
            None => None,
        };
        // "월요일이랑 금요일 약속": each its own coming one. Only a week named by
        // the user goes on to the next day.
        let own = coming && named.is_none() && prev_week.is_none() && part.is_none();
        // "금요일이랑 주말 약속", "토요일 일요일 일정" at a weekend: the weekend
        // of the day before it, not the one under way.
        let with_last = last_own.filter(|&(day, week)| {
            named.is_none()
                && week > monday
                && monday + Duration::days(5) <= today
                && (part == Some("주말") || (own && lo == 6 && day == 5))
        });
        let (week, shift) = match (named, prev_week) {
            (None, None) if with_last.is_some() => (with_last.map_or(monday, |l| l.1), Shift::Week),
            (Some(w), _) => (w, Shift::None),
            (None, Some(w)) => (w, Shift::Week),
            (None, None) if part.is_some_and(|w| w != "주말") => continue,
            // "금요일에 약속 있어?": the coming one, today included.
            (None, None) if coming && part.is_none() => (
                if monday + Duration::days(lo) >= today {
                    monday
                } else {
                    monday + Duration::days(7)
                },
                Shift::Week,
            ),
            // A bare 주말 not begun yet is the coming one unless the question
            // is in the past tense ("주말에 뭐 있더라" on a Friday, but "주말에
            // 뭐 먹었지?").
            (None, None) => (
                if monday + Duration::days(lo) <= today
                    || (part == Some("주말") && weekend_ahead(text))
                {
                    monday
                } else {
                    monday - Duration::days(7)
                },
                Shift::Week,
            ),
        };
        if own {
            last_own = Some((lo, week));
        } else {
            prev_week = Some(week);
        }
        let (f, t) = (week + Duration::days(lo), week + Duration::days(hi));
        // Days still to come ("이번 주말 일정", on its Saturday too) stay
        // whole; the past ends today.
        let t = if f > today || ahead { t } else { t.min(today) };
        items.push((m.start(), m.end(), (f, t), shift));
    }

    // "최근 3일", "요즘 2주", "최근 한 달", "지난 일주일", "요 일주일",
    // "지난 3일간", "3일 동안", "한 달 사이", "두 달새": up to today, today
    // included. "지난 3일" alone is the 3rd ("지난 3일에 만났다"); with no lead
    // word only 동안/간/사이/새 make it a length; "요즘 하루에" is a rate.
    let lately_re = crate::literal_regex(concat!(
        r"(최근|요즘|요새|요근래|근래|지난|요)?",
        amount_re!(),
        r"(간|동안|내내|사이|새에|새)?"
    ));
    for c in lately_re.captures_iter(&compact) {
        let (Some(m), Some((n, mut unit))) = (c.get(0), amount(&c, 2)) else {
            continue;
        };
        let mut end = m.end();
        // "한 달 새 신발": 새 there is no length.
        let tail = c
            .get(7)
            .filter(|t| !t.as_str().starts_with('새') || ends.contains(&t.end()));
        if let (None, Some(t)) = (tail, c.get(7)) {
            end = t.start();
        }
        // "지난 한 주 일정": 주, then a word that begins with 일.
        if unit == "주일" && !ends_ok(end) && ends.contains(&(end - "일".len())) {
            unit = "주".to_string();
            end -= "일".len();
        }
        // "중요한 주제", "했어요 한 달 동안": 요 there ends another word.
        let lead = c
            .get(1)
            .map(|l| l.as_str())
            .filter(|l| *l != "요" || m.start() == 0 || ends.contains(&m.start()));
        let lasting = tail.is_some();
        // "최근 한 주문", "최근 한 해외여행": the unit starts another word.
        let split = c
            .get(2)
            .or_else(|| c.get(4))
            .is_some_and(|n| ends.contains(&n.end()));
        let rest = rest_of_word(end);
        if !lasting
            && split
            && !ends_ok(end)
            && !["치", "정도", "째", "꺼", "거", "것", "인"]
                .iter()
                .any(|k| rest.starts_with(k))
            // "지난 한 주를", "지난 두 달여간": all that is left of the word.
            && !["을", "를", "여", "여간", "여동안"]
                .contains(&rest.trim_end_matches(|c: char| !c.is_alphanumeric()))
        {
            continue;
        }
        let rate = !lasting && compact[end..].starts_with('에');
        // "1일과 10일 사이": two dates, not a length.
        let pair = tail.is_some_and(|s| s.as_str() == "사이")
            && ["과", "와", "하고", "랑"]
                .iter()
                .any(|p| compact[..m.start()].ends_with(p));
        if (lead.is_none() && (!lasting || after_date(m.start())))
            || (lead == Some("지난") && !lasting && c.get(2).is_some() && unit == "일")
            || rate
            || pair
            || !free(&items, m.start(), end)
        {
            continue;
        }
        if let Some(f) = back(n, &unit) {
            let f = (f + Duration::days(1)).min(today);
            let shift = if lead.is_none() {
                Shift::Lasting
            } else {
                Shift::None
            };
            items.push((m.start(), end, (f, today), shift));
        }
    }
    // "3일 전", "2주 전", "한 달 전", "이틀 전": that day, week, month or
    // year. "1년 전 오늘", "일주일 전부터": the very day.
    let ago_re = crate::literal_regex(concat!(amount_re!(), r"전(오늘)?"));
    for c in ago_re.captures_iter(&compact) {
        let (Some(m), Some((n, unit))) = (c.get(0), amount(&c, 1)) else {
            continue;
        };
        let after = &compact[m.end()..];
        // "5일 전후": around the 5th.
        if after_date(m.start()) || after.starts_with('후') || !free(&items, m.start(), m.end()) {
            continue;
        }
        // "10일 전기요금", "5일 전화", "한 달 전부": 전 starts another word.
        let jeon = m.end() - c.get(6).map_or(0, |o| o.len()) - "전".len();
        if ends.contains(&jeon) && !ends.contains(&m.end()) {
            const AFTER_AGO: &[&str] = &[
                "에", "엔", "까지", "까진", "부터", "부턴", "의", "이", "인", "였", "임?", "꺼",
                "거", "것", "만", "도", "은", "는", "으로", "과", "랑", "하고", "보다", "보단",
                "처럼", "날", "오늘",
            ];
            let rest = rest_of_word(m.end());
            if rest.starts_with(|c: char| ('가'..='힣').contains(&c))
                && !AFTER_AGO.iter().any(|k| rest.starts_with(k))
            {
                continue;
            }
        }
        let exact = c.get(6).is_some() || after.starts_with("부터") || after.starts_with("까지");
        let span = match unit.as_str() {
            "일" => back(n, "일").map(|d| (d, d)),
            u if exact => back(n, u).map(|d| (d, d)),
            "주" | "주일" => {
                let w = monday - Duration::days(7 * n);
                Some((w, w + Duration::days(6)))
            }
            u => back(n, u).and_then(|d| {
                if matches!(u, "달" | "개월") {
                    month_of(d)
                } else {
                    ymd(d.year(), 1, 1).zip(ymd(d.year(), 12, 31))
                }
            }),
        };
        if let Some(s) = span {
            items.push((m.start(), m.end(), s, Shift::None));
        }
    }

    // Parts of a year: "작년 말", "올 초", "올여름", "작년 여름", "지난
    // 상반기", "작년 마지막 날", "연말". 초, 말 and the seasons only after a
    // year word: alone, "여름" may be what was bought ("여름 옷"). With no
    // year, the latest one begun ("상반기"), or with 지난 the latest one
    // over ("지난 상반기").
    let year_of_word = |w: &str| match w {
        "재작년" => today.year() - 2,
        "작년" | "지난해" => today.year() - 1,
        "내년" => today.year() + 1,
        _ => today.year(),
    };
    let year_part_re = crate::literal_regex(
        r"(재작년|작년|지난해|올해|금년|올|내년)(연초|연말|초|말|상반기|하반기|봄|여름|가을|겨울|마지막날|첫날)|(지난|저번)?(연초|연말|상반기|하반기)",
    );
    for c in year_part_re.captures_iter(&compact) {
        let Some(m) = c.get(0) else { continue };
        if !ends_ok(m.end()) || !free(&items, m.start(), m.end()) {
            continue;
        }
        let (y, part) = match (c.get(1), c.get(2), c.get(4)) {
            (Some(y), Some(p), _) => (year_of_word(y.as_str()), p.as_str()),
            (_, _, Some(p)) => (today.year(), p.as_str()),
            _ => continue,
        };
        let span = |y: i32| match part {
            "초" | "연초" => ymd(y, 1, 1).zip(month_end(y, 2)),
            "말" | "연말" => ymd(y, 11, 1).zip(ymd(y, 12, 31)),
            "상반기" => ymd(y, 1, 1).zip(ymd(y, 6, 30)),
            "하반기" => ymd(y, 7, 1).zip(ymd(y, 12, 31)),
            "봄" => ymd(y, 3, 1).zip(ymd(y, 5, 31)),
            "여름" => ymd(y, 6, 1).zip(ymd(y, 8, 31)),
            "가을" => ymd(y, 9, 1).zip(ymd(y, 11, 30)),
            "마지막날" => ymd(y, 12, 31).map(|d| (d, d)),
            "첫날" => ymd(y, 1, 1).map(|d| (d, d)),
            _ => ymd(y, 12, 1).zip(month_end(y + 1, 2)),
        };
        let s = if c.get(1).is_some() {
            // "올해 겨울" in January: the winter going on.
            if part == "겨울" && y == today.year() && today.month() <= 2 {
                span(y - 1)
            } else {
                span(y)
            }
        } else if c.get(3).is_some() {
            match span(y) {
                Some(s) if s.1 >= today => span(y - 1),
                s => s,
            }
        } else {
            match span(y) {
                Some(s) if s.0 > today => span(y - 1),
                s => s,
            }
        };
        if let Some(s) = s {
            items.push((m.start(), m.end(), s, Shift::None));
        }
    }

    // Dates in numbers. A year word right before ("작년 12월", "올해 2월")
    // or a month word before a day ("지난달 5일") goes with it; a bare day
    // after a date takes that date's month ("12월 3일부터 10일"); "지난 1월"
    // is the latest January over.
    let year_word = |prefix: &str| -> Option<(usize, i32)> {
        let p = prefix.strip_suffix('에').unwrap_or(prefix);
        ["재작년", "작년", "지난해", "올해", "금년", "내년"]
            .iter()
            .find(|w| p.ends_with(*w))
            .map(|w| (p.len() - w.len(), year_of_word(w)))
    };
    let month_word = |prefix: &str| -> Option<(usize, NaiveDate)> {
        let p = prefix.strip_suffix('에').unwrap_or(prefix);
        months
            .iter()
            .find(|(w, _)| p.ends_with(w))
            .map(|(w, d)| (p.len() - w.len(), *d))
    };
    let mut prev_month: Option<(i32, u32)> = None;
    let mut prev_year: Option<i32> = None;
    let date_re = crate::literal_regex(
        r"(?:(\d{4}|\d{2})년)?(\d{1,2})월(?:(\d{1,2})일)?|(\d{1,2})일|(\d{4})년|(\d{2})년",
    );
    for c in date_re.captures_iter(&compact) {
        let Some(m) = c.get(0) else { continue };
        if !free(&items, m.start(), m.end()) {
            continue;
        }
        let num = |i: usize| c.get(i).and_then(|m| m.as_str().parse::<u32>().ok());
        let prefix = &compact[..m.start()];
        let (mut start, mut end) = (m.start(), m.end());
        let mut shift = Shift::None;
        let span = if let Some(mo) = num(2) {
            // "25년" is 2025.
            let written = num(1).map(|y| if y < 100 { 2000 + y as i32 } else { y as i32 });
            let anchored = written
                .or_else(|| {
                    year_word(prefix).map(|(s, y)| {
                        start = s;
                        y
                    })
                })
                .or(prev_year);
            // "11월 초", "12월 중순", "11월 말일", "11월 첫째 주".
            let part = match num(3) {
                Some(_) => None,
                None => month_part(&compact[m.end()..], |n| ends.contains(&(m.end() + n))),
            };
            let (lo, hi) = match (num(3), part) {
                (Some(d), _) => (d, d),
                (None, Some((len, lo, hi))) => {
                    end += len;
                    (lo, hi)
                }
                (None, None) => (1, 31),
            };
            if !ends_ok(end) {
                // "12월호": not a date.
                continue;
            }
            let lead = ["지난", "저번"]
                .iter()
                .find(|w| prefix.ends_with(*w))
                .filter(|_| anchored.is_none());
            let mut y = anchored.unwrap_or(today.year());
            if let Some(w) = lead {
                // "지난 1월": the latest one over.
                start -= w.len();
                // With a day, only that day need be over ("지난 12월 3일").
                let over = match num(3) {
                    Some(_) => ymd(y, mo, lo).is_some_and(|d| d < today),
                    None => part_of(y, mo, 1, 31).is_some_and(|s| s.1 < today),
                };
                if !over {
                    y -= 1;
                }
            } else if anchored.is_none() && coming {
                // "12월 25일 일정", "1월 3일 약속": the nearest one.
                let starts = [y - 1, y, y + 1].into_iter();
                let starts = starts.filter_map(|y| Some(part_of(y, mo, lo, lo)?.0));
                y = nearest_day(starts, today).map_or(y, |d| d.year());
                shift = Shift::Rolled;
            } else if anchored.is_none() && part_of(y, mo, lo, lo).is_some_and(|f| f.0 > today) {
                // No year and still to come: last year's.
                y -= 1;
                shift = Shift::Rolled;
            } else if written.is_none() && year_word(prefix).is_none() {
                shift = Shift::Year;
            }
            prev_month = Some((y, mo));
            prev_year = anchored;
            match (num(3), ymd(y, mo, lo)) {
                (Some(_), Some(d)) => Some((d, d)),
                // "11월 31일": the month.
                (Some(_), None) => part_of(y, mo, 1, 31),
                _ => part_of(y, mo, lo, hi),
            }
        } else if let Some(mut d) = num(4) {
            // "GS25 5일": the match took the end of the word before with it.
            let digits = c.get(4).map_or(start, |g| g.end());
            if let Some(&e) = ends.iter().find(|&&e| start < e && e < digits) {
                if let Ok(n) = compact[e..digits].parse() {
                    (d, start) = (n, e);
                }
            }
            let prefix = &compact[..start];
            // "120일 선물": the end of a longer number ("GS25 20일": of the word
            // before).
            if prefix.ends_with(|c: char| c.is_ascii_digit()) && !ends.contains(&start) {
                continue;
            }
            // "5일장", "1일 1커피", "3일 연속", "7일 무료체험": a count.
            let next = &compact[end..];
            if !ends_ok(end)
                || (ends.contains(&end)
                    && ((next.starts_with(|c: char| c.is_ascii_digit()) && {
                        // "5일 3시", "5일 3만원": still a day; "1일 1커피": a count.
                        let unit =
                            next.trim_start_matches(|c: char| c.is_ascii_digit() || c == ',');
                        !["시", "분", "만", "천", "원", "일", "월"]
                            .iter()
                            .any(|u| unit.starts_with(u))
                    }) || ["연속", "무료", "체험", "챌린지", "간격", "마다"]
                        .iter()
                        .any(|w| next.starts_with(w))))
            {
                continue;
            }
            let day = if let Some((s, mo)) = month_word(prefix) {
                start = s;
                ymd(mo.year(), mo.month(), d)
            } else if let Some((y, mo)) = prev_month {
                shift = Shift::Month;
                ymd(y, mo, d)
            } else if coming {
                // "25일에 약속 있어?": the nearest one.
                shift = Shift::Month;
                let near = [last_month_end, today, next_month_start].into_iter();
                nearest_day(near.filter_map(|mo| ymd(mo.year(), mo.month(), d)), today)
            } else {
                shift = Shift::Month;
                // This month's if it has come, else the latest month that
                // has that day ("31일" in a month of 30).
                (0..4).find_map(|k| {
                    let mo = first.checked_sub_months(Months::new(k))?;
                    ymd(mo.year(), mo.month(), d).filter(|x| *x <= today)
                })
            };
            if let Some(x) = day {
                prev_month = Some((x.year(), x.month()));
            }
            day.map(|x| (x, x))
        } else if let Some(y) = num(5).map(|y| y as i32).or_else(|| {
            // "25년부터", "25년에": a year; else "25년" is a count.
            num(6)
                .filter(|_| {
                    ["부터", "에", "까지", "도"]
                        .iter()
                        .any(|p| compact[end..].starts_with(p))
                })
                .map(|y| 2000 + y as i32)
        }) {
            prev_year = Some(y);
            ymd(y, 1, 1).zip(ymd(y, 12, 31))
        } else {
            None
        };
        if let Some(s) = span {
            if free(&items, start, end) {
                items.push((start, end, s, shift));
            }
        }
    }
    // "지난달 말", "이번 달 초", "지난달 마지막 날", "다음 달 초".
    for (name, month) in months {
        for (s, _) in compact.match_indices(name) {
            let e = s + name.len();
            let Some((len, lo, hi)) = month_part(&compact[e..], |n| ends.contains(&(e + n))) else {
                continue;
            };
            if let Some(sp) = part_of(month.year(), month.month(), lo, hi) {
                let to = if ahead || sp.0 > today {
                    sp.1
                } else {
                    sp.1.min(today)
                };
                if free(&items, s, e + len) {
                    items.push((s, e + len, (sp.0, to), Shift::None));
                }
            }
        }
    }
    // Words for a day, week, month or year; the longer first ("지지난주"
    // before "지난주").
    let day = |k: i64| Some((today - Duration::days(k), today - Duration::days(k)));
    let week = |k: i64| {
        let w = monday - Duration::days(7 * k);
        Some((w, w + Duration::days(6)))
    };
    let year = |y: i32| ymd(y, 1, 1).zip(ymd(y, 12, 31));
    let few_days = Some((today - Duration::days(3), today - Duration::days(1)));
    let this_year = ymd(today.year(), 1, 1).map(|f| {
        (
            f,
            if ahead {
                ymd(today.year(), 12, 31).unwrap_or(today)
            } else {
                today
            },
        )
    });
    let this_week = Some((
        monday,
        if ahead {
            monday + Duration::days(6)
        } else {
            today
        },
    ));
    let this_month = Some((
        first,
        if ahead {
            month_end(today.year(), today.month()).unwrap_or(today)
        } else {
            today
        },
    ));
    let next_month = month_of(next_month_start);
    let month_after = next_month.and_then(|m| m.1.succ_opt()).and_then(month_of);
    let keys: [(&str, Option<Days>); 47] = [
        // Days ahead: plans, bookings, deadlines ("내일 일정 있나").
        ("내일모레", day(-2)),
        ("모레", day(-2)),
        ("글피", day(-3)),
        ("내일", day(-1)),
        ("다다음주", week(-2)),
        ("다음주", week(-1)),
        ("담주", week(-1)),
        ("다다음달", month_after),
        ("다음달", next_month),
        ("담달", next_month),
        ("내년", year(today.year() + 1)),
        ("그끄저께", day(3)),
        ("그끄제", day(3)),
        ("그그저께", day(3)),
        ("그그제", day(3)),
        ("엊그저께", few_days),
        ("엊그제", few_days),
        ("그저께", day(2)),
        ("그제", day(2)),
        ("어젯밤", day(1)),
        ("어젯저녁", day(1)),
        ("엊저녁", day(1)),
        ("엊밤", day(1)),
        ("어제", day(1)),
        ("오늘", day(0)),
        ("지지난주", week(2)),
        ("저저번주", week(2)),
        ("지난주", week(1)),
        ("저번주", week(1)),
        ("이번주", this_week),
        ("요번주", this_week),
        ("지지난달", month_of(two_months_end)),
        ("저저번달", month_of(two_months_end)),
        ("지난달", month_of(last_month_end)),
        ("저번달", month_of(last_month_end)),
        ("이번달", this_month),
        ("요번달", this_month),
        ("이달", this_month),
        ("재작년", year(today.year() - 2)),
        ("작년", year(today.year() - 1)),
        ("지난해", year(today.year() - 1)),
        ("올해", this_year),
        ("금년", this_year),
        // "최근", "요즘": the past month.
        ("요근래", Some((today - Duration::days(30), today))),
        ("최근", Some((today - Duration::days(30), today))),
        ("요즘", Some((today - Duration::days(30), today))),
        ("요새", Some((today - Duration::days(30), today))),
    ];
    for (name, span) in keys {
        let Some(span) = span else { continue };
        for (s, _) in compact.match_indices(name) {
            let e = s + name.len();
            // "내 일 언제 끝났지": my work, not tomorrow.
            if name == "내일" && ends.contains(&(s + "내".len())) {
                continue;
            }
            if ends_ok(e) && !named_of(name, &compact[e..]) && free(&items, s, e) {
                items.push((s, e, span, Shift::None));
            }
        }
    }
    // "최근", "요즘" alone only when nothing else is named ("최근 3일"
    // took its own text, "요즘 하루에" is a rate).
    let recent = |i: &(usize, usize, Days, Shift)| {
        ["요근래", "최근", "요즘", "요새"].contains(&compact.get(i.0..i.1).unwrap_or(""))
    };
    // Dropped only when it leans on another date of the same month, which
    // names it more precisely ("요즘 이번 주에", "어제 최근에"); kept when
    // a word stands between, as in a comparison ("어제랑 요즘", "작년보다
    // 요즘", "지난주하고 최근").
    let month_ago = today - Duration::days(30);
    let between = |a: usize, b: usize| {
        compact
            .get(a.min(b)..a.max(b))
            .is_some_and(|g| g.chars().all(|c| "에엔은는".contains(c)) && g.chars().count() <= 1)
    };
    let leaning: Vec<(usize, usize)> = items
        .iter()
        .filter(|r| recent(r))
        .filter(|r| {
            items.iter().any(|o| {
                !recent(o)
                    && o.2 .1 >= month_ago
                    && o.2 .0 <= today
                    && (between(o.1, r.0) || between(r.1, o.0))
            })
        })
        .map(|r| (r.0, r.1))
        .collect();
    items.retain(|i| !leaning.contains(&(i.0, i.1)));
    // A length goes with the date it follows ("어제 하루 동안").
    if items.iter().any(|i| i.3 != Shift::Lasting) {
        items.retain(|i| i.3 != Shift::Lasting);
    }

    // "3일부터 10일까지", "1일~5일", "1일과 10일 사이": one span; one that
    // ends before it starts moves ("11월 28일부터 3일까지" -> 12월 3일,
    // "11월부터 2월까지" -> 작년 11월). "3일 이전", "지난주부터", "10일
    // 이후", "3월 이래로": up to or from that day; "5일 전후": three days
    // either side; "5일 전날", "30일 다음날": the day before or after.
    items.sort_by_key(|i| i.0);
    let long_ago = ymd(1900, 1, 1).unwrap_or(today);
    let mut spans: Vec<Days> = Vec::new();
    let mut i = 0;
    while i < items.len() {
        let (_, end, span, shift) = items[i];
        if let Some(&(start, next_end, next, next_shift)) = items.get(i + 1) {
            let between = compact.get(end..start).unwrap_or("");
            let pair = ["과", "와", "하고", "이랑", "랑"].contains(&between)
                && compact[next_end..].starts_with("사이");
            if pair || ["~", "-", "부터", "에서", "부터~", "에서~", "에서부터"].contains(&between)
            {
                let (mut a, mut b) = (span, next);
                if b.1 < a.0 {
                    let years = |d: Days, k: i32| {
                        let m = |x: NaiveDate| {
                            if k > 0 {
                                x.checked_add_months(Months::new(12))
                            } else {
                                x.checked_sub_months(Months::new(12))
                            }
                        };
                        m(d.0).zip(m(d.1))
                    };
                    match next_shift {
                        // "월요일부터 금요일까지 일정" on a Wednesday: this week.
                        // "토요일부터 수요일까지" on a Tuesday goes on to the next.
                        Shift::Week
                            if coming
                                && shift == Shift::Week
                                && b.1 > today
                                && a.0 - Duration::days(7) >= monday =>
                        {
                            a = (a.0 - Duration::days(7), a.1 - Duration::days(7))
                        }
                        Shift::Month => {
                            b = b.0.checked_add_months(Months::new(1)).map_or(b, |d| (d, d))
                        }
                        Shift::Week => b = (b.0 + Duration::days(7), b.1 + Duration::days(7)),
                        Shift::Rolled => b = years(b, 1).unwrap_or(b),
                        Shift::Year if shift == Shift::Year => a = years(a, -1).unwrap_or(a),
                        Shift::Year => b = years(b, 1).unwrap_or(b),
                        // Named the other way round ("오늘부터 3일 전까지").
                        _ => {}
                    }
                }
                spans.push((a.0.min(b.0), a.1.max(b.1)));
                i += 2;
                continue;
            }
        }
        let after = &compact[end..];
        // Whole particles only: "전부" is all of it, not 전 (before).
        let glued = |p: &str| {
            after.strip_prefix(p).is_some_and(|r| {
                ends.contains(&(end + p.len()))
                    || r.chars().next().is_none_or(|c| !('가'..='힣').contains(&c))
                    || ["에", "엔", "까지", "까진", "부터", "부턴", "로", "의"]
                        .iter()
                        .any(|t| r.starts_with(t))
            })
        };
        // "이번 주 다음 주 일정": 다음 there is a date of its own.
        let next_named = items.get(i + 1).is_some_and(|n| n.0 == end);
        // Plans from a day on: a month ahead, not only up to today.
        let onward = if coming {
            span.1.max(today) + Duration::days(30)
        } else {
            today.max(span.1)
        };
        spans.push(if glued("전후") {
            let f = span.0 - Duration::days(3);
            let t = span.1 + Duration::days(3);
            (f, if coming { t } else { t.min(today).max(f) })
        } else if glued("전날") || glued("전일") {
            (span.0 - Duration::days(1), span.0 - Duration::days(1))
        } else if glued("다음날") || glued("이튿날") || (glued("다음") && !next_named) {
            (span.1 + Duration::days(1), span.1 + Duration::days(1))
        } else if glued("이전") || glued("전") {
            (long_ago, span.0.pred_opt().unwrap_or(span.0))
        } else if after.starts_with("까지") {
            (long_ago, span.1)
        } else if glued("이래") {
            (span.0, today.max(span.1))
        } else if glued("이후") || after.starts_with("부터") {
            (span.0, onward)
        } else if glued("후") {
            (span.1.succ_opt().unwrap_or(span.1), onward)
        } else {
            span
        });
        i += 1;
    }
    spans.sort();
    let mut joined: Vec<Days> = Vec::new();
    for s in spans {
        match joined.last_mut() {
            Some(p) if s.0 <= p.1 + Duration::days(1) => p.1 = p.1.max(s.1),
            _ => joined.push(s),
        }
    }
    joined
}

/// Weekdays as said in short ("수욜", "토욜에") written out ("수요일").
pub(super) fn full_days(text: &str) -> String {
    crate::literal_regex(r"([월화수목금토일])욜")
        .replace_all(text, "${1}요일")
        .into_owned()
}

/// Dates written with marks spelled out the way they are said: "2026-12-11"
/// and "2026.12.11" -> "2026년 12월 11일", "2026-12" -> "2026년 12월",
/// "12/11" -> "12월 11일". Only whole dates (not part of a longer number
/// such as a phone number), with a real month and day.
pub(super) fn spell_dates(text: &str) -> String {
    let re = crate::literal_regex(r"(\d{1,4})([-./])(\d{1,2})(?:[-./](\d{1,2}))?");
    let num = |s: &str, lo: u32, hi: u32| s.parse::<u32>().is_ok_and(|n| (lo..=hi).contains(&n));
    let mut out = String::with_capacity(text.len());
    let mut last = 0;
    for c in re.captures_iter(text) {
        let Some(m) = c.get(0) else { continue };
        // Not glued to more digits or date marks on either side.
        let before = text[..m.start()].chars().next_back();
        let mut after = text[m.end()..].chars();
        let next = after.next();
        let marked_digit = |a: Option<char>, b: Option<char>| {
            a.is_some_and(|x| "-./".contains(x)) && b.is_some_and(|y| y.is_ascii_digit())
        };
        let glued = before.is_some_and(|b| b.is_ascii_digit() || "-./".contains(b))
            || next.is_some_and(|n| n.is_ascii_digit())
            || marked_digit(next, after.next());
        let (a, sep, b) = (&c[1], &c[2], &c[3]);
        let spelled = match c.get(4).map(|d| d.as_str()) {
            Some(d) if a.len() == 4 && num(a, 1900, 2100) && num(b, 1, 12) && num(d, 1, 31) => {
                Some(format!(
                    "{}년 {}월 {}일",
                    a,
                    b.trim_start_matches('0'),
                    d.trim_start_matches('0')
                ))
            }
            Some(_) => None,
            None if a.len() == 4 && sep != "/" && num(a, 1900, 2100) && num(b, 1, 12) => {
                Some(format!("{a}년 {}월", b.trim_start_matches('0')))
            }
            None if sep == "/" && a.len() <= 2 && num(a, 1, 12) && num(b, 1, 31) => Some(format!(
                "{}월 {}일",
                a.trim_start_matches('0'),
                b.trim_start_matches('0')
            )),
            None => None,
        };
        if let Some(s) = spelled.filter(|_| !glued) {
            out.push_str(&text[last..m.start()]);
            out.push_str(&s);
            last = m.end();
        }
    }
    out.push_str(&text[last..]);
    out
}

/// A date word with its particle off ("11일로" -> "11일", "12월에" ->
/// "12월", "2026년"): a day, month or year said in words, never a bare
/// number.
pub(super) fn date_term(w: &str) -> Option<String> {
    PARTICLES
        .iter()
        .filter_map(|p| w.strip_suffix(p))
        .find(|b| ['년', '월', '일'].iter().any(|u| b.ends_with(*u)) && date_word(b))
        .map(str::to_string)
}

/// A date word the model may add from today's date ("2026년", "12월", "11일").
pub(super) fn date_word(w: &str) -> bool {
    let num = |s: &str, lo: u32, hi: u32| {
        !s.is_empty() && s.len() <= 4 && s.parse::<u32>().is_ok_and(|n| (lo..=hi).contains(&n))
    };
    num(w, 1900, 2100)
        || w.strip_suffix('년').is_some_and(|n| num(n, 1900, 2100))
        || w.strip_suffix('월').is_some_and(|n| num(n, 1, 12))
        || w.strip_suffix('일').is_some_and(|n| num(n, 1, 31))
}

/// Day words an explicit date with a day takes the place of ("오늘 11일
/// 서울 날씨" -> "2026년 12월 11일 서울 날씨").
pub(super) const DAY_WORDS: &[&str] = &[
    "오늘",
    "내일",
    "모레",
    "글피",
    "어제",
    "그제",
    "낼",
    "내일모레",
    "지금",
    "현재",
];

/// A date written with marks ("2026-12-11", "2026.12.11", "12/11").
pub(super) fn date_token(t: &str) -> bool {
    let parts: Vec<&str> = t.trim_end_matches('.').split(['-', '.', '/']).collect();
    let num = |s: &str, lo: u32, hi: u32| {
        !s.is_empty()
            && s.len() <= 4
            && s.chars().all(|c| c.is_ascii_digit())
            && s.parse::<u32>().is_ok_and(|n| (lo..=hi).contains(&n))
    };
    match parts.as_slice() {
        [y, m, d] => num(y, 1900, 2100) && num(m, 1, 12) && num(d, 1, 31),
        [y, m] if y.len() == 4 => num(y, 1900, 2100) && num(m, 1, 12),
        [m, d] => num(m, 1, 12) && num(d, 1, 31),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(s: &str) -> chrono::NaiveDate {
        chrono::NaiveDate::parse_from_str(s, "%Y-%m-%d").unwrap()
    }

    /// (the question, its spans) asked on `today`; "a~b" or one day.
    fn check(today: &str, rows: &[(&str, &str)]) {
        for (q, want) in rows {
            let want: Vec<Days> = want
                .split_whitespace()
                .map(|s| match s.split_once('~') {
                    Some((a, b)) => (d(a), d(b)),
                    None => (d(s), d(s)),
                })
                .collect();
            assert_eq!(record_spans(q, d(today)), want, "{q} @{today}");
        }
    }

    // A Wednesday.
    const WED: &str = "2026-12-16";

    #[test]
    fn all_of_it_is_not_before_it() {
        check(
            WED,
            &[
                ("이번 달 전부 얼마 썼어?", "2026-12-01~2026-12-16"),
                ("어제 전부 얼마 썼어?", "2026-12-15"),
                ("지난달 전부 보여줘", "2026-11-01~2026-11-30"),
                ("한 달 전부 얼마 썼어?", ""),
                ("이번 주 다음 주 일정", "2026-12-14~2026-12-27"),
                // Still before, after and around.
                ("12월 3일 전부터 뭐 샀지", "1900-01-01~2026-12-02"),
                ("12월 5일 전까지 산 거", "1900-01-01~2026-12-04"),
                ("12월 5일 전까진 뭐 했지", "1900-01-01~2026-12-04"),
                ("11월 이후로 뭐 샀지", "2026-11-01~2026-12-16"),
                ("12월 5일 전후로 뭐 샀지", "2026-12-02~2026-12-08"),
                ("12월 5일 다음 날 뭐 했지", "2026-12-06"),
            ],
        );
    }

    #[test]
    fn plans_look_ahead() {
        check(
            WED,
            &[
                ("12월 25일 일정 뭐 있어?", "2026-12-25"),
                ("1월 3일 일정 뭐야?", "2027-01-03"),
                ("11월 3일 일정", "2026-11-03"),
                ("금요일에 약속 있어?", "2026-12-18"),
                ("수요일에 약속 있어?", "2026-12-16"),
                ("월요일에 약속 있어?", "2026-12-21"),
                ("월요일이랑 금요일 약속 있어?", "2026-12-18 2026-12-21"),
                ("금요일이랑 월요일 약속 있어?", "2026-12-18 2026-12-21"),
                ("월요일부터 금요일까지 일정 알려줘", "2026-12-14~2026-12-18"),
                ("금요일부터 월요일까지 일정 알려줘", "2026-12-18~2026-12-21"),
                ("다음 주 월요일이랑 금요일 약속", "2026-12-21 2026-12-25"),
                ("금요일까지 할 일 뭐야?", "1900-01-01~2026-12-18"),
                ("25일에 약속 있어?", "2026-12-25"),
                ("금요일에 뭐 있어?", "2026-12-18"),
                ("25일에 뭐 있나", "2026-12-25"),
                ("이번 주에 뭐 있어?", "2026-12-14~2026-12-20"),
                ("이번 달에 뭐 있어?", "2026-12-01~2026-12-31"),
                ("금요일에 뭐 있었지", "2026-12-11"),
                ("12월 28일부터 1월 3일까지 일정", "2026-12-28~2027-01-03"),
                ("28일부터 3일까지 일정", "2026-12-28~2027-01-03"),
                ("12월 25일 전후로 일정 있어?", "2026-12-22~2026-12-28"),
                // Not about plans, or about what was done: the past.
                ("금요일에 뭐 먹었지?", "2026-12-11"),
                ("금요일에 운동 기록 있어?", "2026-12-11"),
                ("3월 메모 있어?", "2026-03-01~2026-03-31"),
                ("25일에 약속 있었나?", "2026-11-25"),
                ("12월 25일에 예약한 거", "2025-12-25"),
            ],
        );
    }

    #[test]
    fn a_part_of_a_month_before_a_noun() {
        check(
            WED,
            &[
                ("지난달 초 식비 얼마야?", "2026-11-01~2026-11-10"),
                ("지난달 말 카드값 얼마야?", "2026-11-21~2026-11-30"),
                ("11월 말 지출 얼마야?", "2026-11-21~2026-11-30"),
                ("11월 중순 지출", "2026-11-11~2026-11-20"),
                ("11월 첫째 주 식비", "2026-11-01~2026-11-07"),
                // Other words: the whole month.
                ("11월 말고 12월", "2026-11-01~2026-12-31"),
                ("11월 초밥 얼마 썼지", "2026-11-01~2026-11-30"),
                ("11월 첫 주문 뭐였지", "2026-11-01~2026-11-30"),
                ("이번 달 초대장 보냈나", "2026-12-01~2026-12-16"),
            ],
        );
    }

    #[test]
    fn next_week_month_and_year() {
        check(
            WED,
            &[
                ("다음 주말 일정 있어?", "2026-12-26~2026-12-27"),
                ("담주말 일정", "2026-12-26~2026-12-27"),
                ("다음 주 금요일 일정 뭐야?", "2026-12-25"),
                ("다음 금요일 일정", "2026-12-25"),
                ("다음주 일정", "2026-12-21~2026-12-27"),
                ("다음 주 중에 일정 있어?", "2026-12-21~2026-12-27"),
                ("다음 달 5일 일정 있어?", "2027-01-05"),
                ("다음 달 초 일정", "2027-01-01~2027-01-10"),
                ("다음 달 말 약속", "2027-01-21~2027-01-31"),
                ("다음 달 일정", "2027-01-01~2027-01-31"),
                ("내년 3월 일정", "2027-03-01~2027-03-31"),
                ("내년 초 일정", "2027-01-01~2027-02-28"),
                ("내년 상반기 계획", "2027-01-01~2027-06-30"),
                ("내년 계획", "2027-01-01~2027-12-31"),
                // 담 only as a word of its own.
                ("상담 금요일에 했지?", "2026-12-11"),
            ],
        );
    }

    #[test]
    fn plans_in_a_period_begun_are_not_cut_today() {
        check(
            "2026-12-19",
            &[
                ("주말 일정 뭐 있어?", "2026-12-19~2026-12-20"),
                ("이번 주말 일정 뭐 있어?", "2026-12-19~2026-12-20"),
                ("이번 주말에 산 거", "2026-12-19"),
            ],
        );
        check(
            WED,
            &[
                ("이번 달 말에 약속 있어?", "2026-12-21~2026-12-31"),
                ("이번 달 말 일정", "2026-12-21~2026-12-31"),
                ("이번 달 중순 약속", "2026-12-11~2026-12-20"),
                ("이번 달 중순에 산 거", "2026-12-11~2026-12-16"),
                ("오늘 이후 일정 알려줘", "2026-12-16~2027-01-15"),
                ("오늘부터 일정", "2026-12-16~2027-01-15"),
                ("내일부터 일정 알려줘", "2026-12-17~2027-01-16"),
                ("12월 1일부터 예약한 거", "2026-12-01~2026-12-16"),
                ("12월 1일부터 얼마 썼지", "2026-12-01~2026-12-16"),
                ("11월 이래 일정", "2026-11-01~2026-12-16"),
            ],
        );
    }

    #[test]
    fn weekdays_named_together_stay_together() {
        check(
            "2026-12-15",
            &[
                ("토요일부터 수요일까지 일정 알려줘", "2026-12-19~2026-12-23"),
                ("주말부터 수요일까지 일정", "2026-12-19~2026-12-23"),
            ],
        );
        check(
            "2026-12-14",
            &[("금요일부터 화요일까지 일정", "2026-12-18~2026-12-22")],
        );
        // On a Sunday: the weekend after the Friday, not the one ending.
        check(
            "2026-12-20",
            &[
                ("금요일이랑 주말 약속 있어?", "2026-12-25~2026-12-27"),
                ("토요일 일요일 일정", "2026-12-26~2026-12-27"),
            ],
        );
    }

    #[test]
    fn a_length_ends_where_its_word_ends() {
        check(
            WED,
            &[
                ("10일 전기요금 얼마 냈지?", "2026-12-10"),
                ("5일 전화 통화 누구랑 했지", "2026-12-05"),
                ("한 달 전기요금 얼마 나왔어?", ""),
                ("중요한 주제 메모 있었나", ""),
                ("필요한 주문 뭐 있었지", ""),
                ("중요한 해외 출장 언제였지", ""),
                ("최근 한 주문 뭐 있어?", "2026-11-16~2026-12-16"),
                ("지난 한 주를 정리해줘", "2026-12-10~2026-12-16"),
                ("지난 한 주가 어땠지", "2026-12-10~2026-12-16"),
                ("지난 한 달을 통틀어 얼마 썼어?", "2026-11-17~2026-12-16"),
                ("지난 한 주 일정 알려줘", "2026-12-10~2026-12-16"),
                ("지난 한 달새 얼마 썼어?", "2026-11-17~2026-12-16"),
                ("두 달새 얼마 썼어?", "2026-10-17~2026-12-16"),
                ("최근 한 달 새 신발 산 거", "2026-11-17~2026-12-16"),
                ("이번 주가 어땠지", "2026-12-14~2026-12-16"),
                ("오늘이 마감인 거 뭐야", "2026-12-16"),
                ("지난 한 달새우 먹은 날", ""),
                // Typed apart, together or with an ending: as before.
                ("3일 전에 뭐 샀지", "2026-12-13"),
                ("3일 전인가 뭐 샀지", "2026-12-13"),
                ("3일전꺼 보여줘", "2026-12-13"),
                ("한달전에 뭐 했지", "2026-11-01~2026-11-30"),
                ("한 달 전처럼 썼나", "2026-11-01~2026-11-30"),
                ("한 달 전과 비교해줘", "2026-11-01~2026-11-30"),
                ("최근일주일지출", "2026-12-10~2026-12-16"),
                ("최근 일주일정도 얼마 썼어", "2026-12-10~2026-12-16"),
                ("최근 한 달치 지출", "2026-11-17~2026-12-16"),
                ("최근 한 달정도 얼마 썼어", "2026-11-17~2026-12-16"),
                ("요 일주일 뭐 먹었지", "2026-12-10~2026-12-16"),
                ("운동했어요 한 달 동안", "2026-11-17~2026-12-16"),
            ],
        );
    }

    #[test]
    fn a_date_does_not_start_inside_a_word_or_number() {
        check(
            WED,
            &[
                ("내 일 언제 끝났지", ""),
                ("오늘 내 일 뭐 있어", "2026-12-16"),
                ("사귄 지 120일 선물 뭐 샀지", ""),
                ("GS25 20일에 얼마 썼어?", "2026-11-20"),
                ("이마트24 15일에 얼마 썼지?", "2026-12-15"),
                ("GS25 5일에 얼마 썼어?", "2026-12-05"),
                ("이마트24 5일에 얼마 썼지?", "2026-12-05"),
                // Typed apart as often as not.
                ("내일 모레 일정", "2026-12-18"),
                ("어제오늘 뭐 샀지?", "2026-12-15~2026-12-16"),
                ("올 해 얼마 썼지", "2026-01-01~2026-12-16"),
            ],
        );
    }
}
