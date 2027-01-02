# avatar-shuffle 첫 버전 구현 계획

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** 사진을 여러 장 올려두면 PC를 꺼도 GitHub 프로필 사진이 정한 주기마다 무작위로 바뀌는 Windows 앱.

**Architecture:** 앱(Rust)은 사진을 잘라 Gravatar에 올리고, 바꾸는 일을 할 Cloudflare Worker를 사용자의 계정에 직접 올린다. Worker는 30분마다 깨어나 바꿀 차례일 때만 사진을 고른다. 순서는 저장하지 않고 시작 시각과 사진 번호로 계산한다. GitHub는 프로필 사진을 따로 올리지 않은 계정에 Gravatar 사진을 보여주므로 GitHub 토큰은 쓰지 않는다.

**Tech Stack:** Rust 2024(1.100.0), GPUI Kit 0.10.0, ureq, image, Cloudflare Workers(JavaScript 모듈)

**Spec:** 승인된 계획은 비공개 노트에 있다. 구현에 필요한 내용은 모두 이 문서에 옮겼다.

## Global Constraints

- GPUI는 `gpui-kit = "=0.10.0"` 하나로만 쓴다.
- GitHub Actions로 프로필을 바꾸지 않는다(약관). Actions는 테스트에만 쓴다.
- 이메일, 토큰, Client ID, 실제 프로필 사진을 저장소에 넣지 않는다.
- Gravatar 비밀번호를 받지 않는다. Client Secret은 로그인에만 쓰고 저장하지 않는다.
- 토큰은 Windows 자격 증명 관리자에만 저장한다. Worker에는 이메일 대신 이메일의 SHA-256만 준다.
- 주기는 30분, 1시간부터 24시간까지 1시간 단위로 25가지다. 적용한 날 자정부터 센다. 자정에 Worker가 깨어나지 않는 시간대(네팔 등)는 그 직전에 깨어나는 23:45부터 센다.
- 올리는 사진은 정사각형, 최대 1024px. 투명하면 PNG, 아니면 JPEG로 새로 만든다.
- 화면 글은 한국어다. 색은 `cx.theme()`, 간격은 rem 단위만 쓴다. 자르기에서 사진 위에 그리는 것만은 테마와 상관없이 보여야 해서 검은색과 흰색을 쓴다.
- 뺀 것: 확대해서 자르기, 움직이는 GIF, HEIC, macOS와 Linux, 여러 GitHub 계정, 트레이, 자동 업데이트.

## Review Focus

1. 회전 정보가 들어 있는 휴대폰 사진: 똑바로 세운 뒤 자른다. (작업 3)
2. 브라우저에서 승인하지 않고 탭을 닫음: 앱이 멈추지 않고, 취소한 뒤 다시 연결할 수 있다. (작업 2, 4)
3. 여러 장 가운데 깨진 파일이 있음: 나머지는 올라가고, 실패한 파일의 이름과 이유가 보인다. (작업 5)
4. 적용하는 동안 주기를 또 바꿈: 마지막에 고른 주기가 Worker에 적용된다. (작업 5)
5. Gravatar 연결이 끊김(401): 빈 목록이 아니라 다시 연결하라는 안내가 보인다. (작업 5)

---

### 작업 1: Worker

**Files:** Create `worker/worker.mjs`, Test `worker/worker.test.mjs`

**Interfaces:**
- Produces: `export default { scheduled(controller, env) }`. 바인딩은 모두 문자열이다: `GRAVATAR_TOKEN`, `EMAIL_HASH`, `START`(밀리초), `EVERY`(30분 칸 수, 1~48).

- [x] 실패하는 테스트: 가짜 `fetch`로 `scheduled`를 부른다.
  - 25가지 주기 모두 `START`부터 `EVERY * 30분` 간격으로만 바꾸고, 차례가 아니면 `fetch`를 부르지 않는다.
  - 사진 2~12장에서 한 바퀴 동안 모든 사진이 한 번씩 나오고, 같은 사진이 이어지지 않는다.
  - `EVERY=12`, `START`가 서울 자정이면 00, 06, 12, 18시에 바꾼다.
  - 사진이 한 장이거나 없으면 바꾸지 않는다. 지금 사진이 지워졌어도 다음 사진을 고른다.
  - Gravatar가 401을 주면 예외를 던진다(Cloudflare 실행 기록에 실패로 남는다).
- [x] `node --test worker/` 실패 확인 → 구현 → 통과 확인 → 커밋

### 작업 2: 통신 (Gravatar, Cloudflare)

**Files:** Create `Cargo.toml`, `rust-toolchain.toml`, `src/lib.rs`, `src/schedule.rs`, `src/settings.rs`, `src/api.rs`, `src/gravatar.rs`, `src/cloudflare.rs`, Test `tests/api.rs`, `tests/support/mod.rs`(가짜 Gravatar와 Cloudflare 서버)

