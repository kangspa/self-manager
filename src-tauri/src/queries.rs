//! Read-heavy aggregate queries that would be wasteful to assemble on the
//! frontend from generic lists.
//!
//! Read-only reports, each one Tauri command in lib.rs:
//! - [`expense_dashboard`] (`expense_dashboard` command): totals of the 지출
//!   dashboard, grouped by month, day, item, location and status.
//! - [`subscription_schedule`] (`subscription_schedule` command): the charge
//!   days of 정기 결제 in a date range, computed from each subscription's cycle.
//! - [`subscription_reminders`] (`subscription_reminders` command): the
//!   notification of the day before each of those days.
//! - [`daily_view`] (`daily_view` command): per day, which 일일 관리 items the
//!   rules plan and which logs were recorded.
//!
//! Each takes a borrowed SQLite connection (`&Connection`, handed in by
//! `Db::with`) and returns JSON (`serde_json::Value`) the frontend reads as-is.
//! Dates travel as 'YYYY-MM-DD' strings.

use chrono::{Datelike, Duration, NaiveDate, NaiveDateTime, NaiveTime};
use rusqlite::types::Value as SqlValue;
use rusqlite::{Connection, OptionalExtension};
use serde::Serialize;
use serde_json::{json, Value};

use crate::chat::won;
use crate::db::query_json;
use crate::error::Result;

/// The 'YYYY-MM-DD' at the start of `s` (any time after it is ignored).
/// `None` (Python's None) when it is missing or not a date: `s.get(0..10)?`
/// returns `None` early if the string is shorter than 10 bytes.
/// Used by: this module, calendar.rs.
pub fn parse_date(s: &str) -> Option<NaiveDate> {
    NaiveDate::parse_from_str(s.get(0..10)?, "%Y-%m-%d").ok()
}

/// A date as 'YYYY-MM-DD', the form dates are stored and sent in.
/// Used by: this module, calendar.rs.
pub fn format_date(d: NaiveDate) -> String {
    d.format("%Y-%m-%d").to_string()
}

/// 28..=31: the first day of the next month minus one day.
fn last_day_of_month(y: i32, m: u32) -> u32 {
    let (ny, nm) = if m == 12 { (y + 1, 1) } else { (y, m + 1) };
    // 28 only for a year chrono cannot represent, which no caller passes.
    NaiveDate::from_ymd_opt(ny, nm, 1)
        .and_then(|d| d.pred_opt())
        .map_or(28, |d| d.day())
}

/// Charge dates of one subscription between `from` and `to` inclusive.
///
/// - `cycle`: "weekly" (`day` = weekday, 0 = Sunday), "yearly" (`month` +
///   `day`), anything else is monthly (`day` of the month).
/// - A day past the month's end falls on its last day (31 -> Feb 28).
/// - `start` / `end` (the subscription's own period, optional) narrow the range.
///
/// Pure function (no DB), so it is unit-tested below.
pub fn subscription_dates(
    cycle: &str,
    day: Option<i64>,
    month: Option<i64>,
    start: Option<NaiveDate>,
    end: Option<NaiveDate>,
    from: NaiveDate,
    to: NaiveDate,
) -> Vec<NaiveDate> {
    let mut out = Vec::new();
    let lo = start.map_or(from, |s| s.max(from));
    let hi = end.map_or(to, |e| e.min(to));
    if lo > hi {
        return out;
    }
    match cycle {
        "weekly" => {
            let wd = day.unwrap_or(1).rem_euclid(7) as u32; // 0 = Sunday
            let mut d = lo;
            while d <= hi {
                if d.weekday().num_days_from_sunday() == wd {
                    out.push(d);
                    d += Duration::days(7);
                } else {
                    d += Duration::days(1);
                }
            }
        }
        "yearly" => {
            let m = month.unwrap_or(1).clamp(1, 12) as u32;
            for y in lo.year()..=hi.year() {
                let dd = (day.unwrap_or(1).max(1) as u32).min(last_day_of_month(y, m));
                if let Some(d) = NaiveDate::from_ymd_opt(y, m, dd) {
                    if d >= lo && d <= hi {
                        out.push(d);
                    }
                }
            }
        }
        _ => {
            // Monthly: one candidate per month from `lo`'s month until past `hi`.
            let (mut y, mut m) = (lo.year(), lo.month());
            loop {
                let dd = (day.unwrap_or(1).max(1) as u32).min(last_day_of_month(y, m));
                let Some(d) = NaiveDate::from_ymd_opt(y, m, dd) else {
                    break; // a year chrono cannot represent: nothing more to list
                };
                if d > hi {
                    break;
                }
                if d >= lo {
                    out.push(d);
                }
                if m == 12 {
                    y += 1;
                    m = 1;
                } else {
                    m += 1;
                }
            }
        }
    }
    out
}

