//! 화면 테스트. 진짜 화면을 보이지 않는 창에 띄우고, 가짜 서버(tests/support)와 통신하게 한다.
mod support;

use std::path::PathBuf;
use std::sync::{Mutex, PoisonError};
use std::thread;

use avatar_shuffle::schedule::Schedule;
use avatar_shuffle::ui::AppView;
use chrono::Local;
use gpui_kit::test::{TestEventExt as _, TestWindowExt as _};
use gpui_kit::{
    AnyWindowHandle, App, AppContext as _, Bounds, ExternalPaths, FileDropEvent, MouseButton,
    PlatformInput, TestAppContext, Window, WindowBounds, WindowOptions, point, px, size,
};
use image::GenericImageView as _;
use support::{Server, picture, settings};
use url::Url;

const HOUR: i64 = 60 * 60 * 1000;

/// 로그인은 정해진 포트를 쓰므로 한 번에 하나씩 시험한다
static ONE_LOGIN: Mutex<()> = Mutex::new(());

struct Ui<'a> {
    window: AnyWindowHandle,
    cx: &'a mut TestAppContext,
}

impl<'a> Ui<'a> {
    /// `every`가 있으면 그 주기로 이미 연결한 사람, 없으면 처음 쓰는 사람의 창
    fn open(server: &Server, every: Option<i64>, cx: &'a mut TestAppContext) -> Self {
        let schedule = every.map(|every| Schedule::new(every, Local::now()));
        Self::open_with(server, schedule, cx)
    }

    fn open_with(server: &Server, schedule: Option<Schedule>, cx: &'a mut TestAppContext) -> Self {
        cx.update(gpui_kit::init);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                point(px(0.), px(0.)),
                size(px(920.), px(640.)),
            ))),
            ..Default::default()
        };
        let (api, settings) = (server.api(), schedule.map(settings));
        let (window, _) = cx.update(|cx| {
            gpui_kit::open_window(options, cx, |window, cx| {
                cx.new(|cx| AppView::new(api, settings, window, cx))
            })
            .unwrap()
        });
        cx.run_until_parked();
        Self { window, cx }
    }

    /// 화면을 그리고 `act`를 한다. 이어지는 통신은 아직 하지 않는다
    fn start<R>(&mut self, act: impl FnOnce(&mut Window, &mut App) -> R) -> R {
        self.cx
            .update_window(self.window, |_, window, cx| {
                window.render_frame(cx);
                act(window, cx)
            })
            .unwrap()
    }

    /// `start`에 이어 통신까지 끝낸다
    fn act<R>(&mut self, act: impl FnOnce(&mut Window, &mut App) -> R) -> R {
        let result = self.start(act);
        self.cx.run_until_parked();
        result
    }

    fn click(&mut self, id: &'static str) {
        self.act(|window, cx| window.click(id, cx));
    }

    fn fill(&mut self, id: &'static str, text: &str) {
        self.act(|window, cx| {
            window.click(id, cx);
            window.input(text, cx);
        });
    }

    fn has(&mut self, id: &'static str) -> bool {
        self.act(|window, _| window.try_find(id).is_some())
    }

    fn label(&mut self, id: &'static str) -> String {
        self.act(|window, _| window.find(id).label().unwrap_or_default().to_owned())
    }

    fn disabled(&mut self, id: &'static str) -> bool {
        self.act(|window, _| window.find(id).disabled() == Some(true))
    }

    /// Gravatar 칸을 채우고, 승인 화면이 열린 브라우저를 흉내 내 승인한다
    fn log_in(&mut self) {
        let _one = ONE_LOGIN.lock().unwrap_or_else(PoisonError::into_inner);
        self.fill("email", "name@example.com");
        self.fill("client-id", "157");
        self.fill("client-secret", "secret");
        self.start(|window, cx| window.click("connect-gravatar", cx));
        let login = Url::parse(&self.cx.opened_url().unwrap()).unwrap();
        let query = |name: &str| {
            let (_, value) = login.query_pairs().find(|(key, _)| key == name).unwrap();
            value.into_owned()
        };
        let answer = format!("{}/?code=a&state={}", query("redirect_uri"), query("state"));
        let browser = thread::spawn(move || ureq::get(answer).call().unwrap());
        self.cx.run_until_parked();
        browser.join().unwrap();
    }

    /// `사진 추가…`를 누르고 파일 고르기 창에서 이 파일들을 고른다
    fn add(&mut self, paths: &[PathBuf]) {
        self.click("add");
        let paths = paths.to_vec();
        self.cx.simulate_path_prompt_response(|_| Some(paths));
        self.cx.run_until_parked();
    }
}

