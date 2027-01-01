//! The values the user set up (a payment's 상태, 구매처, 분류; a goal's 상태)
//! and quoted text, as a message names them: each is one thing to look for.
//!
//! Split at its spaces, "접수 완료" became a search for "접수" ("완료" is filler
//! everywhere else), and the ledger answered with nothing. A value named here
//! is taken out of the message before its words are read, and filters the rows
//! by its own column (`sql`), so counts and sums are of exactly those rows.
//! Used by: recall.rs (`ask_with_records`, `plan`), search.rs (the model's own
//! search).

use super::*;

/// A column whose values the user sets up.
#[derive(Debug, PartialEq)]
pub(super) struct Field {
    /// `option_items.set_key`.
    key: &'static str,
    /// The table of `SOURCES` it belongs to.
    pub(super) table: &'static str,
    /// The column in that table's query.
    column: &'static str,
    /// Its name in a row as the model reads it (`describe`).
    name: &'static str,
}

/// What a payment is at least, and at most ("5만원 넘는 거"): no value of the
/// user's, but rows are told by it the same way. The label is the won.
static AT_LEAST: Field = Field {
    key: "expense.at_least",
    table: "expenses",
    column: "e.amount",
    name: "금액",
};
static AT_MOST: Field = Field {
    key: "expense.at_most",
    table: "expenses",
    column: "e.amount",
    name: "금액",
};

const FIELDS: &[Field] = &[
    Field {
        key: "expense.status",
        table: "expenses",
        column: "s.label",
        name: "상태",
    },
    Field {
        key: "expense.location",
        table: "expenses",
        column: "l.label",
        name: "구매처",
    },
    Field {
        key: "expense.item",
        table: "expenses",
        column: "i.label",
        name: "분류",
    },
    Field {
        key: "goal.status",
        table: "goals",
        column: "s.label",
        name: "상태",
    },
    Field {
        key: "goal.category",
        table: "goals",
        column: "c.label",
        name: "분류",
    },
];

impl Field {
    /// How a payment's amount stands to the label; None for a value of the user's.
    fn sign(&self) -> Option<&'static str> {
        [(&AT_LEAST, ">="), (&AT_MOST, "<=")]
            .iter()
            .find(|f| f.0.key == self.key)
            .map(|f| f.1)
    }

    /// "금액 10,000원 이하".
    fn amount(&self, labels: &[&str]) -> Option<String> {
        let side = match self.sign()? {
            ">=" => "이상",
            _ => "이하",
        };
        let won: Vec<String> = labels.iter().map(|l| won(l.parse().unwrap_or(0))).collect();
        Some(format!("금액 {} {side}", won.join(", ")))
    }

    /// The field named right before a value ("상태가 완료인", "구매처 현금인").
    fn before(&self) -> &'static regex::Regex {
        crate::literal_regex(match self.name {
            "상태" => r"상태(가|는|이|은|를|도)?\s*:?\s*$",
            "구매처" => {
                r"(구매처|결제처|구입처|사용처|결제\s*수단)(가|는|이|은|를|도)?\s*:?\s*$"
            }
            _ => r"(분류|카테고리|품목|항목|종류)(가|는|이|은|를|도)?\s*:?\s*$",
        })
    }

    /// The field named right after one, or the value said to be set ("완료
    /// 상태인", "음식 카테고리", "게임으로 분류된"). `any`: not for a word that may
    /// ask for the field itself ("진행 상태 알려줘").
    fn after(&self, any: bool) -> &'static regex::Regex {
        crate::literal_regex(match (self.name, any) {
            ("상태", true) => {
                r"^\s*상태|^(으로|로|이라고|라고)\s*(표시|등록|설정|저장|적|되어|돼|된)"
            }
            ("상태", false) => {
                r"^\s*상태\s*(인|의|로|에|만|였|이고|거|것|건|목표|지출|금액)|^(으로|로)\s*(표시|등록|설정|되어|돼|된)"
            }
            ("구매처", _) => {
                r"^\s*(구매처|결제처|구입처|사용처)|^(으로|로|이라고|라고)\s*(표시|등록|설정|저장|적|되어|돼|된)"
            }
            _ => {
                r"^\s*(분류|카테고리|품목|항목|종류)|^(으로|로|이라고|라고)\s*(분류|표시|등록|지정|설정|저장|적|되어|돼|된)"
            }
        })
    }
}

/// A value the user set up.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct SetValue {
    pub(super) field: &'static Field,
    pub(super) label: String,
    /// Some row has it. A place no payment has ("쿠팡" paid by card) is looked
    /// for as a word, which may be in a name.
    pub(super) used: bool,
}

impl SetValue {
    /// A state or a place: no word for things in general, unlike a category or a
    /// price.
    pub(super) fn is_own(&self) -> bool {
        ["상태", "구매처"].contains(&self.field.name)
    }
}

/// A value a message names: rows with it, or (`not`) without it.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Named {
    pub(super) value: SetValue,
    pub(super) not: bool,
}

/// Every value of `FIELDS` (archived ones too: old rows keep them).
pub(super) fn all(c: &Connection) -> Result<Vec<SetValue>> {
    let mut st = c.prepare(
        "SELECT o.set_key, o.label,
                EXISTS (SELECT 1 FROM expenses e WHERE o.id IN (e.status_id, e.location_id, e.item_id))
                OR EXISTS (SELECT 1 FROM goals g WHERE o.id IN (g.status_id, g.category_id))
         FROM option_items o ORDER BY o.sort, o.id",
    )?;
    let rows = st.query_map([], |r| {
        Ok((
            r.get::<_, Option<String>>(0)?.unwrap_or_default(),
            r.get::<_, Option<String>>(1)?.unwrap_or_default(),
            r.get::<_, bool>(2)?,
        ))
    })?;
    let mut out = Vec::new();
    for row in rows {
        let (key, label, used) = row?;
        if let Some(field) = FIELDS.iter().find(|f| f.key == key) {
            if !letters(&label).is_empty() {
                out.push(SetValue { field, label, used });
            }
        }
    }
    Ok(out)
}

/// The words of every 상태 ("접수", "완료").
pub(super) fn state_words(set: &[SetValue]) -> Vec<String> {
    let states = set.iter().filter(|v| v.field.name == "상태");
    let words = states.flat_map(|v| v.label.split(|c: char| !c.is_alphanumeric()));
    let long = words.filter(|w| w.chars().count() >= 2);
    long.map(str::to_lowercase).collect()
}

/// Whether `text` ends in a category of payments with more before it ("별그룹
/// 굿즈에"): more likely those of it than a name that happens to have both.
pub(super) fn ends_in_sort(text: &str, set: &[SetValue]) -> bool {
    let Some((_, last)) = text.trim().rsplit_once(' ') else {
        return false;
    };
    set.iter().any(|v| {
        v.field.key == "expense.item"
            && v.used
            && last
                .strip_prefix(v.label.as_str())
                .is_some_and(|r| r.is_empty() || date_end(r))
    })
}

