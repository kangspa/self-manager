//! Turns payment/shopping app notifications into ledger rows.
//! Parsing lives in Rust (not Kotlin) so rules can be tested on desktop too.
//!
//! Flow: on Android the Kotlin listener queues notifications from watched
//! apps; lib.rs (`notif_sync`) drains that queue via mobile.rs and calls
//! `ingest`, which stores each one in `notif_inbox` as "pending" when it reads
//! as a payment, else "ignored" (an ad, a deposit, a notice: no amount, or
//! filtered out by the app's rule).
//!
//! How a notification is read (`read`): the app's own rule when the user
//! wrote one; else, for a bank app with a known alert shape (`preset_rule`:
//! 우리WON뱅킹, 카카오뱅크), its built-in rule, which reads only withdrawal
//! ("출금") alerts; else the general Korean heuristics of `parse` (card
//! approvals, shopping orders). Built-in rules are ordinary `Rule`s, so the
//! rule editor shows them and the user can copy and change one. Nothing
//! becomes an expense automatically: the UI asks `suggest` what a
//! notification reads as, the user edits/confirms it, and `register` writes
//! the expense and marks the inbox row "parsed". `preview` lets the rule
//! editor test a rule on sample text.
//!
//! Commands in lib.rs: `notif_preview`, `notif_preset`, `notif_add_typed`,
//! `notif_suggest`, `notif_register`, `notif_sync`, `notif_resort`.

use chrono::{Datelike, Local, NaiveDate, TimeZone};
use regex::Regex;
use rusqlite::{Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use std::sync::OnceLock;

use crate::db;
use crate::error::{Error, Result};

/// Per-app parsing rule (stored as JSON in `notif_apps.rule_json`). All fields
/// optional; empty fields fall back to the built-in Korean heuristics. The same
/// JSON also holds the app's starting 품목 / 상태 (`item_id`, `status_id`, see
/// src/features/ledger/notifRule.ts); they are not about reading, so not here.
///
/// Every regex runs on the title and the text as two lines ("title\ntext").
/// `^` / `$` are the start / end of that whole text, as in earlier versions
/// (so saved rules keep their meaning); a rule that wants them per line
/// starts with `(?m)`, as the bank presets do.
#[derive(Deserialize, Serialize, Default, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct Rule {
    /// Regex the notification must match, else it goes to 무시함.
    pub match_regex: String,
    /// Comma-separated keywords; when set, a notification must contain one.
    pub include: String,
    /// Comma-separated keywords; a notification containing one is ignored.
    pub exclude: String,
    /// Regex whose first capture group is the amount.
    pub amount_regex: String,
    /// Regex whose first capture group is the expense name.
    pub name_regex: String,
    /// "auto" | "title" | "text" | "regex"
    pub name_source: String,
    /// "auto" (a date in the text, else the day it arrived) | "posted" (the day it arrived).
    pub date_source: String,
    /// Regex whose capture groups 1 and 2 are the month and the day; empty =
    /// find "11/28 13:20"-style dates automatically.
    pub date_regex: String,
    /// A line break inside the title becomes a space before reading, so the
    /// first line is always the whole title and the rest the text. The bank
    /// presets set it (their regexes rely on it), and a rule copied from one
    /// keeps it; rules saved before it existed read the title as it came.
    pub title_one_line: bool,
}

impl Rule {
    /// The user filled in something (a condition, a regex, a source other than
    /// automatic): then this rule is used instead of a bank preset.
    pub fn is_custom(&self) -> bool {
        [&self.match_regex, &self.include, &self.exclude, &self.amount_regex, &self.name_regex, &self.date_regex].iter().any(|s| !s.trim().is_empty())
            || !matches!(self.name_source.trim(), "" | "auto")
            || !matches!(self.date_source.trim(), "" | "auto")
    }
}

/// What one notification reads as. `purchased_at` is "YYYY-MM-DD".
#[derive(Serialize, Debug, PartialEq)]
pub struct Parsed {
    pub name: String,
    pub amount: i64,
    pub purchased_at: String,
    /// A cancellation or refund notice: worth a look before it becomes an expense.
    pub cancel: bool,
    /// Something to check before adding it (e.g. a card bill paid from the
    /// account, which may repeat card expenses already recorded).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hint: Option<String>,
}

/// One captured notification as sent by the Kotlin listener (or the UI).
#[derive(Deserialize, Clone)]
pub struct RawNotification {
    pub package: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub text: String,
    /// epoch ms
    pub posted_at: i64,
}