fn files(files: &[(&str, Vec<u8>)]) -> (tempfile::TempDir, Vec<PathBuf>) {
    let dir = tempfile::tempdir().unwrap();
    let paths = files.iter().map(|(name, bytes)| {
        let path = dir.path().join(name);
        std::fs::write(&path, bytes).unwrap();
        path
    });
    let paths = paths.collect();
    (dir, paths)
}

#[gpui_kit::test]
fn starting_needs_both_connections(cx: &mut TestAppContext) {
    let server = Server::start(3);
    let mut ui = Ui::open(&server, None, cx);
    assert!(ui.disabled("start") && ui.disabled("connect-gravatar"));

    ui.log_in();
    assert!(ui.has("gravatar-done") && !ui.has("email"));
    assert!(ui.disabled("start"));

    ui.fill("api-token", "cloudflare-token");
    ui.click("connect-cloudflare");
    assert!(ui.has("cloudflare-done"));
    assert!(!ui.disabled("start"));

    ui.click("start");
    assert_eq!(server.applied(), Some(6)); // 처음에는 3시간마다
    assert_eq!(ui.label("photo-count"), "사진 3장");
}

#[gpui_kit::test]
fn a_half_finished_first_connection_is_kept_when_the_next_try_is_refused(cx: &mut TestAppContext) {
    let server = Server::start(3);
    let mut ui = Ui::open(&server, None, cx);
    ui.log_in();
    ui.fill("api-token", "cloudflare-token");
    ui.click("connect-cloudflare");
    assert!(!ui.has("cancel")); // 아직 돌아갈 곳이 없다

    // 예약만 거절당하고, 다시 시작했더니 이번에는 올리는 것부터 거절당했다
    for refused in [
        "PUT /accounts/account1/workers/scripts/avatar-shuffle/schedules",
        "PUT /accounts",
    ] {
        server.state().refuse = vec![(refused, 500, "")];
        ui.click("start");
        assert!(ui.has("start-problem"));
    }
    server.state().refuse.clear();
    ui.click("cancel");
    assert!(ui.has("unfinished"));
    ui.click("apply-again");
    assert!(!ui.has("unfinished"));
}

#[gpui_kit::test]
fn a_refused_connection_says_why_and_can_be_tried_again(cx: &mut TestAppContext) {
    let server = Server::start(0);
    let mut ui = Ui::open(&server, None, cx);
    server.state().accounts = vec![];
    ui.fill("api-token", "token");
    ui.click("connect-cloudflare");
    assert!(ui.label("cloudflare-problem").contains("계정이 없습니다"));
    server.state().accounts = vec!["account1"];
    ui.click("connect-cloudflare"); // 입력한 토큰은 그대로 남아 있다
    assert!(ui.has("cloudflare-done"));

    ui.fill("email", "name@example.com");
    ui.fill("client-id", "abc");
    ui.fill("client-secret", "secret");
    ui.click("connect-gravatar");
    assert!(ui.label("gravatar-problem").contains("숫자"));
}

