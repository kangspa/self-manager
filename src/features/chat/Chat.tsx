import { memo, ReactNode, useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState, useSyncExternalStore } from "react";
import { Link } from "react-router-dom";
import { listen } from "@tauri-apps/api/event";
import { openUrl } from "@tauri-apps/plugin-opener";
import { api, ChatMessage, ChatSession, ChatStream, ChatTool } from "../../lib/api";
import { getPref, onPref, setPref } from "../../lib/uiPrefs";
import { useTauriEvent } from "../../lib/events";
import { useMediaQuery } from "../../lib/hooks";
import { useUnsaved } from "../../lib/unsaved";
import { confirmDialog, PageHeader, pressable, SteadyText, toast, useEscLayer } from "../../components/ui";
import { Icon } from "../../components/Icon";
// The same icon as the sidebar's 챗봇 menu (app/nav).
import chatIcon from "@material-symbols/svg-400/rounded/forum.svg?raw";
import addCommentIcon from "@material-symbols/svg-400/rounded/add_comment.svg?raw";
// Not "menu": on phones the app's own menu button (same icon) sits right beside it.
import listIcon from "@material-symbols/svg-400/rounded/history.svg?raw";
import searchIcon from "@material-symbols/svg-400/rounded/search.svg?raw";
import webIcon from "@material-symbols/svg-400/rounded/language.svg?raw";
import pageIcon from "@material-symbols/svg-400/rounded/description.svg?raw";
import toolIcon from "@material-symbols/svg-400/rounded/build.svg?raw";
import editIcon from "@material-symbols/svg-400/rounded/edit.svg?raw";
import deleteIcon from "@material-symbols/svg-400/rounded/delete.svg?raw";
import stopIcon from "@material-symbols/svg-400/rounded/stop.svg?raw";

/** A link click inside an answer: open it in the system browser, not inside the app. */
const openLink = (e: { preventDefault: () => void }, url: string) => {
  e.preventDefault();
  openUrl(url).catch(() => {});
};

// Addresses as compared here: without "#fragment" and trailing slash (as norm_url in Rust).
const normUrl = (u: string) => u.trim().split("#")[0].replace(/\/+$/, "");
/** The addresses the tools found and those in what the user wrote (see Answer). */
const urlsIn = (tools: ChatTool[], said = "") =>
  [...tools.flatMap((t) => (t.links ?? []).map((l) => l.url)), ...(said.match(/https?:\/\/[^\s<>()]+[^\s<>().,!?]/g) ?? [])].map(normUrl);

// The 챗봇 (chat) page, route /chat: ask questions about your own records,
// answered by the on-device text model (Rust, src-tauri/src/chat.rs), which can
// call tools (search the records, web search, read a page).
// Flow: submit -> send() -> api.chatSend (one Rust call that returns when the
// answer is finished) while Rust streams progress as "chat-stream" events
// (text so far, tools used, status) into `live` below. When the call returns,
// the saved messages are reloaded from Rust. Left: the list of conversations
// (sessions); right: the messages, the live answer and the input box. The app
// header shows the open conversation's title and the "새 대화" button (and,
// on phones, the button that slides the conversation list open).
// Opened by: app/App (lazy route).

// The answer being made lives outside the page: it keeps going (and is shown
// again) when the user leaves the page and comes back.
// Module-level state + a subscriber set; the page reads it through
// useSyncExternalStore (React's hook for state kept outside components).
/** fresh: started as a new conversation (its id comes with the first event). stored: the question is saved (Rust reports nothing before that). */
type Live = { session: number | null; fresh: boolean; stored: boolean; question: string; text: string; tools: ChatTool[]; status: string | null };
let live: Live | null = null;
let finished = 0; // bumps when an answer ends: the page reloads its lists
const subs = new Set<() => void>();
const setLive = (v: Live | null) => {
  live = v;
  subs.forEach((f) => f());
};
const subscribe = (f: () => void) => {
  subs.add(f);
  return () => subs.delete(f);
};
// Registered once when this module first loads (it is never removed). Events
// arriving when no answer is running are ignored.
listen<ChatStream>("chat-stream", (e) => {
  if (live) setLive({ ...live, session: e.payload.session, stored: true, text: e.payload.text, tools: e.payload.tools, status: e.payload.status });
});

