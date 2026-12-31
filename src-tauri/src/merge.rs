//! Three-way merge of two Self Manager databases, git style.
//!
//! `base` is the last state both sides agreed on (saved at every successful
//! upload/download). For each row (by id) and each column:
//! - changed on one side only  -> take that side
//! - changed identically       -> take it
//! - changed differently       -> conflict, resolved by the side the user prefers
//!   (calendar events: by the later edit, without asking)
//!
//! Deletions are changes too (row in base, missing on one side).
//! Only the three final states are compared: what a side did in between (a
//! memo made and deleted again) leaves no trace and is no change.
//! Unique natural keys (one diary entry per date, ...) are checked afterwards;
//! two different rows claiming the same key also count as a conflict, unless
//! they hold the same content (both devices made the same row). Files attached
//! to a row given up that way move to the row kept in its place.
//! Screen preferences (app_settings "ui:*") never conflict: the later pick wins
//! (not user content stored there, such as the ledger list templates). Nor do
//! the rows every device starts with, as long as nobody edited them.
//! Calendar events take the later edit too ([`Settle::Later`]): `updated_at` is
//! Google's time of the change, or this app's for an edit not sent yet (rows
//! last fetched by 0.6.1 or older hold the time of the fetch instead).
//!
//! Flow of [`merge_files`] (called by sync.rs `reconcile_once` when both this
//! device and Drive changed since the last sync):
//! 1. Open the three copies (migrating them to the current schema) and load
//!    every table of `schema::TABLES` into memory, keyed by row id. Row ids are
//!    unique across devices (`db::new_id`), so the same id means the same row.
//! 2. Smooth over copies from older app versions (expense days, withdrawal
//!    days, timetable bookings) so what they can't hold never reads as an edit.
//! 3. [`merge_table`] decides each row, then `dedupe` enforces unique keys.
//!    Which events are in step with Google is worked out anew (`mark_synced`).
//!    Before that, an event each side fetched by itself becomes one row
//!    (`adopt_event_ids`), a description that only lost its formatting there gets
//!    it back (`keep_formatting`), and of two versions Google had one after the
//!    other the later one is taken as a whole (`align_versions`).
//! 4. If there are conflicts and the user has not picked a side yet, stop and
//!    report them (nothing written); sync.rs then asks the user.
//! 5. Otherwise write the result into `out` (a copy of `local`), repair it,
//!    and stamp it past both sides so sync sees it as the newest state.

use std::collections::{BTreeSet, HashMap};
use std::path::Path;

use rusqlite::types::Value;
use rusqlite::Connection;

use crate::calendar::{read_tombstones, write_tombstones};
use crate::chat::rich_plain;
use crate::db::{self, open_conn, touch};
use crate::error::Result;
use crate::schema::TABLES;

/// Which side wins a conflict, as the user chose it in the sync dialog
/// ("local" / "remote" in JSON). Used by: sync.rs, the `sync_now` command.
#[derive(Clone, Copy, PartialEq, Eq, Debug, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Prefer {
    Local,
    Remote,
}

/// What a merge did: rows in conflict, and rows taken from each side (a row
/// with non-conflicting edits on both sides counts for both).
#[derive(Debug, Default, serde::Serialize)]
pub struct Report {
    pub conflicts: usize,
    pub from_local: usize,
    pub from_remote: usize,
    /// false when conflicts exist and no preference was given (nothing written)
    pub applied: bool,
}

/// One row's values, in the order of `Table::cols`.
type Row = Vec<Value>;

/// A whole table in memory: column names, and rows by id (a HashMap is a dict).
struct Table {
    cols: Vec<String>,
    rows: HashMap<i64, Row>,
}

/// Reads all of `table`. With `cols`, rows are laid out in those columns (a
/// column the file lacks reads as NULL), so base, local and remote rows line
/// up index by index; without it, the file's own columns are used.
fn load(conn: &Connection, table: &str, cols: Option<&[String]>) -> Result<Table> {
    let mut stmt = conn.prepare(&format!("SELECT * FROM {table}"))?;
    let names: Vec<String> = stmt.column_names().map(String::from).collect();
    let cols: Vec<String> = cols.map(|c| c.to_vec()).unwrap_or_else(|| names.clone());
    let idx: Vec<Option<usize>> = cols
        .iter()
        .map(|c| names.iter().position(|n| n == c))
        .collect();
    let id_pos = names.iter().position(|n| n == "id").unwrap_or(0);
    let mut rows = HashMap::new();
    let mut q = stmt.query([])?;
    while let Some(r) = q.next()? {
        let id: i64 = r.get(id_pos)?;
        let row = idx
            .iter()
            .map(|i| {
                i.map(|i| r.get::<_, Value>(i))
                    .transpose()
                    .map(|v| v.unwrap_or(Value::Null))
            })
            .collect::<std::result::Result<Row, _>>()?;
        rows.insert(id, row);
    }
    Ok(Table { cols, rows })
}

/// Applies the expense day rules of [`db::normalize_expenses_all`] (days only,
/// no time) to loaded rows. Done to the base, local and remote copies alike
/// before comparing, so a repair one device made by itself is never an edit.
fn normalize_expense_rows(t: &mut Table) {
    let (Some(p), Some(w)) = (
        t.cols.iter().position(|c| c == "purchased_at"),
        t.cols.iter().position(|c| c == "paid_at"),
    ) else {
        return;
    };
    let day = |v: &Value| match v {
        Value::Text(s) if s.len() > 10 => Value::Text(s.chars().take(10).collect()),
        v => v.clone(),
    };
    for row in t.rows.values_mut() {
        row[p] = day(&row[p]);
        row[w] = day(&row[w]);
    }
}

/// For a remote copy from an app that can't hold the withdrawal day: its rows
/// take the local (or else base) withdrawal day, as if unchanged there - which
/// it was, that app can't edit it.
fn keep_paid_from(b: &Table, l: &Table, r: &mut Table) {
    let Some(w) = r.cols.iter().position(|c| c == "paid_at") else {
        return;
    };
    for (id, row) in r.rows.iter_mut() {
        row[w] = l
            .rows
            .get(id)
            .or_else(|| b.rows.get(id))
            .map(|x| x[w].clone())
            .unwrap_or(Value::Null);
    }
}

/// Natural unique keys per table (must match the UNIQUE constraints in schema.rs).
fn unique_keys(table: &str) -> &'static [&'static str] {
    match table {
        "diary_entries" => &["date"],
        "goal_notes" => &["goal_id", "period_type", "period_key"],
        "notif_apps" => &["package"],
        "events" => &["gcal_id"],
        "app_settings" => &["key"],
        _ => &[],
    }
}

/// How a row edited differently on both sides is settled.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Settle {
    /// The user picks a side.
    Ask,
    /// The later edit wins. Deleted on one side and edited on the other is still
    /// asked: a deleted row leaves no time to compare.
    Later,
    /// The later edit wins, and an edit wins over a delete.
    Quiet,
}

/// Returns the test for `table` with the columns `cols`. Used by: `merge_files`
/// (for `merge_table`, `dedupe`).
/// - Calendar events: the later edit, as the user wants it.
/// - Screen preferences, app_settings rows "ui:<key>" (src/lib/uiPrefs.ts): each
///   device writes those by itself as the user picks a view or a sort, so both
///   sides often hold a different pick; which one came last decides, never a
///   question to the user. Not the "ui:" rows in `CONTENT_PREFS`: they hold what
///   the user made, not a pick, and still conflict like any other row.
fn settle_rows(table: &str, cols: &[String]) -> impl Fn(&Row) -> Settle {
    let events = table == "events";
    let key = if table == "app_settings" {
        cols.iter().position(|c| c == "key")
    } else {
        None
    };
    move |row: &Row| match key.map(|k| &row[k]) {
        _ if events => Settle::Later,
        Some(Value::Text(s)) if s.starts_with("ui:") && !CONTENT_PREFS.contains(&s.as_str()) => {
            Settle::Quiet
        }
        _ => Settle::Ask,
    }
}

/// Whether two rows of a table agree in a column (its index).
///
/// In events (the only table with these columns), when it is (start, end, all
/// day) is one value: the start of one edit with the end of another is a time
/// nobody entered. And what only comes back from Google in another form
/// (calendar.rs) is no edit: an event without an end has its start as the end
/// there, and an empty text is none.
fn agreement(cols: &[String]) -> impl Fn(&Row, &Row, usize) -> bool {
    let pos = |name: &str| cols.iter().position(|c| c == name);
    let time = pos("start_at").zip(pos("end_at")).zip(pos("all_day"));
    move |x, y, i| {
        let Some(((start, end), all_day)) = time else {
            return x[i] == y[i];
        };
        if ![start, end, all_day].contains(&i) {
            return x[i] == y[i] || (empty(&x[i]) && empty(&y[i]));
        }
        let end_of = |row: &Row| if empty(&row[end]) { start } else { end };
        x[start] == y[start] && x[all_day] == y[all_day] && x[end_of(x)] == y[end_of(y)]
    }
}

/// No value, or an empty text.
fn empty(v: &Value) -> bool {
    match v {
        Value::Null => true,
        Value::Text(s) => s.is_empty(),
        _ => false,
    }
}

/// "ui:" settings that are user content rather than a screen pick: losing one
/// side's edit silently would lose work. `ui:ledger.templates` holds the
/// 가계부 > 리스트 templates (src/features/ledger/ledgerTemplates.ts).
const CONTENT_PREFS: &[&str] = &["ui:ledger.templates"];

/// Whether a row is one every device starts with (`schema::SEED_IDS`) that nobody
/// has edited since.
fn as_seeded(table: &str, cols: &[String]) -> impl Fn(&Row) -> bool {
    let pos = |name: &str| cols.iter().position(|c| c == name);
    let at = pos("id").zip(pos("updated_at"));
    let ids = crate::schema::SEED_IDS.iter().find(|(t, _)| *t == table);
    move |row| match (at, ids) {
        (Some((id, upd)), Some((_, ids))) => {
            as_ms(&row[upd]) == 0 && ids.contains(&as_ms(&row[id]))
        }
        _ => false,
    }
}

/// Without a base (`merge_files`), a row both sides have looks like one made on
/// each. An untouched default (`seeded`) says nothing against the other side's
/// row: it is taken as the base. Untouched on both and still different (the
/// defaults of an older app version): this device's is the base, so Drive's
/// stays as the other devices have it.
fn assumed_base(l: &Table, r: &Table, seeded: &dyn Fn(&Row) -> bool) -> HashMap<i64, Row> {
    l.rows
        .iter()
        .filter_map(|(id, a)| {
            let c = r.rows.get(id)?;
            let row = [a, c].into_iter().find(|x| seeded(x))?;
            Some((*id, row.clone()))
        })
        .collect()
}

/// Where rows of `schema::SEED` are used: (their table, by table, column). A
/// column with JSON holds the ids as values (see `ids_used`).
const SEED_USES: &[(&str, &str, &str)] = &[
    ("option_items", "expenses", "location_id"),
    ("option_items", "expenses", "item_id"),
    ("option_items", "expenses", "status_id"),
    ("option_items", "subscriptions", "location_id"),
    ("option_items", "subscriptions", "item_id"),
    ("option_items", "notif_apps", "location_id"),
    ("option_items", "notif_apps", "rule_json"),
    ("option_items", "goals", "status_id"),
    ("option_items", "goals", "category_id"),
    ("daily_presets", "daily_logs", "preset_id"),
    ("daily_presets", "daily_rules", "preset_id"),
    ("diary_templates", "diary_entries", "template_id"),
];

/// The ids in a column of `SEED_USES`.
fn ids_used(v: &Value) -> Vec<i64> {
    match v {
        Value::Integer(id) => vec![*id],
        Value::Text(s) => serde_json::from_str::<serde_json::Map<_, _>>(s)
            .map(|m| m.values().filter_map(|x| x.as_i64()).collect())
            .unwrap_or_default(),
        _ => Vec::new(),
    }
}

/// Without a base, an untouched default that one side lacks was deleted there:
/// it goes, unless a row of the other side uses it (one that both have alike is
/// from before it was deleted). Otherwise each new device would bring the
/// deleted defaults back.
fn drop_deleted_defaults(merged: &mut [(&str, Vec<String>, Vec<Merged>)]) {
    for (table, _) in crate::schema::SEED_IDS {
        // On this device, on Drive.
        let mut used = [BTreeSet::new(), BTreeSet::new()];
        for (_, by, col) in SEED_USES.iter().filter(|(t, _, _)| t == table) {
            for (_, cols, rows) in merged.iter().filter(|(n, _, _)| n == by) {
                let Some(i) = cols.iter().position(|c| c == col) else {
                    continue;
                };
                for m in rows.iter().filter(|m| !m.alike) {
                    for (side, on) in used.iter_mut().zip([m.in_local, m.in_remote]) {
                        if on {
                            side.extend(ids_used(&m.row[i]));
                        }
                    }
                }
            }
        }
        for (_, cols, rows) in merged.iter_mut().filter(|(n, _, _)| n == table) {
            let Some(i) = cols.iter().position(|c| c == "id") else {
                continue;
            };
            let seeded = as_seeded(table, cols);
            rows.retain(|m| {
                (m.in_local && m.in_remote)
                    || !seeded(&m.row)
                    || used[usize::from(m.in_remote)].contains(&as_ms(&m.row[i]))
            });
        }
    }
}

/// A merged row, with where it came from (`dedupe` uses that to keep the
/// preferred side's row).
struct Merged {
    row: Row,
    in_local: bool,
    in_remote: bool,
    /// Both sides have it with the same content.
    alike: bool,
}

/// An `updated_at` (or id) value as a number (0 when NULL or not an integer).
fn as_ms(v: &Value) -> i64 {
    match v {
        Value::Integer(i) => *i,
        _ => 0,
    }
}

