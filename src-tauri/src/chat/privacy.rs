//! Which words of a web query come from the records and must not leave the device.

use super::*;

/// Keeps what the model read in the user's records out of web searches. The
/// model sees records and earlier answers; a small model can easily copy an
/// amount or a memo into a query, and the query goes to a search service.
/// Words the user typed in this chat (any of their messages, not one that
/// says not to search) are theirs to send, names and numbers included; a
/// word from the records the user did not type is taken out of a query
/// (`leaks`), unless it is exactly the query the user just agreed to - once.
#[derive(Default)]
pub(super) struct Privacy {
    /// Words of the records the model read (this question and earlier answers).
    pub(super) private: HashSet<String>,
    /// Digit runs of those (amounts, phone and account numbers), except
    /// those the user typed.
    pub(super) numbers: HashSet<String>,
    /// Words the user typed in this chat (`typed`).
    pub(super) said: HashSet<String>,
    /// Digit runs the user typed: never counted as private, whichever of
    /// `read` and `typed` comes first.
    pub(super) said_numbers: HashSet<String>,
    /// The words of the query the user agreed to (sorted); used up by one search.
    pub(super) approved: Option<Vec<String>>,
    /// Date words of the user's clock (yesterday to the day after tomorrow:
    /// "2026", "2026년", "12월", "14일"): `natural_query` and the model add
    /// them for "오늘", so they are not taken for record dates (`dated`).
    pub(super) clock: HashSet<String>,
}

/// Field names and other words of the search tool's own output: not private.
pub(super) const OWN_WORDS: &[&str] = &[
    "구매처",
    "분류",
    "상태",
    "도착",
    "예정",
    "메모",
    "주기",
    "매월",
    "매주",
    "매년",
    "종료",
    "해지됨",
    "결제처",
    "미완료",
    "완료",
    "마감",
    "시간",
    "종일",
    "장소",
    "설명",
    "업무",
    "기록",
    "업무기록",
    "업무일정",
    "세부",
    "단계",
    "프로젝트",
    "태그",
    "내용",
    "보관됨",
    "요약",
    "기분",
    "예",
    "아니오",
    "값",
    "검색",
    "건",
    "금액",
    "합계",
    "관련",
    "높은",
    "순",
    "최신",
    "순으로",
    "만",
    "표시",
    "모든",
    "기록에서",
    "검색한",
    "결과입니다",
    "원",
    "가계부",
    "정기",
    "결제",
    "할",
    "일",
    "캘린더",
    "ai",
    "노트",
    "일기",
    "목표",
    "데일리",
];

/// Latin words that tell nothing of the records, so a query may carry them.
/// Any other short one may ("hiv", a company's initials).
pub(super) const COMMON_LATIN: &[&str] = &[
    "a", "an", "the", "of", "in", "on", "at", "to", "for", "and", "or", "by", "is", "are", "be",
    "it", "as", "if", "no", "not", "vs", "with", "from", "how", "new", "pc", "tv", "app", "km",
    "kg",
];

/// Whole endings a typed word may carry after a word it names
/// (`Privacy::said_word`): copulas, quoting, honorifics and 하다/되다 forms.
/// One letter only for 씨 and 님: any other one letter may be part of
/// another name ("김해인" is not "김해" with 인).
pub(super) const SAID_ENDINGS: &[&str] = &[
    "이야",
    "이에요",
    "예요",
    "이었어",
    "였어",
    "이었는데",
    "였는데",
    "이라는",
    "라는",
    "이라고",
    "라고",
    "이래",
    "인데",
    "이고",
    "이다",
    "씨",
    "님",
    "씨가",
    "씨는",
    "씨랑",
    "씨한테",
    "님이",
    "님은",
    "님이랑",
    "님한테",
    "한대",
    "했대",
    "했어",
    "했는데",
    "한다",
    "해서",
    "하는",
    "합니다",
    "된대",
    "됐어",
    "되는",
];

