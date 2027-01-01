//! Everyday wording of a record question made plain before its words are read:
//! days said by a name ("크리스마스날", "작년 4분기"), a thing written on its verb
//! ("비싼건", "구독중인거"), a count ("다섯개만"), a short name ("몬헌"). None of
//! these is in a row as typed, so each read as a word to look for would find
//! nothing.
//! Used by: recall.rs (`ask_naming`).

use super::*;
use chrono::Datelike;

/// Words of a longer message are not made plain: a pasted article asks nothing
/// of the records, and each word is looked up in every table.
const WORDS: usize = 40;

/// Days of the year with a name. `true`: also the name of a thing ("크리스마스
/// 선물"), so a day only with a word that makes it one ("크리스마스날").
const NAMED_DAYS: &[(&str, u32, u32, bool)] = &[
    ("크리스마스이브", 12, 24, true),
    ("크리스마스", 12, 25, true),
    ("성탄절", 12, 25, true),
    ("할로윈", 10, 31, true),
    ("발렌타인데이", 2, 14, true),
    ("화이트데이", 3, 14, true),
    ("빼빼로데이", 11, 11, true),
    ("신정", 1, 1, false),
    ("삼일절", 3, 1, false),
    ("어린이날", 5, 5, false),
    ("어버이날", 5, 8, false),
    ("스승의날", 5, 15, false),
    ("현충일", 6, 6, false),
    ("광복절", 8, 15, false),
    ("개천절", 10, 3, false),
    ("한글날", 10, 9, false),
];

