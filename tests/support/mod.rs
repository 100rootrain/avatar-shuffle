//! 가짜 Gravatar, WordPress.com, Cloudflare. 한 서버가 모두 대신하고 받은 요청을 기억한다.
#![allow(dead_code)] // 테스트 파일마다 쓰는 것이 다르다
use std::io::{BufRead as _, BufReader, Cursor, Read as _, Write as _};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread;

use avatar_shuffle::api::{Api, Hosts};
use avatar_shuffle::schedule::Schedule;
use avatar_shuffle::settings::Settings;
use image::{DynamicImage, ImageFormat, Rgb, RgbImage};
use serde_json::{Value, json};

/// 진짜 연결 정보를 덮어쓰지 않게 따로 저장하는 이름
pub const SAVED_AS: &str = "avatar-shuffle-preview";

pub struct Request {
    /// `POST /me/avatars?select_avatar=false`
    pub line: String,
    pub authorization: String,
    pub body: Vec<u8>,
}

pub struct State {
    /// 사진 번호와 그림. 올린 순서다
    pub photos: Vec<(String, Vec<u8>)>,
    pub current: Option<String>,
    /// 사진 주소의 `Last-Modified`. 없으면 404
    pub changed: Option<String>,
    pub owns_email: bool,
    pub accounts: Vec<&'static str>,
    /// 이 글로 시작하는 요청을 거절한다 (상태 코드, 본문)
    pub refuse: Vec<(&'static str, u16, &'static str)>,
    pub requests: Vec<Request>,
    uploaded: usize,
}

pub struct Server {
    pub base: String,
    state: Arc<Mutex<State>>,
}

impl Server {
    /// 사진 `count`장이 있고 첫 사진을 쓰고 있는 계정
    pub fn start(count: usize) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let photos: Vec<_> = (0..count)
            .map(|index| (format!("photo{index}"), picture(64, 64, index)))
            .collect();
        let state = Arc::new(Mutex::new(State {
            current: photos.first().map(|(id, _)| id.clone()),
            photos,
            changed: None,
            owns_email: true,
            accounts: vec!["account1"],
            refuse: Vec::new(),
            requests: Vec::new(),
            uploaded: count,
        }));
        let server = Self { base, state };
        let (base, state) = (server.base.clone(), server.state.clone());
        thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let (base, state) = (base.clone(), state.clone());
                thread::spawn(move || serve(stream, &base, &state));
            }
        });
        server
    }

    pub fn api(&self) -> Arc<Api> {
        Arc::new(Api::new(Hosts {
            gravatar_api: self.base.clone(),
            gravatar: self.base.clone(),
            wordpress: self.base.clone(),
            cloudflare: self.base.clone(),
            saved_as: SAVED_AS.into(),
        }))
    }

    pub fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap()
    }

    /// 이 글로 시작하는 요청의 본문들
    pub fn sent(&self, start: &str) -> Vec<String> {
        self.state()
            .requests
            .iter()
            .filter(|request| request.line.starts_with(start))
            .map(|request| String::from_utf8_lossy(&request.body).into_owned())
            .collect()
    }

    pub fn sent_json(&self, start: &str) -> Vec<Value> {
        let sent = self.sent(start);
        sent.iter()
            .map(|body| serde_json::from_str(body).unwrap())
            .collect()
    }

    /// Worker에 마지막으로 보낸 주기 (30분 칸 수). 거절한 것도 센다
    pub fn applied(&self) -> Option<i64> {
        let sent = self.sent("PUT /accounts/account1/workers/scripts/avatar-shuffle HTTP");
        let (_, rest) = sent.last()?.split_once(r#""name":"EVERY","text":""#)?;
        rest.split('"').next()?.parse().ok()
    }
}

pub fn settings(schedule: Schedule) -> Settings {
    Settings {
        gravatar_token: "gravatar-token".into(),
        email_hash: "hash".into(),
        cloudflare_token: "cloudflare-token".into(),
        account_id: "account1".into(),
        schedule,
        unfinished: false,
    }
}

/// 번호마다 색이 다른 PNG
pub fn picture(width: u32, height: u32, index: usize) -> Vec<u8> {
    const COLORS: [[u8; 3]; 6] = [
        [232, 168, 124],
        [133, 183, 157],
        [121, 150, 200],
        [226, 125, 96],
        [195, 141, 158],
        [240, 200, 110],
    ];
    let [r, g, b] = COLORS[index % COLORS.len()];
    let image = RgbImage::from_fn(width, height, |x, y| {
        let shade = ((x * 40 / width + y * 40 / height) as u8).min(60);
        Rgb([r - shade, g - shade, b - shade])
    });
    let mut bytes = Cursor::new(Vec::new());
    DynamicImage::from(image)
        .write_to(&mut bytes, ImageFormat::Png)
        .unwrap();
    bytes.into_inner()
}