/// Payments of two places or more are asked for.
pub(super) fn several_places(values: &[Named]) -> bool {
    let of = |n: &&Named| n.value.field.key == "expense.location" && !n.not;
    values.iter().filter(of).count() > 1
}

/// `values` as the kind of rows and the state they are in: "게임 목표 총 몇 개고
/// 완료는 몇 개야?" counts the finished of the games. With no state, what is
/// named is counted among all rows.
pub(super) fn kind_and_state(values: &[Named]) -> (Vec<Named>, Vec<Named>) {
    let (state, kind): (Vec<Named>, Vec<Named>) = values
        .iter()
        .cloned()
        .partition(|n| n.value.field.name == "상태");
    match state.is_empty() {
        true => (state, kind),
        false => (kind, state),
    }
}

/// The won of "만", "5만", "1만5천", "10,000", "십만".
fn won_of(text: &str) -> Option<i64> {
    const DIGITS: &str = "일이삼사오육칠팔구";
    let (mut all, mut part, mut n) = (0i64, 0i64, 0i64);
    for c in text.chars().filter(|c| *c != ',' && !c.is_whitespace()) {
        let digit = c.to_digit(10).map(i64::from);
        if let Some(d) = digit {
            n = n.checked_mul(10)?.checked_add(d)?;
        } else if let Some(d) = DIGITS.chars().position(|x| x == c) {
            n = i64::try_from(d).ok()? + 1;
        } else if c == '만' {
            all = all.checked_add((part + n).max(1).checked_mul(10_000)?)?;
            (part, n) = (0, 0);
        } else {
            let unit = match c {
                '십' => 10,
                '백' => 100,
                '천' => 1_000,
                _ => return None,
            };
            part = part.checked_add(n.max(1).checked_mul(unit)?)?;
            n = 0;
        }
    }
    Some(all + part + n).filter(|n| *n > 0)
}

/// The amounts that tell the payments asked for ("만원 이하로 산 굿즈", "5만원 넘는
/// 취미 지출", "3만원대"), and `text` without them. Not those of a sum ("이번 달
/// 30만원 넘게 썼나?").
pub(super) fn prices(text: &str) -> (String, Vec<Named>) {
    let said = crate::literal_regex(concat!(
        r"(^|\s)((?:\d[\d,]*|[일이삼사오육칠팔구십백천]+)?\s?[천백]?만?(?:\s?\d?천)?)\s?원?(?:을|이|를|보다|도)?\s?",
        r"(이하|아래|밑|미만|안\s?되는|안\s?하는|안\s?넘는|이상|초과|넘는|넘게|넘은|대)(로|의|인|짜리|만|은|는)?($|[\s?？!.,])",
    ));
    let sum = crate::literal_regex(r"^\s*(썼|쓰|쓸|나갔|나가|나왔|들었|될|됐|되|돼|넘)");
    let mut found = Vec::new();
    let mut rest = String::new();
    let mut at = 0;
    let mut from = 0;
    while let Some(c) = said.captures_at(text, from) {
        let (Some(all), Some(end)) = (c.get(0), c.get(5)) else {
            break;
        };
        // The space after one goes before the next.
        from = end.start().max(from + 1);
        let Some(n) = won_of(&c[2]) else {
            continue;
        };
        // "3 이상" is no money.
        if n < 1_000 || sum.is_match(&text[all.end()..]) {
            continue;
        }
        let how: String = c[3].split_whitespace().collect();
        let mut push = |field: &'static Field, won: i64| {
            found.push(Named {
                value: SetValue {
                    field,
                    label: won.to_string(),
                    used: true,
                },
                not: false,
            });
        };
        match how.as_str() {
            "이하" | "아래" | "밑" | "안넘는" => push(&AT_MOST, n),
            "미만" | "안되는" | "안하는" => push(&AT_MOST, n - 1),
            "이상" => push(&AT_LEAST, n),
            "대" => {
                // "10만원대" to 199,999원, "15만원대" to 159,999원.
                let mut unit = 1;
                while n % (unit * 10) == 0 {
                    unit *= 10;
                }
                push(&AT_LEAST, n);
                push(&AT_MOST, n + unit - 1);
            }
            _ => push(&AT_LEAST, n + 1),
        }
        rest += &text[at..all.start()];
        rest.push(' ');
        at = end.start();
    }
    rest += &text[at..];
    (rest, found)
}

/// `text` without its spaces, in small letters: "접수완료" is "접수 완료".
fn letters(text: &str) -> Vec<char> {
    text.chars()
        .filter(|c| !c.is_whitespace())
        .flat_map(char::to_lowercase)
        .collect()
}

/// The table a question is about, when its words say so: what a value that
/// says little by itself ("완료", "음식") is taken for.
pub(super) fn table_said(text: &str) -> Option<&'static str> {
    use recall::Domain;
    let paid = || {
        // "준비 중인 거 얼마야?", "현금 쓴거": only payments have amounts.
        let amount = concat!(
            r"얼마|금액|합계|총액|총합|총\s*금액|합치면|더하면|합쳐|합산|빠져\s*나|나간|나감|",
            r"(쓴|산|시킨|주문한|결제한)\s*(거|것|건|게|데|돈|물건)",
        );
        let written = r"일기|메모|노트|기록|회의록|글\s*쓴";
        crate::literal_regex(amount).is_match(text) && !crate::literal_regex(written).is_match(text)
    };
    match recall::signal_of(text, None) {
        Some(Domain::Money) => Some("expenses"),
        Some(Domain::Goal) => Some("goals"),
        _ if paid() => Some("expenses"),
        Some(Domain::Work) => Some("work"),
        // "존재할거야" sounds like a plan too: only with the plans named.
        Some(Domain::Plan) => crate::literal_regex("할\\s*일|일정|약속|예약|스케줄|투두")
            .is_match(text)
            .then_some("tasks"),
        Some(Domain::Food | Domain::Daily) | None => None,
    }
}

/// The quoted parts of `text`: (where the opening quote is, where the
/// closing one is), as places among its letters.
fn quotes(text: &[char]) -> Vec<(usize, usize)> {
    const PAIRS: &[(char, char)] = &[
        ('"', '"'),
        ('“', '”'),
        ('‘', '’'),
        ('\'', '\''),
        ('「', '」'),
        ('『', '』'),
        ('`', '`'),
    ];
    let mut out = Vec::new();
    let mut i = 0;
    while i < text.len() {
        let close = PAIRS.iter().find(|p| p.0 == text[i]).and_then(|p| {
            // Not an apostrophe ("it's").
            let apart = i == 0 || !text[i - 1].is_alphanumeric() || p.0 != '\'';
            let end = text[i + 1..]
                .iter()
                .take(QUOTE_MAX + 1)
                .position(|c| *c == p.1)?;
            (apart && end > 0 && !text[i + 1..i + 1 + end].contains(&'\n')).then_some(i + 1 + end)
        });
        match close {
            Some(j) => {
                out.push((i, j));
                i = j + 1;
            }
            None => i += 1,
        }
    }
    out
}