/// Merges one table. Returns merged rows and the number of conflicting rows.
///
/// For every id found in any of the three copies (`None` = row absent there):
/// - local == remote: take it (newer `updated_at` if both exist);
/// - local == base: only remote changed it -> remote (also a remote delete);
/// - remote == base: only local changed it -> local;
/// - else both changed: column by column, the same rule; a column changed
///   differently on both sides is a conflict and takes the `prefer` side.
///   Deleted on one side and edited on the other is a whole-row conflict, but
///   not for an event that was only sent to Google there: it is deleted.
///
/// `updated_at` is never compared (only bookkeeping); the later one is kept.
/// Conflicts are always resolved here (by `prefer`); the caller decides
/// whether to write the result.
/// Rows `settle` does not ask about (see `Settle`) are no conflict: a column
/// changed differently on both sides takes the later `updated_at`'s (this
/// device's if they are equal).
fn merge_table(
    cols: &[String],
    b: &Table,
    l: &Table,
    r: &Table,
    prefer: Prefer,
    settle: &dyn Fn(&Row) -> Settle,
    rep: &mut Report,
) -> (Vec<Merged>, usize) {
    let upd = cols.iter().position(|c| c == "updated_at");
    let same = |x: &Row, y: &Row| {
        x.iter()
            .zip(y)
            .enumerate()
            .all(|(i, (a, b))| Some(i) == upd || a == b)
    };
    let eq = |x: Option<&Row>, y: Option<&Row>| match (x, y) {
        (None, None) => true,
        (Some(a), Some(b)) => same(a, b),
        _ => false,
    };
    let agree = agreement(cols);
    let link = |i: usize| matches!(cols[i].as_str(), "gcal_id" | "gcal_etag");
    let ids: BTreeSet<i64> = b
        .rows
        .keys()
        .chain(l.rows.keys())
        .chain(r.rows.keys())
        .copied()
        .collect();
    let mut out = Vec::new();
    let mut conflicts = 0;
    for id in ids {
        let (bo, lo, ro) = (b.rows.get(&id), l.rows.get(&id), r.rows.get(&id));
        let pick = |row: Option<&Row>| row.cloned();
        let merged: Option<Row> = if eq(lo, ro) {
            // Same content; keep the later updated_at.
            match (lo, ro, upd) {
                (Some(a), Some(c), Some(u)) if as_ms(&c[u]) > as_ms(&a[u]) => pick(ro),
                _ => pick(lo),
            }
        } else if eq(lo, bo) {
            rep.from_remote += 1;
            pick(ro)
        } else if eq(ro, bo) {
            rep.from_local += 1;
            pick(lo)
        } else {
            // An event only sent to Google since. (Sent again: it was kept after a
            // delete elsewhere, so this delete is asked about.)
            let unedited = |x: &Row| {
                bo.is_some_and(|b| {
                    let sent = |i| link(i) && b[i] == Value::Null;
                    (0..cols.len()).all(|i| Some(i) == upd || sent(i) || agree(b, x, i))
                })
            };
            match (lo, ro) {
                (Some(a), Some(c)) => {
                    // Column-level: only columns changed differently on both sides conflict.
                    let mut row = a.clone();
                    let mut conflicted = false;
                    let quiet = settle(a) != Settle::Ask && settle(c) != Settle::Ask;
                    let take_local = if quiet {
                        upd.is_none_or(|u| as_ms(&a[u]) >= as_ms(&c[u]))
                    } else {
                        prefer == Prefer::Local
                    };
                    for i in 0..cols.len() {
                        if Some(i) == upd {
                            row[i] = if as_ms(&c[i]) > as_ms(&a[i]) {
                                c[i].clone()
                            } else {
                                a[i].clone()
                            };
                            continue;
                        }
                        let as_base = |x: &Row| bo.is_some_and(|b| agree(b, x, i));
                        row[i] = if agree(a, c, i) {
                            a[i].clone()
                        } else if as_base(a) {
                            c[i].clone()
                        } else if as_base(c) {
                            a[i].clone()
                        } else {
                            conflicted = true;
                            if take_local {
                                a[i].clone()
                            } else {
                                c[i].clone()
                            }
                        };
                    }
                    if conflicted && !quiet {
                        conflicts += 1;
                    } else {
                        rep.from_local += 1;
                        rep.from_remote += 1;
                    }
                    Some(row)
                }
                (Some(a), None) if unedited(a) => {
                    rep.from_remote += 1;
                    None
                }
                (None, Some(c)) if unedited(c) => {
                    rep.from_local += 1;
                    None
                }
                // Deleted on one side, edited on the other: a preference keeps the edit.
                (Some(a), None) if settle(a) == Settle::Quiet => {
                    rep.from_local += 1;
                    pick(lo)
                }
                (None, Some(c)) if settle(c) == Settle::Quiet => {
                    rep.from_remote += 1;
                    pick(ro)
                }
                _ => {
                    conflicts += 1;
                    if prefer == Prefer::Local {
                        pick(lo)
                    } else {
                        pick(ro)
                    }
                }
            }
        };
        if let Some(row) = merged {
            out.push(Merged {
                row,
                in_local: lo.is_some(),
                in_remote: ro.is_some(),
                alike: lo.is_some() && eq(lo, ro),
            });
        }
    }
    (out, conflicts)
}

/// Keeps one row per natural key. Returns the number of key collisions.
/// Two devices can each create, say, the diary entry of the same date with
/// different ids; the merge would hold both and break the UNIQUE constraint.
/// Of each such group the row present on the preferred side (then the newest)
/// stays.
/// Not a conflict, though one row still stays:
/// - rows equal in everything but id and timestamps (both devices made the
///   same thing, e.g. saved the same setting): Drive's row stays, so the other
///   devices keep theirs;
/// - rows `settle` does not ask about: the newest stays.
///
/// Each dropped row's id is added to `moved` with the id of the row kept in
/// its place, so what pointed at it (attachments) can follow (`repoint`).
fn dedupe(
    table: &str,
    cols: &[String],
    rows: &mut Vec<Merged>,
    prefer: Prefer,
    settle: &dyn Fn(&Row) -> Settle,
    moved: &mut HashMap<i64, i64>,
) -> usize {
    let keys = unique_keys(table);
    if keys.is_empty() {
        return 0;
    }
    let id = cols.iter().position(|c| c == "id");
    let kidx: Vec<usize> = keys
        .iter()
        .filter_map(|k| cols.iter().position(|c| c == k))
        .collect();
    let upd = cols.iter().position(|c| c == "updated_at");
    let content: Vec<usize> = (0..cols.len())
        .filter(|&i| !matches!(cols[i].as_str(), "id" | "created_at" | "updated_at"))
        .collect();
    let mut groups: HashMap<Vec<String>, Vec<usize>> = HashMap::new();
    for (i, m) in rows.iter().enumerate() {
        let key: Vec<String> = kidx.iter().map(|&k| format!("{:?}", m.row[k])).collect();
        if kidx.iter().any(|&k| m.row[k] == Value::Null) {
            continue; // NULLs never collide (e.g. events without gcal_id)
        }
        groups.entry(key).or_default().push(i);
    }
    let mut drop = BTreeSet::new();
    let mut collisions = 0;
    for (_, idxs) in groups.into_iter().filter(|(_, v)| v.len() > 1) {
        let first = idxs.iter().find(|&&i| rows[i].in_remote);
        let first = &rows[*first.unwrap_or(&idxs[0])].row;
        let identical = idxs
            .iter()
            .all(|&i| content.iter().all(|&c| rows[i].row[c] == first[c]));
        let quiet = identical || idxs.iter().all(|&i| settle(&rows[i].row) != Settle::Ask);
        if !quiet {
            collisions += 1;
        }
        let side = |m: &Merged| match (identical, quiet) {
            (true, _) => m.in_remote,
            (false, true) => true,
            _ if prefer == Prefer::Local => m.in_local,
            _ => m.in_remote,
        };
        let keep = idxs.iter().copied().max_by_key(|&i| {
            (
                side(&rows[i]),
                upd.map(|u| as_ms(&rows[i].row[u])).unwrap_or(0),
            )
        });
        // Groups hold two or more rows, so there is always one to keep.
        let Some(keep) = keep else { continue };
        for i in idxs.into_iter().filter(|&i| i != keep) {
            if let Some(p) = id {
                if let (Value::Integer(from), Value::Integer(to)) =
                    (&rows[i].row[p], &rows[keep].row[p])
                {
                    moved.insert(*from, *to);
                }
            }
            drop.insert(i);
        }
    }
    for i in drop.into_iter().rev() {
        rows.remove(i);
    }
    collisions
}

/// Points attachments of rows given up (`dedupe`, `adopt_event_ids`) at the rows
/// kept in their place (`moved`: old id -> kept id, per owner table), so a file added
/// on one device to, say, that day's diary entry stays with that entry
/// instead of becoming invisible. Used by: `merge_files`.
fn repoint(cols: &[String], rows: &mut [Merged], moved: &HashMap<String, HashMap<i64, i64>>) {
    let (Some(t), Some(o)) = (
        cols.iter().position(|c| c == "owner_table"),
        cols.iter().position(|c| c == "owner_id"),
    ) else {
        return;
    };
    for m in rows {
        let Value::Text(table) = &m.row[t] else {
            continue;
        };
        let Some(map) = moved.get(table) else {
            continue;
        };
        if let Value::Integer(owner) = m.row[o] {
            if let Some(&to) = map.get(&owner) {
                m.row[o] = Value::Integer(to);
            }
        }
    }
}

/// Google Calendar holds a description as plain text (calendar.rs `to_google`),
/// and a device that fetches the event stores that text. Where the other side or
/// the base has the formatted text it was made from, the copy reads as that one:
/// it is no edit, and taking it would lose the tables, links and images.
/// The editor always stores blocks, so a plain text with the very same words
/// never comes from the user.
fn keep_formatting(b: &mut Table, l: &mut Table, r: &mut Table) {
    let pos = |name: &str| l.cols.iter().position(|c| c == name);
    let (Some(d), Some(e)) = (pos("description"), pos("gcal_etag")) else {
        return;
    };
    // A text put back by an earlier merge whose result is not uploaded yet: the
    // base still has the words only, and the row was not edited since (its time
    // is the base's), so the base reads as that text.
    if let Some(u) = pos("updated_at") {
        for (id, row) in &mut b.rows {
            let Value::Text(plain) = &row[d] else {
                continue;
            };
            let full = [&*l, &*r]
                .into_iter()
                .filter_map(|t| t.rows.get(id))
                .find(|x| x[u] == row[u] && is_plain_copy(plain, &x[d]))
                .map(|x| x[d].clone());
            if let Some(full) = full {
                row[d] = full;
            }
        }
    }
    let restored = |mine: &Table, other: &Table| -> Vec<(i64, Value)> {
        let mut out = Vec::new();
        for (id, row) in &mine.rows {
            let Value::Text(plain) = &row[d] else {
                continue;
            };
            let there = other.rows.get(id);
            // Three states of the event at Google: the text was changed on the
            // other side and then back to the base's, so it is an edit.
            let base = b
                .rows
                .get(id)
                .filter(|x| there.is_none_or(|o| o[e] == row[e] || o[e] == x[e] || row[e] == x[e]));
            let from = [there, base]
                .into_iter()
                .flatten()
                .find(|x| is_plain_copy(plain, &x[d]));
            if let Some(x) = from {
                out.push((*id, x[d].clone()));
            }
        }
        out
    };
    let (for_l, for_r) = (restored(l, r), restored(r, l));
    for (t, texts) in [(l, for_l), (r, for_r)] {
        for (id, text) in texts {
            if let Some(row) = t.rows.get_mut(&id) {
                row[d] = text;
            }
        }
    }
}

/// `plain` holds just the words of the formatted text `full`.
fn is_plain_copy(plain: &str, full: &Value) -> bool {
    let Value::Text(full) = full else {
        return false;
    };
    if full == plain {
        return false;
    }
    let text = rich_plain(full);
    text != *full && text.trim() == plain.trim()
}