fn serve(stream: TcpStream, base: &str, state: &Mutex<State>) {
    let mut reader = BufReader::new(&stream);
    let mut head = Vec::new();
    for line in reader.by_ref().lines() {
        match line {
            Ok(line) if line.is_empty() => break,
            Ok(line) => head.push(line),
            Err(_) => return,
        }
    }
    let Some(line) = head.first().cloned() else {
        return;
    };
    let header = |name: &str| {
        head.iter().find_map(|line| {
            let (key, value) = line.split_once(':')?;
            key.eq_ignore_ascii_case(name)
                .then(|| value.trim().to_owned())
        })
    };
    let length = header("content-length").map_or(0, |length| length.parse().unwrap());
    let mut body = vec![0; length];
    reader.read_exact(&mut body).unwrap();
    let request = Request {
        authorization: header("authorization").unwrap_or_default(),
        line,
        body,
    };
    let mut state = state.lock().unwrap();
    let (status, extra, body) = state.answer(base, &request);
    state.requests.push(request);
    drop(state);
    let head = format!(
        "HTTP/1.1 {status} X\r\nContent-Length: {}\r\n{extra}Connection: close\r\n\r\n",
        body.len()
    );
    let _ = (&stream).write_all(&[head.into_bytes(), body].concat());
}

impl State {
    fn answer(&mut self, base: &str, request: &Request) -> (u16, String, Vec<u8>) {
        let line = &request.line;
        if let Some((_, status, body)) = self
            .refuse
            .iter()
            .find(|(start, ..)| line.starts_with(start))
        {
            return (*status, String::new(), body.as_bytes().to_vec());
        }
        let ok = |value: Value| (200, String::new(), value.to_string().into_bytes());
        let cloudflare = |result: Value| {
            ok(json!({ "success": true, "errors": [], "messages": [], "result": result }))
        };
        let photo = |id: &str, selected: bool| {
            json!({
                "image_id": id, "image_url": format!("{base}/image/{id}"), "rating": "G",
                "alt_text": "", "updated_date": "2027-01-01T00:00:00Z", "selected": selected,
            })
        };
        let mut words = line.split(' ');
        let method = words.next().unwrap();
        let path = words.next().unwrap().split('?').next().unwrap();
        let parts: Vec<&str> = path.trim_start_matches('/').split('/').collect();
        match (method, parts.as_slice()) {
            ("POST", ["oauth2", "token"]) => ok(json!({ "access_token": "gravatar-token" })),
            ("GET", ["me", "associated-email"]) => ok(json!({ "associated": self.owns_email })),
            ("GET", ["me", "avatars"]) => ok(self
                .photos
                .iter()
                .map(|(id, _)| photo(id, self.current.as_ref() == Some(id)))
                .collect()),
            ("POST", ["me", "avatars"]) => {
                let id = format!("photo{}", self.uploaded);
                self.uploaded += 1;
                self.photos.push((id.clone(), file_in(&request.body)));
                ok(photo(&id, false))
            }
            ("POST", ["me", "avatars", id, "email"]) => {
                self.current = Some((*id).to_owned());
                ok(json!({}))
            }
            ("DELETE", ["me", "avatars", id]) => {
                self.photos.retain(|(photo, _)| photo != id);
                ok(json!({}))
            }
            ("GET", ["image", id]) => {
                let (_, bytes) = self.photos.iter().find(|(photo, _)| photo == id).unwrap();
                (200, String::new(), bytes.clone())
            }
            ("HEAD", ["avatar", _]) => match &self.changed {
                Some(time) => (200, format!("Last-Modified: {time}\r\n"), Vec::new()),
                None => (404, String::new(), Vec::new()),
            },
            ("GET", ["accounts"]) => cloudflare(
                self.accounts
                    .iter()
                    .map(|id| json!({ "id": id, "name": "테스트 계정" }))
                    .collect(),
            ),
            ("GET", ["accounts", _, "workers", "scripts"]) => cloudflare(json!([])),
            ("PUT", ["accounts", _, "workers", "scripts", ..]) => cloudflare(json!({})),
            _ => panic!("가짜 서버가 모르는 요청: {line}"),
        }
    }
}

/// multipart 본문에서 파일 내용만
fn file_in(body: &[u8]) -> Vec<u8> {
    let find =
        |bytes: &[u8], from: usize| (from..body.len()).find(|&at| body[at..].starts_with(bytes));
    let start = find(b"\r\n\r\n", 0).unwrap() + 4;
    body[start..find(b"\r\n--", start).unwrap()].to_vec()
}