/// Letters of a quoted part that may be the name of a thing; longer ones are
/// passages.
const QUOTE_MAX: usize = 40;

/// States said of anything ("완료한 할 일"): one is a payment's or a goal's
/// only when the message says so. Any of two letters counts as one.
const COMMON: &[&str] = &["진행중", "미완료", "준비중", "처리중", "대기중"];

/// What every payment is: "결제된 금액" is not those in the state "결제완료".
const DEEDS: &[&str] = &["구매", "결제", "지출", "주문", "구입", "완료"];

/// Days that may stand right before a value ("지난달접수완료", "12월음식").
const DAYS: &str = concat!(
    r"\d{1,4}년|\d{1,2}월달?|\d{1,2}일|지난달|저번달|이번달|지지난달|지난주|저번주|이번주|",
    r"작년|올해|재작년|어제|오늘|그제|최근|요즘|이달",
);

/// What may be written on a value with no space between: particles, endings
/// and the words of the question ("접수완료된거얼마", "음식이랑게임빼고"). Anything
/// else makes it a longer word ("배송완료일", "게임기", "음식점").
const GLUED: &str = concat!(
    r"[은는이가을를의에로도만과와랑고나엔]|에서|에는|에선|에서는|으로|으로는|이랑|하고|이고|이나|까지|부터|",
    r"인|인데|인가|인지|라고|이라고|라는|이라는|[야임다네요돈]|이야|이지|이다|예요|에요|이에요|였|였던|이었|이었던|",
    r"[된됀댄됐됬돼되됨한했함해]|되어|되었|되는|하는|하던|되지|[안않못]|아직|받|받은|있|있는|있던|",
    r"중|중인|중에|중에서|[건거것게꺼껀걸데]|상태|처리|표시|등록|금액|가격|내역|지출|목표|결제|비용|[비값쪽]|",
    r"합계|총액|총합|총금액|[총합]|합쳐|합쳐서|합치면|합산|개수|갯수|목록|리스트|전부|전체|모두|둘다|각각|나머지|",
    r"[산쓴낸씀]|나간|나가는|나감|샀|썼|냈|나갔|얼마|얼마나|얼마치|어치|[몇개번]|뭐|어|냐|니|지|는지|음|좀|",
    r"보여|알려|[줘줄]|찾아|정리|",
    r"빼고|빼구|뺴고|빼면|[뺀빼외]|말고|말구|제외|제외하고|제하고|이외|외에|아닌|아님|아니고|",
    r"물건|상품|주문|[ㅋㅎㅠㅜㅇ]|\d",
);

/// How a value is left out with all those joined to it ("음식이랑 게임 빼고").
/// The first group; else only it is ("접수 완료랑 배송 완료 안 된 거").
const NOT: &str = concat!(
    r"^(?:이|가|은|는|을|를|도|된|한|인)?\s*(?:상태)?(?:이|가|은|는|를|인)?\s*",
    r"(?:거|것|건|게|꺼|애들)?만?(?:이|가|은|는|를)?\s*(?:아직\s*)?(?:도\s*)?",
    r"(?:(말고|말구|빼고|빼구|뺴고|빼면|빼서|빼줘|뺀|빼\s|빼$|제외|제하고|이외|외에|외\s|외$|아니라|아니고|아닌|아님)",
    r"|[안않못]\s*[된됀댄됐됬돼한했]|(?:되|하)지\s*[안않못])",
    r"(?:\S*\s*나머지|는|은)?",
);

/// What may stand between two values that are said as one list.
const JOINED: &str =
    r"^(?:으로|로|에서|된\s*거|인\s*거)?\s*(?:이랑|랑|하고|과|와|,|/|\+|및|이나|나|그리고)?\s*$";

/// What `find` read in a message.
#[derive(Debug, Default, PartialEq)]
pub(super) struct Said {
    pub(super) values: Vec<Named>,
    /// The message without them.
    pub(super) rest: String,
    /// One is set against what was asked before ("접수 완료는?", "게임만",
    /// "음식은 빼고").
    pub(super) set_apart: bool,
}

/// How `find` looks for a value.
#[derive(Clone, Copy, PartialEq)]
enum Form {
    Label,
    /// What several labels may share: one of several in a label ("취소/환불"),
    /// the word before its brackets ("계좌이체(국민)"), a short name ("카뱅").
    OneOf,
    /// The end of a 상태 of several words ("준비 중" of "물품 준비 중").
    End,
    /// What a 상태 that is done says was done ("접수된" of "접수 완료").
    Done,
    /// With one letter mistyped ("접수완뇨").
    Typo,
}

/// Values by other names people use for them.
const SHORT: &[(&str, &str)] = &[
    ("음식", "식비"),
    ("식사", "식비"),
    ("외식", "식비"),
    ("의류", "옷값"),
    ("네이버페이", "네페"),
    ("카카오뱅크", "카뱅"),
    ("토스뱅크", "토뱅"),
    ("케이뱅크", "케뱅"),
];

/// What `v` is looked for as: (letters, how).
fn forms(v: &SetValue, set: &[SetValue]) -> Vec<(Vec<char>, Form)> {
    let mut out = vec![(letters(&v.label), Form::Label)];
    let push = |out: &mut Vec<(Vec<char>, Form)>, s: String, form| {
        let s = letters(&s);
        if s.len() >= 2 && !out.iter().any(|o| o.0 == s) {
            out.push((s, form));
        }
    };
    // Typed without its marks ("취소환불", "계좌이체국민").
    let plain = titles::plain(&v.label);
    push(&mut out, plain, Form::Label);
    let parts: Vec<&str> = v.label.split(['/', ',']).collect();
    if parts.len() > 1 {
        for p in parts {
            push(&mut out, p.to_string(), Form::OneOf);
        }
    }
    // "계좌이체(국민)": "국민은행 계좌이체", "계좌이체 국민", any "계좌이체".
    if let Some((head, rest)) = v.label.split_once('(') {
        let inner = rest.trim_end_matches(')').trim();
        let head = head.trim();
        if !head.is_empty() && !inner.is_empty() {
            for bank in ["", "은행"] {
                for by in ["", "에서", "으로", "로"] {
                    push(&mut out, format!("{inner}{bank}{by}{head}"), Form::Label);
                }
                push(&mut out, format!("{head}{inner}{bank}"), Form::Label);
            }
            push(&mut out, head.to_string(), Form::OneOf);
            // Alone only when it can be nothing else ("우리" is a word, and
            // the start of "우리은행").
            let other = |s: &&SetValue| s.label != v.label && s.label.starts_with(inner);
            if inner != "우리" && !set.iter().any(|s| other(&s)) {
                push(&mut out, inner.to_string(), Form::OneOf);
            }
        }
    }
    for (_, short) in SHORT.iter().filter(|s| s.0 == v.label.replace(' ', "")) {
        push(&mut out, (*short).to_string(), Form::OneOf);
    }
    if v.field.name != "상태" {
        return out;
    }
    let words: Vec<&str> = v.label.split_whitespace().collect();
    for i in 1..words.len() {
        let end = letters(&words[i..].concat());
        if end.len() >= 3 {
            out.push((end, Form::End));
        }
    }
    let whole: String = out[0].0.iter().collect();
    if let Some(s) = whole.strip_suffix("완료") {
        if s.chars().count() >= 2 && !DEEDS.contains(&s) {
            out.push((s.chars().collect(), Form::Done));
        }
    }
    out
}