/// `text` with the days, quarters and seasons it names written as dates, which
/// `record_spans` reads and `record_words` leaves out.
pub(super) fn dated(text: &str, today: chrono::NaiveDate) -> String {
    // "가장 최근에 산 거", "배민 최근 다섯개만": the newest, not those of the last
    // month.
    let newest = crate::literal_regex(concat!(
        r"(?:가장|제일|젤)\s?최근에?|최근에?(\s\S+)?\s(?:\d{1,2}|한|두|세|네|다섯|여섯|일곱|여덟|아홉|열)\s?",
        r"(?:개|건|번)(?:만|정도)?($|\s)",
    ));
    let text = newest.replace_all(text, "마지막으로$1$2");
    // "연말이라 그런가 12월에 총 얼마야": why, not when.
    let why =
        crate::literal_regex(r"(연말|연초|월말|월초|주말|휴일)이라(서)?(\s?그런(가|지|듯))?\s");
    let text = why.replace_all(&text, " ");
    let text =
        crate::literal_regex(r"(\d+월)(?:치|분)(은|는|만|도)?($|\s)").replace_all(&text, "$1$3");
    // "12/10부터 12/15까지": a day, unlike "1/2".
    let slashed = crate::literal_regex(
        r"(^|[^\d/])(1[0-2]|0?[1-9])/(3[01]|[12]\d|0?[1-9])(일)?\s?(부터|까지|에|날|꺼|~|-)",
    );
    let text = slashed.replace_all(&text, "${1}${2}월 ${3}일$5");
    let named = crate::literal_regex(concat!(
        r"(크리스마스\s?이브|크리스마스|성탄절|할로윈|발렌타인데이|화이트데이|빼빼로데이|신정|삼일절|",
        r"어린이날|어버이날|스승의\s?날|현충일|광복절|개천절|한글날)",
        r"\s?(때|날|당일)?(에는|에도|에|엔|은|는)?($|[\s?？!.,])",
    ));
    let text = named.replace_all(&text, |c: &regex::Captures| {
        let name = c[1].replace(' ', "");
        let day = NAMED_DAYS.iter().find(|d| d.0 == name);
        let of_day = c.get(2).is_some()
            || c.get(3)
                .is_some_and(|p| p.as_str().starts_with(['에', '엔']));
        match day.filter(|d| of_day || !d.3) {
            // "크리스마스때": the eve as well.
            Some(&(_, 12, 25, _)) if c.get(2).is_some_and(|w| w.as_str() == "때") => {
                format!("12월 24일부터 12월 25일까지{}", &c[4])
            }
            Some(&(_, m, d, _)) => format!("{m}월 {d}일{}", &c[4]),
            None => c[0].to_string(),
        }
    });
    let months = |y: i32, from: u32, n: u32| {
        let (ty, to) = match from + n - 1 {
            m if m > 12 => (y + 1, m - 12),
            m => (y, m),
        };
        format!("{y}년 {from}월부터 {ty}년 {to}월까지 ")
    };
    let year = |w: &str| match w {
        "재작년" => Some(today.year() - 2),
        "작년" | "지난해" => Some(today.year() - 1),
        "내년" => Some(today.year() + 1),
        "올해" | "금년" => Some(today.year()),
        w => w
            .trim_end_matches('년')
            .parse::<i32>()
            .ok()
            .map(|y| if y < 100 { y + 2000 } else { y }),
    };
    // With no year, the latest one begun; for plans the first not over ("1/4분기"
    // is the first as well).
    let ahead = about_plans(&text);
    let quarter = crate::literal_regex(concat!(
        r"(^|[^\d/])(?:(\d{4}년|\d{2}년|재작년|작년|지난해|올해|금년|내년)\s*)?([1-4])\s?(?:/4|사)?\s?분기",
        r"(에는|에|엔|의|은|는|꺼|거)?($|[\s?？!.,])",
    ));
    let text = quarter.replace_all(&text, |c: &regex::Captures| {
        let from = c[3].parse::<u32>().unwrap_or(1) * 3 - 2;
        let near = match ahead {
            true => today.year() + i32::from(from + 2 < today.month()),
            false => today.year() - i32::from(from > today.month()),
        };
        let y = c.get(2).and_then(|y| year(y.as_str())).unwrap_or(near);
        format!("{}{}{}", &c[1], months(y, from, 3), &c[5])
    });
    // "2026년 상반기": half a year of the year named.
    let half = crate::literal_regex(concat!(
        r"(\d{4}년|\d{2}년|재작년|작년|지난해|올해|금년)\s*(상|하)반기",
        r"(에는|에|엔|의|은|는|꺼|거)?($|[\s?？!.,])",
    ));
    let text = half.replace_all(&text, |c: &regex::Captures| {
        let from = if &c[2] == "상" { 1 } else { 7 };
        months(year(&c[1]).unwrap_or(today.year()), from, 6) + &c[4]
    });
    // "이번 겨울", "지난 여름", "여름에" ("여름 이불" is a thing): "올해 여름" is
    // read by `record_spans`.
    let season = crate::literal_regex(concat!(
        r"(작년|재작년|올해|내년|지난해|금년|\d년)?\s?(이번|지난|저번)?\s?\b(봄|여름|가을|겨울)",
        r"(에는|에|엔|의|은|는|꺼|거|때|동안)?($|[\s?？!.,])",
    ));
    season
        .replace_all(&text, |c: &regex::Captures| {
            // "작년 여름", "여름 이불".
            if c.get(1).is_some() || (c.get(2).is_none() && c.get(4).is_none()) {
                return c[0].to_string();
            }
            let from = match &c[3] {
                "봄" => 3,
                "여름" => 6,
                "가을" => 9,
                _ => 12,
            };
            let begins = |y: i32| chrono::NaiveDate::from_ymd_opt(y, from, 1);
            let over =
                |y: i32| begins(y).and_then(|d| d.checked_add_months(chrono::Months::new(3)));
            let y = today.year();
            let gone = c.get(2).is_some_and(|w| w.as_str() != "이번");
            let found = if gone {
                (y - 2..=y)
                    .rev()
                    .find(|y| over(*y).is_some_and(|d| d <= today))
            } else if ahead {
                (y - 1..=y + 1).find(|y| over(*y).is_some_and(|d| d > today))
            } else {
                (y - 2..=y)
                    .rev()
                    .find(|y| begins(*y).is_some_and(|d| d <= today))
            };
            format!(" {}{}", months(found.unwrap_or(y), from, 3), &c[5])
        })
        .into_owned()
}

/// What a verb before it makes a thing of ("산 거", "기부한 적").
const THING: &str = r"^(거|것|건|게|꺼|걸|적|일|날|돈|곳|데|때|사람|물건|목록|내역|금액)(들)?(만|도|은|는|이|가|을|를|랑|이랑|에|중에|중에서|있|없|$)";