impl Privacy {
    /// Marks the words of record text the model saw (a search_records result,
    /// an earlier answer) as private.
    /// Each word is kept as written and without its particles (`stems`:
    /// "설화수에서" -> also "설화수", "민지의" -> also "민지"), and dates with marks
    /// also as said ("2026-03-15" -> also "3월", "15일"), so a query that
    /// writes them another way is still caught (`leaks`).
    pub(super) fn read(&mut self, text: &str) {
        let spelled = spell_dates(text);
        let mut words = words_of(text);
        if spelled != text {
            words.extend(words_of(&spelled));
        }
        // Two words written apart also as one ("모모 카페" -> "모모카페").
        for p in words.windows(2) {
            if !p.iter().any(|w| OWN_WORDS.contains(&w.as_str())) {
                let second = stems(&p[1]).into_iter();
                self.private.extend(second.map(|s| format!("{}{s}", p[0])));
            }
        }
        for w in words {
            let typed = &self.said_numbers;
            let runs: Vec<String> = digit_runs(&w)
                .into_iter()
                .filter(|d| !typed.contains(d))
                .collect();
            self.numbers.extend(runs);
            if !OWN_WORDS.contains(&w.as_str()) {
                self.private.extend(
                    stems(&w)
                        .into_iter()
                        .filter(|s| !OWN_WORDS.contains(&s.as_str())),
                );
            }
        }
    }

    /// Marks what `ask` looks for and the user did not type in `text`: a name as
    /// the records spell it ("세븐일래븐"), a value of the settings told another
    /// way. The prompt shows them also when no row found has them.
    pub(super) fn read_ask(&mut self, ask: &RecordAsk, text: &str) {
        let labels = ask.values.iter().map(|n| n.value.label.as_str());
        for w in labels
            .chain([ask.asked.as_str()])
            .flat_map(str::split_whitespace)
        {
            // An amount is the user's own ("만원" is kept as 10000).
            if w.chars().any(char::is_alphabetic) && !text.contains(w) {
                self.read(w);
            }
        }
    }

    /// Sets the user's date (`clock`): today and the days around it.
    pub(super) fn dated(&mut self, today: chrono::NaiveDate) {
        use chrono::Datelike;
        for d in today
            .pred_opt()
            .into_iter()
            .chain(today.iter_days().take(3))
        {
            self.clock.extend([
                d.year().to_string(),
                format!("{}년", d.year()),
                format!("{}월", d.month()),
                format!("{}일", d.day()),
            ]);
        }
    }

    /// Marks the words of one message the user typed as allowed (called for
    /// each of their messages in the chat); numbers the user typed stop
    /// counting as private. Words the message takes out ("김철수 말고") are
    /// not allowed by it.
    pub(super) fn typed(&mut self, text: &str) {
        let out_of = terms_of(text, true).out_of;
        let raw = words_of(text);
        for (i, w) in raw.iter().enumerate() {
            let swapped = raw.get(i + 1).is_some_and(|n| swap_next(w, n))
                || SWAPS.contains(&w.as_str())
                || swap_cut(w).is_some();
            let q = base_word(w);
            if swapped || (!q.is_empty() && out_of.contains(&q)) {
                continue;
            }
            self.numbers.retain(|n| !w.contains(n.as_str()));
            self.said_numbers.extend(digit_runs(w));
            self.said.extend(stems(w));
            if let Some(n) = raw.get(i + 1) {
                self.said
                    .extend(stems(n).into_iter().map(|s| format!("{w}{s}")));
            }
        }
        // Dates typed with marks count as said the way a query spells
        // them ("12/11" -> "12월", "11일").
        let spelled = spell_dates(text);
        if spelled != text {
            self.said
                .extend(words_of(&spelled).into_iter().filter(|w| date_word(w)));
        }
    }

    /// Words of `query` that may not go out (empty: it may). Uses up the
    /// user's agreement when this is the query agreed to.
    pub(super) fn check(&mut self, query: &str) -> Vec<String> {
        let leaks = self.leaks(query);
        if !leaks.is_empty() {
            // The agreed query, or part of it (a model may drop a word when
            // it sends it again): never a word the user did not see in it.
            let words = words_of(query);
            if self
                .approved
                .as_ref()
                .is_some_and(|ok| !words.is_empty() && words.iter().all(|w| ok.contains(w)))
            {
                self.approved = None;
                return Vec::new();
            }
        }
        leaks
    }