// The internet switch (on by default), shared by the profile's devices.
const WEB_KEY = "chat.web";
const loadWeb = () => getPref(WEB_KEY) !== "off";

/**
 * Ask `text` in conversation `session` (null = start a new one), with or
 * without web tools. Sets `live` for the duration and clears it at the end.
 * Returns the conversation id (on an error, the one the stream reported, if
 * any) so the caller can switch to it, and whether the question was stored;
 * errors are shown as a toast.
 */
async function send(session: number | null, text: string, web: boolean): Promise<{ session: number | null; stored: boolean }> {
  setLive({ session, fresh: session === null, stored: false, question: text, text: "", tools: [], status: "보내는 중" });
  try {
    const r = await api.chatSend(session, text, web);
    return { session: r.session, stored: true };
  } catch (e) {
    toast(String(e), "error");
    // Refused before it was saved, while an answer from before a reload of the
    // page goes on: the events so far were that one's (chat.rs `begin`).
    if (String(e).includes("다른 답변을 만드는 중입니다")) return { session, stored: false };
    return { session: live?.session ?? session, stored: !!live?.stored };
  } finally {
    finished++;
    setLive(null);
  }
}

/** A mouse or trackpad (desktop), not a finger: Enter sends, and picking a conversation focuses the input. */
const finePointer = () => window.matchMedia("(pointer: fine)").matches;

/** Icon (Material Symbol SVG) per tool name the model can call (names as in the Rust chat module). */
const TOOL_ICON: Record<string, string> = { search_records: searchIcon, web_search: webIcon, fetch_page: pageIcon };

/** Example questions shown on an empty conversation (click to send). */
const EXAMPLES = ["이번 달 가계부 지출 합계 알려줘", "이번 주 일정 정리해줘", "최근 업무 기록 요약해줘", "아이작 게임 언제 얼마에 샀지?"];

/**
 * Answer text: the small markdown subset models write, links clickable.
 * Handled line by line: "# heading", "- item" / "1. item" (runs of them form
 * one list), blank lines, paragraphs; inside a line **bold**, *italic*,
 * [text](url) and bare URLs. Links open in the system browser, not the app.
 * Builds React elements directly (no HTML string), so model text can never
 * inject markup.
 * A page the model read can make it write a link whose address carries the
 * user's records away. So a [text](url) says where it goes: the site for an
 * address in `known` (urlsIn: found by a search, or given by the user), the
 * whole address for any other.
 * memo, like Tools and Sources: each key typed and each streamed piece redraws
 * the page, and must not parse every answer of the conversation again.
 */