/// "접수된 거", "배송이 끝난", "배송 아직 안 된": after `Form::Done`. The first
/// two groups: not done.
const DONE: &str = concat!(
    r"^(?:이|가|은|는|도|만)?\s*(?:아직\s*)?(?:([안않못덜])\s*|(?:다|모두|이미|벌써)\s*)?",
    r"(?:된|됀|댄|됐|됬|됨|되었|되어|돼|한|했|(되지\s*(?:않|못)\p{L}*)|끝난|끝났)\p{L}*",
);

/// Whether `a` is `b` with one letter mistyped: one syllable off by one of
/// its parts ("완뇨" for "완료"). Only for four letters or more.
pub(super) fn mistyped(a: &[char], b: &[char]) -> bool {
    let parts = |c: char| {
        let n = (c as u32).checked_sub(0xAC00).filter(|n| *n < 11172)?;
        Some([n / 588, n % 588 / 28, n % 28])
    };
    let mut off = a.iter().zip(b).filter(|(x, y)| x != y);
    let (Some((x, y)), None) = (off.next(), off.next()) else {
        return false;
    };
    a.len() >= 4
        && a.len() == b.len()
        && parts(*x)
            .zip(parts(*y))
            .is_some_and(|(x, y)| x.iter().zip(&y).filter(|(p, q)| p != q).count() == 1)
}

/// A value found in a message, with its places among the letters.
struct Hit<'a> {
    /// The value's own letters.
    from: usize,
    to: usize,
    /// With what goes with it: its field, its particle.
    start: usize,
    end: usize,
    name: &'a [char],
    form: Form,
    named: Named,
    /// Left out with those joined to it.
    all_out: bool,
}

/// The values of `set` that `text` names, spacing aside, and the text
/// without them. `table`: what the text is about (`table_said`, or the table
/// of a search the model makes). `names`: names of records in the text, which
/// a category or a place is not taken out of ("게임 패스"). Quotes help, and
/// are not needed.
///
/// - A 상태 of four letters or more ("접수 완료", "물품 준비 중") as it stands,
///   or said shorter ("접수된 거", "준비 중인 거").
/// - A short 상태 ("완료", "배송중"): with something that makes it one ("완료된
///   목표", "상태가 완료인").
/// - A place or a category: when the message is about the table it is of
///   ("음식 얼마야", "현금으로 쓴 돈"), or says its field ("음식 카테고리").
pub(super) fn find(text: &str, set: &[SetValue], table: Option<&str>, names: &[String]) -> Said {
    let said = find_in(text, set, table, names);
    // "음식 중에 접수 완료된 거": a state of payments makes it about payments.
    let of = said.values.first().map(|n| n.value.field.table);
    match table {
        None if of.is_some() => find_in(text, set, of, names),
        _ => said,
    }
}

fn find_in(text: &str, set: &[SetValue], table: Option<&str>, records: &[String]) -> Said {
    let chars: Vec<char> = text.chars().collect();
    let quoted = quotes(&chars);
    // The letters without spaces and quotes, each with its place.
    let marks: HashSet<usize> = quoted.iter().flat_map(|q| [q.0, q.1]).collect();
    let bare: Vec<(usize, char)> = chars
        .iter()
        .enumerate()
        .filter(|(i, c)| !c.is_whitespace() && !marks.contains(i))
        .flat_map(|(i, c)| c.to_lowercase().map(move |l| (i, l)))
        .collect();
    let mut names: Vec<(Vec<char>, Form, &SetValue)> = set
        .iter()
        .flat_map(|v| forms(v, set).into_iter().map(move |(n, f)| (n, f, v)))
        .collect();
    let whole = names
        .iter()
        .filter(|n| n.1 == Form::Label && n.0.len() >= 4);
    let typos: Vec<_> = whole.map(|n| (n.0.clone(), Form::Typo, n.2)).collect();
    names.extend(typos);
    // The longest first: "구매 완료" before "완료". Of equal ones, a label
    // before a part of one, then the table asked about.
    names.sort_by_key(|(n, f, v)| {
        (
            *f == Form::Typo,
            std::cmp::Reverse(n.len()),
            *f != Form::Label,
            Some(v.field.table) != table,
        )
    });
    let Some(glue) = Glue::new(set) else {
        return Said::default();
    };
    // Names of records: a category in one is not what is asked for.
    let held: Vec<(usize, usize)> = records
        .iter()
        .filter_map(|r| {
            let at = text[..text.find(r.as_str())?].chars().count();
            Some((at, at + r.chars().count()))
        })
        .collect();

    let mut hits: Vec<Hit> = Vec::new();
    for (name, form, v) in &names {
        for at in 0..bare.len().saturating_sub(name.len() - 1) {
            let run = &bare[at..at + name.len()];
            let same = || run.iter().map(|b| b.1).eq(name.iter().copied());
            let close = || {
                let run: Vec<char> = run.iter().map(|b| b.1).collect();
                mistyped(&run, name)
            };
            if !(if *form == Form::Typo { close() } else { same() }) {
                continue;
            }
            let (from, to) = (run[0].0, run[name.len() - 1].0 + 1);
            // "준비 중" of two states stands for both.
            let shared = |h: &Hit| {
                matches!(form, Form::End | Form::OneOf)
                    && h.form == *form
                    && h.name == &name[..]
                    && (h.from, h.to) == (from, to)
            };
            if hits
                .iter()
                .any(|h| from < h.end && h.start < to && !shared(h))
            {
                continue;
            }
            if v.field.name != "상태" && held.iter().any(|h| h.0 <= from && to <= h.1) {
                continue;
            }
            // Alone between quotes.
            let inside = quoted.iter().find(|q| {
                q.0 < from
                    && to <= q.1
                    && chars[q.0 + 1..from].iter().all(|c| c.is_whitespace())
                    && chars[to..q.1].iter().all(|c| c.is_whitespace())
            });
            let (start, end) = inside.map_or((from, to), |q| (q.0, q.1 + 1));
            let before: String = chars[..start].iter().collect();
            let after: String = chars[end..].iter().collect();
            if inside.is_none() && !glue.before(&before) {
                continue;
            }
            let said = Place {
                table,
                quoted: inside.is_some(),
                before: &before,
                after: &after,
                glue: &glue,
            };
            let Some(read) = said.read(v, name, *form) else {
                continue;
            };
            hits.push(Hit {
                from,
                to,
                start: start - read.lead,
                end: end + read.tail,
                name,
                form: *form,
                named: Named {
                    value: (*v).clone(),
                    not: read.not,
                },
                all_out: read.all_out,
            });
        }
    }
    // In the order they were said.
    hits.sort_by_key(|h| (h.from, h.to));
    // "음식이랑 게임 빼고": both are left out. "접수 완료 음식 빼고" leaves out the
    // food only, of those received.
    for i in (1..hits.len()).rev() {
        if !(hits[i].named.not && hits[i].all_out) {
            continue;
        }
        let (a, b) = (&hits[i - 1], &hits[i]);
        let between: String = chars[a.to.min(b.from)..b.from].iter().collect();
        let listed = crate::literal_regex(JOINED).is_match(between.trim_matches(['"', '\'', '`']));
        let said = !between.trim().is_empty() || a.named.value.field == b.named.value.field;
        if (listed && said) || (a.from, a.to) == (b.from, b.to) {
            hits[i - 1].named.not = true;
            hits[i - 1].all_out = true;
        }
    }
    let mut out = Said::default();
    let mut at = 0;
    for h in &hits {
        if h.start > at {
            out.rest.extend(&chars[at..h.start]);
        }
        out.rest.push(' ');
        at = at.max(h.end);
        let after: String = chars[h.to..].iter().collect();
        let apart = crate::literal_regex(
            r#"^["'`”’]?\s*(으로|로|에서|인|된|한)?\s*(거|것|건|게|꺼)?(은|는|만|도|이랑|까지)($|[^\p{L}]|\s)"#,
        );
        out.set_apart |= h.all_out || apart.is_match(&after);
        if !out.values.contains(&h.named) {
            out.values.push(h.named.clone());
        }
    }
    out.rest.extend(&chars[at..]);
    if let Some(s) = states_told(&out.rest, set, table, &out.values) {
        out.values.extend(s.values);
        out.rest = s.rest;
    }
    out
}

