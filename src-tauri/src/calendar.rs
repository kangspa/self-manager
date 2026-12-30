//! Two-way sync between local `events` and the user's primary Google Calendar,
//! plus desktop reminder notifications.
//!
//! Sync bookkeeping per row: `gcal_updated` holds the `updated_at` value the row
//! had when it last matched Google. `updated_at != gcal_updated` means the user
//! edited it locally since. Both are set to Google's own time of the change, so
//! two devices that send or fetch the same version store the same row. `gcal_etag` is Google's version tag of the
//! event; a different etag from Google means it changed there.
//!
//! Main flow (`sync`, run by the `gcal_sync` command in lib.rs):
//! 1. Delete on Google the events deleted locally (ids queued as "tombstones"
//!    in `meta` by `add_tombstone`, called from the `event_delete` command).
//! 2. Push rows that are new or edited locally.
//! 3. Pull Google's events in a window (90 days back, 365 ahead) and apply
//!    the ones changed there, unless the local row has unsynced edits (the
//!    local edit wins and is pushed next time).
//!
//! Time formats: local rows store "YYYY-MM-DDTHH:MM" in local time (or
//! "YYYY-MM-DD" for all-day); Google uses RFC 3339 with an offset.
//!
//! The REST calls live in google.rs (`calendar_get/put/list/delete`).

use chrono::{DateTime, Duration, Local, NaiveDate, NaiveDateTime, NaiveTime, TimeZone};
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};
use tauri::{AppHandle, Manager};

use crate::db::{now_ms, query_json};
use crate::error::Result;
use crate::google;
use crate::queries::{format_date, parse_date, rule_hits};
use crate::AppState;

/// `meta` key holding a JSON array of Google event ids still to delete there.
const TOMBSTONES: &str = "gcal_tombstones";

