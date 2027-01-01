# Self Manager

개인 관리 앱. 메모, 체크리스트, 가계부(결제 알림 읽기), 개인 목표, 일기, 일일 관리, 일정, 타임테이블(예약 시간대), 업무(회의 녹음·받아쓰기·요약)를 한 곳에서 다룹니다.

- **서버 없음, 로그인 없음.** 모든 데이터는 기기 안 SQLite 파일 하나에 있습니다.
- **Windows exe + Android APK**를 같은 코드로 만듭니다 (Tauri 2: Rust 백엔드 + React UI).
- 구글 로그인은 **드라이브 백업과 PC·폰 간 이동, 구글 캘린더 연동**에만 씁니다.

## 구조

```
src/                React UI (자세한 지도: src/README.md)
  app/              앱의 틀: 라우팅, 사이드바, 메뉴 목록
  features/<메뉴>/  메뉴마다 한 폴더 (home, memos, tasks, ledger, goals, diary, daily,
                    calendar, timetable, work, chat, settings) — 한 기능은 그 폴더만 보면 됨
  lib/api.ts        Rust 명령 호출 + 테이블 단위 변경 알림
  lib/hooks.ts      useRows / useAutosave 등
  lib/              그 밖의 공용 코드 (화면 설정 동기화, 바로가기 링크, 날짜, 저장소)
  components/       여러 화면이 함께 쓰는 조각 (모달, 버튼 묶음, 기간 보기, 편집기)
src-tauri/src/
  lib.rs            앱 시작, 창 닫기, Rust 명령 등록
  schema.rs         테이블 정의, 마이그레이션, 컬럼 화이트리스트
  db.rs             SQLite 연결, 범용 CRUD, 스냅샷/교체
  queries.rs        대시보드·일일 관리·정기 결제 집계
  sync.rs           수동 저장/로드, 드라이브 백업/로드, 자동 백업·로드
  google.rs         OAuth(PC 루프백 PKCE), Drive, Calendar REST
  profiles.rs       계정별 프로필 추가·전환·삭제
  device.rs         이 기기에만 두는 설정과 로그인 정보 (device.json)
  attachments.rs    첨부 파일 보관·복사·드라이브 동기화
  calendar.rs       구글 캘린더 양방향 동기화, PC 알림
  notif.rs          알림 문구 → 지출 파싱
  meetings.rs       AI 노트(회의) 명령: 녹음 저장·되살리기, 가져오기, 받아쓰기, 요약, 삭제
  stt.rs            녹음 수신, 오디오 가져오기, whisper.cpp 받아쓰기
  llm.rs            회의 요약·챗봇 모델과 임베딩 실행 (llama.cpp, 기기 안에서 실행)
  chat.rs, chat/    챗봇 (chat/ 안에 날짜·단어·웹 검색·기록 검색 규칙, recall.rs: 기록 질문을 어느 기록에서 어떤 말로 찾을지, values.rs·titles.rs: 질문 속 상태·분류·구매처와 기록 이름을 한 덩어리로 읽기, wording.rs: 줄임말·붙여 쓴 말투를 찾을 수 있는 말로 바꾸기)
  chat_sync.rs      챗봇 대화 파일과 그 동기화
  embed.rs          임베딩 벡터와 캐시 (embed-cache.db, 동기화 안 함)
  models.rs         AI 모델 목록·이어받기·해시 확인·삭제·가져오기
  opened.rs         다른 프로그램으로 연 첨부 파일의 사본 (cache/open, 읽기 전용)
  merge.rs          두 DB의 3-way 병합 (git 방식)
  reset.rs          이 기기를 처음 상태로 초기화 (PC, 드라이브는 그대로)
  mobile.rs         Android 네이티브 플러그인 연결
src-tauri/crates/whisper-lite/  whisper.cpp v1.9.5를 llama.cpp의 ggml 위에 빌드하는 작은 크레이트
src-tauri/gen/android/app/src/main/java/com/selfmanager/app/  Kotlin: 알림 리스너, 구글 인증, 앱 목록, 파일 저장
```

### 데이터 설계 (가벼움 우선)

