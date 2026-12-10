import { addDays, dayDiff, parseYmd, WEEKDAYS, ymd } from "./date";

/*
 * Finds a schedule-like expression in free text ("내일 오후 3시 치과 예약"),
 * so a memo that reads like an appointment can be offered as a calendar event.
 * Pure and deterministic: the result depends only on the text and `now`.
 *
 * What is recognised (Korean, as people jot it down):
 *   dates   "2027-01-03", "2027.1.3", "2027년 1월 3일", "12월 15일", "12월 15일~17일",
 *           "12월 30일~2일" (into the next month), "12월 20일부터 22일까지", "12/15", "12.15", "12/15(화)",
 *           "12/15~12/17", "12/15~17"; a weekday right after a month/day date is part of it
 *           ("12월 20일 일요일", "12/20 일욜", "12월 20일 일 12시"), never a date of its own,
 *           even when it is not that day's weekday (the written date wins),
 *           "오늘", "내일", "모레", "내일모레", "글피", "3일 후", "2주 뒤",
 *           "금요일" (next such day, today included), "이번 주 금(요일)",
 *           "다음 주 월(요일)", "다다음 주 수요일", "이번 달 25일", "다음 달 5일"
 *   times   "오후 3시", "오전 10시 30분", "3시 반", "15:00", "저녁 7시", "아침 9시",
 *           "밤 10시", "새벽 5시", "점심 12시", "정오", "3pm", "10:30am", "7시 저녁",
 *           ranges "3시~5시", "3~5시", "오후 2시부터 4시", "9시에서 17:00까지" (에서 only with 까지),
 *           "14:00-15:30", "3:30~4", and a bare first hour before an end of its own ("9~오후 6시",
 *           "3~5pm", "11~1am", "10~11:30": one range, see explicitRange), a bare number after a time
 *           ("3시~4", "7pm~9", "9am~5", "10pm~2": the reading after the start);
 *           a range with a date on both sides ("12/15 14:00~12/17 17:00", "12월 15일 오후 2시부터
 *           12월 17일 오후 5시까지", "내일 3시~모레 5시", "12/20 23시~21일 1시", "내일 밤 10시~다음날
 *           새벽 2시", "22:00~익일 02:00") is one timed event from the first to the second (see
 *           crossRanges); ranges joined by a comma ("내일 3~4시, 5~6시 회의") are one event each, with
 *           the words after the last;
 *           "밤 12시", "저녁 12시", "자정", "24시", "24:00" are the midnight that ends the day:
 *           a start there is the next day's 00:00 ("내일 자정" = the day after, 00:00; "밤 12시
 *           30분" = 00:30), an end there the next day's 00:00 ("밤 10시~12시"); a range end past
 *           midnight ("23:00~01:00", "밤 11시~1시") is on the next day too (see endDate);
 *           "밤 1-5시" is the night after the day ("내일 밤 1시" = the day after, 01:00)
 *
 * A time written so it says its half of the day (오전/오후/아침/저녁/밤/새벽/점심/낮, am/pm, "09:30",
 * "15:00", 0시, 자정/정오) is taken exactly as written, start and end. Such a range end is never
 * moved by the guesses below (a moved bare hour, a morning step, an evening word): it is on the
 * next day whenever it is not after the start ("오후 3시~새벽 1시", "오후 11시~오전 7시",
 * "22:00~07:00", "15:00~14:00"), and after a 24-hour start an "HH:MM" end is 24-hour too ("19:00~10:00",
 * "20:00~12:00": the next day's noon), after one of 13:00 or later an "H:MM" end too ("21:00~7:00",
 * "14:00~3:00": the next day's 07:00 / 03:00); a zero-padded "02시" end is 02:00 (see endLiteral).
 * A bare start then takes its half from that end: the end's own half when that is before it
 * ("9~11pm": 21:00, "8시~09:30": 08:00, "5시~오후 7시": 17:00), else the reading nearest before it
 * ("9~오후 6시": 09:00, "9시~새벽 1시" and "10시~02시": 21:00 / 22:00); a bare 12 before an end in the
 * morning is the midnight that starts the next day ("12시~새벽 3시": the next day's 00:00~03:00); see
 * explicitRange. Only bare hours are guessed.
 * A written range is kept whole or not offered: a range whose end cannot be read ("오후 3시~2시",
 * "오후 11시~7시"), the same time twice ("10:00~10:00", "11시~11:00", "오후 3시~15:00", "22:00~22:00",
 * "00:00~00:00", "12시~정오"), or range marks between dates/times that were not read as one range
 * ("12/17 14:00~12/15 17:00", "내일 3시 ~ 12/20", "9시부터 근무 6시까지", "12/20 3시~21일", see
 * unreadRange), or a piece of a range left in the words ("21일~", "2-3:00", see leftoverRange) give no
 * event for that line, never one that drops or moves a written time, nor two separate events.
 * A range of days with a time ("12/15~17 오후 2시 워크숍") is no schedule: neither reading of it
 * (each day, or from the first day) is sure, and an all-day one would lose the time.
 * A title between a start and "~ end" ("내일 오후 7시 저녁 ~ 9시", "오후 3시 회의 ~ 5시까지", "12/20 오후
 * 3시 회의 ~ 12/21 오전 10시") is one range when nothing but a time (or a date and its time) and maybe
 * 까지/쯤/경 follows the "~" (see titleInRange); "3시 회의 ~ 4시 미팅" stays two plans. Ranges joined by a
 * comma: a bare later one takes the half of the day of the one before only when that puts it within 6
 * hours after it ("3시~5시, 7시~9시": 19:00~21:00; "오후 2~3시, 11~12시": 11:00~12:00), and the same
 * event twice is offered once.
 *
 * Gates (when unsure, no event; these hold whatever the wording):
 *   - Every date/time word is accounted for. Each date, time, bare "N일" and day word (다음날, 익일,
 *     이튿날, 전날, 당일) in the part of the line a guess came from is held by a guess (its date,
 *     start, end or endDate), is the old side of a move, an aside (blanked), or left out on purpose
 *     (past, repeating, cancelled, done); else that part gives no event ("12/20 3시 회의 - 21일 결과
 *     공유", "내일 3시, 4시 회의", "내일 3시 수술 전날 금식", "12월 17일 마감 3일로 연장"). Counts and
 *     lengths are no day ("3~5일", "3일간", "주 3일", "3박 4일", "1일차"). Read as dates instead: a bare
 *     "N일" or 다음날/익일/이튿날 with a time, right after a "," / ";" ("12/20 오후 3~4시, 21일 오전
 *     10~11시 교육", "12/24 7시 파티, 다음날 10시 브런치": the next item of the list, in the month of the
 *     date before / the day after it), and one moved to on a line that says it moved ("내일 3~4시
 *     회의를 다음날 5~6시로 옮김": the day after, 17:00~18:00; "회의를 12/20에서 21일 3~4시로 변경").
 *   - No long spans from guesses. A range over 24 hours is offered only with both times saying their
 *     half (오전/오후/..., 24-hour, "09시", 자정/정오) besides both dates: "12/20 22시~19일 2시",
 *     "12/30 23시~1일 2시", "12월 20일 3시 ~ 21일 4시" are none; "12/20 오후 3시~22일 오후 5시" stays.
 *     A range's 자정 / 24시 / 24:00 with a later date of its own is that date's 00:00 ("12/20 23시~12/21
 *     자정": 23:00~00:00, one hour), unlike a lone "내일 자정" (the midnight that ends 내일).
 *
 * Rules that keep false alarms down:
 *   - A time alone ("3시에 전화") is never a schedule: a date is required.
 *   - "오늘" counts only with a time. The other relative days, weekdays, "N일 후"
 *     and the "12/15" / "12.15" forms count with a time, a schedule word in the
 *     same line (약속, 회의, 예약, 치과, ...), "까지" right after the date, or
 *     (for 12/15) a weekday in brackets. "12.15" in mid-sentence ("점수 4.5")
 *     needs a time or a weekday. "12월 15일" and dates with a year count on their own.
 *   - A "4/5" next to a score word ("점수 4/5", "2/3 처리") or already past this
 *     year (so next year's, over two months away: "회의 참석 4/5" in December)
 *     needs a time or a "(월)": such numbers are more often fractions.
 *   - Past or repeating days are no dates: "지난주 금요일", "저번 월요일", "지난달 5일",
 *     "작년 12월 3일", "월요일마다", "매주 월요일". "3일 후" must end there ("3일 후기",
 *     "5일 후배" are not). Schedule words must be whole ("회의록", "이사님" do not count).
 *   - URLs and file names ("2026-12-15.pdf", "스크린샷 2026-12-24 오후 3.15.png") are
 *     ignored; "12/15" must stand alone (not "1/2/3", "v1.2", "12/15/2026", "12/15.pdf"),
 *     and a fraction or decimal followed by a unit ("1/2 컵", "1.5kg", "3.5배") is not a date.
 *     Prices ("12,000원"), phone numbers and versions ("0.3.5") never match.
 *   - The year: a date without one is this year's if still ahead, else next
 *     year's when that is within about six months (written in December,
 *     "1월 5일" is next January); otherwise it is about the past and ignored.
 *     A date with a year in the past, a weekday of this week already gone, or
 *     a time today that already started, is ignored too.
 *   - A bare hour without 오전/오후: 1-6 is afternoon, 7-11 morning, 12 noon
 *     ("3시" = 15:00). The same for "3:00", but "03:00" and "15:00" are taken as written.
 *     (Before a range end that says its half, the end decides: see above.)
 *     A bare 7-11 is evening when an evening word stands right next to it, as a whole
 *     word ("7시 파티", "8시 영화 약속", "회식 8시", "8시에 영화", "8시 송년회", "8시 뮤지컬",
 *     "7시 연극", "9시에 한잔", "9시 술 한잔", "9시 야경"; not "9시 회의 후 회식", "10시 영화관
 *     알바", "10시 공연 예매 오픈", "9시 커피 한잔"), unless a morning word is in its part
 *     ("8시 영화 조조"). One word may stand between when it says who with ("8시 친구랑 저녁",
 *     "9시 동기들이랑 한잔") or names the party ("7시 크리스마스 파티", "8시 팀 회식", "7시 가족
 *     외식"), two when they name a party ("8시 크리스마스 이브 디너"), but not a schedule word
 *     or a step before it ("9시 치과 저녁엔 쉬기", "10시 퇴근 후 회식", "11시 점심 회식", "9시
 *     은행 들렀다 회식"). After the evening word, a last word is where or who ("8시 송년회
 *     강남", "7시 파티 홍대") unless it is work done about it ("파티 준비", "공연 예매", "회식
 *     장소 예약").
 *     The end of the day's work right before it is evening too ("퇴근 후 7시", "퇴근하고 7시",
 *     "일 끝나고 8시", "학원/수업 끝나고 9시"; after it, "6시 퇴근 후 헬스", it says nothing), and
 *     so is a place for a night out right after it with nothing after but a booking ("8시
 *     고깃집 예약 (6명)", "9시 횟집"; not "10시 술집 사장님 미팅").
 *     The memo's own title (opts.fallback) counts too, for a line of the memo that says
 *     nothing but where (place words and numbers only: "강남역 3번 출구", "회사 앞") or
 *     nothing at all besides its date/time: under the title "회식" (or "송년회", "저녁 약속"),
 *     "금요일 7시 강남역 3번 출구" is 회식 at 19:00; so does a gathering's title ("동기 모임",
 *     "동창회", "친구 약속"; not a daytime one: "스터디 모임", "골프 약속"). Such a line also takes the title as its
 *     title whenever the title has a schedule word ("치과" over "금요일 3시 강남역 2번 출구");
 *     not a title with a date of its own, a cancelled one, or one about work for an evening
 *     plan ("회식 장소 예약"). A line with words of its own keeps them ("보고서 정리").
 *     A bare 1-6 is morning with a morning word right after it ("6시 기상", "5시 반 새벽 기도").
 *   - Only a start time: the end is one hour later. No time: an all-day event.
 *   - Off or done is no schedule: a date whose part says it is cancelled or not gone to
 *     ("내일 회의 취소", "취소됨", "캔슬", "안 감", "안 가", "없어짐", "파토(남)", "불참", "(불참)",
 *     "못 감", "못 가게 됨"; not "취소 수수료", "취소표", "불참 사유서", "불참 신청", "안 가도 됨"),
 *     and a done to-do ("[x] 12/15 보고서 제출", "✅ ...", "✔ ..."; "☑" and "✓" are plain list
 *     marks). Done marks elsewhere count for their own date's part only (see doneMark): struck
 *     through ("~~내일 3시 치과~~"), "(완료)" / "[끝]" / "【완료】", a "완료:" / "완료 -" label at
 *     its start, or at the end "✔", "✅", a check mark with a done word ("세탁소 ✓ 찾음"), or
 *     "완료" / "끝" as a word ("치과 완료", "치과 - 완료", "완료됨", "끝남"): "내일 3시 치과 (완료),
 *     모레 4시 회의" is only the 회의. Not inside a word ("12/20까지 보고서 완료하기", "내일 3시
 *     완료 보고 회의"), nor a bare last "완료" after a "까지" ("12/20까지 프로젝트 완료": the goal).
 *     A memo title that says so ("치과 취소", "치과 (취소)", "회식 취소", "송년회 (취소됨)") takes its
 *     lines along: a line without a schedule word or a task of its own ("12/22 7시 을지로") is no
 *     schedule; "금요일 7시 팀장님 면담", "내일 3시 보고서 정리" still are (see OWN_PLAN).
 *     Been and done is done too: a "다녀옴:" / "했음:" label at the start, or "다녀옴", "갔다옴"
 *     as the last word ("오늘 2시 병원 다녀옴"), and "했음", "끝냄" as the last word on a date that
 *     is today or past ("오늘 3시 회의 했음"; not "치과 예약 했음", booked). On a later date 했음/끝냄
 *     says it was arranged or prepared ("토요일 1시 결혼식 참석 했음", "내일 3시 회의 준비 끝냄",
 *     "미팅 일정 잡음, 확인 했음"): a schedule, without that tail in its title.
 *   - Put off with no new date or time: "12/22 7시 모임 다음으로 미룸", "회의 연기", "(연기)",
 *     "회의 보류", "회의 나중에", "추후 진행", "미뤄짐" (see POSTPONED), also with a side clause after
 *     ("회의 연기, 날짜는 추후", "회의 보류; 나머지는 다음으로"), but a clause after it with a time and
 *     words of its own is a plan of its own ("회의 연기, 대신 4시 미팅": 16:00 미팅; "회의 보류, 2시
 *     회의는 진행": 14:00 회의; also after a cancel); not a 연기 right after a time with no schedule
 *     word before it, which is acting ("내일 3시 연기, 노래 레슨"); not "연기 신청", "연기 수업",
 *     "장소 추후 공지", nor a move to a new date ("내일 회의 모레로 연기"), nor a plan once put off
 *     and now on ("미뤘던 건강검진 내일 9시", "미뤄둔 치과", "연기됐던 회의", "미뤄진 회의", "연기된
 *     회의", "미룬 회의": not in the title), nor only if ("미뤄지면 연락"), nor a 보류/나중에/다음으로/
 *     추후 about something else, after a comma, colon or bracket with other words ("회의, 자세한 건
 *     나중에", "(안건 보류)", "안건: 예산 보류", "면접 (결과 발표는 추후)", the last one's bracket not in
 *     the title) or such a subject ("결과는 추후", "2차는 다음으로"; see postponed).
 *   - Secrets are never copied into a calendar that may sync elsewhere. A dated line with a
 *     sensitive word (비밀번호, 비번, 패스워드, password, pw, pwd, passcode, 암호, PIN, 핀번호, 계좌,
 *     카드번호, 주민번호, OTP, 인증번호, API key, token with a value, ...; see hasSensitive) is no
 *     schedule ("내일 3시 은행 비번 abcd", "와이파이 pw qwerty", "비번은 abc"), unless an errand about it
 *     comes right after the word (개설, 해지, 변경, 바꾸러, 분실, 발급, 확인, 수령, 신청, 이체, 초기화,
 *     재설정, 찾기, 등록, 만들기, 갱신, 정지; a particle and a 1-3 digit count may stand between:
 *     "계좌 개설하러 내일 3시 은행", "내일 10시 계좌 확인 2건", "OTP 1개 수령"), and even then not with
 *     digits besides its date/time and counts ("계좌 이체 110-123-456789"), nor with a written date
 *     after the word ("비번 바꾸기 12월 15일"; see secretIn). A dated line with a secret by its shape
 *     (a resident or card number, an account number after a bank's name, a door code "현관 1234#", a
 *     URL with "?pwd=" / "?apikey=" ...) is none too. A memo with anything sensitive anywhere, its
 *     title included, lends no title: a line with nothing but its date is "메모 일정", not the memo
 *     title nor another line ("비번\nabcd1234\n내일 3시"). (The memo offer never sends the memo body.)
 *   - An aside about a day away from the date, in brackets ("9시 건강검진 (전날 저녁 9시부터 금식)",
 *     "(당일 1시 도착)") or a time right after 전날/다음날/이틀 전 ("수술, 전날 9시부터 금식"),
 *     is no event and not in the title (not 다음날 / 익일 / 이튿날 right after a range mark: the end of the
 *     range, "내일 밤 10시~다음날 새벽 2시"; nor after a "," / ";" or on a moved line: a date, see Gates). A step before the day's plan ("6시 기상 후 7시 비행기",
 *     "알람 후", "출발 준비 후", "기상하고") is no event when another time on the line has words of its
 *     own ("6시 기상 후 7시 운동"); a bare 1-6 after a morning step (기상/알람, or at 새벽) is morning
 *     when the step is at 03:00 or later (기상/알람; another step at 새벽: 04:00), or says 새벽/오전
 *     ("3시 기상 후 4시 출발": 04:00; "5시 기상 후 6시 출발", "새벽 5시 알람 후 6시 출발": 06:00 출발;
 *     "1시 기상 후 2시 점심": 14:00 점심).
 *
 * The title is the line the date is on, without the date/time words, the
 * particles left behind ("에", "까지", "은", "도", ...) and list marks ("- ", "[ ] ",
 * "#", "→"). With more than one schedule on a line ("내일 3시 회의 / 금요일 4시 치과",
 * "출발 12/20 도착 12/22"), each takes only its own part of the line (see regionsOf);
 * so does each further time after one date ("내일 3시 치과, 4시 회의": two events).
 * A moved schedule ("12/15 3시 → 12/20 3시 연기", "내일 3시 → 5시로 변경", "내일 회의
 * 모레로 연기", "토요일 약속 일요일로 미뤘음", "금요일 미팅 월요일로 옮겼어", "내일 2시 면접 →
 * 모레 2시", "금요일 미팅 → 월요일", "치과 12/15 → 12/18", "내일 3시 → 5시 회의", "내일 회의
 * 취소, 모레 3시로", "회의 2시 >> 3시 (내일)", "미팅 3시에서 4시 반으로 늦춰짐 (내일)", "세미나
 * 12월 17일에서 18일로 변경": a bare "18일" is in the month before it; "모레 저녁 약속 → 일요일
 * 점심으로": a meal word with 로 goes with the new date, title "약속") is only the later date/time
 * (see movesOf), its title without the arrow ("→", "->", "=>", "⇒", ">>", "▶") and the change words
 * ("시간 변경", "일정 변경됨"). A bare new hour keeps the old one's half of the day ("내일 저녁 6시
 * → 7시" is 19:00; see inheritHalf). ("12/15 → 12/20 회의" stays two days, "12/15 → 12/20"
 * none.) To-do marks ("☐ ", "✓ ", "▶ ", "TODO: ", "할일: ", and "할 일 - " / "할일 " before a date),
 * labels ("결론: ", "참고: ", "공지: ", "메모: "), URLs, a done change word at the end after a
 * schedule word ("병원 예약 변경됨"), a last "후" / "전" / "뒤" ("상담 후") and brackets around the
 * whole title ("(동기 모임)") are not in the title either.
 *
 * Used by: features/memos (offer to add an event when a memo reads like one).
 */

export type ScheduleGuess = {
  /** Event title: the line without its date/time words (max 60 chars). */
  title: string;
  /** 'YYYY-MM-DD'. */
  date: string;
  /**
   * All-day: the last day of a multi-day range ("12/15~12/17"). Timed: the day `end` is on,
   * only when that is after `date` (an end past midnight: "23:00~01:00", "밤 10시~12시", an
   * explicit end not after the start: "오후 3시~새벽 1시", "19:00~10:00", a second date in the
   * range: "12/15 14:00~12/17 17:00", or a start at 23:00 or later whose one-hour end is the
   * next day). Never set otherwise.
   */
  endDate?: string;
  /** 'HH:MM' (none when all-day). */
  start?: string;
  /**
   * 'HH:MM' on `endDate` when given, else on `date`; always after the start (one hour
   * after it unless a range was written).
   */
  end?: string;
  allDay: boolean;
  /** The date/time words as written ("내일 오후 3시"); with `title`, the key for "already seen" (scheduleKey). */
  matched: string;
};

/**
 * `fallback`: the memo's title. The event title when the line holds nothing but the date,
 * or nothing but where to meet; an evening or gathering title ("회식", "동기 모임") makes such a
 * line's bare 7-11시 evening, and a cancelled or done one ("치과 취소") makes any line without a
 * schedule word or task of its own no schedule. Never borrowed when the memo (this title or any
 * line of the text) has anything sensitive ("비번 1234", "계좌 개설", see hasSensitive).
 */