/// States told by what they mean, when no 상태 is named: "끝낸 목표", "아직
/// 시작 안 한 목표", "남은 목표"; "아직 안 온 택배".
fn states_told(text: &str, set: &[SetValue], table: Option<&str>, found: &[Named]) -> Option<Said> {
    if found.iter().any(|n| n.value.field.name == "상태") {
        return None;
    }
    let of = |table: &str, ks: &[&str], not: bool| -> Vec<Named> {
        set.iter()
            .filter(|v| v.field.table == table && v.field.name == "상태")
            .filter(|v| ks.iter().any(|k| v.label.replace(' ', "").contains(k)))
            .map(|v| Named {
                value: v.clone(),
                not,
            })
            .collect()
    };
    let taken = |m: regex::Match| format!("{} {}", &text[..m.start()], &text[m.end()..]);
    if table == Some("goals") {
        // "목표까지 얼마 남았어?": an amount or days, not goals.
        if crate::literal_regex(r"까지|얼마|며칠|기간|시간|금액|돈").is_match(text) {
            return None;
        }
        const DONE: &[&str] = &["완료", "달성"];
        const GONE: &[&str] = &["완료", "달성", "폐기", "포기", "취소", "중단"];
        const TELLS: &[(&str, &[&str], bool)] = &[
            (
                r"(?:아직\s*)?(?:손도\s*[안못]\s*[댄댔대]\S*|시작\s*(?:도\s*)?안\s*한|안\s*시작한|시작\s*전인?|시작하지\s*않은|안\s*한)",
                &["예정", "시작전", "대기"],
                false,
            ),
            (
                r"(?:아직\s*)?(?:[안못]\s*(?:끝난|끝낸|끝냈|이룬|달성한|한)|(?:끝나|끝내|달성하|이루)지\s*[않못]\S*|미완료|남은|남았\S*|남아\S*|남음)",
                GONE,
                true,
            ),
            (
                r"(?:이미\s*|벌써\s*|다\s*)?(?:끝낸|끝난|끝냈던|달성한|달성했던|이룬|해낸|성공한)|(?:^|\s)다\s*한",
                DONE,
                false,
            ),
            (
                r"(?:지금\s*|현재\s*)?(?:하고\s*있는|하는\s*중인?|진행하고\s*있는|진행하는)",
                &["진행"],
                false,
            ),
        ];
        return TELLS.iter().find_map(|(re, labels, not)| {
            let m = crate::literal_regex(re).find(text)?;
            let values = of("goals", labels, *not);
            (!values.is_empty()).then(|| Said {
                values,
                rest: taken(m),
                set_apart: false,
            })
        });
    }
    if table.is_some_and(|t| t != "expenses") {
        return None;
    }
    // "배송 다 온 것 중에": here already.
    let here = r"(?:배송|택배|물건)\s*(?:이|은|는)?\s*(?:다|이미|벌써)\s*(?:온|왔\S*|도착\S*)";
    if let Some(m) = crate::literal_regex(here).find(text) {
        let values = of("expenses", &["배송완료", "도착", "수령"], false);
        return (!values.is_empty()).then(|| Said {
            values,
            rest: taken(m),
            set_apart: false,
        });
    }
    // "연락 안 온 거 있어?" is about something else: only with nothing but the
    // thing bought.
    let m = crate::literal_regex(concat!(
        r"(?:(?:배송|도착)\S*\s*)?(?:아직\s*)?(?:[안못]\s*(?:온|왔|받은|받았|도착)\S*|도착\s*(?:을\s*)?(?:안|못)\s*[한했]\S*)",
        r"|(?:배송\s*)?오(?:는|고\s*있는)\s*중\S*",
        r"|언제\s*(?:와|옴|오\S*|도착\S*)|뭐\s*오\S*(?:\s*했\S*)?",
    ))
    .find(text)?;
    let rest = taken(m);
    // By the word: "산" is not in "부산".
    let thing = crate::literal_regex("택배|배송|물건|상품|주문|시킨|^산($|거|것|건|게|물건)");
    let of_rows = crate::literal_regex(recall::OF_ROWS);
    let other = record_words(&rest).0;
    let bought = text.split_whitespace().any(|w| thing.is_match(w));
    let plain = text[m.start()..].contains('거') && text.contains("아직");
    // "아직 안 온 굿즈": a category of payments.
    let label = |v: &SetValue| v.field.key == "expense.item";
    let sort = |w: &String| set.iter().any(|v| label(v) && v.label == *w);
    let sorted = found.iter().any(|n| label(&n.value)) || other.iter().any(sort);
    let about = |w: &String| thing.is_match(w) || of_rows.is_match(w) || sort(w);
    let waited = sorted && text.contains("아직");
    if !(waited || (bought || plain || sorted) && other.iter().all(about)) {
        return None;
    }
    // "아직 안 온 택배": no word to look for in a name.
    let rest = crate::literal_regex("택배|배송")
        .replace_all(&rest, " ")
        .into_owned();
    // Ordered and not here yet: never one that says the payment alone is done.
    const COMING: &[&str] = &["접수", "준비", "배송중", "발송", "출고", "주문", "대기"];
    let values = of("expenses", COMING, false);
    (!values.is_empty()).then_some(Said {
        values,
        rest,
        set_apart: false,
    })
}