#[gpui_kit::test]
fn waiting_for_the_browser_can_be_cancelled(cx: &mut TestAppContext) {
    let _one = ONE_LOGIN.lock().unwrap_or_else(PoisonError::into_inner);
    let server = Server::start(0);
    let mut ui = Ui::open(&server, None, cx);
    ui.fill("email", "name@example.com");
    ui.fill("client-id", "157");
    ui.fill("client-secret", "secret");
    ui.act(|window, cx| {
        window.click("connect-gravatar", cx);
        window.click("cancel-gravatar", cx);
    });
    assert!(!ui.disabled("connect-gravatar"));
    assert!(server.state().requests.is_empty());
}

#[gpui_kit::test]
fn the_photo_changes_when_asked(cx: &mut TestAppContext) {
    let server = Server::start(3);
    let mut ui = Ui::open(&server, Some(6), cx);
    assert!(ui.label("next-change").contains("뒤"));
    assert!(!ui.has("use") && !ui.has("delete"));
    assert_eq!(ui.label("photo-photo0"), "사진 1, 지금 사진");
    assert!(!ui.has("github-note"));

    ui.click("photo-photo2");
    ui.click("use");
    assert_eq!(server.state().current.as_deref(), Some("photo2"));
    assert_eq!(ui.label("photo-photo2"), "사진 3, 지금 사진");
    assert!(ui.label("last-change").contains("오늘"));
    assert!(ui.has("github-note")); // GitHub에는 늦게 보인다고 알린다
    // 지금 쓰는 사진을 고르면 할 일이 없다
    ui.click("photo-photo2");
    assert!(!ui.has("use") && !ui.has("delete"));

    for _ in 0..10 {
        let before = server.state().current.clone();
        ui.click("change-now");
        assert_ne!(server.state().current, before);
    }
}

#[gpui_kit::test]
fn a_photo_is_deleted_only_after_confirming(cx: &mut TestAppContext) {
    let server = Server::start(3);
    let mut ui = Ui::open(&server, Some(6), cx);
    ui.click("photo-photo1");
    ui.click("delete");
    ui.act(|window, cx| window.press("escape", cx));
    assert_eq!(server.state().photos.len(), 3);
    ui.click("delete");
    ui.click("ok");
    assert_eq!(server.state().photos.len(), 2);
    assert!(!ui.has("photo-photo1"));
    assert_eq!(ui.label("photo-count"), "사진 2장");
}

#[gpui_kit::test]
fn a_photo_that_just_became_the_profile_is_kept(cx: &mut TestAppContext) {
    let server = Server::start(3);
    let mut ui = Ui::open(&server, Some(6), cx);
    ui.click("photo-photo1");
    ui.click("delete");
    server.state().current = Some("photo1".into()); // 그사이 Worker가 바꿨다
    ui.click("ok");
    assert_eq!(server.state().photos.len(), 3);
    assert!(ui.label("photos-problem").contains("방금 이 사진으로"));
    assert_eq!(ui.label("photo-photo1"), "사진 2, 지금 사진");

    ui.click("close-problem");
    assert!(!ui.has("photos-problem"));
}

