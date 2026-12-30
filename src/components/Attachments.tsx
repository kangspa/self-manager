import { useCallback, useEffect, useRef, useState } from "react";
import { convertFileSrc } from "@tauri-apps/api/core";
import { api, Attachment, db, onChange, Table } from "../lib/api";
import { useUnsaved } from "../lib/unsaved";
import { isAndroid } from "../lib/platform";
import { insertIntoText, richFileIds } from "../lib/rich";
import { confirmDialog, Modal, run, toast } from "./ui";
import { Icon } from "./Icon";
import imageIcon from "@material-symbols/svg-400/rounded/image.svg?raw";
import movieIcon from "@material-symbols/svg-400/rounded/movie.svg?raw";
import micIcon from "@material-symbols/svg-400/rounded/mic.svg?raw";
import pdfIcon from "@material-symbols/svg-400/rounded/picture_as_pdf.svg?raw";
import fileIcon from "@material-symbols/svg-400/rounded/draft.svg?raw";
import moreIcon from "@material-symbols/svg-400/rounded/more_horiz.svg?raw";

/*
 * Files attached to a record (memo, diary day, expense, ...), stored and
 * synced by Rust (src-tauri/src, the attachments table + files on disk).
 * Files normally live inside the rich text (components/RichEditor); this file
 * provides:
 *   AttachmentEditor  dialog to rename / delete / choose Drive sync of one file
 *   LooseFiles        the files of a record that are NOT placed in its text
 *   saveAndOpen       what a click on a file does
 *   fmtSize, useAttachmentList  small helpers for other screens
 * A file's own bytes may be missing on this device (`local` false): then only
 * its name and sync state show.
 */

/** Bytes as "1.2GB" / "3.4MB" / "56KB" (at least 1KB). Used by: components/RichEditor, features/settings/FileSyncCard, features/work/AiNote. */
export const fmtSize = (n: number) => (n >= 1e9 ? `${(n / 1e9).toFixed(1)}GB` : n >= 1e6 ? `${(n / 1e6).toFixed(1)}MB` : `${Math.max(1, Math.round(n / 1e3))}KB`);

// How a file is previewed, from its MIME type (or a .pdf name).
const kindOf = (a: Attachment) => {
  const m = a.mime ?? "";
  if (m.startsWith("image/")) return "image";
  if (m.startsWith("video/")) return "video";
  if (m.startsWith("audio/")) return "audio";
  if (m === "application/pdf" || a.name.toLowerCase().endsWith(".pdf")) return "pdf";
  return "file";
};
// The kind's mark in front of the file name.
const ICON: Record<string, string> = { image: imageIcon, video: movieIcon, audio: micIcon, pdf: pdfIcon, file: fileIcon };

/**
 * One-line sync state, phrased from this device's point of view.
 * `tone` picks the colour (CSS class sync-ok / sync-warn / sync-muted).
 */
export function syncLabel(a: Attachment): { text: string; tone: "ok" | "warn" | "muted" } {
  if (a.downloading) return { text: "받는 중…", tone: "muted" };
  if (!a.sync) return a.local ? { text: "동기화 안 함 · 이 기기에만", tone: "muted" } : { text: "동기화되지 않음 · 다른 기기에만 있음", tone: "warn" };
  if (a.local && a.on_drive) return { text: "동기화됨", tone: "ok" };
  if (a.local) return { text: "업로드 대기", tone: "muted" };
  if (a.on_drive) return { text: "드라이브에 있음 · 다음 동기화 때 받음", tone: "muted" };
  return { text: "다른 기기에서 아직 올라오지 않음", tone: "warn" };
}

// A save dialog or a copy is under way: a double click must not start a second one.
let opening = false;

/**
 * A click on a file: a copy is saved (PC asks where, Android puts it in
 * Download) and opened in the default app; a phone without one asks which app.
 * Used by: this file, components/RichEditor (files inside the text).
 */
export async function saveAndOpen(a: Attachment) {
  if (opening) return;
  // Said before the save dialog, not after a place was picked for nothing.
  if (!a.local) return toast(`이 기기에 파일이 없습니다 (${syncLabel(a).text})`, "error");
  opening = true;
  try {
    const at = await run(() => api.attExport(a, true));
    if (at) toast(`저장했습니다: ${at}`, "ok");
  } finally {
    opening = false;
  }
}

