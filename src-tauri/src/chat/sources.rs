//! What the chatbot can look at: the tables, how a row is written for the model.

use super::*;

/// At most `n` characters (not bytes), with "…" if cut.
pub(super) fn clip(s: &str, n: usize) -> String {
    if s.chars().count() <= n {
        return s.to_string();
    }
    let mut t: String = s.chars().take(n).collect();
    t.push('…');
    t
}

/// 1234567 -> "1,234,567원" (negative amounts keep their sign).
pub fn won(n: i64) -> String {
    let s = n.unsigned_abs().to_string();
    let mut out = String::new();
    for (i, ch) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(ch);
    }
    format!("{}{out}원", if n < 0 { "-" } else { "" })
}

/// Readable text of a rich-text value (the editor's blocks as JSON) - the
/// same as `richPlain` in the frontend. Other text is returned as it is.
/// Blocks become lines (nested ones indented), list items get "- " or
/// "[ ] "/"[x] ", and images/files/tables become placeholders like "[이미지]".
/// Used by the record-search tool below (only within this module).
pub fn rich_plain(v: &str) -> String {
    rich_text(v, false)
}

/// `rich_plain`, with the words in table cells instead of "[표]" when
/// `tables` (to look for a word in, not to show).
/// The inner `fn`s are helpers visible only inside this function.
fn rich_text(v: &str, tables: bool) -> String {
    let t = v.trim();
    let blocks: Vec<Value> = match t
        .starts_with('[')
        .then(|| serde_json::from_str::<Vec<Value>>(t).ok())
        .flatten()
    {
        Some(b) if b.iter().all(|x| x["type"].is_string()) => b,
        _ => return v.to_string(),
    };
    fn inline(c: &Value) -> String {
        match c {
            Value::String(s) => s.clone(),
            Value::Array(a) => a
                .iter()
                .map(|x| match x["type"].as_str() {
                    Some("text") => x["text"].as_str().unwrap_or("").to_string(),
                    Some("link") => inline(&x["content"]),
                    _ => String::new(),
                })
                .collect(),
            _ => String::new(),
        }
    }
    // One line per row. A cell is its inline content, or a `tableCell`
    // object holding it (newer editor versions).
    fn table(b: &Value) -> Vec<String> {
        let rows = b["content"]["rows"].as_array();
        rows.into_iter()
            .flatten()
            .map(|row| {
                let cells = row["cells"].as_array();
                cells
                    .into_iter()
                    .flatten()
                    .map(|c| inline(if c.is_object() { &c["content"] } else { c }))
                    .collect::<Vec<_>>()
                    .join(" | ")
            })
            .collect()
    }
    fn walk(bs: &[Value], depth: usize, tables: bool, out: &mut Vec<String>) {
        for b in bs {
            let pad = "  ".repeat(depth);
            let name = b["props"]["name"]
                .as_str()
                .map(|n| format!(": {n}"))
                .unwrap_or_default();
            match b["type"].as_str().unwrap_or("") {
                "image" => out.push(format!("{pad}[이미지{name}]")),
                "file" | "video" | "audio" => out.push(format!("{pad}[파일{name}]")),
                "table" if tables => out.extend(table(b)),
                "table" => out.push(format!("{pad}[표]")),
                ty => {
                    let t = inline(&b["content"]);
                    let mark = match ty {
                        "checkListItem" if b["props"]["checked"].as_bool() == Some(true) => "[x] ",
                        "checkListItem" => "[ ] ",
                        "bulletListItem" | "toggleListItem" | "numberedListItem" => "- ",
                        _ => "",
                    };
                    if !t.is_empty() || !mark.is_empty() {
                        out.push(format!("{pad}{mark}{t}"));
                    }
                }
            }
            if let Some(ch) = b["children"].as_array() {
                walk(ch, depth + 1, tables, out);
            }
        }
    }
    let mut out = Vec::new();
    walk(&blocks, 0, tables, &mut out);
    out.join("\n")
}

