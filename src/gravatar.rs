//! Gravatar: 브라우저 승인으로 로그인하고, 사진을 올리고, 쓸 사진을 고른다.
//! API 문서: https://docs.gravatar.com/rest-api/
use std::collections::HashMap;
use std::io::{BufRead as _, BufReader, Read as _, Write as _};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use chrono::DateTime;
use serde::Deserialize;
use sha2::{Digest as _, Sha256};
use ureq::http::Response;
use ureq::unversioned::multipart::{Form, Part};
use ureq::{Body, Error};
use url::Url;

use crate::api::Api;
use crate::settings::Settings;

/// 승인을 기다리는 시간
const PATIENCE: Duration = Duration::from_secs(5 * 60);

#[derive(Clone, Deserialize)]
pub struct Photo {
    pub image_id: String,
    pub image_url: String,
    /// 지금 쓰는 사진인가
    #[serde(default)]
    pub selected: bool,
}

/// Gravatar는 이메일 대신 이 값으로 사람을 찾는다
pub fn email_hash(email: &str) -> String {
    format!("{:x}", Sha256::digest(email.trim().to_lowercase()))
}

/// 시작한 로그인. 브라우저가 돌아올 주소를 열어두고 있다
pub struct Login {
    url: String,
    home: &'static str,
    state: String,
    listeners: Vec<TcpListener>,
}

impl Login {
    /// 브라우저로 열 승인 화면
    pub fn url(&self) -> &str {
        &self.url
    }

    fn wait(&self, stop: &AtomicBool) -> Result<String, String> {
        let started = Instant::now();
        while !stop.load(Ordering::Relaxed) {
            if started.elapsed() > PATIENCE {
                return Err("5분 동안 승인이 없어 멈췄습니다. 다시 연결하세요.".into());
            }
            for listener in &self.listeners {
                if let Ok((stream, _)) = listener.accept()
                    && let Some(answer) = self.answer(&stream)
                {
                    return answer;
                }
            }
            thread::sleep(Duration::from_millis(50));
        }
        Err("연결을 취소했습니다.".into())
    }

    /// 이 로그인의 답이 아닌 요청(아이콘, 다른 페이지가 보낸 것)은 `None`
    fn answer(&self, mut stream: &TcpStream) -> Option<Result<String, String>> {
        stream.set_nonblocking(false).ok()?;
        stream.set_read_timeout(Some(Duration::from_secs(2))).ok()?;
        // 끝까지 읽지 않고 닫으면 브라우저가 답 대신 연결 오류를 보여준다
        let lines = BufReader::new(stream).take(64 * 1024).lines();
        let head: Vec<_> = lines
            .map_while(Result::ok)
            .take_while(|line| !line.is_empty())
            .collect();
        let path = head.first()?.split(' ').nth(1)?;
        let url = Url::parse(self.home).ok()?.join(path).ok()?;
        let query: HashMap<_, _> = url.query_pairs().collect();
        let answer = (query.get("state").map(|state| &**state) == Some(&*self.state)).then(|| {
            query
                .get("code")
                .map(|code| code.to_string())
                .ok_or_else(|| "브라우저에서 승인하지 않았습니다.".to_owned())
        });
        let (status, text) = match &answer {
            Some(Ok(_)) => (
                200,
                "승인했습니다. 이 탭을 닫고 avatar-shuffle로 돌아가세요.",
            ),
            Some(Err(_)) => (
                200,
                "승인하지 않았습니다. 이 탭을 닫고 avatar-shuffle로 돌아가세요.",
            ),
            None => (404, ""),
        };
        let page = format!(
            "<!doctype html><html lang=ko><meta charset=utf-8><title>avatar-shuffle</title><p>{text}"
        );
        let head = format!(
            "HTTP/1.1 {status} OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            page.len()
        );
        let _ = stream.write_all((head + &page).as_bytes());
        answer
    }
}