- 노션처럼 행마다 페이지를 만들지 않습니다. 모든 기록은 고정 스키마 테이블의 **행 하나**이고, 필요한 인덱스만 둡니다.
- WAL 모드 + 준비된 문장 캐시. 목록은 기간·검색 조건으로 잘라서 읽습니다.
- 집계(대시보드, 일일 관리, 정기 결제 일정)는 Rust에서 SQL로 계산해 결과만 넘깁니다.
- UI의 모든 읽기/쓰기는 `db_list / db_upsert / db_delete` 범용 명령을 거치며, 테이블·컬럼 이름은 `schema.rs` 화이트리스트에 있는 것만 SQL에 들어갑니다.

### 저장 방식

| 이름 | 파일 | 언제 |
|---|---|---|
| 자동 저장 | `live.db` | 모든 변경 즉시 (화면 = 이 파일) |
| 수동 저장 | `manual.db` | 설정의 "수동 저장" 버튼 |
| 드라이브 백업 | `SelfManager/selfmanager-backup.db` | 버튼, 또는 자동 백업 |
| 병합 기준 | `base.db` | 이 기기와 드라이브가 마지막으로 같았던 상태 (자동) |
| 챗봇 대화 | `chat-sync.db` | 대화할 때마다 (프로필별) |
| 드라이브 대화 파일 | `SelfManager/selfmanager-chat.db` | 동기화할 때마다 (자동 백업·불러오기, 동기화 버튼) |

불러오기 버튼은 수동 저장본 또는 드라이브 백업 중 골라서 `live.db`를 덮어씁니다. 덮어쓰기 직전 파일은 `live.db.before-load`로 남습니다.
챗봇 대화는 `live.db` 밖의 별도 파일이라 수동 저장·불러오기와 '드라이브 백업 불러오기'에 포함되지 않습니다. 예전 버전의 `chat.db`는 읽기만 하고(바뀌었으면 다음 실행 때 새 행만 다시 옮겨 옴) 고치거나 지우지 않습니다. 그래서 예전 버전으로 되돌려도 그대로 열리지만, 새 버전에서 지운 대화도 이 파일에는 남아 있어 되돌리면 다시 보입니다.
토큰·동기화 기록은 `device.json`에 따로 있어 백업에 섞이지 않습니다.

### 동기화 (git 방식)

모든 DB는 쓸 때마다 `meta.last_modified`를 찍고, 드라이브 파일에도 그 값이 같이 올라갑니다. 마지막 동기화 때의 값과 비교해서:

| 이 기기 | 드라이브 | 동작 |
|---|---|---|
| 그대로 | 바뀜 | 드라이브 내용 받기 |
| 바뀜 | 그대로 | 드라이브에 올리기 |
| 바뀜 | 바뀜 | `base.db` 기준 3-way 병합 후 올리기 |

병합은 행(id) 단위, 다시 칸(column) 단위로 합칩니다. 같은 칸을 양쪽이 다르게 고쳤거나, 한쪽은 지우고 다른 쪽은 고친 경우만 충돌이고,
그때만 **로컬 DB 우선 / 구글 드라이브 우선**을 고르는 창이 뜹니다(각각의 최근 저장 시각 표시). 창 닫기·백그라운드 전환 중에는 묻지 않고 다음 실행 때 묻습니다.
일정은 묻지 않고 나중에 고친 쪽을 씁니다(칸마다, 날짜·시간은 한 묶음으로). 양쪽 다 구글 캘린더와 맞춘 상태면 나중 버전을 통째로 쓰고, 구글에 없는 색과 설명의 서식·표·링크만 따로 합칩니다. 고친 시각은 구글과 맞춘 일정이면 구글이 기록한 시각(0.6.1 이하 버전이 받은 일정은 받은 시각), 아직 보내지 않은 일정이면 기기의 시각입니다. 시각은 칸마다가 아니라 일정마다 하나입니다. 지운 시각은 남지 않으므로, 한쪽에서 지우고 다른 쪽에서 고친 일정은 묻습니다. 고른 답은 다음 캘린더 동기화 때 구글에도 그대로 반영합니다(남기면 다시 보내고, 지우면 구글에서도 지움).
행 id는 `밀리초 × 1000 + 난수`라 기기마다 따로 만든 행이 겹치지 않습니다.