/// One table the search tool reads.
/// (`&'static str`: a string constant compiled into the program.)
pub(super) struct Source {
    /// The `table` value the model passes (see the system prompt).
    pub(super) key: &'static str,
    /// Korean name shown in results.
    pub(super) label: &'static str,
    /// Other names the model might use for `table`; matched by `source`.
    pub(super) aliases: &'static [&'static str],
    /// SELECT ... FROM ... (the date column aliased `d`, the row id `id`).
    pub(super) select: &'static str,
    /// Columns a search word is looked for in.
    pub(super) search: &'static [&'static str],
    /// The row's date (YYYY-MM-DD) for the from/to range.
    pub(super) date: &'static str,
    /// The last day of a row that spans days (a work item, a calendar
    /// event), so a range matches the days in between; else `date`.
    pub(super) end: &'static str,
}

/// Every searchable table, with its query. Option labels (place, item,
/// status, category) are joined in so a search word can match them too.
pub(super) const SOURCES: &[Source] = &[
    Source {
        key: "expenses",
        label: "가계부",
        aliases: &["가계부", "지출", "구매", "ledger", "expense"],
        select: "SELECT e.id, substr(e.purchased_at,1,10) AS d, substr(e.paid_at,1,10) AS paid, e.name, e.amount, e.memo, e.url, e.expected_delivery, l.label AS loc, i.label AS item, s.label AS status \
                 FROM expenses e LEFT JOIN option_items l ON l.id=e.location_id LEFT JOIN option_items i ON i.id=e.item_id LEFT JOIN option_items s ON s.id=e.status_id",
        search: &["e.name", "e.memo", "l.label", "i.label"],
        date: "substr(e.purchased_at,1,10)",
        end: "substr(e.purchased_at,1,10)",
    },
    Source {
        key: "subscriptions",
        label: "정기 결제",
        aliases: &["구독", "구독료", "구독비", "정기결제", "정기 결제", "subscription"],
        select: "SELECT s.id, s.start_date AS d, s.name, s.amount, s.cycle, s.day, s.month, s.end_date, s.active, s.memo, s.url, l.label AS loc, i.label AS item \
                 FROM subscriptions s LEFT JOIN option_items l ON l.id=s.location_id LEFT JOIN option_items i ON i.id=s.item_id",
        search: &["s.name", "s.memo", "l.label", "i.label"],
        // No start date: paid since before any day asked about.
        date: "coalesce(s.start_date, '0001-01-01')",
        // Paid on from its start until it ends (or while active): "이번 달
        // 구독" finds one started years ago.
        end: "coalesce(s.end_date, CASE WHEN s.active THEN '9999-12-31' ELSE s.start_date END, '0001-01-01')",
    },
    Source {
        key: "memos",
        label: "메모",
        aliases: &["메모", "memo", "note", "notes"],
        select: "SELECT id, date(created_at/1000,'unixepoch','localtime') AS d, title, body FROM memos",
        search: &["title", "body"],
        date: "date(created_at/1000,'unixepoch','localtime')",
        end: "date(created_at/1000,'unixepoch','localtime')",
    },
    Source {
        key: "tasks",
        label: "할 일",
        aliases: &["할일", "할 일", "task", "todo"],
        // done_at is Unix milliseconds (Date.now()); done_on its local day.
        select: "SELECT id, coalesce(substr(due_at,1,10), date(created_at/1000,'unixepoch','localtime')) AS d, title, note, due_at, done_at, \
                 CASE WHEN typeof(done_at) IN ('integer','real') THEN date(done_at/1000,'unixepoch','localtime') ELSE substr(done_at,1,10) END AS done_on FROM tasks",
        search: &["title", "note"],
        date: "coalesce(substr(due_at,1,10), date(created_at/1000,'unixepoch','localtime'))",
        end: "coalesce(substr(due_at,1,10), date(created_at/1000,'unixepoch','localtime'))",
    },
    Source {
        key: "events",
        label: "캘린더",
        aliases: &["캘린더", "일정", "calendar", "event", "schedule"],
        select: "SELECT id, substr(start_at,1,10) AS d, title, description, start_at, end_at, all_day, location FROM events",
        search: &["title", "description", "location"],
        date: "substr(start_at,1,10)",
        end: "substr(coalesce(end_at, start_at),1,10)",
    },
    Source {
        key: "work",
        label: "업무",
        aliases: &["업무", "work_logs", "work_log", "업무기록"],
        select: "SELECT w.id, w.date AS d, w.end_date, w.kind, w.status, w.title, w.body, w.tags, p.name AS project, ph.title AS phase \
                 FROM work_logs w LEFT JOIN projects p ON p.id=w.project_id LEFT JOIN work_logs ph ON ph.id=w.parent_id",
        search: &["w.title", "w.body", "w.tags", "p.name"],
        date: "w.date",
        end: "coalesce(w.end_date, w.date)",
    },
    Source {
        key: "projects",
        label: "프로젝트",
        aliases: &["프로젝트", "project"],
        select: "SELECT id, coalesce(start_date, date(created_at/1000,'unixepoch','localtime')) AS d, end_date, name, description, status, archived FROM projects",
        search: &["name", "description"],
        date: "coalesce(start_date, date(created_at/1000,'unixepoch','localtime'))",
        end: "coalesce(start_date, date(created_at/1000,'unixepoch','localtime'))",
    },
    Source {
        key: "meetings",
        label: "AI 노트",
        aliases: &["회의", "회의록", "ai 노트", "ai노트", "meeting"],
        select: "SELECT m.id, m.date AS d, m.title, m.summary_md, m.duration_sec, p.name AS project FROM meetings m LEFT JOIN projects p ON p.id=m.project_id",
        search: &["m.title", "m.summary_md", "m.transcript_json"],
        date: "m.date",
        end: "m.date",
    },
    Source {
        key: "diary",
        label: "일기",
        aliases: &["일기", "diary_entries"],
        select: "SELECT e.id, e.date AS d, e.values_json, e.mood, t.fields_json FROM diary_entries e LEFT JOIN diary_templates t ON t.id=e.template_id",
        search: &["e.values_json"],
        date: "e.date",
        end: "e.date",
    },
    Source {
        key: "goals",
        label: "목표",
        aliases: &["목표", "goal"],
        select: "SELECT g.id, coalesce(g.start_date, date(g.created_at/1000,'unixepoch','localtime')) AS d, g.end_date, g.title, g.summary, g.body, s.label AS status, c.label AS category \
                 FROM goals g LEFT JOIN option_items s ON s.id=g.status_id LEFT JOIN option_items c ON c.id=g.category_id",
        search: &["g.title", "g.summary", "g.body", "c.label"],
        date: "coalesce(g.start_date, date(g.created_at/1000,'unixepoch','localtime'))",
        // "주 3회 운동하기" from 11-01 to 12-31 is a goal of December too.
        // One with no end lies on its start only, or it would be in every
        // day's records from then on.
        end: "coalesce(g.end_date, g.start_date, date(g.created_at/1000,'unixepoch','localtime'))",
    },
    Source {
        key: "daily",
        label: "데일리",
        aliases: &["데일리", "daily_logs", "습관", "일일관리", "일일"],
        select: "SELECT l.id, l.date AS d, p.label, p.kind, l.done, l.value, l.note FROM daily_logs l LEFT JOIN daily_presets p ON p.id=l.preset_id",
        search: &["p.label", "l.note"],
        date: "l.date",
        end: "l.date",
    },
    Source {
        key: "bookings",
        label: "타임테이블",
        aliases: &["타임테이블", "예약", "timetable", "booking"],
        select: "SELECT id, date AS d, start_time, end_time, memo FROM bookings",
        search: &["memo"],
        date: "date",
        end: "date",
    },
];