export type ScheduleOpts = { fallback?: string };

// ---------------- small helpers ----------------

const pad = (n: number) => String(n).padStart(2, "0");
/** Minutes after midnight -> 'HH:MM'. */
const hhmm = (min: number) => `${pad(Math.floor(min / 60))}:${pad(min % 60)}`;

/** A real calendar day as 'YYYY-MM-DD', or null (month 13, 2/30, ...). */
function mkDate(y: number, m: number, d: number): string | null {
  if (m < 1 || m > 12 || d < 1 || d > 31) return null;
  const dt = new Date(y, m - 1, d);
  return dt.getFullYear() === y && dt.getMonth() === m - 1 && dt.getDate() === d ? ymd(dt) : null;
}

/** A month/day without a year: this year's if not past, else next year's if within ~6 months, else null. */
function upcoming(m: number, d: number, today: string): string | null {
  const y = Number(today.slice(0, 4));
  const here = mkDate(y, m, d);
  if (here && here >= today) return here;
  const next = mkDate(y + 1, m, d);
  return next && dayDiff(today, next) <= 183 ? next : null;
}

/**
 * The last day of "12/15~17" / "12월 30일~2일": day `d` after `start`, in the same
 * month, or the next month when `d` is smaller ("30일~2일"). Undefined when that is
 * no real day or not after `start` within 60 days.
 */
function endDay(start: string, d: number): string | undefined {
  const s = parseYmd(start);
  const sameMonth = d > s.getDate();
  const first = new Date(s.getFullYear(), s.getMonth() + (sameMonth ? 0 : 1), 1);
  const end = mkDate(first.getFullYear(), first.getMonth() + 1, d);
  return end && end > start && dayDiff(start, end) <= 60 ? end : undefined;
}

// Words that make a weak date (내일, 금요일, 12/15, ...) a schedule even without a time.
// The lookaheads drop longer words that only start like one and are not an
// appointment: 회의록/회의실 (minutes, a room), 이사님 (a person), 만나서 (narration),
// 일정한 (constant), 업데이트, 병원비/진료비/출장비 (costs), ...; "일정 없음/취소" is none;
// 이사 counts as a move ("내일 이사", "이사 준비", "이사날"), not a title ("이사 보고").
const KEYWORDS =
  /약속|예약|회의(?!록|실|적|감|론)|미팅|모임|만나(?!서|보니|본|던)|만남|마감|시험(?!적|해|삼아)|면접|병원(?!비)|치과(?!비)|진료(?!비)|검진|출장(?!비)|수업(?!료)|강의(?!료|록)|강연|발표|일정(?!한|하|량|\s*(?:없|취소|무))|행사|생일|생신|기념일|결혼식|돌잔치|장례|여행|출발|도착|비행|방문|상담|제출|납부|기한|세미나|워크숍|워크샵|공연|콘서트|예매|파티|회식|스터디|레슨|(?<!업)데이트|축제|개강|종강|입학|졸업|(?<![가-힣])이사(?=\s*$|\s*[,.!)]|\s*(?:가|날|짐|업체|준비|센터|청소|회))|계약|\bmeetings?\b|\bappointments?\b/i;

// After a "1/2" or "1.5": a unit means a quantity, not a date ("1/2 컵", "1.5kg", "3/4 분기").
// A particle may follow the unit ("1/2컵을", "3/4분기에").
const UNIT_AFTER =
  /^\s*(?:컵|큰술|작은술|스푼|숟가락|티스푼|개|kg|g|mg|ml|l|cm|mm|km|m|인분|배|%|점|만|천|원|달러|리터|그램|정도|조각|장|병|잔|명|kcal|페이지|쪽|권|회|번|분기|등분|이상|이하|미만|초과|가량|씩|세트|라운드|쿼터|이닝|승|패|골|마리|시간|개월|살|층|학년)(?![a-z])(?=$|[^가-힣]|(?:에|은|는|이|가|을|를|도|만|씩|로|으로)(?![가-힣]))/i;
// After "12.15": only an end, a space, a bracket/range mark, a closing "."/"," or a particle (else it is a decimal).
// A "." or "," with a letter or digit right after is part of a name ("3.15.png"), not a closing mark.
const DOT_FOLLOW = /^(?:$|[\s(~\-–〜)]|[.,](?!\w)|에|부터|까지|쯤|경)/;
// A file name in a line ("보고서 2026-12-15.pdf", "스크린샷 2026-12-24 오후 3.15.png"): blanked out
// like a URL, so the date in it is no schedule. The date and 오전/오후 a screenshot's
// name starts with belong to it.
const FILE_EXT = "png|jpe?g|gif|bmp|webp|heic|svg|pdf|md|txt|csv|json|xml|html?|docx?|xlsx?|pptx?|hwpx?|zip|7z|rar|mp[34]|mov|avi|mkv|wav|m4a|log";
const FILE_NAME = new RegExp(
  // A screenshot's "2026-12-24 오후 3.15.07.png" / "2026-12-24 at 3.15.07 PM.png" (spaces inside) ...
  `(?<![\\w.\\-/])\\d{4}[-.]\\d{1,2}[-.]\\d{1,2}(?:\\s+(?:오전|오후|at|[ap]m)|\\s*\\d{1,2}(?:\\.\\d{2}){1,2})*\\s*\\.(?:${FILE_EXT})(?!\\w)` +
    // ... or any word ending in a file extension ("보고서.pdf", "12/15.pdf").
    `|(?<![^\\s(["'])[^\\s()[\\]"']*\\.(?:${FILE_EXT})(?!\\w)`,
  "gi",
);
// Words right next to a "4/5" that make it a score or a share, not a day ("점수 4/5", "2/3 처리").
const WEAK_BEFORE = /(?:점수|진도|참석|출석|득점|득표|정답|비율|확률|진척|달성|안건|문항|단계)\s*$/;
const WEAK_AFTER = /^\s*(?:완료|처리|결과|달성|통과|찬성|반대|득표|정답|진행률)/;
// Just before a date: it is in the past ("지난주 금요일", "저번 월요일", "지난달 5일", "작년 12월 3일").
const PAST_BEFORE = /(?:(?<![가-힣])(?:지지난|지난|저번|지난번)\s*(?:주|달|번)?|(?<![가-힣])전\s*주|(?<![가-힣])(?:작년|재작년|지난해))\s*$/;
// "(화)" / "(화요일)" written after a date: part of the date.
const PAREN_DOW = /\s*\(\s*[월화수목금토일](?:요일|욜)?\s*\)/y;
// "12월 20일 일요일", "12/20 일욜": a weekday word right after a month/day date is part of
// that date (never a date of its own, even when it is not that day's real weekday).
const WORD_DOW = new RegExp(`\\s*[월화수목금토일](?:요일|욜)(?=$|[^가-힣]|(?:${"에는|에도|에|엔|은|는|도|부터|까지|까진|이나|이면"})(?![가-힣]))`, "y");
// ... and a one-letter one when a time, a mark or the end follows ("12월 20일 일 12시").
const LETTER_DOW = new RegExp(`\\s+[월화수목금토일](?=\\s*(?:$|[,)\\]]|\\d{1,2}\\s*(?:시|:|[ap]m)|(?:오전|오후|아침|점심|저녁|밤|새벽|낮)(?![가-힣])))`, "y");
// Between two dates or two times: a range. ("에서" only with "까지" after the second one: "9시에서
// 17:00까지"; "3시에서 4시로" is a move, see movesOf.)
const RANGE_SEP = /\s*(?:~|-|–|〜|부터|에서)\s*/y;
/** Whether a RANGE_SEP match `sep` makes a range when `after` follows the second date/time. */
const sepHolds = (sep: string, after: string) => !/에서/.test(sep) || /^\s*까(?:지|진)/.test(after);
// Particles that may be glued to a date or time ("내일은", "12/15는", "3시는", "모레도",
// "내일까진"): dropped from the title with it. Longer forms first.
const PARTICLE = "에서는|에서|에는|에도|에|엔|부터는|부터|까지는|까지도|까진|까지|이나|이랑|이면|이라|랑|은|는|이|가|도|면|의|로|으로|쯤|께|경";

// Days from today of each relative day word.
const REL_DAYS: Record<string, number> = { 오늘: 0, 내일: 1, 모레: 2, 내일모레: 2, 글피: 3 };

// Time-of-day words that may stand before an hour (not when glued to a word: "알밤 3시").
const MER = "오전|오후|아침|점심|저녁|밤|새벽|낮";
// The day after, as the end of a range ("내일 밤 10시~다음날 새벽 2시", "22:00~익일 02:00"; see findDates).
const END_DAY = "다음\\s*날|익일|이튿날";
// Right after a bare day (다음날, "21일"): a time (or a range of hours) follows, maybe after 에/엔.
const TIME_AHEAD = `(?:에는|에|엔|은|는)?\\s*(?:(?:${MER})\\s*)?\\d{1,2}\\s*(?:시|:\\d{2}|[ap]\\.?m\\.?(?![a-z])|[~〜\\-–]\\s*\\d{1,2}\\s*시)`;
// Right after a bare day on a moved line: maybe its time (or range), then 로 / 으로 ("다음날 5~6시로",
// "21일 3시로", "다음날로", "4시부터 6시까지로").
const RO_AHEAD = `(?:에는|에|엔)?(?:\\s*(?:(?:${MER})\\s*)?\\d{1,2}(?::\\d{2})?\\s*(?:시|[ap]\\.?m\\.?)?(?:\\s*\\d{1,2}\\s*분|\\s*반)?\\s*(?:~|-|–|〜|부터)?)*\\s*(?:까지)?(?:으로|로)(?![가-힣])`;

// ---------------- tokens ----------------

/** A found date or time: [s, e) is its place in the line. */
type Span = { s: number; e: number };
/**
 * strength: 0 = counts only with a time ("오늘"), 1 = with a time or a schedule word, 2 = alone.
 * endWord: 다음날 / 다음 날 / 익일 / 이튿날 as the second side of a range ("내일 밤 10시~다음날 새벽
 * 2시"): the day after the date before it; only ever part of such a range (see crossRanges).
 */
type DateTok = Span & { date: string | null; endDate?: string; strength: 0 | 1 | 2; endWord?: true };
/**
 * start/end in minutes after the midnight that starts the day, DAY or more past the next one
 * (see resolveClock); amb, nextDay: see flags(); clock: the start as written; endAt: an end that
 * says its half, as written (resolveClock's minute; see explicitRange): when the start moves
 * (inheritHalf, a morning step, an evening word) the end stays there, re-read after the new start.
 */
type TimeTok = Span & { start: number; end?: number; endAt?: number; amb?: boolean; nextDay?: boolean; clock?: Clock; follow?: TimeTok; broken?: true };

/**
 * One hour as written, before choosing 오전/오후. `ambiguous` = no 오전/오후 and could be either.
 * `colon`: written "H:MM" (see explicitRange).
 */
type Clock = { h: number; m: number; mer: string; literal: boolean; colon?: true };

/** Minutes in a day: a time at or after it is on the next day (24:00 = the next day's 00:00). */
const DAY = 24 * 60;

/**
 * The minute of the day `c` means, or null when impossible ("오전 13시", "25:00").
 * The midnight that ends the day is DAY or later (see below): such a start moves to the
 * next day (see timing in findSchedules), such an end is on the next day (endDate).
 */
function resolveClock(c: Clock): number | null {
  const { h, m } = c;
  if (h > 24 || m > 59) return null;
  // "24시", "24:00", "자정", "밤 12시", "저녁 12시" are the midnight that ends the day:
  // the next day's 00:00 ("밤 12시 30분" its 00:30), kept as written (no clamping).
  if (h === 24) return m === 0 ? DAY : null;
  if (h === 12 && (c.mer === "밤" || c.mer === "저녁")) return DAY + m;
  const at = (hh: number) => (hh >= 0 && hh <= 23 ? hh * 60 + m : null);
  switch (c.mer) {
    case "오전":
    case "아침":
    case "새벽":
    case "am":
      return h > 12 ? null : at(h % 12);
    case "오후":
    case "저녁":
    case "pm":
      return h > 12 ? at(h) : at((h % 12) + 12);
    case "밤":
      // 밤 1-5시 is the small hours (12 is handled above).
      if (h === 0) return null;
      return h <= 5 ? at(h) : h < 12 ? at(h + 12) : at(h);
    case "점심":
    case "낮":
      return h >= 1 && h <= 6 ? at(h + 12) : at(h);
    default:
      // No 오전/오후: 1-6 -> afternoon, 7-11 -> morning, 12 -> noon; "03:00", "15:00" as written.
      if (c.literal || h === 0 || h > 12) return at(h);
      return at(h <= 6 ? h + 12 : h);
  }
}

/** Whether `c` could be morning or afternoon (no 오전/오후, written 1-12 without a leading zero). */
const ambiguous = (c: Clock) => !c.mer && !c.literal && c.h >= 1 && c.h <= 12;

/** The end of a range: the reading of `c` that comes after `start` (e.g. "3시~5시" -> 17:00), or null. */
function resolveEnd(c: Clock, start: number): number | null {
  if (!ambiguous(c)) {
    const v = resolveClock(c);
    return v != null && v > start ? v : null;
  }
  const options = c.h === 12 ? [12 * 60 + c.m] : [c.h * 60 + c.m, (c.h + 12) * 60 + c.m];
  return options.find((v) => v > start && v < 24 * 60) ?? null;
}

/**
 * The end of a range that runs past midnight ("밤 10시~12시", "밤 11시~1시"), as written on
 * the next day: DAY + its minute (1시 -> DAY + 60, "~12시" -> DAY, the next day's 00:00); null
 * when `c` is no such end (up to 06:00 only). Only after an evening start, so "9시~1시" (morning
 * to afternoon) is not read this way. Only a guess for a bare end: an end that says its half
 * ("23:00~01:00", "오후 3시~새벽 1시", "22:00~07:00") is kept as written, see explicitRange.
 */
function pastMidnightEnd(c: Clock, start: number): number | null {
  if (start < 18 * 60) return null;
  // "~12시" ("~12시 30분") after an evening start: midnight (00:30).
  if (c.h === 12 && (c.m === 0 || ambiguous(c))) return DAY + c.m;
  const v = ambiguous(c) ? c.h * 60 + c.m : resolveClock(c);
  return v != null && v <= 6 * 60 ? DAY + v : null;
}

/** An end `v` as written (minutes, see resolveClock) after `start`: on the next day when not after it. */
const endAfter = (v: number, start: number) => (v > start ? v : v + DAY);

/**
 * A range whose end `b` says its half of the day (not ambiguous: 오전/오후/아침/저녁/밤/새벽/점심/낮,
 * am/pm, "09:30", "15:00", 0시, "02시", 자정/정오; or an "H:MM" after a 24-hour start, see endLiteral).
 * Such an end is never guessed at: it stays as written, on the next day when it is not after the
 * start, whatever the start ("오후 3시~새벽 1시", "오후 11시~오전 7시", "22:00~07:00", "19:00~10:00",
 * "15:00~14:00"; no evening-only rule and no 06:00 cap as for a bare end, see pastMidnightEnd).
 * A bare start `a` (read as `start`) takes its half from that end: the reading in the end's own
 * half when that is before it ("9~11pm": 21:00, "3~5pm": 15:00, "8시~09:30": 08:00), else the
 * other one when that is before it ("9~오후 6시": 09:00, "11~1pm": 11:00, "5시~14시": 05:00), else
 * the end is on the next day and the start is the later reading, the one nearest before it
 * ("9시~새벽 1시": 21:00; "10시~새벽 2시" and "10시~02시" too are 22:00, not 16 hours from 10:00;
 * "11~1am": 23:00). An end at the midnight that ends the day (자정, 밤 12시, 24:00) has no half: the
 * start keeps its own reading there ("11시~자정 공부": 11:00). A bare 12 is noon, or, before an end
 * in the morning, the midnight that starts the next day ("12시~새벽 3시" = the next day's 00:00~03:00,
 * like "밤 12시~03:00"; "12시~오후 3시" stays 12:00~15:00).
 * [start, end] in minutes (end DAY or more: on the next day), or null when `b` is no time ("오전 13시").
 */
function explicitRange(a: Clock, start: number, b: Clock): [number, number] | null {
  const v = resolveClock(b);
  if (v == null) return null;
  if (ambiguous(a) && a.h === 12) {
    // (Not "12:00~03:00": "12:00" in 24-hour form is noon.)
    if (!a.colon && v > a.m && v < 12 * 60) start = DAY + a.m;
  } else if (ambiguous(a) && v < DAY) {
    const am = a.h * 60 + a.m, pm = am + 12 * 60;
    const [same, other] = v >= 12 * 60 ? [pm, am] : [am, pm];
    start = same < v ? same : other < v ? other : pm;
  }
  return [start, endAfter(v, start)];
}

/**
 * Whether "a~b" is no range anyone means: the same time twice ("10:00~10:00", "11시~11:00",
 * "오후 3시~오후 3시", "오후 3시~15:00", "22:00~22:00", "00:00~00:00", "3~3시"). Two bare hours
 * count when written alike; otherwise both must say their half and read the same.
 */
const degenerate = (a: Clock, b: Clock) =>
  a.m === b.m && ambiguous(a) === ambiguous(b) && (ambiguous(a) ? a.h === b.h : resolveClock(a) === resolveClock(b));

/**
 * A range "a~b" with `a` read as `start`: the start (a bare one may take its half from an end
 * that says its own, see explicitRange) and the end (DAY or more: on the next day; endAt: an end
 * that says its half, as written). `broken`: the end was written but cannot be read as one
 * ("오후 3시~2시", "오후 11시~7시", "오후 3시~오전 13시") or is the start again (see degenerate):
 * such a line gives no event, rather than one that loses the written end.
 */
function readRange(a: Clock, start: number, b: Clock): { start: number; end?: number; endAt?: number; broken?: true } {
  if (degenerate(a, b)) return { start, broken: true };
  if (!ambiguous(b)) {
    const fixed = explicitRange(a, start, b);
    // (A whole day or more is the start again: "12시~정오".)
    return fixed && fixed[1] - fixed[0] < DAY ? { start: fixed[0], end: fixed[1], endAt: resolveClock(b)! } : { start, broken: true };
  }
  let to = resolveEnd(b, start);
  // "5시~2시": a bare start read as afternoon may have to be morning.
  if (to == null && ambiguous(a) && a.h < 12) {
    const morning = a.h * 60 + a.m;
    const v = resolveClock(b);
    if (v != null && v > morning) {
      start = morning;
      to = v;
    }
  }
  to ??= pastMidnightEnd(b, start);
  return to == null ? { start, broken: true } : { start, end: to };
}

/** A number written with a leading zero ("02", "09"): a 24-hour hour, taken as written. */
const padded = (n: string | undefined) => !!n && n.length === 2 && n[0] === "0";

/**
 * Makes a range end `b` (TIME_ATOM match `y`) literal when its form says so: a zero-padded
 * "0N시" ("10시~02시": 02:00, see explicitRange), and an "H:MM" / "HH:MM" after a start written
 * in 24-hour form: a start of 13 or later makes any "H:MM" end 24-hour ("21:00~7:00": the next
 * day's 07:00, "14:00~3:00": the next day's 03:00; a 24-hour writer means 24-hour), a zero-padded
 * one ("09:00") an "HH:MM" end ("19:00~10:00", "20:00~12:00": the next day's 10:00 / noon).
 */
function endLiteral(b: Clock, y: RegExpExecArray, startH: number, startPadded: boolean) {
  if (b.mer) return;
  if (y[2] && (startH >= 13 || (startPadded && y[2].length === 2))) b.literal = true;
  if (padded(y[5])) b.literal = true;
}

// After "N시": not a word that only starts with 시 ("3시간", "2시즌", "3시리즈", "1시청").
const NOT_HOUR = "(?!간|즌|리즈|트|청|장|계|민|험|술|설|작|스템)";
// "반" (half past) only as a word, not "3시 반찬".
const HALF = "(반)(?=$|[^가-힣]|에|부터|까지|쯤|께|경|이|인|엔|으로|정도)";
// One time: "[오후 ]3시[ 30분| 반]", "[오후 ]15:00[am]", "3pm", "정오", "자정".
// Groups: 1 mer, 2-3 h:m, 4 am/pm, 5 h(시), 6 분, 7 반, 8 h(pm), 9 am/pm, 10 정오.
const TIME_ATOM = new RegExp(
  `(?:(?<![가-힣])(${MER})\\s*)?(?:` +
    `(?<![\\d:./,])(\\d{1,2}):(\\d{2})(?![\\d:])(?:\\s*([ap])\\.?m\\.?(?![a-z]))?` +
    `|(?<![\\d.,])(\\d{1,2})\\s*시${NOT_HOUR}(?:\\s*(\\d{1,2})\\s*분(?!\\s*(?:간|동안))|\\s*${HALF})?` +
    `|(?<![\\d:.,])(\\d{1,2})\\s*([ap])\\.?m\\.?(?![a-z])` +
    `|(정오|자정)` +
    `)`,
  "gi",
);
// "3~5시" / "오후 3~5시": the first hour without 시.
const SHORT_RANGE = new RegExp(`(?:(?<![가-힣])(${MER})\\s*)?(?<![\\d:./,])(\\d{1,2})\\s*(?:~|-|–|〜)\\s*(\\d{1,2})\\s*시${NOT_HOUR}(?:\\s*(\\d{1,2})\\s*분|\\s*${HALF})?`, "g");
// "9~오후 6시", "3~5pm", "11~1am", "10~11:30": the first hour without 시 before an end written as a
// time of its own (TIME_ATOM right after the mark: one that says its half, or an "H:MM").
const SHORT_TO_TIME = new RegExp(`(?:(?<![가-힣])(${MER})\\s*)?(?<![\\d:./,])(\\d{1,2})\\s*(?:~|-|–|〜)\\s*`, "g");

