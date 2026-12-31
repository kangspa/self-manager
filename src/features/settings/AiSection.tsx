import { useCallback, useEffect, useState } from "react";
import { useTauriEvent } from "../../lib/events";
import { open as openDialog } from "@tauri-apps/plugin-dialog";
import { api, DeviceSettings, ModelInfo, ModelKind, SttConfig } from "../../lib/api";
import { useUnsaved } from "../../lib/unsaved";
import { confirmDialog, Field, run, toast } from "../../components/ui";
import { Icon } from "../../components/Icon";
import deleteIcon from "@material-symbols/svg-400/rounded/delete.svg?raw";

// The AI 모델 settings tab: choose, download, resume, import or delete the
// on-device models, per device (not synced; models are large files).
//   ① speech-to-text (whisper, kind "stt"): used by AI notes' 받아쓰기.
//   ② text model (GGUF LLM, kind "llm"): AI-note summaries and the chatbot.
//   ③ embedding model (GGUF, kind "embed"): optional; the chatbot's record
//      search matches words to the user's categories and finds goals, work
//      and calendar rows by meaning. No choice: Rust uses the installed one.
// Downloads run in Rust and report "model-progress" events.
// Shown by: Settings (linked from the chat page as /settings#ai).

/** Bytes as "1.3GB" (from 1 GB) or "850MB" (decimal units). */
const gb = (n: number) => (n >= 1e9 ? `${(n / 1e9).toFixed(1)}GB` : `${Math.round(n / 1e6)}MB`);

/**
 * The models of one kind: a radio to pick the one in use (installed only),
 * size and memory estimate (warned when above 70% of this device's RAM), one
 * status line (in use, installed, downloading, stopped, not downloaded: always
 * one line, so the rows and buttons stay put while a model changes state),
 * download / resume / stop / delete, plus "download from a URL" and, on PC,
 * "add from a file". `progress` = file -> 0..1 for downloads in progress;
 * `reload` re-reads the list from Rust after a change. `pick` false: no
 * radio (the embedding model is used when installed).
 */
