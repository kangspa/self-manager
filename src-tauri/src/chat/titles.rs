//! The names the user gave their records ("민수 형 결혼식", "주가 알림 앱"), as
//! a message says them: with no quotes, a space more or less, a word of it
//! left out, a particle on the end.
//!
//! Read word by word such a name says little: "언제야?" with a wedding is no
//! sign of the user's records, "예측" may be anyone's. A run of words some
//! record is named by, or words that only one record's name has together,
//! makes the message a question about that record, and its rows come first
//! (`search::find_rows`).
//! Used by: recall.rs (`ask_naming`), search.rs.

use super::*;

/// The names of every kind of record.
#[derive(Default)]
pub(super) struct Names {
    /// (Its key in `SOURCES`, its names as `plain` letters, each between two
    /// line ends).
    lines: Vec<(&'static str, String)>,
    /// Those of two words or more: typed with no space they are still a name
    /// of their own ("민수형결혼식").
    spaced: HashSet<String>,
}

/// Where the names are. A table an older file lacks is left out.
const COLUMNS: &[(&str, &str)] = &[
    ("expenses", "SELECT DISTINCT name FROM expenses"),
    ("subscriptions", "SELECT DISTINCT name FROM subscriptions"),
    ("memos", "SELECT DISTINCT title FROM memos"),
    ("tasks", "SELECT DISTINCT title FROM tasks"),
    ("events", "SELECT DISTINCT title FROM events"),
    ("work", "SELECT DISTINCT title FROM work_logs"),
    ("projects", "SELECT DISTINCT name FROM projects"),
    ("meetings", "SELECT DISTINCT title FROM meetings"),
    ("goals", "SELECT DISTINCT title FROM goals"),
    ("daily", "SELECT DISTINCT label FROM daily_presets"),
];

/// The letters and digits of `text`, small: "E-Book 2025" and "e book
/// 2025" are one name.
pub(super) fn plain(text: &str) -> String {
    text.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

impl Names {
    /// The letters some name has where `word` has one of them mistyped
    /// ("세븐일래븐").
    pub(super) fn near(&self, word: &str) -> Option<String> {
        let typed: Vec<char> = plain(word).chars().collect();
        if typed.len() < LOOSE_LETTERS {
            return None;
        }
        self.lines.iter().find_map(|(_, lines)| {
            lines.split('\n').find_map(|name| {
                let name: Vec<char> = name.chars().collect();
                let at = name.windows(typed.len());
                at.into_iter()
                    .find(|w| values::mistyped(&typed, w))
                    .map(|w| w.iter().collect())
            })
        })
    }

    #[cfg(test)]
    pub(super) fn of(key: &'static str, name: &str) -> Names {
        Names {
            lines: vec![(key, format!("\n{}\n", plain(name)))],
            ..Names::default()
        }
    }
}

pub(super) fn all(c: &Connection) -> Names {
    let mut names = Names::default();
    for (key, sql) in COLUMNS {
        let mut read = || -> rusqlite::Result<String> {
            let mut st = c.prepare(sql)?;
            let mut rows = st.query([])?;
            let mut out = String::from("\n");
            while let Some(r) = rows.next()? {
                let typed = r.get::<_, Option<String>>(0)?.unwrap_or_default();
                let name = plain(&typed);
                if !name.is_empty() {
                    out += &name;
                    out.push('\n');
                    if typed.split_whitespace().count() > 1 {
                        names.spaced.insert(name);
                    }
                }
            }
            Ok(out)
        };
        if let Ok(lines) = read() {
            names.lines.push((key, lines));
        }
    }
    names
}

/// A name of a record, or a part of one, that a message says.
#[derive(Debug, PartialEq)]
pub(super) struct Title {
    /// As typed, particle and all.
    pub(super) typed: String,
    /// The names it stands for, or the part of them, as `plain` letters.
    pub(super) letters: Vec<String>,
    /// Said apart ("한빛 건강보험"): the words as they stand in the name.
    pub(super) found_by: Vec<String>,
    /// More than a word that may be anyone's: two words or more, or a name of
    /// so many typed as one.
    own: bool,
    /// The tables with a record of that name.
    pub(super) whole: Vec<&'static str>,
    /// The tables with a record whose name has it.
    part: Vec<&'static str>,
}

/// Words of a message that one name may take, and words of a message that
/// are looked at: a pasted article is not read for names.
const NAME_WORDS: usize = 10;
const TEXT_WORDS: usize = 60;

/// Names that words said apart may stand for: more of them, and the words
/// tell no record.
const MANY: usize = 4;

/// What may stand on the last word of a name.
const PARTICLES: &[&str] = &[
    "에서는",
    "이라는",
    "에서",
    "으로",
    "이랑",
    "한테",
    "하고",
    "까지",
    "부터",
    "이라",
    "라는",
    "은",
    "는",
    "이",
    "가",
    "을",
    "를",
    "의",
    "에",
    "도",
    "만",
    "로",
    "랑",
    "과",
    "와",
];

/// A price called after what is paid for ("음악앱 구독료" of "음악앱 구독").
const FEES: &[&str] = &["료", "비", "값"];

/// `s` as it may be written in a name: as it is, without its particle,
/// without what makes it a price. `last`: letters of its last word, which is
/// not taken off whole.
fn stems(s: &str, last: usize) -> Vec<&str> {
    let cut = |s: &str, ends: &[&str], left: usize| -> Vec<usize> {
        ends.iter()
            .filter(|p| s.ends_with(**p) && left > p.chars().count())
            .map(|p| s.len() - p.len())
            .collect()
    };
    let mut out = vec![s];
    for n in cut(s, PARTICLES, last) {
        out.push(&s[..n]);
    }
    for i in 0..out.len() {
        let base = out[i];
        let left = last.saturating_sub(s.chars().count() - base.chars().count());
        for n in cut(base, FEES, left.saturating_sub(1)) {
            out.push(&base[..n]);
        }
    }
    out
}

/// The names of `names` in `text`, the longest run of words first at each
/// place. One word counts as it is, two or more also as a part of a name.
pub(super) fn find(text: &str, names: &Names, today: chrono::NaiveDate) -> Vec<Title> {
    let typed: Vec<&str> = text.split_whitespace().take(TEXT_WORDS).collect();
    let letters: Vec<String> = typed.iter().map(|w| plain(w)).collect();
    let having = |s: &str| -> Vec<&'static str> {
        let hit = names.lines.iter().filter(|(_, n)| n.contains(s));
        hit.map(|(k, _)| *k).collect()
    };
    let read = |from: usize, to: usize| -> Option<Title> {
        let run = letters[from..=to].concat();
        let title = stems(&run, letters[to].chars().count())
            .into_iter()
            .find_map(|s| {
                if s.chars().count() < 2 {
                    return None;
                }
                let part = having(s);
                (!part.is_empty()).then(|| Title {
                    typed: typed[from..=to].join(" "),
                    letters: vec![s.to_string()],
                    found_by: Vec::new(),
                    own: to > from
                        || (s.chars().count() >= LOOSE_LETTERS && names.spaced.contains(s)),
                    whole: having(&format!("\n{s}\n")),
                    part,
                })
            })?;
        // "이번 달 지출": a question, whatever a memo is called; "11월
        // 교통비" is a name when a record has just that. A word that says
        // nothing at either end is not of a name cut short ("내 결혼식").
        let says = |w: &str| says_something(w);
        let named = !title.whole.is_empty() && typed[from..=to].iter().any(|w| says(w));
        let apart = || {
            // "논문 요약" of "논문 요약 앱": together in a name, they say it.
            says(&letters[from])
                && (says(&letters[to]) || ["요약", "정리"].contains(&&*letters[to]))
                && record_spans(&title.typed, today).is_empty()
        };
        (named || apart()).then_some(title)
    };
    let mut out = Vec::new();
    // Words of no name of two words or more.
    let mut free: Vec<usize> = Vec::new();
    let mut at = 0;
    while at < typed.len() {
        let most = (at + NAME_WORDS).min(typed.len());
        // Only as far as some name goes: of a run of words, all but the last
        // (which may have a particle on it) are in the name as they are.
        let (mut last, mut run) = (at, String::new());
        while last < most {
            run += &letters[last];
            last += 1;
            if !names.lines.iter().any(|(_, n)| n.contains(&run)) {
                break;
            }
        }
        let found = (at..last)
            .rev()
            .filter(|&to| !letters[at].is_empty() && !letters[to].is_empty())
            .find_map(|to| Some((read(at, to)?, to)));
        let next = found.as_ref().map_or(at, |f| f.1) + 1;
        if found.as_ref().is_none_or(|f| !f.0.own) {
            free.extend(at..next);
        }
        at = next;
        out.extend(found.map(|f| f.0));
    }
    if !out.iter().any(|t: &Title| t.own) {
        let words: Vec<(&str, &str)> = free.iter().map(|&i| (typed[i], &*letters[i])).collect();
        out.extend(apart(&words, names));
    }
    out
}

/// The records whose names have several of `words` (as typed, as letters),
/// not side by side: "한빛 건강보험" for "한빛 튼튼 건강보험", "영상편집" for
/// "영상 자동 편집 앱". The names with the most of them, when they are few.
fn apart(words: &[(&str, &str)], names: &Names) -> Option<Title> {
    struct Word<'a> {
        typed: &'a str,
        /// What some name has of it.
        whole: Vec<&'a str>,
        /// What none has, and may be two words of one ("영상편집"): "별빛그룹"
        /// some name has is one word, not "별빛" and "그룹" apart.
        two: Vec<&'a str>,
    }
    // Looked up once here, not for each name: there may be thousands.
    let words: Vec<Word> = words
        .iter()
        .filter(|(_, l)| {
            // "SQLD 정리" of "SQLD(데이터 개발) 정리".
            says_something(l) || l.starts_with("구독") || l.starts_with("정리")
        })
        .map(|(typed, l)| {
            let (whole, mut two): (Vec<&str>, Vec<&str>) = stems(l, l.chars().count())
                .into_iter()
                .filter(|s| s.chars().count() >= 2)
                .partition(|s| names.lines.iter().any(|(_, lines)| lines.contains(s)));
            two.retain(|s| s.chars().count() >= 4);
            Word { typed, whole, two }
        })
        .filter(|w| !w.whole.is_empty() || !w.two.is_empty())
        .collect();
    // The word as a name has it: all of it together, or in two parts of two
    // letters or more; empty when it has not.
    fn held<'a>(name: &str, w: &Word<'a>) -> Vec<&'a str> {
        if let Some(s) = w.whole.iter().find(|s| name.contains(**s)) {
            return vec![s];
        }
        let halves = |s: &'a str| {
            s.char_indices().skip(2).find_map(|(i, _)| {
                let (a, b) = s.split_at(i);
                let at = name.find(a).filter(|_| b.chars().count() >= 2)?;
                name[at + a.len()..].contains(b).then(|| vec![a, b])
            })
        };
        w.two.iter().find_map(|s| halves(s)).unwrap_or_default()
    }
    // The parts `name` has, each once: one noun said twice ("고양이가 … 고양이는
    // …") is no two words of a name.
    let parts = |name: &str| -> Vec<&str> {
        let mut out: Vec<&str> = Vec::new();
        for part in words.iter().flat_map(|w| held(name, w)) {
            if !out.contains(&part) {
                out.push(part);
            }
        }
        out
    };
    let mut best: (usize, Vec<(&str, &'static str)>) = (2, Vec::new());
    for (key, lines) in &names.lines {
        for name in lines.split('\n').filter(|n| !n.is_empty()) {
            let n = parts(name).len();
            if n > best.0 {
                best = (n, Vec::new());
            }
            if n == best.0 {
                best.1.push((name, key));
            }
        }
    }
    let mut found: Vec<String> = best.1.iter().map(|b| b.0.to_string()).collect();
    found.sort();
    found.dedup();
    if found.is_empty() || found.len() > MANY {
        return None;
    }
    let mut whole: Vec<&'static str> = best.1.iter().map(|b| b.1).collect();
    whole.dedup();
    let first = found.first().map_or("", String::as_str);
    let said = words.iter().filter(|w| !held(first, w).is_empty());
    let typed: Vec<&str> = said.map(|w| w.typed).collect();
    Some(Title {
        typed: typed.join(" "),
        found_by: parts(first).into_iter().map(str::to_string).collect(),
        letters: found,
        own: true,
        part: whole.clone(),
        whole,
    })
}

/// Whether the word `w` is the name of something: not filler, not a kind of
/// record.
fn says_something(w: &str) -> bool {
    let bare = PARTICLES
        .iter()
        .find_map(|p| w.strip_suffix(p))
        .filter(|s| s.chars().count() >= 2)
        .unwrap_or(w);
    !record_words(w).0.is_empty()
        && ![w, bare].iter().any(|w| {
            source(w).is_some()
                || GENERIC.contains(w)
                || ["결제", "지출", "구매", "소비", "금액", "내용", "기분"].contains(w)
        })
}

impl Title {
    /// More than a word that may be anyone's.
    pub(super) fn is_own(&self) -> bool {
        self.own
    }

    /// Whether it is only a part of a name, or words of one said apart.
    pub(super) fn is_part(&self) -> bool {
        self.whole.is_empty() || !self.found_by.is_empty()
    }

    /// Whether a record of `table` has it in its name.
    pub(super) fn is_of(&self, table: &str) -> bool {
        self.part.contains(&table)
    }

    /// Whether the word `w` of a message is of this name.
    pub(super) fn has(&self, w: &str) -> bool {
        let w = plain(w);
        self.letters.iter().any(|l| l.contains(&w)) || plain(&self.typed).contains(&w)
    }

    /// `text` asks about the record of this name ("민수 형 결혼식 언제야?",
    /// "넷플릭스 얼마 나가?"), not about the thing in general ("파이썬 공부
    /// 어떻게 해?", "넷플릭스 추천 좀").
    pub(super) fn asked_about(&self, text: &str) -> bool {
        let says = |re: &'static str| crate::literal_regex(re).is_match(text);
        if says(r"방법|추천|하는\s*법|뜻|차이|이란|란\s*(뭐|무)|어떻게\s*(해|하|만들|쓰|사용|가)")
        {
            return false;
        }
        let (whole, part) = (
            |ks: &[&str]| self.whole.iter().any(|t| ks.contains(t)),
            |ks: &[&str]| self.part.iter().any(|t| ks.contains(t)),
        );
        const PLANS: &[&str] = &["events", "tasks", "goals"];
        if self.is_own() {
            return says(concat!(
                r"클리어\s?(함|했|한)|언제|얼마|몇|며칠|어디|누구|마감|까지|했(나|어|지|니|냐|었)|됐|되고|돼\s*가|되어|",
                r"진행|남았|찾아|보여|알려|내용|뭐(였|라)|적(어|은|혀)|있(어|나|지|었|냐)|예정|결제|정리|요약|",
                r"날짜|시간|장소|위치|주소|상태|기한|메모",
            ));
        }
        let long = self.letters.iter().any(|l| l.chars().count() >= 3);
        (whole(&["subscriptions"]) && says(r"얼마|언제|결제|해지|나가|나감|빠져|매달|며칠|몇\s*일"))
            // "보험 얼마야?", "보험료 다 합치면" of "건강보험", "자동차보험".
            || (part(&["subscriptions"]) && says(r"얼마|나가|나감|빠져|매달|합치|합쳐"))
            || (whole(PLANS)
                && says(r"언제|며칠|몇\s*시($|[^간])|마감|까지|어디|되고|됐|돼\s*가|진행"))
            // "결혼식 언제야?" of "민수 형 결혼식".
            || (part(PLANS)
                && says(r"언제(야|지|였|더라|까지|임|에요|예요|죠|인|쯤|\s*$|[?？])|몇\s*시($|[^간])|며칠"))
            // "음성인식은 어떻게 되고 있어?" of "음성인식 앱 만들기".
            || (long && part(&["goals", "projects"]) && says(r"되고\s*있|돼\s*가|됐(어|지|나|니)|진행"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_record_is_asked_about_by_its_name() {
        let c = db::open_conn(std::path::Path::new(":memory:")).unwrap();
        c.execute_batch(
            "INSERT INTO events(title,start_at) VALUES ('민수 형 결혼식','2026-12-20T13:00');
             INSERT INTO goals(title) VALUES ('논문 요약 앱 (1차)'),('파이썬 공부');
             INSERT INTO subscriptions(name,amount,day) VALUES ('넷플릭스',17000,5),('한빛 튼튼 건강보험',30000,7);
             INSERT INTO expenses(name,amount,purchased_at) VALUES ('별다방 점심',9000,'2026-12-01');
             INSERT INTO memos(title) VALUES ('이번 달 지출');",
        )
        .unwrap();
        let names = all(&c);
        let today = chrono::NaiveDate::from_ymd_opt(2026, 12, 16).unwrap();
        // (the message, the names of two words or more in it, a question
        // about a record)
        for (text, own, asked) in [
            ("민수 형 결혼식 언제야?", "민수형결혼식", true),
            ("민수형 결혼식이 몇 시였지", "민수형결혼식", true),
            // A part of a name, and one word of one.
            ("논문 요약 앱은 어떻게 되고 있어?", "논문요약앱", true),
            ("논문 요약 목표 어떻게 되고 있어?", "논문요약", true),
            ("결혼식 언제야?", "", true),
            // Words of one name, not side by side.
            ("한빛 건강보험료 얼마야", "한빛튼튼건강보험", true),
            ("넷플릭스 얼마 나가?", "", true),
            ("별다방 점심 얼마였지", "별다방점심", true),
            // The thing in general.
            ("결혼식 예절 알려줘", "", false),
            ("넷플릭스 뭐 재밌어?", "", false),
            ("파이썬 공부 어떻게 해?", "파이썬공부", false),
            // A question, whatever a memo is called.
            ("이번 달 지출 얼마야?", "", false),
        ] {
            let found = find(text, &names, today);
            let said: Vec<&str> = found
                .iter()
                .filter(|t| t.is_own())
                .map(|t| t.letters[0].as_str())
                .collect();
            assert_eq!(said.join(" "), own, "{text}");
            assert_eq!(found.iter().any(|t| t.asked_about(text)), asked, "{text}");
        }
    }
}