/// Whether `text` asks if something is in the one 상태 of `values` ("… 진행중이야?",
/// "… 배송완료됐어"): nothing comes after it but the question.
pub(super) fn asks_whether(text: &str, values: &[Named]) -> bool {
    let [one] = values else {
        return false;
    };
    if one.not || one.value.field.name != "상태" {
        return false;
    }
    let bare: String = text.chars().filter(|c| c.is_alphanumeric()).collect();
    let label: String = letters(&one.value.label).into_iter().collect();
    let ends = crate::literal_regex(
        r"^(중|상태)?(이야|야|임|이냐|냐|인가|인가요|인지|이지|이니|맞아|맞나|맞지|됐어|됐나|됐음|했어|했나|했음|된거야|된건가)$",
    );
    bare.rfind(&label)
        .is_some_and(|at| ends.is_match(&bare[at + label.len()..]))
}

/// What may be written together with a value (`DAYS`, `GLUED`, and the other
/// values: "우리은행으로산음식얼마").
struct Glue {
    all: regex::Regex,
    labels: Vec<Vec<char>>,
}

impl Glue {
    /// None only if a label made no pattern, which `regex::escape` rules out.
    fn new(set: &[SetValue]) -> Option<Glue> {
        let mut labels: Vec<Vec<char>> = set.iter().map(|v| letters(&v.label)).collect();
        labels.retain(|l| l.len() >= 2);
        labels.sort_by_key(|l| std::cmp::Reverse(l.len()));
        let escaped: Vec<String> = labels
            .iter()
            .map(|l| regex::escape(&l.iter().collect::<String>()))
            .collect();
        let values = escaped.join("|");
        let all = regex::Regex::new(&format!("^(?:{DAYS}|{GLUED}|{values})*$")).ok()?;
        Some(Glue { all, labels })
    }

    /// Whether a value may begin after `before`: a space, a mark, a day or
    /// another value with its particle.
    fn before(&self, before: &str) -> bool {
        let run: Vec<char> = before
            .chars()
            .rev()
            .take_while(|c| c.is_alphanumeric())
            .collect();
        let run: String = run.iter().rev().collect();
        self.all.is_match(&run.to_lowercase())
    }

    /// The letters written on a value that stands before `after`.
    fn run(after: &str) -> String {
        after
            .chars()
            .take_while(|c| c.is_alphanumeric())
            .flat_map(char::to_lowercase)
            .collect()
    }

    /// Whether a value may end before `after`.
    fn after(&self, after: &str) -> bool {
        self.all.is_match(&Self::run(after))
    }

    /// How many of the letters of `text` go with the value before it: up to
    /// the next value written on it ("으로산" of "으로산음식얼마").
    fn until_next(&self, text: &str) -> usize {
        let chars: Vec<char> = text.chars().flat_map(char::to_lowercase).collect();
        (0..chars.len())
            .find(|&i| self.labels.iter().any(|l| chars[i..].starts_with(l)))
            .unwrap_or(chars.len())
    }

    /// Letters of `after` that belong to the value before it: the particle or
    /// ending on it, and the words that say what it is ("상태로 등록된",
    /// "분류로").
    fn tail(&self, after: &str) -> usize {
        crate::literal_regex(concat!(
            r"^[\p{L}\p{N}]*",
            r"(\s*(상태|처리된|처리한|중인|분류|품목|카테고리|항목|구매처|결제처)[\p{L}\p{N}]*)?",
            r"(\s*(분류|표시|등록|지정|설정|저장|적힌|적혀|되어|돼)[\p{L}\p{N}]*(\s*있는)?)?",
        ))
        .find(after)
        .map_or(0, |m| self.until_next(m.as_str()))
    }
}

/// Where a value's letters stand in a message.
struct Place<'a> {
    table: Option<&'a str>,
    /// Alone between quotes.
    quoted: bool,
    before: &'a str,
    after: &'a str,
    glue: &'a Glue,
}

/// A value read: left out of the rows or not (with those joined to it), and
/// how many letters around it go with it.
struct Read {
    not: bool,
    all_out: bool,
    lead: usize,
    tail: usize,
}