/// Compiles a built-in regex once and reuses it. `OnceLock` is a
/// thread-safe "initialize on first use" slot (like a function-level
/// `static` in C++); each caller passes its own `static` slot.
/// `unwrap` is safe because the patterns are fixed and tested.
fn re(cell: &'static OnceLock<Regex>, pat: &str) -> &'static Regex {
    cell.get_or_init(|| Regex::new(pat).unwrap())
}

/// "12,300" -> 12300: keeps only the digits; None for zero or no digits.
fn to_amount(s: &str) -> Option<i64> {
    let digits: String = s.chars().filter(|c| c.is_ascii_digit()).collect();
    digits.parse().ok().filter(|v: &i64| *v > 0)
}

/// "a, b,,c" -> "a", "b", "c" (trimmed, empties dropped).
fn split_keywords(s: &str) -> impl Iterator<Item = &str> {
    s.split(',').map(str::trim).filter(|k| !k.is_empty())
}

/// Picks the purchase amount among all won amounts in the text. Each amount
/// is judged by the ~12 characters before it: balance/limit words drop it,
/// payment words make it preferred. Among equals the first one wins.
fn find_amount(text: &str) -> Option<i64> {
    static AMT: OnceLock<Regex> = OnceLock::new();
    // "12,300원", "₩12,300", "12,300 KRW"
    let amt = re(&AMT, r"(?:₩|KRW\s?)?(\d{1,3}(?:,\d{3})+|\d+)\s?(?:원|KRW)|₩\s?(\d{1,3}(?:,\d{3})+|\d+)");
    let mut best: Option<(i32, i64)> = None;
    for c in amt.captures_iter(text) {
        let m = c.get(0).unwrap();
        let Some(v) = c.get(1).or(c.get(2)).and_then(|g| to_amount(g.as_str())) else { continue };
        // Last 12 characters (not bytes: Korean is multi-byte in UTF-8)
        // before the match.
        let before: String = text[..m.start()].chars().rev().take(12).collect::<Vec<_>>().into_iter().rev().collect();
        // Balance / limit / accumulated figures are never the purchase amount.
        if ["잔액", "누적", "한도", "잔여", "포인트"].iter().any(|k| before.contains(k)) {
            continue;
        }
        let score = if ["결제", "승인", "금액", "출금", "사용", "구매", "주문"].iter().any(|k| before.contains(k)) { 2 } else { 1 };
        if best.map_or(true, |(s, _)| score > s) {
            best = Some((score, v));
        }
    }
    best.map(|b| b.1)
}

/// "11/11 13:20", "11.11 13:20", "11월 11일 13:20"
/// Returns the first date-time found (year taken from `posted`) and the byte
/// offset where the match ends, so the caller can read the merchant after it.
fn find_datetime(text: &str, posted: chrono::DateTime<Local>) -> Option<(chrono::NaiveDateTime, usize)> {
    static DT: OnceLock<Regex> = OnceLock::new();
    let dt = re(&DT, r"(\d{1,2})\s?[/.월]\s?(\d{1,2})\s?일?\s+(\d{1,2}):(\d{2})");
    let c = dt.captures(text)?;
    let (mo, d, h, mi): (u32, u32, u32, u32) = (c[1].parse().ok()?, c[2].parse().ok()?, c[3].parse().ok()?, c[4].parse().ok()?);
    let ndt = day_near(posted, mo, d)?.and_hms_opt(h, mi, 0)?;
    Some((ndt, c.get(0)?.end()))
}

/// Month/day from a notification (no year) as a date near its posting day:
/// a December purchase notified in January belongs to the previous year.
/// Used by: `find_datetime`, `parse` (a rule's `date_regex`).
fn day_near(posted: chrono::DateTime<Local>, mo: u32, d: u32) -> Option<NaiveDate> {
    let mut year = posted.year();
    if mo > posted.month() + 1 {
        year -= 1;
    }
    NaiveDate::from_ymd_opt(year, mo, d)
}

/// Turns a raw text fragment into an expense name: cuts everything from the
/// first balance/installment word or won amount onward, strips separators,
/// and keeps at most 60 characters.
fn clean_name(s: &str) -> String {
    static CUT: OnceLock<Regex> = OnceLock::new();
    let cut = re(&CUT, r"(누적|잔액|한도|일시불|할부|\d{1,3}(?:,\d{3})+원|\d+원).*$");
    // Carriers prefix forwarded card texts with "[Web발신]".
    let s = s.replace("[Web발신]", "");
    let s = cut.replace(s.trim(), "");
    s.trim().trim_matches(|c: char| c == '-' || c == '|' || c == ':' || c == ',').trim().chars().take(60).collect()
}

/// What a rule reads a notification as: title and text on two lines.
/// Used by: `parse`.
fn full_text(title: &str, text: &str) -> String {
    format!("{title}\n{text}")
}

/// A rule's own regex, as written (no flags added: see `Rule`). None when it
/// does not compile. Used by: `user_capture`, `skipped`, `parse`, `rule_errors`.
fn user_re(pattern: &str) -> Option<Regex> {
    Regex::new(pattern).ok()
}

/// What a rule's own regex picks out of `hay`: its first capture group, else
/// the whole match. A regex that fails to compile simply finds nothing.
/// Used by: `parse` (`amount_regex`, `name_regex`).
fn user_capture<'h>(pattern: &str, hay: &'h str) -> Option<&'h str> {
    let c = user_re(pattern)?.captures(hay)?;
    c.get(1).or(c.get(0)).map(|m| m.as_str())
}

/// The app's rule says this notification is not about a payment (an ad, a
/// delivery update, ...): it goes straight to "무시함". A required regex that
/// does not compile lets nothing through (the rule editor reports it).
fn skipped(rule: &Rule, full: &str) -> bool {
    (!rule.match_regex.trim().is_empty() && !user_re(&rule.match_regex).is_some_and(|r| r.is_match(full)))
        || (!rule.include.trim().is_empty() && !split_keywords(&rule.include).any(|k| full.contains(k)))
        || split_keywords(&rule.exclude).any(|k| full.contains(k))
}

/// The rule's regex fields that do not compile, by field name, for the rule
/// editor. Used by: `preview`.
pub fn rule_errors(rule: &Rule) -> Vec<&'static str> {
    [("match_regex", &rule.match_regex), ("amount_regex", &rule.amount_regex), ("name_regex", &rule.name_regex), ("date_regex", &rule.date_regex)]
        .into_iter()
        .filter(|(_, p)| !p.trim().is_empty() && user_re(p).is_none())
        .map(|(k, _)| k)
        .collect()
}

/// True for cancellation / refund wording ("승인취소", "취소 완료", "환불").
fn is_cancel(full: &str) -> bool {
    static C: OnceLock<Regex> = OnceLock::new();
    re(&C, r"(승인|결제|주문|구매)\s?취소|취소\s?(완료|승인|처리|되었)|환불").is_match(full)
}