const Answer = memo(function Answer({ text, known }: { text: string; known: Set<string> }) {
  const out: ReactNode[] = [];
  let list: ReactNode[] = [];
  // Close the list being collected (if any) and add it to the output.
  const flush = () => {
    if (list.length) out.push(<ul key={`u${out.length}`}>{list}</ul>);
    list = [];
  };
  // One line's inline formatting. Splitting with a capturing regex keeps the
  // matched pieces (bold, italic, link, URL) in the result between plain text;
  // a bare URL's trailing punctuation is left out of the link.
  const inline = (s: string, key: string): ReactNode[] =>
    s.split(/(\*\*[^*]+\*\*|\*[^*\s][^*]*\*|\[[^\]]+\]\(https?:\/\/[^)\s]+\)|https?:\/\/[^\s<>()]+[^\s<>().,!?])/g).map((p, i) => {
      const k = `${key}-${i}`;
      if (p.startsWith("**") && p.endsWith("**")) return <b key={k}>{p.slice(2, -2)}</b>;
      if (p.length > 2 && p.startsWith("*") && p.endsWith("*")) return <i key={k}>{p.slice(1, -1)}</i>;
      const md = p.match(/^\[([^\]]+)\]\((https?:\/\/[^)\s]+)\)$/);
      const url = md ? md[2] : /^https?:\/\//.test(p) ? p : null;
      if (url)
        return (
          <a key={k} href={url} title={url} onClick={(e) => openLink(e, url)}>
            {!md || normUrl(md[1]) === normUrl(url) ? url : known.has(normUrl(url)) ? <>{md[1]} <span className="faint">· {url.split("/")[2]}</span></> : `${md[1]} (${url})`}
          </a>
        );
      return p;
    });
  text.split("\n").forEach((l, i) => {
    const t = l.trimEnd();
    let m: RegExpMatchArray | null;
    if ((m = t.match(/^#{1,4}\s+(.*)/))) {
      flush();
      out.push(<h4 key={i}>{inline(m[1], `h${i}`)}</h4>);
    } else if ((m = t.match(/^\s*(?:[-*•]|\d+[.)])\s+(.*)/))) {
      list.push(<li key={i}>{inline(m[1], `l${i}`)}</li>);
    } else if (!t.trim()) {
      flush();
    } else {
      flush();
      out.push(<p key={i}>{inline(t, `p${i}`)}</p>);
    }
  });
  flush();
  return <div className="chat-md">{out}</div>;
});

/** Chips for the tools the model used for an answer (marked when one failed). */
const Tools = memo(function Tools({ tools }: { tools: ChatTool[] }) {
  if (!tools.length) return null;
  return (
    <div className="chat-tools">
      {tools.map((t, i) => (
        <span key={i} className={`chat-tool ${t.note === "실패" ? "bad" : ""}`}>
          <Icon svg={TOOL_ICON[t.name] ?? toolIcon} /> {t.label}
          {t.note ? <span className="faint"> · {t.note}</span> : null}
        </span>
      ))}
    </div>
  );
});

/** Pages the answer's web search found or read: links to check it against (first 5, duplicates dropped, labelled by host). */
const Sources = memo(function Sources({ tools }: { tools: ChatTool[] }) {
  const links = tools.flatMap((t) => t.links ?? []).filter((l, i, all) => all.findIndex((x) => x.url === l.url) === i);
  if (!links.length) return null;
  return (
    <div className="chat-sources">
      <span className="faint small">출처</span>
      {links.slice(0, 5).map((l) => (
        <a key={l.url} href={l.url} title={l.url} onClick={(e) => openLink(e, l.url)}>
          {l.title || l.url.split("/")[2]} <span className="faint">· {l.url.split("/")[2]}</span>
        </a>
      ))}
    </div>
  );
});

/**
 * One conversation in the side list: click to open, the pencil to rename in
 * place (Enter or leaving the box saves, Escape cancels), the bin to delete
 * after asking.
 * `onChanged` lets the page reload the list afterwards.
 */
function SessionItem({ s, on, onPick, onChanged }: { s: ChatSession; on: boolean; onPick: () => void; onChanged: () => void }) {
  const [edit, setEdit] = useState<string | null>(null);
  useEscLayer(edit !== null, () => setEdit(null));
  const save = async () => {
    if (edit !== null && edit.trim() !== s.title) await api.chatRename(s.id, edit).catch((e) => toast(String(e), "error"));
    setEdit(null);
    onChanged();
  };
  const remove = async () => {
    if (!(await confirmDialog(`'${s.title}' 대화를 지울까요?`, true))) return;
    await api.chatDelete(s.id).then(onChanged, (e) => toast(String(e), "error"));
  };
  if (edit !== null)
    return (
      <div className="chat-session on">
        <input autoFocus aria-label="대화 이름" value={edit} onChange={(e) => setEdit(e.target.value)} onBlur={save} onKeyDown={(e) => { if (e.key === "Enter") save(); }} />
      </div>
    );
  return (
    <div className={`chat-session ${on ? "on" : ""}`} {...pressable(onPick)} aria-current={on || undefined} title={s.title}>
      <span className="grow ellipsis">{s.title}</span>
      <button className="icon-btn sm" aria-label="이름 바꾸기" title="이름 바꾸기" onClick={(e) => { e.stopPropagation(); setEdit(s.title); }}><Icon svg={editIcon} size={16} /></button>
      <button className="icon-btn sm" aria-label="삭제" title="삭제" onClick={(e) => { e.stopPropagation(); remove(); }}><Icon svg={deleteIcon} size={16} /></button>
    </div>
  );
}

