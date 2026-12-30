//! Splitting Korean text into words and taking endings off.

use super::*;

/// Lowercased words of `s`, with thousands separators dropped ("16,500" -> "16500").
pub(super) fn words_of(s: &str) -> Vec<String> {
    words_cased(s).iter().map(|w| w.to_lowercase()).collect()
}

/// `words_of` with the case kept.
pub(super) fn words_cased(s: &str) -> Vec<String> {
    let chars: Vec<char> = s.chars().collect();
    let mut t = String::with_capacity(s.len());
    for (i, c) in chars.iter().enumerate() {
        let between_digits = *c == ','
            && i > 0
            && chars[i - 1].is_ascii_digit()
            && chars.get(i + 1).is_some_and(|n| n.is_ascii_digit());
        if !between_digits {
            t.push(*c);
        }
    }
    t.split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(str::to_string)
        .collect()
}

/// Runs of 3+ digits, years left out (a year alone tells nothing).
pub(super) fn digit_runs(w: &str) -> Vec<String> {
    w.split(|c: char| !c.is_ascii_digit())
        .filter(|d| d.len() >= 3)
        .filter(|d| !(d.len() == 4 && d.parse::<u32>().is_ok_and(|y| (1900..=2100).contains(&y))))
        .map(str::to_string)
        .collect()
}

/// Things that read like a one-letter `PERSONAL` word and its particle
/// ("나이" is not 나 + 이, "내의" not 내 + 의).
pub(super) const NOT_PERSONAL: &[&str] = &["나이", "제도", "제로", "저가", "제과", "내의", "제의"];

/// A word that makes the message about the user's own life.
pub(super) fn personal(w: &str) -> bool {
    DEEDS.contains(&w)
        || w == "돈"
        || (!NOT_PERSONAL.contains(&w)
            && PERSONAL_TAILS.iter().any(|t| w.strip_suffix(t).is_some_and(|b| PERSONAL.contains(&b))))
        || PRIVATE_STARTS.iter().any(|p| w.starts_with(p))
        || PRIVATE_PARTS.iter().any(|p| w.contains(p))
        || w.strip_prefix("암").is_some_and(|r| CANCER_TAILS.contains(&r))
        || (OWN_PREFIXES.iter().any(|p| w.starts_with(p)) && !w.starts_with("우리은행") && !w.starts_with("우리금융"))
        // Phone, account or card numbers.
        || w.split(|c: char| !c.is_ascii_digit()).any(|d| d.len() >= 6)
}

/// A pronoun or a word for one of the user's people, with its particle
/// ("나", "내가", "우리", "엄마한테", "남편", "친구랑"): `ready_query`
/// drops it when it is noise - a pronoun, one the user did not type, or
/// one next to a fresh topic at a place or time. Not a `PERSONAL` word for a thing
/// ("회사", "학교", "약"), which may be what is asked, and a one-letter
/// word only with the particles that word takes ("나는", "제가"; not
/// "나이", "제도", "저가").
pub(super) fn people_word(w: &str) -> bool {
    const THINGS: &[&str] = &["회사", "학교", "팀", "집", "약", "아파"];
    const SHORT_TAILS: &[&str] = &[
        "", "가", "는", "를", "의", "랑", "한테", "에게", "하고", "이", "은", "을", "이랑",
    ];
    if NOT_PERSONAL.contains(&w) {
        return false;
    }
    PERSONAL_TAILS.iter().any(|t| {
        w.strip_suffix(t).is_some_and(|b| {
            PERSONAL.contains(&b)
                && !THINGS.contains(&b)
                && (b.chars().count() > 1
                    || (SHORT_TAILS.contains(t)
                        // 이/은/을 only after a final consonant ("딸이", "형은").
                        && (!["이", "은", "을", "이랑"].contains(t) || batchim(b) == Some(true))))
        })
    })
}

/// A pronoun with its particle ("나", "내가", "우리", "제가"): a
/// `people_word` that is noise in a search box even when typed.
pub(super) fn pronoun(w: &str) -> bool {
    const PRONOUNS: &[&str] = &[
        "나",
        "내",
        "나의",
        "난",
        "제",
        "저",
        "저의",
        "우리",
        "우리집",
        "저희",
        "너",
        "네가",
        "니",
        "당신",
    ];
    people_word(w)
        && PERSONAL_TAILS
            .iter()
            .any(|t| w.strip_suffix(t).is_some_and(|b| PRONOUNS.contains(&b)))
}