/// "2024-05-01T09:30" (or with a space) in local time -> RFC 3339 with the
/// local offset. None if unparsable, or if the local time is ambiguous or does
/// not exist (daylight-saving switch).
fn local_to_rfc3339(s: &str) -> Option<String> {
    let ndt = NaiveDateTime::parse_from_str(s, "%Y-%m-%dT%H:%M")
        .or_else(|_| NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M"))
        .ok()?;
    Local
        .from_local_datetime(&ndt)
        .single()
        .map(|d| d.to_rfc3339())
}

/// Converts a local `events` row (as JSON) to a Google Calendar event body.
/// A missing end falls back to the start; a timed event whose end is before
/// its start gets a one-hour duration. `remind_minutes` becomes a single popup
/// reminder; none means "use the calendar's default reminders".
///
/// `now` is the event as Google has it, for changing one that is there already
/// (a PATCH, which merges `start`, `end` and `reminders` key by key): the keys
/// of the other shape are then cleared, or Google refuses the event for having
/// both. Reminders the app would show as they are stay out of the body, so an
/// event's further reminders are kept. One deleted there comes back, as the
/// local edit wins.
fn to_google(ev: &Value, now: Option<&Value>) -> Value {
    let all_day = ev["all_day"].as_i64() == Some(1);
    let start = ev["start_at"].as_str().unwrap_or("");
    let end = ev["end_at"]
        .as_str()
        .filter(|s| !s.is_empty())
        .unwrap_or(start);
    let (mut s, mut e) = if all_day {
        let sd = start.get(0..10).unwrap_or("").to_string();
        // Google's all-day end date is exclusive; ours is inclusive.
        let ed = parse_date(end)
            .map(|d| format_date(d + Duration::days(1)))
            .unwrap_or(sd.clone());
        (json!({ "date": sd }), json!({ "date": ed }))
    } else {
        let st = local_to_rfc3339(start).unwrap_or_default();
        let en = local_to_rfc3339(end)
            .filter(|x| x >= &st)
            .unwrap_or_else(|| {
                DateTime::parse_from_rfc3339(&st)
                    .map(|d| (d + Duration::hours(1)).to_rfc3339())
                    .unwrap_or(st.clone())
            });
        (json!({ "dateTime": st }), json!({ "dateTime": en }))
    };
    let remind = ev["remind_minutes"].as_i64();
    let mut reminders = match remind {
        Some(m) => {
            json!({ "useDefault": false, "overrides": [{ "method": "popup", "minutes": m }] })
        }
        None => json!({ "useDefault": true }),
    };
    if now.is_some() {
        for t in [&mut s, &mut e] {
            if all_day {
                t["dateTime"] = Value::Null;
                t["timeZone"] = Value::Null;
            } else {
                t["date"] = Value::Null;
            }
        }
        if remind.is_none() {
            reminders["overrides"] = json!([]);
        }
    }
    let mut body = json!({
        "summary": ev["title"], "description": ev["description"], "location": ev["location"],
        "start": s, "end": e,
    });
    if now.is_none_or(|g| remind_of(g) != remind) {
        body["reminders"] = reminders;
    }
    if now.is_some_and(|g| g["status"].as_str() == Some("cancelled")) {
        body["status"] = json!("confirmed");
    }
    body
}

/// The one reminder of a Google event that the app keeps: the minutes of the
/// first set on the event itself. None: the calendar's default, or none.
fn remind_of(g: &Value) -> Option<i64> {
    g["reminders"]["overrides"].as_array()?.first()?["minutes"].as_i64()
}

/// (start_at, end_at, all_day) in local format from a Google event.
/// The reverse of `to_google`: all-day end dates go back from exclusive to
/// inclusive, timed events are shifted to local time. None when the event has
/// no usable start (the `?` operator returns None early).
fn from_google(g: &Value) -> Option<(String, String, i64)> {
    if let Some(d) = g["start"]["date"].as_str() {
        let end = g["end"]["date"]
            .as_str()
            .and_then(|e| NaiveDate::parse_from_str(e, "%Y-%m-%d").ok())
            .map(|e| format_date(e - Duration::days(1)))
            .unwrap_or(d.to_string());
        return Some((d.to_string(), end, 1));
    }
    let conv = |s: &str| {
        DateTime::parse_from_rfc3339(s)
            .ok()
            .map(|d| d.with_timezone(&Local).format("%Y-%m-%dT%H:%M").to_string())
    };
    let s = conv(g["start"]["dateTime"].as_str()?)?;
    let e = g["end"]["dateTime"]
        .as_str()
        .and_then(conv)
        .unwrap_or(s.clone());
    Some((s, e, 0))
}

/// The Google event ids still to delete there (the JSON list under
/// `TOMBSTONES` in `meta`); empty when there is none (or it is unreadable).
/// Used by: `push_tombstone`, `drop_tombstones`, `sync`, merge.rs (both
/// sides' lists are united in a merge).
pub fn read_tombstones(conn: &Connection) -> Result<Vec<String>> {
    Ok(crate::db::meta_value(conn, TOMBSTONES)?
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default())
}

/// Stores the list of event ids still to delete on Google; an empty list
/// removes the key. Used by: `push_tombstone`, `drop_tombstones`, merge.rs.
pub fn write_tombstones(conn: &Connection, list: &[String]) -> Result<()> {
    if list.is_empty() {
        conn.execute("DELETE FROM meta WHERE key=?1", [TOMBSTONES])?;
    } else {
        crate::db::set_meta(conn, TOMBSTONES, &serde_json::to_string(list)?)?;
    }
    Ok(())
}

/// Adds one id to the list. Read and write happen on the caller's
/// connection, which must be in a transaction (`Db::write`), so two deletions
/// at the same moment can't both read the old list and lose one id.
fn push_tombstone(conn: &Connection, gcal_id: &str) -> Result<()> {
    let mut list = read_tombstones(conn)?;
    list.push(gcal_id.to_string());
    write_tombstones(conn, &list)
}

/// Removes the ids deleted on Google from the list, keeping any queued since
/// they were read (an event deleted while `sync` talked to Google). In the
/// caller's transaction, like `push_tombstone`.
fn drop_tombstones(conn: &Connection, done: &[String]) -> Result<()> {
    let mut list = read_tombstones(conn)?;
    list.retain(|id| !done.contains(id));
    write_tombstones(conn, &list)
}

/// Queues a Google event id for deletion on the next `sync`. Called by the
/// `event_delete` command (lib.rs) after the local row is gone.
pub fn add_tombstone(app: &AppHandle, gcal_id: &str) -> Result<()> {
    app.state::<AppState>()
        .db
        .write(|tx| push_tombstone(tx, gcal_id))
}

/// The rows Google does not have as they are: new or edited here.
const DIRTY: &str = "SELECT * FROM events WHERE gcal_id IS NULL OR gcal_updated IS NULL OR CAST(gcal_updated AS INTEGER) != updated_at";

/// When Google last changed the event (its `updated`), in ms; now if not given.
fn google_ms(g: &Value) -> i64 {
    g["updated"]
        .as_str()
        .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
        .map_or_else(now_ms, |d| d.timestamp_millis())
}

/// Records that Google has the event as `sent` (the row as read before the
/// request) and answered `res`. A row edited while the request ran keeps its
/// own `updated_at`, so it still counts as edited and goes up next time.
fn mark_pushed(conn: &Connection, sent: &Value, res: &Value) -> Result<()> {
    conn.execute(
        "UPDATE events SET gcal_id=?1, gcal_etag=?2, gcal_updated=CAST(?3 AS TEXT), updated_at=CASE WHEN updated_at IS ?4 THEN ?3 ELSE updated_at END WHERE id=?5",
        params![res["id"].as_str(), res["etag"].as_str(), google_ms(res), sent["updated_at"].as_i64(), sent["id"].as_i64()],
    )?;
    Ok(())
}

/// Counts returned to the UI after a sync.
#[derive(serde::Serialize, Default)]
pub struct SyncReport {
    pub pushed: usize,
    pub pulled: usize,
    pub deleted: usize,
}

/// Runs the three sync steps described in the module header. Any network
/// error stops the sync (`?` returns the error to the caller); what already
/// finished stays done and the rest is retried on the next run.
pub async fn sync(app: &AppHandle) -> Result<SyncReport> {
    let state = app.state::<AppState>();
    // Bound to the active profile: no switch while this runs (see profiles.rs).
    let _profile = crate::hold(&state, None)?;
    let mut rep = SyncReport::default();

    // 1. Deletions made locally.
    let tomb = state.db.with(|c| read_tombstones(c))?;
    for id in &tomb {
        google::calendar_delete(app, id).await?;
        rep.deleted += 1;
    }
    if !tomb.is_empty() {
        state.db.write(|tx| drop_tombstones(tx, &tomb))?;
    }

    // 2. Push new / locally edited events.
    let dirty = state.db.with(|c| query_json(c, DIRTY, &[]))?;
    for ev in dirty {
        let gid = ev["gcal_id"].as_str();
        let on_google = match gid {
            Some(g) => Some(google::calendar_get(app, g).await?),
            None => None,
        };
        let body = to_google(&ev, on_google.as_ref());
        let res = google::calendar_put(app, gid, &body).await?;
        state.db.write(|tx| mark_pushed(tx, &ev, &res))?;
        rep.pushed += 1;
    }

    // 3. Pull remote changes (3 months back, 12 months ahead). All applied in
    // one DB transaction.
    let now = Local::now();
    let items = google::calendar_list(
        app,
        &(now - Duration::days(90)).to_rfc3339(),
        &(now + Duration::days(365)).to_rfc3339(),
    )
    .await?;
    rep.pulled = state.db.write(|tx| apply_remote(tx, &items))?;
    state.device.update(|d| d.gcal_last_sync = Some(now_ms()))?;
    Ok(rep)
}

/// Step 3 of `sync`: stores what changed on Google. Returns how many rows changed.
fn apply_remote(tx: &Connection, items: &[Value]) -> Result<usize> {
    let mut changed = 0;
    for g in items {
        let Some(gid) = g["id"].as_str() else {
            continue;
        };
        let local: Option<(i64, Option<String>, Option<i64>, Option<String>)> = tx
            .query_row(
                "SELECT id, gcal_etag, updated_at, gcal_updated FROM events WHERE gcal_id=?1",
                [gid],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .optional()?;
        if g["status"].as_str() == Some("cancelled") {
            if let Some((id, ..)) = local {
                tx.execute("DELETE FROM events WHERE id=?1", [id])?;
                changed += 1;
            }
            continue;
        }
        let Some((start, end, all_day)) = from_google(g) else {
            continue;
        };
        let remind = remind_of(g);
        let etag = g["etag"].as_str();
        let ts = google_ms(g);
        match local {
            Some((id, letag, updated, synced)) => {
                // Overwrite only if the row has no unsynced local edits
                // and Google's version actually changed.
                let synced = synced.and_then(|s| s.parse::<i64>().ok());
                let locally_clean = synced.is_some() && synced == updated;
                if locally_clean && letag.as_deref() != etag {
                    tx.execute(
                        "UPDATE events SET title=?1, description=?2, location=?3, start_at=?4, end_at=?5, all_day=?6, remind_minutes=?7, gcal_etag=?8, updated_at=?9, gcal_updated=CAST(?9 AS TEXT) WHERE id=?10",
                        params![g["summary"].as_str().unwrap_or(""), g["description"].as_str(), g["location"].as_str(), start, end, all_day, remind, etag, ts, id],
                    )?;
                    changed += 1;
                }
            }
            None => {
                tx.execute(
                    "INSERT INTO events(id, title, description, location, start_at, end_at, all_day, remind_minutes, gcal_id, gcal_etag, created_at, updated_at, gcal_updated) VALUES(?11,?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?10,CAST(?10 AS TEXT))",
                    params![g["summary"].as_str().unwrap_or("(제목 없음)"), g["description"].as_str(), g["location"].as_str(), start, end, all_day, remind, gid, etag, ts, crate::db::new_id()],
                )?;
                changed += 1;
            }
        }
    }
    Ok(changed)
}

/// The text under a daily reminder (the title is the item).
/// The Android one is in src/features/daily/reminders.ts.
#[cfg_attr(not(desktop), allow(dead_code))]
const DAILY_BODY: &str = "오늘 꼭 해야 하는 일입니다. 아직 기록하지 않았어요.";

/// Daily-item reminders due at `now` (their time passed less than 5 minutes
/// ago), as (key for `fired`, notification title). An item reminds when it
/// has times in its app_settings row "daily.remind:<id>" ("HH:MM,..."; see
/// src/features/daily/reminders.ts), a rule plans it today (`rule_hits`), it
/// is not hidden, and nothing is logged for it today.
/// Used by: `spawn_reminder_loop` (desktop; Android hands them to the OS from TS).
#[cfg_attr(not(desktop), allow(dead_code))]
pub fn daily_reminders_due(conn: &Connection, now: NaiveDateTime) -> Result<Vec<(String, String)>> {
    let today = now.date();
    let items = query_json(
        conn,
        "SELECT s.value AS times, p.id, p.label, p.emoji FROM app_settings s JOIN daily_presets p ON s.key = 'daily.remind:' || p.id
         WHERE p.archived = 0 AND NOT EXISTS (SELECT 1 FROM daily_logs l WHERE l.date = ?1 AND l.preset_id = p.id)",
        &[format_date(today).into()],
    )?;
    let rules = query_json(
        conn,
        "SELECT preset_id, rule_type, value FROM daily_rules",
        &[],
    )?;
    let mut due = Vec::new();
    for it in items {
        let id = it["id"].as_i64().unwrap_or(0);
        let planned = rules.iter().any(|r| {
            r["preset_id"].as_i64() == Some(id)
                && rule_hits(
                    r["rule_type"].as_str().unwrap_or(""),
                    r["value"].as_str().unwrap_or(""),
                    today,
                )
        });
        if !planned {
            continue;
        }
        let label = it["label"].as_str().unwrap_or("일일 관리");
        let title = match it["emoji"].as_str() {
            Some(e) if !e.is_empty() => format!("{e} {label}"),
            _ => label.to_string(),
        };
        for t in it["times"].as_str().unwrap_or("").split(',') {
            let Ok(time) = NaiveTime::parse_from_str(t.trim(), "%H:%M") else {
                continue;
            };
            let fire = today.and_time(time);
            if fire <= now && now - fire < Duration::minutes(5) {
                due.push((format!("daily:{id}@{fire}"), title.clone()));
            }
        }
    }
    Ok(due)
}

/// Desktop only: fires reminder notifications while the app is running.
/// A background task (started once from lib.rs at startup) wakes every 30 s,
/// reads events with a reminder, and shows a notification once the reminder
/// time has passed by less than 5 minutes. All-day events count as starting at
/// 09:00. Daily items remind the same way (`daily_reminders_due`). `fired`
/// remembers "id@time" keys so each reminder shows only once per app run.
#[cfg(desktop)]
pub fn spawn_reminder_loop(app: AppHandle) {
    use std::collections::HashSet;
    use tauri_plugin_notification::NotificationExt;
    tauri::async_runtime::spawn(async move {
        let mut fired: HashSet<String> = HashSet::new();
        loop {
            tokio::time::sleep(std::time::Duration::from_secs(30)).await;
            let state = app.state::<AppState>();
            let now = Local::now().naive_local();
            let lo = (now - Duration::days(1))
                .format("%Y-%m-%dT%H:%M")
                .to_string();
            let hi = (now + Duration::days(8))
                .format("%Y-%m-%dT%H:%M")
                .to_string();
            let Ok(evs) = state.db.with(|c| {
                query_json(c, "SELECT id, title, start_at, all_day, remind_minutes, location FROM events WHERE remind_minutes IS NOT NULL AND start_at >= ?1 AND start_at <= ?2", &[lo.into(), hi.into()])
            }) else {
                continue;
            };
            for ev in evs {
                let start_s = ev["start_at"].as_str().unwrap_or("");
                let start = if ev["all_day"].as_i64() == Some(1) {
                    parse_date(start_s).and_then(|d| d.and_hms_opt(9, 0, 0))
                } else {
                    NaiveDateTime::parse_from_str(start_s, "%Y-%m-%dT%H:%M").ok()
                };
                let Some(start) = start else { continue };
                let fire = start - Duration::minutes(ev["remind_minutes"].as_i64().unwrap_or(0));
                let key = format!("{}@{}", ev["id"], fire);
                if fire <= now && now - fire < Duration::minutes(5) && fired.insert(key) {
                    let body = format!(
                        "{} {}",
                        start.format("%m/%d %H:%M"),
                        ev["location"].as_str().unwrap_or("")
                    );
                    let _ = app
                        .notification()
                        .builder()
                        .title(ev["title"].as_str().unwrap_or("일정"))
                        .body(body.trim())
                        .show();
                }
            }
            if let Ok(due) = state.db.with(|c| daily_reminders_due(c, now)) {
                for (key, title) in due {
                    if fired.insert(key) {
                        let _ = app
                            .notification()
                            .builder()
                            .title(&title)
                            .body(DAILY_BODY)
                            .show();
                    }
                }
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::{test_dir, Db};

    /// A daily reminder fires in the 5 minutes after its time, only on a day
    /// the rule plans, and not once the item is logged that day or hidden.
    #[test]
    fn daily_reminders_follow_rule_time_and_log() {
        let db = Db::open(test_dir("cal", "daily-remind").join("live.db")).unwrap();
        db.write(|tx| {
            tx.execute_batch(
                "INSERT INTO daily_presets(id,label,kind,sort,archived,emoji) VALUES (9001,'영양제','check',0,0,'💊'),(9002,'숨김','check',1,1,NULL),(9003,'알림없음','check',2,0,NULL);
                 INSERT INTO daily_rules(preset_id,rule_type,value) VALUES (9001,'weekday','1,3'),(9002,'daily',''),(9003,'daily','');
                 INSERT INTO app_settings(key,value) VALUES ('daily.remind:9001','09:00, 21:30,bad'),('daily.remind:9002','09:00'),('daily.remind:9003','');",
            )?;
            Ok(())
        })
        .unwrap();
        let at = |s: &str| NaiveDateTime::parse_from_str(s, "%Y-%m-%dT%H:%M").unwrap();
        let due = |s: &str| db.with(|c| daily_reminders_due(c, at(s))).unwrap();
        // 2026-12-14 is a Monday (weekday 1).
        assert_eq!(
            due("2026-12-14T09:03"),
            vec![(
                "daily:9001@2026-12-14 09:00:00".to_string(),
                "💊 영양제".to_string()
            )]
        );
        assert!(due("2026-12-14T08:59").is_empty(), "not before its time");
        assert!(due("2026-12-14T09:05").is_empty(), "not 5 minutes after");
        assert_eq!(due("2026-12-14T21:30").len(), 1, "second time of the day");
        assert!(due("2026-12-15T09:01").is_empty(), "Tuesday is not planned");
        db.write(|tx| {
            tx.execute(
                "INSERT INTO daily_logs(date,preset_id,done) VALUES ('2026-12-14',9001,1)",
                [],
            )?;
            Ok(())
        })
        .unwrap();
        assert!(due("2026-12-14T21:31").is_empty(), "already logged today");
        assert_eq!(due("2026-12-16T09:00").len(), 1, "Wednesday again");
    }

    /// A new event is sent whole; a change names only what the app knows, and
    /// clears the keys of the other shape (all-day <-> timed), which a PATCH
    /// would leave beside the new ones.
    #[test]
    fn a_change_sends_only_what_the_app_knows() {
        let timed = json!({"title": "회의", "start_at": "2026-12-01T10:00", "end_at": "2026-12-01T11:00", "all_day": 0, "remind_minutes": 10});
        let all_day = json!({"title": "여행", "start_at": "2026-12-01", "end_at": "2026-12-02", "all_day": 1, "remind_minutes": null});
        let popup = json!({"useDefault": false, "overrides": [{"method": "popup", "minutes": 10}]});

        let new = to_google(&timed, None);
        assert_eq!(new["start"].as_object().unwrap().len(), 1);
        assert!(new["start"]["dateTime"].is_string());
        assert_eq!(new["reminders"], popup);
        assert!(new.get("status").is_none());
        let new = to_google(&all_day, None);
        assert_eq!(new["start"], json!({"date": "2026-12-01"}));
        assert_eq!(new["end"], json!({"date": "2026-12-03"}));
        assert_eq!(new["reminders"], json!({"useDefault": true}));

        let there = json!({"status": "confirmed", "reminders": {"useDefault": false, "overrides": [
            {"method": "email", "minutes": 30}, {"method": "popup", "minutes": 5}]}});
        let change = to_google(&timed, Some(&there));
        assert_eq!(change["start"]["date"], Value::Null);
        assert!(change["start"].as_object().unwrap().contains_key("date"));
        assert!(change["start"]["dateTime"].is_string());
        assert_eq!(change["reminders"], popup);
        assert!(change.get("status").is_none());
        let change = to_google(&all_day, Some(&there));
        assert_eq!(
            change["end"],
            json!({"date": "2026-12-03", "dateTime": null, "timeZone": null})
        );
        assert_eq!(
            change["reminders"],
            json!({"useDefault": true, "overrides": []})
        );
        // Shown here as "30분 전", which the user did not touch.
        let mut same = timed.clone();
        same["remind_minutes"] = json!(30);
        assert!(to_google(&same, Some(&there)).get("reminders").is_none());
        assert!(
            to_google(&all_day, Some(&json!({"reminders": {"useDefault": false}})))
                .get("reminders")
                .is_none()
        );
        // Deleted on Google, edited here: the edit wins.
        let change = to_google(&timed, Some(&json!({"id": "g", "status": "cancelled"})));
        assert_eq!(change["status"], "confirmed");
    }

    fn db(name: &str) -> Db {
        Db::open(test_dir("cal", name).join("live.db")).unwrap()
    }
    fn up(db: &Db, v: Value) -> Value {
        db.write(|tx| crate::db::upsert(tx, "events", v.as_object().unwrap()))
            .unwrap()
    }
    fn events(db: &Db) -> Vec<Value> {
        db.with(|c| query_json(c, "SELECT * FROM events ORDER BY id", &[]))
            .unwrap()
    }
    fn dirty(db: &Db) -> usize {
        db.with(|c| query_json(c, DIRTY, &[])).unwrap().len()
    }
    /// The event as Google lists it, changed there at second `at`.
    fn on_google(id: &str, title: &str, at: u32) -> Value {
        json!({"id": id, "etag": format!("e{at}"), "status": "confirmed", "summary": title,
            "updated": format!("2026-12-01T00:00:{at:02}.250Z"),
            "start": {"dateTime": "2026-12-05T10:00:00+09:00"}, "end": {"dateTime": "2026-12-05T11:00:00+09:00"}})
    }

    /// Sent and not touched meanwhile: in step with Google, under Google's own
    /// time. Edited while it was being sent: still to be sent.
    #[test]
    fn an_edit_made_during_the_push_is_sent_next_time() {
        let db = db("push");
        let sent = up(&db, json!({"title": "가", "start_at": "2026-12-05T10:00"}));
        let res = on_google("g1", "가", 1);
        db.write(|tx| mark_pushed(tx, &sent, &res)).unwrap();
        assert_eq!(dirty(&db), 0);
        assert_eq!(events(&db)[0]["updated_at"], json!(google_ms(&res)));

        let sent = up(&db, json!({"id": sent["id"], "title": "나"}));
        // The clock may not have moved since: the edit gets a later time by hand.
        db.write(|tx| Ok(tx.execute("UPDATE events SET title='다', updated_at=updated_at+5", [])?))
            .unwrap();
        db.write(|tx| mark_pushed(tx, &sent, &on_google("g1", "나", 2)))
            .unwrap();
        assert_eq!(dirty(&db), 1);
        // So Google's next version does not replace it either.
        db.write(|tx| apply_remote(tx, &[on_google("g1", "나", 3)]))
            .unwrap();
        assert_eq!(events(&db)[0]["title"], "다");

        // A row without a time (hand-made) is no longer dirty once sent.
        db.write(|tx| Ok(tx.execute("UPDATE events SET updated_at=NULL", [])?))
            .unwrap();
        let sent = events(&db).remove(0);
        db.write(|tx| mark_pushed(tx, &sent, &on_google("g1", "다", 4)))
            .unwrap();
        assert_eq!(dirty(&db), 0);
    }

    /// A pulled event carries Google's time of the change, new or updated.
    #[test]
    fn pulled_events_carry_googles_time() {
        let db = db("pull");
        for at in [1, 2] {
            let g = on_google("g1", "가", at);
            assert_eq!(db.write(|tx| apply_remote(tx, &[g.clone()])).unwrap(), 1);
            let ev = events(&db).remove(0);
            assert_eq!(ev["updated_at"], json!(google_ms(&g)));
            assert_eq!(ev["gcal_updated"], json!(google_ms(&g).to_string()));
            assert_eq!(ev["updated_at"].as_i64().unwrap() % 1000, 250);
        }
        assert_eq!(dirty(&db), 0);
    }

    /// Deletions queued at the same moment are all kept (each reads and writes
    /// the list in one transaction), and a sync removes only what it deleted.
    #[test]
    fn concurrent_deletions_keep_every_tombstone() {
        let db = std::sync::Arc::new(Db::open(test_dir("cal", "tomb").join("live.db")).unwrap());
        let threads: Vec<_> = (0..8)
            .map(|t| {
                let db = db.clone();
                std::thread::spawn(move || {
                    for i in 0..20 {
                        db.write(|tx| push_tombstone(tx, &format!("ev-{t}-{i}")))
                            .unwrap();
                    }
                })
            })
            .collect();
        for t in threads {
            t.join().unwrap();
        }
        let list = db.with(|c| read_tombstones(c)).unwrap();
        assert_eq!(list.len(), 160);
        // One queued while a sync talked to Google stays queued.
        db.write(|tx| push_tombstone(tx, "late")).unwrap();
        db.write(|tx| drop_tombstones(tx, &list)).unwrap();
        assert_eq!(
            db.with(|c| read_tombstones(c)).unwrap(),
            vec!["late".to_string()]
        );
        db.write(|tx| drop_tombstones(tx, &["late".to_string()]))
            .unwrap();
        assert!(
            db.meta_get(TOMBSTONES).unwrap().is_none(),
            "an empty list removes the key"
        );
    }
}
