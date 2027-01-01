# 화면 코드(src) 안내

이 폴더는 앱의 화면(React + TypeScript)입니다. 데이터 저장·동기화·AI는 Rust 쪽(`src-tauri/src`)이 맡고, 화면은 Rust 함수를 불러 결과를 그립니다.

## 파이썬·C++ 개발자를 위한 짧은 번역

| 여기서 보는 것 | 비슷한 개념 |
|---|---|
| `invoke("db_list", {...})` (lib/api.ts) | 다른 프로세스(Rust)의 함수를 부르는 RPC. `await`로 결과를 기다림 |
| 컴포넌트 `function Memos() { ... return <div>...</div> }` | "지금 상태로 화면을 그리는" 함수. 상태가 바뀌면 React가 다시 부름 |
| `const [v, setV] = useState(x)` | 화면에 붙은 변수. `setV`로 바꾸면 그 화면이 다시 그려짐 |
| `useEffect(() => {...}, [a, b])` | 화면을 그린 뒤 실행할 일. `a`·`b`가 바뀔 때마다 다시 실행 (반환한 함수는 정리용) |
| `useRef(x)` | 다시 그려도 유지되지만, 바꿔도 다시 그리지 않는 변수 |
| `use...`로 시작하는 함수 (훅) | 위 기능들을 묶은 재사용 함수. 컴포넌트 안에서, 항상 같은 순서로만 부름 |
| `<Modal>…</Modal>` 같은 태그 | 다른 컴포넌트를 부르는 것. 속성(`open`, `onClose`)이 인자 |
| `a?.b` / `a ?? b` | `a`가 없으면 `undefined` / `a`가 없으면 `b` (파이썬 `a or b`와 비슷하지만 0·""은 그대로 둠) |
| `` `${x}원` `` | 파이썬 f-string `f"{x}원"` |

## 폴더 지도