/// The text holds a phone number written in groups ("010 1234 5678",
/// "010-1234-5678"); `personal` catches one written as one run of digits.
pub(super) fn phone_number(text: &str) -> bool {
    crate::literal_regex(r"\d{2,4}[\s.\-]+\d{3,4}[\s.\-]+\d{4}").is_match(text)
}

/// The final consonant of a Hangul syllable as its place among the 28 (0:
/// none, 4: ㄴ, 8: ㄹ, 17: ㅂ, 19: ㅅ, 20: ㅆ). None: not a syllable.
pub(super) fn jong(c: char) -> Option<u32> {
    ('가'..='힣').contains(&c).then(|| (c as u32 - 0xAC00) % 28)
}

/// The last letter of `w` is a Hangul syllable with a final consonant
/// (None: not Hangul, either particle form may follow).
pub(super) fn batchim(w: &str) -> Option<bool> {
    let c = w.chars().last()? as u32;
    (0xAC00..=0xD7A3)
        .contains(&c)
        .then(|| !(c - 0xAC00).is_multiple_of(28))
}

/// A word the whitelist does not know, with its particle off where that is
/// plain ("삼성전자는" -> "삼성전자", "하이닉스로" -> "하이닉스";
/// "반포자이" and "경부고속도로" stay).
pub(super) fn bare(w: &str) -> String {
    let long = |b: &str, n: usize| b.chars().count() >= n;
    for p in [
        "은요",
        "는요",
        "이요",
        "에서는",
        "에서",
        "에는",
        "에게",
        "한테",
        "께서",
        "으로는",
        "으로",
        "이랑",
        "하고",
        "까지",
        "부터",
        "처럼",
        "보다",
    ] {
        if let Some(b) = w.strip_suffix(p).filter(|b| long(b, 2)) {
            return b.to_string();
        }
    }
    // One-letter particles that depend on the letter before: 은/이/을/과 after
    // a final consonant, 는/가/를/와/랑 after a vowel, 로 after a vowel or ㄹ.
    for (p, after_consonant) in [
        ("은", true),
        ("이", true),
        ("을", true),
        ("과", true),
        ("는", false),
        ("가", false),
        ("를", false),
        ("와", false),
        ("랑", false),
        ("로", false),
    ] {
        if let Some(b) = w.strip_suffix(p).filter(|b| long(b, 2)) {
            let fits = match batchim(b) {
                None => true,
                Some(has) => {
                    has == after_consonant
                        || (p == "로"
                            && b.chars()
                                .last()
                                .is_some_and(|c| (c as u32 - 0xAC00) % 28 == 8))
                }
            };
            if fits && !(p == "로" && b.ends_with('도')) {
                return b.to_string();
            }
        }
    }
    for p in ["도", "의", "에", "만", "요"] {
        if let Some(b) = w.strip_suffix(p).filter(|b| long(b, 3)) {
            return b.to_string();
        }
    }
    w.to_string()
}

/// `bare` for record search words: "주간회의", "고객문의" keep their 의,
/// a noun ending and not the particle. Only for searching records: the web
/// privacy check keeps plain `bare`, so a record's "김민정의" still marks
/// "김민정" as a record word.
pub(super) fn record_bare(w: &str) -> String {
    const NOUN_UI: [&str; 15] = [
        "회의", "문의", "강의", "논의", "협의", "합의", "정의", "주의", "동의", "건의", "토의",
        "심의", "질의", "결의", "예의",
    ];
    if NOUN_UI.iter().any(|n| w.ends_with(n)) {
        return w.to_string();
    }
    bare(w)
}

/// `bare`, with an honorific after a name off too ("김민준씨가" ->
/// "김민준", "박영희님" -> "박영희").
pub(super) fn unhonored(w: &str) -> String {
    let b = bare(w);
    let name = b
        .strip_suffix('씨')
        .or_else(|| b.strip_suffix('님'))
        .filter(|n| n.chars().count() >= 2)
        .map(str::to_string);
    name.unwrap_or(b)
}