/// 브라우저가 돌아올 주소를 이 PC에서만 연다. 브라우저는 `localhost`를 두 주소 가운데 어느 쪽으로도 찾아올 수 있다.
fn open_home() -> Result<(Vec<TcpListener>, &'static str), String> {
    let open = |port: u16| -> Vec<TcpListener> {
        ["127.0.0.1", "::1"]
            .into_iter()
            .filter_map(|address| TcpListener::bind((address, port)).ok())
            .filter(|listener| listener.set_nonblocking(true).is_ok())
            .collect()
    };
    // Gravatar 앱에 등록하는 주소(http://localhost)와 똑같은 80번을 먼저 쓴다. 다른 프로그램이 쓰고 있으면 포트를 붙인다.
    // Mac은 일반 앱에 80번을 열어주지 않아 항상 포트를 붙인다.
    // 문서에는 등록한 주소와 같아야 한다고 나오지만, 서버는 등록한 주소로 시작하면 받아준다 (2027-01-02에 요청해 확인)
    let same = open(80);
    if same.len() == 2 {
        return Ok((same, "http://localhost"));
    }
    drop(same);
    let other = open(17645);
    if other.is_empty() {
        return Err("승인 결과를 받을 주소를 열지 못했습니다. 잠시 뒤 다시 연결하세요.".into());
    }
    Ok((other, "http://localhost:17645"))
}

impl Api {
    /// 승인 화면 주소를 만든다. 받은 `Login`의 주소를 브라우저로 열고 `finish_login`을 부른다
    pub fn start_login(&self, client_id: &str) -> Result<Login, String> {
        if client_id.is_empty() || !client_id.bytes().all(|byte| byte.is_ascii_digit()) {
            return Err("Client ID는 숫자입니다. Gravatar 앱 화면에서 다시 복사하세요.".into());
        }
        let (listeners, home) = open_home()?;
        let mut random = [0; 16];
        getrandom::fill(&mut random).map_err(|error| error.to_string())?;
        let state = format!("{:032x}", u128::from_ne_bytes(random));
        let url = Url::parse_with_params(
            &format!("{}/oauth2/authorize", self.hosts.wordpress),
            [
                ("client_id", client_id),
                ("redirect_uri", home),
                ("response_type", "code"),
                ("state", &state),
                ("scope[0]", "auth"),
                ("scope[1]", "gravatar-profile:read"),
                ("scope[2]", "gravatar-profile:manage"),
            ],
        )
        .map_err(|error| error.to_string())?;
        Ok(Login {
            url: url.into(),
            home,
            state,
            listeners,
        })
    }

    /// 승인을 기다려 토큰을 받고, 이메일이 승인한 계정의 것인지 확인한다. `stop`을 켜면 그만둔다
    pub fn finish_login(
        &self,
        login: Login,
        client_id: &str,
        client_secret: &str,
        email_hash: &str,
        stop: &AtomicBool,
    ) -> Result<String, String> {
        #[derive(Deserialize)]
        struct Token {
            access_token: String,
        }
        #[derive(Deserialize)]
        struct Owner {
            associated: bool,
        }
        let code = login.wait(stop)?;
        let form = [
            ("client_id", client_id),
            ("client_secret", client_secret),
            ("code", &code),
            ("redirect_uri", login.home),
            ("grant_type", "authorization_code"),
        ];
        let url = format!("{}/oauth2/token", self.hosts.wordpress);
        let token: Token = read(self.agent.post(url).send_form(form))?;
        let url = format!(
            "{}/me/associated-email?email_hash={email_hash}",
            self.hosts.gravatar_api
        );
        let request = self
            .agent
            .get(url)
            .header("Authorization", bearer(&token.access_token));
        if read::<Owner>(request.call())?.associated {
            Ok(token.access_token)
        } else {
            Err("승인한 Gravatar 계정에 이 이메일이 없습니다. 이메일을 확인하거나 Gravatar에 추가하세요.".into())
        }
    }

    /// 올려둔 사진 전부
    pub fn photos(&self, settings: &Settings) -> Result<Vec<Photo>, String> {
        let url = format!(
            "{}/me/avatars?selected_email_hash={}",
            self.hosts.gravatar_api, settings.email_hash
        );
        let request = self
            .agent
            .get(url)
            .header("Authorization", bearer(&settings.gravatar_token));
        read(request.call())
    }