/// Reads one notification under `rule`. None when the rule skips it or no
/// amount is found (the `?` after the amount block returns None early).
/// The date falls back to the posting day; the name comes from the rule's
/// `name_source`, or by default from the line after the timestamp, then the
/// title, then the text, then "알림 결제".
pub fn parse(rule: &Rule, title: &str, text: &str, posted_at_ms: i64) -> Option<Parsed> {
    let one_line;
    let title = if rule.title_one_line {
        one_line = title.replace(['\r', '\n'], " ");
        one_line.as_str()
    } else {
        title
    };
    let full = full_text(title, text);
    if skipped(rule, &full) {
        return None;
    }
    let posted = Local.timestamp_millis_opt(posted_at_ms).single().unwrap_or_else(Local::now);

    let amount = if rule.amount_regex.trim().is_empty() {
        find_amount(&full)
    } else {
        user_capture(&rule.amount_regex, &full).and_then(to_amount)
    }?;

    // The date: the rule's own month/day regex, else an "11/28 13:20"-style
    // date in the text, else (or with date_source "posted") the day it arrived.
    let by_posted = rule.date_source == "posted";
    let dt = if by_posted || !rule.date_regex.trim().is_empty() { None } else { find_datetime(&full, posted) };
    let day = if by_posted {
        None
    } else if rule.date_regex.trim().is_empty() {
        dt.map(|(d, _)| d.date())
    } else {
        user_re(&rule.date_regex).and_then(|r| {
            let c = r.captures(&full)?;
            day_near(posted, c.get(1)?.as_str().parse().ok()?, c.get(2)?.as_str().parse().ok()?)
        })
    };
    let purchased_at = day.unwrap_or_else(|| posted.date_naive()).format("%Y-%m-%d").to_string();

    let name = match rule.name_source.as_str() {
        "title" => clean_name(title),
        "text" => clean_name(text.lines().next().unwrap_or("")),
        // What the regex captured, as is (no cut at "잔액" / "…원" as for a
        // title: a payee like "한도상회" or "상품 1,000원 할인" stays whole).
        "regex" => user_capture(&rule.name_regex, &full).map(|n| n.replace("[Web발신]", "").trim().chars().take(60).collect()).unwrap_or_default(),
        _ => {
            // Card approvals put the merchant right after the timestamp.
            let after_dt = dt.and_then(|(_, end)| full.get(end..)).map(|rest| clean_name(rest.lines().find(|l| !l.trim().is_empty()).unwrap_or(""))).filter(|n| !n.is_empty());
            after_dt.unwrap_or_else(|| {
                let t = clean_name(title);
                if t.is_empty() { clean_name(text) } else { t }
            })
        }
    };
    // Company markers ("㈜", "주식회사") dropped and spaces collapsed.
    static CORP: OnceLock<Regex> = OnceLock::new();
    let name: String = re(&CORP, r"㈜|\(주\)|주식회사").replace_all(&name, " ").split_whitespace().collect::<Vec<_>>().join(" ");
    // A card bill paid from the account may repeat card expenses already recorded.
    let card_bill = ["카드결제대금", "카드대금", "카드결제"].iter().any(|k| name.contains(k));
    Some(Parsed {
        name: if name.is_empty() { "알림 결제".into() } else { name },
        amount,
        purchased_at,
        cancel: is_cancel(&full),
        hint: card_bill.then(|| "카드 대금 출금이에요. 카드로 쓴 지출을 따로 기록한다면 겹칠 수 있어요".to_string()),
    })
}

/// The built-in rule of a bank app whose alerts have one known shape, by
/// Android package: only its withdrawals read as payments; a deposit, an ad
/// or a notice goes to 무시함. These are ordinary rules, so the rule editor
/// shows them and the user can copy one and change it (`notif_preset`).
/// Only apps whose real alerts were checked are here; other apps use the
/// general heuristics. (The app also lists them: src/features/ledger/bankPresets.ts.)
/// Used by: `read`, `ingest`/`add_typed` (via `read`), the `notif_preset` command.
pub fn preset_rule(package: &str) -> Option<Rule> {
    let r = |match_regex: &str, amount_regex: &str, name_regex: &str, date_source: &str, date_regex: &str| Rule {
        match_regex: match_regex.into(),
        amount_regex: amount_regex.into(),
        name_regex: name_regex.into(),
        name_source: "regex".into(),
        date_source: date_source.into(),
        date_regex: date_regex.into(),
        title_one_line: true,
        ..Default::default()
    };
    match package {
        // 우리WON뱅킹 "입출금알림", text:
        // "[출금] ㈜가나상회 15,000원 1002-000-000***계좌 잔액 100,000원 12/01 15:05:00"
        // (the balance can be missing or in parentheses). As in 0.3.3, the
        // whole alert, on one line, must start the text (`\A[^\n]*\n` skips the title
        // line), and the amount, the payee and the date all come from that
        // one match: the amount is the one right before the account ("…원
        // 1002-…계좌", so a payee with its own "1,000원" still gives the
        // withdrawal), the payee what comes before it, the date the MM/DD
        // after the account.
        "com.wooribank.smart.npib" => {
            let shape = |payee: &str, amount: &str, md: &str| {
                // `[^\S\r\n]` = a space that is not a line break (\r or \n): the alert is one line.
                format!(r"\A[^\n]*\n\s*\[출금\][^\S\r\n]*{payee}[^\S\r\n]+{amount}원[^\S\r\n]+\S*계좌(?:[^\S\r\n]*\(?[^\S\r\n]*잔액[^\S\r\n]+[\d,]+원[^\S\r\n]*\)?)?[^\S\r\n]+{md}")
            };
            let (amt, md) = (r"(?:\d{1,3}(?:,\d{3})+|\d+)", r"\d{1,2}/\d{1,2}");
            Some(r(
                &shape(r"[^\r\n]+?", amt, md),
                &shape(r"[^\r\n]+?", r"(\d{1,3}(?:,\d{3})+|\d+)", md),
                &shape(r"([^\r\n]+?)", amt, md),
                "auto",
                &shape(r"[^\r\n]+?", amt, r"(\d{1,2})/(\d{1,2})"),
            ))
        }
        // 카카오뱅크: title "출금 12,000원", text "입출금통장(1234) → 홍길동"
        // (from → to; the receiver, after the text's first "→", is the name;
        // the text may span lines). As in 0.3.3, the title (first line) must
        // say 출금, and both sides of the text's arrow must be there. No date
        // in the alert: the day it arrived.
        "com.kakaobank.channel" => Some(r(
            r"\A[^\S\r\n]*출금[^\S\r\n]*(?:\d{1,3}(?:,\d{3})+|\d+)원[^\n]*\n[^→]*\S[^→]*→\s*\S",
            r"\A[^\S\r\n]*출금[^\S\r\n]*(\d{1,3}(?:,\d{3})+|\d+)원",
            r"\A[^\n]*\n[^→]*→\s*((?s:.+?))\s*\z",
            "posted",
            "",
        )),
        _ => None,
    }
}

