import { ymd } from "../../lib/date";

/*
 * Example alerts (made-up data, each bank's exact format) for "문구로 추가".
 * Every app is read by the same withdrawal rule (src-tauri/src/notif.rs
 * `read`); these banks are listed because their real alerts were checked.
 * Used by: features/ledger/Inbox ("문구로 추가": these banks can be picked
 * even when the app is not on the phone, and their examples filled in).
 */

/** "MM/DD HH:MM:SS" of now, as the bank writes it. */
function stamp() {
  const d = new Date();
  const p = (n: number) => String(n).padStart(2, "0");
  return `${ymd(d).slice(5).replace("-", "/")} ${p(d.getHours())}:${p(d.getMinutes())}:${p(d.getSeconds())}`;
}

export type BankPreset = {
  label: string;
  /** Example notifications [button, title, text], made-up data in the bank's format. */
  samples: () => [string, string, string][];
};

export const BANK_PRESETS: Record<string, BankPreset> = {
  "com.wooribank.smart.npib": {
    label: "우리WON뱅킹",
    samples: () => [
      ["출금 예시", "우리WON뱅킹 입출금알림", `[출금] ㈜가나상회 15,000원 1002-000-000***계좌 잔액 100,000원 ${stamp()}`],
      ["카드 대금 예시", "우리WON뱅킹 입출금알림", `[출금] 우리카드결제대금 300,000원 1002-000-000***계좌 ${stamp()}`],
      ["입금 예시", "우리WON뱅킹 입출금알림", `[입금] 홍길동 10,000원 1002-000-000***계좌 잔액 110,000원 ${stamp()}`],
    ],
  },
  "com.kakaobank.channel": {
    label: "카카오뱅크",
    samples: () => [
      ["출금 예시", "출금 12,000원", "입출금통장(1234) → 홍길동"],
      ["입금 예시", "입금 10,000원", "김철수 → 입출금통장(1234)"],
      ["광고 예시", "(광고) 이번 달 혜택 도착!", "퀴즈 풀고 캐시 받기\n\n* 문의 : 카카오뱅크 고객센터"],
    ],
  },
};
