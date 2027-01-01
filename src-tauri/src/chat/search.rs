//! Searching the records: the tools the model calls and the search the app does itself.

use super::*;

/// The value if it is a real "YYYY-MM-DD" date, else None (the model's
/// from/to arguments are not trusted as-is).
pub(super) fn valid_date(v: &Value) -> Option<String> {
    let d = v.as_str()?.trim();
    chrono::NaiveDate::parse_from_str(d, "%Y-%m-%d")
        .ok()
        .map(|_| d.to_string())
}

/// The search words, under whichever name the model used for them.
pub(super) fn query_arg(args: &Value) -> String {
    for k in ["query", "keyword", "keywords", "q", "search", "text"] {
        match &args[k] {
            Value::String(v) if !v.trim().is_empty() => return v.trim().to_string(),
            Value::Array(a) if !a.is_empty() => {
                return a
                    .iter()
                    .filter_map(|x| x.as_str())
                    .collect::<Vec<_>>()
                    .join(" ")
            }
            _ => {}
        }
    }
    String::new()
}

/// search_records: one table when the model named it, else every table (a
/// small model often guesses the table wrong).
pub(super) fn search_records(app: &AppHandle, args: &Value) -> Result<(String, String)> {
    // On a connection of its own, as the app's own search: the screens do
    // not wait while every table is read.
    let (found, note) = match records_read(app) {
        Some(c) => search_records_in(&c, args, true),
        None => app
            .state::<AppState>()
            .db
            .with(|c| search_records_in(c, args, true)),
    }?;
    Ok((found, note))
}

/// `search_records` on a given connection (tests pass a copy). `narrow`
/// keeps only the rows with the most words; off when the words are
/// alternatives ("음식 식비 먹"), where a row needs only one.
pub(super) fn search_records_in(
    c: &Connection,
    args: &Value,
    narrow: bool,
) -> Result<(String, String)> {
    let mut args = args.clone();
    // "접수 완료" the model looks for: a state the user set up, not two words.
    if args.get("values").is_none() {
        let table = source(args["table"].as_str().unwrap_or("")).map(|s| s.key);
        let said = values::find(&query_arg(&args), &values::all(c)?, table, &[]);
        if let (Some(first), Some(o)) = (said.values.first(), args.as_object_mut()) {
            for k in ["keyword", "keywords", "q", "search", "text"] {
                o.remove(k);
            }
            o.insert("query".into(), json!(said.rest.trim()));
            o.insert("table".into(), json!(first.value.field.table));
            o.insert("values".into(), values::to_json(&said.values));
        }
    }
    // "업무 기록" as the search words means: the work table, newest first.
    // Such words are never looked for in the rows themselves.
    let words: Vec<String> = query_arg(&args)
        .split_whitespace()
        .map(str::to_string)
        .collect();
    let named = words.iter().find_map(|w| source(w));
    let rest: Vec<&str> = words
        .iter()
        .map(|w| w.as_str())
        .filter(|w| source(w).is_none() && !GENERIC.contains(w))
        .collect();
    if rest.len() != words.len() {
        if let Some(o) = args.as_object_mut() {
            // Only when nothing else is asked for: in "아이작 게임 메모", 메모
            // is the purchase's memo, not the memos table.
            if rest.is_empty()
                && source(o.get("table").and_then(|t| t.as_str()).unwrap_or("")).is_none()
            {
                if let Some(src) = named {
                    o.insert("table".into(), json!(src.key));
                }
            }
            o.insert("query".into(), json!(rest.join(" ")));
            for k in ["keyword", "keywords", "q", "search", "text"] {
                o.remove(k);
            }
        }
    }
    let args = &args;
    let query = query_arg(args);
    // Rows that have several of the words ("아버지 생신 선물") stand for the
    // rest, which share only one ("선물"): a small model picks the wrong
    // row out of a long list.
    let n_words = query.split_whitespace().take(MAX_WORDS).count();
    let floor = |best: usize| {
        if narrow && n_words >= 2 && best >= 2 {
            best
        } else {
            0
        }
    };
    if let Some(src) = source(args["table"].as_str().unwrap_or("")) {
        let rows = find_rows(c, src, args)?;
        let (body, total) = rows_text(src, args, &rows, floor(best_of(&rows)), 15);
        return Ok((body, format!("{total}건")));
    }
    if query.is_empty() && valid_date(&args["from"]).is_none() && valid_date(&args["to"]).is_none()
    {
        return Err(Error::msg("검색어(query)나 기간(from, to)을 넣으세요."));
    }
    search_tables(c, args, narrow, &[]).map(|(text, note, _)| (text, note))
}