/// Upcoming/past charges of active subscriptions within a date range.
/// One JSON object per charge (date, subscription id, name, amount, ...),
/// sorted by date. An unparsable `from`/`to` gives an empty list, not an error.
/// Used by: the `subscription_schedule` command and [`expense_dashboard`]
/// (next 30 days).
pub fn subscription_schedule(conn: &Connection, from: &str, to: &str) -> Result<Vec<Value>> {
    let (Some(f), Some(t)) = (parse_date(from), parse_date(to)) else {
        return Ok(vec![]);
    };
    let subs = query_json(conn, "SELECT * FROM subscriptions WHERE active=1", &[])?;
    let mut out = Vec::new();
    for s in subs {
        let dates = subscription_dates(
            s["cycle"].as_str().unwrap_or("monthly"),
            s["day"].as_i64(),
            s["month"].as_i64(),
            s["start_date"].as_str().and_then(parse_date),
            s["end_date"].as_str().and_then(parse_date),
            f,
            t,
        );
        for d in dates {
            out.push(json!({
                "date": format_date(d),
                "subscription_id": s["id"], "name": s["name"], "amount": s["amount"],
                "item_id": s["item_id"], "location_id": s["location_id"], "cycle": s["cycle"],
            }));
        }
    }
    out.sort_by(|a, b| a["date"].as_str().cmp(&b["date"].as_str()));
    Ok(out)
}

/// The notification of the day before 정기 결제 is paid.
#[derive(Debug, PartialEq, Serialize)]
pub struct Reminder {
    /// When it is shown, local time ("2026-12-31T09:00:00" as JSON).
    pub at: NaiveDateTime,
    pub title: String,
    pub body: String,
}

/// The app_settings row with the time of day of those notifications: "09:00",
/// or "-09:00" when turned off (the time is kept for turning it on again).
/// Written by src/features/ledger/reminders.ts.
const REMIND_KEY: &str = "subscription.remind";
/// The time without such a row: on, for whoever never touched the setting.
const REMIND_AT: &str = "09:00";

