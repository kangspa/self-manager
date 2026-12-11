import { ymd } from "../../lib/date";

/*
 * The banks whose real alerts were checked: each has a built-in rule of its
 * own (src-tauri/src/notif.rs `kb` / `woori` / `kakaobank`, picked by package
 * in `read`); every other app is read by the default rule (READ_RULE).
 * Here: what each bank's rule reads, in words, and example alerts (made-up
 * data, the bank's exact format) for "문구로 추가".
 * Used by: features/ledger/Inbox ("문구로 추가": these banks can be picked
 * even when the app is not on the phone, and their examples filled in),
 * features/ledger/RuleLinks (the 규칙 연결 dialog shows the bank's rule).
 */

/** "MM/DD HH:MM:SS" of now, as the bank writes it. */
function stamp() {
  const d = new Date();
  const p = (n: number) => String(n).padStart(2, "0");
  return `${ymd(d).slice(5).replace("-", "/")} ${p(d.getHours())}:${p(d.getMinutes())}:${p(d.getSeconds())}`;
}

export type BankPreset = {
  label: string;
  /** How this bank's built-in rule reads its alerts (shown in 규칙 연결). */
  rule: string;
  /** Example notifications [button, title, text], made-up data in the bank's format. */
  samples: () => [string, string, string][];
};

export const BANK_PRESETS: Record<string, BankPreset> = {
  "com.kbstar.kbbank": {
    label: "KB스타뱅킹",
    rule: "KB스타뱅킹 전용 규칙: 제목이 '출금'으로 시작하는 알림만 확인 필요에 넣습니다. 제목의 금액(예: 출금 12,000원)이 구매 금액, 내용에서 계좌번호 뒤·금액 앞의 받는 곳(끝에 붙은 출금 종류 '스마트폰출금'·'자동이체'·'전자금융'·'CMS' 등은 뺌)이 지출명, 내용의 날짜(12/01 15:05)가 구매 날짜입니다.",
    samples: () => [
      ["출금 예시", "출금 12,000원", `홍*동 ${stamp().slice(0, 11)} 123456-**-***789 가나상회 스마트폰출금 12,000 잔액100,000`],
      ["체크카드 예시", "출금 4,500원", `홍*동 ${stamp().slice(0, 11)} 123456-**-***789 다라편의점 체크카드출금 4,500 잔액95,500`],
      ["입금 예시", "입금 50,000원", `홍*동 ${stamp().slice(0, 11)} 123456-**-***789 김철수 전자금융입금 50,000 잔액150,000`],
    ],
  },
  "com.wooribank.smart.npib": {
    label: "우리WON뱅킹",
    rule: "우리WON뱅킹 전용 규칙: 내용의 '[출금]'을 읽습니다. 내용이 '[출금]'으로 시작하면 그 뒤 첫 금액(예: 15,000원)이 구매 금액, 그 사이 글이 지출명(㈜·주식회사는 뺌), 내용 끝의 날짜(12/01 15:05:00)가 구매 날짜입니다. 그렇지 않은 알림은 기본 규칙으로 읽어, 제목이 '출금'으로 시작할 때만 확인 필요에 넣습니다.",
    samples: () => [
      ["출금 예시", "우리WON뱅킹 입출금알림", `[출금] ㈜가나상회 15,000원 1002-000-000***계좌 잔액 100,000원 ${stamp()}`],
      ["카드 대금 예시", "우리WON뱅킹 입출금알림", `[출금] 우리카드결제대금 300,000원 1002-000-000***계좌 ${stamp()}`],
      ["입금 예시", "우리WON뱅킹 입출금알림", `[입금] 홍길동 10,000원 1002-000-000***계좌 잔액 110,000원 ${stamp()}`],
    ],
  },
  "com.kakaobank.channel": {
    label: "카카오뱅크",
    rule: "카카오뱅크 전용 규칙: 제목이 '출금'으로 시작하는 알림만 확인 필요에 넣습니다. 제목의 금액(예: 출금 12,000원)이 구매 금액, 내용의 '→' 뒤 받는 곳이 지출명, 알림이 온 날이 구매 날짜입니다(알림에 날짜가 없음).",
    samples: () => [
      ["출금 예시", "출금 12,000원", "입출금통장(1234) → 홍길동"],
      ["입금 예시", "입금 10,000원", "김철수 → 입출금통장(1234)"],
      ["광고 예시", "(광고) 이번 달 혜택 도착!", "퀴즈 풀고 캐시 받기\n\n* 문의 : 카카오뱅크 고객센터"],
    ],
  },
};