/** The Clock of a TIME_ATOM match. */
function atomClock(x: RegExpExecArray): Clock {
  const mer = (x[1] ?? "").toLowerCase();
  // "자정" is the midnight that ends the day, like "밤 12시" (24:00, see resolveClock).
  if (x[10]) return { h: x[10] === "자정" ? 24 : 12, m: 0, mer: "", literal: true };
  if (x[2]) return { h: Number(x[2]), m: Number(x[3]), mer: x[4] ? `${x[4].toLowerCase()}m` : mer, literal: x[2].length === 2 && x[2][0] === "0", colon: true };
  if (x[5]) return { h: Number(x[5]), m: x[7] ? 30 : Number(x[6] ?? 0), mer, literal: false };
  return { h: Number(x[8]), m: 0, mer: `${x[9].toLowerCase()}m`, literal: false };
}

/** Marks [s, e) as used; false (and nothing marked) when part of it already is. */
function take(used: boolean[], s: number, e: number) {
  for (let i = s; i < e; i++) if (used[i]) return false;
  for (let i = s; i < e; i++) used[i] = true;
  return true;
}

/**
 * What else a start `c` (read as `start`) says: `amb` = a bare 7-11 read as morning
 * that may be evening (see eveningNextTo); `nextDay` = 밤 1-5시, the night after the day
 * ("내일 밤 1시" is early on the day after tomorrow; "새벽 2시" stays on its day).
 */
function flags(c: Clock, start: number): Pick<TimeTok, "amb" | "nextDay"> {
  return {
    ...(ambiguous(c) && c.h >= 7 && c.h <= 11 && start < 12 * 60 ? { amb: true } : {}),
    ...(c.mer === "밤" && c.h >= 1 && c.h <= 5 ? { nextDay: true } : {}),
  };
}

/**
 * A time moved to a bare hour ("내일 저녁 6시 → 7시", "내일 오후 2시 → 4시", "내일 6시 → 7시로"):
 * `to` is read in the half of the day of `from`. When `from` said its half (오전/오후/저녁/...,
 * or "18:00"), `to` is in the same half within 6 hours of it ("오후 1시 → 7시" is 19:00), else
 * the reading nearest to it ("오전 11시 → 1시" is 13:00, "오후 3시 → 10시" 10:00); when it was a
 * bare hour too, only a later hour within 3 hours keeps its half ("6시 → 7시" is 19:00, but
 * "3시 → 9시" stays 09:00). A new range with an end that says its half ("오전 9시 → 5시~오후 7시")
 * takes the half from that end instead: the reading nearest before it (17:00~19:00, not 05:00),
 * the end as written (see explicitRange). Changes `to` in place.
 */
function inheritHalf(from: TimeTok, to: TimeTok) {
  const c = to.clock, oc = from.clock;
  if (!c || !oc || !ambiguous(c) || c.h === 12) return;
  const am = (c.h % 12) * 60 + c.m, pm = am + 12 * 60;
  if (to.endAt != null) {
    // (The morning reading only when the end is after it but not after the afternoon one.)
    const v2 = am < to.endAt && to.endAt <= pm ? am : pm;
    to.start = v2;
    to.end = endAfter(to.endAt, v2);
    if (v2 >= 12 * 60) delete to.amb;
    return;
  }
  let v: number | undefined;
  if (!ambiguous(oc)) {
    const same = from.start >= 12 * 60 ? pm : am;
    const da = Math.abs(am - from.start), dp = Math.abs(pm - from.start);
    if (Math.abs(same - from.start) <= 6 * 60) v = same;
    else if (da !== dp) v = dp < da ? pm : am;
  } else {
    const gap = (c.h % 12) - (oc.h % 12);
    if (gap > 0 && gap <= 3) {
      v = from.start >= 12 * 60 ? pm : am;
      // ("내일 7시 파티 → 8시": evening when the old one is, see timing.)
      if (from.amb) to.follow = from;
    }
  }
  if (v == null || v === to.start) return;
  // (A bare end moves with it: "6시 → 7시~9시" keeps its two hours.)
  if (to.end != null) to.end += v - to.start;
  to.start = v;
  // (A morning reading may still turn evening by the words next to it: see timing.)
  if (v >= 12 * 60) delete to.amb;
}

/** Every time (or time range) in `line`. */
function findTimes(line: string, used: boolean[]): TimeTok[] {
  const out: TimeTok[] = [];
  // A range read by readRange, as a token [s, e) (broken: see readRange).
  const pushRange = (s: number, e: number, a: Clock, start: number, b: Clock) => {
    const r = readRange(a, start, b);
    out.push({ s, e, start: r.start, end: r.end, ...(r.endAt != null ? { endAt: r.endAt } : {}), ...(r.broken ? { broken: true } : {}), ...flags(a, r.start), clock: a });
  };
  for (const x of line.matchAll(SHORT_RANGE)) {
    const s = x.index!, e = s + x[0].length;
    const mer = (x[1] ?? "").toLowerCase();
    // ("10~02시": a zero-padded hour is as written, 02:00; "3~15시": an end that says its half.)
    const a: Clock = { h: Number(x[2]), m: 0, mer, literal: padded(x[2]) };
    const b: Clock = { h: Number(x[3]), m: x[5] ? 30 : Number(x[4] ?? 0), mer: "", literal: padded(x[3]) };
    const start = resolveClock(a);
    if (start == null || !take(used, s, e)) continue;
    pushRange(s, e, a, start, b);
  }
  // "9~오후 6시", "3~5pm", "10~11:30": the end is a time of its own (one that says its half, or an
  // "H:MM"); the bare first hour is read against it (see explicitRange), so the range is one token.
  for (const x of line.matchAll(SHORT_TO_TIME)) {
    const s = x.index!;
    const re = new RegExp(TIME_ATOM.source, "iy");
    re.lastIndex = s + x[0].length;
    const y = re.exec(line);
    if (!y) continue;
    const b = atomClock(y);
    const a: Clock = { h: Number(x[2]), m: 0, mer: (x[1] ?? "").toLowerCase(), literal: padded(x[2]) };
    endLiteral(b, y, a.h, a.literal);
    // (A bare "N시" end is SHORT_RANGE's.)
    if (ambiguous(b) && !y[2]) continue;
    const e = y.index + y[0].length;
    const start = resolveClock(a);
    if (start == null || !take(used, s, e)) continue;
    pushRange(s, e, a, start, b);
  }
  for (const x of line.matchAll(TIME_ATOM)) {
    const s = x.index!;
    let e = s + x[0].length;
    if (used.slice(s, e).some(Boolean)) continue;
    const a = atomClock(x);
    // "7시 저녁 약속", "10시 밤 산책": the word right after says it is evening
    // (as a word: not "10시 밤새 작업").
    if (ambiguous(a) && a.h >= 7 && a.h <= 11) {
      const after = /^\s*(저녁|밤)(?=$|[^가-힣]|(?:에|엔|은|는|을|를|이|도|약속|예약|모임|식사|운동|산책)(?![가-힣]))/.exec(line.slice(e));
      if (after) a.mer = after[1];
    }
    // "6시 기상", "5시 반 새벽 기도": a morning word right after makes a bare 1-6 morning.
    if (ambiguous(a) && a.h >= 1 && a.h <= 6) {
      const after = /^\s*(아침|새벽|기상|조깅|출근|등교|조식)/.exec(line.slice(e));
      if (after) a.mer = after[1] === "새벽" ? "새벽" : "오전";
    }
    const start = resolveClock(a);
    if (start == null) continue;
    // A range: separator, then another time right there.
    RANGE_SEP.lastIndex = e;
    const sep = RANGE_SEP.exec(line);
    if (sep) {
      const at = e + sep[0].length;
      const re = new RegExp(TIME_ATOM.source, "iy");
      re.lastIndex = at;
      let y: { index: number; 0: string } | null = re.exec(line);
      let b: Clock | null = y ? atomClock(y as RegExpExecArray) : null;
      // "3:30~4", "3시~4", "7pm~9", "10pm~2": a bare number after a time is the end hour (not "3시~4명"),
      // the reading after the start (see readRange: "7pm~9" 19:00~21:00, "9am~5" 09:00~17:00, "10pm~2"
      // 22:00~02:00 the next day).
      if (!y && (x[2] || x[5] || x[8])) {
        const n = /^(\d{1,2})(?![\d:/]|[.,]\d|[가-힣%a-z])/i.exec(line.slice(at));
        if (n && !UNIT_AFTER.test(line.slice(at + n[0].length))) {
          y = { index: at, 0: n[0] };
          b = { h: Number(n[1]), m: 0, mer: "", literal: false };
        }
      }
      // ("9시에서 17:00까지": 에서 makes a range only with 까지 after the end; "3시에서 4시로" is a move.)
      if (y && b && sepHolds(sep[0], line.slice(y.index + y[0].length)) && !used.slice(y.index, y.index + y[0].length).some(Boolean)) {
        // "21:00~7:00", "19:00~10:00", "10시~02시": an end written in 24-hour form (see endLiteral).
        if ("1" in y) endLiteral(b, y as unknown as RegExpExecArray,Number(x[2] ?? x[5] ?? 0), padded(x[2]));
        e = y.index + y[0].length;
        // An end that says its half stays as written; a bare start takes its half from it (see
        // explicitRange). One that cannot be read ("오후 3시~2시") takes its words with the start
        // (not left in the title) and makes the line give no event (see readRange).
        if (!take(used, s, e)) continue;
        pushRange(s, e, a, start, b);
        continue;
      }
    }
    if (!take(used, s, e)) continue;
    out.push({ s, e, start, ...flags(a, start), clock: a });
  }
  out.sort((p, q) => p.s - q.s);
  // A bare 1-6 right after a morning step is morning too ("5시 기상 후 6시 출발", "새벽 5시 알람
  // 후 6시 출발": 06:00): the step is a morning one (기상 / 알람, or at 새벽) and the hour is later.
  // The step must be at 03:00 or after (기상/알람; another step at 새벽: 04:00), or written as
  // 새벽/오전 ("새벽 2시 기상 후 3시 출발", "3시 기상 후 4시 출발": 04:00): "1시 기상 후 2시 점심" is
  // a late weekend, 14:00 점심.
  for (let i = 1; i < out.length; i++) {
    const p = out[i - 1], t = out[i];
    if (!t.clock || !ambiguous(t.clock) || t.clock.h > 6 || t.start < 12 * 60 || p.start >= 7 * 60) continue;
    const between = line.slice(p.e, t.s);
    // (A bare "3시 알람" stays 15:00, so the step is not a morning one: it may be a reminder.)
    const wake = /^\s*(?:기상|알람)\s*(?:후|하고|뒤)?[\s,.]*$/.test(between);
    const morningStep = wake || (p.clock?.mer === "새벽" && /^\s*[가-힣]{1,6}\s*(?:후|하고|뒤)[\s,.]*$/.test(between));
    const am = t.start - 12 * 60;
    // (새벽/오전 as written: "1시 기상" alone is read as 오전 only because of 기상.)
    const early = p.start >= (wake ? 3 : 4) * 60 || /새벽|오전|am/i.test(line.slice(p.s, p.e));
    if (!morningStep || am <= p.start || !early) continue;
    // An end that says its half stays as written ("5시 기상 후 6시~오후 8시 등산": 06:00~20:00), and
    // must still come after the morning hour that day; a bare one moves with the start.
    if (t.endAt != null) {
      if (t.endAt <= am) continue;
      t.end = t.endAt;
    } else if (t.end != null) t.end -= 12 * 60;
    t.start = am;
  }
  return out;
}

/** Every date in `line` (dates already in the past have date = null but still hold their place). */
function findDates(line: string, used: boolean[], today: string): DateTok[] {
  const out: DateTok[] = [];
  // The month/day dates found ("12월 17일", "12/17"), for a bare "18일" moved to after one.
  const monthDays: DateTok[] = [];
  const y0 = Number(today.slice(0, 4));
  const todayDow = parseYmd(today).getDay();
  // Runs `re` over the line; `make` turns a match into a date (or undefined = not a date at all).
  // `absolute`: a month/day date, which a weekday word right after belongs to ("12월 20일 일요일").
  const scan = (re: RegExp, make: (x: RegExpExecArray, e: number) => Omit<DateTok, "s" | "e"> | undefined, absolute = false) => {
    for (const x of line.matchAll(re)) {
      const s = x.index!;
      let e = s + x[0].length;
      if (used.slice(s, e).some(Boolean)) continue;
      // "(화)" right after belongs to the date; so does "일요일" / "일욜" / "일" after a month/day one.
      let dowLen = 0, strong = false;
      for (const re2 of absolute ? [PAREN_DOW, WORD_DOW, LETTER_DOW] : [PAREN_DOW]) {
        re2.lastIndex = e + dowLen;
        const m = re2.exec(line);
        if (!m) continue;
        dowLen += m[0].length;
        if (re2 !== LETTER_DOW) strong = true;
        if (re2 === PAREN_DOW) continue; // "12/20(일) 일요일": both
        break;
      }
      const tok = make(x, e + dowLen);
      if (!tok) continue;
      if (dowLen) {
        e += dowLen;
        if (strong) tok.strength = 2;
      }
      // "지난주 금요일", "저번 월요일 회의록": about the past. Kept with no date, so
      // the words still hold their place (no time pairs with them).
      if (PAST_BEFORE.test(line.slice(0, s))) tok.date = null;
      take(used, s, e);
      const t = { s, e, ...tok };
      out.push(t);
      if (absolute) monthDays.push(t);
    }
  };
  const notPast = (d: string | null) => (d && d >= today ? d : null);
  const NOT_SPAN = "(?!\\s*(?:간|동안|째))"; // "15일간", "3일 동안" are lengths, not dates

  // 2027년 1월 3일
  scan(new RegExp(`(?<!\\d)(\\d{4})\\s*년\\s*(\\d{1,2})\\s*월\\s*(\\d{1,2})\\s*일${NOT_SPAN}`, "g"), (x) => ({
    date: notPast(mkDate(+x[1], +x[2], +x[3])),
    strength: 2,
  }), true);
  // 2027-01-03, 2027.1.3, 2027/1/3
  // (A "." or "," right after is fine unless a letter or digit follows: "2027-01-03.",
  // "2027.1.3, ..." but not "2026.12.20.jpg")
  scan(/(?<![\w.\-/:,])(\d{4})([-./])(\d{1,2})\2(\d{1,2})(?![\w\-/:]|[.,]\w)/g, (x) => {
    const y = +x[1];
    if (y < 1900 || y > 2200) return undefined;
    return { date: notPast(mkDate(y, +x[3], +x[4])), strength: 2 };
  }, true);
  // 이번 달 25일, 다음 달 5일
  scan(new RegExp(`(?<![가-힣])(이번\\s*달|이달|다음\\s*달|담달)\\s*(\\d{1,2})\\s*일${NOT_SPAN}`, "g"), (x) => {
    const next = !/이번|이달/.test(x[1]);
    const t = parseYmd(today);
    const first = new Date(t.getFullYear(), t.getMonth() + (next ? 1 : 0), 1);
    return { date: notPast(mkDate(first.getFullYear(), first.getMonth() + 1, +x[2])), strength: 2 };
  }, true);
  // 12월 15일, 12월 15일~17일
  scan(new RegExp(`(?<![\\d.])(\\d{1,2})\\s*월\\s*(\\d{1,2})\\s*일${NOT_SPAN}(?:\\s*(?:~|-|–|〜)\\s*(\\d{1,2})\\s*일${NOT_SPAN})?`, "g"), (x) => {
    const date = upcoming(+x[1], +x[2], today);
    return { date, endDate: date && x[3] ? endDay(date, +x[3]) : undefined, strength: 2 };
  }, true);
  // 12/15, 12.15, 12/15~17 (alone: not part of 1/2/3, v1.2, 1,2/3, a URL, ...). A "."
  // or "," right after ends the date ("12/15, 12/16 회의", "회의 12/15.") unless a
  // letter or digit follows ("12/15.pdf") - except a list of dates ("12/15,12/16 회의").
  // "일" and a weekday may be glued on ("12/15일 회의", "12/15화 회의", "12/15일(화)").
  scan(new RegExp(
    `(?<![\\w./:])(?<!(?<!\\d[/.]\\d{1,2}),)(\\d{1,2})([/.])(\\d{1,2})(?:\\s*(?:~|-|–|〜)\\s*(\\d{1,2})(?:\\s*일)?(?![\\d/:]|\\.\\d|\\s*(?:시|분)))?` +
      `(?:(일)?([월화수목금토일](?:요일)?)?(?=$|[^가-힣]|(?:${PARTICLE})(?![가-힣])))?` +
      `(?![\\w/:%]|\\.\\w|,(?!\\d{1,2}[/.]\\d)\\w)`,
    "g",
  ), (x, e) => {
    const rest = line.slice(e);
    if (UNIT_AFTER.test(rest)) return undefined;
    // "4.5일" is a length of days, not April 5th.
    if (x[2] === "." && (x[5] || x[6])) return undefined;
    if (x[2] === "." && !DOT_FOLLOW.test(line.slice(x.index! + x[0].length))) return undefined;
    const date = upcoming(+x[1], +x[3], today);
    if (!date && !mkDate(y0, +x[1], +x[3])) return undefined; // not a day at all (13/40, 2/30)
    const endDate = date && x[4] ? endDay(date, +x[4]) : undefined;
    if (x[4] && !endDate) return undefined; // "3/4-5" that is no range of days
    const before = line.slice(0, x.index!);
    // "12.15" inside a sentence is more often a decimal ("점수 4.5 받음"): without a
    // time it counts only at the start of the line or with a particle ("12.15에").
    const dotWeak = x[2] === "." && !/^\s*(?:[-*•·]\s+|\[[ xX]\]\s*)?$/.test(before) && !/^(?:에|부터|까지)/.test(rest);
    // A score or a share ("시험 점수 4/5", "안건 2/3 처리") needs a time to count.
    const scoreLike = WEAK_BEFORE.test(before) || WEAK_AFTER.test(rest);
    // Already past this year, so next year's: as likely a fraction ("회의 참석 4/5" in
    // December), so a time or a "(월)" is needed - except within about two months
    // (December's "1/20 회의" is a plan).
    const farNextYear = !!date && Number(date.slice(0, 4)) > y0 && dayDiff(today, date) > 62;
    // A weekday glued on ("12/15화") counts like one in brackets.
    if (x[6]) return { date, endDate, strength: 2 };
    return { date, endDate, strength: dotWeak || scoreLike || farNextYear ? 0 : 1 };
  }, true);
  // 오늘, 내일, 모레, 내일모레, 글피 (not "오늘날")
  scan(/(?<![가-힣])(내일\s*모레|오늘|내일|모레|글피)(?!날)/g, (x) => {
    const w = x[1].replace(/\s/g, "");
    const n = REL_DAYS[w] ?? 0;
    return { date: addDays(today, n), strength: n === 0 ? 0 : 1 };
  });
  // 금요일, 이번 주 금(요일), 다음 주 월(요일), 다다음 주 수요일
  scan(/(?<![가-힣])(?:(이번\s*주|금주|다다음\s*주|다음\s*주|담주|차주)\s*)?([월화수목금토일])(요일)?/g, (x, e) => {
    if (!x[1] && !x[3]) return undefined; // a lone "월" is not a weekday
    if (!x[3] && /^[가-힣]/.test(line.slice(e))) return undefined; // "다음 주 화이팅"
    const dow = WEEKDAYS.indexOf(x[2]);
    // "월요일마다", "매주 월요일": every week, not one day (held in place, no date).
    if (/^\s*마다/.test(line.slice(x.index! + x[0].length)) || /(?<![가-힣])매\s*주\s*$/.test(line.slice(0, x.index!))) return { date: null, strength: 1 };
    if (!x[1]) return { date: addDays(today, (dow - todayDow + 7) % 7), strength: 1 };
    // Weeks run Monday to Sunday here, as "이번 주 일요일" means the coming Sunday.
    const monday = addDays(today, -((todayDow + 6) % 7));
    const weeks = /다다음/.test(x[1]) ? 2 : /이번|금주/.test(x[1]) ? 0 : 1;
    return { date: notPast(addDays(monday, weeks * 7 + ((dow + 6) % 7))), strength: 1 };
  });
  // 3일 후, 2주 뒤, 1주일 후 (a particle may follow: "3일 후에"; another syllable may
  // not: "여행 3일 후기", "5일 후배", "2주 후반")
  scan(/(?<!\d)(\d{1,3})\s*(일|주일|주)\s*(?:후|뒤)(?=(?:에는|에도|에|부터|까지|쯤|엔|인|면|께)?(?![가-힣]))/g, (x) => ({
    date: addDays(today, +x[1] * (x[2] === "일" ? 1 : 7)),
    strength: 1,
  }));
  // The second side of a range after a date (and maybe its time): `markAt` is where the range mark
  // before position `at` starts, `ref` the date right before that mark (only a time between), or null.
  const RANGE_BEFORE = /(?:~|-|–|〜|부터)\s*$/;
  const TIME_ONLY = new RegExp(`^\\s*(?:${TIME_ATOM.source})?\\s*$`, "i");
  const dateBeforeMark = (at: number): DateTok | null => {
    const m = RANGE_BEFORE.exec(line.slice(0, at));
    if (!m) return null;
    const ref = out.filter((d) => d.e <= m.index).sort((p, q) => q.e - p.e)[0];
    return ref && TIME_ONLY.test(line.slice(ref.e, m.index)) ? ref : null;
  };
  // "12/20 23시~21일 1시", "12/20 오후 3시 ~ 22일 오후 5시", "12월 20일부터 22일까지": a bare "N일" right
  // after a range mark that follows a month/day date (and maybe its time) is the range's second date,
  // in that date's month (the next month when smaller: "12/30 3시~2일 5시"). With a time on both sides it
  // is one timed range (see crossRanges); with none, a range of days (below); else no event (unreadRange).
  // (Not "3일 전", "5일 후", "3일간".)
  // Day `n` in the month of `ref` ('YYYY-MM-DD'), or the next month when that would be before it.
  const dayFrom = (ref: string, n: number) => {
    const r = parseYmd(ref);
    let date = mkDate(r.getFullYear(), r.getMonth() + 1, n);
    if (!date || date < ref) {
      const next = new Date(r.getFullYear(), r.getMonth() + 1, 1);
      date = mkDate(next.getFullYear(), next.getMonth() + 1, n);
    }
    return date;
  };
  scan(new RegExp(`(?<=(?:~|-|–|〜|부터)\\s*)(?<![\\d./])(\\d{1,2})\\s*일${NOT_SPAN}(?!\\s*(?:전|후|뒤)(?![가-힣]))(?=$|[^가-힣]|(?:${PARTICLE})(?![가-힣]))`, "g"), (x) => {
    const ref = dateBeforeMark(x.index!);
    if (!ref || !monthDays.includes(ref)) return undefined;
    if (!ref.date) return { date: null, strength: 1 };
    return { date: dayFrom(ref.date, +x[1]), strength: 1 };
  });
  // The nearest date before position `at` (none between), and whether only a "," / ";" (after its
  // words) stands right before `at`: a list going on ("12/20 오후 3~4시, 21일 오전 10~11시 교육").
  const dateBefore = (at: number) => out.filter((d) => d.e <= at).sort((p, q) => q.e - p.e)[0];
  const listGoesOn = (at: number) => /[,;]\s*$/.test(line.slice(0, at));
  // "12/20 오후 3~4시, 21일 오전 10~11시 교육", "12/20 3시 회의, 21일 3시 발표": a bare "N일" with a time
  // right after, just after a "," / ";" that ends a month/day date's part, is a date in that month (the
  // next one when smaller). Any other bare "N일" is no date: a line with one gives no event (see
  // looseDays in findSchedules).
  scan(new RegExp(`(?<![\\d./~〜\\-–])(\\d{1,2})\\s*일(?=${TIME_AHEAD})`, "g"), (x) => {
    const ref = dateBefore(x.index!);
    if (!ref || !monthDays.includes(ref) || !ref.date || !listGoesOn(x.index!)) return undefined;
    return { date: dayFrom(ref.date, +x[1]), strength: 1 };
  });
  // "내일 밤 10시~다음날 새벽 2시", "12/20 22:00~익일 02:00": 다음날 / 다음 날 / 익일 / 이튿날 right after a
  // range mark, before a time, is the day after the date before the mark (with only its time between);
  // otherwise it holds its place with no date, and the line gives no event (see findSchedules).
  scan(new RegExp(`(?<=(?:~|-|–|〜|부터)\\s*)(?:${END_DAY})(?=\\s*(?:(?:${MER})\\s*)?\\d)`, "g"), (x) => {
    const ref = dateBeforeMark(x.index!);
    return { date: ref?.date ? addDays(ref.date, 1) : null, strength: 1, endWord: true };
  });
  // 다음날 / 다음 날 / 익일 / 이튿날 elsewhere: the day after the nearest date before it, as the next
  // item of a list, right after a "," / ";" with a time after ("내일 3시~4시, 다음날 3시~4시 교육"), or
  // as where a schedule moved to, on a line that says it moved (or after an arrow), with 로 after it or
  // its time ("내일 3~4시 회의를 다음날 5~6시로 옮김", "내일 회의 다음날 3시로 변경"; see movesOf).
  // Otherwise no date: a line with one gives no event (see looseDays in findSchedules).
  scan(new RegExp(`(?<![가-힣])(?:${END_DAY})(?=(?:${TIME_AHEAD})|${RO_AHEAD})`, "g"), (x) => {
    const ref = dateBefore(x.index!);
    if (!ref?.date) return undefined;
    const rest = line.slice(x.index! + x[0].length);
    const listed = listGoesOn(x.index!) && new RegExp(`^${TIME_AHEAD}`).test(rest);
    // (After an arrow a time is enough: "내일 3시 회의 → 다음날 5시".)
    const arrow = new RegExp(`${ARROW_SRC}\\s*$`).test(line.slice(0, x.index!));
    const moved = ((MOVED.test(line) || arrow) && new RegExp(`^${RO_AHEAD}`).test(rest)) || (arrow && new RegExp(`^${TIME_AHEAD}`).test(rest));
    return listed || moved ? { date: addDays(ref.date, 1), strength: 1 } : undefined;
  });
  // "세미나 12월 17일에서 18일로 변경", "12/17 → 18일", "12/20에서 21일 3~4시로 변경": a bare day moved to
  // (with 로 after it or its time, or after an arrow) on a line that says it moved, after a month/day
  // date, is in that date's month (or the next one when it is smaller and the move is a delay: "12월
  // 30일에서 2일로 연기").
  if (monthDays.length && (MOVED.test(line) || ARROW_ONE.test(line))) {
    scan(new RegExp(`(?<![\\d가-힣./])(\\d{1,2})\\s*일(?=${RO_AHEAD})|(?<=${ARROW_SRC}\\s*)(\\d{1,2})\\s*일(?![가-힣\\d])`, "g"), (x) => {
      const ref = [...monthDays].reverse().find((d) => d.e <= x.index! && d.date);
      if (!ref) return undefined;
      const d = +(x[1] ?? x[2]);
      const r = parseYmd(ref.date!);
      let date = mkDate(r.getFullYear(), r.getMonth() + 1, d);
      if (date && date < ref.date! && LATER.test(line)) {
        const next = new Date(r.getFullYear(), r.getMonth() + 1, 1);
        date = mkDate(next.getFullYear(), next.getMonth() + 1, d);
      }
      return { date: notPast(date), strength: 1 };
    });
  }

  out.sort((p, q) => p.s - q.s);
  // "12/15~12/17", "12월 15일부터 12월 17일": one all-day range.
  for (let i = 0; i + 1 < out.length; i++) {
    const a = out[i], b = out[i + 1];
    RANGE_SEP.lastIndex = a.e;
    const sep = RANGE_SEP.exec(line);
    if (!sep || a.e + sep[0].length !== b.s || !a.date || !b.date || a.endDate || !sepHolds(sep[0], line.slice(b.e))) continue;
    if (b.date <= a.date || dayDiff(a.date, b.date) > 60) continue;
    a.endDate = b.date;
    a.e = b.e;
    a.strength = Math.max(a.strength, b.strength) as DateTok["strength"];
    out.splice(i + 1, 1);
  }
  return out;
}