    /// 목록에만 더한다. 지금 쓰는 사진은 그대로다
    pub fn upload(&self, settings: &Settings, image: &[u8], mime: &str) -> Result<Photo, String> {
        let url = format!("{}/me/avatars?select_avatar=false", self.hosts.gravatar_api);
        let image = Part::bytes(image)
            .file_name("avatar")
            .mime_str(mime)
            .map_err(offline)?;
        let request = self
            .agent
            .post(url)
            .header("Authorization", bearer(&settings.gravatar_token));
        read(request.send(Form::new().part("image", image)))
    }

    pub fn select(&self, settings: &Settings, image_id: &str) -> Result<(), String> {
        let url = format!("{}/me/avatars/{image_id}/email", self.hosts.gravatar_api);
        let request = self
            .agent
            .post(url)
            .header("Authorization", bearer(&settings.gravatar_token));
        check(request.send_json(HashMap::from([("email_hash", &settings.email_hash)]))).map(drop)
    }

    pub fn delete(&self, settings: &Settings, image_id: &str) -> Result<(), String> {
        let url = format!("{}/me/avatars/{image_id}", self.hosts.gravatar_api);
        let request = self
            .agent
            .delete(url)
            .header("Authorization", bearer(&settings.gravatar_token));
        check(request.call()).map(drop)
    }

    /// 프로필 사진이 마지막으로 바뀐 시각(밀리초). GitHub가 보는 것과 같은 주소의 머리글에서 읽는다
    pub fn last_changed(&self, settings: &Settings) -> Result<Option<i64>, String> {
        let url = format!(
            "{}/avatar/{}?d=404&s=80",
            self.hosts.gravatar, settings.email_hash
        );
        let response = self.agent.head(url).call().map_err(offline)?;
        let time = response
            .headers()
            .get("last-modified")
            .filter(|_| response.status().is_success());
        Ok(time
            .and_then(|time| DateTime::parse_from_rfc2822(time.to_str().ok()?).ok())
            .map(|time| time.timestamp_millis()))
    }

    /// 그림 파일. 누구나 볼 수 있는 주소라 토큰을 보내지 않는다
    pub fn picture(&self, url: &str) -> Result<Vec<u8>, String> {
        let mut response = check(self.agent.get(url).call())?;
        response.body_mut().read_to_vec().map_err(offline)
    }
}

fn bearer(token: &str) -> String {
    format!("Bearer {token}")
}

fn offline(error: Error) -> String {
    format!("Gravatar에 연결하지 못했습니다. 인터넷을 확인하세요. ({error})")
}

fn read<T: serde::de::DeserializeOwned>(
    response: Result<Response<Body>, Error>,
) -> Result<T, String> {
    check(response)?.body_mut().read_json().map_err(offline)
}

/// 거절당했으면 이유를 돌려준다
fn check(response: Result<Response<Body>, Error>) -> Result<Response<Body>, String> {
    #[derive(Default, Deserialize)]
    struct Refusal {
        error: String,
        error_description: Option<String>,
    }
    let mut response = response.map_err(offline)?;
    let status = response.status();
    if status.is_success() {
        return Ok(response);
    }
    let refusal: Refusal = response.body_mut().read_json().unwrap_or_default();
    Err(match (status.as_u16(), refusal.error.as_str()) {
        (_, "invalid_client") => {
            "Client ID나 Client Secret이 맞지 않습니다. Gravatar 앱 화면에서 다시 복사하세요."
                .into()
        }
        (401 | 403, _) => "Gravatar 연결이 끊겼습니다. 아래 ‘연결…’에서 다시 연결하세요.".into(),
        (413, _) => "파일이 너무 큽니다.".into(),
        (status, error) => {
            let reason = refusal
                .error_description
                .unwrap_or_else(|| error.to_owned());
            format!("Gravatar가 거절했습니다: {reason} ({status})")
        }
    })
}