/// The search of `search_records_in` over several tables: `only` (keys of
/// `SOURCES`, in no particular order), or all of them when empty. Returns
/// (text, note, the most words any row has).
pub(super) fn search_tables(
    c: &Connection,
    args: &Value,
    narrow: bool,
    only: &[&str],
) -> Result<(String, String, usize)> {
    let query = query_arg(args);
    let n_words = query.split_whitespace().take(MAX_WORDS).count();
    let floor = |best: usize| {
        if narrow && n_words >= 2 && best >= 2 {
            best
        } else {
            0
        }
    };
    let mut firsts = Vec::new();
    for src in SOURCES
        .iter()
        .filter(|s| only.is_empty() || only.contains(&s.key))
    {
        let rows = find_rows(c, src, args)?;
        if !rows.is_empty() {
            firsts.push((src, rows));
        }
    }
    let top = firsts.iter().map(|f| best_of(&f.1)).max().unwrap_or(0);
    let least = floor(top);
    let mut parts = Vec::new();
    let mut all = 0;
    for (src, rows) in &firsts {
        if best_of(rows) < least {
            continue;
        }
        let (body, total) = rows_text(src, args, rows, least, 5);
        all += total;
        parts.push(body);
    }
    let place = if only.is_empty() {
        "모든 기록"
    } else {
        "기록"
    };
    if parts.is_empty() {
        return Ok((
            format!("{place}에서 '{query}'에 맞는 기록이 없습니다."),
            "0건".into(),
            0,
        ));
    }
    Ok((
        format!("{place}에서 검색한 결과입니다.\n\n{}", parts.join("\n\n")),
        format!("{all}건"),
        top,
    ))
}

/// Words of a record search that are looked for.
pub(super) const MAX_WORDS: usize = 6;

/// Nouns of one syllable that are asked about ("옷 산 거", "술 마신 날").
pub(super) const ONE_SYLLABLE: &[&str] = &[
    "옷", "술", "밥", "약", "책", "빵", "꽃", "차", "폰", "펜", "집",
];

/// Whether `hay` (lowercased) has the search word `w`. Most words match
/// anywhere ("콰삭킹" in "BHC콰삭킹콤보"), but a word of one syllable or a
/// short Latin one only on its own: "책" is not in "책상", "ai" not in
/// "portraits". A particle may follow ("옷을", "술값").
pub(super) fn has_word(hay: &str, w: &str) -> bool {
    let hangul = |c: char| ('\u{AC00}'..='\u{D7A3}').contains(&c);
    let short_latin = w.len() <= 3 && w.chars().all(|c| c.is_ascii_alphanumeric());
    // Not a verb stem of a topic ("먹" for "먹었다").
    let one = ONE_SYLLABLE.contains(&w);
    if !short_latin && !one {
        // Spacing aside for a longer word, and a short shop name's full
        // name, as in `find_rows`.
        return hay.contains(w)
            || (w.chars().count() >= LOOSE_LETTERS && hay.replace(' ', "").contains(w))
            || long_names(w).iter().any(|l| place_of(hay, l).is_some());
    }
    let apart = |c: Option<char>| {
        c.is_none_or(|c| {
            if short_latin {
                !c.is_ascii_alphanumeric()
            } else {
                !hangul(c)
            }
        })
    };
    // "꽃" in "엄마 생신 꽃다발", "약" in "약국": the thing itself, not
    // another word that starts the same ("책상", "차단").
    const MADE_OF: &[(&str, &[&str])] = &[
        ("꽃", &["다발", "집", "바구니"]),
        ("약", &["국"]),
        ("빵", &["집"]),
        ("술", &["집"]),
        ("밥", &["집"]),
        ("옷", &["가게"]),
        ("폰", &["케이스"]),
    ];
    // "술": a payment for "소주".
    let other = one && long_names(w).iter().any(|l| place_of(hay, l).is_some());
    other
        || hay.match_indices(w).any(|(i, _)| {
            let rest = &hay[i + w.len()..];
            let after = rest.chars().next();
            apart(hay[..i].chars().next_back())
                && (apart(after)
                    || (one && after.is_some_and(|c| "을를이은는도과와에만들값".contains(c)))
                    || MADE_OF
                        .iter()
                        .any(|(k, tails)| *k == w && tails.iter().any(|t| rest.starts_with(t))))
        })
}

