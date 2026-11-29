//! Turns payment/shopping app notifications into ledger rows.
//! Parsing lives in Rust (not Kotlin) so rules can be tested on desktop too.
//!
//! Flow: on Android the Kotlin listener queues notifications from watched
//! apps; lib.rs (`notif_sync`) drains that queue via mobile.rs and calls
//! `ingest`, which stores each one in `notif_inbox` as "pending" (or
//! "ignored" if the app's rule filters it out). Nothing becomes an expense
//! automatically: the UI asks `suggest` what a notification reads as, the
//! user edits/confirms it, and `register` writes the expense and marks the
//! inbox row "parsed". `preview` lets the rule editor test a rule on sample
//! text.
//!
//! Commands in lib.rs: `notif_preview`, `notif_ingest`, `notif_suggest`,
//! `notif_register`, `notif_sync`.

use chrono::{Datelike, Local, NaiveDate, TimeZone};
use regex::Regex;
use rusqlite::{Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use std::sync::OnceLock;

use crate::db;
use crate::error::{Error, Result};

/// Per-app parsing rule (stored as JSON in `notif_apps.rule_json`). All fields
/// optional; empty fields fall back to the built-in Korean heuristics.
#[derive(Deserialize, Serialize, Default, Clone)]
#[serde(default)]
pub struct Rule {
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
}

/// What one notification reads as. `purchased_at` is "YYYY-MM-DD".
#[derive(Serialize, Debug, PartialEq)]
pub struct Parsed {
    pub name: String,
    pub amount: i64,
    pub purchased_at: String,
    /// A cancellation or refund notice: worth a look before it becomes an expense.
    pub cancel: bool,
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
    // A December purchase notified in January belongs to the previous year.
    let mut year = posted.year();
    if mo > posted.month() + 1 {
        year -= 1;
    }
    let ndt = NaiveDate::from_ymd_opt(year, mo, d)?.and_hms_opt(h, mi, 0)?;
    Some((ndt, c.get(0)?.end()))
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
/// Used by: `parse`, `ingest`.
fn full_text(title: &str, text: &str) -> String {
    format!("{title}\n{text}")
}

/// What a rule's own regex picks out of `hay`: its first capture group, else
/// the whole match. A regex that fails to compile simply finds nothing.
/// Used by: `parse` (`amount_regex`, `name_regex`).
fn user_capture<'h>(pattern: &str, hay: &'h str) -> Option<&'h str> {
    let c = Regex::new(pattern).ok()?.captures(hay)?;
    c.get(1).or(c.get(0)).map(|m| m.as_str())
}

/// The app's rule says this notification is not about a payment (an ad, a
/// delivery update, ...): it goes straight to "무시함".
fn skipped(rule: &Rule, full: &str) -> bool {
    (!rule.include.trim().is_empty() && !split_keywords(&rule.include).any(|k| full.contains(k))) || split_keywords(&rule.exclude).any(|k| full.contains(k))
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

    let dt = find_datetime(&full, posted);
    let purchased_at = dt.map(|(d, _)| d.format("%Y-%m-%d").to_string()).unwrap_or_else(|| posted.format("%Y-%m-%d").to_string());

    let name = match rule.name_source.as_str() {
        "title" => clean_name(title),
        "text" => clean_name(text.lines().next().unwrap_or("")),
        "regex" => user_capture(&rule.name_regex, &full).map(clean_name).unwrap_or_default(),
        _ => {
            // Card approvals put the merchant right after the timestamp.
            let after_dt = dt.and_then(|(_, end)| full.get(end..)).map(|rest| clean_name(rest.lines().find(|l| !l.trim().is_empty()).unwrap_or(""))).filter(|n| !n.is_empty());
            after_dt.unwrap_or_else(|| {
                let t = clean_name(title);
                if t.is_empty() { clean_name(text) } else { t }
            })
        }
    };
    Some(Parsed { name: if name.is_empty() { "알림 결제".into() } else { name }, amount, purchased_at, cancel: is_cancel(&full) })
}

/// The app's (enabled flag, rule) from `notif_apps`; None if the app is not
/// registered there. A missing or broken `rule_json` gives the default rule.
fn rule_of(conn: &Connection, package: &str) -> Result<Option<(i64, Rule)>> {
    let app: Option<(i64, Option<String>)> = conn
        .query_row("SELECT enabled, rule_json FROM notif_apps WHERE package=?1", [package], |r| Ok((r.get(0)?, r.get(1)?)))
        .optional()?;
    Ok(app.map(|(enabled, j)| (enabled, j.and_then(|j| serde_json::from_str(&j).ok()).unwrap_or_default())))
}

/// Stores notifications in the inbox. Nothing becomes an expense until the
/// user checks it there: "지출로 등록" opens the expense editor filled with what
/// [`suggest`] read. Returns how many now wait in "확인 필요".
/// Notifications from unknown or disabled apps are dropped. Runs inside the
/// caller's write transaction (`tx`).
pub fn ingest(tx: &Connection, items: &[RawNotification]) -> Result<usize> {
    let mut waiting = 0;
    for n in items {
        let Some((enabled, rule)) = rule_of(tx, &n.package)? else { continue };
        if enabled == 0 {
            continue;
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
            continue;
        }
        let skip = skipped(&rule, &full_text(&n.title, &n.text));
        let mut inbox = Map::new();
        inbox.insert("package".into(), json!(n.package));
        inbox.insert("title".into(), json!(n.title));
        inbox.insert("text".into(), json!(n.text));
        inbox.insert("posted_at".into(), json!(n.posted_at));
        inbox.insert("status".into(), json!(if skip { "ignored" } else { "pending" }));
        db::upsert(tx, "notif_inbox", &inbox)?;
        if !skip {
            waiting += 1;
        }
    }
    Ok(waiting)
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
    items.iter().map(|n| Ok(rule_of(conn, &n.package)?.and_then(|(_, rule)| parse(&rule, &n.title, &n.text, n.posted_at)))).collect()
}

/// For the rule editor (`notif_preview`): parses sample text with a rule
/// that has not been saved yet. An invalid rule object counts as the default.
pub fn preview(rule: &Value, title: &str, text: &str) -> Option<Parsed> {
    let rule: Rule = serde_json::from_value(rule.clone()).unwrap_or_default();
    parse(&rule, title, text, Local::now().timestamp_millis())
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

    #[test]
    fn december_purchase_seen_in_january() {
        let p = parse(&Rule::default(), "카드", "승인 30,000원 12/31 23:50 편의점", ts("2027-01-01 00:05")).unwrap();
        assert_eq!(p.purchased_at, "2026-12-31");
    }
}
