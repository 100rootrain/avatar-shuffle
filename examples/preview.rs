//! 계정 없이 가짜 서버로 화면을 본다.
//! `cargo run --example preview`는 사진 8장이 있는 메인 화면, `-- 1`처럼 사진 수를 적으면 그만큼,
//! `-- connect`를 붙이면 연결 화면이다.
#[path = "../tests/support/mod.rs"]
mod support;

use avatar_shuffle::schedule::Schedule;
use chrono::Local;
use gpui_kit::{QuitMode, assets::AllAssets};

fn main() {
    let choice = std::env::args().nth(1).unwrap_or("8".into());
    let server = support::Server::start(choice.parse().unwrap_or_default());
    server.state().changed = Some(Local::now().to_rfc2822());
    let schedule = Schedule::new(6, Local::now());
    let settings = (choice != "connect").then(|| support::settings(schedule));
    gpui_kit::application()
        .with_assets(AllAssets)
        .run(move |cx| {
            gpui_kit::init(cx);
            cx.set_quit_mode(QuitMode::LastWindowClosed);
            avatar_shuffle::ui::open(server.api(), settings, cx);
            // 가짜 연결 정보를 남기지 않는다
            cx.on_app_quit(|cx| {
                let deleted = cx.delete_credentials(support::SAVED_AS);
                async { _ = deleted.await }
            })
            .detach();
        });
}