/// Where `hay` (lowercased) has `name`, one of `long_names` ("^": it begins a
/// word there).
fn place_of(hay: &str, name: &str) -> Option<usize> {
    let small = name.trim_start_matches('^').to_lowercase();
    let begins = name.starts_with('^');
    let others = NOT_BEFORE.iter().find(|(n, _)| *n == small);
    let begun = |at: usize| {
        let before = hay[..at].chars().next_back();
        !begins || !before.is_some_and(char::is_alphanumeric)
    };
    let ended = |at: usize| {
        let rest = &hay[at + small.len()..];
        // "CU", not "cup".
        let latin = begins && small.len() <= 3;
        let more = latin && rest.starts_with(|c: char| c.is_ascii_alphanumeric());
        // An ending is on the word itself, a thing may be a word of its own.
        let other = |t: &&str| match t.chars().count() {
            1 => rest.starts_with(*t),
            _ => rest.trim_start().starts_with(*t),
        };
        !more && !others.is_some_and(|(_, ends)| ends.iter().any(other))
    };
    let mut places = hay.match_indices(&small).map(|m| m.0);
    places.find(|at| begun(*at) && ended(*at))
}

/// A row found by `find_rows`.
pub(super) struct Found {
    /// How many of the search words it has.
    score: usize,
    /// It has the words as one, in the order they were said ("서울 출장").
    phrase: bool,
    /// It has a record's name that the question says (`titles`).
    name: bool,
    /// Its whole name is one.
    whole: bool,
    /// The row as the model reads it (`describe`).
    line: String,
    amount: i64,
}

/// The most words any of `rows` (from `find_rows`) has.
fn best_of(rows: &[Found]) -> usize {
    rows.first().map_or(0, |r| r.score)
}

/// Letters shown on each side of a word found past the cut of its row.
const AROUND: usize = 40;

/// Where the word `w` (lowercased) stands in `full`, with some text on both
/// sides, on one line and as written there. None when it is not there
/// letter by letter (found with its spacing aside).
fn around(full: &str, w: &str) -> Option<String> {
    let chars: Vec<char> = full.chars().collect();
    // One letter for one, so places in it are places in `chars`.
    let low: Vec<char> = chars
        .iter()
        .map(|c| {
            let mut l = c.to_lowercase();
            match (l.next(), l.next()) {
                (Some(x), None) => x,
                _ => *c,
            }
        })
        .collect();
    let place = |w: &str| {
        let letters: Vec<char> = w.chars().collect();
        let n = letters.len().max(1);
        (0..low.len().saturating_sub(n - 1)).find_map(|i| {
            if low[i..i + n] != letters[..] {
                return None;
            }
            // With its neighbours: "책" on its own, not the one in "책상"
            // before it.
            let near = &low[i.saturating_sub(1)..(i + n + 3).min(low.len())];
            has_word(&near.iter().collect::<String>(), w).then_some((i, i + n))
        })
    };
    let other = || {
        let names = long_names(w).iter();
        names
            .map(|l| l.trim_start_matches('^').to_lowercase())
            .find_map(|l| place(&l))
    };
    let (a, b) = place(w).or_else(other)?;
    let (from, to) = (a.saturating_sub(AROUND), (b + AROUND).min(chars.len()));
    let text: String = chars[from..to].iter().collect();
    Some(format!(
        "{}{}{}",
        if from > 0 { "…" } else { "" },
        text.split_whitespace().collect::<Vec<_>>().join(" "),
        if to < chars.len() { "…" } else { "" }
    ))
}

/// The search words of `args`, lowercased.
fn words_in(args: &Value) -> Vec<String> {
    query_arg(args)
        .split_whitespace()
        .map(|w| w.to_lowercase())
        .filter(|w| !w.is_empty())
        .take(MAX_WORDS)
        .collect()
}