/// `w` and every shorter form of it a particle may have been put on:
/// "민준이는" -> "민준이", "민준"; "민지의" -> "민지". `bare` keeps a
/// one-letter particle on two letters and takes off one layer only, which
/// would let a name from the records pass as another word. For telling whose
/// a word is (`Privacy`), never for making a query.
pub(super) fn stems(w: &str) -> Vec<String> {
    let mut out = vec![w.to_string()];
    let mut cur = w.to_string();
    for _ in 0..4 {
        let (b, u) = (bare(&cur), unhonored(&cur));
        let next = if u != cur {
            if b != cur && b != u {
                out.push(b);
            }
            u
        } else {
            let cut = ["도", "의", "에", "만", "요", "이", "네", "야"]
                .iter()
                .find_map(|p| cur.strip_suffix(p))
                .filter(|s| s.chars().count() >= 2);
            match cut {
                Some(s) => s.to_string(),
                None => break,
            }
        };
        out.push(next.clone());
        cur = next;
    }
    out
}

/// A word that is grammar, not a subject: a verb or adjective form, or a
/// one-letter stem left after a particle ("먹는" -> "먹").
pub(super) fn verbish(w: &str) -> bool {
    let b = bare(w);
    let jong = |c: char| {
        (0xAC00..=0xD7A3)
            .contains(&(c as u32))
            .then(|| (c as u32 - 0xAC00) % 28)
    };
    let last_two: Vec<char> = w.chars().rev().take(2).collect();
    // "맞는", "먹는": 는 after a final consonant is a verb ending, not a particle.
    let verb_neun =
        last_two.len() == 2 && last_two[0] == '는' && jong(last_two[1]).is_some_and(|j| j != 0);
    // "본", "갈": a one-letter verb form (final ㄴ or ㄹ).
    let short_verb = w.chars().count() == 1
        && w.chars()
            .next()
            .and_then(jong)
            .is_some_and(|j| j == 4 || j == 8);
    // "기다릴게", "물어볼게요": a first-person "will" (ㄹ + 게).
    let will = ["게요", "께요", "게", "께"]
        .iter()
        .find_map(|e| w.strip_suffix(e))
        .and_then(|s| s.chars().last())
        .and_then(jong)
        .is_some_and(|j| j == 8);
    (b != w && b.chars().count() < 2)
        || verb_neun
        || short_verb
        || will
        || VERBISH.iter().any(|e| w.ends_with(e))
        || VERB_ENDINGS.iter().any(|e| w.ends_with(e))
}

/// A predicate the whitelist does not know in a question (`PREDICATES`,
/// "나빠", "챙겨야", "어디쯤이야"): grammar, never part of a query.
pub(super) fn predicate(w: &str) -> bool {
    let ends = [
        "혀", "빠", "이야", "겨야", "져야", "봐야", "와야", "써야", "줘야", "어야", "아야", "여야",
        "려야",
    ];
    w.chars().count() >= 2 && (PREDICATES.contains(&w) || ends.iter().any(|e| w.ends_with(e)))
}

/// The kinds of words a search made without asking may carry.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Kind {
    Place,
    Time,
    /// What a topic is about: a currency, a sport, transit, rain or snow.
    Qual,
    Topic,
    Part,
}

/// A whole word (no particle) as a whitelisted word. `rain`: 비 and 눈 count
/// (the message asks about rain or snow, or the text is a query already sent).
pub(super) fn token_of(b: &str, rain: bool) -> Option<(Kind, String)> {
    let kind = if PLACES.contains(&b) {
        Kind::Place
    } else if TIMES.contains(&b) {
        Kind::Time
    } else if CURRENCIES.contains(&b)
        || SPORTS.contains(&b)
        || TRANSIT.contains(&b)
        || SCOPES.contains(&b)
        || (rain && (b == "비" || b == "눈"))
    {
        Kind::Qual
    } else if TOPICS.contains(&b)
        || TOPICS
            .iter()
            .any(|t| b.strip_prefix(t).is_some_and(|r| NOUN_TAILS.contains(&r)))
    {
        Kind::Topic
    } else if PARTS.contains(&b) {
        Kind::Part
    } else {
        return None;
    };
    Some((kind, b.to_string()))
}

