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
//!    in `meta` by `delete_event`, called from the `event_delete` command).
//! 2. Push rows that are new or edited locally.
//! 3. Pull Google's events in a window (90 days back, 365 ahead) and apply
//!    the ones changed there, unless the local row has unsynced edits (the
//!    local edit wins and is pushed next time).
//!
//! Time formats: local rows store "YYYY-MM-DDTHH:MM" in local time (or
//! "YYYY-MM-DD" for all-day); Google uses RFC 3339 with an offset.
//!
//! The REST calls live in google.rs (`calendar_get/put/list/delete`).

use chrono::{
    DateTime, Duration, Local, LocalResult, NaiveDate, NaiveDateTime, NaiveTime, TimeZone,
};
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};
use tauri::{AppHandle, Manager};

use crate::chat::rich_plain;
use crate::db::{now_ms, query_json};
use crate::error::{Error, Result};
use crate::google;
#[cfg(desktop)]
use crate::queries::subscription_reminders;
use crate::queries::{format_date, parse_date, rule_hits};
use crate::AppState;

/// Held while a sync runs: a second one would create the same new events again.
static SYNCING: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// `meta` key holding a JSON array of Google event ids still to delete there.
const TOMBSTONES: &str = "gcal_tombstones";

/// "2024-05-01T09:30" (or with a space) in local time. None if unparsable.
fn local_time(s: &str) -> Option<DateTime<Local>> {
    let ndt = NaiveDateTime::parse_from_str(s, "%Y-%m-%dT%H:%M")
        .or_else(|_| NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M"))
        .ok()?;
    at_switch(ndt, |t| Local.from_local_datetime(&t))
}

/// `t` in a time zone (`in_zone` looks it up), also at a daylight-saving
/// switch: the first of a doubled hour, and an hour later when `t` is skipped.
fn at_switch<Tz: TimeZone>(
    t: NaiveDateTime,
    in_zone: impl Fn(NaiveDateTime) -> LocalResult<DateTime<Tz>>,
) -> Option<DateTime<Tz>> {
    in_zone(t)
        .earliest()
        .or_else(|| in_zone(t + Duration::hours(1)).earliest())
}

/// Converts a local `events` row (as JSON) to a Google Calendar event body.
/// A missing end falls back to the start; a timed event whose end is before
/// its start gets a one-hour duration. `remind_minutes` becomes a single popup
/// reminder; none means "use the calendar's default reminders". The description
/// goes as readable text, not as the editor's blocks.
///
/// `now` is the event as Google has it, for changing one that is there already
/// (a PATCH, which merges `start`, `end` and `reminders` key by key): the keys
/// of the other shape are then cleared, or Google refuses the event for having
/// both. Reminders the app would show as they are stay out of the body, so an
/// event's further reminders are kept. One deleted there comes back, as the
/// local edit wins.
///
/// None when the row has no start that can be read.
fn to_google(ev: &Value, now: Option<&Value>) -> Option<Value> {
    let all_day = ev["all_day"].as_i64() == Some(1);
    let start = ev["start_at"].as_str().unwrap_or("");
    let end = ev["end_at"]
        .as_str()
        .filter(|s| !s.is_empty())
        .unwrap_or(start);
    let (mut s, mut e) = if all_day {
        let sd = format_date(parse_date(start)?);
        // Google's all-day end date is exclusive; ours is inclusive.
        let ed = parse_date(end)
            .map(|d| format_date(d + Duration::days(1)))
            .unwrap_or(sd.clone());
        (json!({ "date": sd }), json!({ "date": ed }))
    } else {
        let st = local_time(start)?;
        let en = local_time(end)
            .filter(|x| *x >= st)
            .unwrap_or(st + Duration::hours(1));
        (
            json!({ "dateTime": st.to_rfc3339() }),
            json!({ "dateTime": en.to_rfc3339() }),
        )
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
        "summary": ev["title"], "description": ev["description"].as_str().map(rich_plain),
        "location": ev["location"], "start": s, "end": e,
    });
    if now.is_none_or(|g| remind_of(g) != remind) {
        body["reminders"] = reminders;
    }
    if now.is_some_and(|g| g["status"].as_str() == Some("cancelled")) {
        body["status"] = json!("confirmed");
    }
    Some(body)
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

/// Deletes an event and, if it is linked to Google, queues it for deletion
/// there on the next `sync`. In the caller's transaction, so neither happens
/// without the other. Used by: the `event_delete` command (lib.rs).
pub fn delete_event(conn: &Connection, id: i64) -> Result<()> {
    let ev = crate::db::get(conn, "events", id)?;
    crate::db::delete(conn, "events", id)?;
    if let Some(gid) = ev.as_ref().and_then(|e| e["gcal_id"].as_str()) {
        push_tombstone(conn, gid)?;
    }
    Ok(())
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
/// A new event deleted here meanwhile is queued for deletion there. One that
/// was linked already is not: `delete_event` queued it, unless the row is gone
/// because an older copy of the DB was loaded, and then it must stay on Google.
fn mark_pushed(conn: &Connection, sent: &Value, res: &Value) -> Result<()> {
    let n = conn.execute(
        "UPDATE events SET gcal_id=?1, gcal_etag=?2, gcal_updated=CAST(?3 AS TEXT), updated_at=CASE WHEN updated_at IS ?4 THEN ?3 ELSE updated_at END WHERE id=?5",
        params![res["id"].as_str(), res["etag"].as_str(), google_ms(res), sent["updated_at"].as_i64(), sent["id"].as_i64()],
    )?;
    if let (0, None, Some(gid)) = (n, sent["gcal_id"].as_str(), res["id"].as_str()) {
        push_tombstone(conn, gid)?;
    }
    Ok(())
}

/// Whether Google refused this one event for good (a birthday, an event of
/// another account, a text too long, ...). Everything else - the login, too
/// many requests, the network - concerns the whole sync.
fn refused(e: &Error) -> bool {
    let Error::Google { status, body } = e else {
        return false;
    };
    if status.as_u16() == 403 {
        let m: String = body.split_whitespace().collect();
        return [
            "forbiddenForNonOrganizer",
            "eventTypeRestriction",
            "\"reason\":\"forbidden\"",
        ]
        .iter()
        .any(|r| m.contains(r));
    }
    matches!(status.as_u16(), 400 | 404 | 410)
}

/// What an event is called in a message.
fn name_of(title: &Value) -> String {
    let t = title.as_str().map_or("", str::trim);
    if t.is_empty() { "(제목 없음)" } else { t }.to_string()
}

/// Counts returned to the UI after a sync, and the names of the events
/// Google refused.
#[derive(serde::Serialize, Default)]
pub struct SyncReport {
    pub pushed: usize,
    pub pulled: usize,
    pub deleted: usize,
    pub failed: Vec<String>,
}

/// Runs the three sync steps described in the module header. An event Google
/// refuses is named in the report and the others go on; any other error stops
/// the sync (`?` returns the error to the caller). What already finished stays
/// done and the rest is retried on the next run.
pub async fn sync(app: &AppHandle) -> Result<SyncReport> {
    let state = app.state::<AppState>();
    // Bound to the active profile: no switch while this runs (see profiles.rs).
    let _profile = crate::hold(&state, None)?;
    let _one = SYNCING
        .try_lock()
        .map_err(|_| Error::msg("이미 구글 캘린더와 동기화하는 중입니다"))?;
    let mut rep = SyncReport::default();

    // 1. Deletions made locally.
    let tomb = state.db.with(|c| read_tombstones(c))?;
    if !tomb.is_empty() {
        // A login that no longer works fails here: its own "400" is not about an event.
        google::access_token(app).await?;
    }
    let mut done = Vec::new();
    let mut kept_there = Vec::new();
    let mut stopped = None;
    for id in tomb {
        match google::calendar_delete(app, &id).await {
            Ok(()) => rep.deleted += 1,
            // Asking again would be refused again: the pull below shows it once more.
            Err(e) if refused(&e) => kept_there.push(id.clone()),
            Err(e) => {
                stopped = Some(e);
                break;
            }
        }
        done.push(id);
    }
    if !done.is_empty() {
        state.db.write(|tx| drop_tombstones(tx, &done))?;
    }
    if let Some(e) = stopped {
        return Err(e);
    }

    // 2. Push new / locally edited events.
    let dirty = state.db.with(|c| query_json(c, DIRTY, &[]))?;
    for ev in dirty {
        let res = match push(app, &ev).await {
            Ok(Some(res)) => res,
            // The row stays as it is: edited, and not on Google.
            Ok(None) => {
                rep.failed.push(name_of(&ev["title"]));
                continue;
            }
            Err(e) if refused(&e) => {
                rep.failed.push(name_of(&ev["title"]));
                continue;
            }
            Err(e) => return Err(e),
        };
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
    for id in kept_there {
        let there = items.iter().find(|g| g["id"].as_str() == Some(&id));
        rep.failed
            .push(name_of(there.map_or(&Value::Null, |g| &g["summary"])));
    }
    state.device.update(|d| d.gcal_last_sync = Some(now_ms()))?;
    Ok(rep)
}

/// Sends one row to Google and returns its answer; None if the row has no
/// start that can be sent.
async fn push(app: &AppHandle, ev: &Value) -> Result<Option<Value>> {
    let gid = ev["gcal_id"].as_str();
    let on_google = match gid {
        Some(g) => Some(google::calendar_get(app, g).await?),
        None => None,
    };
    match to_google(ev, on_google.as_ref()) {
        Some(body) => Ok(Some(google::calendar_put(app, gid, &body).await?)),
        None => Ok(None),
    }
}

/// Step 3 of `sync`: stores what changed on Google. Returns how many rows changed.
fn apply_remote(tx: &Connection, items: &[Value]) -> Result<usize> {
    // Deleted here since step 1: the list from Google still has them.
    let gone = read_tombstones(tx)?;
    let mut changed = 0;
    for g in items {
        let Some(gid) = g["id"].as_str() else {
            continue;
        };
        if gone.iter().any(|t| t == gid) {
            continue;
        }
        let local = tx
            .query_row(
                "SELECT id, gcal_etag, updated_at, gcal_updated, description FROM events WHERE gcal_id=?1",
                [gid],
                |r| {
                    Ok((
                        r.get::<_, i64>(0)?,
                        r.get::<_, Option<String>>(1)?,
                        r.get::<_, Option<i64>>(2)?,
                        r.get::<_, Option<String>>(3)?,
                        r.get::<_, Option<String>>(4)?,
                    ))
                },
            )
            .optional()?;
        // No unsynced local edits.
        let clean = local.as_ref().is_some_and(|(_, _, updated, synced, _)| {
            let synced = synced.as_ref().and_then(|s| s.parse::<i64>().ok());
            synced.is_some() && synced == *updated
        });
        if g["status"].as_str() == Some("cancelled") {
            // Edited here and not on Google yet (or refused there): the row
            // stays, with its text and files. The next push brings the event
            // back there, or names it as refused again.
            if let (Some((id, ..)), true) = (local, clean) {
                crate::db::delete(tx, "events", id)?;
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
            Some((id, letag, _, _, text)) => {
                // Overwrite only if the row has no unsynced local edits
                // and Google's version actually changed.
                if clean && letag.as_deref() != etag {
                    // Google has only the plain text: unless that changed there,
                    // the formatting and images here stay.
                    let theirs = g["description"].as_str();
                    let text = text
                        .filter(|t| rich_plain(t).trim() == theirs.unwrap_or("").trim())
                        .or_else(|| theirs.map(String::from));
                    tx.execute(
                        "UPDATE events SET title=?1, description=?2, location=?3, start_at=?4, end_at=?5, all_day=?6, remind_minutes=?7, gcal_etag=?8, updated_at=?9, gcal_updated=CAST(?9 AS TEXT) WHERE id=?10",
                        params![g["summary"].as_str().unwrap_or(""), text, g["location"].as_str(), start, end, all_day, remind, etag, ts, id],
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
/// What 정기 결제 takes tomorrow is told once a day, from its time on for the
/// rest of the day: the app may have been closed at that minute.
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
            let today = format_date(now.date());
            if state.device.get().subscriptions_reminded.as_ref() == Some(&today) {
                continue;
            }
            let Ok(due) = state.db.with(|c| subscription_reminders(c, now.date(), 1)) else {
                continue;
            };
            for r in due.iter().filter(|r| r.at <= now) {
                // `fired` too: a day that cannot be stored must not bring it
                // back every 30 s.
                if fired.insert(format!("subscriptions@{}|{}", r.at, r.body)) {
                    let _ = app
                        .notification()
                        .builder()
                        .title(&r.title)
                        .body(&r.body)
                        .show();
                }
                let _ = state
                    .device
                    .update(|d| d.subscriptions_reminded = Some(today.clone()));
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
        let to_google = |ev: &Value, now: Option<&Value>| super::to_google(ev, now).unwrap();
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

    /// Only a reply about the one event lets the sync go on with the others.
    #[test]
    fn only_a_refused_event_is_passed_over() {
        let e = |m: &str| {
            let (status, body) = m.split_once(": ").unwrap();
            Error::Google {
                status: status[..3].parse().unwrap(),
                body: body.into(),
            }
        };
        for m in [
            "400 Bad Request: {}",
            "404 Not Found: {}",
            "410 Gone: {}",
            r#"403 Forbidden: { "error": { "errors": [ { "domain": "calendar", "reason": "forbiddenForNonOrganizer" } ] } }"#,
            r#"403 Forbidden: { "error": { "errors": [ { "domain": "global", "reason": "forbidden" } ] } }"#,
        ] {
            assert!(refused(&e(m)), "{m}");
        }
        for m in [
            "401 Unauthorized: {}",
            "429 Too Many Requests: {}",
            "500 Internal Server Error: {}",
            r#"403 Forbidden: { "error": { "errors": [ { "reason": "rateLimitExceeded" } ] } }"#,
            r#"403 Forbidden: { "error": { "errors": [ { "reason": "insufficientPermissions" } ] } }"#,
        ] {
            assert!(!refused(&e(m)), "{m}");
        }
        assert!(!refused(&Error::session("Google API 400")));
        assert!(!refused(&Error::msg("오프라인")));
    }

    /// A time the clock shows twice or never still gives a time to send; a
    /// start that is none gives nothing rather than an empty one.
    #[test]
    fn every_real_start_can_be_sent() {
        let zone = chrono::FixedOffset::east_opt(3600).unwrap();
        let summer = chrono::FixedOffset::east_opt(7200).unwrap();
        let t = |h: u32| {
            NaiveDate::from_ymd_opt(2026, 3, 29)
                .unwrap()
                .and_hms_opt(h, 30, 0)
                .unwrap()
        };
        // 02:30 is skipped, 04:30 comes twice.
        let look = |x: NaiveDateTime| {
            if x == t(2) {
                LocalResult::None
            } else if x == t(4) {
                LocalResult::Ambiguous(
                    summer.from_local_datetime(&x).unwrap(),
                    zone.from_local_datetime(&x).unwrap(),
                )
            } else {
                zone.from_local_datetime(&x)
            }
        };
        assert_eq!(at_switch(t(1), look).unwrap().naive_local(), t(1));
        assert_eq!(at_switch(t(2), look).unwrap().naive_local(), t(3));
        assert_eq!(*at_switch(t(4), look).unwrap().offset(), summer);

        for bad in [
            json!({"start_at": ""}),
            json!({"start_at": "언젠가"}),
            json!({"start_at": "0002", "all_day": 1}),
            json!({}),
        ] {
            assert!(to_google(&bad, None).is_none(), "{bad}");
        }
        // No end, or one before the start: an hour, or the same moment.
        let end = |e: &str| {
            let g = to_google(
                &json!({"start_at": "2026-12-01T10:00", "end_at": e, "all_day": 0}),
                None,
            )
            .unwrap();
            from_google(&g).unwrap().1
        };
        assert_eq!(end(""), "2026-12-01T10:00");
        assert_eq!(end("2026-12-01T09:00"), "2026-12-01T11:00");
        assert_eq!(end("2026-12-01T12:00"), "2026-12-01T12:00");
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
            assert_eq!(
                db.write(|tx| apply_remote(tx, std::slice::from_ref(&g)))
                    .unwrap(),
                1
            );
            let ev = events(&db).remove(0);
            assert_eq!(ev["updated_at"], json!(google_ms(&g)));
            assert_eq!(ev["gcal_updated"], json!(google_ms(&g).to_string()));
            assert_eq!(ev["updated_at"].as_i64().unwrap() % 1000, 250);
        }
        assert_eq!(dirty(&db), 0);
    }

    /// An event deleted while a sync runs does not come back with the list
    /// Google had already sent, and a new one is deleted there as well.
    #[test]
    fn an_event_deleted_during_a_sync_stays_deleted() {
        let db = db("gone");
        let queued = || db.with(|c| read_tombstones(c)).unwrap();
        let g = on_google("g1", "가", 1);
        db.write(|tx| apply_remote(tx, std::slice::from_ref(&g)))
            .unwrap();
        let id = events(&db)[0]["id"].as_i64().unwrap();
        db.write(|tx| delete_event(tx, id)).unwrap();
        assert_eq!(queued(), vec!["g1"]);
        db.write(|tx| apply_remote(tx, &[g])).unwrap();
        assert!(events(&db).is_empty());

        // Deleted while it was being created on Google.
        let sent = up(&db, json!({"title": "나", "start_at": "2026-12-05T10:00"}));
        db.write(|tx| delete_event(tx, sent["id"].as_i64().unwrap()))
            .unwrap();
        assert_eq!(queued(), vec!["g1"], "not on Google yet");
        let g = on_google("g2", "나", 2);
        db.write(|tx| mark_pushed(tx, &sent, &g)).unwrap();
        assert_eq!(queued(), vec!["g1", "g2"]);
        db.write(|tx| apply_remote(tx, &[g])).unwrap();
        assert!(events(&db).is_empty());

        // A linked row that is missing says nothing about the user's wish.
        let sent = json!({"id": 5, "gcal_id": "g3", "updated_at": 1});
        db.write(|tx| mark_pushed(tx, &sent, &on_google("g3", "다", 3)))
            .unwrap();
        assert_eq!(queued(), vec!["g1", "g2"]);
    }

    /// Google gets the description as text. A change made there to something
    /// else keeps the formatted one here; a new text there replaces it.
    #[test]
    fn a_formatted_description_survives_the_round_trip() {
        let db = db("text");
        let blocks = r#"[{"id":"a","type":"heading","props":{"level":2},"content":[{"type":"text","text":"회의실 3층","styles":{"bold":true}}],"children":[]},{"id":"b","type":"paragraph","content":[]}]"#;
        let sent = up(
            &db,
            json!({"title": "가", "start_at": "2026-12-05T10:00", "description": blocks}),
        );
        let text = to_google(&sent, None).unwrap()["description"].clone();
        assert_eq!(text, "회의실 3층");
        let mut g = on_google("g1", "가", 1);
        g["description"] = text.clone();
        db.write(|tx| mark_pushed(tx, &sent, &g)).unwrap();

        let mut g = on_google("g1", "다른 시간", 2);
        g["description"] = text;
        db.write(|tx| apply_remote(tx, &[g])).unwrap();
        assert_eq!(events(&db)[0]["title"], "다른 시간");
        assert_eq!(events(&db)[0]["description"], blocks);

        let mut g = on_google("g1", "가", 3);
        g["description"] = json!("4층으로 변경");
        db.write(|tx| apply_remote(tx, &[g])).unwrap();
        assert_eq!(events(&db)[0]["description"], "4층으로 변경");
        db.write(|tx| apply_remote(tx, &[on_google("g1", "가", 4)]))
            .unwrap();
        assert_eq!(events(&db)[0]["description"], Value::Null, "cleared there");

        // Text written without the editor goes as it is, none stays none.
        let plain = json!({"start_at": "2026-12-01", "all_day": 1, "description": "[메모] 1, 2"});
        assert_eq!(
            to_google(&plain, None).unwrap()["description"],
            "[메모] 1, 2"
        );
        let none = json!({"start_at": "2026-12-01", "all_day": 1});
        assert_eq!(to_google(&none, None).unwrap()["description"], Value::Null);
    }

    /// An event cancelled on Google goes with the files attached to it here.
    #[test]
    fn an_event_cancelled_on_google_takes_its_files_along() {
        let db = db("cancelled");
        db.write(|tx| apply_remote(tx, &[on_google("g1", "가", 1)]))
            .unwrap();
        let id = events(&db)[0]["id"].as_i64().unwrap();
        db.write(|tx| {
            tx.execute("INSERT INTO attachments(id, owner_table, owner_id, name, sha256) VALUES (1, 'events', ?1, 'x', 'x'), (2, 'memos', ?1, 'x', 'x')", [id])?;
            apply_remote(tx, &[json!({"id": "g1", "status": "cancelled"})])
        })
        .unwrap();
        assert!(events(&db).is_empty());
        let left = db
            .with(|c| query_json(c, "SELECT id FROM attachments", &[]))
            .unwrap();
        assert_eq!(left, vec![json!({"id": 2})]);
    }

    /// Text Google has not got (it refused the edit, or the edit came after the
    /// push) is nowhere else: cancelling the event there must not remove it.
    #[test]
    fn an_unsent_edit_survives_a_cancelled_event() {
        let db = db("cancelled-dirty");
        db.write(|tx| apply_remote(tx, &[on_google("g1", "가", 1)]))
            .unwrap();
        let id = events(&db)[0]["id"].as_i64().unwrap();
        up(&db, json!({"id": id, "description": "내 메모"}));
        let gone = json!({"id": "g1", "status": "cancelled"});
        let changed = db
            .write(|tx| apply_remote(tx, std::slice::from_ref(&gone)))
            .unwrap();
        assert_eq!(changed, 0);
        assert_eq!(events(&db)[0]["description"], "내 메모");
        assert_eq!(
            db.with(|c| query_json(c, DIRTY, &[])).unwrap().len(),
            1,
            "still to be sent"
        );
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