#[gpui_kit::test]
fn a_dropped_photo_is_cropped_where_it_was_dragged(cx: &mut TestAppContext) {
    let server = Server::start(1);
    let mut ui = Ui::open(&server, Some(6), cx);
    assert!(ui.label("next-change").contains("두 장부터"));
    assert!(ui.disabled("change-now"));

    // 왼쪽 끝은 0, 오른쪽 끝은 255로 점점 밝아지는 가로 사진
    let wide = image::GrayImage::from_fn(400, 100, |x, _| image::Luma([(x * 255 / 399) as u8]));
    let mut png = std::io::Cursor::new(Vec::new());
    wide.write_to(&mut png, image::ImageFormat::Png).unwrap();
    let (_dir, paths) = files(&[("wide.png", png.into_inner())]);
    ui.act(|window, cx| {
        let position = window.find("drop-tile").bounds().center();
        let paths = ExternalPaths(paths.into());
        for event in [
            FileDropEvent::Entered { position, paths },
            FileDropEvent::Submit { position },
        ] {
            window.dispatch_event(PlatformInput::FileDrop(event), cx);
        }
    });
    assert_eq!(server.state().photos.len(), 1); // 자를 위치를 정하기 전에는 올리지 않는다
    ui.act(|window, cx| {
        let area = window.find("crop-area").bounds();
        let start = area.center() + point(px(5.), px(0.)); // 여기부터 끌기로 친다
        let quarter = (area.size.width - area.size.height) / 4.;
        window.pointer_down(area.center(), MouseButton::Left, cx);
        window.pointer_move(start, Some(MouseButton::Left), cx);
        let end = start + point(quarter, px(0.));
        window.pointer_move(end, Some(MouseButton::Left), cx);
        window.pointer_up(end, MouseButton::Left, cx);
        window.click("upload", cx);
    });
    let sent = image::load_from_memory(&server.state().photos[1].1).unwrap();
    assert_eq!(sent.dimensions(), (100, 100));
    // 가운데(150)에서 남는 자리(300)의 4분의 1만큼 오른쪽으로 갔다
    let left = i32::from(sent.to_luma8().get_pixel(0, 50)[0]);
    assert!((left - 225 * 255 / 399).abs() <= 3, "왼쪽 끝의 밝기 {left}");
    assert_eq!(ui.label("photo-count"), "사진 2장");
    assert!(!ui.disabled("change-now"));
}

#[gpui_kit::test]
fn the_crop_moves_with_the_arrow_keys(cx: &mut TestAppContext) {
    let server = Server::start(1);
    let mut ui = Ui::open(&server, Some(6), cx);
    let tall = image::GrayImage::from_fn(100, 400, |_, y| {
        image::Luma([if y < 200 { 0 } else { 255 }])
    });
    let mut png = std::io::Cursor::new(Vec::new());
    tall.write_to(&mut png, image::ImageFormat::Png).unwrap();
    let (_dir, paths) = files(&[("tall.png", png.into_inner())]);
    ui.add(&paths);
    ui.act(|window, cx| {
        window.press("end", cx);
        window.press("enter", cx);
    });
    let sent = image::load_from_memory(&server.state().photos[1].1).unwrap();
    assert!(sent.to_luma8().pixels().all(|pixel| pixel[0] > 240));
}

#[gpui_kit::test]
fn a_bad_file_does_not_stop_the_others(cx: &mut TestAppContext) {
    let server = Server::start(1);
    let mut ui = Ui::open(&server, Some(6), cx);
    let (_dir, paths) = files(&[
        ("memo.jpg", b"hello".to_vec()),
        ("square.png", picture(80, 80, 1)), // 정사각형은 자르기 없이 올린다
    ]);
    ui.add(&paths);
    assert_eq!(ui.label("photo-count"), "사진 2장");
    let problem = ui.label("photos-problem");
    assert!(
        problem.contains("memo.jpg") && problem.contains("JPEG, PNG"),
        "{problem}"
    );
}

#[gpui_kit::test]
fn cancelling_the_crop_stops_adding(cx: &mut TestAppContext) {
    let server = Server::start(1);
    let mut ui = Ui::open(&server, Some(6), cx);
    let (_dir, paths) = files(&[
        ("a.png", picture(200, 100, 1)),
        ("b.png", picture(80, 80, 2)),
    ]);
    ui.add(&paths);
    ui.act(|window, cx| window.press("escape", cx));
    assert!(!ui.has("crop-area"));
    assert_eq!(server.state().photos.len(), 1);
    assert!(!ui.disabled("add") && !ui.has("photos-problem"));
}

