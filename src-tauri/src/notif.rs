//! Turns bank withdrawal notifications into ledger rows.
//! Parsing lives in Rust (not Kotlin) so it can be tested on desktop too.
//!
//! Flow: on Android the Kotlin listener queues notifications from watched
//! apps; lib.rs (`notif_sync`) drains that queue via mobile.rs and calls
//! `ingest`, which stores each one in `notif_inbox` as "pending" when it is a
//! withdrawal alert, else "ignored" (a deposit, an ad, a notice, ...).
//!
//! Built-in rules read the alerts (`read`): for every app a notification is a
//! withdrawal only when its title or its text starts with "출금" (symbols such
//! as "[" before it do not count). The three banks whose real alerts were
//! checked have their own rule for where the amount, name and date sit
//! (`kb`, `woori`, `kakaobank`); every other app, and a bank alert that does
//! not have its usual shape, is read by the default rule (`generic`): the
//! first "금액원" after "출금" is the amount, the words between "출금" and the
//! amount the expense name. Nothing becomes an expense
//! automatically: the UI asks `suggest` what a notification reads as, the user
//! edits/confirms it, and `register` writes the expense and marks the inbox
//! row "parsed". Per app the user only picks the 설정값 an expense starts with
//! (notif_apps.location_id / rule_json, read by the UI, not here).
//!
//! Commands in lib.rs: `notif_add_typed`, `notif_suggest`, `notif_register`,
//! `notif_sync`, `notif_resort`.

use chrono::{Datelike, Local, NaiveDate, TimeZone};
use regex::Regex;
use rusqlite::{Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use std::sync::OnceLock;

use crate::db;
use crate::error::{Error, Result};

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
fn re(cell: &'static OnceLock<Regex>, pat: &'static str) -> &'static Regex {
    cell.get_or_init(|| crate::literal_regex(pat).clone())
}

/// "12,300" -> 12300: keeps only the digits; None for zero or no digits.
fn to_amount(s: &str) -> Option<i64> {
    let digits: String = s.chars().filter(|c| c.is_ascii_digit()).collect();
    digits.parse().ok().filter(|v: &i64| *v > 0)
}

/// "11/11 13:20", "11.11 13:20", "11월 11일 13:20": the first date-time in
/// `text` (year taken from `posted`).
fn find_datetime(text: &str, posted: chrono::DateTime<Local>) -> Option<NaiveDate> {
    static DT: OnceLock<Regex> = OnceLock::new();
    let dt = re(
        &DT,
        r"(\d{1,2})\s?[/.월]\s?(\d{1,2})\s?일?\s+(\d{1,2}):(\d{2})",
    );
    let c = dt.captures(text)?;
    let (mo, d, h, mi): (u32, u32, u32, u32) = (
        c[1].parse().ok()?,
        c[2].parse().ok()?,
        c[3].parse().ok()?,
        c[4].parse().ok()?,
    );
    (h < 24 && mi < 60).then_some(())?;
    day_near(posted, mo, d)
}

/// Month/day from a notification (no year) as a date near its posting day:
/// a December purchase notified in January belongs to the previous year.
fn day_near(posted: chrono::DateTime<Local>, mo: u32, d: u32) -> Option<NaiveDate> {
    let mut year = posted.year();
    if mo > posted.month() + 1 {
        year -= 1;
    }
    NaiveDate::from_ymd_opt(year, mo, d)
}

/// `s` after "출금" when it starts with it; symbols and spaces before it
/// ("[출금]", "■ 출금") do not count.
fn after_withdrawal(s: &str) -> Option<&str> {
    s.trim_start_matches(|c: char| !c.is_alphanumeric())
        .strip_prefix("출금")
}

/// A piece of the alert as an expense name: company markers ("㈜",
/// "주식회사") and "[Web발신]" dropped, spaces collapsed, separators at the
/// ends ("] ", " :") cut, at most 60 characters.
fn tidy_name(s: &str) -> String {
    static CORP: OnceLock<Regex> = OnceLock::new();
    let s = re(&CORP, r"㈜|\(주\)|주식회사|\[Web발신\]").replace_all(s, " ");
    let s = s.split_whitespace().collect::<Vec<_>>().join(" ");
    s.trim_start_matches(|c: char| !c.is_alphanumeric() && !"([{<'\"".contains(c))
        .trim_end_matches(|c: char| !c.is_alphanumeric() && !")]}>'\"".contains(c))
        .chars()
        .take(60)
        .collect()
}

/// True for cancellation / refund wording ("출금취소", "승인취소", "환불").
fn is_cancel(full: &str) -> bool {
    static C: OnceLock<Regex> = OnceLock::new();
    re(
        &C,
        r"(출금|승인|결제|주문|구매)\s?취소|취소\s?(완료|승인|처리|되었)|환불",
    )
    .is_match(full)
}

/// KB스타뱅킹 (KB국민은행).
pub const KB: &str = "com.kbstar.kbbank";
/// 우리WON뱅킹 (우리은행).
pub const WOORI: &str = "com.wooribank.smart.npib";
/// 카카오뱅크.
pub const KAKAOBANK: &str = "com.kakaobank.channel";