/// What a notification from `package` reads as (None: not a payment, so it
/// belongs in 무시함). The app's own rule wins when the user wrote one; else
/// a bank preset; else the general heuristics (`parse`).
/// Used by: `ingest`, `suggest`, `resort`, `preview`.
fn read(package: &str, rule: &Rule, title: &str, text: &str, posted_at_ms: i64) -> Option<Parsed> {
    let preset = (!rule.is_custom()).then(|| preset_rule(package)).flatten();
    parse(preset.as_ref().unwrap_or(rule), title, text, posted_at_ms)
}

/// The app's (enabled flag, rule) from `notif_apps`; None if the app is not
/// registered there. A missing or broken `rule_json` gives the default rule.
fn rule_of(conn: &Connection, package: &str) -> Result<Option<(i64, Rule)>> {
    let app: Option<(i64, Option<String>)> = conn
        .query_row("SELECT enabled, rule_json FROM notif_apps WHERE package=?1", [package], |r| Ok((r.get(0)?, r.get(1)?)))
        .optional()?;
    Ok(app.map(|(enabled, j)| (enabled, j.and_then(|j| serde_json::from_str(&j).ok()).unwrap_or_default())))
}

/// What [`store`] did with one notification.
#[derive(Debug, PartialEq)]
enum Stored {
    /// Reads as a payment: waits in "확인 필요".
    Pending,
    /// Not a payment (an ad, a deposit, a notice, or the rule filters it): 무시함.
    Ignored,
    /// Not stored: the app is not read (unknown or turned off).
    NotRead,
    /// Not stored: the same notification is already in the inbox.
    Duplicate,
}

/// Stores one notification under `app` (its enabled flag and rule).
fn store(tx: &Connection, n: &RawNotification, app: Option<(i64, Rule)>) -> Result<Stored> {
    let Some((enabled, rule)) = app else { return Ok(Stored::NotRead) };
    if enabled == 0 {
        return Ok(Stored::NotRead);
    }
    // Apps re-post the same notification when it updates; keep one copy
    // (same app, title and text within 2 minutes).
    let dup: Option<i64> = tx
        .query_row(
            "SELECT id FROM notif_inbox WHERE package=?1 AND text=?2 AND title=?3 AND ABS(posted_at-?4) < 120000 LIMIT 1",
            rusqlite::params![n.package, n.text, n.title, n.posted_at],
            |r| r.get(0),
        )
        .optional()?;
    if dup.is_some() {
        return Ok(Stored::Duplicate);
    }
    let skip = read(&n.package, &rule, &n.title, &n.text, n.posted_at).is_none();
    let mut inbox = Map::new();
    inbox.insert("package".into(), json!(n.package));
    inbox.insert("title".into(), json!(n.title));
    inbox.insert("text".into(), json!(n.text));
    inbox.insert("posted_at".into(), json!(n.posted_at));
    inbox.insert("status".into(), json!(if skip { "ignored" } else { "pending" }));
    db::upsert(tx, "notif_inbox", &inbox)?;
    Ok(if skip { Stored::Ignored } else { Stored::Pending })
}

/// Stores the listener's notifications in the inbox. Nothing becomes an
/// expense until the user checks it there: "지출로 등록" opens the expense
/// editor filled with what [`suggest`] read. Returns how many now wait in
/// "확인 필요". Only apps selected in 설정 › 알림 가계부 (and turned on) are
/// stored: an alert queued before its app was unselected is dropped.
/// Runs inside the caller's write transaction (`tx`).
pub fn ingest(tx: &Connection, items: &[RawNotification]) -> Result<usize> {
    let mut waiting = 0;
    for n in items {
        if store(tx, n, rule_of(tx, &n.package)?)? == Stored::Pending {
            waiting += 1;
        }
    }
    Ok(waiting)
}

/// "문구로 추가": stores one notification the user typed in. Returns true when
/// it waits in "확인 필요", false when it went to 무시함; an error (with the
/// reason) when nothing was stored. A bank with a built-in rule needs no
/// notif_apps row here, so its text can be tried on a phone without the app.
pub fn add_typed(tx: &Connection, n: &RawNotification) -> Result<bool> {
    let app = rule_of(tx, &n.package)?.or_else(|| preset_rule(&n.package).map(|_| (1, Rule::default())));
    match store(tx, n, app)? {
        Stored::Pending => Ok(true),
        Stored::Ignored => Ok(false),
        Stored::NotRead => Err(Error::msg("알림을 읽지 않는 앱입니다. 설정 › 알림 가계부에서 켜 주세요")),
        Stored::Duplicate => Err(Error::msg("같은 알림이 이미 알림함에 있습니다")),
    }
}

/// Adds the expense the user confirmed for an inbox notification and moves the
/// notification to 등록함, in one step. A notification already registered (a
/// second press, or another device that synced first) adds nothing.
/// Returns the saved expense row. Any `id` in `expense` is dropped so a new
/// row is always created.
pub fn register(tx: &Connection, inbox_id: i64, expense: &Map<String, Value>) -> Result<Value> {
    let status: Option<String> = tx.query_row("SELECT status FROM notif_inbox WHERE id=?1", [inbox_id], |r| r.get::<_, Option<String>>(0)).optional()?.flatten();
    match status.as_deref() {
        None => return Err(Error::msg("알림함에서 지워진 알림입니다")),
        Some("pending") => {}
        Some("parsed") => return Err(Error::msg("이미 지출로 등록된 알림입니다")),
        // Ignored here or on another device: only 되돌리기 brings it back.
        Some(_) => return Err(Error::msg("무시한 알림입니다. 무시함에서 되돌린 뒤 등록하세요")),
    }
    let mut e = expense.clone();
    e.remove("id");
    let row = db::upsert(tx, "expenses", &e)?;
    let mut n = Map::new();
    n.insert("id".into(), json!(inbox_id));
    n.insert("status".into(), json!("parsed"));
    n.insert("expense_id".into(), row["id"].clone());
    db::upsert(tx, "notif_inbox", &n)?;
    Ok(row)
}

/// What each notification reads as under its app's rule (None: no amount found).
pub fn suggest(conn: &Connection, items: &[RawNotification]) -> Result<Vec<Option<Parsed>>> {
    items
        .iter()
        .map(|n| {
            let rule = rule_of(conn, &n.package)?.map(|(_, r)| r).or_else(|| preset_rule(&n.package).map(|_| Rule::default()));
            Ok(rule.and_then(|rule| read(&n.package, &rule, &n.title, &n.text, n.posted_at)))
        })
        .collect()
}