/// A word as whitelisted words: exact names only, after a known particle
/// ("부산은요" -> 부산, "오후엔" -> 오후), or two written together
/// ("서울날씨" -> 서울 + 날씨, "달러환율"). None: not whitelisted.
pub(super) fn classify(w: &str, rain: bool) -> Option<Vec<(Kind, String)>> {
    let bases = || {
        PARTICLES
            .iter()
            .filter_map(|p| w.strip_suffix(p).filter(|b| !b.is_empty()))
    };
    if let Some(t) = bases().find_map(|b| token_of(b, rain)) {
        return Some(vec![t]);
    }
    // Two written together: a place, time or qualifier, then a topic (or
    // rain): "서울날씨", "달러환율", "오늘비". Not "오후" + "엔" ("오후엔").
    bases().find_map(|b| {
        b.char_indices().skip(1).find_map(|(i, _)| {
            let (x, y) = (token_of(&b[..i], rain)?, token_of(&b[i..], rain)?);
            let topic = y.0 == Kind::Topic || (rain && (y.1 == "비" || y.1 == "눈"));
            (matches!(x.0, Kind::Place | Kind::Time | Kind::Qual) && topic).then(|| vec![x, y])
        })
    })
}

/// Rain or snow coming, asked or forecast: "비 와?", "눈이 올까", "비 오나요",
/// "비소식" - not "비교", "눈이 오늘따라 아파", "눈이 와서 좋아", "비오는
/// 날 노래". The verb must end its word. Reads `tidy` text.
pub(super) fn rain_or_snow(text: &str) -> bool {
    crate::literal_regex(concat!(
        " (비|눈)(가|이|는|도)? ?",
        "(와|와요|올까|올까요|올지|올래|오나|오나요|오니|오냐|오려나|온대|온대요|올 확률|올확률|올 예정|",
        "내려|내려요|내릴까|내릴까요|내릴지|내리나|내리나요|내리니|소식|예보)( |$)",
    ))
    .is_match(&format!(" {}", words_of(&tidy(text)).join(" ")))
}

/// The message lowercased, with laughs and marks that carry nothing taken
/// out ("넵ㅎㅎ", "응~"), rain written together split ("오늘비와?" ->
/// "오늘 비 와?"), and a yes written together with what follows split
/// ("응서울기준으로" -> "응 서울기준으로").
pub(super) fn tidy(text: &str) -> String {
    let t: String = text
        .to_lowercase()
        .replace("ㅇㅋ", "오케이")
        .chars()
        .map(|c| {
            if "ㅋㅎㅠㅜ~!^".contains(c) {
                ' '
            } else {
                c
            }
        })
        .collect();
    let rain = crate::literal_regex(concat!(
        "(^|\\s|오늘|내일|모레|지금|주말|이따|낼|밤|저녁|아침|오전|오후)(비|눈)(가|이|는|도)?",
        "(와요|와|올까요|올까|올지|오나요|오나|오니|오냐|오려나|온대요|온대|내려요|내려|내릴까요|내릴까|내리나요|내리나|내리니)",
    ));
    let t = rain.replace_all(&t, "$1 $2$3 $4").into_owned();
    let t = spell_dates(&t);
    let t = t.trim_start().to_string();
    let first: String = t.chars().take_while(|c| c.is_alphanumeric()).collect();
    for y in YES_GLUED {
        if let Some(rest) = first.strip_prefix(y).filter(|r| !r.is_empty()) {
            if !is_yes_word(&first) {
                if let Some(parts) = glued_pieces(rest) {
                    return format!("{y} {}{}", parts.join(" "), &t[first.len()..]);
                }
            }
        }
    }
    t
}

/// A question word that asks how something is or will be ("어때", "어떨",
/// "어떨지", "어떻게", "어땠어"): grammar, never part of a query.
pub(super) fn asking_word(w: &str) -> bool {
    w == "어떤"
        || ["어떨", "어떻", "어때", "어떠", "어땠", "어떄"]
            .iter()
            .any(|p| w.starts_with(p))
}

/// A guess ending: a verb form ending in ㄹ or ㄴ ("추울", "어떨", "올",
/// "좋은") followed by a guess ("추울 것 같아", "더울 거야", "좋을 듯") -
/// not a noun before 거 ("애플 거 주가": Apple's).
pub(super) fn guess_form(w: &str, next: Option<&String>, then: Option<&String>) -> bool {
    let jong = w
        .chars()
        .last()
        .filter(|c| (0xAC00..=0xD7A3).contains(&(*c as u32)))
        .map(|c| (c as u32 - 0xAC00) % 28);
    let guess = next.is_some_and(|n| {
        n.starts_with('듯')
            || ((n.starts_with('것') || n.starts_with('거'))
                && (n.contains('같')
                    || ["거야", "거예요", "거에요", "거래", "거냐", "거니"].contains(&n.as_str())
                    || (["것", "거"].contains(&n.as_str())
                        && then.is_some_and(|t| t.starts_with('같')))))
    });
    jong.is_some_and(|j| j == 4 || j == 8) && guess
}