/// Reads one notification of app `package`; None when it is not a
/// withdrawal alert (it belongs in 무시함). The banks with their own rule
/// (`kb`, `woori`, `kakaobank`) fall back to the default rule (`generic`) when
/// an alert does not have their usual shape, so a changed format is still
/// read rather than dropped.
pub fn read(package: &str, title: &str, text: &str, posted_at_ms: i64) -> Option<Parsed> {
    let posted = Local
        .timestamp_millis_opt(posted_at_ms)
        .single()
        .unwrap_or_else(Local::now);
    // The title is one line, even when the app breaks it ("출금\n12,000원").
    let title = title.replace(['\r', '\n'], " ");
    let title = title.as_str();
    // Words a bank's rule read but left out of the name (KB's kind of
    // withdrawal, e.g. "카드대금출금"): still looked at for the hint below.
    let mut dropped = String::new();
    let own = match package {
        KB => kb(title, text, posted).map(|(reading, kind)| {
            dropped = kind;
            reading
        }),
        WOORI => woori(text, posted),
        KAKAOBANK => kakaobank(title, text, posted),
        _ => None,
    };
    let (name, amount, day) = own.or_else(|| generic(title, text, posted))?;
    // A card bill paid from the account may repeat card expenses already recorded.
    let card_bill = ["카드결제대금", "카드대금", "카드결제"]
        .iter()
        .any(|k| name.contains(k) || dropped.contains(k));
    Some(Parsed {
        name: if name.is_empty() {
            "출금".into()
        } else {
            name
        },
        amount,
        purchased_at: day.format("%Y-%m-%d").to_string(),
        cancel: is_cancel(&format!("{title}\n{text}")),
        hint: card_bill.then(|| {
            "카드 대금 출금이에요. 카드로 쓴 지출을 따로 기록한다면 겹칠 수 있어요".to_string()
        }),
    })
}

/// (name, amount, day) that an alert reads as.
type Reading = (String, i64, NaiveDate);

/// The default rule: every app without its own rule, and a bank alert that is
/// not in its bank's usual shape.
///
/// - Withdrawal: the title (read as one line), else the text, starts with "출금" (symbols
///   before it skipped) and that line has an amount. Deposits ("[입금]"),
///   ads and notices do not.
/// - Amount: the first "12,300원" on that line after "출금".
/// - Name: what is between "출금" and the amount ("[출금] 가나상회 15,000원"
///   -> "가나상회"). When nothing is there (title "출금 12,000원", text
///   "입출금통장(1234) → 홍길동") it comes from what follows that line:
///   the part after its first "→", else its first line.
/// - Date: a "12/01 15:05" date on that line, else the day it arrived.
fn generic(title: &str, text: &str, posted: chrono::DateTime<Local>) -> Option<Reading> {
    // A title like "출금알림" without an amount: the text may still be the alert.
    after_withdrawal(title)
        .and_then(|a| withdrawal(&format!("{a}\n{text}"), posted))
        .or_else(|| withdrawal(after_withdrawal(text)?, posted))
}

/// KB스타뱅킹. Title "출금 12,000원"; text (one line) "홍*동 12/01 15:05
/// 123456-**-***789 가나상회 스마트폰출금 12,000 잔액100,000": the account
/// holder, the date-time, the account, who was paid (the description), the
/// kind of withdrawal ("스마트폰출금", "FBS출금", "체크카드출금", ...), the
/// amount without "원" and the balance. The description comes after the
/// amount of the title, so the default rule would not find it.
///
/// - Withdrawal: the title starts with "출금" (a deposit's says "입금").
/// - Amount: the title's "12,000원", else the number just before "잔액".
/// - Name: the words between the account and the amount, without the kind
///   (the trailing words that say how the money left: "스마트폰출금",
///   "자동이체", "전자금융", "오픈뱅킹", "CMS", "지로", ...); the kind when
///   nothing else is there. Never the holder before the date.
/// - Date: the text's "12/01 15:05".
///
/// Also returns the kind words left out of the name ("" when none were), so
/// `read` can still tell a card bill ("가나카드 카드대금출금") by them.
fn kb(title: &str, text: &str, posted: chrono::DateTime<Local>) -> Option<(Reading, String)> {
    let head = after_withdrawal(title)?;
    let text = text.replace(['\r', '\n'], " ");
    static DT: OnceLock<Regex> = OnceLock::new();
    let c = re(&DT, r"(\d{1,2})/(\d{1,2})\s+(\d{1,2}):(\d{2})").captures(&text)?;
    let day = day_near(posted, c[1].parse().ok()?, c[2].parse().ok()?)?;
    let mut words: Vec<&str> = text[c.get(0)?.end()..]
        .split_whitespace()
        .take_while(|w| !w.starts_with("잔액"))
        .collect();
    // The account ("123456-**-***789") right after the date.
    let is_account = |w: &str| {
        w.chars().any(|c| c.is_ascii_digit())
            && w.chars().all(|c| c.is_ascii_digit() || "-*".contains(c))
    };
    if words.first().is_some_and(|w| is_account(w)) {
        words.remove(0);
    }
    // The amount just before the balance ("12,000", or "12,000원").
    let is_number = |w: &str| {
        w.trim_end_matches('원')
            .chars()
            .all(|c| c.is_ascii_digit() || c == ',')
    };
    let tail = words
        .last()
        .filter(|w| is_number(w))
        .and_then(|w| to_amount(w));
    if tail.is_some() {
        words.pop();
    }
    let amount = amount_won(head).map(|(a, _)| a).or(tail)?;
    // The kind of withdrawal: the trailing words before the amount. The last
    // word counts when it ends in a kind ("스마트폰출금", "FBS출금"); any of
    // them counts when it is a whole kind word ("전자금융", "CMS"), so a
    // description ending in "공동" or "송금" further left is kept.
    static KIND_END: OnceLock<Regex> = OnceLock::new();
    let kind_end = re(&KIND_END, r"(출금|이체|인출|송금|공동|체크카드)$");
    const KIND_WORDS: [&str; 7] = [
        "전자금융",
        "오픈뱅킹",
        "CMS",
        "펌뱅킹",
        "타행이체",
        "자동이체",
        "지로",
    ];
    let mut kinds = 0;
    for (i, w) in words.iter().enumerate().rev() {
        let last = i + 1 == words.len();
        if KIND_WORDS.contains(w) || (last && kind_end.is_match(w)) {
            kinds += 1;
        } else {
            break;
        }
    }
    let split = words.len() - kinds;
    let mut name = tidy_name(&words[..split].join(" "));
    let mut kind = words[split..].join(" ");
    // Only kind words: they are the name.
    if name.is_empty() {
        name = tidy_name(&words.join(" "));
        kind.clear();
    }
    Some(((name, amount, day), kind))
}