/// Once per database: moves the "확인 필요" notifications that do not read as
/// a payment (ads, deposits, notices stored before notifications were sorted
/// on arrival) to 무시함. Only once, so one the user brings back with
/// 되돌리기 stays where they put it. Returns how many moved.
pub fn resort(tx: &Connection) -> Result<usize> {
    const DONE: &str = "notif_sorted_v1";
    if db::meta_value(tx, DONE)?.is_some() {
        return Ok(0);
    }
    let rows: Vec<(i64, String, String, String, i64)> = tx
        .prepare("SELECT id, package, COALESCE(title,''), COALESCE(text,''), COALESCE(posted_at,0) FROM notif_inbox WHERE status='pending'")?
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)))?
        .collect::<rusqlite::Result<_>>()?;
    let mut moved = 0;
    for (id, package, title, text, posted) in rows {
        let rule = rule_of(tx, &package)?.map(|(_, r)| r).unwrap_or_default();
        if read(&package, &rule, &title, &text, posted).is_none() {
            let mut n = Map::new();
            n.insert("id".into(), json!(id));
            n.insert("status".into(), json!("ignored"));
            db::upsert(tx, "notif_inbox", &n)?;
            moved += 1;
        }
    }
    db::set_meta(tx, DONE, "1")?;
    Ok(moved)
}

/// What the rule editor's test shows: the reading (None = goes to 무시함) and
/// the regex fields that do not compile.
#[derive(Serialize)]
pub struct Preview {
    pub parsed: Option<Parsed>,
    pub errors: Vec<&'static str>,
}