**Interfaces:**
- Produces:
  - `schedule::Schedule { start, every, applied: i64 }`, `Schedule::new(every, now)`, `next(now) -> i64`, `missed(now, changed) -> bool`
  - `settings::Settings { gravatar_token, email_hash, cloudflare_token, account_id, schedule, unfinished }`(`unfinished`는 저장하지 않는다)
  - `api::Api::new(Hosts)`. 아래는 모두 `Api`의 메서드이고 실패는 화면에 보여줄 한국어 `String`이다.
  - `start_login(client_id) -> Login`(`Login::url()`을 브라우저로 연다), `finish_login(login, client_id, client_secret, email_hash, stop) -> token`
  - `photos(&Settings) -> Vec<Photo { image_id, image_url, selected }>`, `upload`, `select`, `delete`, `last_changed`, `picture(url) -> Vec<u8>`
  - `cloudflare_account(token) -> account_id`, `deploy(&Settings)`(실패에는 Worker가 이미 바뀌었는지도 담는다)

- [x] 실패하는 테스트:
  - 로그인: `state`가 다른 요청은 무시하고 맞는 요청만 받는다. 거절하면 이유가 보인다. `stop`을 켜면 바로 끝난다. 이 계정의 것이 아닌 이메일은 거절한다.
  - 사진: 목록, 올리기(`select_avatar=false`, 지금 사진은 그대로), 바꾸기, 삭제. 401이면 `연결…`을 안내한다.
  - Cloudflare: 계정이 없거나 둘 이상이면 거절한다. `deploy`는 바인딩 4개와 cron `*/30 * * * *`을 보낸다. 실패하면 Cloudflare가 준 이유를 보여준다.
  - 시각: 6시간이면 다음은 06, 12, 18, 00시. 30분 칸에 걸친 시각, 놓친 차례 판단, `2시간 46분 뒤`, `내일 00:00`.
- [x] `cargo test` 실패 확인 → 구현 → 통과 확인 → 커밋

### 작업 3: 사진 다듬기

**Files:** Create `src/photo.rs`(단위 테스트 포함)

**Interfaces:**
- Produces: `open(&Path) -> Result<DynamicImage, String>`(방향을 바로잡고 짧은 쪽을 1024px 이하로 줄인다), `crop(&DynamicImage, position: f32) -> DynamicImage`(긴 쪽의 위치 0~1), `encode(&DynamicImage) -> Result<(Vec<u8>, &'static str), String>`

- [x] 실패하는 테스트: 가로와 세로 사진의 처음·가운데·끝, 회전 정보가 있는 JPEG, 투명 PNG는 PNG, 불투명 PNG는 JPEG, 큰 사진은 1024px, 사진이 아닌 파일은 이유가 있는 오류
- [x] `cargo test photo` 실패 확인 → 구현 → 통과 확인 → 커밋

### 작업 4: 창과 연결 화면

**Files:** Create `src/main.rs`, `src/ui/mod.rs`, `src/ui/connect.rs`, `examples/preview.rs`, Test `tests/ui.rs`

**Interfaces:**
- Consumes: 작업 2의 `Api`, `Settings`
- Produces: `ui::AppView::new(Arc<Api>, Option<Settings>, window, cx)`, `connect::ConnectView`(이벤트 `Connected(Settings)`. 취소하면 원래 설정을, 쓰던 Worker가 이미 바뀌었으면 바뀐 설정을 보낸다)

- [x] 실패하는 UI 테스트: 두 곳을 모두 연결해야 `시작`이 켜진다. 연결하고 시작하면 Worker가 올라가고 메인 화면이 나온다. 실패 이유가 해당 칸에 보인다. 승인을 기다리다 취소할 수 있다.
- [x] `cargo test --test ui` 실패 확인 → 구현 → 통과 확인 → 커밋

### 작업 5: 메인 화면과 자르기

**Files:** Create `src/ui/main_view.rs`, `src/ui/crop.rs`, Modify `tests/ui.rs`

**Interfaces:**
- Consumes: 작업 2~4
- Produces: `main_view::MainView`(이벤트 `Reconnect`), `crop::choose(image, size, place, window, cx) -> oneshot::Receiver<f32>`(취소하면 보낸 쪽이 사라진다)

- [x] 실패하는 UI 테스트: 사진을 골라 바꾸기, 지금 바꾸기, 물어본 뒤 삭제, 끌어다 놓아 자르고 올리기, 정사각형은 바로 올리기, 실패한 파일이 있어도 나머지 올리기, 주기 적용과 실패 시 되돌리기(Worker가 이미 바뀌었으면 새 주기를 두고 `다시 적용`), 30분 안내, 사진이 없을 때와 한 장일 때, 놓친 차례 알림과 `다시 적용`, 연결이 끊겼을 때
- [x] 실패 확인 → 구현 → 통과 확인 → 실제 창을 밝은 테마와 어두운 테마로 확인 → 커밋

### 작업 6: 배포 준비

**Files:** Create `.github/workflows/test.yml`, `build.rs`, `assets/icon.ico`, `README.en.md`, Modify `README.md`

- [x] 테스트 워크플로(Windows): `cargo fmt --check`, `cargo clippy -- -D warnings`, `cargo test`, `node --test worker/`
- [x] README: 준비물, Gravatar 앱과 Cloudflare 토큰 만들기, GitHub에서 사진 지우기, 안 바뀔 때 볼 것, 저장하는 정보, 지우는 방법
- [x] 릴리스 빌드가 콘솔 창 없이 뜨는지 확인 → 커밋 → PR