/// 우리WON뱅킹. Title "우리WON뱅킹 입출금알림"; text "[출금] ㈜가나상회
/// 15,000원 1002-000-000***계좌 잔액 100,000원 12/01 15:05:00".
///
/// - Withdrawal: the text starts with "[출금]" ("[입금]" is a deposit).
/// - Amount: the first "15,000원" after it (not the balance).
/// - Name: the words between "[출금]" and the amount, company markers dropped.
/// - Date: the "12/01 15:05" at the end, else the day it arrived.
fn woori(text: &str, posted: chrono::DateTime<Local>) -> Option<Reading> {
    withdrawal(after_withdrawal(text)?, posted)
}

/// 카카오뱅크. Title "출금 12,000원"; text "입출금통장(1234) → 홍길동" (from
/// which account → to whom). The alert has no date.
///
/// - Withdrawal: the title starts with "출금" ("입금 10,000원" is a deposit).
/// - Amount: the title's "12,000원".
/// - Name: what follows the text's first "→", to the end of that line.
/// - Date: a "12/01 15:05" in the title, else the day it arrived.
fn kakaobank(title: &str, text: &str, posted: chrono::DateTime<Local>) -> Option<Reading> {
    let head = after_withdrawal(title)?;
    let (amount, _) = amount_won(head)?;
    let (_, to) = text.split_once('→')?;
    let name = tidy_name(to.trim_start().split(['\r', '\n']).next().unwrap_or(""));
    (!name.is_empty()).then_some(())?;
    Some((
        name,
        amount,
        find_datetime(head, posted).unwrap_or_else(|| posted.date_naive()),
    ))
}

/// The first "12,300원" in `s`: (amount, where that match starts).
fn amount_won(s: &str) -> Option<(i64, usize)> {
    static AMT: OnceLock<Regex> = OnceLock::new();
    let m = re(&AMT, r"(\d{1,3}(?:,\d{3})+|\d+)\s*원").captures(s)?;
    Some((to_amount(&m[1])?, m.get(0)?.start()))
}

/// (name, amount, day) of an alert, from `after` = everything after its
/// "출금": the rest of that line and the lines below it. See `generic`.
fn withdrawal(after: &str, posted: chrono::DateTime<Local>) -> Option<Reading> {
    let (line, rest) = after.split_once(['\r', '\n']).unwrap_or((after, ""));
    let (amount, start) = amount_won(line)?;
    let day = find_datetime(line, posted).unwrap_or_else(|| posted.date_naive());
    let mut name = tidy_name(&line[..start]);
    if name.is_empty() {
        let next = match rest.split_once('→') {
            Some((_, to)) => to.trim_start().split(['\r', '\n']).next().unwrap_or(""),
            None => rest
                .split(['\r', '\n'])
                .find(|l| !l.trim().is_empty())
                .unwrap_or(""),
        };
        name = tidy_name(next);
    }
    Some((name, amount, day))
}

/// The app's enabled flag from `notif_apps`; None if the app is not
/// registered there.
fn enabled_of(conn: &Connection, package: &str) -> Result<Option<i64>> {
    Ok(conn
        .query_row(
            "SELECT enabled FROM notif_apps WHERE package=?1",
            [package],
            |r| r.get(0),
        )
        .optional()?)
}

/// What [`store`] did with one notification.
#[derive(Debug, PartialEq)]
enum Stored {
    /// A withdrawal: waits in "확인 필요".
    Pending,
    /// Not a withdrawal (a deposit, an ad, a notice): 무시함.
    Ignored,
    /// Not stored: the app is not read (unknown or turned off).
    NotRead,
    /// Not stored: the same notification is already in the inbox.
    Duplicate,
}