/// For the rule editor (`notif_preview`): parses sample text with a rule
/// that has not been saved yet. An invalid rule object counts as the default.
/// With `package`, a bank preset applies as in `read` (when the rule is empty).
pub fn preview(rule: &Value, title: &str, text: &str, package: Option<&str>) -> Preview {
    let rule: Rule = serde_json::from_value(rule.clone()).unwrap_or_default();
    Preview { errors: rule_errors(&rule), parsed: read(package.unwrap_or(""), &rule, title, text, Local::now().timestamp_millis()) }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ts(s: &str) -> i64 {
        Local.from_local_datetime(&chrono::NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M").unwrap()).unwrap().timestamp_millis()
    }

    #[test]
    fn card_approval() {
        let p = parse(&Rule::default(), "KB국민카드", "홍*동님 12,300원 일시불 승인 11/11 13:20 스타벅스강남점 누적 523,000원", ts("2026-11-11 13:21")).unwrap();
        assert_eq!(p.amount, 12300);
        assert_eq!(p.purchased_at, "2026-11-11");
        assert_eq!(p.name, "스타벅스강남점");
    }

    #[test]
    fn shopping_order_prefers_payment_amount() {
        let p = parse(&Rule::default(), "주문이 완료되었어요", "적립 포인트 120원 · 결제금액 24,900원", ts("2026-11-10 09:00")).unwrap();
        assert_eq!(p.amount, 24900);
        assert_eq!(p.purchased_at, "2026-11-10");
        assert_eq!(p.name, "주문이 완료되었어요");
    }

    #[test]
    fn include_exclude_and_custom_regex() {
        let r = Rule { include: "결제".into(), exclude: "광고".into(), ..Default::default() };
        assert!(parse(&r, "이벤트", "오늘만 10,000원 할인", 0).is_none());
        assert!(parse(&r, "(광고) 결제 혜택", "5,000원", 0).is_none());
        let r = Rule { amount_regex: r"합계\s*([\d,]+)".into(), name_source: "regex".into(), name_regex: r"상품:\s*(.+)".into(), ..Default::default() };
        let p = parse(&r, "알림", "상품: 무선 이어폰\n합계 89,000", 0).unwrap();
        assert_eq!((p.amount, p.name.as_str()), (89000, "무선 이어폰"));
    }

    #[test]
    fn forwarded_card_text() {
        let p = parse(&Rule::default(), "", "[Web발신]\n신한카드(1234)승인 홍*동 12,300원(일시불)11/28 13:20 스타벅스 누적1,234,560원", ts("2026-11-28 13:21")).unwrap();
        assert_eq!((p.amount, p.name.as_str(), p.purchased_at.as_str(), p.cancel), (12300, "스타벅스", "2026-11-28", false));
    }

    #[test]
    fn multi_line_card_text() {
        let p = parse(&Rule::default(), "KB국민카드", "KB국민카드1234승인\n홍*동님\n45,000원 일시불\n11/27 19:05\n교보문고\n누적 600,000원", ts("2026-11-27 19:06")).unwrap();
        assert_eq!((p.amount, p.name.as_str(), p.purchased_at.as_str()), (45000, "교보문고", "2026-11-27"));
    }

    #[test]
    fn cancellations_are_marked() {
        let p = parse(&Rule::default(), "현대카드", "승인취소 12,300원 11/28 14:00 스타벅스", ts("2026-11-28 14:01")).unwrap();
        assert!(p.cancel);
    }

    #[test]
    fn notifications_wait_for_the_user() {
        let dir = std::env::temp_dir().join(format!("sm-notif-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let d = db::Db::open(dir.join("a.db")).unwrap();
        d.write(|tx| {
            let mut a = Map::new();
            a.insert("package".into(), json!("com.card"));
            a.insert("enabled".into(), json!(1));
            a.insert("rule_json".into(), json!(r#"{"exclude":"광고"}"#));
            db::upsert(tx, "notif_apps", &a)?;
            Ok(())
        })
        .unwrap();
        let pay = RawNotification { package: "com.card".into(), title: "카드".into(), text: "승인 9,900원 11/28 10:00 편의점".into(), posted_at: ts("2026-11-28 10:01") };
        let ad = RawNotification { package: "com.card".into(), title: "(광고) 혜택".into(), text: "5,000원 할인".into(), posted_at: ts("2026-11-28 10:02") };
        let n = d.write(|tx| ingest(tx, &[pay.clone(), ad, pay.clone()])).unwrap();
        assert_eq!(n, 1);
        d.with(|c| {
            let expenses: i64 = c.query_row("SELECT COUNT(*) FROM expenses", [], |r| r.get(0))?;
            let st: Vec<String> = c.prepare("SELECT status FROM notif_inbox ORDER BY id")?.query_map([], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?;
            assert_eq!((expenses, st), (0, vec!["pending".to_string(), "ignored".to_string()]));
            let s = suggest(c, &[pay.clone()])?;
            assert_eq!(s[0].as_ref().map(|p| (p.amount, p.name.as_str())), Some((9900, "편의점")));
            Ok(())
        })
        .unwrap();
        // Registering twice (double press, or another device first) adds one expense.
        let id: i64 = d.with(|c| Ok(c.query_row("SELECT id FROM notif_inbox WHERE status='pending'", [], |r| r.get(0))?)).unwrap();
        let mut e = Map::new();
        e.insert("name".into(), json!("편의점"));
        e.insert("amount".into(), json!(9900));
        assert!(d.write(|tx| register(tx, id, &e)).is_ok());
        assert!(d.write(|tx| register(tx, id, &e)).is_err());
        // An ignored notification adds nothing either.
        let ad: i64 = d.with(|c| Ok(c.query_row("SELECT id FROM notif_inbox WHERE status='ignored'", [], |r| r.get(0))?)).unwrap();
        assert!(d.write(|tx| register(tx, ad, &e)).is_err());
        let (n, st): (i64, String) = d.with(|c| Ok(c.query_row("SELECT (SELECT COUNT(*) FROM expenses), status FROM notif_inbox WHERE id=?1", [id], |r| Ok((r.get(0)?, r.get(1)?)))?)).unwrap();
        assert_eq!((n, st.as_str()), (1, "parsed"));
    }

    const WOORI: &str = "com.wooribank.smart.npib";
    const KAKAO: &str = "com.kakaobank.channel";

    #[test]
    fn woori_withdrawals_only() {
        let r = Rule::default();
        let t = "우리WON뱅킹 입출금알림";
        let p = read(WOORI, &r, t, "[출금] ㈜가나상회 15,000원 1002-000-000***계좌 잔액 100,000원 12/01 15:05:00", ts("2026-12-01 15:05")).unwrap();
        assert_eq!((p.name.as_str(), p.amount, p.purchased_at.as_str(), p.hint.is_none()), ("가나상회", 15000, "2026-12-01", true));
        let p = read(WOORI, &r, t, "[출금] 주식회사 다라 2,500원 1002-000-000***계좌 잔액 200,000원 11/30 09:04:01", ts("2026-11-30 09:04")).unwrap();
        assert_eq!((p.name.as_str(), p.amount, p.purchased_at.as_str()), ("다라", 2500, "2026-11-30"));
        // No balance part; a card bill gets a hint.
        let p = read(WOORI, &r, t, "[출금] 우리카드결제대금 300,000원 1002-000-000***계좌 12/01 03:08:55", ts("2026-12-01 08:06")).unwrap();
        assert_eq!((p.name.as_str(), p.amount, p.hint.is_some()), ("우리카드결제대금", 300000, true));
        let p = read(WOORI, &r, t, "[출금] 배달클럽_가게 4,000원 1002-000-000***계좌 잔액 250,000원 11/30 10:36:29", ts("2026-11-30 10:36")).unwrap();
        assert_eq!((p.name.as_str(), p.amount), ("배달클럽_가게", 4000));
        // The balance in parentheses, and without a time.
        let p = read(WOORI, &r, t, "[출금] 가나상회 15,000원 1-2-3계좌 (잔액 100,000원) 12/01", ts("2026-12-01 15:05")).unwrap();
        assert_eq!((p.name.as_str(), p.amount, p.purchased_at.as_str()), ("가나상회", 15000, "2026-12-01"));
        // Deposits are not expenses.
        assert!(read(WOORI, &r, t, "[입금] 홍길동        12,000원 1002-000-000***계좌 잔액 50,000원 12/01 15:06:20", 0).is_none());
        assert!(read(WOORI, &r, t, "[입금] 체크할인캐시백 210원 1002-000-000***계좌 잔액 60,000원 12/01 10:25:09", 0).is_none());
        // A December withdrawal notified in January.
        let p = read(WOORI, &r, t, "[출금] 영상구독서비스 9,900원 1002-000-000***계좌 12/31 23:59:00", ts("2027-01-01 00:01")).unwrap();
        assert_eq!(p.purchased_at, "2026-12-31");
    }

    #[test]
    fn kakaobank_withdrawals_only() {
        let r = Rule::default();
        let p = read(KAKAO, &r, "출금 12,000원", "입출금통장(1234) → 홍길동", ts("2026-12-01 15:06")).unwrap();
        assert_eq!((p.name.as_str(), p.amount, p.purchased_at.as_str()), ("홍길동", 12000, "2026-12-01"));
        assert!(read(KAKAO, &r, "입금 10,000원", "김철수 → 입출금통장(1234)", 0).is_none());
        // A withdrawal title alone (no "from → to") is not enough.
        assert!(read(KAKAO, &r, "출금 12,000원", "", 0).is_none());
        assert!(read(KAKAO, &r, "출금 12,000원", "자세히 보기", 0).is_none());
        assert!(read(KAKAO, &r, "(광고) 💡 최고 연 5% 적금 출시", "AI 목표적금으로 월 최대 100만원까지, 자유롭게 저축해 보세요.", 0).is_none());
        assert!(read(KAKAO, &r, "(광고) 수고했어 오늘도~🎵", "지친 홍길동님을 위한 소소한 퀴즈 혜택 도착!", 0).is_none());
        // The arrow may come on a later line of the text.
        let p = read(KAKAO, &r, "출금 12,000원", "입출금통장(1234)\n잔액 안내\n→ 홍길동", ts("2026-12-01 15:06")).unwrap();
        assert_eq!((p.name.as_str(), p.amount), ("홍길동", 12000));
        // 출금 must be the title, not a line of the text.
        assert!(read(KAKAO, &r, "", "출금 12,000원\n입출금통장(1234) → 홍길동", 0).is_none());
        assert!(read(KAKAO, &r, "입금 알림", "출금 12,000원\n입출금통장(1234) → 홍길동", 0).is_none());
        // The payee comes from the text's arrow, not one in the title.
        let p = read(KAKAO, &r, "출금 12,000원 → 상세", "입출금통장(1234) → 홍길동", 0).unwrap();
        assert_eq!(p.name, "홍길동");
        // A title of two lines is still the title.
        let p = read(KAKAO, &r, "출금 12,000원\n상세 → 보기", "입출금통장(1234) → 홍길동", 0).unwrap();
        assert_eq!(p.name, "홍길동");
    }

    #[test]
    fn woori_amount_is_the_one_before_the_account() {
        // A payee with its own amount in it: the withdrawal is the amount right before "…계좌".
        let t = "우리WON뱅킹 입출금알림";
        let p = read(WOORI, &Rule::default(), t, "[출금] 상품 1,000원 할인 15,000원 1-2-3계좌 12/01", ts("2026-12-01 15:05")).unwrap();
        assert_eq!((p.name.as_str(), p.amount, p.purchased_at.as_str()), ("상품 1,000원 할인", 15000, "2026-12-01"));
        let p = read(WOORI, &Rule::default(), t, "[출금] 한도상회 3,000원 1-2-3계좌 잔액 9,000원 12/01 10:00:00", ts("2026-12-01 10:00")).unwrap();
        assert_eq!((p.name.as_str(), p.amount), ("한도상회", 3000));
        // No date after the account: not the withdrawal alert's shape.
        assert!(read(WOORI, &Rule::default(), t, "[출금] 가나상회 15,000원 1-2-3계좌", 0).is_none());
        // Amount, payee and date all come from the alert at the start of the
        // text, never from another line or from the title.
        let p = read(WOORI, &Rule::default(), t, "[출금] B 15,000원 2계좌 12/01\n[출금] A 1,000원 1계좌", ts("2026-12-01 10:00")).unwrap();
        assert_eq!((p.name.as_str(), p.amount, p.purchased_at.as_str()), ("B", 15000, "2026-12-01"));
        assert!(read(WOORI, &Rule::default(), t, "[출금] A 1,000원 1계좌\n[출금] B 15,000원 2계좌 12/01", 0).is_none());
        let p = read(WOORI, &Rule::default(), "이전 계좌 11/30", "[출금] B 15,000원 2계좌 12/01", ts("2026-12-01 10:00")).unwrap();
        assert_eq!(p.purchased_at, "2026-12-01");
        // The date must be on the alert's own line.
        assert!(read(WOORI, &Rule::default(), t, "[출금] A 1,000원 1계좌\n12/01", 0).is_none());
        assert!(read(WOORI, &Rule::default(), t, "[출금] A 1,000원 1계좌\r12/01", 0).is_none());
        assert!(read(WOORI, &Rule::default(), t, "[출금] A\r1,000원 1계좌 12/01", 0).is_none());
    }

    #[test]
    fn saved_regexes_keep_their_meaning() {
        // `^` is the start of the whole text (the title line), as before: no
        // multi-line mode is added to a user's regex.
        let r = Rule { amount_regex: r"^출금 ([\d,]+)원".into(), ..Default::default() };
        assert!(parse(&r, "입금 알림", "출금 10,000원", 0).is_none());
        assert_eq!(parse(&r, "출금 10,000원", "", 0).unwrap().amount, 10000);
        let m = Rule { amount_regex: r"(?m)^출금 ([\d,]+)원".into(), ..Default::default() };
        assert_eq!(parse(&m, "입금 알림", "출금 10,000원", 0).unwrap().amount, 10000);
        // A title with a line break reaches a user's rule as it came.
        let two = Rule { match_regex: r"\ACard\nAlert\n".into(), ..Default::default() };
        assert_eq!(read(KAKAO, &two, "Card\nAlert", "승인 5,000원", 0).unwrap().amount, 5000);
    }

    #[test]
    fn a_user_rule_replaces_the_preset() {
        // With its own rule the bank app is read like any other app.
        let r = Rule { include: "입금".into(), ..Default::default() };
        let p = read(WOORI, &r, "우리WON뱅킹 입출금알림", "[입금] 체크할인캐시백 210원 1002-000-000***계좌 12/01 10:25:09", ts("2026-12-01 10:25")).unwrap();
        assert_eq!(p.amount, 210);
        // Other apps without an amount (a notice) read as nothing: 무시함.
        assert!(read("com.kbstar.kbbank", &Rule::default(), "환율동향 안내", "홍*동님, [주간환율전망] 한국은행의 강한 성장 전망", 0).is_none());
    }

    #[test]
    fn ingest_and_resort_sort_by_payment() {
        let dir = db::test_dir("notif", "resort");
        let d = db::Db::open(dir.join("a.db")).unwrap();
        d.write(|tx| {
            for p in [WOORI, KAKAO] {
                let mut a = Map::new();
                a.insert("package".into(), json!(p));
                a.insert("enabled".into(), json!(1));
                a.insert("rule_json".into(), json!("{}"));
                db::upsert(tx, "notif_apps", &a)?;
            }
            // Stored before sorting on arrival: all pending.
            for (p, title, text) in [(KAKAO, "(광고) 혜택", "퀴즈"), (WOORI, "우리WON뱅킹 입출금알림", "[입금] 홍길동 1,000원 1-2-3계좌 12/01 10:00:00"), (WOORI, "우리WON뱅킹 입출금알림", "[출금] 가게 5,000원 1-2-3계좌 12/01 11:00:00")] {
                let mut n = Map::new();
                n.insert("package".into(), json!(p));
                n.insert("title".into(), json!(title));
                n.insert("text".into(), json!(text));
                n.insert("posted_at".into(), json!(ts("2026-12-01 11:00")));
                n.insert("status".into(), json!("pending"));
                db::upsert(tx, "notif_inbox", &n)?;
            }
            Ok(())
        })
        .unwrap();
        assert_eq!(d.write(|tx| resort(tx)).unwrap(), 2);
        // Only once: a notification brought back stays.
        d.write(|tx| Ok(tx.execute("UPDATE notif_inbox SET status='pending'", [])?)).unwrap();
        assert_eq!(d.write(|tx| resort(tx)).unwrap(), 0);
        // New arrivals are sorted when they come in.
        let ad = RawNotification { package: KAKAO.into(), title: "(광고) 적금".into(), text: "연 5%".into(), posted_at: ts("2026-12-01 12:00") };
        let out = RawNotification { package: KAKAO.into(), title: "출금 3,000원".into(), text: "입출금통장(1234) → 편의점".into(), posted_at: ts("2026-12-01 12:01") };
        assert_eq!(d.write(|tx| ingest(tx, &[ad, out])).unwrap(), 1);
        let ignored: i64 = d.with(|c| Ok(c.query_row("SELECT COUNT(*) FROM notif_inbox WHERE status='ignored'", [], |r| r.get(0))?)).unwrap();
        assert_eq!(ignored, 1);
    }

    #[test]
    fn a_bank_without_its_app_can_be_typed_in() {
        // No notif_apps row (the bank's app is not on the phone): its built-in rule still reads it.
        let dir = db::test_dir("notif", "typed");
        let d = db::Db::open(dir.join("a.db")).unwrap();
        let out = RawNotification { package: WOORI.into(), title: "우리WON뱅킹 입출금알림".into(), text: "[출금] 가나상회 15,000원 1002-000-000***계좌 잔액 100,000원 12/01 15:05:00".into(), posted_at: ts("2026-12-01 15:05") };
        let dep = RawNotification { package: WOORI.into(), title: "우리WON뱅킹 입출금알림".into(), text: "[입금] 홍길동 10,000원 1002-000-000***계좌 12/01 15:06:00".into(), posted_at: ts("2026-12-01 15:06") };
        // The listener's queue is strict: a bank that is not selected is dropped.
        assert_eq!(d.write(|tx| ingest(tx, &[out.clone(), dep.clone()])).unwrap(), 0);
        assert!(d.write(|tx| add_typed(tx, &out)).unwrap());
        assert!(!d.write(|tx| add_typed(tx, &dep)).unwrap());
        let s = d.with(|c| suggest(c, &[out.clone()])).unwrap();
        assert_eq!(s[0].as_ref().map(|p| (p.name.as_str(), p.amount)), Some(("가나상회", 15000)));
        // Not stored, and the user is told: a second copy, an unknown app, a turned-off bank.
        assert!(d.write(|tx| add_typed(tx, &out)).is_err());
        let other = RawNotification { package: "com.unknown".into(), title: "결제".into(), text: "9,900원".into(), posted_at: 0 };
        assert!(d.write(|tx| add_typed(tx, &other)).is_err());
        d.write(|tx| Ok(tx.execute("INSERT INTO notif_apps (package, label, enabled) VALUES (?1, '우리', 0)", [WOORI])?)).unwrap();
        let later = RawNotification { posted_at: ts("2026-12-01 16:00"), ..out };
        assert!(d.write(|tx| add_typed(tx, &later)).is_err());
        let n: i64 = d.with(|c| Ok(c.query_row("SELECT COUNT(*) FROM notif_inbox", [], |r| r.get(0))?)).unwrap();
        assert_eq!(n, 2);
    }

    #[test]
    fn a_copied_preset_reads_the_same_and_can_be_changed() {
        // The built-in rule copied as the user's own: same result.
        let w = preset_rule(WOORI).unwrap();
        assert!(w.is_custom());
        let t = "우리WON뱅킹 입출금알림";
        let out = "[출금] ㈜가나상회 15,000원 1002-000-000***계좌 잔액 100,000원 12/01 15:05:00";
        assert_eq!(read("com.other", &w, t, out, ts("2026-12-01 15:05")), read(WOORI, &Rule::default(), t, out, ts("2026-12-01 15:05")));
        // Changed: deposits too (each regex changed to allow [입금]).
        let both = Rule { match_regex: r"(?m)^\s*\[(출금|입금)\]".into(), amount_regex: r"\]\s*.+?\s+([\d,]+)원".into(), name_regex: r"\]\s*(.+?)\s+[\d,]+원".into(), date_regex: r"계좌\s+(\d{1,2})/(\d{1,2})".into(), ..w };
        let p = read(WOORI, &both, t, "[입금] 홍길동 10,000원 1002-000-000***계좌 11/30 09:00:00", ts("2026-12-01 10:00")).unwrap();
        assert_eq!((p.name.as_str(), p.amount, p.purchased_at.as_str()), ("홍길동", 10000, "2026-11-30"));
        // "The day it arrived" ignores a date in the text.
        let posted = Rule { date_source: "posted".into(), ..Default::default() };
        assert_eq!(parse(&posted, "카드", "승인 9,900원 11/28 10:00 편의점", ts("2026-12-01 09:00")).unwrap().purchased_at, "2026-12-01");
        // Edited in one field, a copied preset still reads a two-line title as one.
        let renamed = Rule { name_regex: r"(?m)^\s*\[출금\]\s*(\S+)".into(), ..preset_rule(WOORI).unwrap() };
        let p = read(WOORI, &renamed, "Card\nAlert", "[출금] A 1,000원 1계좌 12/01", ts("2026-12-01 10:00")).unwrap();
        assert_eq!((p.name.as_str(), p.amount, p.purchased_at.as_str()), ("A", 1000, "2026-12-01"));
        // A broken regex is reported, and lets nothing through.
        let bad = Rule { match_regex: "(".into(), ..Default::default() };
        assert_eq!(rule_errors(&bad), vec!["match_regex"]);
        assert!(parse(&bad, "카드", "승인 9,900원", 0).is_none());
    }

    #[test]
    fn starting_values_in_rule_json_keep_the_rule() {
        // rule_json also carries the app's starting 항목 / 상태; a parse error
        // here would silently drop the user's keywords (rule_of falls back to default).
        let r: Rule = serde_json::from_str(r#"{"include":"결제","item_id":3,"status_id":null}"#).unwrap();
        assert_eq!(r.include, "결제");
    }

    #[test]
    fn december_purchase_seen_in_january() {
        let p = parse(&Rule::default(), "카드", "승인 30,000원 12/31 23:50 편의점", ts("2027-01-01 00:05")).unwrap();
        assert_eq!(p.purchased_at, "2026-12-31");
    }
}