/// The notifications of the `days` days from `from` on: one for each day
/// with something to pay the day after, naming all of it. They say the date,
/// never "내일": Android shows one missed while the phone was off later.
/// Empty when turned off.
/// Used by: the `subscription_reminders` command (Android hands them to the
/// OS) and calendar.rs `spawn_reminder_loop` (desktop).
pub fn subscription_reminders(
    conn: &Connection,
    from: NaiveDate,
    days: i64,
) -> Result<Vec<Reminder>> {
    let set: Option<Option<String>> = conn
        .query_row(
            "SELECT value FROM app_settings WHERE key = ?1",
            [REMIND_KEY],
            |r| r.get(0),
        )
        .optional()?;
    let time = set.flatten().unwrap_or_else(|| REMIND_AT.to_string());
    let Ok(time) = NaiveTime::parse_from_str(&time, "%H:%M") else {
        return Ok(vec![]);
    };
    let paid = subscription_schedule(
        conn,
        &format_date(from + Duration::days(1)),
        &format_date(from + Duration::days(days)),
    )?;
    let mut out = Vec::new();
    // Sorted by date, so the payments of a day are side by side.
    for day in paid.chunk_by(|a, b| a["date"] == b["date"]) {
        let Some(date) = day[0]["date"].as_str().and_then(parse_date) else {
            continue;
        };
        let amount = |s: &Value| s["amount"].as_i64().unwrap_or(0);
        let mut body = day
            .iter()
            .map(|s| {
                let name = s["name"].as_str().unwrap_or("").trim();
                let name = if name.is_empty() {
                    "이름 없음"
                } else {
                    name
                };
                format!("{name} {}", won(amount(s)))
            })
            .collect::<Vec<_>>()
            .join(", ");
        if day.len() > 1 {
            body += &format!(" (모두 {})", won(day.iter().map(amount).sum()));
        }
        let weekday = ["일", "월", "화", "수", "목", "금", "토"]
            [date.weekday().num_days_from_sunday() as usize];
        out.push(Reminder {
            at: (date - Duration::days(1)).and_time(time),
            title: format!(
                "정기 결제 예정 · {}월 {}일({weekday})",
                date.month(),
                date.day()
            ),
            body,
        });
    }
    Ok(out)
}

/// Monthly-equivalent cost of all active subscriptions
/// (yearly / 12, weekly * 52 / 12).
fn subscription_monthly_total(conn: &Connection) -> Result<f64> {
    let rows = query_json(
        conn,
        "SELECT amount, cycle FROM subscriptions WHERE active=1",
        &[],
    )?;
    Ok(rows
        .iter()
        .map(|r| {
            let a = r["amount"].as_f64().unwrap_or(0.0);
            match r["cycle"].as_str() {
                Some("yearly") => a / 12.0,
                Some("weekly") => a * 52.0 / 12.0,
                _ => a,
            }
        })
        .sum())
}