function ModelList({ kind, models, selected, onSelect, progress, reload, android, totalRam, pick = true }: {
  kind: ModelKind; models: ModelInfo[]; selected: string; onSelect: (file: string) => void; totalRam: number;
  progress: Record<string, number>; reload: () => void; android: boolean; pick?: boolean;
}) {
  const gguf = kind !== "stt";
  const [url, setUrl] = useState("");
  useUnsaved(!!url.trim());
  // A listed model by `file`, or any model by URL `u`; resumes a partial download.
  const download = async (file?: string, u?: string) => {
    await run(() => api.modelDownload(kind, file, u), "내려받기를 마쳤습니다");
    reload();
  };
  // Delete an installed model or a half-downloaded file; a deleted model in use is unselected.
  const remove = async (m: ModelInfo) => {
    if (!(await confirmDialog(`${m.label} (${gb(m.size)})을(를) 삭제할까요?\n필요하면 다시 내려받을 수 있습니다.`, true))) return;
    await run(() => api.modelDelete(kind, m.file), "삭제했습니다");
    if (selected === m.file) onSelect("");
    reload();
  };
  const importFile = async () => {
    const path = await openDialog({ multiple: false, filters: [{ name: gguf ? "GGUF 모델" : "whisper 모델", extensions: [gguf ? "gguf" : "bin"] }] });
    if (typeof path === "string") {
      toast("모델 파일을 복사하는 중…");
      await run(() => api.modelImport(kind, path), "모델을 추가했습니다");
      reload();
    }
  };
  return (
    <>
      <div className="list" style={{ marginBottom: 10 }}>
        {models.map((m) => {
          const p = progress[m.file];
          const busy = m.downloading || p !== undefined;
          return (
            <div key={m.file} className="list-row">
              {pick && <input type="radio" name={`model-${kind}`} checked={selected === m.file} disabled={!m.installed} onChange={() => onSelect(m.file)} aria-label={`${m.label} 사용`} />}
              <div className="grow">
                <b>{m.label}</b>
                <div className="faint small">디스크 {gb(m.size)} · 실행 시 메모리 약 {gb(m.ram)} · {m.note}</div>
                {totalRam > 0 && m.ram > totalRam * 0.7 && <div className="small" style={{ color: "var(--danger)" }}>이 기기 RAM {gb(totalRam)}에서는 부족할 수 있습니다 (다른 앱이 쓰는 메모리 포함)</div>}
                <div className="row nowrap small muted" style={{ height: 22 }}>
                  {busy ? (
                    <>
                      <div className="progress grow"><div style={{ width: `${Math.round((p ?? 0) * 100)}%` }} /></div>
                      <span className="tabnum" style={{ minWidth: "4.5ch", textAlign: "right" }}>{Math.round((p ?? 0) * 100)}%</span>
                    </>
                  ) : m.installed ? (
                    !pick || selected === m.file ? <span className="badge ok" style={{ marginLeft: 0 }}>{pick ? "사용 중" : "설치됨"}</span> : "설치됨"
                  ) : (
                    <span className="ellipsis">{m.partial > 0 ? `${gb(m.partial)} 받다가 멈춤` : "받지 않음"}</span>
                  )}
                </div>
              </div>
              {/* One width for every state (이어받기 + 받던 파일 삭제 is the widest), so the text beside it never re-wraps. */}
              <div className="row nowrap" style={{ width: 116, flexShrink: 0, gap: 4, justifyContent: "flex-end" }}>
                {m.installed ? (
                  <button className="btn sm danger" onClick={() => remove(m)}>삭제</button>
                ) : busy ? (
                  <button className="btn sm" onClick={() => api.modelCancel(m.file)}>멈춤</button>
                ) : (
                  <>
                    <button className="btn sm" onClick={() => download(m.file)}>{m.partial > 0 ? "이어받기" : `받기 ${gb(m.size)}`}</button>
                    {m.partial > 0 && <button className="icon-btn" aria-label="받던 파일 삭제" title="받던 파일 삭제" onClick={() => remove(m)}><Icon svg={deleteIcon} size={20} /></button>}
                  </>
                )}
              </div>
            </div>
          );
        })}
      </div>
      <div className="row">
        <input className="grow" style={{ flexBasis: 200 }} aria-label="추가할 모델 주소" placeholder={gguf ? "다른 모델 추가: https://…/모델.gguf" : "다른 모델 추가: https://…/ggml-….bin"} value={url} onChange={(e) => setUrl(e.target.value)} />
        <div className="btn-group">
          <button className="btn" disabled={!url.trim()} onClick={() => { download(undefined, url.trim()); setUrl(""); }}>주소로 받기</button>
          {!android && <button className="btn" onClick={importFile}>파일에서 추가</button>}
        </div>
      </div>
    </>
  );
}

/**
 * The AI tab. `dev` = this device's settings from Rust (platform, RAM, chosen
 * models, total model size), `stt` = the speech-to-text options (model,
 * language, threads), `models` = every known model with its install state.
 */