/// Words that say nothing about which rows are meant.
pub(super) const GENERIC: &[&str] = &[
    "기록", "내", "나의", "최근", "목록", "전체", "모든", "내역", "요약", "정리",
];

/// The table the model named (key or alias, case-insensitive), if known.
pub(super) fn source(name: &str) -> Option<&'static Source> {
    let n = name.trim().to_lowercase();
    SOURCES
        .iter()
        .find(|s| s.key == n || s.aliases.iter().any(|a| *a == n))
}

/// Column `k` of a result row as trimmed text ("" for NULL or missing).
pub(super) fn s(r: &Value, k: &str) -> String {
    match &r[k] {
        Value::String(v) => v.trim().to_string(),
        Value::Number(n) => n.to_string(),
        _ => String::new(),
    }
}

/// "2026-12-12" -> "2026-12-12 (토)", so the model need not work the
/// weekday out (a small one gets it wrong). Other text is kept as it is.
pub(super) fn with_weekday(d: &str) -> String {
    use chrono::Datelike;
    const DAYS: [&str; 7] = ["월", "화", "수", "목", "금", "토", "일"];
    match chrono::NaiveDate::parse_from_str(d, "%Y-%m-%d") {
        Ok(x) => format!(
            "{d} ({})",
            DAYS[x.weekday().num_days_from_monday() as usize]
        ),
        Err(_) => d.to_string(),
    }
}