/// `remote` has only the words of an event description that `local` (the live
/// DB) holds with its formatting: an app up to 0.6.1 stores what Google sends
/// back. Such a file is merged (`keep_formatting`), not taken as it is.
/// Used by: sync.rs.
pub fn lost_formatting(local: &Connection, remote: &Path) -> Result<bool> {
    let remote = db::open_read_only(remote)?;
    let mut there = remote.prepare(
        "SELECT description FROM events WHERE (id = ?1 OR gcal_id = ?2) AND description IS NOT NULL",
    )?;
    let mut here =
        local.prepare("SELECT id, gcal_id, description FROM events WHERE description LIKE '[%'")?;
    let mut rows = here.query([])?;
    while let Some(row) = rows.next()? {
        let (id, gid): (i64, Option<String>) = (row.get(0)?, row.get(1)?);
        let full: Value = row.get(2)?;
        let mut copies = there.query(rusqlite::params![id, gid])?;
        while let Some(copy) = copies.next()? {
            if is_plain_copy(&copy.get::<_, String>(0)?, &full) {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// A device that fetches an event before it has Drive's row of it gives it an id
/// of its own. Here it takes Drive's id, so that the two are merged as the one
/// event they are and the other devices keep their row.
/// Returns the ids given up with those taken instead (for `repoint`).
fn adopt_event_ids(b: &mut Table, l: &mut Table, r: &mut Table) -> HashMap<i64, i64> {
    let mut moved = take_event_ids(b, l, r);
    // What is left: Drive's copy is the one with two rows (see `take_event_ids`).
    moved.extend(take_event_ids(b, r, l));
    moved
}

/// Gives the events of `mine` the ids the same Google events have in `theirs`.
///
/// The id can be taken in `mine`, by the row both devices started from:
/// - not sent from here: the event was sent by the other device, and `mine`
///   fetched it as a second row. The two become one (`fold_unsent`).
/// - sent from here as well: Google has the event twice, and `mine` fetched the
///   other's copy as a second row. The two swap ids, so that the row both
///   started from is one Google event on both sides. So do they where both sides
///   have the two, each under the other's id.
///
/// A colour is only in this app: a row just fetched has none, which says nothing
/// against the other's.
fn take_event_ids(b: &mut Table, mine: &mut Table, theirs: &mut Table) -> HashMap<i64, i64> {
    let cols = b.cols.clone();
    let pos = |name: &str| cols.iter().position(|c| c == name);
    let (Some(i), Some(g), Some(made), Some(color)) =
        (pos("id"), pos("gcal_id"), pos("created_at"), pos("color"))
    else {
        return HashMap::new();
    };
    let gid = |row: &Row| match &row[g] {
        Value::Text(gid) => Some(gid.clone()),
        _ => None,
    };
    let there: HashMap<String, i64> = theirs
        .rows
        .iter()
        .filter_map(|(id, row)| Some((gid(row)?, *id)))
        .collect();
    let mut moved: HashMap<i64, i64> = mine
        .rows
        .iter()
        .filter_map(|(from, row)| {
            let to = *there.get(&gid(row)?)?;
            let swapped = |x: &Row| {
                *from < to && gid(x).is_some() && mine.rows.get(&to).and_then(gid) == gid(x)
            };
            let free = theirs.rows.get(from).is_none_or(swapped);
            free.then_some((*from, to))
        })
        .collect();
    let renamed = |mut row: Row, to: i64, theirs: &Table| {
        row[i] = Value::Integer(to);
        if let Some(x) = theirs.rows.get(&to) {
            row[made] = x[made].clone();
        }
        row
    };
    let based: BTreeSet<i64> = b.rows.keys().copied().collect();
    for (&from, &to) in &moved {
        let Some(mut row) = mine.rows.remove(&from) else {
            continue;
        };
        let mut second = None;
        match mine.rows.remove(&to) {
            Some(taken) if gid(&taken).is_none() => {
                row = fold_unsent(&cols, b.rows.get(&to), &taken, row);
            }
            Some(taken) => {
                let id = gid(&taken).and_then(|gid| there.get(&gid).copied());
                let id = id.filter(|id| !mine.rows.contains_key(id));
                second = Some((to, id.unwrap_or(from), taken));
            }
            None => {}
        }
        // The base's rows of the same two events go along, if they are not there
        // already. Google's second copy was made from the first, whose row is its
        // base too - unless the other side lacks it: a base would make it a
        // deleted one.
        if b.rows.get(&to).is_none_or(|x| gid(x) != gid(&row)) {
            let own = b.rows.remove(&from);
            if let (Some((_, id, taken)), Some(first)) = (&second, b.rows.get(&to).cloned()) {
                if gid(&first) == gid(taken) || theirs.rows.contains_key(id) {
                    b.rows
                        .entry(*id)
                        .or_insert_with(|| renamed(first, *id, theirs));
                }
            }
            if let Some(own) = own.filter(|_| second.is_some() || !based.contains(&to)) {
                b.rows.insert(to, renamed(own, to, theirs));
            }
        }
        for (from, to, mut row) in [Some((from, to, row)), second].into_iter().flatten() {
            if let Some(x) = theirs.rows.get_mut(&to) {
                if row[color] == Value::Null && !based.contains(&from) {
                    row[color] = x[color].clone();
                } else if x[color] == Value::Null && !based.contains(&to) {
                    x[color] = row[color].clone();
                }
            }
            mine.rows.insert(to, renamed(row, to, theirs));
        }
    }
    // Of a pair swapped, which side a file came from is not known: it stays.
    moved.retain(|from, _| !theirs.rows.contains_key(from));
    moved
}

/// One row out of two of the same event on one side: its copy from before the
/// event was sent (by another device), and the row fetched from Google. The
/// fetched one, with what was edited in the other since the base (`base`: that
/// copy's row there) or, without a base, the later one's values; and with the
/// colour and the formatting, which Google does not have.
fn fold_unsent(cols: &[String], base: Option<&Row>, unsent: &Row, fetched: Row) -> Row {
    let agree = agreement(cols);
    let time = |row: &Row| {
        let u = cols.iter().position(|c| c == "updated_at");
        u.map_or(0, |u| as_ms(&row[u]))
    };
    let later = time(unsent) > time(&fetched);
    let mut out = fetched.clone();
    let mut edited = false;
    for (i, col) in cols.iter().enumerate() {
        let take = match col.as_str() {
            "id" | "created_at" | "gcal_id" | "gcal_etag" | "gcal_updated" | "updated_at" => false,
            "color" if fetched[i] == Value::Null => true,
            "description" if matches!(&fetched[i], Value::Text(s) if is_plain_copy(s, &unsent[i])) => {
                true
            }
            _ => {
                let take = !agree(unsent, &fetched, i)
                    && match base {
                        Some(b) => !agree(b, unsent, i) && (later || agree(b, &fetched, i)),
                        None => later,
                    };
                edited |= take;
                take
            }
        };
        if take {
            out[i] = unsent[i].clone();
        }
    }
    if edited {
        for (i, col) in cols.iter().enumerate() {
            match col.as_str() {
                "gcal_updated" => out[i] = Value::Null,
                "updated_at" if later => out[i] = unsent[i].clone(),
                _ => {}
            }
        }
    }
    out
}

/// Whether Google has nothing of what two event rows differ by in a column (its
/// index): the colour, or a description with the same words (calendar.rs
/// `to_google` sends it as plain text).
fn hidden_from_google(cols: &[String]) -> impl Fn(&Row, &Row, usize) -> bool {
    let pos = |name: &str| cols.iter().position(|c| c == name);
    let (color, text) = (pos("color"), pos("description"));
    let words = |v: &Value| match v {
        Value::Text(s) => rich_plain(s).trim().to_string(),
        _ => String::new(),
    };
    move |x, y, i| {
        Some(i) == color || (Some(i) == text && (x[i] == y[i] || words(&x[i]) == words(&y[i])))
    }
}

/// Google's versions of an event (`gcal_etag`) say more than the times do. Given
/// the rows in step with Google on each side (`synced`: base, local, remote, see
/// `take_synced`):
/// - Both sides have the same version, one of them edited since: the other row
///   is what the edit was made on, so it is the base.
/// - Both sides are in step, at different versions: the later one is what Google
///   has now, so the other side reads as that version too, instead of a mix. Not
///   where one of them is still at the base's version: it has nothing new,
///   whatever its time says.
///
/// What Google does not get stays each side's own: the colour, and the
/// description if only its formatting, links or tables differ.
///
/// Without a base row, a colour or a Google id only one side has is not one the
/// other took away.
///
/// A row to be sent again although it is the one both started from was kept after
/// a delete (`settle_deleted`): the base is made to differ, or the delete, which
/// the other side may have fetched, would win unasked.
fn align_versions(b: &mut Table, l: &mut Table, r: &mut Table, synced: [&BTreeSet<i64>; 3]) {
    let pos = |name: &str| l.cols.iter().position(|c| c == name);
    let (Some(gid), Some(etag), Some(mark), Some(color), Some(u)) = (
        pos("gcal_id"),
        pos("gcal_etag"),
        pos("gcal_updated"),
        pos("color"),
        pos("updated_at"),
    ) else {
        return;
    };
    let hidden = hidden_from_google(&l.cols);
    let [in_b, in_l, in_r] = synced;
    for (id, old) in b.rows.iter_mut().filter(|(id, _)| in_b.contains(id)) {
        let again = |t: &Table, sent: &BTreeSet<i64>| {
            !sent.contains(id) && t.rows.get(id).is_some_and(|x| x[u] == old[u])
        };
        if again(l, in_l) || again(r, in_r) {
            old[mark] = Value::Integer(1);
        }
    }
    for (id, a) in &mut l.rows {
        let Some(c) = r.rows.get_mut(id) else {
            continue;
        };
        let linked = a[gid] != Value::Null && c[gid] != Value::Null;
        if !b.rows.contains_key(id) {
            let links: &[usize] = if linked { &[] } else { &[gid, etag] };
            for &i in links.iter().chain(&[color]) {
                if a[i] == Value::Null {
                    a[i] = c[i].clone();
                } else if c[i] == Value::Null {
                    c[i] = a[i].clone();
                }
            }
        }
        if !linked {
            continue;
        }
        let own: Vec<usize> = (0..a.len()).filter(|&i| hidden(a, c, i)).collect();
        let own = |i: usize| own.contains(&i);
        if a[etag] == c[etag] {
            let unedited = match (in_l.contains(id), in_r.contains(id)) {
                (true, false) => &*a,
                (false, true) => &*c,
                _ => continue,
            };
            let old = b.rows.get(id);
            let row = (0..unedited.len()).map(|i| match old {
                _ if !own(i) => unedited[i].clone(),
                Some(old) => old[i].clone(),
                None => Value::Null,
            });
            let row = row.collect();
            b.rows.insert(*id, row);
        } else if in_l.contains(id) && in_r.contains(id) {
            let old = b.rows.get(id).filter(|_| in_b.contains(id));
            if old.is_some_and(|x| x[etag] == a[etag] || x[etag] == c[etag]) {
                continue;
            }
            let (later, earlier) = if as_ms(&a[u]) >= as_ms(&c[u]) {
                (a, c)
            } else {
                (c, a)
            };
            for i in (0..later.len()).filter(|&i| i != u && !own(i)) {
                earlier[i] = later[i].clone();
            }
        }
    }
}

/// Takes the "in step with Google" mark (`gcal_updated`, see calendar.rs) off
/// loaded `events` rows and returns the ids of those that had it. The mark is a
/// time of its device, not content: compared like a column, the same event
/// fetched on two devices would be a conflict.
fn take_synced(t: &mut Table) -> BTreeSet<i64> {
    let mut synced = BTreeSet::new();
    let (Some(g), Some(u)) = (
        t.cols.iter().position(|c| c == "gcal_updated"),
        t.cols.iter().position(|c| c == "updated_at"),
    ) else {
        return synced;
    };
    for (id, row) in t.rows.iter_mut() {
        let mark = match &row[g] {
            Value::Text(s) => s.parse::<i64>().ok(),
            _ => None,
        };
        if mark.is_some_and(|m| row[u] == Value::Integer(m)) {
            synced.insert(*id);
        }
        row[g] = Value::Null;
    }
    synced
}

/// Puts the mark back on merged `events` rows that hold, as a whole, what a row
/// in step with Google held on one side (`sides`: each table and its
/// `take_synced`), and that row's time with it. Any other row - an edit, or a mix
/// of both sides - stays without, and so goes to Google with the next calendar
/// sync. So does one the other side has just the same without the mark: it is
/// to be sent again (`settle_deleted`).
fn mark_synced(cols: &[String], rows: &mut [Merged], sides: [(&Table, &BTreeSet<i64>); 2]) {
    let pos = |name: &str| cols.iter().position(|c| c == name);
    let (Some(i), Some(g), Some(u)) = (pos("id"), pos("gcal_updated"), pos("updated_at")) else {
        return;
    };
    let (agree, hidden) = (agreement(cols), hidden_from_google(cols));
    for m in rows {
        let id = as_ms(&m.row[i]);
        let same = sides.iter().filter_map(|(t, synced)| {
            let x = t.rows.get(&id)?;
            let whole =
                (0..cols.len()).all(|c| c == u || agree(x, &m.row, c) || hidden(x, &m.row, c));
            whole.then_some((as_ms(&x[u]), synced.contains(&id)))
        });
        let same: Vec<(i64, bool)> = same.collect();
        let at = same.iter().filter(|(_, s)| *s).map(|(at, _)| *at).max();
        let Some(at) = at.filter(|at| !same.contains(&(*at, false))) else {
            continue;
        };
        m.row[u] = Value::Integer(at);
        m.row[g] = Value::Text(at.to_string());
    }
}

/// What became of the events one side deleted and the other changed (edited, or
/// only sent) has to hold at Google too. One kept loses the mark, so that the
/// next calendar sync puts it back there if the delete has got there already.
/// Returns the Google ids of those kept, whose delete must not be sent any more,
/// and of those deleted, whose delete must be: the deleting side may have known
/// no Google id, or have sent it before the change. Not to be sent either: the
/// delete of a copy fetched beside a row that turns out to be the same event.
/// Used by: `merge_files`.
fn settle_deleted(
    b: &Table,
    sides: [&Table; 2],
    rows: &mut [Merged],
) -> (BTreeSet<String>, BTreeSet<String>) {
    let (mut kept, mut gone) = (BTreeSet::new(), BTreeSet::new());
    let pos = |name: &str| b.cols.iter().position(|c| c == name);
    let (Some(i), Some(g), Some(mark), Some(u)) = (
        pos("id"),
        pos("gcal_id"),
        pos("gcal_updated"),
        pos("updated_at"),
    ) else {
        return (kept, gone);
    };
    let mut left = BTreeSet::new();
    for m in rows {
        let id = as_ms(&m.row[i]);
        left.insert(id);
        let edited = m.in_local != m.in_remote && b.rows.contains_key(&id);
        if edited {
            m.row[mark] = Value::Null;
        }
        let unsent = |t: &&Table| t.rows.get(&id).is_some_and(|x| x[g] == Value::Null);
        if let Value::Text(gid) = &m.row[g] {
            if edited || sides.iter().any(unsent) {
                kept.insert(gid.clone());
            }
        }
    }
    // One both sides still have was not deleted, but joined with another (`dedupe`).
    let deleted = |id: &i64| !left.contains(id) && !sides.iter().all(|t| t.rows.contains_key(id));
    for (id, old) in b.rows.iter().filter(|(id, _)| deleted(id)) {
        for x in sides.iter().filter_map(|t| t.rows.get(id)) {
            let changed = (0..old.len()).any(|c| c != u && x[c] != old[c]);
            if let (true, Value::Text(gid)) = (changed, &x[g]) {
                gone.insert(gid.clone());
            }
        }
    }
    (kept, gone)
}

/// Files of the rows in `kept` (table, id), which one side deleted, with their
/// files, and the other edited: the row stays, so its files do too. `sides` are
/// the attachments of both; adds what the merge took out. Used by: `merge_files`.
fn keep_files(
    cols: &[String],
    rows: &mut Vec<Merged>,
    sides: [HashMap<i64, Row>; 2],
    kept: &BTreeSet<(String, i64)>,
) {
    let pos = |name: &str| cols.iter().position(|c| c == name);
    let (Some(i), Some(t), Some(o)) = (pos("id"), pos("owner_table"), pos("owner_id")) else {
        return;
    };
    let mut there: BTreeSet<i64> = rows.iter().map(|m| as_ms(&m.row[i])).collect();
    for (n, side) in sides.into_iter().enumerate() {
        for (id, row) in side {
            let Value::Text(table) = &row[t] else {
                continue;
            };
            if kept.contains(&(table.clone(), as_ms(&row[o]))) && there.insert(id) {
                rows.push(Merged {
                    row,
                    in_local: n == 0,
                    in_remote: n == 1,
                    alike: false,
                });
            }
        }
    }
}

/// Merges `local` and `remote` (given `base`) into `out`.
/// All inputs are throwaway copies; they are migrated to the current schema in place.
/// With conflicts and `prefer == None`, nothing is written and `applied == false`.
/// `base` is None when this device has never synced (no `base.db`): every row
/// then counts as added on its side, and differing rows are conflicts, except
/// for an untouched default (`assumed_base`) and what goes by time (`Settle`).
/// Used by: sync.rs (`reconcile_once`).
pub fn merge_files(
    base: Option<&Path>,
    local: &Path,
    remote: &Path,
    out: &Path,
    prefer: Option<Prefer>,
) -> Result<Report> {
    // Read before opening migrates it: an app that old uploads its DB without
    // the withdrawal day, so its empty ones say nothing.
    let remote_without_paid = db::schema_version(remote)? < crate::schema::EXPENSE_PAID_SINCE;
    // An app without the timetable writes back the bookings it got, together
    // with that file's `writer_lm`: they are Drive's bookings as of that stamp.
    // At or after our last sync (the base) they are a real later state and merge
    // as usual; older (or unknown), they say nothing new: read them as the base's.
    let remote_bookings_as_base = !db::writer_knows_bookings(remote)?
        && match base {
            None => false,
            Some(bp) => {
                let seen = db::meta_of(remote, "writer_lm")?.and_then(|v| db::parse_stamp(&v));
                let since = db::meta_of(bp, "last_modified")?.and_then(|v| db::parse_stamp(&v));
                !matches!((seen, since), (Some(s), Some(b)) if s >= b)
            }
        };
    // Opening migrates each copy, so all three have this version's tables.
    let lc = open_conn(local)?;
    let rc = open_conn(remote)?;
    // 0 when missing, invalid or unreadable.
    let remote_lm = db::read_stamp(&rc).unwrap_or(0);
    let bc = match base {
        Some(p) => Some(open_conn(p)?),
        None => None,
    };
    let mut rep = Report::default();
    let mut merged: Vec<(&str, Vec<String>, Vec<Merged>)> = Vec::new();
    let mut conflicts = 0;
    // Per table, rows given up -> the rows kept in their place.
    let mut moved: HashMap<String, HashMap<i64, i64>> = HashMap::new();
    // Google ids of the events one side deleted: see `settle_deleted`.
    let (mut kept, mut deleted) = (BTreeSet::new(), BTreeSet::new());
    // Rows (table, id) kept although one side deleted them, and both sides'
    // attachments: see `keep_files`.
    let mut edited = BTreeSet::new();
    let mut files = [HashMap::new(), HashMap::new()];
    // The side conflicts are resolved by. Without a choice, a result with
    // conflicts is not written (below) and one without doesn't depend on the
    // side, so Local is only a placeholder then.
    let side = prefer.unwrap_or(Prefer::Local);
    // Local's columns are the layout all three copies are read in.
    for t in TABLES {
        let mut l = load(&lc, t.name, None)?;
        let mut r = load(&rc, t.name, Some(&l.cols))?;
        let mut b = match &bc {
            Some(c) => load(c, t.name, Some(&l.cols))?,
            None => Table {
                cols: l.cols.clone(),
                rows: HashMap::new(),
            },
        };
        if t.name == "expenses" {
            for x in [&mut b, &mut l, &mut r] {
                normalize_expense_rows(x);
            }
            if remote_without_paid {
                keep_paid_from(&b, &l, &mut r);
            }
        }
        // Remote's bookings say nothing (see above): read them as unchanged.
        if t.name == "bookings" && remote_bookings_as_base {
            r = Table {
                cols: l.cols.clone(),
                rows: b.rows.clone(),
            };
        }
        let mut gone = HashMap::new();
        let synced = (t.name == "events").then(|| {
            gone = adopt_event_ids(&mut b, &mut l, &mut r);
            keep_formatting(&mut b, &mut l, &mut r);
            let sb = take_synced(&mut b);
            let (sl, sr) = (take_synced(&mut l), take_synced(&mut r));
            align_versions(&mut b, &mut l, &mut r, [&sb, &sl, &sr]);
            (sl, sr)
        });
        if bc.is_none() {
            b.rows
                .extend(assumed_base(&l, &r, &as_seeded(t.name, &l.cols)));
        }
        let settle = settle_rows(t.name, &l.cols);
        let (mut rows, c) = merge_table(&l.cols, &b, &l, &r, side, &settle, &mut rep);
        conflicts += c + dedupe(t.name, &l.cols, &mut rows, side, &settle, &mut gone);
        if !gone.is_empty() {
            moved.insert(t.name.to_string(), gone);
        }
        if let Some((sl, sr)) = &synced {
            mark_synced(&l.cols, &mut rows, [(&l, sl), (&r, sr)]);
            (kept, deleted) = settle_deleted(&b, [&l, &r], &mut rows);
        }
        if let Some(i) = l.cols.iter().position(|c| c == "id") {
            let ids = rows.iter().filter(|m| m.in_local != m.in_remote);
            let ids = ids.map(|m| as_ms(&m.row[i]));
            let ids = ids.filter(|id| b.rows.contains_key(id));
            edited.extend(ids.map(|id| (t.name.to_string(), id)));
        }
        if t.name == "attachments" {
            files = [l.rows, r.rows];
        }
        merged.push((t.name, l.cols, rows));
    }
    if bc.is_none() {
        drop_deleted_defaults(&mut merged);
    }
    // After all tables, whatever order they come in.
    if let Some((_, cols, rows)) = merged.iter_mut().find(|(n, _, _)| *n == "attachments") {
        keep_files(cols, rows, files, &edited);
        repoint(cols, rows, &moved);
    }
    rep.conflicts = conflicts;
    // The user has to choose a side first: report only (`applied` stays false).
    if conflicts > 0 && prefer.is_none() {
        return Ok(rep);
    }
    // Google Calendar event ids deleted but not yet on Google (calendar.rs):
    // both sides' lists are united, so a delete made on either device still
    // reaches Google. Not those one side has finished since the base. What was
    // decided in this merge (`settle_deleted`) comes last. A list that can't be
    // read counts as empty.
    let queued = |c: &Connection| -> BTreeSet<String> {
        let list = read_tombstones(c).unwrap_or_default();
        list.into_iter().collect()
    };
    let (sl, sr) = (queued(&lc), queued(&rc));
    let old = bc.as_ref().map(queued).unwrap_or_default();
    let mut stones: BTreeSet<String> = sl.union(&sr).cloned().collect();
    stones.retain(|g| !old.contains(g) || (sl.contains(g) && sr.contains(g)));
    stones.extend(deleted);
    stones.retain(|g| !kept.contains(g));
    // Close the input files (Rust closes a connection when it is dropped).
    drop((lc, rc, bc));

    // Write the result: start from a copy of local (its schema and `meta`),
    // then replace every table's rows with the merged rows, in one transaction.
    std::fs::copy(local, out)?;
    let mut oc = open_conn(out)?;
    let tx = oc.transaction()?;
    for (name, cols, rows) in &merged {
        tx.execute(&format!("DELETE FROM {name}"), [])?;
        let marks = vec!["?"; cols.len()].join(",");
        let mut ins = tx.prepare(&format!(
            "INSERT INTO {name} ({}) VALUES ({marks})",
            cols.join(",")
        ))?;
        for m in rows {
            ins.execute(rusqlite::params_from_iter(m.row.iter()))?;
        }
    }
    write_tombstones(&tx, &stones.into_iter().collect::<Vec<_>>())?;
    // Column-wise merging can combine edits that are each valid but not
    // together (one device turns a phase into a log, the other files an item
    // under it): restore the work tree rules on the merged result.
    db::normalize_work_all(&tx)?;
    // Rows from a device still on an app without the withdrawal day.
    db::normalize_expenses_all(&tx)?;
    touch(&tx)?;
    // The merged stamp must also pass the remote one: the remote stamp becomes
    // the sync point, and stamps only move forward from there.
    let floor = db::next_stamp(remote_lm, 0)
        .ok_or_else(|| crate::error::Error::msg("드라이브 백업의 저장 시각이 한계(9999년)에 도달해 합칠 수 없습니다. 정상적인 백업을 불러와 주세요."))?;
    tx.execute(
        "UPDATE meta SET value=CAST(?1 AS TEXT) WHERE key='last_modified' AND CAST(value AS INTEGER) < ?1",
        [floor],
    )?;
    db::mark_writer(&tx)?;
    tx.commit()?;
    // The result is used as a plain file (copied, uploaded): all of it must be in it.
    db::checkpoint_fully(&oc)?;
    rep.applied = true;
    Ok(rep)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::{self, test_dir, Db};
    use serde_json::json;

    fn up(db: &Db, table: &str, v: serde_json::Value) -> i64 {
        db.write(|tx| db::upsert(tx, table, v.as_object().unwrap()))
            .unwrap()["id"]
            .as_i64()
            .unwrap()
    }
    fn memos(p: &Path) -> Vec<(i64, String, String)> {
        let c = Connection::open(p).unwrap();
        let mut s = c
            .prepare("SELECT id, COALESCE(title,''), COALESCE(body,'') FROM memos ORDER BY id")
            .unwrap();
        s.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .unwrap()
            .map(|x| x.unwrap())
            .collect()
    }

    /// Merges the files b.db, l.db and r.db of `d` into out.db.
    fn merge(d: &Path, prefer: Option<Prefer>) -> Report {
        let p = |f: &str| d.join(f);
        let base = p("b.db");
        merge_files(Some(&base), &p("l.db"), &p("r.db"), &p("out.db"), prefer).unwrap()
    }

    /// A withdrawal day one device filled in by itself (left empty by an older
    /// app) gives way to one set on the other device, without a conflict.
    #[test]
    fn filled_withdrawal_day_never_conflicts_with_a_set_one() {
        let d = test_dir("merge", "paid");
        drop(Db::open(d.join("b.db")).unwrap());
        let c = Connection::open(d.join("b.db")).unwrap();
        c.execute("INSERT INTO expenses(id, name, amount, purchased_at, source) VALUES (9, 'card', 1, '2026-11-20 10:00', 'manual')", []).unwrap();
        drop(c);
        std::fs::copy(d.join("b.db"), d.join("l.db")).unwrap();
        std::fs::copy(d.join("b.db"), d.join("r.db")).unwrap();
        drop(Db::open(d.join("l.db")).unwrap()); // fills it in on opening
        let r = Db::open(d.join("r.db")).unwrap();
        up(&r, "expenses", json!({"id": 9, "paid_at": "2026-12-15"}));
        drop(r);
        let rep = merge(&d, None);
        assert_eq!(rep.conflicts, 0);
        let c = Connection::open(d.join("out.db")).unwrap();
        let got: (String, String) = c
            .query_row(
                "SELECT purchased_at, paid_at FROM expenses WHERE id=9",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!(got, ("2026-11-20".to_string(), "2026-12-15".to_string()));
    }

    /// A copy from an app without the withdrawal day (it drops the column when it
    /// uploads) keeps the days set here, while its own edits still come in.
    #[test]
    fn an_older_app_never_erases_withdrawal_days() {
        let d = test_dir("merge", "old");
        let base = Db::open(d.join("base.db")).unwrap();
        let id = up(
            &base,
            "expenses",
            json!({"name": "card", "amount": 1, "purchased_at": "2026-11-20", "paid_at": "2026-12-15"}),
        );
        for f in ["b.db", "l.db", "r.db"] {
            base.snapshot_to(&d.join(f)).unwrap();
        }
        // What 0.2.0 uploads: its own (version 3) table, with a new name.
        let c = Connection::open(d.join("r.db")).unwrap();
        c.execute_batch("UPDATE expenses SET name = 'renamed'; DROP INDEX IF EXISTS idx_expenses_paid; ALTER TABLE expenses DROP COLUMN paid_at; DROP TABLE IF EXISTS bookings; PRAGMA user_version = 3;").unwrap();
        drop(c);
        let rep = merge(&d, None);
        assert_eq!(rep.conflicts, 0);
        let c = Connection::open(d.join("out.db")).unwrap();
        let got: (String, String) = c
            .query_row(
                "SELECT name, paid_at FROM expenses WHERE id=?1",
                [id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!(got, ("renamed".to_string(), "2026-12-15".to_string()));
    }

    /// An app without the timetable (0.2.1) writes back the bookings it found:
    /// those added here since stay, while its own edits still come in.
    #[test]
    fn an_older_app_never_drops_bookings() {
        let d = test_dir("merge", "book");
        let base = Db::open(d.join("base.db")).unwrap();
        let m = up(&base, "memos", json!({"title": "m"}));
        base.snapshot_to(&d.join("b.db")).unwrap();
        base.snapshot_to(&d.join("r.db")).unwrap();
        // Added here after the older app last got the file.
        let bk = up(
            &base,
            "bookings",
            json!({"date": "2026-12-01", "start_time": "10:00", "end_time": "11:00", "memo": "kim"}),
        );
        base.snapshot_to(&d.join("l.db")).unwrap();
        // The older app edits a memo: only last_modified moves.
        let c = Connection::open(d.join("r.db")).unwrap();
        c.execute_batch(&format!("UPDATE memos SET title='m2' WHERE id={m}; UPDATE meta SET value=CAST(CAST(value AS INTEGER)+5 AS TEXT) WHERE key='last_modified';")).unwrap();
        drop(c);
        assert!(!db::writer_knows_bookings(&d.join("r.db")).unwrap());
        let rep = merge(&d, None);
        assert_eq!(rep.conflicts, 0);
        let c = Connection::open(d.join("out.db")).unwrap();
        let n: i64 = c
            .query_row("SELECT COUNT(*) FROM bookings WHERE id=?1", [bk], |r| {
                r.get(0)
            })
            .unwrap();
        let t: String = c
            .query_row("SELECT title FROM memos WHERE id=?1", [m], |r| r.get(0))
            .unwrap();
        assert_eq!((n, t.as_str()), (1, "m2"));
        // A merge made here is this app's own write again.
        assert!(db::writer_knows_bookings(&d.join("out.db")).unwrap());
    }

    /// A booking another device added reaches us even through an older app's
    /// copy (it got the file after that device uploaded).
    #[test]
    fn bookings_added_elsewhere_come_through_an_older_app() {
        let d = test_dir("merge", "book3");
        let base = Db::open(d.join("base.db")).unwrap();
        let m = up(&base, "memos", json!({"title": "m"}));
        base.snapshot_to(&d.join("b.db")).unwrap();
        base.snapshot_to(&d.join("l.db")).unwrap();
        // Another device adds a booking and uploads; the older app gets that file and edits a memo.
        let bk = up(
            &base,
            "bookings",
            json!({"date": "2026-12-01", "start_time": "10:00", "end_time": "11:00", "memo": "lee"}),
        );
        base.snapshot_to(&d.join("r.db")).unwrap();
        let c = Connection::open(d.join("r.db")).unwrap();
        c.execute_batch(&format!("UPDATE memos SET title='m2' WHERE id={m}; UPDATE meta SET value=CAST(CAST(value AS INTEGER)+5 AS TEXT) WHERE key='last_modified';")).unwrap();
        drop(c);
        let rep = merge(&d, None);
        assert_eq!(rep.conflicts, 0);
        let n: i64 = Connection::open(d.join("out.db"))
            .unwrap()
            .query_row("SELECT COUNT(*) FROM bookings WHERE id=?1", [bk], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(n, 1);
    }

    /// An older app's stale copy (got before a booking was removed elsewhere and
    /// synced here) never brings that booking back.
    #[test]
    fn a_stale_older_copy_never_resurrects_bookings() {
        let d = test_dir("merge", "book4");
        let base = Db::open(d.join("base.db")).unwrap();
        let m = up(&base, "memos", json!({"title": "m"}));
        let bk = up(
            &base,
            "bookings",
            json!({"date": "2026-12-01", "start_time": "10:00", "end_time": "11:00"}),
        );
        base.snapshot_to(&d.join("r.db")).unwrap(); // the older app gets this
        base.write(|tx| db::delete(tx, "bookings", bk)).unwrap();
        base.snapshot_to(&d.join("b.db")).unwrap(); // later synced here
        base.snapshot_to(&d.join("l.db")).unwrap();
        let c = Connection::open(d.join("r.db")).unwrap();
        c.execute_batch(&format!("UPDATE memos SET title='m2' WHERE id={m}; UPDATE meta SET value=CAST(CAST(value AS INTEGER)+100000 AS TEXT) WHERE key='last_modified';")).unwrap();
        drop(c);
        let rep = merge(&d, None);
        assert_eq!(rep.conflicts, 0);
        let c = Connection::open(d.join("out.db")).unwrap();
        let n: i64 = c
            .query_row("SELECT COUNT(*) FROM bookings", [], |r| r.get(0))
            .unwrap();
        let t: String = c
            .query_row("SELECT title FROM memos WHERE id=?1", [m], |r| r.get(0))
            .unwrap();
        assert_eq!((n, t.as_str()), (0, "m2"));
    }

    /// Edited on both sides of a newer older-app copy: a conflict, never a silent pick.
    #[test]
    fn bookings_edited_on_both_sides_conflict() {
        let d = test_dir("merge", "book5");
        let base = Db::open(d.join("base.db")).unwrap();
        let bk = up(
            &base,
            "bookings",
            json!({"date": "2026-12-01", "start_time": "10:00", "end_time": "11:00", "memo": "a"}),
        );
        base.snapshot_to(&d.join("b.db")).unwrap();
        base.snapshot_to(&d.join("l.db")).unwrap();
        up(&base, "bookings", json!({"id": bk, "memo": "elsewhere"}));
        base.snapshot_to(&d.join("r.db")).unwrap(); // the older app gets this, then edits a memo
        let c = Connection::open(d.join("r.db")).unwrap();
        c.execute_batch("UPDATE meta SET value=CAST(CAST(value AS INTEGER)+5 AS TEXT) WHERE key='last_modified';").unwrap();
        drop(c);
        let l = Db::open(d.join("l.db")).unwrap();
        up(&l, "bookings", json!({"id": bk, "memo": "here"}));
        drop(l);
        let rep = merge(&d, None);
        assert_eq!(rep.conflicts, 1);
    }

    /// A booking removed by a device that has the timetable is removed.
    #[test]
    fn a_removed_booking_stays_removed() {
        let d = test_dir("merge", "book2");
        let base = Db::open(d.join("base.db")).unwrap();
        let bk = up(
            &base,
            "bookings",
            json!({"date": "2026-12-01", "start_time": "10:00", "end_time": "11:00"}),
        );
        for f in ["b.db", "l.db", "r.db"] {
            base.snapshot_to(&d.join(f)).unwrap();
        }
        let r = Db::open(d.join("r.db")).unwrap();
        r.write(|tx| db::delete(tx, "bookings", bk)).unwrap();
        drop(r);
        assert!(db::writer_knows_bookings(&d.join("r.db")).unwrap());
        merge(&d, None);
        let n: i64 = Connection::open(d.join("out.db"))
            .unwrap()
            .query_row("SELECT COUNT(*) FROM bookings", [], |r| r.get(0))
            .unwrap();
        assert_eq!(n, 0);
    }

    /// A withdrawal day set on both sides to different days is a real conflict,
    /// never silently decided.
    #[test]
    fn two_set_withdrawal_days_conflict() {
        let d = test_dir("merge", "paid2");
        let base = Db::open(d.join("base.db")).unwrap();
        let id = up(
            &base,
            "expenses",
            json!({"name": "card", "amount": 1, "purchased_at": "2026-11-20"}),
        );
        for f in ["b.db", "phone.db", "pc.db"] {
            base.snapshot_to(&d.join(f)).unwrap();
        }
        let phone = Db::open(d.join("phone.db")).unwrap();
        let pc = Db::open(d.join("pc.db")).unwrap();
        up(
            &phone,
            "expenses",
            json!({"id": id, "purchased_at": "2026-11-22", "paid_at": "2026-12-01"}),
        );
        up(&pc, "expenses", json!({"id": id, "paid_at": "2026-12-15"}));
        phone.snapshot_to(&d.join("l.db")).unwrap();
        pc.snapshot_to(&d.join("r.db")).unwrap();
        let rep = merge(&d, None);
        assert_eq!(rep.conflicts, 1);
    }

    /// One device moves the purchase day (the withdrawal day follows), the other
    /// sets the withdrawal day: both edits are kept, without a conflict.
    #[test]
    fn followed_withdrawal_day_gives_way_to_a_set_one() {
        let d = test_dir("merge", "follow");
        let base = Db::open(d.join("base.db")).unwrap();
        let id = up(
            &base,
            "expenses",
            json!({"name": "card", "amount": 1, "purchased_at": "2026-11-20"}),
        );
        for f in ["b.db", "phone.db", "pc.db"] {
            base.snapshot_to(&d.join(f)).unwrap();
        }
        let phone = Db::open(d.join("phone.db")).unwrap();
        let pc = Db::open(d.join("pc.db")).unwrap();
        up(
            &phone,
            "expenses",
            json!({"id": id, "purchased_at": "2026-11-22"}),
        );
        up(&pc, "expenses", json!({"id": id, "paid_at": "2026-12-15"}));
        phone.snapshot_to(&d.join("l.db")).unwrap();
        pc.snapshot_to(&d.join("r.db")).unwrap();
        for (l, r) in [("l.db", "r.db"), ("r.db", "l.db")] {
            let rep = merge_files(
                Some(&d.join("b.db")),
                &d.join(l),
                &d.join(r),
                &d.join("out.db"),
                None,
            )
            .unwrap();
            assert_eq!(rep.conflicts, 0);
            let c = Connection::open(d.join("out.db")).unwrap();
            let got: (String, String) = c
                .query_row(
                    "SELECT purchased_at, paid_at FROM expenses WHERE id=?1",
                    [id],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .unwrap();
            assert_eq!(got, ("2026-11-22".to_string(), "2026-12-15".to_string()));
            drop(c);
            let _ = std::fs::remove_file(d.join("out.db"));
        }
    }

    /// Scenario from the spec: phone edits (backup failed), PC edits and backs up.
    #[test]
    fn merges_both_sides_without_conflict() {
        let d = test_dir("merge", "ok");
        let base = Db::open(d.join("base.db")).unwrap();
        let a = up(&base, "memos", json!({"title": "A", "body": "a"}));
        let b = up(&base, "memos", json!({"title": "B", "body": "b"}));
        let gone = up(&base, "memos", json!({"title": "C", "body": "c"}));
        base.snapshot_to(&d.join("phone.db")).unwrap();
        base.snapshot_to(&d.join("pc.db")).unwrap();
        base.snapshot_to(&d.join("b.db")).unwrap();
        let phone = Db::open(d.join("phone.db")).unwrap();
        let pc = Db::open(d.join("pc.db")).unwrap();
        up(&phone, "memos", json!({"id": a, "title": "A-phone"}));
        up(&phone, "memos", json!({"title": "new phone"}));
        up(&pc, "memos", json!({"id": a, "body": "a-pc"})); // different column of the same row
        up(&pc, "memos", json!({"title": "new pc"}));
        pc.write(|tx| db::delete(tx, "memos", gone)).unwrap();
        phone.snapshot_to(&d.join("l.db")).unwrap();
        pc.snapshot_to(&d.join("r.db")).unwrap();
        let rep = merge(&d, None);
        assert_eq!(rep.conflicts, 0);
        assert!(rep.applied);
        let m = memos(&d.join("out.db"));
        let titles: Vec<&str> = m.iter().map(|x| x.1.as_str()).collect();
        assert_eq!(m.len(), 4, "{m:?}");
        assert!(
            titles.contains(&"new phone") && titles.contains(&"new pc") && titles.contains(&"B")
        );
        let row_a = m.iter().find(|x| x.0 == a).unwrap();
        assert_eq!(
            (row_a.1.as_str(), row_a.2.as_str()),
            ("A-phone", "a-pc"),
            "column-level merge"
        );
        assert!(!m.iter().any(|x| x.0 == gone), "deletion on PC survives");
        let _ = b;
    }

    /// One device turns an empty phase into a log, the other files an item under
    /// that phase. Each edit is valid alone; merged, the item must not end up
    /// under a log.
    #[test]
    fn merge_keeps_the_work_tree_valid() {
        let d = test_dir("merge", "tree");
        let base = Db::open(d.join("base.db")).unwrap();
        let p = up(&base, "projects", json!({"name": "P"}));
        let ph = up(
            &base,
            "work_logs",
            json!({"kind": "phase", "date": "2026-11-01", "project_id": p}),
        );
        for f in ["phone", "pc", "b"] {
            base.snapshot_to(&d.join(format!("{f}.db"))).unwrap();
        }
        let phone = Db::open(d.join("phone.db")).unwrap();
        let pc = Db::open(d.join("pc.db")).unwrap();
        up(&phone, "work_logs", json!({"id": ph, "kind": "log"}));
        let child = up(
            &pc,
            "work_logs",
            json!({"kind": "log", "date": "2026-11-02", "project_id": p, "parent_id": ph}),
        );
        phone.snapshot_to(&d.join("l.db")).unwrap();
        pc.snapshot_to(&d.join("r.db")).unwrap();
        let rep = merge(&d, None);
        assert!(rep.applied);
        let c = Connection::open(d.join("out.db")).unwrap();
        let (kind, parent): (String, Option<i64>) = c.query_row("SELECT (SELECT kind FROM work_logs WHERE id=?1), (SELECT parent_id FROM work_logs WHERE id=?2)", [ph, child], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
        assert_eq!(kind, "log");
        assert_eq!(parent, None, "the item is not left under a log");
    }

    /// The remote copy's stamp is ahead of this device's clock: the merged
    /// result must still carry a larger stamp than both inputs.
    #[test]
    fn merged_stamp_passes_both_sides() {
        let d = test_dir("merge", "stamp");
        let base = Db::open(d.join("base.db")).unwrap();
        up(&base, "memos", json!({"title": "A"}));
        for f in ["l", "r", "b"] {
            base.snapshot_to(&d.join(format!("{f}.db"))).unwrap();
        }
        let l = Db::open(d.join("l.db")).unwrap();
        up(&l, "memos", json!({"title": "local"}));
        drop(l);
        let r = Db::open(d.join("r.db")).unwrap();
        up(&r, "memos", json!({"title": "remote"}));
        drop(r);
        let ahead = db::now_ms() + 3_600_000;
        Connection::open(d.join("r.db"))
            .unwrap()
            .execute(
                "UPDATE meta SET value=?1 WHERE key='last_modified'",
                [ahead.to_string()],
            )
            .unwrap();
        let rep = merge(&d, None);
        assert!(rep.applied);
        let lm: i64 = Connection::open(d.join("out.db"))
            .unwrap()
            .query_row(
                "SELECT value FROM meta WHERE key='last_modified'",
                [],
                |r| r.get::<_, String>(0),
            )
            .unwrap()
            .parse()
            .unwrap();
        assert!(lm > ahead, "merged {lm} must pass remote {ahead}");
    }

    #[test]
    fn conflicts_need_a_choice_and_honour_it() {
        let d = test_dir("merge", "conflict");
        let base = Db::open(d.join("base.db")).unwrap();
        let a = up(&base, "memos", json!({"title": "A"}));
        up(
            &base,
            "diary_entries",
            json!({"date": "2026-11-11", "values_json": "{}"}),
        );
        for f in ["l", "r", "b"] {
            base.snapshot_to(&d.join(format!("{f}.db"))).unwrap();
        }
        let l = Db::open(d.join("l.db")).unwrap();
        let r = Db::open(d.join("r.db")).unwrap();
        up(&l, "memos", json!({"id": a, "title": "local"}));
        up(&r, "memos", json!({"id": a, "title": "remote"}));
        // Both create a diary entry for the same new date (UNIQUE(date)).
        up(
            &l,
            "diary_entries",
            json!({"date": "2026-11-12", "values_json": "{\"x\":\"L\"}"}),
        );
        up(
            &r,
            "diary_entries",
            json!({"date": "2026-11-12", "values_json": "{\"x\":\"R\"}"}),
        );
        drop((l, r));
        let rep = merge(&d, None);
        assert_eq!(rep.conflicts, 2);
        assert!(!rep.applied && !d.join("out.db").exists());
        let rep = merge(&d, Some(Prefer::Remote));
        assert!(rep.applied);
        assert_eq!(memos(&d.join("out.db"))[0].1, "remote");
        let c = Connection::open(d.join("out.db")).unwrap();
        let v: String = c
            .query_row(
                "SELECT values_json FROM diary_entries WHERE date='2026-11-12'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert!(v.contains('R'));
        let rep = merge(&d, Some(Prefer::Local));
        assert!(rep.applied);
        assert_eq!(memos(&d.join("out.db"))[0].1, "local");
    }

    /// Calendar deletions queued on either side all reach the merged result.
    #[test]
    fn tombstones_of_both_sides_are_united() {
        let d = test_dir("merge", "tomb");
        let base = Db::open(d.join("base.db")).unwrap();
        up(&base, "memos", json!({"title": "A"}));
        for f in ["l", "r", "b"] {
            base.snapshot_to(&d.join(format!("{f}.db"))).unwrap();
        }
        let l = Db::open(d.join("l.db")).unwrap();
        let r = Db::open(d.join("r.db")).unwrap();
        l.write(|tx| write_tombstones(tx, &["x".to_string(), "both".to_string()]))
            .unwrap();
        r.write(|tx| write_tombstones(tx, &["both".to_string(), "y".to_string()]))
            .unwrap();
        drop((l, r));
        let rep = merge(&d, None);
        assert!(rep.applied);
        let got = read_tombstones(&Connection::open(d.join("out.db")).unwrap()).unwrap();
        assert_eq!(
            got,
            vec!["both".to_string(), "x".to_string(), "y".to_string()]
        );
        // One in the base that a side no longer has is done there.
        let b = Db::open(d.join("b.db")).unwrap();
        b.write(|tx| write_tombstones(tx, &["both".to_string(), "x".to_string()]))
            .unwrap();
        drop(b);
        merge(&d, None);
        let got = read_tombstones(&Connection::open(d.join("out.db")).unwrap()).unwrap();
        assert_eq!(got, vec!["both".to_string(), "y".to_string()]);
    }

    #[test]
    fn delete_vs_edit_is_a_conflict() {
        let d = test_dir("merge", "del");
        let base = Db::open(d.join("base.db")).unwrap();
        let a = up(&base, "tasks", json!({"title": "t"}));
        for f in ["l", "r", "b"] {
            base.snapshot_to(&d.join(format!("{f}.db"))).unwrap();
        }
        let l = Db::open(d.join("l.db")).unwrap();
        let r = Db::open(d.join("r.db")).unwrap();
        l.write(|tx| db::delete(tx, "tasks", a)).unwrap();
        up(&r, "tasks", json!({"id": a, "title": "edited"}));
        drop((l, r));
        let rep = merge(&d, Some(Prefer::Remote));
        assert_eq!(rep.conflicts, 1);
        let c = Connection::open(d.join("out.db")).unwrap();
        let n: i64 = c
            .query_row("SELECT COUNT(*) FROM tasks", [], |r| r.get(0))
            .unwrap();
        assert_eq!(n, 1, "remote edit wins over local delete");
    }

    /// Base, local and remote copies of one starting DB under `d`
    /// (b.db / l.db / r.db), each built by `seed`.
    fn three(d: &Path, seed: impl Fn(&Db)) {
        let base = Db::open(d.join("base.db")).unwrap();
        seed(&base);
        for f in ["l", "r", "b"] {
            base.snapshot_to(&d.join(format!("{f}.db"))).unwrap();
        }
    }
    fn settings(p: &Path) -> Vec<(i64, String, String)> {
        let c = Connection::open(p).unwrap();
        let mut s = c.prepare("SELECT id, key, COALESCE(value,'') FROM app_settings WHERE key <> 'sync_max_mb' ORDER BY key, id").unwrap();
        s.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .unwrap()
            .map(|x| x.unwrap())
            .collect()
    }
    fn pause() {
        std::thread::sleep(std::time::Duration::from_millis(5));
    }

    /// Only final states are compared: a memo the PC made and removed again
    /// between two syncs is no change at all, whatever the phone did meanwhile.
    #[test]
    fn a_memo_made_and_removed_again_is_no_change() {
        let d = test_dir("merge", "netzero");
        three(&d, |b| {
            up(b, "memos", json!({"title": "A"}));
        });
        let pc = Db::open(d.join("r.db")).unwrap();
        let tmp = up(&pc, "memos", json!({"title": "temp"}));
        pc.write(|tx| db::delete(tx, "memos", tmp)).unwrap();
        drop(pc);
        let phone = Db::open(d.join("l.db")).unwrap();
        up(&phone, "memos", json!({"title": "phone"}));
        drop(phone);
        let rep = merge(&d, None);
        assert_eq!(rep.conflicts, 0);
        assert!(rep.applied);
        let titles: Vec<String> = memos(&d.join("out.db")).into_iter().map(|m| m.1).collect();
        assert_eq!(titles, vec!["A".to_string(), "phone".to_string()]);
    }

    /// Both devices made the same row (same unique key, same content, own ids):
    /// e.g. both imported one Google Calendar event, or saved the same setting.
    /// Not a conflict; Drive's row stays.
    #[test]
    fn the_same_row_made_on_both_sides_is_no_conflict() {
        let d = test_dir("merge", "same-row");
        three(&d, |_| {});
        let ev = json!({"title": "E", "start_at": "2026-12-01T10:00", "gcal_id": "g1", "gcal_etag": "e1"});
        let l = Db::open(d.join("l.db")).unwrap();
        up(&l, "events", ev.clone());
        up(
            &l,
            "app_settings",
            json!({"key": "hidden_nav", "value": "[\"/chat\"]"}),
        );
        drop(l);
        pause();
        let r = Db::open(d.join("r.db")).unwrap();
        let rid = up(&r, "events", ev);
        up(
            &r,
            "app_settings",
            json!({"key": "hidden_nav", "value": "[\"/chat\"]"}),
        );
        drop(r);
        let rep = merge(&d, None);
        assert_eq!(rep.conflicts, 0);
        assert!(rep.applied);
        let c = Connection::open(d.join("out.db")).unwrap();
        let ids: Vec<i64> = c
            .prepare("SELECT id FROM events")
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .map(|x| x.unwrap())
            .collect();
        assert_eq!(ids, vec![rid], "Drive's row stays");
        assert_eq!(settings(&d.join("out.db")).len(), 1);
    }

    /// An event on one device; one file holds those of many cases. Id 0 is a delete
    /// still to be sent to Google.
    #[derive(Clone, Debug, PartialEq)]
    struct Ev {
        id: i64,
        gid: Option<String>,
        title: String,
        start: String,
        end: Option<String>,
        all_day: bool,
        color: Option<String>,
        place: Option<String>,
        text: Option<String>,
        file: bool,
        /// Google's version of it, the time it was stored, and whether Google has it.
        version: i64,
        at: i64,
        sent: bool,
    }
    /// Ids of a wanted row: that of Drive's row of the same event, or whichever.
    const DRIVES: i64 = -1;
    const ANY: i64 = -2;

    /// Reads events as in "#1 title=A at=200 unsent, #2" ("-": none): the id, and what
    /// is not as in "E" at 10, stored at 100 in version 1 of Google's "g1".
    /// - "unsent": edited since; "local": not at Google yet; "file": with an attachment;
    /// - "text=*a": bold, "_a": the editor's text without formats, "a": as Google sends it;
    /// - "#x": a delete still to be sent; "#drive", "#any": see above.
    fn events(spec: &str) -> Vec<Ev> {
        let one = |s: &str| {
            let mut e = Ev {
                id: 1,
                gid: Some("g1".to_string()),
                title: "E".to_string(),
                start: "10".to_string(),
                end: None,
                all_day: false,
                color: None,
                place: None,
                text: None,
                file: false,
                version: 1,
                at: 100,
                sent: true,
            };
            for word in s.split(' ') {
                let (key, v) = word.split_once('=').unwrap_or((word, ""));
                match key {
                    "#x" => e.id = 0,
                    "#drive" => e.id = DRIVES,
                    "#any" => e.id = ANY,
                    "gid" => e.gid = Some(v.to_string()),
                    "title" => e.title = v.to_string(),
                    "start" => e.start = v.to_string(),
                    "end" => e.end = Some(v.to_string()),
                    "allday" => e.all_day = true,
                    "color" => e.color = Some(v.to_string()),
                    "place" => e.place = Some(v.to_string()),
                    "text" => e.text = Some(text(v)),
                    "file" => e.file = true,
                    "v" => e.version = v.parse().unwrap(),
                    "at" => e.at = v.parse().unwrap(),
                    "unsent" => e.sent = false,
                    "local" => (e.gid, e.sent) = (None, false),
                    id => e.id = id[1..].parse().unwrap(),
                }
            }
            e
        };
        spec.split(", ").filter(|s| *s != "-").map(one).collect()
    }
    fn text(v: &str) -> String {
        let blocks = |words: &str, bold: bool| {
            json!([{"id": "a", "type": "paragraph", "children": [],
                "content": [{"type": "text", "text": words, "styles": {"bold": bold}}]}])
            .to_string()
        };
        match v.split_at(v.len().min(1)) {
            ("*", words) => blocks(words, true),
            ("_", words) => blocks(words, false),
            _ => v.to_string(),
        }
    }
    /// Adds the events of each case, with ids of its own (`read_events` takes them off).
    fn write_events(c: &Connection, cases: &[&[Ev]]) {
        c.execute_batch("BEGIN").unwrap();
        let mut deletes = read_tombstones(c).unwrap();
        for (n, e) in cases
            .iter()
            .enumerate()
            .flat_map(|(n, x)| x.iter().map(move |e| (n, e)))
        {
            let id = n as i64 * 10 + e.id;
            let gid = e.gid.as_ref().map(|g| format!("{g}-{n}"));
            if e.id == 0 {
                deletes.extend(gid);
                continue;
            }
            // An edit leaves the mark of the time before.
            let mark = gid.is_some().then_some(if e.sent { e.at } else { 1 });
            c.prepare_cached("INSERT INTO events(id, gcal_id, title, start_at, end_at, all_day, color, description, gcal_etag, updated_at, gcal_updated, location, created_at) VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, CAST(?11 AS TEXT), ?12, 1)")
                .unwrap()
                .execute(rusqlite::params![id, gid, e.title, e.start, e.end, e.all_day, e.color, e.text, gid.as_ref().map(|g| format!("{g} {}", e.version)), e.at, mark, e.place])
                .unwrap();
            if e.file {
                c.execute("INSERT INTO attachments(id, owner_table, owner_id, name, sha256) VALUES(?1, 'events', ?1, 'x', 'x')", [id]).unwrap();
            }
        }
        write_tombstones(c, &deletes).unwrap();
        c.execute_batch("COMMIT").unwrap();
    }
    /// The events of each case in a file, those with a Google id by it.
    fn read_events(p: &Path, cases: usize) -> Vec<Vec<Ev>> {
        let c = Connection::open(p).unwrap();
        let mut out = vec![Vec::new(); cases];
        let plain = events("#x").remove(0);
        for gid in read_tombstones(&c).unwrap() {
            let (gid, n) = gid.split_once('-').unwrap();
            let gid = Some(gid.to_string());
            out[n.parse::<usize>().unwrap()].push(Ev {
                gid,
                ..plain.clone()
            });
        }
        let mut s = c
            .prepare("SELECT id, gcal_id, title, start_at, nullif(end_at, ''), all_day, color, nullif(description, ''), EXISTS(SELECT 1 FROM attachments WHERE owner_table = 'events' AND owner_id = events.id), updated_at, ifnull(CAST(gcal_updated AS INTEGER) = updated_at, 0), nullif(location, '') FROM events ORDER BY gcal_id, id")
            .unwrap();
        let rows = s.query_map([], |r| {
            let id: i64 = r.get(0)?;
            let gid: Option<String> = r.get(1)?;
            let e = Ev {
                id: id % 10,
                gid: gid.map(|g| g.split('-').next().unwrap_or("").to_string()),
                title: r.get(2)?,
                start: r.get(3)?,
                end: r.get(4)?,
                all_day: r.get(5)?,
                color: r.get(6)?,
                text: r.get(7)?,
                file: r.get(8)?,
                version: 0,
                at: r.get(9)?,
                sent: r.get(10)?,
                place: r.get(11)?,
            };
            Ok((id as usize / 10, e))
        });
        for row in rows.unwrap() {
            let (n, e) = row.unwrap();
            out[n].push(e);
        }
        out
    }
    /// The files b.db, l.db and r.db with the events of all cases ([base, here, Drive's]).
    fn event_files(name: &str, cases: &[[Vec<Ev>; 3]]) -> std::path::PathBuf {
        let d = test_dir("merge", name);
        three(&d, |_| {});
        for (i, f) in ["b.db", "l.db", "r.db"].into_iter().enumerate() {
            let side: Vec<&[Ev]> = cases.iter().map(|c| &*c[i]).collect();
            write_events(&Connection::open(d.join(f)).unwrap(), &side);
        }
        d
    }
    /// Merges all cases of a table at once, each both ways round. A line has its name,
    /// the base, one side, the other and what is wanted; nothing may be asked.
    fn check_events(name: &str, based: bool, table: &str) {
        let lines = table.lines().map(str::trim);
        let lines: Vec<&str> = lines
            .filter(|l| !l.is_empty() && !l.starts_with("//"))
            .collect();
        let mut both = Vec::new();
        let mut wanted = Vec::new();
        for line in &lines {
            let parts: Vec<&str> = line.split('|').map(str::trim).collect();
            let [_, b, x, y, w] = parts[..] else {
                panic!("{line}")
            };
            both.extend([[b, x, y], [b, y, x]].map(|c| c.map(events)));
            wanted.push(events(w));
        }
        let d = event_files(name, &both);
        let (b, out) = (d.join("b.db"), d.join("out.db"));
        let base = based.then_some(b.as_path());
        let rep = merge_files(base, &d.join("l.db"), &d.join("r.db"), &out, None).unwrap();
        if rep.conflicts > 0 {
            assert!(lines.len() > 1, "asked: {table}");
            lines
                .iter()
                .for_each(|line| check_events(name, based, line));
        }
        for (n, got) in read_events(&out, both.len()).into_iter().enumerate() {
            let ids = got.iter().zip(&wanted[n / 2]).map(|(e, w)| match w.id {
                DRIVES => both[n][2].iter().find(|x| x.gid == e.gid).unwrap().id,
                ANY => e.id,
                id => id,
            });
            let as_wanted = wanted[n / 2].iter().zip(ids).map(|(w, id)| (id, w));
            let as_wanted: Vec<Ev> = as_wanted.map(|(id, w)| Ev { id, ..seen(w) }).collect();
            let got: Vec<Ev> = got.iter().map(seen).collect();
            assert_eq!(got, as_wanted, "{} (way {})", lines[n / 2], n % 2);
        }
    }
    /// An event without what the user never sees.
    fn seen(e: &Ev) -> Ev {
        Ev {
            version: 0,
            at: 0,
            ..e.clone()
        }
    }

    /// An event changed on two devices takes the later change, whatever side it is
    /// on, and what only one of them changed stays. One row per event of Google's.
    #[test]
    fn events_changed_on_two_devices_take_the_later_change() {
        check_events(
            "events",
            true,
            "
            // Edits not sent yet.
            columns | #1 | #1 title=A color=#00f at=200 unsent | #1 title=B at=300 unsent | #1 title=B color=#00f unsent
            // The time is one value: not B's start with A's end.
            time | #1 | #1 start=14 end=15 title=A at=200 unsent | #1 start=11 at=300 unsent | #1 title=A start=11 unsent
            all day | #1 | #1 allday at=200 unsent | #1 start=11 end=12 at=300 unsent | #1 start=11 end=12 unsent
            only all day | #1 | #1 end=15 at=200 unsent | #1 allday at=300 unsent | #1 allday unsent
            // An edit not sent yet, and a change at Google.
            fetched later | #1 | #1 title=A at=200 unsent | #1 title=B v=2 at=300 | #1 title=B
            fetched before | #1 | #1 title=A v=2 at=200 | #1 title=B at=300 unsent | #1 title=B unsent
            edited and moved | #1 | #1 title=A at=200 unsent | #1 start=11 v=2 at=300 | #1 title=A start=11 unsent
            sent here | #1 title=A at=150 unsent | #1 title=A v=2 at=300 | #1 title=A at=150 unsent | #1 title=A
            sent here, edited there | #1 title=A at=150 unsent | #1 title=A v=2 at=300 | #1 title=B at=400 unsent | #1 title=B unsent
            // Google gives an event without an end its start as the end: not moved.
            no end | #1 | #1 start=14 at=200 unsent | #1 title=B end=10 v=2 at=300 | #1 title=B start=14 unsent
            // An emptied text is none to Google, and it has no colours: nothing to send.
            empty text | #1 | #1 color=#00f place= at=200 unsent | #1 title=B v=2 at=300 | #1 title=B color=#00f
            // Versions Google had: the later one as a whole, but Google has no colours.
            fetched twice | - | #1 | #2 at=200 | #drive
            same change | #1 | #1 start=11 v=2 at=300 | #1 start=11 v=2 at=200 | #1 start=11
            two versions | #1 | #1 title=A color=#f00 v=2 at=200 | #1 title=B start=11 v=3 at=300 | #1 title=B start=11 color=#f00
            moved back | #1 | #1 title=A start=11 v=2 at=200 | #1 title=B v=3 at=300 | #1 title=B
            // The old version fetched late (0.6.1 stored the time of the fetch): nothing new.
            late fetch | #1 | #1 at=900 | #1 title=N start=11 v=2 at=300 | #1 title=N start=11
            late fetch of a new version | #1 | #1 title=A start=11 v=2 at=200 unsent | #1 start=11 v=2 at=900 | #1 title=A start=11 unsent
            newer version edited | #1 | #1 start=11 v=3 at=300 | #1 title=B v=2 at=400 unsent | #1 title=B start=11 unsent
            // The same version: what Google does not have goes by the base.
            colour of the unedited | #1 | #1 color=#f00 v=2 at=200 | #1 title=B v=2 at=300 unsent | #1 title=B color=#f00 unsent
            // Kept after a delete elsewhere, so to be sent again: on the other device too.
            kept | #1 at=200 | #1 at=200 unsent | #1 at=200 | #1 unsent
            // Only sent there, and deleted here: no edit to ask about.
            deleted before it was sent | #1 local | - | #1 end=10 at=200 | #x
            ",
        );
        check_events(
            "events-no-base",
            false,
            "
            no base | - | #1 title=A end=15 at=200 unsent | #1 title=B at=300 unsent | #1 title=B unsent
            late fetch | - | #1 title=A at=200 unsent | #1 at=900 | #1 title=A unsent
            // A link or a colour only one side has was not taken away on the other.
            link and colour | - | #1 local title=T at=300 | #1 color=#f00 at=200 | #1 title=T color=#f00 unsent
            ",
        );
    }

    /// A device that fetches an event before it has Drive's row of it makes a row of its
    /// own: one row in the end, under Drive's id, with its files and its base.
    #[test]
    fn an_event_under_two_ids_stays_one_row() {
        check_events(
            "event-ids",
            true,
            "
            sent since its upload | #1 local color=#f00 at=50 | #1 local color=#f00 at=50, #2 | #1 color=#f00 | #1 color=#f00
            both rows changed | #1 local color=#f00 at=50 | #1 local color=#f00 at=50, #2 start=11 at=200 unsent file | #1 title=T color=#f00 at=300 unsent | #1 title=T start=11 color=#f00 file unsent
            the unsent row changed | #1 local color=#f00 at=50 | #1 local title=T allday color=#f00 at=150, #2 | #1 color=#f00 | #1 title=T allday color=#f00 unsent
            both changed, the unsent one first | #1 local | #1 local title=T at=150, #2 start=11 at=200 | #1 | #1 title=T start=11 unsent
            the unsent row coloured | #1 local | #1 local color=#00f at=150, #2 | #1 | #1 color=#00f
            // The base's row goes along: only what one side changed counts as changed.
            with a base | #2 color=#f00 | #2 title=T color=#f00 at=300 unsent | #1 start=11 color=#f00 v=2 at=200 | #drive title=T start=11 color=#f00 unsent
            colour taken off | #2 color=#f00 | #2 at=300 unsent | #1 start=11 color=#f00 v=2 at=200 | #drive start=11
            // Both devices sent it, so Google has it twice; one or both have fetched the other's.
            sent twice | #1 local color=#f00 at=90 | #1 gid=g2 color=#f00, #2 start=12 v=3 at=400 | #1 title=T color=#f00 v=2 at=250 unsent | #any title=T start=12 color=#f00 unsent, #any gid=g2 color=#f00
            sent and fetched twice | #1 local color=#f00 at=90 | #1 gid=g2 color=#f00, #2 start=12 v=3 at=400 | #1 title=T color=#f00 v=2 at=250 unsent, #3 gid=g2 | #any title=T start=12 color=#f00 unsent, #any gid=g2 color=#f00
            // One of the two is deleted, where they have other ids, or swapped ones.
            double deleted | #5, #1 gid=g2 at=200 | #5, #1 gid=g2 at=200 | #1 | #1
            double deleted, swapped | #1 gid=g2, #3 | #3 | #1, #3 gid=g2 | #any
            // The copy fetched beside the unsent row is deleted: the event itself is not.
            copy deleted | #1 local, #2 | #1 local, #x | #1 | #1
            // Nobody deleted one of these: no delete goes to Google.
            double edited, swapped | #1, #2 gid=g2 | #1 title=N v=2 at=300, #2 gid=g2 file | #1 gid=g2 file, #2 | #drive title=N file, #drive gid=g2 file
            three of them, turned round | #1, #2 gid=g2, #3 gid=g3 | #1 title=N v=2 at=300, #2 gid=g2, #3 gid=g3 | #1 gid=g2, #2 gid=g3, #3 | #any title=N, #any gid=g3
            ",
        );
        check_events(
            "event-ids-no-base",
            false,
            "
            sent since its upload | #1 local color=#f00 at=50 | #1 local color=#f00 at=50, #2 | #1 color=#f00 | #1 color=#f00
            the unsent row changed later | - | #1 local title=T at=150, #2 | #1 | #1 title=T unsent
            first sync | - | #2 title=A color=#f00 file | #1 title=B v=2 at=300 | #drive title=B color=#f00 file
            first sync, coloured there | - | #2 title=A file | #1 title=B color=#f00 v=2 at=300 | #drive title=B color=#f00 file
            ",
        );
    }

    /// Google has a description as plain words, and so has a device that fetched it:
    /// formatting, links and tables stay, but a text changed there is taken.
    #[test]
    fn a_description_back_from_google_keeps_its_formatting() {
        check_events(
            "event-text",
            true,
            "
            untouched | #1 text=*a | #1 text=*a | #1 text=a | #1 text=*a
            edited here | #1 text=*a | #1 text=*b | #1 text=b | #1 text=*b
            fetched before | #1 text=*a | #1 text=*b | #1 text=a | #1 text=*b
            new text there | #1 text=*a | #1 text=*a | #1 text=c | #1 text=c
            in the earlier version | #1 text=_a | #1 title=A text=*a v=2 at=200 | #1 title=B text=_a v=3 at=300 | #1 title=B text=*a
            fetched anew | #1 text=*a | #1 text=*b at=200 unsent | #2 start=11 text=a v=2 at=300 | #drive start=11 text=*b unsent
            fetched there as another row | - | #1 text=*a | #2 text=a at=200 | #drive text=*a
            that row dropped since | #2 text=a at=200 | #1 text=*a | #2 text=a at=200 | #drive text=*a
            // Changed on the other side, then back at Google: the newest is the last fetched.
            changed back | #1 text=*a | #1 start=11 text=*b v=2 at=200 | #1 start=12 text=a v=3 at=300 | #1 start=12 text=a
            // Put back by a merge not uploaded yet: nobody edited it here.
            waiting, new text there | #1 text=a | #1 text=*a | #1 text=c at=200 | #1 text=c
            waiting, deleted there | #1 text=a | #1 text=*a | - | -
            ",
        );
    }

    /// An older app's copy with the words only is told from one that is the same
    /// or says something else.
    #[test]
    fn a_copy_that_lost_its_formatting_is_noticed() {
        let cases = [
            ("#1 text=a", true),
            ("#2 text=a", true),
            ("#1 text=b", false),
            ("#1 text=*a", false),
        ];
        let d = event_files("event-text-lost", &[["-", "#1 text=*a", "-"].map(events)]);
        let l = Connection::open(d.join("l.db")).unwrap();
        let r = Connection::open(d.join("r.db")).unwrap();
        for (there, lost) in cases {
            r.execute("DELETE FROM events", []).unwrap();
            write_events(&r, &[&events(there)]);
            assert_eq!(
                lost_formatting(&l, &d.join("r.db")).unwrap(),
                lost,
                "{there}"
            );
        }
    }

    /// A deleted event leaves no time to compare with: a question. The answer holds at
    /// Google too, whatever it has done there already: an event kept is sent again, with
    /// its files, and its delete is not; one given up is deleted.
    #[test]
    fn an_event_deleted_here_and_edited_there_is_asked() {
        let cases = [
            ("#1 file", "#x", "#1 title=B v=2 at=200 file"),
            ("#1", "-", "#1 title=B at=200 unsent"),
            ("#1 local", "-", "#1 title=B at=200"),
            // Kept elsewhere, and there sent again; its delete was fetched here before.
            ("#1 at=200", "-", "#1 at=200 unsent"),
            ("#1", "-", "#1 v=2 at=200"),
        ];
        let both: Vec<[Vec<Ev>; 3]> = cases
            .iter()
            .flat_map(|(b, x, y)| [[b, x, y], [b, y, x]].map(|c| c.map(|s| events(s))))
            .collect();
        let d = event_files("event-gone", &both);
        let rep = merge(&d, None);
        assert_eq!((rep.applied, rep.conflicts), (false, both.len()));
        for (prefer, side) in [(Prefer::Local, 1), (Prefer::Remote, 2)] {
            merge(&d, Some(prefer));
            for (n, got) in read_events(&d.join("out.db"), both.len())
                .iter()
                .enumerate()
            {
                let [e] = &got[..] else {
                    panic!("{n}: {got:?}")
                };
                let wanted = match both[n][side].iter().find(|e| e.id > 0) {
                    Some(kept) => Ev {
                        sent: false,
                        version: e.version,
                        ..kept.clone()
                    },
                    None => events("#x").remove(0),
                };
                assert_eq!(*e, wanted, "{n} {prefer:?}");
            }
        }
    }

    /// Thousands of events changed at random on two devices: no edit is lost, both
    /// directions agree, and only a delete against an edit is asked about.
    #[test]
    fn random_changes_of_events_lose_nothing() {
        for (seed, based) in [(1, true), (2, true), (3, false)] {
            let mut state = 0x9E37_79B9_7F4A_7C15_u64.wrapping_mul(seed);
            let mut roll = |k: u64| {
                state ^= state << 13;
                state ^= state >> 7;
                state ^= state << 17;
                state % k
            };
            let mut clock = 1000;
            let mut cases = Vec::new();
            for _ in 0..1000 {
                clock += 1;
                let mut first = events(if roll(4) == 0 { "#1 local" } else { "#1" }).remove(0);
                first.at = clock;
                let at_google = first.sent;
                let mut sides = [Some(first.clone()), Some(first.clone())];
                let order = roll(2) as usize;
                for (turn, x) in [order, 1 - order].into_iter().enumerate() {
                    // A user's edit, and a change at Google fetched here.
                    let edit = |e: &mut Ev, what: u64, clock: &mut i64| {
                        *clock += 1;
                        match what {
                            0 => e.title = format!("t{clock}"),
                            1 => e.start = format!("s{clock}"),
                            2 => e.end = Some(format!("e{clock}")),
                            3 => e.all_day = !e.all_day,
                            _ => e.color = Some(format!("c{clock}")),
                        }
                        (e.at, e.sent) = (*clock, false);
                    };
                    let fetch = |e: &mut Ev, what: u64, clock: &mut i64| {
                        edit(e, what, clock);
                        (e.version, e.sent) = (*clock, true);
                    };
                    let other = sides[1 - x].clone().filter(|o| turn == 1 && o.sent);
                    let e = sides[x].as_mut().unwrap();
                    match roll(8) {
                        0 | 1 => {}
                        2 | 3 => (0..=roll(2)).for_each(|_| edit(e, roll(5), &mut clock)),
                        4 if at_google => fetch(e, roll(2), &mut clock),
                        // On top of what the other device has.
                        5 if at_google => {
                            if let Some(o) = other {
                                *e = Ev { color: None, ..o };
                                fetch(e, roll(2), &mut clock);
                            }
                        }
                        // Fetched as a row of its own.
                        6 if at_google => {
                            e.id = 2 + x as i64;
                            fetch(e, roll(2), &mut clock);
                        }
                        _ => sides[x] = None,
                    }
                }
                let base = based.then(|| first.clone());
                let [l, r] = sides;
                cases.push([base, l, r].map(Vec::from_iter));
            }
            let there: Vec<[Vec<Ev>; 3]> = cases
                .iter()
                .map(|[b, l, r]| [b.clone(), r.clone(), l.clone()])
                .collect();
            let outs = [&cases, &there].map(|cases| {
                let d = event_files(&format!("random-{seed}-{}", cases == &there), cases);
                let b = d.join("b.db");
                let rep = merge_files(
                    based.then_some(&*b),
                    &d.join("l.db"),
                    &d.join("r.db"),
                    &d.join("out.db"),
                    Some(Prefer::Local),
                );
                (
                    rep.unwrap().conflicts,
                    read_events(&d.join("out.db"), cases.len()),
                )
            });
            let mut asked = 0;
            for (n, [b, l, r]) in cases.iter().enumerate() {
                let row = |rows: &Vec<Ev>| rows.iter().find(|e| e.id > 0).cloned();
                let (one, two) = (row(&outs[0].1[n]), row(&outs[1].1[n]));
                let about = format!("{seed} {n}: {:#?} -> {one:#?} {two:#?}", cases[n]);
                let all = |e: &Ev| Ev { id: 0, ..seen(e) };
                let same_as = |b: &Ev, e: &Ev| {
                    all(b)
                        == Ev {
                            sent: b.sent,
                            ..all(e)
                        }
                };
                let time = |e: &Ev| (e.start.clone(), e.end.clone(), e.all_day);
                let rows = |rows: &Vec<Ev>| rows.iter().filter(|e| e.id > 0).count();
                assert!(
                    rows(&outs[0].1[n]) < 2 && rows(&outs[1].1[n]) < 2,
                    "{about}"
                );
                match (l.first(), r.first()) {
                    (Some(l), Some(r)) => {
                        let e = one.as_ref().expect(&about);
                        assert_eq!(Some(all(e)), two.as_ref().map(all), "{about}");
                        let (early, late) = if l.at > r.at { (r, l) } else { (l, r) };
                        let base = b.first();
                        let new_title = |x: &Ev| base.is_some_and(|b| b.title != x.title);
                        if new_title(late) || (new_title(early) && !early.sent) {
                            let x = if new_title(late) { late } else { early };
                            assert_eq!(e.title, x.title, "{about}");
                        }
                        if base.is_some_and(|b| time(b) != time(late)) {
                            assert_eq!(time(e), time(late), "{about}");
                        }
                        assert!([l, r].iter().any(|x| time(x) == time(e)), "{about}");
                        assert!(
                            e.color.is_some() || (l.color.is_none() && r.color.is_none()),
                            "{about}"
                        );
                        // Never taken for sent when Google does not have just this.
                        let same = |x: &&Ev| x.sent && x.title == e.title && time(x) == time(e);
                        assert!(!e.sent || [l, r].iter().any(same), "{about}");
                    }
                    (None, None) => assert!(one.is_none() && two.is_none(), "{about}"),
                    (l, r) => {
                        let left = l.or(r).unwrap();
                        let base = b.first().filter(|b| b.id == left.id);
                        if base.is_none() {
                            assert!(one.is_some() && two.is_some(), "{about}");
                        } else if base.is_some_and(|b| same_as(b, left)) {
                            assert!(one.is_none() && two.is_none(), "{about}");
                        } else {
                            asked += 1;
                            assert!(one.is_some() != two.is_some(), "{about}");
                        }
                    }
                }
            }
            assert_eq!((outs[0].0, outs[1].0), (asked, asked), "{seed}");
            assert!(based == (asked > 50));
        }
    }

    /// Defaults deleted in the account do not come back with a new device, nor
    /// from Drive to a device that deleted them, also where older rows still use
    /// them. One the new device uses stays (also in a rule), and so do
    /// the examples older versions started with, which new devices lack.
    #[test]
    fn deleted_defaults_stay_deleted() {
        for (deleted, new) in [("r.db", "l.db"), ("l.db", "r.db")] {
            let d = test_dir("merge", &format!("deleted-defaults-{deleted}"));
            three(&d, |_| {});
            let db = Db::open(d.join(deleted)).unwrap();
            db.write(|tx| {
                tx.execute_batch(
                    "DELETE FROM daily_presets WHERE id IN (2, 3, 4);
                     DELETE FROM option_items WHERE id IN (1, 11, 20);
                     DELETE FROM diary_templates;
                     INSERT INTO option_items(id, set_key, label) VALUES (5, 'expense.item', 'old example');",
                )?;
                Ok(())
            })
            .unwrap();
            up(&db, "diary_templates", json!({"name": "own"}));
            up(&db, "expenses", json!({"name": "old", "status_id": 20}));
            up(
                &db,
                "daily_logs",
                json!({"date": "2026-01-01", "preset_id": 2}),
            );
            drop(db);
            let db = Db::open(d.join(new)).unwrap();
            up(&db, "memos", json!({"title": "m"}));
            up(&db, "expenses", json!({"name": "e", "status_id": 1}));
            let rule = json!({"item_id": 11, "status_id": null}).to_string();
            up(
                &db,
                "notif_apps",
                json!({"package": "bank", "rule_json": rule}),
            );
            up(&db, "daily_presets", json!({"id": 4, "label": "edited"}));
            drop(db);
            let p = |f: &str| d.join(f);
            let rep = merge_files(None, &p("l.db"), &p("r.db"), &p("out.db"), None).unwrap();
            assert!(rep.applied && rep.conflicts == 0, "{rep:?}");
            let c = Connection::open(p("out.db")).unwrap();
            let ids = |table: &str| -> String {
                c.query_row(
                    &format!("SELECT group_concat(id) FROM (SELECT id FROM {table} WHERE id < 100 ORDER BY id)"),
                    [],
                    |r| Ok(r.get::<_, Option<String>>(0)?.unwrap_or_default()),
                )
                .unwrap()
            };
            assert_eq!(ids("daily_presets"), "1,4", "{deleted}");
            assert_eq!(
                ids("option_items"),
                "1,2,3,4,5,10,11,12,13,14,15,16,17,18,19"
            );
            assert_eq!(ids("diary_templates"), "");
        }
    }

    /// A row both have uses a default deleted on Drive since it was edited here:
    /// when this device's version is chosen, the default stays with it.
    #[test]
    fn a_default_picked_after_it_was_deleted_elsewhere_stays() {
        let d = test_dir("merge", "deleted-default-picked");
        three(&d, |_| {});
        for (f, category) in [("l.db", 20), ("r.db", 19)] {
            let db = Db::open(d.join(f)).unwrap();
            db.write(|tx| {
                tx.execute(
                    "INSERT INTO goals(id, title, category_id, updated_at) VALUES (900, 'g', ?1, 5)",
                    [category],
                )?;
                tx.execute("DELETE FROM option_items WHERE id = 20 AND ?1 = 19", [category])?;
                Ok(())
            })
            .unwrap();
        }
        for (prefer, options) in [(Prefer::Local, 1), (Prefer::Remote, 0)] {
            let p = |f: &str| d.join(f);
            let rep =
                merge_files(None, &p("l.db"), &p("r.db"), &p("out.db"), Some(prefer)).unwrap();
            assert_eq!(rep.conflicts, 1);
            let c = Connection::open(p("out.db")).unwrap();
            let left: i64 = c
                .query_row("SELECT COUNT(*) FROM option_items WHERE id = 20", [], |r| {
                    r.get(0)
                })
                .unwrap();
            assert_eq!(left, options);
        }
    }

    /// The same key made on both sides with different values is still a conflict
    /// (only screen preferences resolve by themselves).
    #[test]
    fn a_setting_made_differently_on_both_sides_conflicts() {
        let d = test_dir("merge", "setting");
        three(&d, |_| {});
        let l = Db::open(d.join("l.db")).unwrap();
        up(
            &l,
            "app_settings",
            json!({"key": "hidden_nav", "value": "[\"/chat\"]"}),
        );
        drop(l);
        let r = Db::open(d.join("r.db")).unwrap();
        up(
            &r,
            "app_settings",
            json!({"key": "hidden_nav", "value": "[]"}),
        );
        drop(r);
        let rep = merge(&d, None);
        assert_eq!(rep.conflicts, 1);
        assert!(!rep.applied);
    }

    /// A device used a little before its first login, against an account whose
    /// defaults were edited (or come from an older app): the untouched default
    /// gives way without a question, whichever side it is on.
    #[test]
    fn rows_every_device_starts_with_do_not_conflict() {
        let d = test_dir("merge", "defaults");
        three(&d, |_| {});
        let r = Db::open(d.join("r.db")).unwrap();
        up(&r, "diary_templates", json!({"id": 1, "name": "theirs"}));
        up(&r, "option_items", json!({"id": 12, "label": "theirs"}));
        r.write(|tx| Ok(tx.execute("UPDATE option_items SET sort = 5 WHERE id = 10", [])?))
            .unwrap();
        drop(r);
        let l = Db::open(d.join("l.db")).unwrap();
        up(&l, "daily_presets", json!({"id": 1, "label": "mine"}));
        up(&l, "memos", json!({"title": "m"}));
        drop(l);
        let limit = |f: &str, sql: &str| {
            let c = Connection::open(d.join(f)).unwrap();
            c.query_row(sql, [], |r| r.get::<_, String>(0)).unwrap()
        };
        let set = "UPDATE app_settings SET value = '50', updated_at = 9 WHERE key = 'sync_max_mb' RETURNING value";
        limit("r.db", set);
        let merge = |prefer| {
            let p = |f: &str| d.join(f);
            merge_files(None, &p("l.db"), &p("r.db"), &p("out.db"), prefer).unwrap()
        };
        let rep = merge(None);
        assert!(rep.applied && rep.conflicts == 0, "{rep:?}");
        let c = Connection::open(d.join("out.db")).unwrap();
        let one = |sql: &str| -> String { c.query_row(sql, [], |r| r.get(0)).unwrap() };
        assert_eq!(one("SELECT name FROM diary_templates"), "theirs");
        assert_eq!(
            one("SELECT label || sort FROM option_items WHERE id = 10"),
            "기타5"
        );
        assert_eq!(one("SELECT label FROM daily_presets WHERE id = 1"), "mine");
        assert_eq!(one("SELECT title FROM memos"), "m");
        drop(c);
        let get = "SELECT value FROM app_settings WHERE key = 'sync_max_mb'";
        assert_eq!(limit("out.db", get), "50");

        // Edited on both: that is a real question.
        let l = Db::open(d.join("l.db")).unwrap();
        up(&l, "option_items", json!({"id": 12, "label": "mine"}));
        drop(l);
        let rep = merge(None);
        assert!(!rep.applied && rep.conflicts == 1, "{rep:?}");
    }

    /// Screen preferences picked differently on both devices: the later pick
    /// wins without asking, both for an existing row and for a key both made.
    #[test]
    fn screen_preferences_take_the_later_pick() {
        let d = test_dir("merge", "prefs");
        three(&d, |b| {
            up(
                b,
                "app_settings",
                json!({"key": "ui:ledger.order", "value": "date"}),
            );
        });
        let l = Db::open(d.join("l.db")).unwrap();
        let r = Db::open(d.join("r.db")).unwrap();
        // Phone picks first, PC later; for the new key PC first, phone later.
        let row = settings(&d.join("b.db"))[0].0;
        up(&l, "app_settings", json!({"id": row, "value": "amount"}));
        up(
            &r,
            "app_settings",
            json!({"key": "ui:memo.full", "value": "0"}),
        );
        pause();
        up(&r, "app_settings", json!({"id": row, "value": "name"}));
        pause();
        up(
            &l,
            "app_settings",
            json!({"key": "ui:memo.full", "value": "1"}),
        );
        drop((l, r));
        let rep = merge(&d, None);
        assert_eq!(rep.conflicts, 0);
        assert!(rep.applied);
        let got: Vec<(String, String)> = settings(&d.join("out.db"))
            .into_iter()
            .map(|s| (s.1, s.2))
            .collect();
        assert_eq!(
            got,
            vec![
                ("ui:ledger.order".to_string(), "name".to_string()),
                ("ui:memo.full".to_string(), "1".to_string())
            ]
        );
    }

    /// The 리스트 templates are user content kept under a "ui:" key: edited
    /// differently on both devices they are asked about, not silently replaced.
    #[test]
    fn ledger_templates_edited_on_both_sides_conflict() {
        let d = test_dir("merge", "templates");
        three(&d, |b| {
            up(
                b,
                "app_settings",
                json!({"key": "ui:ledger.templates", "value": "[]"}),
            );
        });
        let row = settings(&d.join("b.db"))[0].0;
        let l = Db::open(d.join("l.db")).unwrap();
        up(
            &l,
            "app_settings",
            json!({"id": row, "value": "[{\"name\":\"phone\"}]"}),
        );
        drop(l);
        pause();
        let r = Db::open(d.join("r.db")).unwrap();
        up(
            &r,
            "app_settings",
            json!({"id": row, "value": "[{\"name\":\"pc\"}]"}),
        );
        drop(r);
        let rep = merge(&d, None);
        assert_eq!(rep.conflicts, 1);
        assert!(!rep.applied);
    }

    /// Both devices made the same diary day; the phone also added a file to
    /// its copy. The phone's row gives way to Drive's, and the file moves with
    /// it instead of pointing at a row that no longer exists.
    #[test]
    fn a_file_on_a_row_given_up_follows_the_row_kept() {
        let d = test_dir("merge", "repoint");
        three(&d, |_| {});
        let day = json!({"date": "2026-12-01", "values_json": "{}"});
        let l = Db::open(d.join("l.db")).unwrap();
        let lid = up(&l, "diary_entries", day.clone());
        let att = up(
            &l,
            "attachments",
            json!({"owner_table": "diary_entries", "owner_id": lid, "name": "a.jpg", "size": 1, "sha256": "x"}),
        );
        drop(l);
        pause();
        let r = Db::open(d.join("r.db")).unwrap();
        let rid = up(&r, "diary_entries", day);
        drop(r);
        assert_ne!(lid, rid);
        let rep = merge(&d, None);
        assert_eq!(rep.conflicts, 0);
        assert!(rep.applied);
        let c = Connection::open(d.join("out.db")).unwrap();
        let kept: i64 = c
            .query_row("SELECT id FROM diary_entries", [], |r| r.get(0))
            .unwrap();
        assert_eq!(kept, rid, "Drive's row stays");
        let owner: i64 = c
            .query_row("SELECT owner_id FROM attachments WHERE id=?1", [att], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(owner, rid, "the file follows the kept row");
    }
}