export default function AiSection() {
  const [dev, setDev] = useState<DeviceSettings | null>(null);
  const [stt, setStt] = useState<SttConfig | null>(null);
  const [models, setModels] = useState<ModelInfo[]>([]);
  const [progress, setProgress] = useState<Record<string, number>>({});

  const reload = useCallback(async () => {
    // Both before anything is drawn: the cards would else appear with empty lists and grow.
    const [d, m] = await Promise.all([api.deviceSettings(), api.models()]);
    setDev(d);
    setStt(d.stt);
    setModels(m);
    // A stopped or broken-off download sends no last progress: what Rust does not download is not busy.
    setProgress((p) => Object.fromEntries(Object.entries(p).filter(([file]) => m.some((x) => x.file === file && x.downloading))));
  }, []);
  useEffect(() => {
    reload();
  }, [reload]);
  useTauriEvent<{ file: string; got: number; total: number }>("model-progress", ({ file, got, total }) => {
    // Finished (got >= total): drop the file's entry; otherwise store the fraction.
    setProgress((p) => (total && got >= total ? (({ [file]: _, ...rest }) => rest)(p) : { ...p, [file]: total ? got / total : 0 }));
  });

  // Also for a download started before this tab was left and opened again.
  useTauriEvent("model-ended", () => void reload());

  if (!dev || !stt) return <div className="empty">불러오는 중…</div>;
  const android = dev.platform === "android";
  // Shown at once, saved in the background (an error only shows a toast).
  const saveStt = (next: SttConfig) => {
    setStt(next);
    api.setStt(next).catch((e) => toast(String(e), "error"));
  };
  const selectLlm = async (file: string) => {
    await api.setLlm({ model: file });
    reload();
  };

  return (
    <div>
      <div className="notice" style={{ marginBottom: 14 }}>
        회의 받아쓰기·요약과 챗봇은 모두 <b>이 기기 안에서</b> 처리합니다. 녹음과 기록은 외부 AI 서비스로 보내지 않습니다.
        모델은 기능을 쓸 때만 내려받으면 되고, 안 쓰면 삭제해서 공간을 비울 수 있습니다. 지금 모델이 차지하는 용량: <b>{gb(dev.models_size)}</b>{dev.total_ram > 0 && <> · 이 기기 RAM <b>{gb(dev.total_ram)}</b></>}. 실행 시 메모리는 추정치입니다.
      </div>
      {!dev.ai_enabled && <div className="notice" style={{ color: "var(--danger)", marginBottom: 14 }}>이 빌드에는 온디바이스 AI가 포함되지 않았습니다.</div>}
      <div className="stack">
        <div className="card">
          <div className="section-title">① 받아쓰기 모델 (음성 → 텍스트)</div>
          <ModelList kind="stt" models={models.filter((m) => m.kind === "stt")} selected={stt.model} onSelect={(f) => saveStt({ ...stt, model: f })} progress={progress} reload={reload} android={android} totalRam={dev.total_ram} />
          <div className="grid2" style={{ gap: "0 12px", marginTop: 12 }}>
            <Field label="언어"><select value={stt.language} onChange={(e) => saveStt({ ...stt, language: e.target.value })}><option value="ko">한국어</option><option value="en">영어</option><option value="auto">자동 감지</option></select></Field>
            <Field label="CPU 스레드" hint="받아쓰기·요약 공통"><input type="number" min={1} max={32} value={stt.threads} onChange={(e) => saveStt({ ...stt, threads: Number(e.target.value) || 4 })} /></Field>
          </div>
        </div>
        <div className="card">
          <div className="section-title">② 텍스트 모델 (회의록 요약 · 챗봇)</div>
          <ModelList kind="llm" models={models.filter((m) => m.kind === "llm")} selected={dev.llm.model} onSelect={selectLlm} progress={progress} reload={reload} android={android} totalRam={dev.total_ram} />
          <p className="faint small">
            폰은 Qwen3.5 2B(1.3GB)를 권장합니다. 긴 회의는 모델이 한 번에 읽을 수 있는 길이로 나눠 정리한 뒤 합치므로, 1시간 회의는 폰에서 수십 분 걸릴 수 있습니다.
          </p>
        </div>
        <div className="card">
          <div className="section-title">③ 임베딩 모델 (챗봇 기록 검색 보조, 선택)</div>
          <ModelList kind="embed" models={models.filter((m) => m.kind === "embed")} selected="" onSelect={() => {}} pick={false} progress={progress} reload={reload} android={android} totalRam={dev.total_ram} />
          <p className="faint small">
            없어도 챗봇은 기록을 찾습니다. 받아 두면 질문의 말이 기록에 그대로 없을 때 뜻으로 찾습니다(예: "치킨" → 가계부 분류 "음식", "DB 옮긴 거" → 업무 "서버 이전 작업"). 목표·업무·일정을 처음 뜻으로 찾을 때 한 번 정리하느라 시간이 걸리고, 그 뒤로는 바뀐 기록만 다시 정리합니다.
          </p>
        </div>
      </div>
    </div>
  );
}