/// Rows of one table matching any of the words, within the date range:
/// most words first, then newest (or biggest payment, when asked so).
pub(super) fn find_rows(c: &Connection, src: &Source, args: &Value) -> Result<Vec<Found>> {
    let words = words_in(args);
    let mut phrases: Vec<String> =
        serde_json::from_value(args["phrases"].clone()).unwrap_or_default();
    let names = phrases.len();
    let (from, to) = (valid_date(&args["from"]), valid_date(&args["to"]));
    // Builds the WHERE clause as text, but every user/model value goes in as
    // a numbered parameter (?1, ?2, ...), never into the SQL itself. Column
    // names come only from the constant `SOURCES`. "WHERE 1=1" lets every
    // condition start with AND.
    let mut inner = format!("{} WHERE 1=1", src.select);
    let mut ps: Vec<String> = Vec::new();
    if !words.is_empty() {
        let mut ors = Vec::new();
        for w in &words {
            ps.push(format!("%{w}%"));
            let i = ps.len();
            // "스벅": "스타벅스" as well, in the same place.
            let alts: Vec<usize> = long_names(w)
                .iter()
                .map(|l| {
                    ps.push(format!("%{}%", l.trim_start_matches('^')));
                    ps.len()
                })
                .collect();
            // "크리스마스이브" in "크리스마스 이브 약속": spacing aside, for a
            // word long enough to tell ("이마트" is not in "같이 마트").
            let loose = w.chars().count() >= LOOSE_LETTERS;
            ors.extend(src.search.iter().map(|c| {
                let mut any = vec![format!("{c} LIKE ?{i}")];
                if loose {
                    any.push(format!("replace({c}, ' ', '') LIKE ?{i}"));
                }
                any.extend(alts.iter().map(|j| format!("{c} LIKE ?{j}")));
                format!("({})", any.join(" OR "))
            }));
        }
        for p in phrases
            .iter()
            .filter(|p| p.chars().count() >= LOOSE_LETTERS)
        {
            ps.push(format!("%{p}%"));
            let i = ps.len();
            let has = |c: &&str| format!("replace({c}, ' ', '') LIKE ?{i}");
            ors.extend(src.search.iter().map(has));
        }
        inner += &format!(" AND ({})", ors.join(" OR "));
    }
    // A row spanning days matches when it overlaps the range.
    if let Some(f) = &from {
        ps.push(f.clone());
        inner += &format!(" AND {} >= ?{}", src.end, ps.len());
    }
    if let Some(t) = &to {
        ps.push(t.clone());
        inner += &format!(" AND {} <= ?{}", src.date, ps.len());
    }
    inner += &values::sql(&values::from_json(&args["values"]), src.key, &mut ps);
    // Every row SQL finds is read (no LIMIT): the count and the sum must be
    // of the rows that really have the words, by the same rule as those
    // shown (`has_word`), even for "음식" over every date.
    // The SQL LIKE pre-filters; scoring below then decides on what the row
    // reads as.
    let sql = format!("SELECT * FROM ({inner}) ORDER BY d DESC, id DESC");
    // Each row becomes a JSON object {column: value} (blobs become null).
    let ps: Vec<rusqlite::types::Value> =
        ps.into_iter().map(rusqlite::types::Value::Text).collect();
    let rows: Vec<Value> = db::query_json(c, &sql, &ps)?;
    // Words must be in what the row reads as (not only in its stored JSON),
    // all of it: the line shown is cut.
    // Score = how many of the words the row contains.
    let amount = |r: &Value| match src.key {
        "subscriptions" => recall::monthly_cost(r),
        _ => r["amount"].as_i64().unwrap_or(0),
    };
    // Names of records the question says, and the words searched for as
    // they stand: a row with one comes before those with the same words apart.
    if words.len() > 1 {
        phrases.push(titles::plain(&words.concat()));
    }
    let mut found: Vec<Found> = Vec::new();
    for r in &rows {
        let mut line = describe(src, r);
        let (mut score, mut phrase, mut name) = (0, false, false);
        let called = ["name", "title", "label"]
            .iter()
            .find_map(|k| r[k].as_str());
        let called = titles::plain(called.unwrap_or_default());
        if !words.is_empty() {
            let full = describe_full(src, r);
            if !phrases.is_empty() {
                let letters = titles::plain(&full);
                phrase = phrases.iter().any(|p| letters.contains(p));
                name = phrases.iter().take(names).any(|p| letters.contains(p));
            }
            let (hay, seen) = (full.to_lowercase(), line.to_lowercase());
            let mut places: Vec<String> = Vec::new();
            for w in words.iter().filter(|w| has_word(&hay, w)) {
                score += 1;
                if has_word(&seen, w) || places.iter().any(|p| has_word(&p.to_lowercase(), w)) {
                    continue;
                }
                places.extend(around(&full, w));
            }
            // The name asked for, spaced another way ("초코 약값"): all of it.
            if name {
                score = words.len();
            }
            if score == 0 {
                continue;
            }
            if !places.is_empty() {
                line += &format!(" | 찾은 곳: {}", places.join(" / "));
            }
        }
        found.push(Found {
            score,
            phrase,
            name,
            whole: phrases.iter().take(names).any(|p| *p == called),
            line,
            amount: amount(r),
        });
    }
    // Meetings also match on their transcript, which the line leaves out.
    if src.key == "meetings" && found.is_empty() && !words.is_empty() {
        found.extend(rows.iter().map(|r| Found {
            score: 1,
            phrase: false,
            name: false,
            whole: false,
            line: describe(src, r),
            amount: amount(r),
        }));
    }
    // "언제부터 결제했지?"
    if args["order"] == "oldest" {
        found.reverse();
    }
    // Stable: newest first within those as close.
    found.sort_by_key(|f| std::cmp::Reverse((f.score, f.phrase)));
    // "제일 비싼 건?": the biggest payments first (within a score).
    if args["order"] == "amount" {
        found.sort_by_key(|f| std::cmp::Reverse((f.score, f.phrase, f.amount)));
    }
    // The whole name of a record: not those that share some words with it.
    // "유튜브 구독" is in the name of one and says what all of them are.
    // "크림 도넛" said alone is "크림 딸기 도넛" too.
    if args["whole"] == true && found.iter().any(|f| f.whole) {
        let said = titles::plain(&words.concat());
        let alone = phrases.iter().take(names).any(|p| *p == said);
        found.retain(|f| f.name || (alone && f.score == words.len()));
    }
    Ok(found)
}