/// Totals for `from..=to`, counted by the purchase day or, with `by_paid`, by
/// the day the money leaves.
///
/// Returns one JSON object: `total`, `count`, `by_month`, `by_day`, `by_item`,
/// `by_location`, `by_status` (each a list of `{key|id, total, count}`),
/// `by_month_item` / `by_day_item` (`{key, id, label, color, total, count}`:
/// each month's / day's spending per item), `top`
/// (5 largest), `subscription_monthly` and `upcoming` (charges in the next 30
/// days). Only fixed column names are formatted into the SQL; the dates go in
/// as `?1`/`?2` parameters.
pub fn expense_dashboard(conn: &Connection, from: &str, to: &str, by_paid: bool) -> Result<Value> {
    // `to` is inclusive; compare with the next-day bound (older rows may still carry a time).
    let to_excl = parse_date(to)
        .map(|d| format_date(d + Duration::days(1)))
        .unwrap_or_else(|| to.to_string());
    let p = [SqlValue::Text(from.to_string()), SqlValue::Text(to_excl)];
    let day = if by_paid {
        "COALESCE(paid_at, purchased_at)"
    } else {
        "purchased_at"
    };
    // An empty withdrawal day means "the purchase day" (see schema.rs migration 5).
    let range = format!("{day} >= ?1 AND {day} < ?2");
    let totals = query_json(conn, &format!("SELECT COUNT(*) AS count, COALESCE(SUM(amount),0) AS total FROM expenses WHERE {range}"), &p)?;
    let by_month = query_json(conn, &format!("SELECT substr({day},1,7) AS key, SUM(amount) AS total, COUNT(*) AS count FROM expenses WHERE {range} GROUP BY key ORDER BY key"), &p)?;
    let by_day = query_json(conn, &format!("SELECT substr({day},1,10) AS key, SUM(amount) AS total, COUNT(*) AS count FROM expenses WHERE {range} GROUP BY key ORDER BY key"), &p)?;
    // A closure (a small local function, like a Python lambda): totals grouped
    // by an option column, with that option's label and colour joined in.
    let group = |col: &str| {
        query_json(
            conn,
            &format!(
                "SELECT e.{col} AS id, o.label AS label, o.color AS color, SUM(e.amount) AS total, COUNT(*) AS count
                 FROM expenses e LEFT JOIN option_items o ON o.id = e.{col}
                 WHERE {range} GROUP BY e.{col} ORDER BY total DESC"
            ),
            &p,
        )
    };
    let by_item = group("item_id")?;
    let by_location = group("location_id")?;
    let by_status = group("status_id")?;
    // Each bar of the chart split by item (shown when a bar is hovered or
    // held): per month and per day, largest first within a bar.
    let split = |len: u8| {
        query_json(
            conn,
            &format!(
                "SELECT substr({day},1,{len}) AS key, e.item_id AS id, o.label AS label, o.color AS color, SUM(e.amount) AS total, COUNT(*) AS count
                 FROM expenses e LEFT JOIN option_items o ON o.id = e.item_id
                 WHERE {range} GROUP BY key, e.item_id ORDER BY key, total DESC"
            ),
            &p,
        )
    };
    let by_month_item = split(7)?;
    let by_day_item = split(10)?;
    let top = query_json(conn, &format!("SELECT id, name, amount, {day} AS day FROM expenses WHERE {range} ORDER BY amount DESC LIMIT 5"), &p)?;
    let today = chrono::Local::now().date_naive();
    let upcoming = subscription_schedule(
        conn,
        &format_date(today),
        &format_date(today + Duration::days(30)),
    )?;
    Ok(json!({
        "total": totals[0]["total"], "count": totals[0]["count"],
        "by_month": by_month, "by_day": by_day, "by_item": by_item, "by_location": by_location, "by_status": by_status,
        "by_month_item": by_month_item, "by_day_item": by_day_item,
        "top": top, "subscription_monthly": subscription_monthly_total(conn)?, "upcoming": upcoming,
    }))
}

/// Whether a daily rule plans its item on day `d`: "daily", "weekday" (comma
/// list, 0 = Sunday), "monthday" (comma list of days) or "date" (comma list
/// of 'YYYY-MM-DD'). The same matching runs in TS for Android reminders
/// (src/features/daily/reminders.ts `ruleHits`).
/// Used by: `daily_view`, calendar.rs (desktop daily reminders).
pub fn rule_hits(rule_type: &str, value: &str, d: NaiveDate) -> bool {
    let has = |want: &str| value.split(',').any(|x| x.trim() == want);
    match rule_type {
        "daily" => true,
        "weekday" => has(&d.weekday().num_days_from_sunday().to_string()),
        "monthday" => has(&d.day().to_string()),
        "date" => has(&format_date(d)),
        _ => false,
    }
}

