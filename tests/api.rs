//! 통신 테스트. 가짜 서버(tests/support)와 진짜 HTTP로 주고받는다.
mod support;

use std::collections::HashMap;
use std::net::TcpListener;
use std::sync::atomic::AtomicBool;
use std::sync::{Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use avatar_shuffle::gravatar::{Login, email_hash};
use avatar_shuffle::schedule::Schedule;
use serde_json::{Value, json};
use support::{Server, picture, settings};
use url::Url;

const SCHEDULE: Schedule = Schedule {
    start: 1_798_729_200_000,
    every: 12,
    applied: 1_798_780_000_000,
};
static GO: AtomicBool = AtomicBool::new(false);

/// 로그인은 정해진 포트 두 개만 쓰므로 한 번에 하나씩 시험한다
static ONE_LOGIN: Mutex<()> = Mutex::new(());

fn visit(url: String) -> (u16, String) {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .build()
        .into();
    let mut response = agent.get(url).call().unwrap();
    let text = response.body_mut().read_to_string().unwrap();
    (response.status().as_u16(), text)
}

fn query(login: &Login) -> HashMap<String, String> {
    let url = Url::parse(login.url()).unwrap();
    url.query_pairs().into_owned().collect()
}

#[test]
fn login_takes_only_the_answer_to_its_own_request() {
    let _one = ONE_LOGIN.lock().unwrap_or_else(PoisonError::into_inner);
    let server = Server::start(0);
    let api = server.api();
    let login = api.start_login("157").unwrap();
    let query = query(&login);
    assert_eq!(query["client_id"], "157");
    assert_eq!(query["response_type"], "code");
    assert_eq!(query["scope[0]"], "auth");
    assert_eq!(query["scope[1]"], "gravatar-profile:read");
    assert_eq!(query["scope[2]"], "gravatar-profile:manage");
    assert!(query["redirect_uri"].starts_with("http://localhost"));
    assert!(query["state"].len() >= 32);

    let (home, state) = (query["redirect_uri"].clone(), query["state"].clone());
    let browser = thread::spawn(move || {
        [
            visit(format!("{home}/favicon.ico")),
            visit(format!("{home}/?code=stolen&state=guess")),
            visit(format!("{home}/?code=a%2Bb&state={state}")),
        ]
    });
    let token = api.finish_login(login, "157", "secret", "hash", &GO);
    assert_eq!(token.unwrap(), "gravatar-token");
    let [icon, forged, answer] = browser.join().unwrap();
    assert_eq!((icon.0, forged.0, answer.0), (404, 404, 200));
    assert!(answer.1.contains("avatar-shuffle로 돌아가세요"));

    let form = &server.sent("POST /oauth2/token")[0];
    let form: HashMap<_, _> = url::form_urlencoded::parse(form.as_bytes()).collect();
    assert_eq!(form["code"], "a+b");
    assert_eq!(form["client_secret"], "secret");
    assert_eq!(form["redirect_uri"], query["redirect_uri"]);
    assert_eq!(form["grant_type"], "authorization_code");
    assert_eq!(
        server
            .sent("GET /me/associated-email?email_hash=hash")
            .len(),
        1
    );
}

#[test]
fn login_uses_another_port_when_80_is_taken() {
    let _one = ONE_LOGIN.lock().unwrap_or_else(PoisonError::into_inner);
    let _taken = TcpListener::bind("127.0.0.1:80"); // 이미 다른 프로그램이 쓰고 있어도 된다
    let login = Server::start(0).api().start_login("157").unwrap();
    assert_eq!(query(&login)["redirect_uri"], "http://localhost:17645");
}

#[test]
fn login_explains_why_it_failed() {
    let _one = ONE_LOGIN.lock().unwrap_or_else(PoisonError::into_inner);
    let server = Server::start(0);
    let api = server.api();
    let login = |answer: &str| {
        let login = api.start_login("157").unwrap();
        let query = query(&login);
        let url = format!(
            "{}/?{answer}&state={}",
            query["redirect_uri"], query["state"]
        );
        let browser = thread::spawn(move || visit(url));
        let result = api.finish_login(login, "157", "secret", "hash", &GO);
        browser.join().unwrap();
        result.unwrap_err()
    };
    assert!(login("error=access_denied").contains("승인하지 않았습니다"));

    server.state().owns_email = false;
    assert!(login("code=a").contains("이 이메일"));

    server.state().refuse = vec![(
        "POST /oauth2/token",
        400,
        r#"{"error":"invalid_client","error_description":"Unknown client_id."}"#,
    )];
    assert!(login("code=a").contains("Client ID나 Client Secret"));

    assert!(api.start_login("abc").err().unwrap().contains("숫자"));
}

#[test]
fn login_stops_when_asked_and_frees_its_address() {
    let _one = ONE_LOGIN.lock().unwrap_or_else(PoisonError::into_inner);
    let api = Server::start(0).api();
    let started = Instant::now();
    for _ in 0..3 {
        let login = api.start_login("157").unwrap();
        let stopped = api.finish_login(login, "157", "secret", "hash", &AtomicBool::new(true));
        assert!(stopped.is_err());
    }
    assert!(started.elapsed() < Duration::from_secs(5));
}

#[test]
fn photos_are_listed_added_chosen_and_deleted() {
    let server = Server::start(2);
    let (api, settings) = (server.api(), settings(SCHEDULE));
    let photos = api.photos(&settings).unwrap();
    let ids: Vec<_> = photos
        .iter()
        .map(|photo| (photo.image_id.as_str(), photo.selected))
        .collect();
    assert_eq!(ids, [("photo0", true), ("photo1", false)]);

    let file = picture(32, 32, 2);
    let added = api.upload(&settings, &file, "image/png").unwrap();
    assert_eq!((added.image_id.as_str(), added.selected), ("photo2", false));
    assert_eq!(server.state().photos[2].1, file);
    assert_eq!(server.state().current.as_deref(), Some("photo0")); // 지금 사진은 그대로다
    assert_eq!(server.sent("POST /me/avatars?select_avatar=false").len(), 1);

    api.select(&settings, "photo2").unwrap();
    assert_eq!(server.state().current.as_deref(), Some("photo2"));
    assert_eq!(
        server.sent_json("POST /me/avatars/photo2/email"),
        [json!({ "email_hash": "hash" })]
    );

    api.delete(&settings, "photo1").unwrap();
    assert_eq!(server.state().photos.len(), 2);

    let requests = &server.state().requests;
    assert!(
        requests
            .iter()
            .all(|request| request.authorization == "Bearer gravatar-token")
    );
}

#[test]
fn a_picture_is_fetched_without_the_token() {
    let server = Server::start(1);
    let bytes = server
        .api()
        .picture(&format!("{}/image/photo0", server.base))
        .unwrap();
    assert_eq!(bytes, picture(64, 64, 0));
    assert_eq!(server.state().requests[0].authorization, "");
}

#[test]
fn a_revoked_gravatar_connection_asks_to_connect_again() {
    let server = Server::start(1);
    server.state().refuse = vec![(
        "GET /me/avatars",
        401,
        r#"{"error":"You are not authorized."}"#,
    )];
    let problem = server.api().photos(&settings(SCHEDULE)).err().unwrap();
    assert!(problem.contains("연결…"), "{problem}");
}

#[test]
fn other_gravatar_errors_keep_the_reason() {
    let server = Server::start(1);
    server.state().refuse = vec![(
        "POST /me/avatars",
        400,
        r#"{"error":"Unsupported image type","code":"unsupported_image"}"#,
    )];
    let problem = server
        .api()
        .upload(&settings(SCHEDULE), b"x", "image/png")
        .err()
        .unwrap();
    assert!(problem.contains("Unsupported image type"), "{problem}");
}

#[test]
fn last_change_comes_from_the_avatar_address() {
    let server = Server::start(1);
    let (api, settings) = (server.api(), settings(SCHEDULE));
    assert_eq!(api.last_changed(&settings).unwrap(), None);
    server.state().changed = Some("Fri, 01 Jan 2027 09:17:56 GMT".into());
    assert_eq!(
        api.last_changed(&settings).unwrap(),
        Some(1_798_795_076_000)
    );
    assert_eq!(server.sent("HEAD /avatar/hash?d=404&s=80").len(), 2);
}

#[test]
fn cloudflare_needs_exactly_one_account_and_worker_permission() {
    let server = Server::start(0);
    let api = server.api();
    assert_eq!(api.cloudflare_account("token").unwrap(), "account1");
    assert_eq!(server.state().requests[0].authorization, "Bearer token");

    server.state().accounts = vec![];
    assert!(
        api.cloudflare_account("token")
            .unwrap_err()
            .contains("계정")
    );
    // 어느 계정에 올릴지 마음대로 고르지 않는다
    server.state().accounts = vec!["account1", "account2"];
    assert!(
        api.cloudflare_account("token")
            .unwrap_err()
            .contains("하나만")
    );

    server.state().accounts = vec!["account1"];
    server.state().refuse = vec![(
        "GET /accounts/account1/workers/scripts",
        403,
        r#"{"success":false,"errors":[{"code":10000,"message":"Authentication error"}],"messages":[],"result":null}"#,
    )];
    assert!(
        api.cloudflare_account("token")
            .unwrap_err()
            .contains("API 토큰")
    );
}

#[test]
fn deploy_sends_the_worker_and_its_timetable() {
    let server = Server::start(0);
    server.api().deploy(&settings(SCHEDULE)).unwrap();
    let script = &server.sent("PUT /accounts/account1/workers/scripts/avatar-shuffle HTTP")[0];
    let worker = include_str!("../worker/worker.mjs");
    assert!(script.contains(worker));
    assert!(script.contains("application/javascript+module"));
    let metadata = script.lines().find(|line| line.starts_with('{')).unwrap();
    let metadata: Value = serde_json::from_str(metadata).unwrap();
    assert_eq!(metadata["main_module"], "worker.mjs");
    assert_eq!(metadata["compatibility_flags"], json!(["nodejs_compat"]));
    assert_eq!(
        metadata["bindings"],
        json!([
            { "type": "secret_text", "name": "GRAVATAR_TOKEN", "text": "gravatar-token" },
            { "type": "plain_text", "name": "EMAIL_HASH", "text": "hash" },
            { "type": "plain_text", "name": "START", "text": "1798729200000" },
            { "type": "plain_text", "name": "EVERY", "text": "12" },
        ])
    );
    let timetable =
        server.sent_json("PUT /accounts/account1/workers/scripts/avatar-shuffle/schedules");
    assert_eq!(timetable, [json!([{ "cron": "*/30 * * * *" }])]);
}

#[test]
fn deploy_explains_what_cloudflare_refused() {
    let server = Server::start(0);
    let (api, settings) = (server.api(), settings(SCHEDULE));
    server.state().refuse = vec![(
        "PUT /accounts",
        400,
        r#"{"success":false,"errors":[{"code":10063,"message":"You need a workers.dev subdomain"}],"messages":[],"result":null}"#,
    )];
    let failure = api.deploy(&settings).unwrap_err();
    assert!(failure.problem.contains("Workers & Pages"));
    assert!(!failure.deployed);
    server.state().refuse = vec![(
        "PUT /accounts/account1/workers/scripts/avatar-shuffle/schedules",
        400,
        r#"{"success":false,"errors":[{"code":10072,"message":"too many cron triggers"}],"messages":[],"result":null}"#,
    )];
    let failure = api.deploy(&settings).unwrap_err();
    assert!(failure.problem.contains("too many cron triggers"));
    assert!(failure.deployed); // 예약만 실패했고 Worker는 이미 바뀌었다
}

#[test]
fn the_email_is_hashed_the_way_gravatar_does() {
    // https://docs.gravatar.com/api/avatars/hash/ 의 예
    let hash = "84059b07d4be67b806386c0aad8070a23f18836bbaae342275dc0a83414c32ee";
    assert_eq!(email_hash(" MyEmailAddress@example.com "), hash);
}