/// The rows of `find_rows` with at least `floor` of the words, as text for
/// the model, and how many there are.
fn rows_text(
    src: &Source,
    args: &Value,
    rows: &[Found],
    floor: usize,
    default_limit: u64,
) -> (String, usize) {
    // Most words first, so those with enough of them lead.
    let rows = &rows[..rows.iter().take_while(|f| f.score >= floor).count()];
    let query = query_arg(args);
    let (from, to) = (valid_date(&args["from"]), valid_date(&args["to"]));
    let limit = args["limit"].as_u64().unwrap_or(default_limit).clamp(1, 30) as usize;
    let total = rows.len();
    let sum: i64 = rows.iter().map(|f| f.amount).sum();
    let mut head = format!("{} 검색", src.label);
    let named = values::from_json(&args["values"]);
    if !named.is_empty() {
        head += &format!(" {}", values::tag(&named));
    }
    if !query.is_empty() {
        head += &format!(" '{query}'");
    }
    if from.is_some() || to.is_some() {
        head += &format!(
            " ({} ~ {})",
            from.clone().unwrap_or_default(),
            to.clone().unwrap_or_default()
        );
    }
    head += &format!(": {total}건");
    if src.key == "expenses" && total > 0 {
        head += &format!(", 금액 합계 {}", won(sum));
    }
    if src.key == "subscriptions" && sum > 0 {
        head += &format!(", 지금 한 달에 {}", won(sum));
    }
    if total > limit {
        head += &if args["order"] == "amount" {
            format!(" (금액 큰 순으로 {limit}건만 표시)")
        } else if args["order"] == "oldest" {
            format!(" (오래된 순으로 {limit}건만 표시)")
        } else {
            format!(" (관련 높은 순, 최신 순으로 {limit}건만 표시)")
        };
    }
    let mut body = head.clone();
    for f in rows.iter().take(limit) {
        body.push('\n');
        body += &tidy_row(&f.line);
    }
    (body, total)
}

