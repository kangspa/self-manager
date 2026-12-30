//! Three-way merge of two Self Manager databases, git style.
//!
//! `base` is the last state both sides agreed on (saved at every successful
//! upload/download). For each row (by id) and each column:
//! - changed on one side only  -> take that side
//! - changed identically       -> take it
//! - changed differently       -> conflict, resolved by the side the user prefers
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
//!
//! Flow of [`merge_files`] (called by sync.rs `reconcile_once` when both this
//! device and Drive changed since the last sync):
//! 1. Open the three copies (migrating them to the current schema) and load
//!    every table of `schema::TABLES` into memory, keyed by row id. Row ids are
//!    unique across devices (`db::new_id`), so the same id means the same row.
//! 2. Smooth over copies from older app versions (expense days, withdrawal
//!    days, timetable bookings) so what they can't hold never reads as an edit.
//! 3. [`merge_table`] decides each row, then `dedupe` enforces unique keys.
//!    Which events are in step with Google is worked out anew (`mark_synced`),
//!    and a description that only lost its formatting there gets it back first
//!    (`keep_formatting`).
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

/// Whether a row is a screen preference: an app_settings row "ui:<key>"
/// (src/lib/uiPrefs.ts). Each device writes those by itself as the user picks
/// a view or a sort, so both sides often hold a different pick; which one came
/// last decides, never a question to the user. Returns the test for `table`
/// with the columns `cols`. Used by: `merge_files` (for `merge_table`, `dedupe`).
/// Not the "ui:" rows in `CONTENT_PREFS`: they hold what the user made, not a
/// pick, and still conflict like any other row.
fn pref_rows(table: &str, cols: &[String]) -> impl Fn(&Row) -> bool {
    let key = if table == "app_settings" {
        cols.iter().position(|c| c == "key")
    } else {
        None
    };
    move |row: &Row| matches!(key.map(|k| &row[k]), Some(Value::Text(s)) if s.starts_with("ui:") && !CONTENT_PREFS.contains(&s.as_str()))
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
///   Deleted on one side and edited on the other is a whole-row conflict.
///
/// `updated_at` is never compared (only bookkeeping); the later one is kept.
/// Conflicts are always resolved here (by `prefer`); the caller decides
/// whether to write the result.
/// Rows `minor` accepts (screen preferences, see `pref_rows`) never count as
/// a conflict: edited differently on both sides, the later `updated_at`
/// wins; deleted on one side and edited on the other, the edit stays.
fn merge_table(
    cols: &[String],
    b: &Table,
    l: &Table,
    r: &Table,
    prefer: Prefer,
    minor: &dyn Fn(&Row) -> bool,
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
            match (lo, ro) {
                (Some(a), Some(c)) => {
                    // Column-level: only columns changed differently on both sides conflict.
                    let mut row = a.clone();
                    let mut conflicted = false;
                    // A preference takes the later edit instead (see above).
                    let quiet = minor(a) && minor(c);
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
                        let bc = bo.map(|x| &x[i]);
                        row[i] = if a[i] == c[i] {
                            a[i].clone()
                        } else if bc == Some(&a[i]) {
                            c[i].clone()
                        } else if bc == Some(&c[i]) {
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
                // Deleted on one side, edited on the other: a preference keeps the edit.
                (Some(a), None) if minor(a) => {
                    rep.from_local += 1;
                    pick(lo)
                }
                (None, Some(c)) if minor(c) => {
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
///   same thing, e.g. imported the same Google Calendar event or saved the
///   same setting): Drive's row stays, so the other devices keep theirs. A
///   colour is only in this app, so an event just fetched here has none and is
///   the same as Drive's with one;
/// - screen preferences (`minor`, see `pref_rows`): the newest stays.
///
/// Each dropped row's id is added to `moved` with the id of the row kept in
/// its place, so what pointed at it (attachments) can follow (`repoint`).
fn dedupe(
    table: &str,
    cols: &[String],
    rows: &mut Vec<Merged>,
    prefer: Prefer,
    minor: &dyn Fn(&Row) -> bool,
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
    let color = cols.iter().position(|c| table == "events" && c == "color");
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
        let no_color =
            |m: &Merged, c: usize| color == Some(c) && !m.in_remote && m.row[c] == Value::Null;
        let identical = idxs.iter().map(|&i| &rows[i]).all(|m| {
            content
                .iter()
                .all(|&c| m.row[c] == first[c] || no_color(m, c))
        });
        let quiet = identical || idxs.iter().all(|&i| minor(&rows[i].row));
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

/// Points attachments of rows `dedupe` dropped at the rows kept in their
/// place (`moved`: dropped id -> kept id, per owner table), so a file added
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
    let (Some(d), Some(g), Some(e)) = (pos("description"), pos("gcal_id"), pos("gcal_etag")) else {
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
        let linked: HashMap<&str, &Row> = other
            .rows
            .values()
            .filter_map(|row| match &row[g] {
                Value::Text(gid) => Some((gid.as_str(), row)),
                _ => None,
            })
            .collect();
        let mut out = Vec::new();
        for (id, row) in &mine.rows {
            let Value::Text(plain) = &row[d] else {
                continue;
            };
            let same_event = match &row[g] {
                Value::Text(gid) => linked.get(gid.as_str()).copied(),
                _ => None,
            };
            let there = other.rows.get(id).or(same_event);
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
    for (id, text) in for_l.iter().chain(&for_r) {
        // The other side dropped this row for its own of the same event: it has
        // to go on reading as one nobody edited here.
        if l.rows.contains_key(id) && r.rows.contains_key(id) {
            continue;
        }
        let before = l.rows.get(id).or(r.rows.get(id)).map(|x| x[d].clone());
        if let Some(row) = b
            .rows
            .get_mut(id)
            .filter(|x| Some(&x[d]) == before.as_ref())
        {
            row[d] = text.clone();
        }
    }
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

/// Puts the mark back on merged `events` rows that are, as a whole, a row that
/// was in step with Google on one side (`sides`: each table and its
/// `take_synced`). Any other row - an edit, or a mix of both sides - stays
/// without, and so goes to Google with the next calendar sync.
fn mark_synced(cols: &[String], rows: &mut [Merged], sides: [(&Table, &BTreeSet<i64>); 2]) {
    let pos = |name: &str| cols.iter().position(|c| c == name);
    let (Some(i), Some(g), Some(u)) = (pos("id"), pos("gcal_updated"), pos("updated_at")) else {
        return;
    };
    for m in rows {
        let (Value::Integer(id), Value::Integer(at)) = (&m.row[i], &m.row[u]) else {
            continue;
        };
        let whole = |t: &Table| {
            t.rows
                .get(id)
                .is_some_and(|x| (0..cols.len()).all(|c| c == u || c == g || x[c] == m.row[c]))
        };
        if sides.iter().any(|(t, s)| s.contains(id) && whole(t)) {
            m.row[g] = Value::Text(at.to_string());
        }
    }
}

/// Merges `local` and `remote` (given `base`) into `out`.
/// All inputs are throwaway copies; they are migrated to the current schema in place.
/// With conflicts and `prefer == None`, nothing is written and `applied == false`.
/// `base` is None when this device has never synced (no `base.db`): every row
/// then counts as added on its side, and differing rows are conflicts, except
/// for an untouched default (`assumed_base`).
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
    // Per table, rows `dedupe` dropped -> the rows kept in their place.
    let mut moved: HashMap<String, HashMap<i64, i64>> = HashMap::new();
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
        let synced = (t.name == "events").then(|| {
            keep_formatting(&mut b, &mut l, &mut r);
            take_synced(&mut b);
            (take_synced(&mut l), take_synced(&mut r))
        });
        if bc.is_none() {
            b.rows = assumed_base(&l, &r, &as_seeded(t.name, &l.cols));
        }
        let minor = pref_rows(t.name, &l.cols);
        let (mut rows, c) = merge_table(&l.cols, &b, &l, &r, side, &minor, &mut rep);
        let mut gone = HashMap::new();
        conflicts += c + dedupe(t.name, &l.cols, &mut rows, side, &minor, &mut gone);
        if !gone.is_empty() {
            moved.insert(t.name.to_string(), gone);
        }
        if let Some((sl, sr)) = &synced {
            mark_synced(&l.cols, &mut rows, [(&l, sl), (&r, sr)]);
        }
        merged.push((t.name, l.cols, rows));
    }
    if bc.is_none() {
        drop_deleted_defaults(&mut merged);
    }
    // After all tables, whatever order they come in.
    if let Some((_, cols, rows)) = merged.iter_mut().find(|(n, _, _)| *n == "attachments") {
        repoint(cols, rows, &moved);
    }
    rep.conflicts = conflicts;
    // The user has to choose a side first: report only (`applied` stays false).
    if conflicts > 0 && prefer.is_none() {
        return Ok(rep);
    }
    // Google Calendar event ids deleted but not yet on Google (calendar.rs):
    // both sides' lists are united, so a delete made on either device still
    // reaches Google. A list that can't be read counts as empty.
    let mut stones: BTreeSet<String> = read_tombstones(&lc)
        .unwrap_or_default()
        .into_iter()
        .collect();
    stones.extend(read_tombstones(&rc).unwrap_or_default());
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
        let rep = merge_files(
            Some(&d.join("b.db")),
            &d.join("l.db"),
            &d.join("r.db"),
            &d.join("out.db"),
            None,
        )
        .unwrap();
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
        let rep = merge_files(
            Some(&d.join("b.db")),
            &d.join("l.db"),
            &d.join("r.db"),
            &d.join("out.db"),
            None,
        )
        .unwrap();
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
        let rep = merge_files(
            Some(&d.join("b.db")),
            &d.join("l.db"),
            &d.join("r.db"),
            &d.join("out.db"),
            None,
        )
        .unwrap();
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
        let rep = merge_files(
            Some(&d.join("b.db")),
            &d.join("l.db"),
            &d.join("r.db"),
            &d.join("out.db"),
            None,
        )
        .unwrap();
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
        let rep = merge_files(
            Some(&d.join("b.db")),
            &d.join("l.db"),
            &d.join("r.db"),
            &d.join("out.db"),
            None,
        )
        .unwrap();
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
        let rep = merge_files(
            Some(&d.join("b.db")),
            &d.join("l.db"),
            &d.join("r.db"),
            &d.join("out.db"),
            None,
        )
        .unwrap();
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
        merge_files(
            Some(&d.join("b.db")),
            &d.join("l.db"),
            &d.join("r.db"),
            &d.join("out.db"),
            None,
        )
        .unwrap();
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
        let rep = merge_files(
            Some(&d.join("b.db")),
            &d.join("l.db"),
            &d.join("r.db"),
            &d.join("out.db"),
            None,
        )
        .unwrap();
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
        let rep = merge_files(
            Some(&d.join("b.db")),
            &d.join("l.db"),
            &d.join("r.db"),
            &d.join("out.db"),
            None,
        )
        .unwrap();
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
        let rep = merge_files(
            Some(&d.join("b.db")),
            &d.join("l.db"),
            &d.join("r.db"),
            &d.join("out.db"),
            None,
        )
        .unwrap();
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
        let rep = merge_files(
            Some(&d.join("b.db")),
            &d.join("l.db"),
            &d.join("r.db"),
            &d.join("out.db"),
            None,
        )
        .unwrap();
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
        let rep = merge_files(
            Some(&d.join("b.db")),
            &d.join("l.db"),
            &d.join("r.db"),
            &d.join("o1.db"),
            None,
        )
        .unwrap();
        assert_eq!(rep.conflicts, 2);
        assert!(!rep.applied && !d.join("o1.db").exists());
        let rep = merge_files(
            Some(&d.join("b.db")),
            &d.join("l.db"),
            &d.join("r.db"),
            &d.join("o2.db"),
            Some(Prefer::Remote),
        )
        .unwrap();
        assert!(rep.applied);
        assert_eq!(memos(&d.join("o2.db"))[0].1, "remote");
        let c = Connection::open(d.join("o2.db")).unwrap();
        let v: String = c
            .query_row(
                "SELECT values_json FROM diary_entries WHERE date='2026-11-12'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert!(v.contains('R'));
        let rep = merge_files(
            Some(&d.join("b.db")),
            &d.join("l.db"),
            &d.join("r.db"),
            &d.join("o3.db"),
            Some(Prefer::Local),
        )
        .unwrap();
        assert!(rep.applied);
        assert_eq!(memos(&d.join("o3.db"))[0].1, "local");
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
        let rep = merge_files(
            Some(&d.join("b.db")),
            &d.join("l.db"),
            &d.join("r.db"),
            &d.join("out.db"),
            None,
        )
        .unwrap();
        assert!(rep.applied);
        let got = read_tombstones(&Connection::open(d.join("out.db")).unwrap()).unwrap();
        assert_eq!(
            got,
            vec!["both".to_string(), "x".to_string(), "y".to_string()]
        );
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
        let rep = merge_files(
            Some(&d.join("b.db")),
            &d.join("l.db"),
            &d.join("r.db"),
            &d.join("o.db"),
            Some(Prefer::Remote),
        )
        .unwrap();
        assert_eq!(rep.conflicts, 1);
        let c = Connection::open(d.join("o.db")).unwrap();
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
        let rep = merge_files(
            Some(&d.join("b.db")),
            &d.join("l.db"),
            &d.join("r.db"),
            &d.join("out.db"),
            None,
        )
        .unwrap();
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
        let rep = merge_files(
            Some(&d.join("b.db")),
            &d.join("l.db"),
            &d.join("r.db"),
            &d.join("out.db"),
            None,
        )
        .unwrap();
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

    /// Writes event "g1" in step with Google at time `at`, as a calendar sync does.
    fn synced(d: &Path, side: &str, id: i64, title: &str, start: &str, at: i64) {
        let db = Db::open(d.join(side)).unwrap();
        db.write(|tx| {
            Ok(tx.execute(
                "INSERT OR REPLACE INTO events(id, title, start_at, all_day, gcal_id, gcal_etag, created_at, updated_at, gcal_updated) VALUES(?1, ?2, ?3, 0, 'g1', ?2 || ?3, 1, ?4, CAST(?4 AS TEXT))",
                rusqlite::params![id, title, start, at],
            )?)
        })
        .unwrap();
    }
    fn retitled(d: &Path, side: &str, title: &str) {
        let db = Db::open(d.join(side)).unwrap();
        up(&db, "events", json!({"id": 1, "title": title}));
    }
    /// Merges; the conflicts, and each event as (title, start, still to be sent).
    fn merged_events(d: &Path) -> (usize, Vec<(String, String, bool)>) {
        let rep = merge_files(
            Some(&d.join("b.db")),
            &d.join("l.db"),
            &d.join("r.db"),
            &d.join("out.db"),
            Some(Prefer::Local),
        )
        .unwrap();
        let c = Connection::open(d.join("out.db")).unwrap();
        let mut s = c
            .prepare("SELECT title, start_at, gcal_updated IS NULL OR CAST(gcal_updated AS INTEGER) != updated_at FROM events")
            .unwrap();
        let rows = s
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .unwrap()
            .map(|x| x.unwrap())
            .collect();
        (rep.conflicts, rows)
    }
    fn event(title: &str, start: &str, unsent: bool) -> Vec<(String, String, bool)> {
        vec![(title.to_string(), start.to_string(), unsent)]
    }

    /// The same Google event fetched on two devices, each at its own time (as
    /// 0.6.1 stores it): nothing to ask, and nothing to send again.
    #[test]
    fn an_event_fetched_on_both_sides_is_no_conflict() {
        let d = test_dir("merge", "gcal-same");
        three(&d, |_| {});
        synced(&d, "l.db", 1, "E", "10", 100);
        synced(&d, "r.db", 2, "E", "10", 200);
        assert_eq!(merged_events(&d), (0, event("E", "10", false)));

        // The same change of an event both had.
        let d = test_dir("merge", "gcal-same-change");
        three(&d, |_| {});
        synced(&d, "b.db", 1, "E", "10", 100);
        synced(&d, "l.db", 1, "E", "11", 300);
        synced(&d, "r.db", 1, "E", "11", 200);
        assert_eq!(merged_events(&d), (0, event("E", "11", false)));

        // Different titles are still a question.
        let d = test_dir("merge", "gcal-differs");
        three(&d, |_| {});
        synced(&d, "b.db", 1, "E", "10", 100);
        synced(&d, "l.db", 1, "L", "10", 300);
        synced(&d, "r.db", 1, "R", "10", 200);
        assert_eq!(merged_events(&d), (1, event("L", "10", false)));
    }

    /// A device that fetched the calendar before its first Drive sync: a colour
    /// the event has in the account is no question and stays. Anything else that
    /// differs still is one.
    #[test]
    fn a_fetched_event_does_not_ask_about_its_colour() {
        for (title, conflicts) in [("E", 0), ("other", 1)] {
            let d = test_dir("merge", &format!("gcal-colour-{title}"));
            three(&d, |_| {});
            synced(&d, "l.db", 2, title, "10", 300);
            synced(&d, "r.db", 1, "E", "10", 100);
            let c = Connection::open(d.join("r.db")).unwrap();
            c.execute("UPDATE events SET color='#f00'", []).unwrap();
            drop(c);
            let p = |f: &str| d.join(f);
            let rep = merge_files(None, &p("l.db"), &p("r.db"), &p("out.db"), None).unwrap();
            assert_eq!((rep.applied, rep.conflicts), (conflicts == 0, conflicts));
            if conflicts == 0 {
                let c = Connection::open(p("out.db")).unwrap();
                let got: (i64, i64, String, bool) = c
                    .query_row(
                        "SELECT COUNT(*), id, color, CAST(gcal_updated AS INTEGER) = updated_at FROM events",
                        [],
                        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
                    )
                    .unwrap();
                assert_eq!(got, (1, 1, "#f00".into(), true));
            }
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

    /// An edit Google has not got yet stays "to be sent" when the other device
    /// sent or fetched the same event meanwhile.
    #[test]
    fn an_unsent_event_edit_stays_unsent_after_a_merge() {
        // Edited here, moved on Google and fetched there (and the other way round).
        for (edited, fetched) in [("l.db", "r.db"), ("r.db", "l.db")] {
            let d = test_dir("merge", "gcal-edit");
            three(&d, |_| {});
            for f in ["b.db", "l.db", "r.db"] {
                synced(&d, f, 1, "E", "10", 100);
            }
            retitled(&d, edited, "mine");
            synced(&d, fetched, 1, "E", "11", db::now_ms() + 60_000);
            assert_eq!(merged_events(&d), (0, event("mine", "11", true)));
        }
        // An edit made before the last sync: sent here, edited again there.
        let d = test_dir("merge", "gcal-sent");
        three(&d, |_| {});
        for f in ["b.db", "l.db", "r.db"] {
            synced(&d, f, 1, "E", "10", 100);
        }
        for f in ["b.db", "l.db", "r.db"] {
            let c = Connection::open(d.join(f)).unwrap();
            c.execute("UPDATE events SET title='one', updated_at=150", [])
                .unwrap();
        }
        synced(&d, "l.db", 1, "one", "10", db::now_ms() + 60_000);
        let sent_only = d.join("sent");
        std::fs::create_dir_all(&sent_only).unwrap();
        for f in ["b.db", "l.db", "r.db"] {
            Db::open(d.join(f))
                .unwrap()
                .snapshot_to(&sent_only.join(f))
                .unwrap();
        }
        assert_eq!(merged_events(&sent_only), (0, event("one", "10", false)));
        retitled(&d, "r.db", "two");
        assert_eq!(merged_events(&d), (0, event("two", "10", true)));
    }

    /// A description that went through Google and another device's calendar sync
    /// comes back as plain text: the formatted one stays and nothing is asked. A
    /// text changed there is still taken.
    #[test]
    fn a_description_back_from_google_keeps_its_formatting() {
        let blocks = |bold: &str| {
            format!(
                r#"[{{"id":"a","type":"paragraph","content":[{{"type":"text","text":"{bold}","styles":{{"bold":true}}}}],"children":[]}}]"#
            )
        };
        let (one, two) = (blocks("회의실 3층"), blocks("회의실 4층"));
        let describe = |d: &Path, side: &str, text: &str| {
            let c = Connection::open(d.join(side)).unwrap();
            c.execute("UPDATE events SET description=?1", [text])
                .unwrap();
        };
        let result = |d: &Path| {
            let (conflicts, rows) = merged_events(d);
            assert_eq!(rows.len(), 1);
            let c = Connection::open(d.join("out.db")).unwrap();
            let text: String = c
                .query_row("SELECT description FROM events", [], |r| r.get(0))
                .unwrap();
            (conflicts, text, rows[0].2)
        };
        // (name, base, here, there, wanted). The mark says "in step with Google".
        let rows = [
            ("untouched", &*one, &*one, "회의실 3층", &*one),
            ("edited here", &*one, &*two, "회의실 4층", &*two),
            ("fetched before", &*one, &*two, "회의실 3층", &*two),
            ("new text there", &*one, &*one, "로비", "로비"),
        ];
        for (name, base, here, there, wanted) in rows {
            for (mine, other) in [("l.db", "r.db"), ("r.db", "l.db")] {
                let d = test_dir("merge", &format!("gcal-text-{name}-{mine}"));
                three(&d, |_| {});
                for f in ["b.db", "l.db", "r.db"] {
                    synced(&d, f, 1, "E", "10", 100);
                }
                describe(&d, "b.db", base);
                describe(&d, mine, here);
                describe(&d, other, there);
                assert_eq!(result(&d), (0, wanted.to_string(), false), "{name} {mine}");
            }
        }
        // New here, fetched there as a row of its own before the two met.
        for (mine, other) in [("l.db", "r.db"), ("r.db", "l.db")] {
            let d = test_dir("merge", &format!("gcal-text-new-{mine}"));
            three(&d, |_| {});
            synced(&d, mine, 1, "E", "10", 100);
            synced(&d, other, 2, "E", "10", 200);
            describe(&d, mine, &one);
            describe(&d, other, "회의실 3층");
            assert_eq!(result(&d), (0, one.clone(), false), "new {mine}");
        }
        // The same, but the row fetched there was in the sync before and has
        // since been dropped for the formatted one: nobody edited it.
        for (mine, other) in [("l.db", "r.db"), ("r.db", "l.db")] {
            let d = test_dir("merge", &format!("gcal-text-dropped-{mine}"));
            three(&d, |_| {});
            for f in ["b.db", other] {
                synced(&d, f, 2, "E", "10", 200);
                describe(&d, f, "회의실 3층");
            }
            synced(&d, mine, 1, "E", "10", 100);
            describe(&d, mine, &one);
            assert_eq!(result(&d), (0, one.clone(), false), "dropped {mine}");
        }
        // Changed on the other side, then back at Google: the newest text is the
        // one fetched last, and it is the one picked.
        let d = test_dir("merge", "gcal-text-back");
        three(&d, |_| {});
        for (f, start, text) in [
            ("b.db", "10", &*one),
            ("l.db", "12", "회의실 3층"),
            ("r.db", "11", &*two),
        ] {
            synced(&d, f, 1, "E", start, 100);
            describe(&d, f, text);
        }
        assert_eq!(result(&d).1, "회의실 3층");
        // Put back by a merge that was not uploaded, then changed or deleted on
        // the other device: nobody edited it here, so nothing is asked.
        for (mine, other) in [("l.db", "r.db"), ("r.db", "l.db")] {
            for gone in [false, true] {
                let d = test_dir("merge", &format!("gcal-text-waiting-{gone}-{mine}"));
                three(&d, |_| {});
                for (f, updated, text) in [
                    ("b.db", 100, "회의실 3층"),
                    (mine, 100, &*one),
                    (other, 200, "로비"),
                ] {
                    synced(&d, f, 1, "E", "10", updated);
                    describe(&d, f, text);
                }
                if gone {
                    let c = Connection::open(d.join(other)).unwrap();
                    c.execute("DELETE FROM events", []).unwrap();
                    let (conflicts, rows) = merged_events(&d);
                    assert_eq!((conflicts, rows.len()), (0, 0), "{mine}");
                } else {
                    assert_eq!(result(&d), (0, "로비".to_string(), false), "{mine}");
                }
            }
        }
    }

    /// An older app's copy with the words only is told from one that is the same
    /// or says something else.
    #[test]
    fn a_copy_that_lost_its_formatting_is_noticed() {
        let full = r#"[{"id":"a","type":"paragraph","content":[{"type":"text","text":"회의실 3층","styles":{"bold":true}}],"children":[]}]"#;
        for (there, id, lost) in [
            ("회의실 3층", 1, true),
            ("회의실 3층", 2, true),
            ("로비", 1, false),
            (full, 1, false),
        ] {
            let d = test_dir("merge", &format!("gcal-lost-{id}-{}", there.len()));
            three(&d, |_| {});
            for (f, id, text) in [("l.db", 1, full), ("r.db", id, there)] {
                synced(&d, f, id, "E", "10", 100);
                let c = Connection::open(d.join(f)).unwrap();
                c.execute("UPDATE events SET description=?1", [text])
                    .unwrap();
            }
            let l = Connection::open(d.join("l.db")).unwrap();
            assert_eq!(
                lost_formatting(&l, &d.join("r.db")).unwrap(),
                lost,
                "{there} {id}"
            );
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
        let rep = merge_files(
            Some(&d.join("b.db")),
            &d.join("l.db"),
            &d.join("r.db"),
            &d.join("out.db"),
            None,
        )
        .unwrap();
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
        let rep = merge_files(
            Some(&d.join("b.db")),
            &d.join("l.db"),
            &d.join("r.db"),
            &d.join("out.db"),
            None,
        )
        .unwrap();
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
        let rep = merge_files(
            Some(&d.join("b.db")),
            &d.join("l.db"),
            &d.join("r.db"),
            &d.join("out.db"),
            None,
        )
        .unwrap();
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
        let rep = merge_files(
            Some(&d.join("b.db")),
            &d.join("l.db"),
            &d.join("r.db"),
            &d.join("out.db"),
            None,
        )
        .unwrap();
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