- 두 기기가 동시에 올리면 드라이브에는 나중 것만 남습니다. 그래서 올린 뒤에 드라이브의 이전 버전(revision) 목록을 보고, 내가 비교하지 않은 다른 기기의 업로드를 덮어썼으면 그것을 되돌려 놓고 다시 합칩니다. 0.6.1 이하 버전은 이 확인을 하지 않습니다.
- 올리는 사본은 `base.next.db`로 두었다가 올라간 것이 확인되면 `base.db`가 됩니다. 응답을 못 받았으면 남겨 두고, 다음 동기화 때 드라이브 파일의 해시와 같으면 그때 마칩니다.
- 백업 파일이 휴지통에 있거나 마지막으로 맞춘 것과 다른 파일이면 `base.db` 없이 처음부터 비교합니다. 한쪽에만 있는 행은 남고, 서로 다른 것은 묻습니다(일정은 나중에 고친 쪽).

챗봇 대화는 별도 파일(`chat-sync.db` ↔ `SelfManager/selfmanager-chat.db`)로, DB 동기화가 끝날 때마다 따로 맞춥니다(`src-tauri/src/chat_sync.rs`).

- 합집합 병합이라 묻는 창이 뜨지 않습니다. 한쪽에 없는 행은 삭제로 보지 않고, 대화 삭제는 표시(tombstone)로 남아 항상 이깁니다. 다른 기기에서 지운 대화에 그사이 덧붙인 메시지는 사라지고, 다른 기기의 삭제가 답변을 만드는 도중 이 기기에 동기화되어 들어왔다면 그 질문과 답변은 새 대화로 저장됩니다.
- 메시지 순서는 시각 순이고, 이 기기에 이미 받은 메시지보다 새 메시지가 항상 뒤에 옵니다(시계가 빠른 기기의 메시지라도).
- 자동 백업(창 닫기·백그라운드 전환·계정 전환)에서는 DB와 첨부 파일을 먼저 올린 뒤 대화를 맞춥니다.
- 올릴 때는 항상 새 사본을 만들고, 이 기기가 합친 이전 사본은 올린 뒤에 휴지통으로 옮기며 합친 시점의 표시(`mergedAs`)를 남깁니다. 드라이브에는 조건부 덮어쓰기가 없어, 기존 사본에 덮어쓰면 두 기기가 동시에 올릴 때 한쪽 대화가 합쳐지지 않고 사라질 수 있기 때문입니다. 동시에 올려 사본이 둘이 되면 다음 동기화가 합칩니다.
- 처음 배포됐다가 교체된 0.4.5 빌드는 자기가 본 사본에 덮어쓰므로, 휴지통의 사본에 그 뒤 업로드가 들어오면 표시와 달라져 다음 동기화가 다시 합칩니다. 표시와 같은 채 휴지통에 하루 넘게 있던 사본은 계정 용량을 차지하지 않게 완전히 지웁니다(옮긴 시각은 `retiredAt`에 남김). 지운 사본에 그 빌드가 올리면 새 사본이 생겨 역시 합쳐지고, 지우는 순간 겹친 업로드는 그 기기가 다음 동기화에서 다시 올립니다. 자동 백업이 꺼진 불러오기에서는 휴지통 사본을 보지 않습니다.
- 드라이브의 대화 파일이 더 새 버전 앱이 쓴 것이거나 손상돼 읽을 수 없으면 덮어쓰지 않고 대화 동기화를 멈추며, 실행할 때마다 한 번 알립니다. 그 파일이 바뀌거나 앱을 업데이트하면 다시 시도합니다.
- 0.4.4 이하 버전은 이 파일을 모르므로, 그 버전 기기에서는 동기화된 대화가 보이지 않습니다(지우지도 않음).

### 첨부 파일 동기화

메모·할 일·지출·목표·일기·업무 기록·회의의 본문에 이미지·영상·PDF 등을 끌어다 놓거나 붙여 넣으면 그 자리에 들어가고(본문에는 `sm-att://<첨부 id>`만 저장), 회의 녹음도 같은 방식으로 저장됩니다. 본문에 없는 예전 첨부는 본문 아래 '본문 밖의 첨부 파일'에 보입니다.