/// One found row as a line for the model.
/// Format: "#<id> <date> | value | label: value | ..."; empty fields are left
/// out and long text is clipped to keep the tool result short.
pub(super) fn describe(src: &Source, r: &Value) -> String {
    row_line(src, r, false)
}

/// `describe` with nothing cut and table cells written out: what a search
/// word is looked for in, as SQL looks in the whole columns.
pub(super) fn describe_full(src: &Source, r: &Value) -> String {
    row_line(src, r, true)
}

fn row_line(src: &Source, r: &Value, full: bool) -> String {
    let cut = |v: String, n: usize| if full { v } else { clip(&v, n) };
    let long = |v: &str, n: usize| cut(rich_text(v, full), n);
    let mut parts: Vec<String> = vec![with_weekday(&s(r, "d"))];
    // A closure that appends to `parts` (`mut` because it changes them).
    let mut add = |label: &str, v: String| {
        if !v.is_empty() {
            parts.push(if label.is_empty() {
                v
            } else {
                format!("{label}: {v}")
            });
        }
    };
    match src.key {
        "expenses" => {
            add("", s(r, "name"));
            add("", won(r["amount"].as_i64().unwrap_or(0)));
            add("구매처", s(r, "loc"));
            add("분류", s(r, "item"));
            add("상태", s(r, "status"));
            // Only when it differs from the purchase day (card bills, sponsorships).
            let paid = s(r, "paid");
            add(
                "출금일",
                if paid == s(r, "d") {
                    String::new()
                } else {
                    paid
                },
            );
            add("도착 예정", s(r, "expected_delivery"));
            add("메모", long(&s(r, "memo"), 200));
        }
        "subscriptions" => {
            add("", s(r, "name"));
            add("", won(r["amount"].as_i64().unwrap_or(0)));
            let cycle = match s(r, "cycle").as_str() {
                "weekly" => "매주".to_string(),
                "yearly" => format!("매년 {}월 {}일", s(r, "month"), s(r, "day")),
                _ => format!("매월 {}일", s(r, "day")),
            };
            add("주기", cycle);
            add("종료", s(r, "end_date"));
            add(
                "",
                if r["active"].as_i64() == Some(0) {
                    "해지됨".into()
                } else {
                    String::new()
                },
            );
            add("결제처", s(r, "loc"));
            add("분류", s(r, "item"));
            add("메모", long(&s(r, "memo"), 200));
        }
        "memos" => {
            add("", s(r, "title"));
            add("", long(&s(r, "body"), 400));
        }
        "tasks" => {
            add("", s(r, "title"));
            add(
                "",
                if s(r, "done_at").is_empty() {
                    "미완료".into()
                } else {
                    "완료".into()
                },
            );
            add("마감", s(r, "due_at"));
            add("메모", long(&s(r, "note"), 200));
        }
        "events" => {
            add("", s(r, "title"));
            add(
                "시간",
                if r["all_day"].as_i64() == Some(1) {
                    "종일".into()
                } else {
                    format!("{} ~ {}", s(r, "start_at"), s(r, "end_at"))
                },
            );
            add("장소", s(r, "location"));
            add("설명", long(&s(r, "description"), 200));
        }
        "work" => {
            let kind = match s(r, "kind").as_str() {
                "phase" => "세부 단계",
                "schedule" => "업무 일정",
                _ => "업무 기록",
            };
            add("", format!("[{kind}] {}", s(r, "title")));
            add("기간 끝", s(r, "end_date"));
            add("상태", s(r, "status"));
            add("프로젝트", s(r, "project"));
            add("단계", s(r, "phase"));
            add("태그", s(r, "tags"));
            add("내용", long(&s(r, "body"), 400));
        }
        "projects" => {
            add("", s(r, "name"));
            add("종료", s(r, "end_date"));
            add("상태", s(r, "status"));
            add(
                "",
                if r["archived"].as_i64() == Some(1) {
                    "보관됨".into()
                } else {
                    String::new()
                },
            );
            add("설명", long(&s(r, "description"), 300));
        }
        "meetings" => {
            add("", s(r, "title"));
            add("프로젝트", s(r, "project"));
            add("요약", long(&s(r, "summary_md"), 500));
        }
        "diary" => {
            // An entry is one text under "body" (src/features/diary/template.ts).
            // Older entries keep a value per template field; the template
            // gives each key its label.
            // A template saved as text keeps its older fields under "legacy".
            let top: Vec<Value> = serde_json::from_str(&s(r, "fields_json")).unwrap_or_default();
            let labels: Vec<Value> = top
                .iter()
                .cloned()
                .chain(
                    top.iter()
                        .filter_map(|f| f["legacy"].as_array())
                        .flatten()
                        .cloned(),
                )
                .collect();
            let vals: serde_json::Map<String, Value> =
                serde_json::from_str(&s(r, "values_json")).unwrap_or_default();
            add("기분", s(r, "mood"));
            for (k, v) in vals {
                // The stars (a copy of the mood column) are already shown.
                if k == "mood" && v.is_number() {
                    continue;
                }
                let (label, max) = if k == "body" {
                    ("내용".to_string(), 1000)
                } else {
                    (
                        labels
                            .iter()
                            .find(|f| f["key"] == k.as_str())
                            .and_then(|f| f["label"].as_str())
                            .unwrap_or(&k)
                            .to_string(),
                        300,
                    )
                };
                let text = match &v {
                    Value::String(t) => rich_text(t, full),
                    Value::Bool(b) => {
                        if *b {
                            "예".into()
                        } else {
                            "아니오".into()
                        }
                    }
                    Value::Null => String::new(),
                    o => o.to_string(),
                };
                add(&label, cut(text, max));
            }
        }
        "goals" => {
            add("", s(r, "title"));
            add("상태", s(r, "status"));
            add("분류", s(r, "category"));
            add("종료", s(r, "end_date"));
            add("요약", cut(s(r, "summary"), 200));
            add("내용", long(&s(r, "body"), 300));
        }
        "daily" => {
            add("", s(r, "label"));
            add(
                "",
                if r["done"].as_i64() == Some(1) {
                    "완료".into()
                } else {
                    String::new()
                },
            );
            add("값", s(r, "value"));
            add("메모", long(&s(r, "note"), 200));
        }
        "bookings" => {
            add(
                "시간",
                format!("{} ~ {}", s(r, "start_time"), s(r, "end_time")),
            );
            add("메모", cut(s(r, "memo"), 200));
        }
        _ => {}
    }
    format!(
        "#{} {}",
        s(r, "id"),
        parts
            .into_iter()
            .filter(|p| !p.is_empty())
            .collect::<Vec<_>>()
            .join(" | ")
    )
}