// ---------------- title ----------------

// After a removed date/time (\u0000): a particle glued to it ("내일은"), or one of the
// usual ones even after a space ("내일 3시 에"), when a space, a mark or the end follows.
const PARTICLE_LEFT = new RegExp(
  `\\u0000(?:(?:${PARTICLE}|중에?)|\\s*(?:에는|에도|에서|에|엔|부터|까지|쯤|경에?|께|중에?|면|인))?(?=[\\s,.:;)\\]~\\-–]|$)`,
  "g",
);

// List marks and to-do tags at the start of a title, any number of them ("- ☐ 할일: ...").
const LIST_MARK =
  /^(?:\s*(?:[-*•·]\s+|\[[ xX]\]\s*|\d+[.)]\s+|[☐☑☒✓✔✗✘★☆■□●○◆◇◎▶▷►▸➤➢※①-⑳]\s*|(?:todo|to[\s-]?do)\s*[:：]\s*|todo\s+|(?:할\s*일|메모|결론|참고|공지|알림|안내|요약|확정|일정|변경|수정|note|memo)\s*[:：]\s*))+/i;
// A to-do tag without a colon at the start of a line: "할 일 - 12/18 까지 과제 제출",
// "할일 12/18 과제 제출", "TODO · 내일 3시 치과" (with list marks before it). Only when a
// mark follows it or a date/time comes right after: "할 일 많음" stays as written.
const TODO_LEAD = /^(?:\s*(?:[-*•·]\s+|\[\s\]\s*|\d+[.)]\s+|[☐★☆■□●○◆◇◎▶▷►▸➤➢※]\s*))*\s*(?:할\s*일|todo|to[\s-]?do)(?![가-힣a-z])\s*([-–—:：·]\s*)?/i;
// A done to-do at the start of a line ("[x] 12/15 보고서 제출", "✅ 내일 2시 미팅", "✔ ..."):
// already done, so no schedule. ("☑" and "✓" are read as plain list marks.)
const DONE_LEAD = /^\s*(?:(?:[-*•·]\s+|\d+[.)]\s+)\s*)?(?:\[[xX✓✔]\]|✅|✔)/;
// A done mark anywhere in a date's own part: "(완료)", "[끝]", "【완료】" (nothing else in the brackets).
const DONE_BRACKET = /[(\[【]\s*(?:완료|끝)(?:됨|함)?\s*[)\]】]/;
// ... or at its end: "✔", "✅", or "완료" / "끝" as a word of its own ("치과 완료", "치과 - 완료",
// "치과 끝!", "완료됨"); not inside a word ("보고서 완료하기", "완료 보고 회의").
const DONE_TAIL_MARK = /(?:✔️?|✅)[\s.!]*$/;
const DONE_TAIL_WORD = /(?:^|([-–—:：])|\s)\s*(?:완료|끝)(됨|됐음|함|했음|남|났음)?[\s.!]*$/;
// ... or a check mark with a done word after it, at the end ("세탁소 ✓ 찾음", "✓ 완료", "☑ 했음").
const DONE_TAIL_CHECK = /[✓☑✔]\s*(?:완료|끝|[가-힣]*(?:했음|했다|함|음|됨|남|냄|옴|감))[\s.!]*$/;
// ... or a done label at its start ("완료: 금요일 4시 택배 반품 접수", "완료 - ...", "끝) ...").
// Also been and done ("다녀옴: 오늘 2시 병원", "했음: ...").
const DONE_HEAD = /^\s*(?:[-*•·]\s+)?(?:완료|끝|done|다녀옴|다녀왔음|갔다옴|갔다왔음|했음|끝냄)\s*[:：\-–—)]/i;
// ... or been and done as its last word ("오늘 2시 병원 다녀옴", "회의 했음"); not after a booking
// ("치과 예약 했음" is booked, still ahead). Been there (다녀옴, 갔다옴) is done whatever the date;
// 했음/끝냄 only on a date that is today or past: on a later one it says the plan was arranged or
// prepared ("토요일 1시 결혼식 참석 했음", "내일 3시 회의 준비 끝냄"), see DONE_TAIL_DID_TITLE.
const DONE_TAIL_BEEN = /(?:^|\s)(?<!(?:예약|예매|신청|접수|등록|결제)\s*)(?:다녀옴|다녀왔음|갔다옴|갔다왔음)[\s.!]*$/;
const DONE_TAIL_DID = /(?:^|\s)(?<!(?:예약|예매|신청|접수|등록|결제)\s*)(?:했음|끝냄)[\s.!]*$/;
// That 했음/끝냄 at the end of a later date's title, with a ", 확인" or "다" before it: not in the title
// ("모레 2시 면접 확정 했음" -> "면접 확정", "미팅 일정 잡음, 확인 했음" -> "미팅 일정 잡음").
const DONE_TAIL_DID_TITLE = /(?:\s*,\s*확인|\s+(?:다|모두|전부))?\s*(?:했음|끝냄)[\s.!]*$/;

/**
 * Whether a date's part `part` (its own words, see regionsOf) marks it done.
 * `deadline`: the date has "까지" ("12/20까지 프로젝트 완료"): a bare last "완료"/"끝" is then
 * the goal, not done, unless written as a status ("- 완료", "완료됨").
 * `past`: the date is today or earlier, so a last "했음" / "끝냄" says it is done (see DONE_TAIL_DID).
 */
function doneMark(part: string, deadline: boolean, past = true): boolean {
  part = part.replace(/\u0001+/g, " ").trimEnd();
  if (DONE_BRACKET.test(part) || DONE_TAIL_MARK.test(part) || DONE_TAIL_CHECK.test(part) || DONE_HEAD.test(part) || DONE_TAIL_BEEN.test(part)) return true;
  if (past && DONE_TAIL_DID.test(part)) return true;
  const w = DONE_TAIL_WORD.exec(part);
  return !!w && (!deadline || !!w[1] || !!w[2]);
}