- 파일 내용은 DB 밖 `files/<sha256>`에 두고, DB에는 이름·크기·해시·동기화 설정만 둡니다. DB는 작게 유지되고 행 단위로 병합됩니다.
- 드라이브에는 `SelfManager/files/<sha256>`로 올립니다. 이름이 곧 내용이라 **양쪽에 없는 파일만** 올리거나 받고, 이미 있는 파일은 다시 전송하지 않습니다. 받은 파일은 해시로 검증합니다.
- 동기화 대상: 파일별 설정(항상 / 안 함)이 우선이고, 없으면 **설정 › 백업·동기화**의 기준 용량(기본 10MB, 모든 기기 공통) 이하만.
- 파일을 길게 누르거나 우클릭하면 이름·동기화 여부를 바꿀 수 있습니다. 동기화하지 않는 파일은 본문에서 점선 테두리와 회색 표시가 붙고, 다른 기기에서는 이름과 "다른 기기에만 있음"만 보입니다.
- 동기화를 끄거나 지운 파일은 드라이브에서도 정리합니다. 단, 이 기기 DB가 드라이브 DB와 같을 때만 정리해서, 오래된 기기가 다른 기기의 새 파일을 지우지 않습니다.
- DB 동기화가 끝나면 파일은 백그라운드에서 주고받아 화면을 막지 않습니다. 큰 파일과 DB 백업 모두 이어 올리기(resumable) 업로드라 크기 제한이 없습니다.

### 계정(프로필)

- 구글 계정마다 프로필이 하나씩 있고, 프로필마다 `live.db`·`base.db`·`manual.db`·`chat-sync.db`·`files/`·`audio/`·`device.json`(로그인·드라이브·동기화 상태)이 따로 있습니다. 사이드바 맨 아래에서 바로 바꾸며, 다시 로그인하지 않습니다.
- 로그인이 만료된 프로필에 다른 구글 계정으로 로그인하면 거부합니다. 먼저 로그아웃하면 할 수 있고, 그때 그 프로필의 내용과 대화는 새 계정의 백업과 합쳐져 올라갑니다.
- 첫 프로필은 앱 데이터 폴더 그대로(예전 데이터 위치 그대로), 추가한 프로필은 `profiles/<id>/`. 목록은 `profiles.json`. AI 모델 파일·설정은 기기 공통입니다.
- 한 구글 계정은 한 프로필에만 둡니다(같은 드라이브 백업을 두 프로필이 나눠 쓰지 않게).
- 전환은 그 프로필의 작업(드라이브·파일·캘린더 동기화, 로그인, 녹음·받아쓰기, 업로드)이 진행 중이면 거부합니다(`src-tauri/src/profiles.rs`).
- **초기화**(설정 › 일반, PC): 무설치 exe는 지워도 데이터가 남으므로, 로그인된 계정을 모두 드라이브에 백업하고(자동 백업이 꺼져 있어도) 로그아웃한 뒤 이 기기의 데이터·설정·AI 모델을 지우고 앱을 처음 상태로 다시 엽니다. 하나라도 백업하지 못하면 아무것도 지우지 않습니다. 드라이브의 백업은 지우지 않습니다. 실제 삭제는 재시작 직후 파일을 열기 전에 합니다(`src-tauri/src/reset.rs`).
- 자동 백업이 켜져 있으면 전환 전에 떠나는 프로필의 변경(DB는 최대 20초)과 새 첨부 파일을 끝까지 드라이브에 올립니다. 실패한 것은 그 프로필을 다시 쓸 때 올립니다. PC에서 창을 닫으면 창은 바로 사라지고 백업은 뒤에서 마친 뒤 종료합니다.

### 업무

- 프로젝트 안에 **세부 단계(분기) · 업무 일정 · 업무 기록**을 만들고, 어느 항목에든 **AI 노트**(회의 녹음·받아쓰기·요약)를 붙입니다. 프로젝트에는 전체 일정(시작~종료)과 단계·일정 막대가 있습니다.
- AI 노트는 본문에서 `/` → 'AI 노트'로 원하는 자리에 넣고(`aiNote` 블록, `meetingId`만 저장), 그 자리에서 펼쳐 회의록·전체 대화를 봅니다. 녹음은 화면 밖에서도 이어지고(`src/lib/recordings.ts`), 녹음 중에는 모든 화면 오른쪽 아래에 표시가 뜹니다.
- 모든 업무는 `work_logs` 한 테이블입니다(`kind` 종류, `parent_id` 상위 단계, `date`~`end_date` 기간). 화면만 프로젝트별 / 날짜별(일·주·월)로 나눠 보여 줍니다.
- 일기·일정·업무 날짜별 보기는 같은 일·주·월 전환을 씁니다(`src/components/Period.tsx`).

## 개발 환경

필요한 것 (Windows):