```
src/
  main.tsx              시작점: 테마·화면 설정 동기화를 켜고 App을 그림
  styles.css            모든 화면의 스타일 (섹션별 주석으로 구분)
  app/                  앱의 틀
    App.tsx             주소 → 페이지 연결(라우팅), 사이드바, 휴대폰 하단 메뉴
    nav.tsx             사이드바 메뉴 목록과 기본 순서
    navPrefs.ts         메뉴 숨기기·순서 (동기화)
    Sidebar.tsx         왼쪽 메뉴
    TabBar.tsx          휴대폰 하단 메뉴 (메뉴 순서의 맨 위 4개와 "전체")
    ProfileSwitcher.tsx 아래쪽 계정(프로필) 전환
    SyncConflict.tsx    동기화 충돌 때 어느 쪽을 쓸지 묻는 창
    backendEvents.ts    Rust가 먼저 보내는 알림(동기화 완료 등) 처리, 창을 닫기 전에 저장
  lib/                  화면이 없는 공용 코드
    api.ts              Rust 호출(invoke)과 "이 테이블이 바뀌었다" 알림
    hooks.ts            useRows(목록 읽기), useAutosave(자동 저장), useStats(건수·합계) …
    failedWrites.ts     저장에 실패한 내용을 다시 저장될 때까지 기억 (창 닫기·계정 전환 때 물음)
    unsaved.ts          저장 버튼을 눌러야 저장되는 입력이 남아 있는지 (위와 같은 때 물음)
    heldRows.ts, keepScroll.ts   눌러도 목록의 줄과 화면 위치가 움직이지 않게 함
    notify.ts           휴대폰 알림 예약의 공통 부분(일정, 일일 관리, 정기 결제)
    safeArea.ts, followCaret.ts  휴대폰의 시스템 바와 키보드 높이, 쓰고 있는 자리가 키보드에 가려지지 않게 함
    preload.tsx         화면 코드를 앱이 쉴 때 미리 받아 두기
    uiPrefs.ts          화면 설정(탭, 정렬, 보기 방식) 저장과 기기 간 동기화
    links.ts            항목 하나로 바로 가는 주소(#/memos?open=5)와 그 처리
    backButton.ts       안드로이드 뒤로 가기: 열린 창·메뉴부터 닫기
    storage.ts          브라우저 저장소를 안전하게 읽고 쓰기
    date.ts             날짜 계산·표시 ('YYYY-MM-DD' 문자열 기준)
    filters.ts          지워진 선택값을 필터에서 빼기
    rich.ts             서식 있는 글(노트 본문) 다루기
    markdown.ts         마크다운 글을 블록 구조로 읽기(들여쓰기 폭은 앞뒤 줄과 비교해 판단)
    colors.ts           색 팔레트(설정 › 일반에서 바꿈, 동기화)
    platform.ts, theme.ts, blockRadius.ts(글 블록 모서리), weekStart.ts, profiles.ts
  components/           여러 페이지가 함께 쓰는 화면 조각
    ui.tsx              토스트, 모달, 확인 창, 탭, 버튼 묶음(Seg), 선택값 고르기 …
    Period.tsx          일/주/월 보기와 이동, 달력·주간 격자
    RichText.tsx        서식 있는 글 편집기(처음 열 때 불러옴) / RichEditor.tsx 본체, richMarkdown.ts 마크다운 붙여넣기,
                        richMerge.ts 다른 기기의 글과 합치기, richHeld.ts 모르는 블록 보존,
                        richSchema.tsx 블록 종류, RichToolbar.tsx 고정 도구 모음
    ColorField.tsx      색 고르기: 팔레트 점 + "다른 색"(ColorPicker.tsx: 휠·채도·명도·HEX·RGB)
    DayBox.tsx          날짜 칸: 입력이 끝난 날짜만 넘겨줌
    Attachments.tsx     첨부 파일, MultiFilter.tsx 여러 값 필터, …
  features/             메뉴마다 한 폴더 — 한 기능은 그 폴더만 보면 됩니다
    home/               홈 화면 위젯
      Home.tsx          격자, 위젯 추가·삭제·옮기기
      WidgetFrame.tsx   위젯 하나의 틀: 누르기/길게 누르기/우클릭/키보드
      HomeDialogs.tsx   위젯 설정 창, 격자 크기 창
      layout.ts         배치 데이터(칸, 겹침 검사, 빈 칸 찾기, 기본 배치)
      widgets/          위젯 종류별 코드 (memo, tasks, calendar, ledger, goals, work, daily, diary)
    memos/              메모 (Memos 목록, MemoEditor 편집 창)
    tasks/              체크리스트
    ledger/             가계부 (Ledger 탭 → Expenses·Dashboard·Subscriptions·Inbox, ExpenseEditor 지출 창,
                        RuleLinks 규칙 연결: 알림 앱마다 채울 선택값, reminders: 정기 결제 하루 전 알림)
    goals/              목표 (Goals 목록, GoalDetail 상세, goalSort 정렬)
    diary/              일기
    daily/              일일 관리 (Daily 화면, DayModal 하루 기록 창)
    calendar/           일정 (+ reminders: 휴대폰 알림 예약)
    timetable/          타임테이블 (+ slots: 시간 칸 계산·설정)
    work/               업무 (Work → ByProject·ByDate·SearchResults, WorkItem, AiNote 녹음·요약)
    chat/               챗봇
    settings/           설정 (섹션별 파일)
```

## 데이터가 흐르는 길

1. 페이지가 `useRows("memos", { 조건 })`으로 목록을 읽습니다 → `lib/api.ts`의 `db.list` → Rust `db_list` → SQLite.
2. 저장은 `db.upsert("memos", { ... })` → Rust `db_upsert`. 저장이 끝나면 `notifyChange("memos")`가 울리고,
3. 그 테이블을 보고 있는 모든 `useRows`가 알아서 다시 읽습니다(화면 새로 고침 없음).
4. 구글 드라이브 동기화로 데이터가 통째로 바뀌면 Rust가 `db-replaced`를 보내고(`app/backendEvents.ts`), 모든 목록이 다시 읽습니다.

화면 설정(마지막으로 본 탭, 정렬, 홈 배치 등)은 `lib/uiPrefs.ts`가 DB의 `app_settings` 표에 `ui:<이름>`으로 저장해 같은 프로필의 기기끼리 맞춥니다. 홈 배치는 PC용(`home.desktop`)과 휴대폰용(`home.android`)을 따로 둡니다.

## 자주 하는 일

- **새 메뉴 추가**: `features/<이름>/` 폴더에 페이지를 만들고, `app/App.tsx`에 주소(Route)를, `app/nav.tsx`에 메뉴를 넣습니다.
- **새 홈 위젯 추가**: 그 메뉴의 위젯 파일(`features/home/widgets/*.tsx`)에 View(와 설정 Config)를 쓰고, 파일 끝 목록에 한 줄을 넣습니다.
- **항목 바로가기**: 주소 모양은 `lib/links.ts`의 `link.*`로 만들고, 받는 페이지는 `useLinkQuery`로 처리합니다.