/// `w` read as known pieces written together: whitelisted words (with
/// their particles), yes and request words, and fillers of two letters or
/// more ("서울기준으로다시알려줘" -> 서울기준으로 + 다시 + 알려줘). None
/// when any part is not known.
pub(super) fn glued_pieces(w: &str) -> Option<Vec<String>> {
    let cuts: Vec<usize> = w.char_indices().map(|(i, _)| i).chain([w.len()]).collect();
    let known = |p: &str| {
        classify(p, false).is_some()
            || is_yes_word(p)
            || request_word(p)
            || (p.chars().count() >= 2 && FILLERS.contains(&p))
    };
    // best[k]: pieces of w[..cuts[k]] (fewest pieces, longest first).
    let mut best: Vec<Option<Vec<String>>> = vec![None; cuts.len()];
    best[0] = Some(Vec::new());
    for k in 1..cuts.len() {
        for j in 0..k {
            let Some(head) = &best[j] else { continue };
            let piece = &w[cuts[j]..cuts[k]];
            if known(piece) && best[k].as_ref().is_none_or(|b| b.len() > head.len() + 1) {
                let mut v = head.clone();
                v.push(piece.to_string());
                best[k] = Some(v);
            }
        }
    }
    best.pop().flatten()
}

/// The digit runs of `s`, leading zeros off ("1965-03-15" -> 1965, 3, 15).
pub(super) fn digit_groups(s: &str) -> Vec<String> {
    s.split(|c: char| !c.is_ascii_digit())
        .filter(|d| !d.is_empty())
        .map(|d| {
            let t = d.trim_start_matches('0');
            if t.is_empty() { "0" } else { t }.to_string()
        })
        .collect()
}

/// A place with its administrative ending ("서울특별시", "부산광역시", "수원시").
pub(super) fn place_form(w: &str) -> bool {
    PARTICLES.iter().filter_map(|p| w.strip_suffix(p)).any(|b| {
        PLACES.iter().any(|p| {
            b.strip_prefix(p).is_some_and(|r| {
                ["특별시", "광역시", "특별자치시", "특별자치도", "시", "도"].contains(&r)
            })
        })
    })
}

/// Currency codes the model may add ("환율 USD").
pub(super) const CODES: &[&str] = &[
    "usd", "jpy", "eur", "cny", "gbp", "krw", "cad", "aud", "chf", "hkd",
];

/// A currency code, or a small amount in a currency or a temperature
/// ("100엔", "1달러", "25도"); never a long number.
pub(super) fn unit_word(w: &str) -> bool {
    let digits = w.chars().take_while(char::is_ascii_digit).count();
    CODES.contains(&w)
        || ((1..=5).contains(&digits)
            && (CURRENCIES.contains(&&w[digits..]) || ["원", "도"].contains(&&w[digits..])))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn things_that_look_like_a_pronoun_are_not_personal() {
        for w in [
            "나이",
            "제도",
            "제로",
            "저가",
            "제과",
            "내의",
            "제의",
            "나이는",
            "제도가",
        ] {
            assert!(!personal(w), "{w}");
            assert!(!people_word(w), "{w}");
        }
        for w in [
            "나", "내가", "나도", "저도", "너도", "나만", "딸도", "형도", "집에", "팀은", "약이",
            "내과",
        ] {
            assert!(personal(w), "{w}");
        }
        for w in ["나는", "제가", "내", "딸이"] {
            assert!(people_word(w), "{w}");
        }
    }

    #[test]
    fn every_particle_comes_off_a_stem() {
        for (w, stem) in [
            ("민지의", "민지"),
            ("민준이는", "민준"),
            ("지은이가", "지은"),
            ("수진도", "수진"),
            ("김민준씨가", "김민준"),
        ] {
            assert!(stems(w).contains(&stem.to_string()), "{w}: {:?}", stems(w));
        }
        for w in [
            "서연이화",
            "김해인",
            "김민준호",
            "서연한",
            "이수역",
            "민지",
            "의의",
        ] {
            assert_eq!(stems(w), [w], "{w}");
        }
    }
}