    /// Words of `query` that came from the records, not from the user's
    /// messages. Both sides are compared with particles off too ("설화수" is
    /// caught when the records say "설화수에서"); a word typed with a copula
    /// or verb ending counts as typed (`said_word`: "김민준이야", "결혼한대"),
    /// and so do two query words typed as one. Not counted: day words and the
    /// user's own date (`clock`), which a query adds for "오늘", and
    /// whitelisted words that are not places (a time, a fresh topic such as
    /// "날씨" or "환율", a currency or sport), which say nothing of the
    /// records. Other dates and small numbers do count: a record date
    /// ("3월 15일" of an appointment) must not go out.
    pub(super) fn leaks(&self, query: &str) -> Vec<String> {
        let words = words_of(query);
        // The clock's date words count only when every date word of the
        // query is the clock's or typed: in "3월 15일" from the records,
        // "15일" is not tomorrow.
        let clock_date = words
            .iter()
            .filter(|w| date_word(w))
            .all(|w| self.clock.contains(w) || self.said.contains(w));
        let generic = |w: &str| {
            DAY_WORDS.contains(&w)
                || (clock_date && self.clock.contains(w))
                || classify(w, true).is_some_and(|v| {
                    v.iter()
                        .all(|(k, _)| matches!(k, Kind::Time | Kind::Topic | Kind::Qual))
                })
        };
        let said = |w: &str| self.said_word(w);
        let common = |w: &str| COMMON_LATIN.contains(&w) || CODES.contains(&w);
        let private = |w: &str| stems(w).iter().any(|s| self.private.contains(s));
        // Two query words the user typed as one ("모모카페" -> "모모 카페").
        let paired: HashSet<usize> = words
            .windows(2)
            .enumerate()
            .filter(|(_, p)| said(&format!("{}{}", p[0], bare(&p[1]))))
            .flat_map(|(i, _)| [i, i + 1])
            .collect();
        let mut out: Vec<String> = words
            .iter()
            .enumerate()
            .filter(|(i, w)| !paired.contains(i) && !said(w) && !common(w) && !generic(w))
            .map(|(_, w)| w)
            .filter(|w| private(w) || digit_runs(w).iter().any(|d| self.numbers.contains(d)))
            .cloned()
            .collect();
        // A record word written apart in the query ("카카오 모빌리티" for
        // "카카오모빌리티"): the words of it the user did not say.
        for p in words.windows(2) {
            let joined = format!("{}{}", p[0], bare(&p[1]));
            if private(&joined) && !said(&joined) {
                out.extend(
                    p.iter()
                        .filter(|w| !said(w) && !common(w) && !generic(w))
                        .cloned(),
                );
            }
        }
        let mut once = HashSet::new();
        out.retain(|w| once.insert(w.clone()));
        out
    }

    /// The user typed `w`: as written, without its particles (`stems`,
    /// `said_person`), or with a whole copula or verb ending from
    /// `SAID_ENDINGS` on it ("김민준이야", "지수라는", "결혼한대"). The rest
    /// after `w` must be one of those endings exactly: a record's "서연" is
    /// not typed by "서연이화".
    pub(super) fn said_word(&self, w: &str) -> bool {
        self.said_stem(w)
            || self.said_person(w)
            || (w.chars().count() >= 2
                && self.said.iter().any(|s| {
                    s.strip_prefix(w)
                        .is_some_and(|rest| SAID_ENDINGS.contains(&rest))
                }))
    }

    /// The user typed `w` or a shorter form of it. A record word that may end
    /// here as a name does stops the search: "전주네" of the records is not the
    /// "전주" the user typed. 의 and 에 are always particles.
    fn said_stem(&self, w: &str) -> bool {
        for s in stems(w) {
            if self.said.contains(&s) {
                return true;
            }
            // "제주도" of the records is the "제주" the user typed.
            let place = |w: &str| PLACES.contains(&w);
            let same_place = place(&s) && s.strip_suffix('도').is_some_and(place);
            if self.private.contains(&s)
                && unhonored(&s) == s
                && !s.ends_with(['의', '에'])
                && !same_place
            {
                return false;
            }
        }
        false
    }