- Node.js, Rust (stable, MSVC), Visual Studio Build Tools (C++)
- 온디바이스 AI(llama.cpp·whisper.cpp) 빌드용: CMake(VS Build Tools에 포함), LLVM(`winget install LLVM.LLVM`, bindgen이 libclang 사용)
- Android: JDK 17, Android SDK(platform 36, build-tools), NDK, `rustup target add aarch64-linux-android armv7-linux-androideabi x86_64-linux-android i686-linux-android`

```powershell
npm install
npm run app                            # PC에서 개발 실행 (1420이 사용 중이면 빈 포트를 찾아 엶)
npm run tauri dev                      # 위와 같지만 1420 고정
npm run build:pc                       # Windows 빌드 → release\SelfManager.exe(설치 없이 실행) + 설치 파일
npm run tauri build                    # 위와 같지만 결과가 src-tauri\target\release 아래에만 생김
npm run tauri build -- --no-default-features   # 온디바이스 AI(whisper·llama) 없이 빌드
```

Android (PowerShell):

```powershell
. .\scripts\android-env.ps1     # JDK·SDK·NDK·whisper 크로스 빌드 환경 (셸마다 1회)
node scripts/android-setup.mjs  # 복제 후 1회: git에 없는 libc++_shared.so 복사, 권한·의존성·서명 설정 확인
npm run tauri android build -- --apk --target aarch64
```

- `src-tauri/gen/android`는 git에 들어 있어 `npm run tauri android init`이 필요 없습니다. 프로젝트를 새로 만들어야 해서 실행했다면
  `git checkout -- src-tauri/gen/android`로 Kotlin 소스와 매니페스트를 되돌린 뒤 `android-setup.mjs`를 다시 실행하세요.
- Tauri는 마지막에 `.so`를 심볼릭 링크로 연결하므로 **Windows 개발자 모드**가 켜져 있어야 합니다(설정 › 시스템 › 개발자용).
  켜기 어렵다면 Rust 빌드가 끝난 뒤 직접 복사하고 Gradle만 돌리면 됩니다:
  ```powershell
  Copy-Item src-tauri\target\aarch64-linux-android\debug\libself_manager_lib.so src-tauri\gen\android\app\src\main\jniLibs\arm64-v8a\
  cd src-tauri\gen\android; .\gradlew.bat assembleArm64Debug -x rustBuildArm64Debug
  ```
- 릴리스 APK는 서명 키가 필요합니다. 구글 로그인용 Android OAuth 클라이언트에 그 키의 SHA-1을 등록하세요.

검사(타입·화면 빌드·서식·clippy·Rust 테스트를 한꺼번에 돌리고, 실패한 것만 자세히 보여 줍니다. 한 번 빌드한 뒤로는 약 10초):

```powershell
npm run check
cd src-tauri; cargo test --no-default-features --lib   # CMake·LLVM 없이 테스트만
```

## 설정해야 하는 것

- **구글 연동**: [docs/google-setup.md](docs/google-setup.md). 프로젝트 루트 `.env`의 `GOOGLE_CLIENT_ID`(+`GOOGLE_CLIENT_SECRET`)가 빌드 때 앱에 들어갑니다. **데스크톱 앱** 유형이어야 합니다.
- **AI 모델**: 설정 › AI 모델에서 받기·선택·삭제. 받아쓰기(whisper)와 요약(GGUF) 모두 기기 안에서 실행되고 외부로 아무것도 보내지 않습니다.
  - 받아쓰기: PC `large-v3-turbo`, 폰 `small` 권장
  - 요약: PC Gemma 4 E2B/E4B, 폰 Qwen3.5 2B 권장. 다른 GGUF도 주소나 파일로 추가 가능
- **알림 가계부(Android)**: 설정 › 알림 가계부에서 앱을 고르고, 알림 접근 권한 허용

설치한 exe는 화면을 띄울 때 포트를 쓰지 않고(Tauri 내부 프로토콜), 구글 로그인 때만 OS가 고른 빈 포트를 잠깐 엽니다.

## 알려진 제한

- 화자 분리는 지원하지 않습니다.
- Android에서 녹음 중에는 화면이 켜져 있도록 잠금을 겁니다. 화면을 끄면 녹음이 멈출 수 있습니다.
- PC 일정 알림은 앱이 켜져 있을 때만 뜹니다(Android는 OS 예약 알림).
- 구글 캘린더 동기화는 기본 캘린더만, 3개월 전 ~ 12개월 후 범위를 맞춥니다. 반복 일정은 개별 일정으로 가져옵니다.