// The attachments of record ownerTable:ownerId, re-read when any attachment
// changes. No record yet (ownerId empty) = no files.
function useAttachments(ownerTable: Table, ownerId: number | null | undefined) {
  const [items, setItems] = useState<Attachment[]>([]);
  // Only the newest request's answer counts, and none that comes after the record changed.
  const newest = useRef(0);
  const load = useCallback(async () => {
    const mine = ++newest.current;
    if (!ownerId) return setItems([]);
    try {
      const l = await api.attList(ownerTable, ownerId);
      if (mine === newest.current) setItems(l);
    } catch (e) {
      if (mine === newest.current) toast(String(e), "error");
    }
  }, [ownerTable, ownerId]);
  useEffect(() => {
    load();
    const off = onChange((t) => (t === "attachments" || t === "*") && load());
    return () => {
      newest.current++;
      off();
    };
  }, [load]);
  return { items, reload: load };
}

/**
 * Long press (touch) or right click (mouse) opens the per-file editor.
 * Returns event handlers to spread onto an element (`{...press}`). Holding
 * 500 ms fires `open`; moving the finger cancels (it is a scroll). After a
 * long press the touch-end is swallowed so it does not also count as a tap.
 */
function usePressMenu(open: () => void) {
  const timer = useRef<number | undefined>(undefined);
  const fired = useRef(false);
  return {
    onContextMenu: (e: React.MouseEvent) => {
      e.preventDefault();
      open();
    },
    onTouchStart: () => {
      fired.current = false;
      timer.current = window.setTimeout(() => {
        fired.current = true;
        navigator.vibrate?.(20);
        open();
      }, 500);
    },
    onTouchEnd: (e: React.TouchEvent) => {
      window.clearTimeout(timer.current);
      if (fired.current) e.preventDefault();
    },
    onTouchMove: () => window.clearTimeout(timer.current),
  };
}

/**
 * Dialog for one file: rename, open, delete, and its Drive sync mode
 * (auto = sync only if not bigger than `limitMb`, on, off). The sync mode is
 * saved at once; the name only on 완료 (done), and closing asks before dropping it.
 * Used by: this file, components/RichEditor (files inside the text).
 */
export function AttachmentEditor({ a, limitMb, onClose }: { a: Attachment; limitMb: number; onClose: () => void }) {
  const [name, setName] = useState(a.name);
  const box = useRef<HTMLInputElement>(null);
  const changed = !!name.trim() && name !== a.name;
  useUnsaved(changed);
  // Not `form` on the dialog: it would ask after a sync mode change too, which is already saved.
  const close = async () => {
    if (!changed || (await confirmDialog("저장하지 않은 이름이 있습니다. 닫으면 사라집니다.", true, "저장 안 하고 닫기"))) onClose();
    else box.current?.focus({ preventScroll: true });
  };
  const autoSyncs = a.size <= limitMb * 1024 * 1024;
  const setMode = (sync_mode: Attachment["sync_mode"]) => db.upsert("attachments", { id: a.id, sync_mode });
  const label = syncLabel(a);
  return (
    <Modal
      open
      onClose={() => void close()}
      title="첨부 파일"
      footer={
        <>
          <button className="btn danger" onClick={async () => { if (await confirmDialog(`'${a.name}'을(를) 삭제할까요?`, true)) { await api.attDelete(a.id); onClose(); } }}>삭제</button>
          <span className="spacer" />
          {a.local && <button className="btn" onClick={() => (isAndroid ? saveAndOpen(a) : run(() => api.attOpen(a.id)))}>열기</button>}
          <button className="btn primary" onClick={async () => { if (name.trim() && name !== a.name) await db.upsert("attachments", { id: a.id, name: name.trim() }); onClose(); }}>완료</button>
        </>
      }
    >
      <label className="field">
        <span className="field-label">이름</span>
        <input ref={box} value={name} onChange={(e) => setName(e.target.value)} />
      </label>
      <div className="kv" style={{ marginBottom: 14 }}>
        <span>크기</span><span>{fmtSize(a.size)}</span>
        <span>상태</span><span className={`sync-${label.tone}`}>{label.text}</span>
      </div>
      <div className="field-label" style={{ marginBottom: 6 }}>구글 드라이브 동기화</div>
      <div className="list">
        {([
          ["auto", `기본 설정 따르기 (${limitMb}MB 이하만) → 지금은 ${autoSyncs ? "동기화함" : "동기화 안 함"}`],
          ["on", "항상 동기화 (용량과 상관없이)"],
          ["off", "동기화 안 함 (이 기기에만 보관)"],
        ] as [Attachment["sync_mode"], string][]).map(([v, l]) => (
          <label key={v} className="list-row click" style={{ minHeight: 40 }}>
            <input type="radio" name={`sync-${a.id}`} checked={a.sync_mode === v} onChange={() => setMode(v)} />
            <span>{l}</span>
          </label>
        ))}
      </div>
      <p className="faint small">바뀐 설정은 다음 동기화 때 적용됩니다. 동기화를 끄면 드라이브의 사본은 지워지고, 이 파일이 없는 다른 기기에서는 이름만 보입니다.</p>
    </Modal>
  );
}