/// Stores one notification; `enabled` is its app's flag (None: not registered).
fn store(tx: &Connection, n: &RawNotification, enabled: Option<i64>) -> Result<Stored> {
    if enabled.unwrap_or(0) == 0 {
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
    let skip = read(&n.package, &n.title, &n.text, n.posted_at).is_none();
    let mut inbox = Map::new();
    inbox.insert("package".into(), json!(n.package));
    inbox.insert("title".into(), json!(n.title));
    inbox.insert("text".into(), json!(n.text));
    inbox.insert("posted_at".into(), json!(n.posted_at));
    inbox.insert(
        "status".into(),
        json!(if skip { "ignored" } else { "pending" }),
    );
    db::upsert(tx, "notif_inbox", &inbox)?;
    Ok(if skip {
        Stored::Ignored
    } else {
        Stored::Pending
    })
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
        if store(tx, n, enabled_of(tx, &n.package)?)? == Stored::Pending {
            waiting += 1;
        }
    }
    Ok(waiting)
}

/// "문구로 추가": stores one notification the user typed in. Returns true when
/// it waits in "확인 필요", false when it went to 무시함; an error (with the
/// reason) when nothing was stored. An app with no notif_apps row is read too
/// (a bank whose app is not on this phone); one turned off is not.
pub fn add_typed(tx: &Connection, n: &RawNotification) -> Result<bool> {
    match store(tx, n, Some(enabled_of(tx, &n.package)?.unwrap_or(1)))? {
        Stored::Pending => Ok(true),
        Stored::Ignored => Ok(false),
        Stored::NotRead => Err(Error::msg(
            "알림을 읽지 않는 앱입니다. 설정 › 알림 가계부에서 켜 주세요",
        )),
        Stored::Duplicate => Err(Error::msg("같은 알림이 이미 알림함에 있습니다")),
    }
}