#[gpui_kit::test]
fn the_last_interval_chosen_is_applied(cx: &mut TestAppContext) {
    let server = Server::start(2);
    let mut ui = Ui::open(&server, Some(6), cx);
    assert_eq!(ui.label("interval-text"), "3시간마다");
    ui.act(|window, cx| {
        let track = window.find("interval").bounds();
        window.click_at(
            "interval",
            point(track.size.width - px(1.), track.size.height / 2.),
            cx,
        );
    });
    assert_eq!(ui.label("interval-text"), "24시간마다");
    assert_eq!(server.applied(), Some(48));
    // 적용하는 사이에 또 바꿔도 마지막 값이 적용된다
    for _ in 0..4 {
        ui.start(|window, cx| window.press("left", cx));
    }
    ui.cx.run_until_parked();
    assert_eq!(ui.label("interval-text"), "20시간마다");
    assert_eq!(server.applied(), Some(40));
    let deploys = server.sent("PUT /accounts/account1/workers/scripts/avatar-shuffle HTTP");
    assert!(deploys.len() <= 3, "{}번 올림", deploys.len());
}

#[gpui_kit::test]
fn the_last_interval_is_applied_even_if_the_one_before_is_refused(cx: &mut TestAppContext) {
    let server = Server::start(2);
    let mut ui = Ui::open(&server, Some(6), cx);
    server.state().refuse = vec![("PUT /accounts", 500, "")];
    ui.start(|window, cx| window.click("interval", cx)); // 가운데는 12시간
    ui.start(|window, cx| window.press("right", cx)); // 적용하는 사이에 13시간으로 바꾼다
    while server.applied().is_none() {
        assert!(ui.cx.executor().tick()); // 앞의 것이 거절당할 때까지만 진행한다
    }
    server.state().refuse.clear();
    ui.cx.run_until_parked();
    assert_eq!(ui.label("interval-text"), "13시간마다");
    assert_eq!(server.applied(), Some(26));
    assert!(!ui.has("interval-problem"));
}

#[gpui_kit::test]
fn a_refused_interval_goes_back(cx: &mut TestAppContext) {
    let server = Server::start(2);
    let mut ui = Ui::open(&server, Some(6), cx);
    server.state().refuse = vec![("PUT /accounts", 500, "")];
    ui.act(|window, cx| {
        window.click("interval", cx);
    });
    assert!(
        ui.label("interval-problem")
            .contains("Cloudflare가 거절했습니다")
    );
    assert_eq!(ui.label("interval-text"), "3시간마다");
    assert!(!ui.has("unfinished"));
}

#[gpui_kit::test]
fn an_interval_the_worker_already_has_is_kept_until_it_is_finished(cx: &mut TestAppContext) {
    let server = Server::start(2);
    let mut ui = Ui::open(&server, Some(6), cx);
    // Worker는 올라갔는데 그다음 일인 예약을 거절당했다
    server.state().refuse = vec![(
        "PUT /accounts/account1/workers/scripts/avatar-shuffle/schedules",
        500,
        "",
    )];
    ui.start(|window, cx| window.click("interval", cx)); // 가운데는 12시간
    ui.start(|window, cx| window.press("right", cx)); // 적용하는 사이에 13시간을 골랐다가 되돌린다
    ui.act(|window, cx| window.press("left", cx));
    assert_eq!(server.applied(), Some(24));
    assert_eq!(ui.label("interval-text"), "12시간마다");
    assert!(ui.has("interval-problem") && ui.has("unfinished"));

    // 다른 주기를 고르다 거절당해도 마치지 못한 일은 남아 있다
    server.state().refuse = vec![("PUT /accounts", 500, "")];
    ui.act(|window, cx| window.press("right", cx));
    assert_eq!(server.applied(), Some(26));
    assert_eq!(ui.label("interval-text"), "12시간마다");
    assert!(ui.has("unfinished"));

    // 연결 화면에 갔다가 취소해도 마찬가지다
    ui.click("reconnect");
    ui.click("cancel");
    assert_eq!(ui.label("interval-text"), "12시간마다");
    assert!(ui.has("unfinished"));

    server.state().refuse.clear();
    ui.click("apply-again");
    assert_eq!(server.applied(), Some(24));
    assert!(!ui.has("interval-problem") && !ui.has("unfinished"));
}