/** `line` without the spans, tidied into an event title ("" when nothing is left). */
function titleOf(line: string, spans: Span[]): string {
  const lead = TODO_LEAD.exec(line);
  if (lead && !spans.some((sp) => sp.s < lead[0].length) && (lead[1] || spans.some((sp) => sp.s === lead[0].length))) {
    spans = [{ s: 0, e: lead[0].length }, ...spans];
  }
  let t = "";
  let at = 0;
  for (const sp of [...spans].sort((p, q) => p.s - q.s)) {
    t += line.slice(at, sp.s) + "\u0000";
    at = sp.e;
  }
  t += line.slice(at);
  t = t
    .replace(/\u0000[\s\u0000]*\u0000/g, "\u0000")
    // A particle left after the removed words: "내일 3시에 치과", "내일은 회의" -> "치과", "회의".
    .replace(PARTICLE_LEFT, " ")
    .replace(/\u0000/g, " ")
    .replace(/\(\s*\)|\[\s*\]/g, " ")
    // No space left before a comma or a closing mark ("회의 12/15, 장소" -> "회의, 장소"),
    // but an emoticon stays apart ("치과 :)").
    .replace(/\s+([,;)\]]|:(?![)(DPpOo3|/\\]))/g, "$1")
    // List marks, check boxes and to-do tags at the start ("- ", "[ ] ", "☐ ", "① ", "TODO: ", "할 일: ").
    .replace(LIST_MARK, "")
    // (Arrows and marks too: "12/15 → 12/20 연기된 회의", "#12/15 회의", "치과 => 다음 주 수요일".)
    .replace(/^[\s,.:;·~\-–—…/|)\]→⇒=>▶►#*]+/, "")
    .replace(/[\s,.:;·~\-–—…/|(\[→⇒=<>▶►#*]+$/, "")
    .replace(/\s+/g, " ")
    .trim()
    // A last bracket about the outcome, later ("면접 (결과 발표는 추후)", "(발표는 나중에)"): an aside.
    .replace(/\s*[(\[](?:결과|발표)[^()\[\]]*(?:추후|나중에|미정)[^()\[\]]*[)\]]$/, "")
    // All in brackets: "(동기 모임)".
    .replace(/^\(([^()]+)\)$/, "$1")
    // A last "후" / "전" / "뒤" with nothing after it ("아이 학원 상담 후").
    .replace(/\s+(?:후|전|뒤)$/, "")
    // A plan once put off, now on: "미뤘던 건강검진 내일 9시", "미뤄진 회의 내일 3시", "연기된 회의",
    // "미룬 회의" -> "건강검진", "회의".
    .replace(/^(?:미뤘던|미룬|미뤄\s*(?:진|졌던|졌었던|왔던|온|둔|뒀던|두었던|놨던|놓은|놓았던)|연기\s*(?:된|됐던|되었던|했던|한))\s+/, "");
  // A schedule that says it was moved, with nowhere to ("병원 예약 변경됨", "회의 미뤄짐"): not the
  // change word. Only a done form of it, after a schedule word (not a to-do: "회의 자료 바꾸기",
  // "예약 변경", "비밀번호 변경됨").
  const tail = MOVE_TAIL.exec(t);
  if (tail && MOVE_DONE.test(tail[0]) && KEYWORDS.test(t.slice(0, tail.index))) t = t.slice(0, tail.index);
  return t.length > 60 ? t.slice(0, 60).trimEnd() : t;
}

// Pieces of a range that may not be left in a title (see leftoverRange).
const LEFT_TIME = new RegExp(TIME_ATOM.source, "gi");
const LEFT_SHORT_RANGE = new RegExp(SHORT_RANGE.source);
const NOT_DAYS = "(?!\\s*(?:간|동안|째|전|후|뒤)(?![가-힣]))";
const LEFT_PIECE = new RegExp(
  // "21일~", "~ 22일" (not "3~5일", a count of days; not "5일간", "3일 전") ...
  `(?<![\\d./])\\d{1,2}\\s*일${NOT_DAYS}\\s*[~〜–-](?!\\s*\\d)|(?<!\\d\\s*)[~〜–-]\\s*\\d{1,2}\\s*일${NOT_DAYS}` +
    // ... 다음날 / 익일 after a range mark ("3시 ~ 다음날") ...
    `|[~〜–-]\\s*(?:${END_DAY})` +
    // ... a bare number glued by "~" to a removed date or time ("7pm~9 저녁"; not "3시~4명") ...
    `|\\u0000\\s*[~〜–]\\s*\\d{1,2}(?![\\d가-힣%A-Za-z:/.,])|(?<![\\d.:/,])\\d{1,2}\\s*[~〜–]\\s*\\u0000` +
    // ... or a number with a "~" and no number after ("9~ 회의"; not "3~4명", "1~2시간").
    `|(?<![\\d.:/,])\\d{1,2}\\s*[~〜](?=\\s*(?:$|[^\\d\\s\\u0000]))`,
);

/**
 * Whether `line` without `spans` (the dates and times taken, as for titleOf) still holds a piece of
 * a range: a time next to a range mark or a range of hours ("5~6시 회의", "~ 9시"), a "N일" next to a
 * range mark ("21일~", "~ 22일"), 다음날 / 익일 after one ("3시 ~ 다음날"), a bare number glued by "~"
 * to a removed date or time ("~9 저녁") or
 * a number before a "~" with nothing after ("9~ 회의"). Such a line gives no event: its title would
 * hold a time (or day) that the event does not. Counts are no such piece ("3~4명", "1~2시간", "3~5일").
 */
function leftoverRange(line: string, spans: Span[]): boolean {
  let t = "";
  let at = 0;
  for (const sp of [...spans].sort((p, q) => p.s - q.s)) {
    t += line.slice(at, sp.s) + "\u0000";
    at = Math.max(at, sp.e);
  }
  t += line.slice(at);
  for (const x of t.matchAll(LEFT_TIME)) {
    if (/[~〜–-]\s*$/.test(t.slice(0, x.index)) || /^\s*[~〜–-]/.test(t.slice(x.index! + x[0].length))) return true;
  }
  return LEFT_SHORT_RANGE.test(t) || LEFT_PIECE.test(t);
}

// ---------------- public ----------------

// Between two schedules on one line: "/", "|" with a space, ",", ";", "·", "그리고", "및", "→".
const LIST_SEP = /\s+[/|]\s*|\s*[/|]\s+|\s*[,;·]\s*|\s+(?:그리고|및|→|->)\s+/g;

/** Whether line[a, b) holds a letter or digit outside the times. */
function wordsBetween(line: string, times: TimeTok[], a: number, b: number) {
  for (let i = a; i < b; i++) if (!times.some((t) => i >= t.s && i < t.e) && /[\p{L}\p{N}]/u.test(line[i])) return true;
  return false;
}

/**
 * The cut between two schedules of one line, after `a` and before `b`: at the last
 * list mark between them (the next part starts after it), else just before `b`.
 */
function cutBetween(line: string, a: number, b: number): [number, number] {
  let cut = b, next = b;
  for (const m of line.slice(a, b).matchAll(LIST_SEP)) {
    cut = a + m.index!;
    next = cut + m[0].length;
  }
  return [cut, next];
}

// Words that make a bare 7-11시 evening when they stand right next to it ("7시 파티",
// "영화 8시"), as whole words: not "파티룸", "영화관", "공연장", "술집", "밤새".
const EVENING_WORD =
  "저녁식사|저녁|밤|생일파티|파티|회식|술자리|술약속|술\\s?한\\s?잔|술|한\\s?잔|야식|영화|공연|콘서트|뮤지컬|연극|디너|외식|야근|뒤풀이|송년회|망년회|신년회|야경|불꽃놀이|집들이|카운트다운";
// The evening words that can end a name ("크리스마스 파티", "팀 회식", "가족 저녁", "가족 외식").
const EVENING_HEAD = "저녁식사|저녁|생일파티|파티|회식|술자리|술약속|디너|외식|뒤풀이|송년회|망년회|신년회|집들이";
// The party words that can end a two-word name ("크리스마스 이브 디너", "회사 팀 회식").
const PARTY_HEAD = "생일파티|파티|회식|술자리|디너|외식|뒤풀이|송년회|망년회|신년회|집들이";
// Places for an evening out: evening only right after the time, with nothing after them but
// a booking or a gathering ("8시 고깃집 예약 (6명)", "9시 횟집"; not "10시 술집 사장님 미팅").
const EVENING_PLACE = "고깃집|횟집|술집|이자카야|포차|호프집";
const EVENING_PLACE_AFTER = new RegExp(`^\\s*(?:${EVENING_PLACE})(?:예약|모임|약속)?(?:\\s+(?:예약|모임|약속)(?:${PARTICLE})?)?\\s*(?:$|[^\\s가-힣])`);
// Before the time, the end of the day's work: "퇴근 후 7시", "퇴근하고 7시", "일 끝나고 8시",
// "학원 끝나고 9시". (After the time it says nothing: "6시 퇴근 후 헬스".)
const AFTER_WORK = /(?:(?<![가-힣])퇴근\s*(?:후|하고|하면|해서|하자마자)|(?<![가-힣])(?:일|학원|수업|회사|야근|근무|업무|알바|강의)\s*(?:끝나고|끝나면|마치고|끝난\s*후|마친\s*후))(?:에|엔)?\s*$/;
// What may be glued to an evening word ("영화를", "파티에", "술약속").
const EVENING_GLUE = "에|엔|은|는|을|를|이|가|도|랑|이랑|하고|약속|예약|모임";
const EVENING_AFTER = new RegExp(`^\\s*(?:${EVENING_WORD})(?:${EVENING_GLUE})?(?![가-힣])`);
// One word between the time and the evening word: "8시 친구랑 저녁" (who with: any
// evening word) or "7시 크리스마스 파티" (a name ending in a party word: EVENING_HEAD only).
const EVENING_AFTER_WORD = new RegExp(`^\\s+([가-힣A-Za-z]+)\\s+(?:(${EVENING_HEAD})|(?:${EVENING_WORD}))(?:${EVENING_GLUE})?(?![가-힣])`);
// Two words between, a name ending in a party word: "8시 크리스마스 이브 디너", "7시 회사 팀 회식".
const EVENING_AFTER_TWO = new RegExp(`^\\s+([가-힣A-Za-z]+)\\s+([가-힣A-Za-z]+)\\s+(?:${PARTY_HEAD})(?:${EVENING_GLUE})?(?![가-힣])`);
// A word of a name, not a step done first ("은행 들렀다 회식", "일 끝내고 디너").
const VERB_END = /(?:고|서|며|면|다|러|요)$/;
// The word between that says who with ("친구랑", "가족하고", "동기들과").
const COMPANION = /(?:랑|하고|와|과)$/;
// A word between that is the plan itself or a step before it, so the evening word is
// something later ("9시 회의 후 회식", "9시 치과 저녁엔 쉬기", "10시 퇴근 후 회식",
// "11시 점심 회식", "9시 운동하고 저녁"). (Schedule words count too, except a birthday's.)
const NOT_BETWEEN =
  /^(?:후|전|뒤|다음|끝나고|끝나면|마치고|퇴근|출근|등교|점심|런치|낮|아침|오전|오후|새벽|브런치|조식|조찬|운동|공부|청소|정리|준비|작업|업무|근무|숙제|과제|빨래|일하고)/;
// (Before the time a bare "한잔" may be anything's: "커피 한잔 9시".)
const EVENING_BEFORE = new RegExp(`(?<![가-힣])(?:${EVENING_WORD.replace("|한\\s?잔", "")})(?:은|는|도|이|가)?\\s*$`);
// The word after "8시 영화" that keeps it an evening plan ("영화 약속", "공연 관람"); any
// other word makes it something done about it ("공연 예매 오픈", "디너 메뉴 회의"). Who with
// and where ("영화 민수랑", "회식 강남역") keep it too.
const EVENING_NEXT = new RegExp(`^(?:(?:약속|예약|모임|보기|보러|관람|시작|가기|가자|있음|참석|같이|함께|파티|회식)(?:${PARTICLE})?|[가-힣]+(?:이랑|랑|하고|역|에서))$`);
// A last word after the evening word is taken as where or who ("8시 송년회 강남", "7시
// 파티 홍대") unless it is work done about it ("공연 예매", "파티 준비", "콘서트 티켓팅").
const EVENING_NOT_NEXT =
  /^(?:예매|티켓|오픈|메뉴|수당|신청|청소|알바|대관|리허설|준비|장소|연습|공지|정산|결제|섭외|세팅|장식|리뷰|후기|접수|투표|취소|조사|검색|알아보|정하|문의|일정|회의|미팅|시간|계획|기획|공고|모집|장보기|예산|홍보)/;
// A part with one of these keeps a bare 7-11시 morning ("8시 영화 (조조)").
const MORNING = /아침|조식|조찬|출근|등교|모닝|브런치|오전|조조/;
// A memo title that names a gathering: an evening plan for a line under it that says nothing but
// its time or where ("동기 모임" over "토요일 7시" / "신촌역 2번 출구 앞") ...
const GATHERING = /모임|약속|동창회|동문회|반창회|번개|친목|계모임|정모|벙개/;
// ... unless it is a daytime one ("스터디 모임", "등산 모임", "골프 약속", "점심 약속", "병원 약속").
const DAYTIME_PLAN =
  /스터디|공부|독서|조찬|아침|브런치|점심|런치|오전|등산|산행|운동|러닝|조깅|라이딩|자전거|테니스|축구|풋살|배드민턴|골프|낚시|기도|예배|미사|봉사|병원|치과|진료|검진|상담|회의|미팅|면접|수업|레슨|강의|세미나|학부모|육아|엄마|맘/;

// A meeting point's words: a place ("강남역", "3번 출구", "회사 앞", "2층 로비") or a number.
const PLACE_WORD =
  /^(?:[가-힣A-Za-z]{2,}(?:역|점)|역|[가-힣A-Za-z]*(?:출구|입구|정문|후문|로비|광장|공원|카페|식당|호텔|빌딩|타워|터미널|공항|주차장|앞|근처|맞은편|건너편))(?:에서|에)?$/;
const PLACE_NUM = /^[A-Za-z]?\d+[A-Za-z]?(?:번|층|호|번지|번출구|게이트)?(?:에서|에)?$/;

/**
 * Whether `s` (a line's words without its date/time) is only a meeting point ("강남역 3번
 * 출구", "회사 앞"): at least one place word, nothing but places and numbers otherwise,
 * no schedule word. Such a line is the where of the memo's own plan (see findSchedules).
 */
function meetingPoint(s: string): boolean {
  const ws = s
    .replace(LIST_MARK, "")
    .replace(/[(),.·:;~\-–—[\]/|]/g, " ")
    .split(/\s+/)
    .filter((w) => w && !/^(?:에|에서|엔|은|는|부터)$/.test(w));
  return ws.length > 0 && ws.length <= 5 && ws.some((w) => PLACE_WORD.test(w)) && ws.every((w) => PLACE_WORD.test(w) || PLACE_NUM.test(w)) && !KEYWORDS.test(s);
}

/** Whether an evening word stands right next to a time: `before`/`after` are the text on either side. */
function eveningNextTo(before: string, after: string): boolean {
  if (EVENING_BEFORE.test(before) || AFTER_WORK.test(before)) return true;
  // "8시에 영화", "8시엔 회식": a particle on the time does not part them.
  after = after.replace(/^(?:에는|에|엔)(?=\s)/, "");
  if (EVENING_PLACE_AFTER.test(after)) return true;
  // A word that may not stand between: the plan itself or a step before it.
  const stepOrPlan = (w: string) => NOT_BETWEEN.test(w) || (KEYWORDS.test(w) && !/^(?:생일|생신|기념일)/.test(w));
  let m = EVENING_AFTER.exec(after);
  if (!m) {
    // One word between: who with ("8시 친구랑 저녁") or a party's name ("7시 생일 파티").
    m = EVENING_AFTER_WORD.exec(after);
    if (m) {
      const w = m[1];
      if (stepOrPlan(w)) return false;
      if (!COMPANION.test(w) && !m[2]) return false;
    } else {
      // Two words of a party's name ("8시 크리스마스 이브 디너").
      m = EVENING_AFTER_TWO.exec(after);
      if (!m || [m[1], m[2]].some((w) => stepOrPlan(w) || VERB_END.test(w))) return false;
    }
  }
  const rest = after.slice(m[0].length);
  // The end, or a mark, a bracket, a number or Latin ("7시 파티 (홍대)", "8시 영화 2장").
  if (/^\s*(?:$|[^\s가-힣])/.test(rest)) return true;
  const w = /^\s+([가-힣]+)/.exec(rest);
  if (!w) return false;
  if (EVENING_NEXT.test(w[1])) return true;
  // The last word of the part (where or who): "8시 송년회 강남", "7시 파티 홍대".
  const last = /^\s+[가-힣]+\s*(?:$|[^\s가-힣A-Za-z])/.test(rest);
  return last && !EVENING_NOT_NEXT.test(w[1]) && !KEYWORDS.test(w[1]);
}

// "12/15 → 12/20 연기", "내일 회의 모레로 연기": a schedule moved; the earlier date/time is the old one.
// The stems of 연기하다, 변경하다, 미루다, 옮기다, 바꾸다, 바뀌다, (앞)당기다 and 늦추다 in any
// tense ("미뤘음", "미뤄짐", "옮겼어", "바꿨다", "바뀌었음", "변경됐어요", "연기했습니다",
// "당겼음", "앞당김"). (당기다 / 늦추다 only as a word of their own: not "담당", "당일".)
const MOVE_STEM =
  "연기|변경|미뤄|미뤘|미룬|미룸|미루|옮겨|옮겼|옮김|옮긴|옮기|바뀜|바뀌|바뀐|바뀔|바꿈|바꿨|바꿔|바꾼|바꾸|앞당|(?<![가-힣])(?:당겼|당겨|당김|당긴|당기|늦춰|늦췄|늦춤|늦춘|늦추)";
const MOVED = new RegExp(MOVE_STEM);
// The words that say so, whole with their endings ("연기된", "변경됨", "미뤄진"): not in the title.
// (With what changed, when that is the time or the day: "시간 변경", "날짜 변경됨".)
const MOVE_WORD = new RegExp(`(?<![가-힣])(?:(?:시간|날짜|일자|요일|일정)\\s*)?(?:${MOVE_STEM})[가-힣]*`, "g");
// The stems of the moves to later (연기, 미루다, 늦추다).
const LATER = /연기|미뤄|미뤘|미룬|미룸|미루|늦춰|늦췄|늦춤|늦춘|늦추/;
// An arrow between an old and a new date/time: "→", "->", "=>", "⇒", ">>", "▶", ...
const ARROW_SRC = "(?:→|--?>|==?>|⇒|➡|➔|>>|▶|►)";
// A moved one's change word at the end of a title ("병원 예약 변경됨").
const MOVE_TAIL = new RegExp(`\\s+(?:(?:시간|날짜|일자|일정)\\s*)?(?:${MOVE_STEM})[가-힣]*$`);
// Its done forms ("변경됨", "연기했음", "미뤄짐", "미뤘음", "옮김", "바뀜", "앞당김", "늦췄어").
const MOVE_DONE = /(?:됨|됐|되었|했|함|짐|졌|뤘|룸|겼|김|뀜|뀌었|꿨|꿈|춤|췄)[가-힣]*$/;
const ARROW = new RegExp(`\\s*${ARROW_SRC}\\s*`, "g");
const ARROW_ONE = new RegExp(ARROW_SRC);
// Plans that run over days: "여행 12/20 → 12/22" gives the first and the last day, not a move.
const MULTI_DAY = /여행|출장|휴가|연수|캠프|입원|방학|전시|축제|투어|숙박|합숙|훈련/;
// "회의 취소", "취소됨", "캔슬됐어": the schedule is off (not "취소 수수료", "취소표", "취소 신청").
const CANCEL_WORD = /(?:취소|캔슬)(?!\s*(?:수수료|위약금|규정|정책|신청|요청|문의|방법|기한|가능|여부|접수|처리|환불|버튼|표|율|료))/;
// The same words with their endings ("취소됨", "취소하고"), to drop from a moved one's title.
const CANCEL_WORD_G = new RegExp(`${CANCEL_WORD.source}[가-힣]*`, "g");
// A date's part that says it is off: cancelled, "안 감", "없어짐" - no schedule.
// Also called off ("파토", "파토남") or not going ("불참", "안 가", "못 감", "못 가게 됨"); not a
// 불참 that names a paper or a step about it ("불참 사유서 제출", "불참 신청", "불참 여부").
const CANCELLED = new RegExp(
  `${CANCEL_WORD.source}|(?<![가-힣])안\\s*(?:감|가)(?![가-힣])|(?<![가-힣])안\\s*가기로|(?<![가-힣])없어(?:짐|졌)` +
    `|(?<![가-힣])파토(?:남|냄|됨|났[가-힣]*|나서|나고|됐[가-힣]*)?(?![가-힣])` +
    `|(?<![가-힣])불참(?:함|합니다|할\\s*예정|예정|확정|했[가-힣]*)?(?![가-힣])(?!\\s*(?:사유|신청|통보|여부|의사|자|인원|명단|처리|시|하면|할\\s*경우))` +
    `|(?<![가-힣])못\\s*(?:감|가(?![가-힣])|가게|가기로|갈\\s*듯|가요|가겠|갔[가-힣]*)`,
);
// Between two dates: the first one's cancel word ends it ("내일 회의 취소, 모레 3시로", "취소하고 모레로").
const CANCEL_THEN = new RegExp(`${CANCEL_WORD.source}[가-힣]*\\s*[,;·]?\\s*$`);
// A date's part that says it was put off with no new date ("12/22 7시 모임 다음으로 미룸", "회의 연기",
// "(연기)", "송년회 연기 (날짜 미정)", "회의 보류", "회의 나중에", "추후 진행"): the written date no longer
// holds. (A move with a new date or time is a move instead: "내일 회의 모레로 연기", see movesOf.)
// A bare 연기/보류 only with nothing but marks after it, up to the end or a "," / ";" before a side
// clause ("회의 연기, 날짜는 추후", "회의 보류; 나머지는 다음으로"); "연기 신청", "연기 수업" are other things.
// 추후/나중에/다음으로 only at the end, or before 진행/다시/하기로 ("장소 추후 공지" is not).
// Not a plan once put off and now on ("미뤘던 건강검진 내일 9시", "미뤄둔 치과", "연기됐던 회의",
// "미뤄진 회의 내일 3시": a participle before a noun), nor only if ("미뤄지면 연락").
const POSTPONED = new RegExp(
  `(?<![가-힣])(?:연기|보류)(?:됨|됐|되었|했|함|합니다|하기로|된대|한대|중)(?!던)` +
    `|(?<![가-힣])(?:연기|보류)(?=\\s*(?:[(\\[][^()\\[\\]]*[)\\]])?[\\s.!~)\\]]*(?:$|[,;]))` +
    `|(?<![가-힣])(?:미룸|미뤄(?!\\s*(?:왔던|온|둔|뒀던|두었던|놨던|놓은|놓았던)|지면|질\\s*경우|지거나|(?:진|졌던|졌었던)\\s+(?!듯|것|거|걸|상태|모양)[가-힣])|미뤘(?!던)|미루기로)` +
    `|(?<![가-힣])(?:나중에|다음으로|추후(?:에|로)?)(?=\\s*(?:(?:진행|다시|하기로|하자|보기로|보자|잡기로|잡자|만나기로|만나자)[가-힣]*)?\\s*(?:[(\\[][^()\\[\\]]*[)\\]])?[\\s.!~)\\]]*$)`,
  "g",
);
// A 보류 / 나중에 / 다음으로 / 추후 about something else than the plan: after a comma, colon or
// bracket with words of their own (not a schedule word) before it ("내일 3시 회의, 자세한 건 나중에",
// "(안건 보류)", "회의 안건: 예산 보류"), or right after such a subject ("회의 결과는 추후").
// "(보류)", "회의, 나중에", "모임은 다음으로" still put the plan off.
const SIDE_SUBJECT =
  /(?<![가-힣])(?:결과|안건|\d+\s*차|자세한\s*(?:건|것|내용|사항)|세부\s*(?:사항|내용)|나머지(?:\s*건)?|남은\s*건|다른\s*건|장소|정산|후기|뒤풀이|뒷풀이)(?:은|는|도)?\s*$/;
const FILLER = /(?<![가-힣])(?:그냥|일단|우선|아마도?|결국|걍|좀|다시|전부|모두)(?![가-힣])/g;
// In the clause after a plan that is off ("회의 연기, 대신 4시 미팅", "회의 보류, 2시 회의는 진행"): a
// leading "대신" and a last "(은/는) 진행" are not in its title ("미팅", "회의").
// A time just before a word ("3시 ", "3시 반 ", "15:00 ", "3pm "), see postponed.
const ACTING_TIME = /(?:\d\s*시(?:\s*\d{1,2}\s*분|\s*반)?|\d:\d{2}|\d\s*[ap]\.?m\.?)\s*$/i;
const THEN_LEAD =/(?<![가-힣])(?:그\s*)?대신(?:에)?(?![가-힣])/g;
const THEN_TAIL = /(?:은|는|도)?\s*(?:(?:그대로|예정대로)\s*)?진행(?:함|됨|합니다|예정)?$/;

/** Whether a date's part `part` says it was put off with no new date (see POSTPONED). */
function postponed(part: string): boolean {
  for (const m of part.matchAll(POSTPONED)) {
    // A bare 연기 right after a time, with no schedule word before it, is acting ("내일 3시 연기, 노래
    // 레슨", "내일 3시 연기"), not putting off: "내일 3시 회의 연기" still is.
    if (m[0] === "연기") {
      const before = part.slice(0, m.index);
      if (ACTING_TIME.test(before) && !KEYWORDS.test(before)) continue;
    }
    if (/^(?:보류|나중에|다음으로|추후)/.test(m[0])) {
      const before = part.slice(0, m.index);
      const cut = Math.max(...[",", ";", ":", "：", "(", "["].map((c) => before.lastIndexOf(c)));
      const clause = cut >= 0 ? before.slice(cut + 1).replace(FILLER, " ") : "";
      // (Not when the clause is the plan's own date: "메모: 내일 3시 보류".)
      if (cut >= 0 && /[\p{L}\p{N}]/u.test(clause) && !KEYWORDS.test(clause) && !/\d|오늘|내일|모레|글피|[월화수목금토일]요일/.test(clause)) continue;
      // A clause about the outcome, 결과 or (in brackets) 발표 ("면접 (결과 발표는 추후)", "면접, 결과
      // 발표는 추후"): about something else, though 발표 is a schedule word.
      if (cut >= 0 && (/^\s*결과/.test(clause) || ("([".includes(before[cut]) && /^\s*발표/.test(clause)))) continue;
      if (SIDE_SUBJECT.test(before)) continue;
    }
    return true;
  }
  return false;
}
// A meal word with 로 after a moved-to date ("모레 저녁 약속 → 일요일 점심으로"): part of the new date.
const MEAL_RO = /^\s*(?:아침|점심|저녁)\s*(?:으로|로)(?![가-힣])/;

/** What a moved schedule changes; see movesOf. */
type Moves = {
  /** Old dates: no schedule of their own. */
  old: Set<DateTok>;
  /** Old times: taken by no date. */
  stale: Set<TimeTok>;
  /** The time a date takes, when it is not the one next to it. */
  force: Map<DateTok, TimeTok>;
  /** New dates: a schedule even without a schedule word ("12/15 → 12/20 연기"). */
  targets: Set<DateTok>;
  /** The arrows and the change words: not in the title. */
  drop: Span[];
};

/**
 * A moved schedule on a line with a change word: the date/time after an arrow
 * ("12/15 3시 → 12/20 3시 연기", "내일 3시 → 5시로 변경") or followed by 로/으로
 * ("내일 회의 모레로 연기") is the new one, and the date before it (with its times) the
 * old one. A new date with no time of its own keeps the old time ("12/15 3시 회의 →
 * 12/20로 연기" is 12/20 at 3시); a new time alone moves the old date's time.
 * The change word may be in any tense ("미뤘음", "옮겼어", "바뀌었음", "앞당김").
 * Without a change word, more lines are moves too: an arrow followed by nothing but
 * a date/time ("내일 2시 면접 → 모레 2시", "금요일 미팅 → 월요일", "치과 12/15 → 12/18";
 * see byArrowMove), an arrow from a time to a time ("내일 3시 → 5시 회의"), and a cancelled
 * one followed by a date/time with 로 ("내일 회의 취소, 모레 3시로", "취소하고 모레 3시로";
 * the cancel word is then not in the title either). A time moved to a time with the line's
 * date after them ("회의 2시 → 3시 (내일)", "미팅 3시에서 4시 반으로 늦춰짐 (내일)") moves that
 * date's time. A new bare hour is read in the old one's half of the day (see inheritHalf).
 * A range written with 부터/까지 may be moved to ("내일 3시부터 5시까지 회의를 4시부터 6시까지로 변경":
 * 16:00~18:00; its "까지" is not in the title).
 * Null when the line says nothing moved.
 */
function movesOf(line: string, all: DateTok[], times: TimeTok[]): Moves | null {
  const moved = MOVED.test(line);
  const arrows = [...line.matchAll(ARROW)].map((m) => ({ s: m.index!, e: m.index! + m[0].length }));
  if (!moved && !arrows.length && !CANCEL_WORD.test(line)) return null;
  const toks: (Span & { d?: DateTok; t?: TimeTok })[] = [...all.map((d) => ({ s: d.s, e: d.e, d })), ...times.map((t) => ({ s: t.s, e: t.e, t }))].sort((p, q) => p.s - q.s);
  // line[a, b) with the dates and times blanked out (as \u0000).
  const blanked = (a: number, b: number) => {
    const seg = line.slice(a, b).split("");
    for (const k of toks) for (let i = Math.max(k.s, a); i < Math.min(k.e, b); i++) seg[i - a] = "\u0000";
    return seg.join("");
  };
  const RO = /\u0000\s*(?:으로|로)(?![가-힣])/;
  const hasWord = (s: string) => /[\p{L}\p{N}]/u.test(s);
  // Without a change word, an arrow moves a schedule when what follows it (up to the
  // next arrow) is only a date/time:
  //   - with a time or 로 ("내일 2시 면접 → 모레 2시(로)", "내일 3시 회의 → 5시");
  //   - a bare date when the arrow's left side has words of its own ("금요일 미팅 →
  //     월요일", "치과 예약 12/15 → 12/18"), unless they name days away ("제주 여행
  //     12/20 → 12/22" reads as a trip's first and last day: left as two dates).
  //     "12/15 → 12/20" (no words) and "12/15 → 12/20 회의" (words after) stay two days;
  // and a time right after a time ("내일 3시 → 5시 회의"): the time moved, whatever follows.
  const byArrowMove = (tok: Span & { d?: DateTok; t?: TimeTok }, arrow: Span) => {
    if (tok.t && times.some((t) => t.e === arrow.s)) return true;
    const end = arrows.find((a) => a.s > tok.s)?.s ?? line.length;
    // (A meal word with 로 is part of the new date: "→ 일요일 점심으로" is like "→ 일요일로".)
    const rest = blanked(tok.s, end).replace(/\u0000\s*(?:아침|점심|저녁)\s*((?:으로|로)(?![가-힣]))/, "\u0000$1");
    if (hasWord(rest.replace(new RegExp(RO.source, "g"), ""))) return false;
    if (times.some((t) => t.s >= tok.s && t.e <= end) || RO.test(rest)) return true;
    const from = [...arrows].reverse().find((a) => a.e <= arrow.s)?.e ?? 0;
    const left = blanked(from, arrow.s);
    return hasWord(left) && !MULTI_DAY.test(left);
  };
  // The first date/time of each new part: right after an arrow, or the one followed by 로.
  const pivots: { tok: (typeof toks)[number]; arrow?: Span }[] = [];
  for (const a of arrows) {
    const tok = toks.find((k) => k.s === a.e);
    if (tok) pivots.push({ tok, arrow: a });
  }
  // ("4시부터 6시까지로": a range written with 부터/까지 moved to; its 까지 is not in the title.)
  const untilRo: Span[] = [];
  for (const k of toks) {
    const ro = /^(까지)?(?:으로|로)(?![가-힣])/.exec(line.slice(k.e));
    if (!ro) continue;
    if (ro[1] && k.t) untilRo.push({ s: k.e, e: k.e + 2 });
    else if (ro[1]) continue;
    // "모레 3시로": the part starts at the date before the time.
    const d = k.t && all.find((x) => x.e <= k.s && !line.slice(x.e, k.s).trim());
    const tok = d ? toks.find((x) => x.d === d)! : k;
    if (!pivots.some((p) => p.tok === tok)) pivots.push({ tok });
  }
  if (!pivots.length) return null;
  const m: Moves = { old: new Set(), stale: new Set(), force: new Map(), targets: new Set(), drop: [] };
  const cancels: Span[] = [];
  const meals: Span[] = [];
  for (const { tok, arrow } of pivots) {
    const left = [...all].reverse().find((d) => d.e <= tok.s && d !== tok.d);
    if (!left) {
      // "회의 2시 → 3시 (내일)", "미팅 3시에서 4시 반으로 늦춰짐 (내일)": a time moved to a time
      // (an arrow or "에서" between them) on a line whose only date is elsewhere.
      const prev = tok.t && times.find((t) => t.e <= tok.s && (arrow ? arrow.s === t.e : /^\s*에서\s*$/.test(line.slice(t.e, tok.s))));
      // (The date: the next one, with nothing but the change word before it, "4시 반으로 늦춰짐
      // (내일)", or the line's only date a few words on, "3시 → 5시 회의 내일"; no list mark between.)
      const d = prev && all.find((x) => x.s >= tok.e);
      const gap = d ? line.slice(tok.e, d.s).replace(/^\s*(?:으로|로)(?![가-힣])/, "").replace(MOVE_WORD, "") : "";
      if (!prev || !d || /[,;/|·]/.test(gap) || m.force.has(d)) continue;
      if (/[\p{L}\p{N}]/u.test(gap) && (all.length !== 1 || gap.trim().length > 12)) continue;
      m.force.set(d, tok.t!);
      m.stale.add(prev);
      inheritHalf(prev, tok.t!);
      continue;
    }
    const between = line.slice(left.e, tok.s);
    // "내일 회의 취소, 모레 3시로" / "취소하고 모레 3시로": the cancelled one moved there.
    const byCancel = !arrow && CANCEL_THEN.test(between);
    const byArrow = !!arrow && byArrowMove(tok, arrow);
    if (!moved && !byCancel && !byArrow) continue;
    // (Without an arrow, a list mark between means two schedules: "12/14 회의, 12/20로 출장 연기".)
    if (!arrow && !byCancel && /[,;/|·]/.test(between)) continue;
    for (const x of between.matchAll(CANCEL_WORD_G)) cancels.push({ s: left.e + x.index!, e: left.e + x.index! + x[0].length });
    const newTime = tok.t ?? times.find((t) => tok.d && t.s >= tok.e && !line.slice(tok.e, t.s).trim());
    const oldTimes = times.filter((t) => t.s >= left.e && t.e <= tok.s && t !== newTime);
    // "내일 저녁 6시 → 7시": the new bare hour is read in the old one's half of the day.
    if (newTime && oldTimes.length) inheritHalf(oldTimes[oldTimes.length - 1], newTime);
    if (tok.d) {
      m.old.add(left);
      m.targets.add(tok.d);
      // "모레 저녁 약속 → 일요일 점심으로": neither meal word is in the title ("약속").
      const meal = arrow && MEAL_RO.exec(line.slice(tok.e));
      if (meal) {
        meals.push({ s: tok.e, e: tok.e + meal[0].length });
        const om = /^\s*(?:아침|점심|저녁)(?![가-힣])/.exec(line.slice(left.e));
        if (om) meals.push({ s: left.e, e: left.e + om[0].length });
      }
      if (!newTime && oldTimes.length) m.force.set(tok.d, oldTimes.shift()!);
    } else m.force.set(left, tok.t!);
    oldTimes.forEach((t) => m.stale.add(t));
  }
  // (No change word and nothing moved: the line is as before, arrows and all.)
  if (!moved && !m.old.size && !m.force.size) return null;
  m.drop = [...arrows, ...cancels, ...meals, ...untilRo, ...[...line.matchAll(MOVE_WORD)].map((x) => ({ s: x.index!, e: x.index! + x[0].length }))];
  return m;
}

/**
 * The part [L, R) of the line each date's title comes from. When another date
 * follows after some words ("내일 3시 회의 / 금요일 4시 치과"), the line is cut at
 * the last list mark between them, else just before the next date, so each title
 * holds only its own words ("회의", "치과"). Dates with only times or marks between
 * them ("12/15, 12/16 회의", "내일 3시, 금요일 4시 치과") share one part.
 * When the line starts with words before its first date and no list mark comes
 * between two dates ("출발 12/20 도착 12/22"), each date's words are the ones in
 * front of it: the cut is right after the date (and its time, and a particle).
 */
function regionsOf(line: string, dates: DateTok[], times: TimeTok[]): Map<DateTok, [number, number]> {
  const hasWords = (a: number, b: number) => wordsBetween(line, times, a, b);
  const out = new Map<DateTok, [number, number]>();
  const lead = dates.length > 1 && hasWords(0, dates[0].s);
  // Just after `d`: its time right after it ("12/20 3시") and a particle glued on.
  const after = (d: DateTok) => {
    let p = d.e;
    const sp = /^\s*/.exec(line.slice(p))![0].length;
    const t = times.find((x) => x.s === p + sp);
    if (t) p = t.e;
    const part = new RegExp(`^(?:${PARTICLE})(?![가-힣])`).exec(line.slice(p));
    return part ? p + part[0].length : p;
  };
  let from = 0;
  let group: DateTok[] = [];
  dates.forEach((d, i) => {
    const prev = dates[i - 1];
    if (prev && hasWords(prev.e, d.s)) {
      let [cut, next] = cutBetween(line, prev.e, d.s);
      if (cut === d.s && lead) cut = next = Math.min(after(prev), d.s);
      group.forEach((g) => out.set(g, [from, cut]));
      group = [];
      from = next;
    }
    group.push(d);
  });
  group.forEach((g) => out.set(g, [from, line.length]));
  return out;
}

// Sensitive words. A memo with one anywhere lends no title (see hasSensitive);
// a dated line with one gives no event unless the word names an errand (see ERRAND_AFTER), and
// never with secret digits besides its date and time (see secretIn).
// (암호 but not 암호화폐 / 암호학; pw, pwd, passwd, passcode, p/w, CVC, CVV, secret, API key as whole
// Latin words, not "secret santa"; 핀 / 핀번호 as a whole word, not "핀셋"; "비 번" spaced. 토큰 / token
// only with a value after it, a run of letters with a digit or "_" ("토큰 ghp_ab12", "token: x_1"):
// "토큰 이코노미 강의", "토큰 발급" are no secret.)
const SENSITIVE = new RegExp(
  "비밀\\s*번호|비번|(?<![가-힣])비\\s+번(?=$|[^가-힣]|(?:은|는|이|도|을)(?![가-힣]))|패스워드|패스\\s*코드|암호(?!화|학)|보안\\s*코드|공인\\s*인증(?:서)?" +
    "|(?<![A-Za-z])(?:password|passwd|passcode|pwd|pw|p\\/w|PIN|OTP|CVC|CVV|api\\s*key|apikey|secret(?!\\s*santa))(?![A-Za-z])|(?<![A-Za-z])api\\s*키" +
    "|(?<![가-힣])핀(?=$|[^가-힣]|(?:은|는|이|가|을|를|도)(?![가-힣]))|핀\\s*번호|계좌(?:\\s*번호)?|카드\\s*번호|주민\\s*(?:등록\\s*)?번호|인증\\s*번호" +
    "|(?<![A-Za-z가-힣])(?:토큰|token)(?=\\s*(?:[:：=]|은|는|이|가)?\\s*[A-Za-z0-9._\\-]*[\\d_][A-Za-z0-9._\\-]*)",
  "i",
);
const SENSITIVE_G = new RegExp(SENSITIVE.source, "gi");
// Counts and places, not secrets ("2층", "3번 출구", "3번 창구", "2호선", "4명", "2건", "2개", "8자리",
// "3회", "2번째", "1장", "101호"): one to three digits only ("110123456789 건" is a number).
const COUNT_UNIT = "층|번\\s*(?:출구|창구)|번째|호선|호|명|개|건|자리|회|장";
const NOT_SECRET_NUM = new RegExp(`(?<!\\d)\\d{1,3}\\s*(?:${COUNT_UNIT})(?![가-힣])`, "g");
// Right after a sensitive word: an errand about it, so the line is a plan and not a note of the
// secret ("계좌 개설하러", "비번 바꾸러", "카드번호 분실신고", "계좌 확인 2건", "OTP 1개 수령", "비밀번호
// 8자리 이상으로 변경"): a particle (을/를/이/가/은/는/도) and a count may stand between.
const ERRAND_AFTER = new RegExp(
  `^(?:은|는|이|가|을|를|도)?\\s*(?:\\d{1,3}\\s*(?:${COUNT_UNIT})(?:\\s*(?:이상|이하|이내|미만))?(?:으로|로)?\\s*)?` +
    "(?:개설|해지|변경|바꾸|바꿔|바꿀|바꿈|분실|재발급|발급|확인|수령|신청|이체|초기화|재설정|찾기|찾으러|등록|만들|만드|갱신|정지)",
);
// Numbers that are secrets on their own: a resident number ("900101-1234567") or a card number
// ("1234-5678-9012-3456", "1234.5678.9012.3456", 16 digits straight: "1234567812345678", or an
// Amex 4-6-5: "3782 822463 10005").
const SECRET_NUMBER =
  /(?<!\d)\d{6}\s*-\s*[1-8]\d{6}(?!\d)|(?<!\d)\d{4}[-\s.]\d{4}[-\s.]\d{4}[-\s.]\d{3,4}(?!\d)|(?<!\d)\d{4}[-\s.]\d{6}[-\s.]\d{5}(?!\d)|(?<!\d)\d{16}(?!\d)/;
// A URL that carries a secret in its query ("?pwd=...", "&token=...", "?api_key=...", "?apikey=",
// "?secret=", "?pass=", "?access_token=", "?auth=").
const SECRET_QUERY = /(?:https?:\/\/|www\.)\S*[?&#](?:[\w-]*[_-])?(?:pwd|passwd|password|pass|token|key|apikey|secret|auth)=/i;
// A door code: 현관 / 공동현관 / 도어락 with digits and a "*" or "#" ("현관 1234#", "도어락 *1234#").
const DOOR_CODE = /(?:현관|도어\s*[락록])[^\n]{0,12}?(?:[*#]\s*\d{3,10}|\d{3,10}\s*[*#])/;
// An account number right after a bank's name ("신한 110-123-456789", "카카오뱅크 3333-01-1234567",
// "국민은행: 123456-01-123456"): groups of 2-7 digits joined by "-" (or one run), 10 digits or more
// in all ("우리 2026-12-15" is a date).
const BANK_ACCOUNT = new RegExp(
  "(?<![가-힣A-Za-z])(?:신한|국민|우리|하나|농협|기업|카카오|토스|케이|SC제일|SC|씨티|새마을|우체국|수협|신협)(?:\\s*(?:은행|뱅크|금고))?" +
    "\\s*[:：]?\\s*(\\d{2,7}(?:\\s*-\\s*\\d{2,7}){1,3}|\\d{10,14})(?![\\d-])",
  "gi",
);
const bankAccount = (text: string) => [...text.matchAll(BANK_ACCOUNT)].some((m) => m[1].replace(/\D/g, "").length >= 10);
/** A secret by its shape alone, whatever the words around it (see SECRET_NUMBER and below). */
const secretShape = (text: string) => SECRET_NUMBER.test(text) || SECRET_QUERY.test(text) || DOOR_CODE.test(text) || bankAccount(text);
// Another sensitive word right after one: the two are one name ("공인인증서 비밀번호 변경").
const SENSITIVE_NEXT = new RegExp(`^(?:의)?\\s*(?:${SENSITIVE.source})`, "i");
/**
 * Whether `line` has a sensitive word that does not name an errand right after it (see
 * ERRAND_AFTER; of two in a row, the errand goes after the last: "공인인증서 비밀번호 변경").
 */
const bareSecretWord = (line: string) =>
  [...line.matchAll(SENSITIVE_G)].some((w) => {
    const rest = line.slice(w.index! + w[0].length);
    return !ERRAND_AFTER.test(rest) && !SENSITIVE_NEXT.test(rest);
  });

/**
 * Whether `line` holds a secret, `dates` and `others` being its date and time words (their
 * digits are no secret, but a date written after a sensitive word may be one: see below).
 */
function secretIn(line: string, dates: Span[], others: Span[]): boolean {
  if (SECRET_NUMBER.test(line)) return true;
  const words = [...line.matchAll(SENSITIVE_G)];
  if (!words.length) return false;
  const spans = [...dates, ...others];
  const rest = line.split("");
  for (const sp of spans) for (let i = sp.s; i < sp.e; i++) rest[i] = " ";
  if (/\d/.test(rest.join("").replace(NOT_SECRET_NUM, " "))) return true;
  // A secret written like a date anywhere after its word ("비밀번호는 내 생일 12월 15일", "비번
  // 힌트 12/15", "비번 기억: 3/15"), or like a time right after it ("PIN: 3시").
  return words.some((w) => {
    const at = w.index! + w[0].length;
    if (dates.some((sp) => sp.s >= at && /^\d/.test(line.slice(sp.s)))) return true;
    const gap = /^\s*(?:[:：=\-]|은|는|이|가|도)?\s*/.exec(line.slice(at))![0].length;
    return spans.some((sp) => sp.s === at + gap && /^\d/.test(line.slice(sp.s)));
  });
}

/**
 * Whether a memo line holds a secret number: a sensitive word (see hasSensitive) with digits other
 * than its date/time ("비번 1234", "계좌 110-123-456789", "OTP 123456", "zoom 암호 778899"; not 1-3
 * digit counts: "계좌 확인 2건", "8자리"), or followed by a written date ("비밀번호는 내 생일 12월
 * 15일"), or a resident or card number. Such a line gives no event. "계좌 개설하러 내일 3시 은행" and
 * "비밀번호는 생일" hold none (findSchedules also drops a dated line whose sensitive word names no
 * errand, see bareSecretWord, and one with a secret by its shape, see secretShape).
 * Used by: findSchedules (through secretIn); exported for checks.
 */
export function secretLine(line: string, now: Date = new Date()): boolean {
  const used: boolean[] = new Array(line.length).fill(false);
  const dates = findDates(line, used, ymd(now));
  return secretIn(line, dates, findTimes(line, used));
}

/**
 * Whether `text` (a whole memo) has anything sensitive anywhere: a sensitive word (비밀번호, 비번,
 * "비 번", 패스워드, password, passwd, pw, p/w, pwd, passcode, 패스코드, 암호, 보안코드, CVC, CVV,
 * 공인인증, PIN, 핀, 핀번호, OTP, secret, API key / API 키, 토큰 / token with a value, 계좌, 카드번호,
 * 주민(등록)번호, 인증번호), a resident or card number (dashed, dotted, 16 straight, Amex 4-6-5), an
 * account number after a bank's name, a door code ("현관 1234#"), or a URL with a pwd= / pass= /
 * token= / key= / apikey= / secret= / auth= query. Digits or not: such a memo lends no title at
 * all: neither its own title nor another line becomes an event's title (a dated line with nothing
 * else is "메모 일정").
 * Used by: findSchedules.
 */
export function hasSensitive(text: string): boolean {
  return SENSITIVE.test(text) || secretShape(text);
}
// Days away from the date ("전날", "당일", "다음날", "이틀 전"). In brackets after a date they are an
// aside about it ("9시 건강검진 (전날 저녁 9시부터 금식)"); with a time right after, outside brackets
// too ("수술, 전날 9시부터 금식"): no event of its own and not in the title.
// ("3일 전", not "12월 15일 전까지".)
const AWAY_DAY = "전날|전전날|다음\\s*날|익일|이튿날|하루\\s*(?:전|뒤|후)|이틀\\s*(?:전|뒤|후)|(?<!\\d)(?<!월\\s*)\\d{1,2}\\s*일\\s*전";
const AWAY_END = "(?=$|[^가-힣]|(?:에는|에도|에|엔|부터|까지|은|는|도|의|밤|저녁|아침|새벽)(?![가-힣]))";
const AWAY_ASIDE = new RegExp(`[(\\[](?=[^()\\[\\]]*(?<![가-힣])(?:${AWAY_DAY}|당일)${AWAY_END})[^()\\[\\]]*[)\\]]`, "g");
// (Not 다음날 / 익일 / 이튿날 right after a range mark: the end of the range, see END_DAY.)
const AWAY_TIME = new RegExp(
  `(?<![가-힣])(?!(?<=(?:~|-|–|〜|부터)\\s*)(?:${END_DAY}))(?:${AWAY_DAY})(?:에는|에|엔|은|는|도|의)?\\s*(?:(?:${MER})\\s*)?(?=\\d{1,2}\\s*(?:시|:\\d{2}))[^,;/|·]*`,
  "g",
);
// Under a memo title that is off or done ("송년회 (취소됨)"), a line keeps its own schedule only with
// a schedule word or a task of its own ("금요일 7시 팀장님 면담", "내일 3시 보고서 정리"); "12/22 7시
// 을지로" is the cancelled plan's where.
const OWN_PLAN = new RegExp(`${KEYWORDS.source}|면담|정리|작성|준비|처리|확인|검토|연락|전화|통화|공부|운동|청소|과제|숙제|업무|보고`, "i");
// A time whose only words are a step before the day's real plan ("6시 기상 후 7시 비행기",
// "알람 후", "출발 준비 후", "1시 기상하고 3시 영화"): no event when another time of the line has
// words of its own.
const ROUTINE_STEP = /^\s*(?:기상|출발\s*준비|알람)\s*(?:후|하고)[\s,.]*$/;

/** A range with a date on both sides, "d1 t1 ~ d2 t2" (see crossRanges); `sep` is the mark between. */
type Cross = { d1: DateTok; t1: TimeTok; d2: DateTok; t2: TimeTok; sep: Span };
// The mark of a range between two dates/times (RANGE_SEP without its 에서, which needs a 까지).
const RANGE_GAP = /^\s*(?:~|-|–|〜|부터)\s*$/;

/**
 * Ranges with a date on both sides ("12/15 14:00~12/17 17:00", "12월 15일 오후 2시 ~ 12월 17일 오후
 * 5시", "12월 15일 오후 2시부터 12월 17일 오후 5시까지", "내일 3시~모레 5시", "12/15 14:00~12/15 17:00";
 * the second date may be a bare "N일" in the first one's month, "12/20 23시~21일 1시", or 다음날 /
 * 다음 날 / 익일 / 이튿날, "내일 밤 10시~다음날 새벽 2시", see findDates): one timed event from the first
 * date and time to the second (its endDate the second date when later). Each time is read as written
 * beside its own date, but on the next day after an evening start (18:00 or later), or after 다음날 /
 * 익일, a bare end takes the reading that makes the shortest span ("12/20 22시~12/21 2시": 02:00, not
 * 14:00; "내일 10시~익일 2시": the bare start too, 22:00~02:00), and after a start written in 24-hour
 * form an "H:MM" end is 24-hour ("12/20 22:00~12/21 2:00"); explicit ends stay as written. On one day
 * the two are read as one range ("12/15 10시~12/15 2시": 10:00~14:00, see readRange). `t1` is changed in place to hold the
 * whole range (its end counted from d1's midnight, DAY or more: a later day). `bad`: such a range
 * that cannot be one (its end not after its start, a past date, more than 60 days, a time range on
 * either side): the line then gives no event at all, never two separate ones.
 */
function crossRanges(line: string, all: DateTok[], times: TimeTok[], moves: Moves | null): { ok: Cross[]; bad: boolean } {
  const ok: Cross[] = [];
  const timeRight = (d: DateTok) => times.find((t) => t.s >= d.e && !line.slice(d.e, t.s).trim());
  const inMove = (d: DateTok) => !!moves && (moves.old.has(d) || moves.targets.has(d) || moves.force.has(d));
  for (const d1 of all) {
    const t1 = timeRight(d1);
    if (!t1) continue;
    const sep = /^\s*(?:~|-|–|〜|부터|에서)\s*/.exec(line.slice(t1.e));
    const d2 = sep && all.find((d) => d.s === t1.e + sep[0].length);
    if (!sep || !d2) continue;
    const t2 = timeRight(d2);
    // (No time after the second date: no such range; see unreadRange.)
    if (!t2 || !sepHolds(sep[0], line.slice(t2.e)) || inMove(d1) || inMove(d2)) continue;
    const dd = d1.date && d2.date ? dayDiff(d1.date, d2.date) : -1;
    let range: { start: number; end?: number; broken?: true } | null = null;
    if (dd < 0 || dd > 60 || d1.endDate || d2.endDate || t1.end != null || t2.end != null || t1.broken || t2.broken || !t1.clock || !t2.clock) range = null;
    else if (dd === 0) {
      // (On one written day the end must be on it too: "12/15 오후 3시~12/15 오후 1시" is none.)
      const r = t1.nextDay || t2.nextDay ? null : readRange(t1.clock, t1.start, t2.clock);
      range = r && r.end != null && r.start < DAY && r.end <= DAY ? r : null;
    } else {
      // (Minutes from d1's midnight; 밤 1-5시 is the night after its date.)
      const lag = t1.nextDay ? DAY : 0;
      const off = dd * DAY + (t2.nextDay ? DAY : 0) - lag;
      // Each side's readings: a bare hour as read alone (and untouched since: no morning step or
      // evening word moved it) may be the other half of the day too (not a bare 12: noon).
      const readings = (t: TimeTok) => {
        const c = t.clock!;
        if (!ambiguous(c) || c.h === 12 || t.nextDay || t.start !== resolveClock(c)) return [t.start];
        const am = c.h * 60 + c.m;
        return [am, am + 12 * 60];
      };
      let ends = readings(t2);
      // (An "H:MM" end after a 24-hour start is 24-hour too, see below: it says its half.)
      const end24 = !!t2.clock.colon && !t1.clock.mer && t1.clock.h >= 13;
      // "12/20 23시~12/21 자정": 자정 / 24시 / 24:00 written with a later date is that date's 00:00 (the
      // date names the day the end is on: 23:00~00:00, one hour; not the next midnight, 25 hours).
      if (t2.clock.h === 24 && t2.start === DAY) ends = [0];
      // "12/20 22:00~12/21 2:00", "22시~21일 2:00": after a start written in 24-hour form (13 or
      // later), an "H:MM" end is 24-hour too (as in one line, see endLiteral).
      if (end24 && ends.length > 1) ends = [t2.clock.h * 60 + t2.clock.m];
      // A bare end on the next day after an evening start ("12/20 22시~12/21 2시", "오늘 22시~내일 2시",
      // "밤 11시~12/21 1시", "오후 10시~12/21 6시"), or after 다음날 / 익일 / 이튿날 ("내일 10시~익일 2시"):
      // the readings that make the shortest span (02:00 the next day, not 14:00). A bare start before
      // 다음날 / 익일 takes the reading nearest before its end too ("10시~익일 2시": 22:00~02:00). Other
      // bare ends (two days or more later, or after a daytime start) keep their own reading.
      const nextDay = dd * DAY - lag === DAY;
      const starts = d2.endWord && nextDay ? readings(t1) : [t1.start];
      if (ends.length > 1 && !(nextDay && (d2.endWord || (!t1.nextDay && t1.start >= 18 * 60)))) ends = [t2.start];
      let best: { start: number; end: number } | null = null;
      for (const s of starts) {
        for (const e of ends) {
          const end = off + e;
          if (end > s && (!best || end - s < best.end - best.start)) best = { start: s, end };
        }
      }
      // Gate: over 24 hours only with both times saying their half (오전/오후/..., 24-hour, "09시",
      // 자정/정오; "2:00" after "22:00"): "12/20 22시~19일 2시" (a month), "12/30 23시~1일 2시" (39 hours),
      // "12월 20일 3시 ~ 21일 4시" (25 hours) are none; "12/20 오후 3시~22일 오후 5시" stays.
      if (best && best.end - best.start > DAY && (ambiguous(t1.clock) || (ambiguous(t2.clock) && !end24))) best = null;
      range = best;
    }
    if (!range || range.broken || range.end == null) return { ok, bad: true };
    t1.start = range.start;
    t1.end = range.end;
    delete t1.endAt;
    delete t1.amb;
    delete t1.follow;
    ok.push({ d1, t1, d2, t2, sep: { s: t1.e, e: t1.e + sep[0].length } });
  }
  return { ok, bad: false };
}

/**
 * Whether `line` holds a range of dates or times that was not read as one: a range mark (~, -, –,
 * 〜, 부터; 에서 with a 까지 after the second) between two times, two dates or a time and a date, or
 * "부터"/"에서" after a time (date) and "까지" after the next time (date) with words between them
 * ("9시부터 근무 6시까지"; no list mark between). Such ranges become one token when read (see findTimes,
 * findDates, crossRanges: `joined`), so what is left was not, and the line gives no event: a
 * written time must not end up elsewhere than written. A date then a time ("12/15 - 3시") is no
 * range, and neither are marks with words around them ("3시 회의 ~ 4시 미팅", "3~4명", "1~2시간").
 */
function unreadRange(line: string, all: DateTok[], times: TimeTok[], joined: Set<TimeTok>): boolean {
  const toks = [...all.map((x) => ({ s: x.s, e: x.e, time: undefined })), ...times.map((x) => ({ s: x.s, e: x.e, time: x }))].sort((p, q) => p.s - q.s);
  const until = (i: number) => {
    // ("12/17 오후 5시까지": after a date, past its time.)
    let j = i;
    if (!toks[j].time && toks[j + 1]?.time && !line.slice(toks[j].e, toks[j + 1].s).trim()) j++;
    return /^\s*까(?:지|진)/.test(line.slice(toks[j].e));
  };
  for (let i = 0; i + 1 < toks.length; i++) {
    const p = toks[i], q = toks[i + 1];
    if (q.s < p.e || (!p.time && q.time)) continue;
    const gap = line.slice(p.e, q.s);
    if (p.time && !q.time && joined.has(p.time)) continue;
    if (RANGE_GAP.test(gap) || (/^\s*에서\s*$/.test(gap) && until(i + 1))) return true;
    if (!!p.time === !!q.time && /^\s*(?:부터|에서)/.test(gap) && !/[,;/|·]/.test(gap) && until(i + 1)) return true;
  }
  return false;
}

// URLs, blanked out of a line (with their numbers and times).
const URL_G = /(?:https?:\/\/|www\.)\S+/gi;

/**
 * "내일 오후 7시 저녁 ~ 9시", "내일 오후 3시 회의 ~ 5시까지", "12/20 오후 3시 회의 ~ 12/21 오전 10시": a title
 * between a start and "~ end", where the part after the "~" is only a time (or a date and its time), maybe
 * with 까지 / 쯤 / 경, up to the end of the line. That is one range with its title after it: `raw` is
 * returned as "내일 오후 7시~ 9시 저녁" (else unchanged). With words after the end too ("3시 회의 ~ 4시
 * 미팅") they are two plans.
 */
function titleInRange(raw: string, today: string): string {
  if (!/[~〜\-–]/.test(raw) || raw.includes("~~")) return raw;
  const blank = (u: string) => "\u0001".repeat(u.length);
  const line = raw.replace(URL_G, blank).replace(FILE_NAME, blank);
  const used: boolean[] = new Array(line.length).fill(false);
  const dates = findDates(line, used, today);
  const times = findTimes(line, used);
  const toks: (Span & { t?: TimeTok })[] = [...dates.map((d) => ({ s: d.s, e: d.e })), ...times.map((t) => ({ s: t.s, e: t.e, t }))].sort((p, q) => p.s - q.s);
  const single = (t?: TimeTok) => !!t && t.end == null && !t.broken;
  for (let i = 0; i + 1 < toks.length; i++) {
    const p = toks[i], q = toks[i + 1];
    if (!single(p.t)) continue;
    const gap = /^(\s+[^~〜\-–,;/|·()[\]\d\u0001]*\p{L}[^~〜\-–,;/|·()[\]\d\u0001]*?)\s*([~〜\-–])\s*$/u.exec(line.slice(p.e, q.s));
    if (!gap) continue;
    let end = q.e;
    if (!q.t) {
      // A date: its time right after it ("~ 12/21 오전 10시").
      const r = toks[i + 2];
      if (!r || !single(r.t) || line.slice(q.e, r.s).trim()) continue;
      end = r.e;
    } else if (!single(q.t)) continue;
    // (Up to the end, a list mark, a closing "." / "!" or a bracket: "~ 9시 (강남)", "~ 5시, 모레 2시 치과".)
    const tail = /^(까지|까진|쯤|경)?(?=\s*(?:$|[,;/|·(\[]|[.!]+\s*$))/.exec(line.slice(end));
    if (!tail) continue;
    const at = end + tail[0].length;
    const mark = p.e + gap[0].lastIndexOf(gap[2]);
    return `${raw.slice(0, p.e)}${raw.slice(mark, at)} ${gap[1].trim()}${raw.slice(at)}`;
  }
  return raw;
}

// A bare "N일" that no date took ("21일 결과 공유"; not a count or a length: "3~5일", "3일간", "2일째",
// "5일 전", "주 3일", "1일 1회", "3박 4일") or a day word (다음날, 익일, 이튿날, 전날, 당일): a day the line names but
// no event would hold. See the gates in findSchedules.
const LOOSE_DAY = new RegExp(
  `(?<![\\d./:~〜\\-–])(?<!\\d\\s*[~〜\\-–]\\s*)(?<!(?:^|[^가-힣]|매)(?:주|월|달)\\s*)(?<!(?<![가-힣])(?:매|하루|격|총|약)\\s*)(?<!\\d\\s*박\\s*)\\d{1,2}\\s*일` +
    `(?!\\s*(?:간|동안|째|차|치|전|후|뒤|이내|내|내내|만에|마다|정도|가량|씩|짜리|연속|이상|이하|넘게|안에|\\d+\\s*(?:회|번|식|끼))(?![가-힣]))(?=$|[^가-힣]|(?:${PARTICLE})(?![가-힣]))` +
    `|(?<![가-힣])(?:${END_DAY}|전전날|전날|당일)(?=$|[^가-힣]|(?:${PARTICLE}|${MER})(?![가-힣]))`,
  "g",
);

/** Every schedule-like expression in `text`, in reading order (see the rules at the top). */
export function findSchedules(text: string, now: Date, opts: ScheduleOpts = {}): ScheduleGuess[] {
  const today = ymd(now);
  const nowMin = now.getHours() * 60 + now.getMinutes();
  const lines = (text ?? "").split(/\r\n|\r|\n/);
  const out: ScheduleGuess[] = [];
  // The memo's own title as the plan of a line that only says where ("회식" over "금요일 7시
  // 강남역 3번 출구": 회식 at 19:00): when it has a schedule or evening word and no date of its
  // own (and is not cancelled). An evening title makes such a line's bare 7-11시 evening.
  const fb = (opts.fallback ?? "").trim();
  // A title that says the plan is off or done ("치과 취소", "회식 (불참)", "완료: 치과"): a line that
  // would take it (nothing but a date/time, or only where) is no schedule either.
  const fbOff = !!fb && (CANCELLED.test(fb) || DONE_LEAD.test(fb) || doneMark(fb, false) || /^\s*~~.+~~\s*$/.test(fb));
  const fbUsable = !!fb && !findDates(fb, new Array(fb.length).fill(false), today).length && !fbOff;
  // (A gathering's title counts too: "동기 모임", "동창회", "친구 약속"; not "스터디 모임", "골프 약속".)
  const fbGathering = GATHERING.test(fb) && !DAYTIME_PLAN.test(fb);
  const fbEvening = fbUsable && (eveningNextTo("", ` ${fb}`) || fbGathering) && !MORNING.test(fb);
  // (Not a title about work for an evening plan, "회식 장소 예약": its line's hour is unclear.)
  const fbEveningWord = new RegExp(`(?<![가-힣])(?:${EVENING_WORD})`).test(fb);
  const ctxTitle = fbUsable && (fbEvening || (KEYWORDS.test(fb) && !fbEveningWord)) ? titleOf(fb, []) : "";
  // A memo with anything sensitive anywhere, its title included ("비번\nabcd1234\n내일 3시"): no
  // title is borrowed from its title or another line (a secret may sit on a line of its own, below
  // its word); a dated line without words of its own is "메모 일정" (see hasSensitive).
  const secretMemo = hasSensitive(text ?? "") || hasSensitive(fb);
  lines.forEach((raw0, li) => {
    // (Not the title's own line.)
    const ctx = !!ctxTitle && raw0.trim() !== fb;
    // A done to-do ("[x] 12/15 보고서 제출"): nothing left to plan.
    if (DONE_LEAD.test(raw0)) return;
    // "내일 오후 7시 저녁 ~ 9시": read as "내일 오후 7시~ 9시 저녁" (see titleInRange).
    const raw = titleInRange(raw0, today);
    // URLs and file names (with their numbers and times) are blanked out but keep their length.
    const blank = (u: string) => "\u0001".repeat(u.length);
    // (A URL is not in the title either.)
    const urls: Span[] = [...raw.matchAll(URL_G)].map((x) => ({ s: x.index!, e: x.index! + x[0].length }));
    // (`lineC` still has the asides below, for the cancel and done words in them: "(당일 취소 불가)".)
    const lineC = raw.replace(URL_G, blank).replace(FILE_NAME, blank);
    // An aside about a day away from the date ("(전날 저녁 9시부터 금식)", "전날 9시부터 금식"):
    // blanked out like a URL (no event of its own) and not in the title. Not 다음날 / 익일 / 이튿날 on a
    // line that says it moved ("내일 3시 회의를 다음날 5시로 옮김") or as the next item of a list ("내일
    // 3시~4시, 다음날 3시~4시 교육"): a date there (see findDates).
    let line = lineC;
    const nUrls = urls.length;
    const afterDay = new RegExp(`^(?:${END_DAY})`);
    const listOrArrow = new RegExp(`(?:[,;]|${ARROW_SRC})\\s*$`);
    for (const re of [AWAY_ASIDE, AWAY_TIME]) {
      line = line.replace(re, (m: string, at: number) => {
        if (re === AWAY_TIME && afterDay.test(m) && (MOVED.test(lineC) || listOrArrow.test(lineC.slice(0, at)))) return m;
        urls.push({ s: at, e: at + m.length });
        return blank(m);
      });
    }
    const used: boolean[] = new Array(line.length).fill(false);
    const all = findDates(line, used, today);
    if (!all.length) return;
    const times = findTimes(line, used);
    // A secret on the line ("비밀번호 1215 (12월 15일 생일)", "OTP 123456", "계좌 110-...", "은행 비번
    // abcd", "pw qwerty"): no event, so it is not copied into the calendar. A sensitive word counts
    // as an errand only with one right after it ("내일 3시 비밀번호 변경됨", "계좌 개설하러 내일 3시
    // 은행", see ERRAND_AFTER), and then only with no number but the date, time and counts. Digits
    // in a URL count.
    if (secretShape(raw) || bareSecretWord(raw) || secretIn(raw, all, [...times, ...urls.slice(nUrls)])) return;
    // A range written that cannot be read as one ("10:00~10:00", "오후 3시~2시"): no event (a time
    // written must end up in the event as written, or not be offered at all).
    if (times.some((t) => t.broken)) return;
    // "12/15 3시 → 12/20 3시 연기": only the new date/time (the old ones are dropped from the title).
    const moves = movesOf(line, all, times);
    // "12/15 14:00~12/17 17:00 워크숍": one event from the first date and time to the second; the
    // second date and time are part of it (no event of their own, not in the title).
    const cross = crossRanges(line, all, times, moves);
    if (cross.bad || unreadRange(line, all, times, new Set(cross.ok.map((c) => c.t1)))) return;
    const absorbed = new Set(cross.ok.map((c) => c.d2));
    // (다음날 / 익일 after a range mark that did not end a range read as one: no event.)
    if (all.some((d) => d.endWord && !absorbed.has(d))) return;
    const old = all.filter((d) => moves?.old.has(d));
    const dates = all.filter((d) => d.date && !old.includes(d) && !absorbed.has(d));
    // Past dates cut the line too: "지난주 금요일 미팅 후속, 내일 3시 회의" -> "회의".
    // (A moved one does not: the new date's title has the words of both.)
    const regions = regionsOf(line, all.filter((d) => !old.includes(d) && !absorbed.has(d)), times);
    // No other date between a date and a time ("12/15 회의, 12/16 2시": 2시 is the 16th's).
    const dateBetween = (a: number, b: number) => all.some((d) => d.s >= a && d.s < b);
    // The day and minutes of `d` at `time`, read in the line part [L, R): a bare 7-11
    // is evening with an evening word right next to it ("7시 파티", "영화 8시"), 밤 1-5시 is the next day.
    const wordsFrom = new Map<TimeTok, number>();
    const timing = (d: DateTok, time: TimeTok, L: number, R: number): { date: string; start: number; end?: number } => {
      let { start, end } = time;
      if (time.amb) {
        const part = line.slice(L, R).split("");
        for (const sp of [...all, ...times]) if (sp !== time) for (let i = Math.max(sp.s, L); i < Math.min(sp.e, R); i++) part[i - L] = " ";
        const text = part.join("");
        // (Comma-joined ranges: the words after the last of them, see groupWords.)
        const before = text.slice(0, Math.max(0, time.s - L)), after = text.slice(Math.max(0, (wordsFrom.get(time) ?? time.e) - L));
        // (Or the memo's title is an evening plan and the line says nothing more than where:
        // "회식" over "금요일 7시 강남역 3번 출구" or over "금요일 7시".)
        const rest = `${before} ${after}`;
        const evening =
          eveningNextTo(before, after) ||
          (ctx && fbEvening && (meetingPoint(rest) || !/[\p{L}\p{N}]/u.test(rest))) ||
          // (A bare hour moved from an evening one: "내일 7시 파티 → 8시".)
          (!!time.follow && timing(d, time.follow, L, R).start >= 12 * 60);
        if (evening && !MORNING.test(text)) {
          if (time.endAt != null) {
            // An end that says its half stays as written: only the start turns evening, and only
            // when it is still before that end ("7시~오후 9시 파티": 19:00~21:00; "8시~09:30 파티",
            // "9시~11am 파티" stay in the morning).
            if (start + 12 * 60 < endAfter(time.endAt, start)) {
              start += 12 * 60;
              end = endAfter(time.endAt, start);
            }
          } else if (end == null || end === DAY || end + 12 * 60 <= DAY) {
            // (A bare end moves with it, but not past midnight; an end at midnight stays: "11시~자정 파티".)
            start += 12 * 60;
            if (end != null && end !== DAY) end += 12 * 60;
          }
        }
      }
      let date = time.nextDay ? addDays(d.date!, 1) : d.date!;
      // A start at the midnight that ends the day ("내일 자정", "밤 12시 30분"): the next day's 00:xx.
      if (start >= DAY) {
        date = addDays(date, 1);
        start -= DAY;
        if (end != null) end -= DAY;
      }
      return { date, start, end };
    };
    // First every date picks its time (so the titles below can drop all of them).
    // (A moved schedule's old times are taken by none.)
    const taken = new Set<TimeTok>([...(moves?.stale ?? []), ...cross.ok.map((c) => c.t2)]);
    const found: { d: DateTok; time?: TimeTok; L: number; R: number; then?: boolean }[] = [];
    // Dates and times left out on purpose (past, cancelled or put off, done): no leftover for the
    // gate below. ("오늘 9시" already started, "회의 취소", "(완료)".)
    const ignored = new Set<Span>();
    const ignoreTimes = (L: number, R: number) => times.forEach((t) => t.s >= L && t.e <= R && !taken.has(t) && ignored.add(t));
    const off = (s: string) => CANCELLED.test(s) || postponed(s);
    // After a date's part [L, R) that is off: the clause after the "," / ";" that ends the off
    // words and comes last before a time, when it has words of its own (not only "대신", particles
    // or the time: "연기, 5시로" stays none) and is not off itself. [its start, that time], or null.
    const thenClause = (L: number, R: number): [number, TimeTok] | null => {
      let c = L;
      while (c < R && !(",;".includes(lineC[c]) && off(lineC.slice(L, c)))) c++;
      if (c >= R) return null;
      const t = times.find((x) => !taken.has(x) && x.s > c && x.e <= R);
      if (!t || dateBetween(c, t.s)) return null;
      for (let i = c + 1; i < t.s; i++) if (",;".includes(lineC[i])) c = i;
      if (off(lineC.slice(c + 1, R))) return null;
      const p = line.slice(c + 1, R).split("");
      for (const x of times) for (let i = Math.max(x.s, c + 1); i < Math.min(x.e, R); i++) p[i - c - 1] = " ";
      const own = p.join("").replace(/\u0001/g, " ").replace(THEN_LEAD, " ").replace(new RegExp(`(?<![가-힣])(?:${PARTICLE})(?![가-힣])`, "g"), " ");
      return /[\p{L}\p{N}]/u.test(own) ? [c + 1, t] : null;
    };
    for (const d of dates) {
      const [L0, R] = regions.get(d)!;
      let L = L0;
      let time: TimeTok | undefined;
      // "내일 회의 취소", "금요일 회식 안 감": off, so nothing to add. (Not a moved one's
      // new date, whose part holds the old one's words: "내일 회의 취소, 모레 3시로".)
      // Nor one put off with no new date ("12/22 7시 모임 다음으로 미룸", "회의 연기 (날짜 미정)").
      const then = !moves?.targets.has(d) && !moves?.force.has(d) && off(lineC.slice(L, R));
      if (then) {
        // Unless a clause after a "," / ";" has a time and words of its own and is not off itself
        // ("내일 3시 회의 연기, 대신 4시 미팅", "보류, 2시 회의는 진행"): that clause alone, at its time.
        const after = thenClause(L, R);
        if (!after) {
          ignored.add(d);
          ignoreTimes(L, R);
          continue;
        }
        [L, time] = after;
        ignoreTimes(L0, L);
      } else {
        const forced = moves?.force.get(d);
        if (forced && !taken.has(forced)) time = forced;
        else {
          const near =
            times.find((t) => !taken.has(t) && t.s >= d.e && t.s - d.e <= 20 && !dateBetween(d.e, t.s)) ??
            [...times].reverse().find((t) => !taken.has(t) && t.e <= d.s && d.s - t.e <= 8 && !dateBetween(t.e, d.s));
          // A range of days with a time ("12/15~17 오후 2시 워크숍"): no schedule. An all-day event
          // would drop the written time (left in the title), and a timed one has no single reading
          // (each day at 14:00, or from the first day's 14:00?); no other line reads it as either.
          if (d.endDate && near) {
            taken.add(near);
            continue;
          }
          if (!d.endDate) time = near;
        }
      }
      if (time) {
        // Already started today: a note about it, not a plan.
        const w = timing(d, time, L, R);
        if (w.date === today && w.start < nowMin) {
          ignored.add(d);
          ignored.add(time);
          continue;
        }
        taken.add(time);
      } else {
        if (d.strength === 0) continue;
        // The schedule word must be in this date's own part of the line.
        if (d.strength === 1 && !KEYWORDS.test(line.slice(L, R)) && !/^\s*까(?:지|진)/.test(line.slice(d.e)) && !moves?.targets.has(d)) continue;
      }
      found.push({ d, time, L, R, then });
    }
    // Ranges joined by a comma share the words after the last of them, also for an evening word
    // ("7~9시, 10~11시 파티": both evening; see timing).
    const groupWords = (group: typeof found) => {
      if (group.length < 2) return;
      const last = group[group.length - 1].time!;
      for (const g of group) wordsFrom.set(g.time!, last.e);
    };
    // More times later in a date's part, after other words ("내일 3시 치과, 4시 회의"):
    // each one more schedule on that day, with the words up to the next one (cut
    // like regionsOf cuts between dates).
    for (let i = 0; i < found.length; i++) {
      const f = found[i];
      if (!f.time) continue;
      let prev = f.time;
      const R0 = f.R;
      const more = times.filter((t) => !taken.has(t) && t.s >= f.time!.e && t.e <= R0).sort((p, q) => p.s - q.s);
      const add: typeof found = [];
      // The ones that share the words after the last of them ("3~4시, 5~6시 회의": both "회의").
      let group: typeof found = [f];
      for (const t of more) {
        if (dateBetween(prev.e, t.s)) continue;
        if (!wordsBetween(line, times, prev.e, t.s)) {
          // Ranges joined by a comma ("내일 3~4시, 5~6시 회의", "10시~12시, 오후 2시~4시 교육"): each one
          // more event of its own, all with the words after the last (each part reaches to the end).
          if (prev.end == null || t.end == null || !/^\s*[,;]\s*$/.test(line.slice(prev.e, t.s))) continue;
          // A bare later range takes the half of the day of the one before it when that puts it within
          // 6 hours after it ("3시~5시, 7시~9시": 19:00~21:00, as a list runs in order), else keeps
          // its own reading ("오후 2~3시, 11~12시": 11:00~12:00, not 23:00); not an end that says its half.
          if (t.clock && ambiguous(t.clock) && t.endAt == null) {
            const v = (t.clock.h % 12) * 60 + t.clock.m + (prev.start % DAY >= 12 * 60 ? 12 * 60 : 0);
            const shift = v - t.start;
            if (shift && v >= prev.end && v - prev.end <= 6 * 60 && t.end + shift <= DAY && t.end + shift > v) {
              t.start = v;
              t.end += shift;
              if (v >= 12 * 60) delete t.amb;
            }
          }
          taken.add(t);
          const g = { d: f.d, time: t, L: t.s, R: R0 };
          add.push(g);
          group.push(g);
          prev = t;
          continue;
        }
        const [cut, next] = cutBetween(line, prev.e, t.s);
        groupWords(group);
        for (const g of group) g.R = cut;
        taken.add(t);
        const g = { d: f.d, time: t, L: next, R: R0 };
        add.push(g);
        group = [g];
        prev = t;
      }
      groupWords(group);
      // (An added one that already started today is dropped, but its words still leave the others.)
      const keep = add.filter((a) => {
        const w = timing(a.d, a.time!, a.L, a.R);
        if (w.date === today && w.start < nowMin) ignored.add(a.time!);
        return !(w.date === today && w.start < nowMin);
      });
      found.splice(i + 1, 0, ...keep);
      i += keep.length;
    }
    // Done ones are no plan: struck through ("~~내일 3시 치과~~") or with a done mark in
    // their own part ("내일 3시 치과 (완료), 모레 4시 회의" keeps only the 회의).
    const struck = [...raw.matchAll(/~~(?!~)(.+?)~~/g)].map((x) => ({ s: x.index! + 2, e: x.index! + x[0].length - 2 }));
    const done = (f: (typeof found)[number]) => {
      const at = f.time ?? f.d;
      if (struck.some((x) => at.s >= x.s && at.e <= x.e)) return true;
      const part = lineC.slice(f.L, f.R);
      // (A last 했음/끝냄 is done only today or before: "토요일 1시 결혼식 참석 했음" is arranged.)
      return doneMark(part, /까지|까진/.test(part), f.d.date! <= today);
    };
    // A step before the day's plan ("내일 6시 기상 후 7시 비행기", "6시 기상 후 7시 운동"): only the
    // plan, when another time of the line has words of its own.
    const ownWords = (f: (typeof found)[number]) => {
      const p = line.slice(f.L, f.R).split("");
      for (const sp of [...all, ...times]) for (let i = Math.max(sp.s, f.L); i < Math.min(sp.e, f.R); i++) p[i - f.L] = " ";
      return p.join("").replace(/\u0001/g, " ");
    };
    const hasWords = (f: (typeof found)[number]) => /[\p{L}\p{N}]/u.test(ownWords(f).replace(new RegExp(`^\\s*(?:${PARTICLE})(?![가-힣])`), ""));
    const step = (f: (typeof found)[number]) =>
      !!f.time && ROUTINE_STEP.test(ownWords(f)) && found.some((g) => g !== f && !!g.time && hasWords(g));
    // (Held until the whole line is read: a leftover range piece in any title drops them all.)
    const lineOut: ScheduleGuess[] = [];
    // The date and time each guess of lineOut was made from (same order).
    const madeFrom: { d: DateTok; time?: TimeTok }[] = [];
    for (const f of found) {
      if (done(f) || step(f)) {
        ignored.add(f.d);
        if (f.time) ignored.add(f.time);
      }
    }
    for (const { d, time, L, R, then } of found.filter((f) => !done(f) && !step(f))) {
      const spans: Span[] = time ? [d, time] : [d];
      // As written; when the date and time are apart, the two joined by a space.
      const parts = spans.slice().sort((p, q) => p.s - q.s);
      // (A moved one's old time with its new date: the date first.)
      if (time && moves?.force.get(d) === time) parts.splice(0, 2, d, time);
      // (A range with a date on both sides: from its first date to its second time.)
      const cr = cross.ok.find((c) => c.d1 === d && c.t1 === time);
      const matched = cr
        ? raw.slice(cr.d1.s, cr.t2.e)
        : parts.length === 2 && parts[0].e <= parts[1].s && !line.slice(parts[0].e, parts[1].s).trim()
          ? raw.slice(parts[0].s, parts[1].e)
          : parts.map((p) => raw.slice(p.s, p.e).trim()).join(" ");
      // The title: this date's part of the line without any date or chosen time in it
      // (nor a URL, nor a move's arrow and change words, nor a cross-date range's mark).
      const drop = [...dates, ...old, ...absorbed, ...cross.ok.map((c) => c.sep), ...taken, ...urls, ...(moves?.drop ?? [])]
        .filter((sp) => sp.s >= L && sp.e <= R)
        .map((sp) => ({ s: sp.s - L, e: sp.e - L }));
      // A piece of a range still in the words ("5~6시 회의", "21일~", "~9 저녁"): a written time
      // that the event would not hold as written, so no event for the line at all (see leftoverRange).
      // (URLs, file names and asides are blanked out in `line`.)
      if (leftoverRange(line.slice(L, R), drop)) return;
      let title = titleOf(raw.slice(L, R), drop);
      // ("회의 연기, 대신 4시 미팅": "미팅"; "보류, 2시 회의는 진행": "회의".)
      if (then) title = title.replace(THEN_LEAD, " ").replace(THEN_TAIL, "").replace(/\s+/g, " ").trim() || title;
      // A later date's last 했음/끝냄 (arranged, see DONE_TAIL_DID) is not in the title.
      if (d.date! > today && DONE_TAIL_DID.test(lineC.slice(L, R).replace(/\u0001+/g, " ").trimEnd())) {
        title = title.replace(DONE_TAIL_DID_TITLE, "").trim() || title;
      }
      // Nothing of its own but where, under a title that says it is off ("치과 취소" over "내일 3시",
      // "송년회 (취소됨)" over "12/22 7시 을지로"): no schedule word or task of its own (see OWN_PLAN).
      if (fbOff && raw0.trim() !== fb && !OWN_PLAN.test(title)) {
        ignored.add(d);
        if (time) ignored.add(time);
        continue;
      }
      // A moved one's object particle before the date it moved to ("회의를 다음날 3시로 변경"): "회의".
      if (moves) title = title.replace(/(?<=[가-힣]{2})(?:을|를)$/, "");
      // Only where to meet: the memo's title says what ("회식"). (Not in a memo with a secret.)
      if (ctx && !secretMemo && meetingPoint(title)) title = ctxTitle;
      if (!title) {
        // Nothing but the date on that line: the memo's title, else another line of it; in a memo
        // with anything sensitive anywhere, neither (see secretMemo): the generic "메모 일정".
        const other = secretMemo ? undefined : lines.find((l, i) => i !== li && titleOf(l, []));
        title = (!secretMemo && fb && fb !== raw0.trim() ? titleOf(fb, []) : "") || (other ? titleOf(other, []) : "") || "메모 일정";
      }
      const w = time ? timing(d, time, L, R) : undefined;
      const start = w?.start;
      const date = w?.date ?? d.date!;
      // (Minutes from `date`'s midnight: DAY or more is on a later day, "23:00~01:00", "23:30".)
      const end = start == null ? undefined : w!.end ?? start + 60;
      const endOk = start != null && end! > start;
      // endDate: an all-day range's last day; for a timed one only the day its end is on, when
      // that is a later day (a date range only gets a time when moved to or in a clause after an
      // off one, see above: then that time on its first day, as the calendar always opened it).
      const endDate = start == null ? d.endDate : endOk && end! >= DAY ? addDays(date, Math.floor(end! / DAY)) : undefined;
      lineOut.push({
        title,
        date,
        ...(endDate ? { endDate } : {}),
        // (No end when it cannot be after the start.)
        ...(start != null ? { start: hhmm(start), ...(endOk ? { end: hhmm(end! % DAY) } : {}) } : {}),
        allDay: start == null,
        matched: matched.replace(/\s+/g, " ").trim(),
      });
      madeFrom.push({ d, time });
    }
    // Gate: every date and time word of a date's part is accounted for. Each date, time, bare "N일"
    // and day word (다음날, 익일, 이튿날, 전날, 당일; see LOOSE_DAY) in the part a guess came from must
    // be one a guess holds (its date, start, end or endDate), the old side of a move, an aside
    // (blanked above), or left out on purpose (past, repeating, cancelled, done: `ignored`). One left
    // over ("12/20 3시 회의 - 21일 결과 공유", "내일 3시 4시 회의", "내일 3시 수술 전날 금식") is a day
    // or time the event would not hold as written: no event from that part.
    const accounted = new Set<Span>([...old, ...absorbed, ...(moves?.stale ?? []), ...cross.ok.map((c) => c.t2), ...ignored]);
    madeFrom.forEach((m) => {
      accounted.add(m.d);
      if (m.time) accounted.add(m.time);
    });
    const looseDays: Span[] = [...line.matchAll(LOOSE_DAY)]
      .map((x) => ({ s: x.index!, e: x.index! + x[0].length }))
      .filter((x) => !used.slice(x.s, x.e).some(Boolean));
    // (Also a "~" that ends the part, before a next date that gives no event: "12/20 오후 3시 회의 ~
    // 12/21", "내일 10시 시험 ~ 12/20". With an event there too, two plans: "12/15 3시 회의 ~ 12/16 5시
    // 회의", like "3시 회의 ~ 4시 미팅".)
    const danglingTo = (L: number, R: number) => {
      if (R >= line.length || !/[~〜]\s*$/.test(line.slice(L, R))) return false;
      const next = all.find((d) => d.s >= R);
      return !next || !madeFrom.some((m) => m.d === next);
    };
    const leftOver = (L: number, R: number) =>
      [...all.filter((d) => d.date), ...times].some((t) => t.s >= L && t.e <= R && !accounted.has(t)) ||
      looseDays.some((x) => x.s >= L && x.e <= R) ||
      danglingTo(L, R);
    const unsure = new Set(madeFrom.filter((m) => leftOver(...regions.get(m.d)!)).map((m) => m.d));
    // (The same event twice, "내일 오전 9~10시, 9~10시 회의": once.)
    const seen = new Set<string>();
    lineOut.forEach((g, k) => {
      const key = `${g.date}|${g.endDate}|${g.start}|${g.end}|${g.allDay}|${g.title}`;
      if (unsure.has(madeFrom[k].d) || seen.has(key)) return;
      seen.add(key);
      out.push(g);
    });
  });
  return out;
}

/** The first schedule-like expression in `text`, or null. */
export function findSchedule(text: string, now: Date, opts: ScheduleOpts = {}): ScheduleGuess | null {
  return findSchedules(text, now, opts)[0] ?? null;
}

/**
 * The key two guesses share when they are the same schedule: the date/time words
 * and the title, spaces ignored ("내일 오후 3시 치과" = "내일 오후3시 치과", but
 * "내일 3시 치과" and "내일 3시 미용실" differ).
 */
export const scheduleKey = (g: ScheduleGuess) => `${g.matched}|${g.title}`.replace(/\s+/g, "");

/**
 * The first schedule in `after` that is new and that `skip` does not reject
 * (e.g. one already declined), or null. Not new: a schedule of `before` on the
 * same day and hours (however written: "내일 3시" = "내일 오후 3시") with the same
 * title, or a title only made longer or shorter
 * ("내일 3시 치과" -> "내일 3시 치과 예약"), so text the user did not really change is
 * never offered again. Longer or shorter goes by whole words: "회의" -> "회의실 예약"
 * is a new title. Each schedule of `before` stands for one in `after`: the
 * same words written a second time ("내일 3시 치과 ... 내일 3시 미용실") are new.
 * A schedule like one `skip` rejected earlier in `after` (the memo's title line
 * "내일 3시 치과" declined, its body "내일 3시 치과 예약하러 가기") is skipped too.
 */
export function findNewSchedule(
  before: string,
  after: string,
  now: Date,
  opts: ScheduleOpts = {},
  skip: (g: ScheduleGuess) => boolean = () => false,
): ScheduleGuess | null {
  const words = (s: string) => s.split(/[\s,.;:·/|]+/).filter(Boolean);
  // Whether word list `a` appears in `b` as a run of whole words.
  const within = (a: string[], b: string[]) => {
    for (let i = 0; i + a.length <= b.length; i++) if (a.every((w, j) => w === b[i + j])) return true;
    return false;
  };
  // The same day and hours, however written ("내일 3시" = "내일 오후 3시"); endDate too (an
  // all-day range's last day, or the later day a timed end is on: "23:00~01:00").
  const same =(a: ScheduleGuess, b: ScheduleGuess) => {
    if (a.date !== b.date || a.endDate !== b.endDate || a.start !== b.start || a.end !== b.end || a.allDay !== b.allDay) return false;
    const x = words(a.title), y = words(b.title);
    return within(x, y) || within(y, x);
  };
  const old = findSchedules(before, now, opts);
  const rejected: ScheduleGuess[] = [];
  for (const g of findSchedules(after, now, opts)) {
    const i = old.findIndex((o) => same(o, g));
    if (i >= 0) {
      old.splice(i, 1);
      continue;
    }
    if (rejected.some((r) => same(r, g))) continue;
    if (!skip(g)) return g;
    rejected.push(g);
  }
  return null;
}

/** 'HH:MM' -> "오후 3:00" (`half` false: "3:00", when the start already said 오후). */
function clock(t: string, half = true) {
  const h = Number(t.slice(0, 2));
  const text = `${h % 12 || 12}:${t.slice(3, 5)}`;
  return half ? `${h < 12 ? "오전" : "오후"} ${text}` : text;
}

/** 'YYYY-MM-DD' -> "12월 15일 (화)", with the year when it is not `now`'s. */
function dayText(d: string, now: Date) {
  const dt = parseYmd(d);
  const year = dt.getFullYear() !== now.getFullYear() ? `${dt.getFullYear()}년 ` : "";
  return `${year}${dt.getMonth() + 1}월 ${dt.getDate()}일 (${WEEKDAYS[dt.getDay()]})`;
}

/**
 * How a guess reads in a question: "12월 15일 (화) 오후 3:00~4:00 · 치과 예약". Times are
 * shown as they will be saved: a midnight start is "오전 12:00" of its (next) day, an end on
 * the next day "오후 11:00~다음 날 오전 1:00" (at midnight: "오후 10:00~자정").
 */
export function describeSchedule(g: ScheduleGuess, now: Date): string {
  let when = dayText(g.date, now);
  if (!g.start) when += g.endDate ? ` ~ ${dayText(g.endDate, now)}` : " 종일";
  else if (!g.end) when += ` ${clock(g.start)}`;
  else if (!g.endDate) {
    const sameHalf = Number(g.start.slice(0, 2)) < 12 === Number(g.end.slice(0, 2)) < 12;
    when += ` ${clock(g.start)}~${clock(g.end, !sameHalf)}`;
  } else if (g.endDate === addDays(g.date, 1)) {
    when += ` ${clock(g.start)}~${g.end === "00:00" ? "자정" : `다음 날 ${clock(g.end)}`}`;
  } else when += ` ${clock(g.start)} ~ ${dayText(g.endDate, now)} ${clock(g.end)}`;
  return `${when} · ${g.title}`;
}