/// `text` with its words as they would be looked for. Only a word no record has
/// (`known`) is taken apart, so a name is never, nor a state ("접수완료된거").
pub(super) fn plain(
    text: &str,
    known: &dyn Fn(&str) -> recall::Seen,
    set: &[values::SetValue],
    names: &titles::Names,
) -> String {
    use recall::Seen;
    if text.split_whitespace().count() > WORDS {
        return text.to_string();
    }
    let mut text = text.to_string();
    for (re, to) in [
        (r"(^|\s)겜(\s|$|[은는이을도만])", "${1}게임$2"),
        // "깨고 있는 게임": a goal under way.
        (r"(깨고\s?있는|깨는\s?중인?|클리어\s?중인?)\s", "진행 중인 "),
        // Money gone, said another way.
        (r"(^|\s)(긁은|지른)", "${1}쓴 "),
        (r"(^|\s)(긁었|질렀)", "${1}썼"),
        (r"(얼마나?|돈을?)\s?(태웠|날렸|부었|쏟았)", "$1 썼"),
        // "지금 벌여놓은 일": goals under way.
        (r"벌[려여]\s?놓은\s?(일|거|것)", "진행 중인 목표"),
        // "나 지금 하고 있는 거 뭐 있지", "내가 깨야 되는 게임".
        (
            r"^((?:나|내가)\s)?(지금|현재)\s?하고\s?있는\s?(거|것|일)",
            "${1}진행 중인 목표",
        ),
        (r"깨야\s?(되는|하는|할|될)\s?게임", "남은 게임 목표"),
        // "어디서 사기로 했지".
        (r"사기로\s?했", "샀"),
        // "지금 구독하는 거 다 뭐 있지".
        (
            r"(?:지금|현재)?\s?구독\s?(?:하는|하고\s?있는|해\s?놓은)\s?(거|것|건|서비스)",
            "구독 중인 $1",
        ),
        // "일일관리에 등록해둔 항목".
        (r"일일\s?관리\S*\s(\S+\s)?항목\S*", "일일관리"),
        // "매달 숨만 쉬어도 나가는 돈".
        (r"숨만\s?쉬어도\s", ""),
        // "머리 언제 잘랐지": not what is merely spelled with 머리.
        (
            r"(^|\s)머리(?:는|를|도)?(\s.{0,10}?)?(자르|잘랐|잘라|자른|깎|염색|펌|파마|예약|하러)",
            "${1}머리손질 $2$3",
        ),
    ] {
        text = crate::literal_regex(re).replace_all(&text, to).into_owned();
    }
    let states = values::state_words(set);
    let of_rows = crate::literal_regex(recall::OF_ROWS);
    let words: Vec<&str> = text.split_whitespace().collect();
    let mut out: Vec<String> = Vec::new();
    for (i, typed) in words.iter().enumerate() {
        let w = typed.trim_matches(|c: char| !c.is_alphanumeric());
        // "몬헌은", "토익": by the name the records have.
        let long = SHORT_NAMES.iter().find_map(|(s, longs)| {
            let end = w.strip_prefix(s).filter(|r| r.is_empty() || date_end(r))?;
            let long = longs.iter().find(|l| known(l) == Seen::Named)?;
            (known(s) != Seen::Named).then(|| format!("{long}{end}"))
        });
        if let Some(long) = long.filter(|_| typed.chars().count() == w.chars().count()) {
            out.push(long);
            continue;
        }
        let looked = record_words(w).0;
        let nowhere = |w: &str| known(w) == Seen::No;
        let free = looked.iter().all(|w| of_rows.is_match(w) || nowhere(w)) && nowhere(w);
        if looked.is_empty() || !free || states.iter().any(|s| w.contains(s)) {
            out.push((*typed).to_string());
            continue;
        }
        // "세븐일래븐": a name with a letter mistyped.
        if let Some((typo, right)) = looked.iter().find_map(|l| Some((l, names.near(l)?))) {
            out.push(typed.replace(typo.as_str(), &right));
            continue;
        }
        let end = &typed[typed.find(w).map_or(typed.len(), |at| at + w.len())..];
        let count = r"^(\d{1,3}|한|두|세|네|다섯|여섯|일곱|여덟|아홉|열|스무)(개|건|가지|군데)(만|씩|정도|쯤)?$";
        if crate::literal_regex(count).is_match(w) {
            continue;
        }
        let next = words.get(i + 1).copied().unwrap_or("");
        let (head, tail) = on_verb(w).unwrap_or((w, ""));
        if !tail.is_empty() || (of_thing(head) && thing_or_kind(next)) {
            out.extend(verb_plain(head, &nowhere));
            if !tail.is_empty() {
                out.push(format!("{tail}{end}"));
            }
            continue;
        }
        // "목표들", "장어덮밥집", "병원비", "공부한다고 적은 거": what is meant
        // without its end.
        let stem = [
            "들",
            "들은",
            "들이",
            "들도",
            "집",
            "가게",
            "꺼",
            "비",
            "값",
            "한다고",
            "하려고",
            "하기로",
        ]
        .iter()
        .filter_map(|t| w.strip_suffix(t))
        .filter(|s| s.chars().count() >= 2 || ONE_SYLLABLE.contains(s))
        .find(|s| source(s).is_some() || known(s) != Seen::No);
        out.push(stem.map_or_else(|| (*typed).to_string(), |s| format!("{s}{end}")));
    }
    out.join(" ")
}