#[gpui_kit::test]
fn cancelling_a_half_finished_reconnection_follows_the_worker(cx: &mut TestAppContext) {
    let server = Server::start(2);
    let mut ui = Ui::open(&server, Some(6), cx);
    // 새 토큰으로 다시 연결하다 예약만 거절당하고 취소한다
    let give_up = |ui: &mut Ui, account, schedules| {
        server.state().accounts = vec![account];
        server.state().refuse = vec![(schedules, 500, "")];
        ui.click("reconnect");
        ui.click("redo-cloudflare");
        ui.fill("api-token", "new-token");
        ui.click("connect-cloudflare");
        ui.click("start");
        assert!(ui.has("start-problem"));
        ui.click("cancel");
        server.state().refuse.clear();
    };

    // 다른 계정이었으면 쓰던 Worker는 그대로다
    give_up(
        &mut ui,
        "account2",
        "PUT /accounts/account2/workers/scripts/avatar-shuffle/schedules",
    );
    assert!(!ui.has("unfinished"));
    ui.click("interval"); // 가운데는 12시간
    assert_eq!(server.applied(), Some(24));

    // 같은 계정이면 Worker는 이미 새 토큰으로 돈다
    give_up(
        &mut ui,
        "account1",
        "PUT /accounts/account1/workers/scripts/avatar-shuffle/schedules",
    );
    assert!(ui.has("unfinished"));
    ui.click("apply-again");
    assert!(!ui.has("unfinished"));
    let state = server.state();
    let last = state.requests.last().unwrap();
    assert!(last.line.starts_with("PUT /accounts/account1/"));
    assert_eq!(last.authorization, "Bearer new-token");
}

#[gpui_kit::test]
fn an_interval_is_applied_only_after_letting_go(cx: &mut TestAppContext) {
    let server = Server::start(2);
    let mut ui = Ui::open(&server, Some(6), cx);
    // 이 위치를 누르고, 하던 적용이 모두 끝날 때까지 놓지 않는다
    let hold = |ui: &mut Ui, place: f32| {
        ui.act(|window, cx| {
            let track = window.find("interval").bounds();
            let held = point(track.left() + track.size.width * place, track.center().y);
            window.pointer_down(held, MouseButton::Left, cx);
            held
        })
    };

    // 12시간을 적용하는 사이에 13시간을 고르고, 곧바로 24시간을 누르고 있는다
    ui.start(|window, cx| window.click("interval", cx));
    ui.start(|window, cx| window.press("right", cx));
    let held = hold(&mut ui, 0.99);
    assert_eq!(ui.label("interval-text"), "24시간마다");
    assert_eq!(server.applied(), Some(26)); // 놓아서 고른 것까지만 적용한다
    ui.act(|window, cx| window.pointer_up(held, MouseButton::Left, cx));
    assert_eq!(server.applied(), Some(48));

    // 앞의 것이 거절당해도 누르고 있는 슬라이더를 되돌리지 않는다
    server.state().refuse = vec![("PUT /accounts", 500, "")];
    ui.start(|window, cx| window.click("interval", cx));
    let held = hold(&mut ui, 0.01);
    assert!(ui.has("interval-problem"));
    assert_eq!(ui.label("interval-text"), "30분마다");
    assert_eq!(server.applied(), Some(24));
    server.state().refuse.clear();
    ui.act(|window, cx| window.pointer_up(held, MouseButton::Left, cx));
    assert_eq!(server.applied(), Some(1));
    assert!(!ui.has("interval-problem"));
}

#[gpui_kit::test]
fn thirty_minutes_comes_with_a_note(cx: &mut TestAppContext) {
    let server = Server::start(2);
    let mut ui = Ui::open(&server, Some(6), cx);
    assert!(!ui.has("short-note"));
    ui.act(|window, cx| {
        let height = window.find("interval").bounds().size.height;
        window.click_at("interval", point(px(1.), height / 2.), cx);
    });
    assert_eq!(ui.label("interval-text"), "30분마다");
    assert!(ui.has("short-note"));
    assert_eq!(server.applied(), Some(1));
}

