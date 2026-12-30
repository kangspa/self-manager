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
    app.state::<AppState>()
        .db
        .with(|c| search_records_in(c, args, true))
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
        let (mut body, mut total, best) = search_source(c, src, args, 15, 0)?;
        if floor(best) > 1 {
            (body, total, _) = search_source(c, src, args, 15, floor(best))?;
        }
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
        let (body, total, best) = search_source(c, src, args, 5, 0)?;
        if total > 0 {
            firsts.push((src, body, total, best));
        }
    }
    let top = firsts.iter().map(|f| f.3).max().unwrap_or(0);
    let least = floor(top);
    let mut parts = Vec::new();
    let mut all = 0;
    for (src, body, total, best) in firsts {
        if best < least {
            continue;
        }
        let (body, total) = if least > 1 {
            let (b, t, _) = search_source(c, src, args, 5, least)?;
            (b, t)
        } else {
            (body, total)
        };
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
        // name, as in `search_source`.
        return hay.contains(w)
            || (w.chars().count() >= LOOSE_LETTERS && hay.replace(' ', "").contains(w))
            || long_name(w).is_some_and(|l| hay.contains(&l.to_lowercase()));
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
    hay.match_indices(w).any(|(i, _)| {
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

/// Rows of one table matching any of the words (most words first, then
/// newest), within the date range, with at least `floor` of the words:
/// (text for the model, number found, most words any row has).
pub(super) fn search_source(
    c: &Connection,
    src: &Source,
    args: &Value,
    default_limit: u64,
    floor: usize,
) -> Result<(String, usize, usize)> {
    let query = query_arg(args);
    let words: Vec<String> = query
        .split_whitespace()
        .map(|w| w.to_lowercase())
        .filter(|w| !w.is_empty())
        .take(MAX_WORDS)
        .collect();
    let (from, to) = (valid_date(&args["from"]), valid_date(&args["to"]));
    // Builds the WHERE clause as text, but every user/model value goes in as
    // a numbered parameter (?1, ?2, ...), never into the SQL itself. Column
    // names come only from the constant `SOURCES`. "WHERE 1=1" lets every
    // condition start with AND.
    let mut inner = format!("{} WHERE 1=1", src.select);
    let mut ps: Vec<String> = Vec::new();
    // How many of the words a row has, as SQL sees it: rows with the most
    // words come first.
    let mut hits = Vec::new();
    if !words.is_empty() {
        let mut ors = Vec::new();
        for w in &words {
            ps.push(format!("%{w}%"));
            let i = ps.len();
            // "스벅": "스타벅스" as well, in the same place.
            let alt = long_name(w).map(|l| {
                ps.push(format!("%{l}%"));
                ps.len()
            });
            // "크리스마스이브" in "크리스마스 이브 약속": spacing aside, for a
            // word long enough to tell ("이마트" is not in "같이 마트").
            let loose = w.chars().count() >= LOOSE_LETTERS;
            let one: Vec<String> = src
                .search
                .iter()
                .map(|c| {
                    let mut any = vec![format!("{c} LIKE ?{i}")];
                    if loose {
                        any.push(format!("replace({c}, ' ', '') LIKE ?{i}"));
                    }
                    if let Some(j) = alt {
                        any.push(format!("{c} LIKE ?{j}"));
                    }
                    format!("({})", any.join(" OR "))
                })
                .collect();
            hits.push(format!(
                "(CASE WHEN {} THEN 1 ELSE 0 END)",
                one.join(" OR ")
            ));
            ors.extend(one);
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
    let rank = if hits.is_empty() {
        String::new()
    } else {
        format!("{} DESC, ", hits.join(" + "))
    };
    // Every row SQL finds is read (no LIMIT): the count and the sum must be
    // of the rows that really have the words, by the same rule as those
    // shown (`has_word`), even for "음식" over every date.
    inner += &format!(" ORDER BY {rank}{} DESC", src.date);
    // The SQL LIKE pre-filters; scoring below then decides on what the row
    // reads as.
    let sql = format!("SELECT * FROM ({inner}) ORDER BY d DESC, id DESC");
    // Each row becomes a JSON object {column: value} (blobs become null).
    let ps: Vec<rusqlite::types::Value> =
        ps.into_iter().map(rusqlite::types::Value::Text).collect();
    let rows: Vec<Value> = db::query_json(c, &sql, &ps)?;
    // Words must be in what the row reads as (not only in its stored JSON).
    // Score = how many of the words the row contains.
    let mut scored: Vec<(usize, String, &Value)> = rows
        .iter()
        .map(|r| {
            let line = describe(src, r);
            let hay = format!(
                "{line} {}",
                if src.key == "meetings" {
                    s(r, "summary_md")
                } else {
                    String::new()
                }
            )
            .to_lowercase();
            (words.iter().filter(|w| has_word(&hay, w)).count(), line, r)
        })
        .filter(|(n, _, _)| words.is_empty() || *n > 0)
        .collect();
    // Meetings also match on their transcript, which the line leaves out.
    if src.key == "meetings" && scored.is_empty() && !words.is_empty() {
        scored = rows.iter().map(|r| (1, describe(src, r), r)).collect();
    }
    scored.sort_by_key(|b| std::cmp::Reverse(b.0)); // stable: newest first within a score
                                                    // "제일 비싼 건?": the biggest payments first (within a score).
    if args["order"] == "amount" {
        scored.sort_by_key(|b| {
            (
                std::cmp::Reverse(b.0),
                std::cmp::Reverse(b.2["amount"].as_i64().unwrap_or(0)),
            )
        });
    }
    let best = scored.first().map_or(0, |r| r.0);
    scored.retain(|r| r.0 >= floor);
    let limit = args["limit"].as_u64().unwrap_or(default_limit).clamp(1, 30) as usize;
    let total = scored.len();
    let sum: i64 = scored
        .iter()
        .map(|(_, _, r)| r["amount"].as_i64().unwrap_or(0))
        .sum();
    let mut head = format!("{} 검색", src.label);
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
    if total > limit {
        head += &if args["order"] == "amount" {
            format!(" (금액 큰 순으로 {limit}건만 표시)")
        } else {
            format!(" (관련 높은 순, 최신 순으로 {limit}건만 표시)")
        };
    }
    let mut body = head.clone();
    for (_, line, _) in scored.iter().take(limit) {
        body.push('\n');
        body += line;
    }
    Ok((body, total, best))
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