/// Adds the expense the user confirmed for an inbox notification and moves the
/// notification to 등록함, in one step. A notification already registered (a
/// second press, or another device that synced first) adds nothing.
/// Returns the saved expense row. Any `id` in `expense` is dropped so a new
/// row is always created.
pub fn register(tx: &Connection, inbox_id: i64, expense: &Map<String, Value>) -> Result<Value> {
    let status: Option<String> = tx
        .query_row(
            "SELECT status FROM notif_inbox WHERE id=?1",
            [inbox_id],
            |r| r.get::<_, Option<String>>(0),
        )
        .optional()?
        .flatten();
    match status.as_deref() {
        None => return Err(Error::msg("알림함에서 지워진 알림입니다")),
        Some("pending") => {}
        Some("parsed") => return Err(Error::msg("이미 지출로 등록된 알림입니다")),
        // Ignored here or on another device: only 되돌리기 brings it back.
        Some(_) => {
            return Err(Error::msg(
                "무시한 알림입니다. 무시함에서 되돌린 뒤 등록하세요",
            ))
        }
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

/// What each notification reads as (None: not a withdrawal alert).
pub fn suggest(items: &[RawNotification]) -> Vec<Option<Parsed>> {
    items
        .iter()
        .map(|n| read(&n.package, &n.title, &n.text, n.posted_at))
        .collect()
}

/// `meta` key: this DB went through `resort`. A new one starts with it (see
/// `db::migrate`), as nothing in it was stored under earlier rules.
/// v2: the "starts with 출금" rule (v1 sorted with the older per-app rules).
/// The bank rules added later read the same alerts as withdrawals, so v2 still holds.
pub(crate) const SORTED: &str = "notif_sorted_v2";

/// Once per database: moves the "확인 필요" notifications that are not
/// withdrawal alerts (stored under earlier, wider rules: card approvals,
/// shopping orders, ads) to 무시함. Only once, so one the user brings back
/// with 되돌리기 stays where they put it. Returns how many moved.
pub fn resort(tx: &Connection) -> Result<usize> {
    if db::meta_value(tx, SORTED)?.is_some() {
        return Ok(0);
    }
    let rows: Vec<(i64, String, String, String, i64)> = tx
        .prepare("SELECT id, COALESCE(package,''), COALESCE(title,''), COALESCE(text,''), COALESCE(posted_at,0) FROM notif_inbox WHERE status='pending'")?
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)))?
        .collect::<rusqlite::Result<_>>()?;
    let mut moved = 0;
    for (id, package, title, text, posted) in rows {
        if read(&package, &title, &text, posted).is_none() {
            let mut n = Map::new();
            n.insert("id".into(), json!(id));
            n.insert("status".into(), json!("ignored"));
            db::upsert(tx, "notif_inbox", &n)?;
            moved += 1;
        }
    }
    db::set_meta(tx, SORTED, "1")?;
    Ok(moved)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ts(s: &str) -> i64 {
        Local
            .from_local_datetime(
                &chrono::NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M").unwrap(),
            )
            .unwrap()
            .timestamp_millis()
    }

    /// (name, amount, date) of a notification of app `pkg` that reads as a withdrawal.
    fn r(pkg: &str, title: &str, text: &str, posted: &str) -> (String, i64, String) {
        let p = read(pkg, title, text, ts(posted)).unwrap();
        (p.name, p.amount, p.purchased_at)
    }

    fn t(name: &str, amount: i64, date: &str) -> (String, i64, String) {
        (name.into(), amount, date.into())
    }

    /// An app without a rule of its own (the default rule).
    const OTHER: &str = "com.example.bank";
    const WOORI_TITLE: &str = "우리WON뱅킹 입출금알림";

    // All names, accounts and amounts below are made up.

    #[test]
    fn kb_withdrawals() {
        // Title "출금 금액원"; text "holder MM/DD HH:MM account description kind amount 잔액balance".
        let text = "홍*동 12/01 15:05 123456-**-***789 가나상회 스마트폰출금 12,000 잔액100,000";
        assert_eq!(
            r(KB, "출금 12,000원", text, "2026-12-01 15:06"),
            t("가나상회", 12000, "2026-12-01")
        );
        // The description may have spaces; other kinds of withdrawal are dropped as well.
        assert_eq!(
            r(
                KB,
                "출금 4,500원",
                "홍*동 11/30 09:10 123456-**-***789 다라 편의점 체크카드출금 4,500 잔액95,500",
                "2026-12-01 08:00"
            ),
            t("다라 편의점", 4500, "2026-11-30")
        );
        assert_eq!(
            r(
                KB,
                "출금 30,000원",
                "홍*동 12/01 10:00 123456-**-***789 마바12345 FBS출금 30,000 잔액70,000",
                "2026-12-01 10:00"
            )
            .0,
            "마바12345"
        );
        // Only the kind before the amount: it becomes the name.
        assert_eq!(
            r(
                KB,
                "출금 30,000원",
                "홍*동 12/01 10:00 123456-**-***789 FBS출금 30,000 잔액70,000",
                "2026-12-01 10:00"
            )
            .0,
            "FBS출금"
        );
        // A December withdrawal notified in January.
        assert_eq!(
            r(
                KB,
                "출금 9,900원",
                "홍*동 12/31 23:59 123456-**-***789 영상구독 전자금융출금 9,900 잔액1,000",
                "2027-01-01 00:01"
            )
            .2,
            "2026-12-31"
        );
        // A title without the amount: the number before 잔액.
        assert_eq!(
            r(
                KB,
                "출금",
                "홍*동 12/01 15:05 123456-**-***789 가나상회 스마트폰출금 12,000 잔액100,000",
                "2026-12-01 15:06"
            )
            .1,
            12000
        );
        // A card bill gets a hint.
        let p = read(
            KB,
            "출금 300,000원",
            "홍*동 12/01 03:00 123456-**-***789 KB카드결제 자동이체 300,000 잔액10,000",
            0,
        )
        .unwrap();
        assert_eq!(
            (p.name.as_str(), p.amount, p.hint.is_some()),
            ("KB카드결제", 300000, true)
        );
        // The card bill may be said only by the kind, which is not in the name.
        let p = read(
            KB,
            "출금 300,000원",
            "홍*동 12/01 03:00 123456-**-***789 가나카드 카드대금출금 300,000 잔액10,000",
            0,
        )
        .unwrap();
        assert_eq!(
            (p.name.as_str(), p.amount, p.hint.is_some()),
            ("가나카드", 300000, true)
        );
        assert!(read(
            KB,
            "출금 12,000원",
            "홍*동 12/01 15:05 123456-**-***789 가나상회 스마트폰출금 12,000 잔액100,000",
            0
        )
        .unwrap()
        .hint
        .is_none());
        // Other kinds, as whole trailing words, are dropped too (several of them).
        for kind in [
            "전자금융",
            "오픈뱅킹",
            "CMS",
            "펌뱅킹",
            "타행이체",
            "자동이체",
            "지로",
            "전자금융 출금",
            "CMS 출금",
        ] {
            let text =
                format!("홍*동 12/01 10:00 123456-**-***789 가나보험 {kind} 50,000 잔액70,000");
            assert_eq!(
                r(KB, "출금 50,000원", &text, "2026-12-01 10:00").0,
                "가나보험",
                "{kind}"
            );
            // Only the kind: it becomes the name.
            let text = format!("홍*동 12/01 10:00 123456-**-***789 {kind} 50,000 잔액70,000");
            assert_eq!(r(KB, "출금 50,000원", &text, "2026-12-01 10:00").0, kind);
        }
        // A kind only as the end of a description word further left is kept.
        assert_eq!(
            r(
                KB,
                "출금 5,000원",
                "홍*동 12/01 10:00 123456-**-***789 가나공동 스마트폰출금 5,000 잔액70,000",
                "2026-12-01 10:00"
            )
            .0,
            "가나공동"
        );
        assert_eq!(
            r(
                KB,
                "출금 5,000원",
                "홍*동 12/01 10:00 123456-**-***789 가나지로상회 5,000 잔액70,000",
                "2026-12-01 10:00"
            )
            .0,
            "가나지로상회"
        );
        // Not in the usual shape: the default rule still reads it.
        assert_eq!(
            r(KB, "출금 12,000원", "가나상회", "2026-12-01 15:06"),
            t("가나상회", 12000, "2026-12-01")
        );
        // Deposits and notices are not expenses.
        assert!(read(
            KB,
            "입금 50,000원",
            "홍*동 12/01 15:05 123456-**-***789 김철수 전자금융입금 50,000 잔액150,000",
            0
        )
        .is_none());
        assert!(read(KB, "이벤트 안내", "지금 참여하면 최대 10,000원 혜택", 0).is_none());
    }

    #[test]
    fn woori_withdrawals() {
        // "[출금] 받는 곳 금액원 계좌 잔액 … 날짜" in the text.
        for pkg in [WOORI, OTHER] {
            assert_eq!(
                r(
                    pkg,
                    WOORI_TITLE,
                    "[출금] ㈜가나상회 15,000원 1002-000-000***계좌 잔액 100,000원 12/01 15:05:00",
                    "2026-12-01 15:05"
                ),
                t("가나상회", 15000, "2026-12-01")
            );
        }
        assert_eq!(
            r(
                WOORI,
                WOORI_TITLE,
                "[출금] 주식회사 다라 2,500원 1002-000-000***계좌 잔액 200,000원 11/30 09:04:01",
                "2026-12-01 08:00"
            ),
            t("다라", 2500, "2026-11-30")
        );
        assert_eq!(
            r(
                WOORI,
                WOORI_TITLE,
                "[출금] 배달클럽_가게 4,000원 1002-000-000***계좌 잔액 250,000원 11/30 10:36:29",
                "2026-11-30 10:36"
            ),
            t("배달클럽_가게", 4000, "2026-11-30")
        );
        assert_eq!(
            r(
                WOORI,
                WOORI_TITLE,
                "[출금] 가나마트(역점) 3,000원 1002-000-000***계좌 잔액 50,000원 12/01 15:05:00",
                "2026-12-01 15:05"
            )
            .0,
            "가나마트(역점)"
        );
        // The balance in parentheses, no time: the day it arrived.
        assert_eq!(
            r(
                WOORI,
                WOORI_TITLE,
                "[출금] (주)가나상회 15,000원 1-2-3계좌 (잔액 100,000원) 12/01",
                "2026-12-02 09:00"
            ),
            t("가나상회", 15000, "2026-12-02")
        );
        // A card bill gets a hint.
        let p = read(
            WOORI,
            WOORI_TITLE,
            "[출금] 우리카드결제대금 300,000원 1002-000-000***계좌 12/01 03:08:55",
            0,
        )
        .unwrap();
        assert_eq!(
            (p.name.as_str(), p.amount, p.hint.is_some()),
            ("우리카드결제대금", 300000, true)
        );
        // A December withdrawal notified in January.
        assert_eq!(
            r(
                WOORI,
                WOORI_TITLE,
                "[출금] 영상구독서비스 9,900원 1002-000-000***계좌 12/31 23:59:00",
                "2027-01-01 00:01"
            )
            .2,
            "2026-12-31"
        );
        // Deposits are not expenses.
        assert!(read(
            WOORI,
            WOORI_TITLE,
            "[입금] 홍길동        12,000원 1002-000-000***계좌 잔액 50,000원 12/01 15:06:20",
            0
        )
        .is_none());
        assert!(read(
            WOORI,
            WOORI_TITLE,
            "[입금] 체크할인캐시백 210원 1002-000-000***계좌 잔액 60,000원 12/01 10:25:09",
            0
        )
        .is_none());
    }

    #[test]
    fn kakaobank_withdrawals() {
        // Title "출금 금액원", text "from → to": the receiver is the name, the day it arrived the date.
        for pkg in [KAKAOBANK, OTHER] {
            assert_eq!(
                r(
                    pkg,
                    "출금 12,000원",
                    "입출금통장(1234) → 홍길동",
                    "2026-12-01 15:06"
                ),
                t("홍길동", 12000, "2026-12-01")
            );
            // The arrow may come on a later line; one in the title's line is not the name.
            assert_eq!(
                r(
                    pkg,
                    "출금 12,000원",
                    "입출금통장(1234)\n잔액 안내\n→ 홍길동",
                    "2026-12-01 15:06"
                )
                .0,
                "홍길동"
            );
            assert_eq!(
                r(
                    pkg,
                    "출금 12,000원 → 상세",
                    "입출금통장(1234) → 홍길동",
                    "2026-12-01 15:06"
                )
                .0,
                "홍길동"
            );
            // A title broken over lines is read as one line.
            assert_eq!(
                r(
                    pkg,
                    "출금\n12,000원",
                    "입출금통장(1234) → 홍길동",
                    "2026-12-01 15:06"
                ),
                t("홍길동", 12000, "2026-12-01")
            );
            assert_eq!(
                r(
                    pkg,
                    "출금 12,000원\r\n상세 → 보기",
                    "입출금통장(1234) → 홍길동",
                    "2026-12-01 15:06"
                )
                .0,
                "홍길동"
            );
            // No arrow: the next line; nothing at all: "출금".
            assert_eq!(
                r(pkg, "출금 12,000원", "가나상회", "2026-12-01 15:06").0,
                "가나상회"
            );
            assert_eq!(r(pkg, "출금 12,000원", "", "2026-12-01 15:06").0, "출금");
            // Deposits and ads are not expenses.
            assert!(read(pkg, "입금 10,000원", "김철수 → 입출금통장(1234)", 0).is_none());
            assert!(read(
                pkg,
                "(광고) 💡 최고 연 5% 적금 출시",
                "AI 목표적금으로 월 최대 100만원까지, 자유롭게 저축해 보세요.",
                0
            )
            .is_none());
            assert!(read(
                pkg,
                "(광고) 수고했어 오늘도~🎵",
                "지친 홍길동님을 위한 소소한 퀴즈 혜택 도착!",
                0
            )
            .is_none());
        }
        assert_eq!(
            r(
                KAKAOBANK,
                "출금 1,250,000원",
                "입출금통장(1234) → 가나상사(월세)",
                "2026-12-01 15:06"
            ),
            t("가나상사(월세)", 1250000, "2026-12-01")
        );
    }

    #[test]
    fn only_alerts_that_start_with_withdrawal() {
        // Symbols before "출금" do not count; words do.
        assert_eq!(
            r(OTHER, "", "■ 출금 : 가나상회 5,000원", "2026-12-01 10:00"),
            t("가나상회", 5000, "2026-12-01")
        );
        assert!(read(OTHER, "[출금알림]", "", 0).is_none());
        // A title "출금알림" without an amount: the text is read.
        assert_eq!(
            r(
                OTHER,
                "[출금알림]",
                "[출금] 가나상회 5,000원 1-2-3계좌 12/01 10:00:00",
                "2026-12-01 10:00"
            ),
            t("가나상회", 5000, "2026-12-01")
        );
        for pkg in [OTHER, KB, WOORI, KAKAOBANK] {
            assert!(read(
                pkg,
                "KB국민카드",
                "홍*동님 12,300원 일시불 승인 11/11 13:20 스타벅스강남점 누적 523,000원",
                0
            )
            .is_none());
            assert!(read(pkg, "주문이 완료되었어요", "결제금액 24,900원", 0).is_none());
            assert!(read(pkg, "입금 알림", "오늘 출금 12,000원", 0).is_none());
            assert!(read(
                pkg,
                "환율동향 안내",
                "홍*동님, [주간환율전망] 한국은행의 강한 성장 전망",
                0
            )
            .is_none());
        }
        // The amount must be on the 출금 line: a balance on a later line is not it.
        assert!(read(OTHER, "출금 알림", "잔액 50,000원", 0).is_none());
        assert!(read(OTHER, "", "[출금] 가나상회\n15,000원", 0).is_none());
        assert!(read(OTHER, "", "[출금] 가나상회\r15,000원", 0).is_none());
        // The date must be on the 출금 line too.
        assert_eq!(
            r(
                OTHER,
                "이전 계좌 11/30 10:00",
                "[출금] B 15,000원 2계좌",
                "2026-12-01 10:00"
            )
            .2,
            "2026-12-01"
        );
        assert_eq!(
            r(
                OTHER,
                "",
                "[출금] B 15,000원 2계좌\n11/30 10:00",
                "2026-12-01 10:00"
            )
            .2,
            "2026-12-01"
        );
        // The first amount after 출금 is the amount, as the alert puts it.
        assert_eq!(
            r(
                OTHER,
                "",
                "[출금] 한도상회 3,000원 1-2-3계좌 잔액 9,000원 12/01 10:00:00",
                "2026-12-01 10:00"
            ),
            t("한도상회", 3000, "2026-12-01")
        );
        assert_eq!(r(OTHER, "", "출금 15000원", "2026-12-01 10:00").1, 15000);
        // A cancelled withdrawal is marked.
        assert!(
            read(OTHER, "", "[출금취소] 가나상회 5,000원", 0)
                .unwrap()
                .cancel
        );
        assert!(
            read(
                KB,
                "출금취소 5,000원",
                "홍*동 12/01 10:00 123456-**-***789 가나상회 스마트폰출금 5,000 잔액9,000",
                0
            )
            .unwrap()
            .cancel
        );
    }

    #[test]
    fn notifications_wait_for_the_user() {
        let dir = db::test_dir("notif", "wait");
        let d = db::Db::open(dir.join("a.db")).unwrap();
        d.write(|tx| Ok(tx.execute("INSERT INTO notif_apps (package, label, enabled, rule_json) VALUES ('com.bank', '은행', 1, '{}')", [])?)).unwrap();
        let out = RawNotification {
            package: "com.bank".into(),
            title: WOORI_TITLE.into(),
            text: "[출금] 편의점 9,900원 1-2-3계좌 11/28 10:00:00".into(),
            posted_at: ts("2026-11-28 10:01"),
        };
        let ad = RawNotification {
            package: "com.bank".into(),
            title: "(광고) 혜택".into(),
            text: "5,000원 할인".into(),
            posted_at: ts("2026-11-28 10:02"),
        };
        assert_eq!(
            d.write(|tx| ingest(tx, &[out.clone(), ad, out.clone()]))
                .unwrap(),
            1
        );
        d.with(|c| {
            let expenses: i64 = c.query_row("SELECT COUNT(*) FROM expenses", [], |r| r.get(0))?;
            let st: Vec<String> = c
                .prepare("SELECT status FROM notif_inbox ORDER BY id")?
                .query_map([], |r| r.get(0))?
                .collect::<rusqlite::Result<_>>()?;
            assert_eq!(
                (expenses, st),
                (0, vec!["pending".to_string(), "ignored".to_string()])
            );
            Ok(())
        })
        .unwrap();
        assert_eq!(
            suggest(std::slice::from_ref(&out))[0]
                .as_ref()
                .map(|p| (p.amount, p.name.as_str())),
            Some((9900, "편의점"))
        );
        // Registering twice (double press, or another device first) adds one expense.
        let id: i64 = d
            .with(|c| {
                Ok(c.query_row(
                    "SELECT id FROM notif_inbox WHERE status='pending'",
                    [],
                    |r| r.get(0),
                )?)
            })
            .unwrap();
        let mut e = Map::new();
        e.insert("name".into(), json!("편의점"));
        e.insert("amount".into(), json!(9900));
        assert!(d.write(|tx| register(tx, id, &e)).is_ok());
        assert!(d.write(|tx| register(tx, id, &e)).is_err());
        // An ignored notification adds nothing either.
        let ad: i64 = d
            .with(|c| {
                Ok(c.query_row(
                    "SELECT id FROM notif_inbox WHERE status='ignored'",
                    [],
                    |r| r.get(0),
                )?)
            })
            .unwrap();
        assert!(d.write(|tx| register(tx, ad, &e)).is_err());
        let (n, st): (i64, String) = d
            .with(|c| {
                Ok(c.query_row(
                    "SELECT (SELECT COUNT(*) FROM expenses), status FROM notif_inbox WHERE id=?1",
                    [id],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )?)
            })
            .unwrap();
        assert_eq!((n, st.as_str()), (1, "parsed"));
    }

    #[test]
    fn resort_moves_what_is_not_a_withdrawal_once() {
        let dir = db::test_dir("notif", "resort");
        let d = db::Db::open(dir.join("a.db")).unwrap();
        // A new DB has nothing to sort: looking at the list writes nothing.
        let before = d.last_modified().unwrap();
        assert_eq!(d.write(|tx| resort(tx)).unwrap(), 0);
        assert_eq!(d.last_modified().unwrap(), before);
        d.write(|tx| {
            // One of an earlier release, not sorted yet.
            tx.execute("DELETE FROM meta WHERE key=?1", [SORTED])?;
            // Stored under the earlier rules: all pending.
            for (title, text) in [("(광고) 혜택", "퀴즈"), ("KB국민카드", "승인 9,900원 11/28 10:00 편의점"), (WOORI_TITLE, "[입금] 홍길동 1,000원 1-2-3계좌 12/01 10:00:00"), (WOORI_TITLE, "[출금] 가게 5,000원 1-2-3계좌 12/01 11:00:00")] {
                tx.execute("INSERT INTO notif_inbox (package, title, text, posted_at, status) VALUES ('com.bank', ?1, ?2, ?3, 'pending')", rusqlite::params![title, text, ts("2026-12-01 11:00")])?;
            }
            Ok(())
        })
        .unwrap();
        assert_eq!(d.write(|tx| resort(tx)).unwrap(), 3);
        // Only once: a notification brought back stays.
        d.write(|tx| Ok(tx.execute("UPDATE notif_inbox SET status='pending'", [])?))
            .unwrap();
        assert_eq!(d.write(|tx| resort(tx)).unwrap(), 0);
    }

    #[test]
    fn typed_in_alerts() {
        let dir = db::test_dir("notif", "typed");
        let d = db::Db::open(dir.join("a.db")).unwrap();
        let bank = WOORI;
        let out = RawNotification {
            package: bank.into(),
            title: WOORI_TITLE.into(),
            text: "[출금] 가나상회 15,000원 1002-000-000***계좌 잔액 100,000원 12/01 15:05:00"
                .into(),
            posted_at: ts("2026-12-01 15:05"),
        };
        let dep = RawNotification {
            package: bank.into(),
            title: WOORI_TITLE.into(),
            text: "[입금] 홍길동 10,000원 1002-000-000***계좌 12/01 15:06:00".into(),
            posted_at: ts("2026-12-01 15:06"),
        };
        // The listener's queue is strict: an app that is not selected is dropped.
        assert_eq!(
            d.write(|tx| ingest(tx, &[out.clone(), dep.clone()]))
                .unwrap(),
            0
        );
        // Typed in, an app without a notif_apps row is read.
        assert!(d.write(|tx| add_typed(tx, &out)).unwrap());
        assert!(!d.write(|tx| add_typed(tx, &dep)).unwrap());
        // Not stored, and the user is told: a second copy, an app turned off.
        assert!(d.write(|tx| add_typed(tx, &out)).is_err());
        d.write(|tx| {
            Ok(tx.execute(
                "INSERT INTO notif_apps (package, label, enabled) VALUES (?1, '우리', 0)",
                [bank],
            )?)
        })
        .unwrap();
        let later = RawNotification {
            posted_at: ts("2026-12-01 16:00"),
            ..out
        };
        assert!(d.write(|tx| add_typed(tx, &later)).is_err());
        let n: i64 = d
            .with(|c| Ok(c.query_row("SELECT COUNT(*) FROM notif_inbox", [], |r| r.get(0))?))
            .unwrap();
        assert_eq!(n, 2);
    }
}