#[gpui_kit::test]
fn an_account_without_photos_invites_to_add_some(cx: &mut TestAppContext) {
    let server = Server::start(0);
    let mut ui = Ui::open(&server, Some(6), cx);
    assert!(ui.has("no-photos") && ui.disabled("change-now"));
    let (_dir, paths) = files(&[("square.png", picture(80, 80, 1))]);
    ui.add(&paths);
    assert_eq!(ui.label("photo-count"), "사진 1장");
}

#[gpui_kit::test]
fn a_failed_refresh_is_forgotten_once_it_works(cx: &mut TestAppContext) {
    let server = Server::start(2);
    server.state().refuse = vec![("GET /me/avatars", 500, "")];
    let mut ui = Ui::open(&server, Some(6), cx);
    assert!(ui.has("refresh-problem") && !ui.has("photo-count"));
    ui.click("retry");
    assert!(ui.has("refresh-problem"));
    server.state().refuse.clear();
    ui.click("retry");
    assert!(!ui.has("refresh-problem"));
    assert_eq!(ui.label("photo-count"), "사진 2장");

    // 저절로 다시 확인할 때도 마찬가지다. 사진 일이 실패하면 목록을 다시 확인한다
    server.state().refuse = vec![("GET /me/avatars", 500, ""), ("POST /me/avatars", 500, "")];
    ui.click("change-now");
    assert!(ui.has("photos-problem") && ui.has("refresh-problem"));
    server.state().refuse.remove(0);
    ui.click("change-now");
    assert!(ui.has("photos-problem") && !ui.has("refresh-problem"));
}

#[gpui_kit::test]
fn a_very_long_photo_can_still_be_cropped(cx: &mut TestAppContext) {
    let server = Server::start(1);
    let mut ui = Ui::open(&server, Some(6), cx);
    let (_dir, paths) = files(&[("panorama.png", picture(20_000, 60, 1))]);
    ui.add(&paths);
    ui.act(|window, cx| window.press("enter", cx));
    let sent = image::load_from_memory(&server.state().photos[1].1).unwrap();
    assert_eq!(sent.dimensions(), (60, 60));
}

#[gpui_kit::test]
fn a_missed_turn_can_be_applied_again(cx: &mut TestAppContext) {
    let now = Local::now();
    let old = Schedule {
        applied: now.timestamp_millis() - 72 * HOUR,
        ..Schedule::new(6, now)
    };
    let server = Server::start(2);
    server.state().changed = Some((now - chrono::TimeDelta::hours(30)).to_rfc2822());
    let mut ui = Ui::open_with(&server, Some(old), cx);
    assert!(ui.has("missed"));
    ui.click("apply-again");
    assert_eq!(server.applied(), Some(6));
    assert!(!ui.has("missed"));
}

#[gpui_kit::test]
fn a_lost_connection_leads_to_the_connect_screen(cx: &mut TestAppContext) {
    let server = Server::start(2);
    server.state().refuse = vec![(
        "GET /me/avatars",
        401,
        r#"{"error":"You are not authorized."}"#,
    )];
    let mut ui = Ui::open(&server, Some(6), cx);
    assert!(ui.label("refresh-problem").contains("연결…"));
    ui.click("reconnect");
    // 두 곳 모두 연결된 채로 나오고, 끊긴 쪽만 다시 연결한다
    assert!(ui.has("gravatar-done") && ui.has("cloudflare-done"));
    ui.click("redo-gravatar");
    assert!(ui.has("email") && ui.disabled("start"));

    server.state().refuse.clear();
    ui.click("cancel");
    assert_eq!(ui.label("photo-count"), "사진 2장");
}