/// "비싼건" as ("비싼", "건"), "산것들만" as ("산", "것들만"): a thing written on
/// the form of a verb that goes before one.
fn on_verb(w: &str) -> Option<(&str, &str)> {
    let thing = r"^(\p{L}+?)((?:거|것|건|게|꺼|걸|적|날|돈|곳)(?:들)?(?:만|도|은|는|이|가|을|를|랑|이랑|중에|중에서|중|좀)*)$";
    let c = crate::literal_regex(thing).captures(w)?;
    let (head, tail) = (c.get(1)?.as_str(), c.get(2)?.as_str());
    // "산날", "마신날", not "생일날".
    let verb = !tail.starts_with(['날', '돈', '곳']) || record_words(head).0.is_empty();
    (of_thing(head) && verb).then_some((head, tail))
}

/// Whether `w` ends as a verb before a thing does ("산", "시작한", "먹을", "하는").
fn of_thing(w: &str) -> bool {
    w.chars()
        .last()
        .is_some_and(|c| matches!(jong(c), Some(4 | 8)))
        || w.ends_with('던')
}

/// Whether `w` is a thing or a kind of record that a verb may stand before.
fn thing_or_kind(w: &str) -> bool {
    let w = w.trim_end_matches(|c: char| !c.is_alphanumeric());
    let one = w.trim_end_matches(['들', '은', '는', '이', '가', '을', '를', '도', '만']);
    crate::literal_regex(THING).is_match(w) || source(w).is_some() || source(one).is_some()
}

