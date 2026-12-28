import { useState } from "react";
import type { ResetPreview } from "../../lib/api";
import { resetApp } from "../../lib/profiles";
import { Modal } from "../../components/ui";

// The dialog behind "초기화" (GeneralSection): what happens to each account on
// this PC, then the reset itself. The work is done by lib/profiles resetApp and
// src-tauri/src/reset.rs.

/** `accounts`, `links` = what Rust says about this PC (api.resetPreview). What would be lost for good has to be ticked first. */
export default function ResetDialog({ accounts, links, onClose }: ResetPreview & { onClose: () => void }) {
  const [sure, setSure] = useState(false);
  const [error, setError] = useState("");
  const shown = accounts.filter((a) => a.logged_in || !a.empty);
  const loses = shown.some((a) => !a.logged_in || a.local_only > 0);
  const go = async () => {
    setError("");
    try {
      await resetApp(accounts.filter((a) => a.logged_in).map((a) => a.id));
    } catch (e) {
      setError(String(e).replace(/^Error: /, ""));
    }
  };
  return (
    <Modal
      open
      onClose={onClose}
      title="초기화"
      footer={
        <>
          <button className="btn" onClick={onClose}>취소</button>
          <button className="btn danger" disabled={loses && !sure} onClick={go}>초기화</button>
        </>
      }
    >
      <p style={{ marginTop: 0 }}>
        이 PC에 저장된 기록·첨부 파일·수동 저장본·설정·AI 모델을 모두 지우고, 처음 실행한 상태로 다시 엽니다. <b>구글 드라이브의 백업은 지우지 않습니다.</b>
      </p>
      {shown.length > 0 && (
        <div className="list">
          {shown.map((a) => (
            <div key={a.id} className="list-row">
              <div className="grow" style={{ minWidth: 0, overflowWrap: "anywhere" }}>
                <b>{a.email ?? "로그인하지 않은 기록"}</b>
                {a.logged_in ? (
                  <div className="small muted">드라이브에 백업한 뒤 로그아웃합니다</div>
                ) : (
                  <div className="small" style={{ color: "var(--danger)" }}>로그인되어 있지 않아 백업 없이 지워집니다</div>
                )}
                {a.logged_in && a.local_only > 0 && (
                  <div className="small" style={{ color: "var(--danger)" }}>동기화하지 않는 파일 {a.local_only.toLocaleString("ko-KR")}개는 드라이브에 없어 함께 사라집니다</div>
                )}
              </div>
            </div>
          ))}
        </div>
      )}
      {shown.some((a) => a.logged_in) && <p className="small muted">백업하지 못한 계정이 하나라도 있으면 아무것도 지우지 않고 멈춥니다.</p>}
      {links.length > 0 && (
        <div className="small" style={{ marginTop: 12, overflowWrap: "anywhere" }}>
          <span style={{ color: "var(--danger)" }}>다른 위치로 연결된 폴더나 파일은 연결만 지워지고 원본은 남습니다. 원본은 직접 지워 주세요.</span>
          {links.map((l) => <div key={l} className="muted">{l}</div>)}
        </div>
      )}
      {loses && (
        <label className="row click" style={{ marginTop: 12 }}>
          <input type="checkbox" checked={sure} onChange={(e) => setSure(e.target.checked)} />
          <span className="grow">백업되지 않는 내용이 사라지는 것을 확인했습니다</span>
        </label>
      )}
      {error && (
        <div className="notice" role="alert" style={{ marginTop: 12, overflowWrap: "anywhere" }}>
          <b style={{ color: "var(--danger)" }}>초기화하지 않았습니다. 지워진 것은 없습니다.</b>
          <div>{error}</div>
        </div>
      )}
    </Modal>
  );
}