/// Makes the record search of `ask`: in its table first, then in all of
/// them if that found nothing. Returns (text for the model, note, the
/// arguments used).
pub(super) fn search_ask(c: &Connection, ask: &RecordAsk) -> Result<(String, String, Value)> {
    let mut args = ask.args();
    // A topic's words are alternatives: a diary's "먹었다" is as good a
    // match as an expense's "식비".
    let narrow = ask.topic.is_none();
    let (mut text, mut note) = search_days(c, &args, &ask.days, narrow)?;
    if note == "0건" && ask.table.is_some() {
        if let Some(o) = args.as_object_mut() {
            o.remove("table");
        }
        (text, note) = search_days(c, &args, &ask.days, narrow)?;
    }
    // Nothing in the days read from the question, which may be read wrong:
    // the user's own words at any date, said to be outside those days.
    // Not for a date and a topic only ("12월 12일에 뭐 먹었지?"), where the
    // date is the question.
    // Only for the user's own words, not a topic ("어제 저녁에 뭐 먹었지?")
    // or a table's name ("어제 지출 얼마였지?"), where the date is the
    // question.
    let own_words = ask.topic.is_none()
        && ask
            .asked
            .split_whitespace()
            .any(|w| source(w).is_none() && !GENERIC.contains(&w));
    if note == "0건" && !ask.days.is_empty() && own_words {
        let mut wide = args.clone();
        if let Some(o) = wide.as_object_mut() {
            o.remove("from");
            o.remove("to");
        }
        let (t, n) = search_records_in(c, &wide, narrow)?;
        if n != "0건" {
            let when = ask
                .days
                .iter()
                .map(|&s| span_text(s))
                .collect::<Vec<_>>()
                .join(", ");
            return Ok((
                format!("{when}에는 맞는 기록이 없어, 날짜와 상관없이 찾은 결과입니다. 기록에 적힌 날짜를 확인하고 답하세요.\n\n{t}"),
                n,
                wide,
            ));
        }
    }
    Ok((text, note, args))
}

/// `search_records_in` over each span of `days` on its own (with one span
/// or none, over `args` as they are), the results put together.
pub(super) fn search_days(
    c: &Connection,
    args: &Value,
    days: &[Days],
    narrow: bool,
) -> Result<(String, String)> {
    if days.len() < 2 {
        return search_records_in(c, args, narrow);
    }
    search_days_in(c, args, days, narrow, &[]).map(|(t, n, _)| (t, n))
}