/// For each date in range: presets that are *planned* by rules and logs the user added.
///
/// Returns `{ "YYYY-MM-DD": { "planned": [preset_id, ...], "logs": [row, ...] } }`.
/// A rule (`daily_rules`) plans its preset on a day by `rule_type`: "daily",
/// "weekday" (comma list, 0 = Sunday), "monthday" (comma list of days) or
/// "date" (comma list of 'YYYY-MM-DD'). Archived presets plan nothing. The
/// range is capped at about 400 days.
pub fn daily_view(conn: &Connection, from: &str, to: &str) -> Result<Value> {
    let (Some(f), Some(t)) = (parse_date(from), parse_date(to)) else {
        return Ok(json!({}));
    };
    let rules = query_json(conn, "SELECT r.preset_id, r.rule_type, r.value FROM daily_rules r JOIN daily_presets p ON p.id=r.preset_id WHERE p.archived=0", &[])?;
    let logs = query_json(
        conn,
        "SELECT * FROM daily_logs WHERE date >= ?1 AND date <= ?2 ORDER BY created_at",
        &[SqlValue::Text(from.into()), SqlValue::Text(to.into())],
    )?;
    let mut days = serde_json::Map::new();
    let mut d = f;
    while d <= t && (d - f).num_days() <= 400 {
        let key = format_date(d);
        let mut planned: Vec<Value> = Vec::new();
        for r in &rules {
            let hit = rule_hits(
                r["rule_type"].as_str().unwrap_or(""),
                r["value"].as_str().unwrap_or(""),
                d,
            );
            if hit && !planned.contains(&r["preset_id"]) {
                planned.push(r["preset_id"].clone());
            }
        }
        let day_logs: Vec<Value> = logs
            .iter()
            .filter(|l| l["date"].as_str() == Some(key.as_str()))
            .cloned()
            .collect();
        days.insert(key, json!({ "planned": planned, "logs": day_logs }));
        d += Duration::days(1);
    }
    Ok(Value::Object(days))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(s: &str) -> NaiveDate {
        parse_date(s).unwrap()
    }

    #[test]
    fn monthly_clamps_to_last_day() {
        let v = subscription_dates(
            "monthly",
            Some(31),
            None,
            None,
            None,
            d("2026-01-01"),
            d("2026-03-31"),
        );
        assert_eq!(v, vec![d("2026-01-31"), d("2026-02-28"), d("2026-03-31")]);
    }

    #[test]
    fn weekly_and_yearly() {
        // 2026-11-11 is a Wednesday (3)
        let w = subscription_dates(
            "weekly",
            Some(3),
            None,
            None,
            None,
            d("2026-11-01"),
            d("2026-11-30"),
        );
        assert_eq!(w.len(), 4);
        assert_eq!(w[0], d("2026-11-04"));
        let y = subscription_dates(
            "yearly",
            Some(15),
            Some(2),
            None,
            None,
            d("2026-01-01"),
            d("2027-12-31"),
        );
        assert_eq!(y, vec![d("2026-02-15"), d("2027-02-15")]);
    }

    /// One notification the day before, for all that is paid on a day: at 09:00
    /// until the setting says another time, none when it is turned off.
    #[test]
    fn subscriptions_are_announced_the_day_before() {
        let db =
            crate::db::Db::open(crate::db::test_dir("test", "sub-remind").join("live.db")).unwrap();
        db.with(|c| {
            c.execute_batch(
                "INSERT INTO subscriptions(name, amount, cycle, day, month, active, end_date) VALUES
                 ('넷플릭스', 17000, 'monthly', 31, NULL, 1, NULL),
                 ('도메인', 22000, 'yearly', 28, 2, 1, NULL),
                 ('해지한 것', 9900, 'monthly', 28, NULL, 0, NULL),
                 ('끝난 것', 5000, 'monthly', 28, NULL, 1, '2027-02-27'),
                 ('통신비', 45000, 'monthly', 1, NULL, 1, NULL)",
            )?;
            Ok(())
        })
        .unwrap();
        let due = |from: &str, days: i64| {
            db.with(|c| subscription_reminders(c, d(from), days))
                .unwrap()
                .into_iter()
                .map(|r| (r.at.to_string(), r.title, r.body))
                .collect::<Vec<_>>()
        };
        let set = |v: &str| {
            db.write(|tx| {
                tx.execute(
                    "INSERT INTO app_settings(key, value) VALUES ('subscription.remind', ?1)
                     ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                    [v],
                )?;
                Ok(())
            })
            .unwrap();
        };
        let feb = (
            "2027-02-27 09:00:00".to_string(),
            "정기 결제 예정 · 2월 28일(일)".to_string(),
            "넷플릭스 17,000원, 도메인 22,000원 (모두 39,000원)".to_string(),
        );
        // The month's last day stands for the 31st.
        assert_eq!(due("2027-02-27", 1), vec![feb.clone()]);
        assert!(due("2027-02-26", 1).is_empty(), "two days before");
        let mar = due("2027-02-27", 2);
        assert_eq!(mar[0], feb);
        assert_eq!(
            mar[1],
            (
                "2027-02-28 09:00:00".to_string(),
                "정기 결제 예정 · 3월 1일(월)".to_string(),
                "통신비 45,000원".to_string()
            )
        );
        set("21:30");
        assert_eq!(due("2027-02-27", 1)[0].0, "2027-02-27 21:30:00");
        set("-21:30");
        assert!(due("2027-02-27", 2).is_empty(), "turned off");
    }

    /// Each bar's split by item: per month and per day, largest first, an
    /// expense without an item as its own row (id null), counted on the
    /// withdrawal day when asked.
    #[test]
    fn dashboard_splits_each_bar_by_item() {
        let dir = crate::db::test_dir("test", "dash-split");
        let db = crate::db::Db::open(dir.join("live.db")).unwrap();
        db.with(|c| {
            c.execute("INSERT INTO option_items(id, set_key, label, color) VALUES (9001, 'expense_item', '식비', '#f00'), (9002, 'expense_item', '교통', NULL)", [])?;
            c.execute_batch(
                "INSERT INTO expenses(name, amount, purchased_at, paid_at, item_id, source) VALUES
                 ('a', 1000, '2026-11-03', NULL, 9001, 'manual'),
                 ('b', 3000, '2026-11-03', NULL, 9002, 'manual'),
                 ('c', 500,  '2026-11-20', NULL, 9001, 'manual'),
                 ('d', 200,  '2026-11-20', NULL, NULL, 'manual'),
                 ('e', 4000, '2026-11-30', '2026-12-01', 9001, 'manual')",
            )?;
            Ok(())
        })
        .unwrap();
        let v = db
            .with(|c| expense_dashboard(c, "2026-11-01", "2026-12-31", false))
            .unwrap();
        let rows = |k: &str| {
            v[k].as_array()
                .unwrap()
                .iter()
                .map(|r| {
                    (
                        r["key"].as_str().unwrap().to_string(),
                        r["label"].as_str().map(String::from),
                        r["total"].as_f64().unwrap(),
                    )
                })
                .collect::<Vec<_>>()
        };
        let s = |x: &str| Some(x.to_string());
        assert_eq!(
            rows("by_month_item"),
            vec![
                ("2026-11".into(), s("식비"), 5500.0),
                ("2026-11".into(), s("교통"), 3000.0),
                ("2026-11".into(), None, 200.0)
            ]
        );
        assert_eq!(
            rows("by_day_item"),
            vec![
                ("2026-11-03".into(), s("교통"), 3000.0),
                ("2026-11-03".into(), s("식비"), 1000.0),
                ("2026-11-20".into(), s("식비"), 500.0),
                ("2026-11-20".into(), None, 200.0),
                ("2026-11-30".into(), s("식비"), 4000.0),
            ]
        );
        // By withdrawal day, 'e' moves to December.
        let v = db
            .with(|c| expense_dashboard(c, "2026-11-01", "2026-12-31", true))
            .unwrap();
        let months: Vec<(String, f64)> = v["by_month_item"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| {
                (
                    r["key"].as_str().unwrap().to_string(),
                    r["total"].as_f64().unwrap(),
                )
            })
            .collect();
        assert_eq!(
            months,
            vec![
                ("2026-11".into(), 3000.0),
                ("2026-11".into(), 1500.0),
                ("2026-11".into(), 200.0),
                ("2026-12".into(), 4000.0)
            ]
        );
    }

    #[test]
    fn respects_start_end() {
        let v = subscription_dates(
            "monthly",
            Some(10),
            None,
            Some(d("2026-02-01")),
            Some(d("2026-03-15")),
            d("2026-01-01"),
            d("2026-12-31"),
        );
        assert_eq!(v, vec![d("2026-02-10"), d("2026-03-10")]);
    }
}