/// The verb `head` ("시켜먹은", "기부한", "구독중인") as words: the noun in it when
/// it says something, and a plain deed.
fn verb_plain(head: &str, nowhere: &dyn Fn(&str) -> bool) -> Vec<String> {
    if record_words(head).0.is_empty() && !head.ends_with("중인") {
        return vec![head.to_string()];
    }
    // "결제한 거", "시켜먹은 거": what was paid, what was eaten.
    for (start, deed) in [
        (r"^(결제|구매|구입|지출|소비|주문)(한|했던)$", "산"),
        (r"먹은$", "먹은"),
    ] {
        if crate::literal_regex(start).is_match(head) {
            return vec![deed.to_string()];
        }
    }
    let forms = [
        "하고있는",
        "했었던",
        "했던",
        "하는",
        "하던",
        "한",
        "됐던",
        "되는",
        "된",
        "할",
        "중인",
    ];
    let cut = forms.iter().find_map(|f| Some((head.strip_suffix(f)?, *f)));
    let of_rows = crate::literal_regex(recall::OF_ROWS);
    match cut.filter(|c| c.0.chars().count() >= 2 && !of_rows.is_match(c.0)) {
        Some((noun, form)) if source(noun).is_some() || !nowhere(noun) => {
            vec![noun.to_string(), form.to_string()]
        }
        _ => vec!["한".to_string()],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use recall::Seen;

    #[test]
    fn days_by_name_are_written_as_dates() {
        let on = |y, m, d| chrono::NaiveDate::from_ymd_opt(y, m, d).unwrap();
        let today = on(2027, 1, 1);
        let day = |m, d| (on(2026, m, d), on(2026, m, d));
        for (text, days) in [
            ("크리스마스날 뭐 샀지", vec![day(12, 25)]),
            (
                "크리스마스때 뭐 먹었지",
                vec![(on(2026, 12, 24), on(2026, 12, 25))],
            ),
            (
                "재작년 크리스마스에 뭐 샀지",
                vec![(on(2025, 12, 25), on(2025, 12, 25))],
            ),
            ("어린이날 지출", vec![day(5, 5)]),
            // The name of a thing.
            ("크리스마스 선물 얼마였지", vec![]),
            (
                "12/10부터 12/15까지 쓴거",
                vec![(on(2026, 12, 10), on(2026, 12, 15))],
            ),
            (
                "2026년 상반기 지출",
                vec![(on(2026, 1, 1), on(2026, 6, 30))],
            ),
            (
                "연말이라 그런가 12월에 총 얼마야",
                vec![(on(2026, 12, 1), on(2026, 12, 31))],
            ),
            ("여름 이불 얼마였지", vec![]),
            ("여름에 얼마 썼지", vec![(on(2026, 6, 1), on(2026, 8, 31))]),
            (
                "작년 여름에 얼마 썼지",
                vec![(on(2026, 6, 1), on(2026, 8, 31))],
            ),
            ("현금 12월치", vec![(on(2026, 12, 1), on(2026, 12, 31))]),
            ("배민 최근 다섯개만", vec![]),
            ("작년 4분기 지출", vec![(on(2026, 10, 1), on(2026, 12, 31))]),
            (
                "1/4분기 지출 얼마야",
                vec![(on(2027, 1, 1), on(2027, 3, 31))],
            ),
            ("내년 1분기 일정", vec![(on(2028, 1, 1), on(2028, 3, 31))]),
            (
                "3분기 일정 뭐 있어",
                vec![(on(2027, 7, 1), on(2027, 9, 30))],
            ),
            (
                "3분기꺼 취미 얼마야",
                vec![(on(2026, 7, 1), on(2026, 9, 30))],
            ),
            (
                "이번 여름에 얼마 썼지",
                vec![(on(2026, 6, 1), on(2026, 8, 31))],
            ),
            (
                "지난 겨울에 얼마 썼지",
                vec![(on(2025, 12, 1), on(2026, 2, 28))],
            ),
        ] {
            assert_eq!(record_spans(&dated(text, today), today), days, "{text}");
        }
    }

    #[test]
    fn what_is_no_name_is_taken_apart() {
        let named = ["기부", "몬스터헌터", "장어덮밥", "예약", "피자", "비싼초밥"];
        let known = |w: &str| match named.iter().any(|n| n.contains(w)) {
            true => Seen::Named,
            false => Seen::No,
        };
        let names = titles::Names::of("expenses", "세븐일레븐 커피");
        for (text, out) in [
            ("세븐일래븐에서 쓴 돈", "세븐일레븐에서 쓴 돈"),
            ("나 지금 하고있는거 뭐 있지", "나 진행 중인 목표 뭐 있지"),
            ("지금 구독하는거 다 뭐있지", "구독 중인 거 다 뭐있지"),
            ("어디서 사기로 했지", "어디서 샀지"),
            ("제일 비싼건?", "제일 비싼 건?"),
            ("피자 시켜먹은거 몇번", "피자 먹은 거 몇번"),
            ("기부한 적 있던가", "기부 한 적 있던가"),
            ("지금 구독중인거 다 합치면", "지금 구독 중인 거 다 합치면"),
            ("최근에 결제한거 다섯개만", "최근에 산 거"),
            ("피자 산적 있나", "피자 산 적 있나"),
            ("작년에 시작한 목표들 보여줘", "작년에 한 목표 보여줘"),
            ("몬헌은 언제 깼지", "몬스터헌터은 언제 깼지"),
            ("장어덮밥집 이름", "장어덮밥 이름"),
            // Names, and what is read as it is.
            ("비싼초밥 언제 먹었지", "비싼초밥 언제 먹었지"),
            ("예약해둔거 있나", "예약해둔거 있나"),
        ] {
            assert_eq!(plain(text, &known, &[], &names), out, "{text}");
        }
    }
}