/// `search_days` in the tables `only` (all when empty; a named table in
/// `args` is not looked at). Returns (text, note, the most words any row
/// has).
pub(super) fn search_days_in(
    c: &Connection,
    args: &Value,
    days: &[Days],
    narrow: bool,
    only: &[&str],
) -> Result<(String, String, usize)> {
    if days.len() < 2 {
        return search_tables(c, args, narrow, only);
    }
    let head_of = |only: &[&str]| {
        if only.is_empty() {
            "모든 기록에서 검색한 결과입니다.\n\n"
        } else {
            "기록에서 검색한 결과입니다.\n\n"
        }
    };
    let head = head_of(only);
    let mut parts = Vec::new();
    let mut all = 0;
    let mut top = 0;
    let mut none = None;
    for (f, t) in days {
        let mut a = args.clone();
        if open_start(*f) {
            if let Some(o) = a.as_object_mut() {
                o.remove("from");
            }
        } else {
            a["from"] = json!(f.format("%Y-%m-%d").to_string());
        }
        a["to"] = json!(t.format("%Y-%m-%d").to_string());
        let (text, note, best) = if only.is_empty() {
            // A table named in `args` is searched as the model would.
            let (text, note) = search_records_in(c, &a, narrow)?;
            (text, note, 1)
        } else {
            search_tables(c, &a, narrow, only)?
        };
        let n: usize = note.trim_end_matches('건').parse().unwrap_or(0);
        if n == 0 {
            none.get_or_insert(text);
            continue;
        }
        all += n;
        top = top.max(best);
        parts.push(text.strip_prefix(head).unwrap_or(&text).to_string());
    }
    if parts.is_empty() {
        return Ok((none.unwrap_or_default(), "0건".into(), 0));
    }
    let head = if only.is_empty() && args["table"].as_str().is_some() {
        ""
    } else {
        head
    };
    Ok((
        format!("{head}{}", parts.join("\n\n")),
        format!("{all}건"),
        top,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use rusqlite::params;

    fn db() -> Connection {
        db::open_conn(std::path::Path::new(":memory:")).unwrap()
    }

    /// `n` letters of other text, then `tail`.
    fn long(n: usize, tail: &str) -> String {
        format!("{} {tail}", "가나 ".repeat(n / 3))
    }

    #[test]
    fn a_word_past_the_cut_of_a_row_is_found_and_shown() {
        let c = db();
        let memo = long(600, "와이파이 비번 \n  AbC-Def9 입니다");
        let diary = long(1500, "고등어구이 먹음");
        let work = long(700, "바코드리더 교체");
        c.execute(
            "INSERT INTO memos(id,title,body) VALUES (1,'집',?1)",
            params![memo],
        )
        .unwrap();
        c.execute(
            "INSERT INTO diary_entries(id,date,values_json) VALUES (1,'2026-12-10',?1)",
            params![json!({ "body": diary }).to_string()],
        )
        .unwrap();
        c.execute(
            "INSERT INTO work_logs(id,date,title,body) VALUES (1,'2026-12-08','매장',?1)",
            params![work],
        )
        .unwrap();
        let (t, n) = search_records_in(&c, &json!({ "query": "와이파이 비번" }), true).unwrap();
        assert_eq!(n, "1건", "{t}");
        // As written, capitals too, and on the row's own line.
        assert!(
            t.contains("찾은 곳: …") && t.contains("와이파이 비번 AbC-Def9 입니다"),
            "{t}"
        );
        assert_eq!(t.matches("와이파이").count(), 2, "head and one place: {t}");
        for (q, table) in [("고등어구이", "일기"), ("바코드리더", "업무")] {
            let (t, n) = search_records_in(&c, &json!({ "query": q }), true).unwrap();
            assert_eq!(n, "1건", "{t}");
            assert!(t.contains(table) && t.contains("찾은 곳"), "{t}");
        }
        // A word in the part shown needs no place.
        let (t, _) = search_records_in(&c, &json!({ "query": "가나" }), true).unwrap();
        assert!(!t.contains("찾은 곳"), "{t}");
    }

    #[test]
    fn words_in_a_table_are_found_and_stored_json_is_not() {
        let c = db();
        let body = json!([
            { "type": "paragraph", "content": [{ "type": "text", "text": "연락처" }] },
            { "type": "table", "content": { "type": "tableContent", "rows": [
                { "cells": [[{ "type": "text", "text": "정수기" }], [{ "type": "text", "text": "010-1" }]] },
                { "cells": [{ "type": "tableCell", "content": [{ "type": "text", "text": "보일러" }] }] },
            ] } },
        ])
        .to_string();
        c.execute(
            "INSERT INTO memos(id,title,body) VALUES (1,'집',?1)",
            params![body],
        )
        .unwrap();
        for q in ["정수기", "보일러"] {
            let (t, n) = search_records_in(&c, &json!({ "query": q }), true).unwrap();
            assert_eq!(n, "1건", "{t}");
            assert!(t.contains("[표]") && t.contains("찾은 곳"), "{t}");
        }
        for q in ["paragraph", "tableContent", "cells"] {
            let (_, n) = search_records_in(&c, &json!({ "query": q }), true).unwrap();
            assert_eq!(n, "0건", "{q}");
        }
    }

    #[test]
    fn the_place_of_a_word_is_the_word_itself() {
        assert_eq!(
            around("책상 정리\n그리고  책 샀다", "책").as_deref(),
            Some("책상 정리 그리고 책 샀다")
        );
        // Not there letter by letter, or only inside another word.
        assert_eq!(around("크리스마스 이브 약속", "크리스마스이브"), None);
        assert_eq!(around("책상", "책"), None);
        // A letter whose small form is longer keeps the places right.
        let t = format!("{}İİ Key", "가".repeat(60));
        assert!(around(&t, "key").is_some_and(|p| p.ends_with("İİ Key")));
    }

    /// The text of a payment notification is kept but never shown, so it
    /// makes no row (and no word "seen in the records").
    #[test]
    fn the_raw_notification_is_not_searched() {
        let c = db();
        c.execute_batch("INSERT INTO expenses(id,name,amount,purchased_at,raw_text) VALUES (1,'점심',9000,'2026-12-03','누적한도 안내')").unwrap();
        assert!(recall::seen_in_records(&c, "누적한도") == recall::Seen::No);
        let (_, n) = search_records_in(&c, &json!({ "query": "누적한도" }), true).unwrap();
        assert_eq!(n, "0건");
    }
}