/**
 * The chat page. `cur` is the answer in progress (from `live`), `shown` that
 * one or the one that just ended, until its saved messages are loaded, `sid` the
 * conversation on screen (null = a new, not yet created one), `msgs` its saved
 * messages. Only one answer runs at a time, in whichever conversation it was
 * sent from; the page shows it live only when that conversation is on screen.
 */
export default function Chat() {
  const cur = useSyncExternalStore(subscribe, () => live);
  const [sessions, setSessions] = useState<ChatSession[]>([]);
  // The list was read once: only then can it be called empty.
  const [listed, setListed] = useState(false);
  const [sid, setSid] = useState<number | null>(null);
  const [msgs, setMsgs] = useState<ChatMessage[]>([]);
  // The conversation whose messages could not be read: it must not look empty.
  const [unread, setUnread] = useState<number | null>(null);
  const [draft, setDraft] = useState("");
  useUnsaved(!!draft.trim());
  // Phone layout: whether the conversation list is slid open.
  const [listOpen, setListOpen] = useState(false);
  // Wider (a phone on its side) the list always stands there: nothing to close.
  const narrow = useMediaQuery("(max-width: 760px)");
  useEscLayer(listOpen && narrow, () => setListOpen(false));
  // Whether the chosen text model is installed ("none" shows a notice; null = unknown).
  const [model, setModel] = useState<"ok" | "none" | null>(null);
  const [web, setWebState] = useState(loadWeb);
  // The button shows a state only once the app has taken it: "꺼짐" on
  // screen means no further request can leave.
  const [webBusy, setWebBusy] = useState(false);
  const setWeb = async (on: boolean) => {
    // One change at a time: a click waits for the one before it to be taken.
    setWebBusy(true);
    try {
      await api.chatSetWeb(on);
    } catch (e) {
      toast(String(e), "error");
      return;
    } finally {
      setWebBusy(false);
    }
    setWebState(on);
    setPref(WEB_KEY, on ? "on" : "off");
  };
  // The app starts with the switch on; tell it what this device chose.
  useEffect(() => {
    api.chatSetWeb(loadWeb()).catch(() => {});
    // Switched on another device: follow it here too.
    return onPref((k) => {
      if (k !== WEB_KEY && k !== "*") return;
      setWebState(loadWeb());
      api.chatSetWeb(loadWeb()).catch(() => {});
    });
  }, []);
  const logRef = useRef<HTMLDivElement>(null);
  const inputRef = useRef<HTMLTextAreaElement>(null);
  // Changes each time an answer ends; the effects below list it as a
  // dependency, so the sessions and messages are reloaded then.
  const done = useSyncExternalStore(subscribe, () => finished);
  // The `done` the messages on screen were loaded for. Until they catch up, the
  // answer that just ended stays drawn: without it the log would collapse and
  // jump for a moment between the live answer and the saved one.
  const [loadedFor, setLoadedFor] = useState(done);
  const last = useRef<Live | null>(null);
  if (cur) last.current = cur;
  const shown = cur ?? (loadedFor !== done ? last.current : null);
  // Whether the log is scrolled to its end: only then does it follow new text,
  // so it never pulls the reader away from what they scrolled up to.
  const atEnd = useRef(true);
  // Bumps whenever the user picks a conversation (or a new one): an answer
  // that ends later moves the view only if the user is still where it was sent.
  const view = useRef(0);
  // The view a new conversation was started from (it follows that one only).
  const newFrom = useRef<number | null>(null);

  // Bumps when a Drive sync brought conversations in (Rust chat_sync.rs):
  // the lists below reload then too.
  const [rev, setRev] = useState(0);
  useTauriEvent("chat-synced", () => setRev((r) => r + 1));

  // Also leaves a conversation that is gone (deleted here or on another
  // device), unless an answer is still being made in it.
  const loadSessions = useCallback(
    () =>
      api
        .chatSessions()
        .then((list) => {
          // The database puts the conversation written to last on top. While the
          // page is open the rows keep their places (only new ones join, on top),
          // so sending a message never moves the list; the next visit re-sorts it.
          setSessions((old) => {
            const place = new Map(old.map((s, i) => [s.id, i]));
            return [...list].sort((a, b) => (place.get(a.id) ?? -1) - (place.get(b.id) ?? -1));
          });
          setSid((s) => (s !== null && !list.some((x) => x.id === s) && live?.session !== s ? null : s));
          setListed(true);
        })
        .catch((e) => toast(String(e), "error")),
    [],
  );
  useEffect(() => {
    loadSessions();
  }, [loadSessions, done, rev]);
  // Back on the page while an answer is being made: show that conversation.
  useEffect(() => {
    if (live?.session != null) setSid(live.session);
    else if (live?.fresh) newFrom.current = view.current;
  }, []);
  // Follow the session a new conversation got once it is created.
  useEffect(() => {
    if (cur?.fresh && cur.session != null && sid === null && newFrom.current === view.current) setSid(cur.session);
  }, [cur?.session, sid]);
  // Load the open conversation's messages (again after each answer and sync).
  // A reply that arrives after another load started is dropped, so a slow
  // load of the conversation left behind never replaces the one now open.
  useEffect(() => {
    // The messages and "up to date with `done`" change in one draw.
    const put = (m: ChatMessage[]) => {
      setMsgs(m);
      setLoadedFor(done);
    };
    if (sid === null) return put([]);
    let stale = false;
    api
      .chatMessages(sid)
      .then((m) => {
        if (stale) return;
        put(m);
        setUnread(null);
      })
      .catch(() => {
        if (stale) return;
        put([]);
        setUnread(sid);
      });
    return () => {
      stale = true;
    };
  }, [sid, done, rev]);
  // Is the text model chosen in this device's settings downloaded?
  useEffect(() => {
    Promise.all([api.deviceSettings(), api.models()])
      .then(([d, ms]) => setModel(ms.some((m) => m.kind === "llm" && m.installed && m.file === d.llm.model) ? "ok" : "none"))
      .catch(() => setModel(null));
  }, []);
  // Keep the newest text in view, unless the reader has scrolled up. A layout
  // effect: with a gap between new text and this scroll, the scroll event of the
  // one before would find the log away from its end and stop following.
  useLayoutEffect(() => {
    const el = logRef.current;
    if (el && atEnd.current) el.scrollTop = el.scrollHeight;
  }, [msgs, cur?.text, cur?.tools.length, cur?.status]);
  // The log shrinks while the input grows with a long draft (up to half the
  // screen); if the log was scrolled to the end, keep its end in view.
  useEffect(() => {
    const el = logRef.current;
    if (!el || typeof ResizeObserver === "undefined") return;
    const onScroll = () => {
      atEnd.current = el.scrollHeight - el.scrollTop - el.clientHeight < 24;
    };
    const ro = new ResizeObserver(() => {
      if (atEnd.current) el.scrollTop = el.scrollHeight;
    });
    el.addEventListener("scroll", onScroll, { passive: true });
    ro.observe(el);
    return () => {
      el.removeEventListener("scroll", onScroll);
      ro.disconnect();
    };
  }, []);

  // The addresses already seen in this conversation (see Answer).
  const known = useMemo(() => new Set(msgs.flatMap((m) => urlsIn(m.tools, m.role === "user" ? m.content : ""))), [msgs]);
  const knownNow = useMemo(() => new Set([...known, ...(shown ? urlsIn(shown.tools, shown.question) : [])]), [known, shown]);

  const running = !!cur;
  // Whether that answer belongs to the conversation on screen (for a
  // new conversation: not created yet, and sent from this same view).
  const mine = shown && (sid !== null ? shown.session === sid : shown.fresh && shown.session === null && newFrom.current === view.current);
  // Send the input (or an example question). When it ends, switch to the
  // conversation it went to, unless the user has opened another one meanwhile.
  // A question that was not stored (no model) comes back into the input; an
  // example leaves what is typed there alone.
  const submit = async (text = draft) => {
    const t = text.trim();
    if (!t || running) return;
    const typed = text === draft;
    if (typed) setDraft("");
    atEnd.current = true; // show the question just sent, wherever the log was
    const v = view.current;
    newFrom.current = sid === null ? v : null;
    const r = await send(sid, t, web);
    if (typed && !r.stored) setDraft((d) => d || text);
    // Not stored: back to where it was sent from, a new conversation (null) too. An
    // answer still running from before a page reload may have moved the view to its own.
    if (view.current === v && (r.session !== null || !r.stored)) setSid(r.session);
  };
  // Open a conversation (null = "새 대화") at its end, close the phone list, and
  // with a mouse focus the input (after this render, hence setTimeout 0). Not on
  // a touch screen: there the keyboard would slide up and push the page.
  const pick = (id: number | null) => {
    view.current++;
    atEnd.current = true;
    setSid(id);
    setListOpen(false);
    if (finePointer()) setTimeout(() => inputRef.current?.focus({ preventScroll: true }), 0);
  };

  return (
    <div className={`chat ${listOpen ? "list-open" : ""}`}>
      <PageHeader
        title="챗봇"
        icon={<Icon svg={chatIcon} />}
        // Only an open conversation's title: with none open the "새 대화" button already
        // says it. "" keeps the line's room, so the page title stays where it is.
        sub={sessions.find((s) => s.id === sid)?.title ?? ""}
        actions={
          <>
            {/* .chat-list-btn shows only on phones, where the list is a slide-over. */}
            <button className="btn chat-list-btn" aria-label="대화 목록" title="대화 목록" aria-expanded={listOpen} onClick={() => setListOpen(!listOpen)}><Icon svg={listIcon} /> <span className="btn-label">대화 목록</span></button>
            <button className="btn primary" aria-label="새 대화" title="새 대화" onClick={() => pick(null)}><Icon svg={addCommentIcon} /> <span className="btn-label">새 대화</span></button>
          </>
        }
      />
      <aside className="chat-side">
        <div className="chat-sessions">
          {sessions.map((s) => (
            <SessionItem key={s.id} s={s} on={s.id === sid} onPick={() => pick(s.id)} onChanged={loadSessions} />
          ))}
          {listed && !sessions.length && <div className="faint small" style={{ padding: 8 }}>아직 대화가 없습니다</div>}
        </div>
        <div className="faint small chat-privacy">대화는 이 프로필의 구글 드라이브(SelfManager 폴더)를 통해 다른 기기와 동기화되고, 답변은 이 기기의 AI 모델이 만듭니다. 인터넷 검색을 할 때만 검색어가 검색 서비스(DuckDuckGo 또는 Brave)로 보내지며, 입력창의 <Icon svg={webIcon} /> 버튼으로 끌 수 있습니다.</div>
      </aside>
      <section className="chat-main">
        <div className="chat-log" ref={logRef}>
          {!msgs.length && !mine && (sid !== null && unread === sid ? (
            <div className="chat-empty">대화를 읽지 못했습니다</div>
          ) : (
            <div className="chat-empty">
              <div className="chat-empty-title">무엇이든 물어보세요</div>
              <div className="faint small">가계부·일정·업무·메모 같은 내 기록을 찾아보고, 필요하면 인터넷도 검색합니다.</div>
              <div className="chat-examples">
                {EXAMPLES.map((e) => (
                  <button key={e} className="chip-btn" disabled={running} onClick={() => submit(e)}>{e}</button>
                ))}
              </div>
            </div>
          ))}
          {msgs.map((m) =>
            m.role === "user" ? (
              <div key={m.id} className="chat-msg user"><div className="chat-bubble">{m.content}</div></div>
            ) : (
              <div key={m.id} className="chat-msg bot">
                <Tools tools={m.tools} />
                <Answer text={m.content} known={known} />
                <Sources tools={m.tools} />
              </div>
            ),
          )}
          {mine && (
            <>
              {/* The question shows at once; it is in msgs only after the answer. */}
              {!(msgs[msgs.length - 1]?.role === "user" && msgs[msgs.length - 1]?.content === shown.question) && (
                <div className="chat-msg user"><div className="chat-bubble">{shown.question}</div></div>
              )}
              <div className="chat-msg bot live">
                <Tools tools={shown.tools} />
                {shown.text ? <Answer text={shown.text} known={knownNow} /> : null}
                {shown.status && <div className="faint small chat-status"><span className="chat-dots" /> {shown.status}</div>}
              </div>
            </>
          )}
          {/* Last in the log: it is known a moment after the page opens, and above
              the examples it would push them down under the pointer. */}
          {model === "none" && (
            <div className="card chat-notice">
              챗봇은 이 기기의 텍스트 AI 모델로 답합니다. <Link to="/settings#ai" className="nowrap">설정 › AI 모델</Link>에서 텍스트 모델(예: Qwen3.5 2B)을 내려받고 선택해 주세요.
            </div>
          )}
        </div>
        {/* The input on the left; on the right the web search toggle stacked
            above the send button. The row stretches the input to the height of
            that button column (its minimum); typing grows it up to half the
            screen (styles.css), then it scrolls inside. */}
        <div className="chat-input">
          {/* Enter sends only with a mouse/trackpad (desktop); on a touch screen it adds a line. `isComposing` skips the Enter that finishes a Korean IME syllable. */}
          <textarea
            ref={inputRef}
            aria-label="메시지"
            rows={1}
            value={draft}
            placeholder={running ? "답변을 만드는 중…" : finePointer() ? "메시지 입력 (Enter 보내기, Shift+Enter 줄바꿈)" : "메시지 입력"}
            onChange={(e) => setDraft(e.target.value)}
            onKeyDown={(e) => {
              if (e.key === "Enter" && !e.shiftKey && !e.nativeEvent.isComposing && finePointer()) {
                e.preventDefault();
                submit();
              }
            }}
          />
          <div className="chat-input-btns">
            <button
              className={`btn chat-web ${web ? "on" : ""}`}
              aria-pressed={web}
              aria-label="인터넷 검색"
              disabled={webBusy}
              title={web ? "인터넷 검색 켜짐: 필요하면 검색·페이지 읽기를 합니다" : "인터넷 검색 꺼짐: 이 기기 안의 기록만 봅니다"}
              onClick={() => setWeb(!web)}
            >
              <Icon svg={webIcon} /><span className="chat-web-label"><SteadyText sizes={["검색 켬", "검색 끔"]}>{web ? "검색 켬" : "검색 끔"}</SteadyText></span>
            </button>
            {running ? (
              <button className="btn" onClick={() => api.chatCancel()}><Icon svg={stopIcon} /> 멈추기</button>
            ) : (
              <button className="btn primary" disabled={!draft.trim()} onClick={() => submit()}>보내기</button>
            )}
          </div>
        </div>
      </section>
    </div>
  );
}