    /// The user typed `w`, a word for one of their people, perhaps with a
    /// particle `bare` leaves on ("딸" of "딸이", "엄마" of "엄마랑").
    pub(super) fn said_person(&self, w: &str) -> bool {
        people_word(w)
            && self
                .said
                .iter()
                .any(|s| s == w || (s.starts_with(w) && people_word(s)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_short_name_is_caught_whatever_its_particle() {
        for (record, query) in [
            ("민지의 생일은 1월 5일", "민지 선물 추천"),
            ("민준이는 매운 걸 못 먹음", "민준 선물 추천"),
            ("지은이가 좋아하는 것", "지은 선물 추천"),
            ("수진도 같이 감", "수진 선물 추천"),
            ("민지 생일", "민지의 선물 추천"),
        ] {
            let mut p = Privacy::default();
            p.typed("선물 추천 검색해줘");
            p.read(record);
            assert_eq!(p.leaks(query).len(), 1, "{record}: {query}");
        }
        let mut p = Privacy::default();
        p.read("모모 카페의 쿠폰");
        assert!(!p.leaks("모모카페 메뉴").is_empty());
    }

    #[test]
    fn a_name_spelled_as_the_records_have_it_stays_in() {
        // Mistyped, and looked for as some record spells it.
        let typed = "한빛술루션 미팅 했었나";
        let mut p = Privacy::default();
        p.typed(typed);
        let ask = RecordAsk {
            asked: "한빛솔루션 미팅".into(),
            ..RecordAsk::default()
        };
        p.read_ask(&ask, typed);
        assert!(!p.leaks("한빛솔루션 전화번호").is_empty());
        assert!(p.leaks("한빛술루션 미팅 장소").is_empty());
    }

    #[test]
    fn a_short_name_the_user_typed_may_go_out() {
        for (typed, record, query) in [
            ("민지의 콘서트 언제야", "민지", "민지 콘서트"),
            ("민준이는 어떤 배우야", "민준", "민준 배우"),
            ("지은이가 나온 드라마", "지은이", "지은 드라마"),
            ("수진도 나와?", "수진이", "수진"),
            ("민지 콘서트 언제야", "민지의 생일", "민지의 콘서트"),
            ("모모 카페의 메뉴", "모모카페", "모모카페 메뉴"),
            ("제주 맛집 추천해줘", "제주도 여행", "제주도 맛집"),
        ] {
            let mut p = Privacy::default();
            p.typed(typed);
            p.read(record);
            assert!(p.leaks(query).is_empty(), "{typed}: {:?}", p.leaks(query));
        }
    }

    #[test]
    fn a_name_with_a_typed_word_in_it_stays_in() {
        for (typed, record, query) in [
            ("전주 맛집 추천해줘", "전주네 다녀옴", "전주네 맛집"),
            ("전주 맛집 추천해줘", "전주네 다녀옴", "전주네는 어때"),
            ("김해 날씨 어때", "김해이 생일", "김해이 선물"),
        ] {
            let mut p = Privacy::default();
            p.typed(typed);
            p.read(record);
            assert!(!p.leaks(query).is_empty(), "{typed}: {query}");
        }
        let mut p = Privacy::default();
        p.typed("전주네 맛집 알려줘");
        p.read("전주네 다녀옴");
        assert!(p.leaks("전주네 맛집").is_empty());
    }

    #[test]
    fn short_latin_words_of_the_records_stay_in() {
        let mut p = Privacy::default();
        p.typed("병원 추천해줘");
        p.read("HIV 검사 받음, the usd of pc");
        assert_eq!(p.leaks("병원 추천 hiv"), ["hiv"]);
        assert!(p.leaks("the usd of pc").is_empty());
        p.typed("hiv 검사 병원 알려줘");
        assert!(p.leaks("병원 추천 hiv").is_empty());
    }
}