/**
 * One file tile: preview (image / video / audio player) when the file is on
 * this device, name, size and sync state. `onPlace` adds a "본문에 넣기"
 * (put into the text) button. Clicking an image opens it large; clicking the
 * name saves and opens the file.
 */
function Item({ a, onEdit, onPlace }: { a: Attachment; onEdit: () => void; onPlace?: () => void }) {
  const press = usePressMenu(onEdit);
  const k = kindOf(a);
  // convertFileSrc turns a local file path into a URL the WebView may load.
  const src = a.local && a.path ? convertFileSrc(a.path) : null;
  const label = syncLabel(a);
  const [big, setBig] = useState(false);
  return (
    <div className={`att ${a.local ? "" : "absent"}`} {...press} title="길게 누르거나 우클릭하면 설정">
      {src && k === "image" && <img className="att-thumb" src={src} alt={a.name} onClick={() => setBig(true)} />}
      {src && k === "video" && <video className="att-media" src={src} controls preload="metadata" />}
      {src && k === "audio" && <audio className="att-audio" src={src} controls preload="none" />}
      <div className="att-meta">
        <button className="att-open grow" title="저장하고 열기" onClick={() => saveAndOpen(a)}>
          <span className="att-icon"><Icon svg={ICON[k]} size={20} /></span>
          <span className="grow" style={{ minWidth: 0 }}>
            <span className="ellipsis att-name">{a.name}</span>
            <span className={`small sync-${label.tone}`}>{fmtSize(a.size)} · {label.text}{a.sync_mode !== "auto" && " · 개별 설정"}</span>
          </span>
        </button>
        {onPlace && <button className="btn sm" onClick={onPlace} title="커서가 있던 자리(없으면 글 끝)에 넣습니다">본문에 넣기</button>}
        <button className="icon-btn" aria-label="설정" title="설정" onClick={onEdit}><Icon svg={moreIcon} size={20} /></button>
      </div>
      {big && src && (
        <Modal open wide onClose={() => setBig(false)} title={a.name}>
          <img src={src} alt={a.name} style={{ maxWidth: "100%", display: "block", margin: "0 auto" }} />
        </Modal>
      )}
    </div>
  );
}

/**
 * Files of a record that aren't placed in its text: attached before files went
 * into the text, or left when their line was deleted. Nothing is lost; each
 * can be put into the text. Hidden when there are none.
 * `texts`: every rich-text field of the record (a file placed in any of them
 * counts as placed). "본문에 넣기" hands the file to the editor open on this
 * record (lib/rich insertIntoText).
 * Used by: the editors in features (diary, goals, ledger, memos, tasks, work).
 */
export function LooseFiles({ ownerTable, ownerId, texts, hideRoles = ["audio"] }: { ownerTable: Table; ownerId: number | null | undefined; texts: (string | null | undefined)[]; hideRoles?: string[] }) {
  const { items } = useAttachments(ownerTable, ownerId);
  const [edit, setEdit] = useState<number | null>(null);
  const [limit, setLimit] = useState(10);
  useEffect(() => {
    api.attSummary().then((s) => setLimit(s.limit_mb)).catch(() => {});
  }, [items.length]);
  // No files: nothing to compare, so the text is not read again on every key.
  const used = new Set(items.length ? texts.flatMap((t) => richFileIds(t)) : []);
  const loose = items.filter((a) => !used.has(a.id) && !(a.role && hideRoles.includes(a.role)));
  const current = items.find((a) => a.id === edit);
  // Nothing loose: draw nothing, but keep an open editor alive (e.g. the file
  // just got placed into the text while its dialog was open).
  if (!loose.length) return current ? <AttachmentEditor a={current} limitMb={limit} onClose={() => setEdit(null)} /> : null;
  const place = (a: Attachment) => {
    if (!ownerId || !insertIntoText(ownerTable, ownerId, a)) toast("넣을 글이 열려 있지 않습니다");
  };
  return (
    <div className="section loose-files">
      <div className="section-title">
        <span>본문 밖의 첨부 파일 <span className="faint small">{loose.length}</span></span>
      </div>
      <div className="att-grid">{loose.map((a) => <Item key={a.id} a={a} onEdit={() => setEdit(a.id)} onPlace={() => place(a)} />)}</div>
      <div className="faint small" style={{ marginTop: 4 }}>글 안에 넣지 않은 파일입니다. 새 파일은 글 안에 끌어다 놓거나 붙여 넣으세요.</div>
      {current && <AttachmentEditor a={current} limitMb={limit} onClose={() => setEdit(null)} />}
    </div>
  );
}

/** The attachments of one record, kept fresh. Used by: features/work/AiNote. */
export function useAttachmentList(ownerTable: Table, ownerId: number | null | undefined) {
  return useAttachments(ownerTable, ownerId).items;
}