impl Place<'_> {
    /// `name` (of `v`) read as that value; None when it is not said as one.
    fn read(&self, v: &SetValue, name: &[char], form: Form) -> Option<Read> {
        let own = self.table == Some(v.field.table);
        let any = own || self.table.is_none();
        let thing = r"^\s*\p{L}?\s*(거|것|건|게|금액|물건|상품|지출|내역|돈|결제)";
        let size = |m: regex::Match| m.as_str().chars().count();
        if form == Form::Done {
            let done = crate::literal_regex(DONE).captures(self.after)?;
            let all = done.get(0)?;
            let rest = &self.after[all.end()..];
            // "접수한거": the thing may be written on the ending.
            let of_rows = || {
                let on_it = crate::literal_regex(r"\p{L}(거|것|건|게|물건|상품)\p{L}*$");
                any && (crate::literal_regex(thing).is_match(rest) || on_it.is_match(all.as_str()))
            };
            return (own || of_rows()).then_some(Read {
                not: done.get(1).is_some() || done.get(2).is_some(),
                all_out: false,
                lead: 0,
                tail: self.glue.until_next(all.as_str()),
            });
        }
        let not = crate::literal_regex(NOT).captures(self.after);
        let field = v.field.before().find(self.before).map(size);
        let word: String = name.iter().collect();
        // "상태가 완료인 목표", "완료 상태인 것" - not "진행 상태 알려줘", which
        // asks for every state.
        let as_field = field.is_some() || v.field.after(word != "진행").is_match(self.after);
        let read = Read {
            not: not.is_some(),
            all_out: not.as_ref().is_some_and(|n| n.get(1).is_some()),
            lead: field.unwrap_or(0),
            tail: not
                .as_ref()
                .and_then(|n| n.get(0))
                .map_or_else(|| self.glue.tail(self.after), size),
        };
        let ends = self.glue.after(self.after);
        let meant = if v.field.name != "상태" {
            // "정기 결제" are the subscriptions.
            let other = word == "정기"
                && crate::literal_regex(r"^(적|권|\s*(결제|구독|적금|예금|검진|점검))")
                    .is_match(self.after);
            !other
                && ((any && (self.quoted || (as_field && ends))) || (own && ends && self.says(v)))
        } else if name.len() > 2 && !COMMON.contains(&word.as_str()) {
            self.quoted || read.not || ends
        } else if as_field {
            any
        } else {
            // "진행한 목표" is any goal worked on, "진행 상황" none of them.
            let said = if word == "진행" {
                r"^\s*(중|인|된|되는|되고|하고|목표)"
            } else {
                concat!(
                    r"^\s*(된|한|인|중|됐|했|됨|함|임|받|목표|지출|거($|\s|[가는])|것|건($|\s)|금액|내역|",
                    r"상품|물건|주문|결제|얼마|총|합계|합쳐|몇|만($|\s)|은|는)",
                )
            };
            // "취소한 거 있어?" when "취소/환불" is a state.
            let of_rows =
                || any && form == Form::OneOf && crate::literal_regex(thing).is_match(self.after);
            (own || of_rows())
                && ends
                && (self.quoted || read.not || crate::literal_regex(said).is_match(self.after))
        };
        meant.then_some(read)
    }

    /// A place or a category that rows can be told by: some row has it, or it
    /// would be read as other words ("계좌이체(국민)", "생활 용품"). One no row
    /// has ("쿠팡", paid by card) is looked for as a word.
    fn says(&self, v: &SetValue) -> bool {
        v.used || !v.label.trim().chars().all(char::is_alphanumeric)
    }
}

/// The quoted names in `text` that some record has (`known`), each with its
/// spaces closed up ("서울 출장" -> "서울출장", found with the spacing aside:
/// `LOOSE_LETTERS`), so it is looked for as one thing. Others stay as typed:
/// a quoted date, a word no record has, a passage.
/// Returns (the text, the names as typed).
pub(super) fn join_quoted(
    text: &str,
    today: chrono::NaiveDate,
    known: &dyn Fn(&str) -> bool,
) -> (String, Vec<String>) {
    let chars: Vec<char> = text.chars().collect();
    let (mut out, mut names) = (String::new(), Vec::new());
    let mut at = 0;
    for (from, to) in quotes(&chars) {
        let name: String = chars[from + 1..to].iter().collect();
        let name = name.split_whitespace().collect::<Vec<_>>().join(" ");
        let one: String = name.split(' ').collect();
        if !name.contains(' ')
            || one.chars().count() < LOOSE_LETTERS
            || !record_spans(&name, today).is_empty()
            || !known(&one)
        {
            continue;
        }
        out.extend(&chars[at..from]);
        out += &one;
        at = to + 1;
        names.push(name);
    }
    out.extend(&chars[at..]);
    (out, names)
}

/// The values of the question before (`prior`) with those said now: a field
/// said again is the new one's ("접수 완료" then "배송완료는?"), others stay ("그중에
/// 게임만"). `more`: added to them ("배송완료까지 합치면").
pub(super) fn gone_on(prior: &[Named], new: &[Named], more: bool) -> Vec<Named> {
    let field = |a: &Named, b: &Named| a.value.field == b.value.field;
    let stays = |p: &&Named| {
        let of = || new.iter().filter(|n| field(n, p));
        // "게임 빼고" of food and games leaves the food.
        more || of().all(|n| n.not && n.value.label != p.value.label)
    };
    let mut out: Vec<Named> = prior.iter().filter(stays).cloned().collect();
    for n in new {
        let told = n.not && out.iter().any(|o| field(o, n) && !o.not);
        if !told && !out.contains(n) {
            out.push(n.clone());
        }
    }
    out
}

/// As the arguments of a search keep them.
pub(super) fn to_json(values: &[Named]) -> Value {
    values
        .iter()
        .map(|n| json!({ "field": n.value.field.key, "label": n.value.label, "not": n.not }))
        .collect()
}

/// `to_json` read back; one of an unknown field is left out.
pub(super) fn from_json(v: &Value) -> Vec<Named> {
    v.as_array()
        .into_iter()
        .flatten()
        .filter_map(|x| {
            Some(Named {
                value: SetValue {
                    field: FIELDS
                        .iter()
                        .chain([&AT_LEAST, &AT_MOST])
                        .find(|f| x["field"] == f.key)?,
                    label: x["label"].as_str()?.to_string(),
                    used: true,
                },
                not: x["not"] == json!(true),
            })
        })
        .collect()
}

/// `values` by field, rows with them before rows without them.
fn by_field(values: &[Named]) -> Vec<(&'static Field, bool, Vec<&str>)> {
    let mut out: Vec<(&'static Field, bool, Vec<&str>)> = Vec::new();
    for n in values {
        let f = n.value.field;
        match out.iter_mut().find(|o| o.0 == f && o.1 == n.not) {
            Some(o) => o.2.push(&n.value.label),
            None => out.push((f, n.not, vec![&n.value.label])),
        }
    }
    out.sort_by_key(|o| o.1);
    out
}

/// The condition on the rows of `table` that `values` name, each label added
/// to `ps` as a parameter. Column names come from `FIELDS` only.
pub(super) fn sql<P: From<String>>(values: &[Named], table: &str, ps: &mut Vec<P>) -> String {
    let mut out = String::new();
    for (f, not, labels) in by_field(values) {
        if f.table != table {
            continue;
        }
        if let Some(sign) = f.sign() {
            for l in &labels {
                ps.push(l.to_string().into());
                out += &format!(" AND {} {sign} CAST(?{} AS INTEGER)", f.column, ps.len());
            }
            continue;
        }
        let places: Vec<String> = labels
            .iter()
            .map(|l| {
                ps.push(l.to_string().into());
                format!("?{}", ps.len())
            })
            .collect();
        out += &format!(
            " AND coalesce({}, ''){} IN ({})",
            f.column,
            if not { " NOT" } else { "" },
            places.join(", ")
        );
    }
    out
}

/// As said to the model and the user: "상태가 '접수 완료'인", "상태가 '구매 완료'
/// 또는 '접수 완료'인, 분류가 '음식'이(가) 아닌".
pub(super) fn said(values: &[Named]) -> String {
    by_field(values)
        .iter()
        .map(|(f, not, labels)| {
            if let Some(amount) = f.amount(labels) {
                return format!("{amount}인");
            }
            format!(
                "{}가 '{}'{}",
                f.name,
                labels.join("' 또는 '"),
                if *not { "이(가) 아닌" } else { "인" }
            )
        })
        .collect::<Vec<_>>()
        .join(", ")
}

/// `said` for a short label: "상태 '접수 완료'".
pub(super) fn tag(values: &[Named]) -> String {
    by_field(values)
        .iter()
        .map(|(f, not, labels)| {
            if let Some(amount) = f.amount(labels) {
                return amount;
            }
            format!(
                "{} '{}'{}",
                f.name,
                labels.join("', '"),
                if *not { " 제외" } else { "" }
            )
        })
        .collect::<Vec<_>>()
        .join(", ")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set() -> Vec<SetValue> {
        [
            ("expense.status", "배송중"),
            ("expense.status", "배송완료"),
            ("expense.status", "취소/환불"),
            ("expense.status", "구매 완료"),
            ("expense.status", "물품 준비 중"),
            ("expense.status", "접수 완료"),
            ("expense.location", "현금"),
            ("expense.location", "계좌이체(국민)"),
            ("expense.location", "쿠팡"),
            ("expense.item", "음식"),
            ("expense.item", "생활 용품"),
            ("goal.status", "예정"),
            ("goal.status", "진행"),
            ("goal.status", "완료"),
            ("goal.category", "게임"),
        ]
        .into_iter()
        .map(|(key, label)| SetValue {
            field: FIELDS.iter().find(|f| f.key == key).unwrap(),
            label: label.to_string(),
            used: label != "쿠팡",
        })
        .collect()
    }

    #[test]
    fn an_amount_tells_the_payments_and_not_their_sum() {
        for (text, want) in [
            ("만원 이하로 산 굿즈 있나", "금액 10,000원 이하"),
            ("5만원 넘는 취미 지출", "금액 50,001원 이상"),
            ("1만5천원 미만인 거", "금액 14,999원 이하"),
            (
                "10,000원 이상 십만원 이하 지출",
                "금액 10,000원 이상, 금액 100,000원 이하",
            ),
            ("3만원대 선물", "금액 30,000원 이상, 금액 39,999원 이하"),
            // The whole month's, a count, a name.
            ("이번 달 30만원 넘게 썼나", ""),
            ("3개 이상 산 거", ""),
            ("만원 지하철", ""),
            ("천원도 안되는 결제 있었나", "금액 999원 이하"),
        ] {
            let (rest, found) = prices(text);
            assert_eq!(tag(&found), want, "{text}");
            assert_eq!(rest == text, want.is_empty(), "{text}");
        }
    }

    #[test]
    fn a_value_is_read_whole_with_or_without_quotes() {
        for (text, want) in [
            // A state of two words, however it is spaced or put.
            ("접수 완료 상태인 금액의 총합을 알려줘", "상태 '접수 완료'"),
            (
                "\"접수 완료\" 상태인 금액의 총합을 알려줘",
                "상태 '접수 완료'",
            ),
            ("`접수 완료` 금액 얼마야?", "상태 '접수 완료'"),
            ("접수완료된거 얼마", "상태 '접수 완료'"),
            ("배송 완료 몇 건이야", "상태 '배송완료'"),
            ("지난달접수완료얼마", "상태 '접수 완료'"),
            ("배송완료라고 적힌 거 얼마", "상태 '배송완료'"),
            ("접수완뇨 금액", "상태 '접수 완료'"),
            // Said shorter.
            ("아직 접수된 거 얼마야", "상태 '접수 완료'"),
            ("준비 중인 거 얼마야", "상태 '물품 준비 중'"),
            ("취소한 거 있어?", "상태 '취소/환불'"),
            (
                "국민은행 계좌이체로 보낸 돈 얼마야",
                "구매처 '계좌이체(국민)'",
            ),
            ("식비 얼마야", "분류 '음식'"),
            // Told by what it means.
            (
                "아직 안 온 택배 있어?",
                "상태 '배송중', '물품 준비 중', '접수 완료'",
            ),
            (
                "아직 안온 음식 많나",
                "분류 '음식', 상태 '배송중', '물품 준비 중', '접수 완료'",
            ),
            ("연락 안 온 거 있어?", ""),
            ("배송 다 온 것중에 얼마짜리", "상태 '배송완료'"),
            ("끝낸 목표 뭐 있어", "상태 '완료'"),
            ("목표 중에 손도 안댄거 뭐 있나", "상태 '예정'"),
            // Left out.
            ("접수 완료 말고 나머지 금액", "상태 '접수 완료' 제외"),
            ("배송 안 된 거 얼마야", "상태 '배송완료' 제외"),
            (
                "배송완료랑 접수 완료 빼고 얼마",
                "상태 '배송완료', '접수 완료' 제외",
            ),
            (
                "접수 완료 음식 빼고 얼마",
                "상태 '접수 완료', 분류 '음식' 제외",
            ),
            // Two at once, as one field.
            (
                "구매 완료랑 접수 완료 금액 각각",
                "상태 '구매 완료', '접수 완료'",
            ),
            // A short one only as a state, of the kind asked about.
            ("완료된 목표 몇 개야", "상태 '완료'"),
            ("목표에서 진행 상태만 보여줘", "상태 '진행'"),
            ("목표 진행 상태 알려줘", ""),
            ("완료한 할 일 뭐 있어?", ""),
            // A place and a category, by their field or as what was paid with.
            ("분류가 음식인 거 얼마야", "분류 '음식'"),
            ("생활 용품 금액 합계", "분류 '생활 용품'"),
            ("음식 얼마나 먹었지", "분류 '음식'"),
            ("게임 카테고리 목표 보여줘", "분류 '게임'"),
            ("현금으로 쓴 돈 얼마야", "구매처 '현금'"),
            ("구매처가 현금인 거 얼마야", "구매처 '현금'"),
            ("계좌이체(국민)으로 얼마 썼어", "구매처 '계좌이체(국민)'"),
            // No payment has it: its name may be in one's.
            ("쿠팡에서 쓴 돈 얼마야", ""),
            // Every payment is bought and paid; part of a longer word.
            ("구매한 거 얼마야", ""),
            ("배송완료일 언제야", ""),
        ] {
            let said = find(text, &set(), table_said(text), &[]);
            assert_eq!(tag(&said.values), want, "{text}");
        }
    }

    #[test]
    fn the_rest_of_a_message_is_without_the_value_and_its_field() {
        for (text, rest) in [
            (
                "지난달에 상태가 접수 완료인 거 얼마야",
                "지난달에 거 얼마야",
            ),
            (
                "내 가계부에 접수 완료 상태로 등록된 것만",
                "내 가계부에 것만",
            ),
        ] {
            let said = find(text, &set(), table_said(text), &[]).rest;
            let said: Vec<&str> = said.split_whitespace().collect();
            assert_eq!(said.join(" "), rest, "{text}");
        }
    }
}
