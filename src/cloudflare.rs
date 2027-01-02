//! Cloudflare: 사용자의 계정에 Worker를 올리고 30분마다 깨운다. Node나 Wrangler 없이 API로 바로 올린다.
//! API 문서: https://developers.cloudflare.com/api/resources/workers/
use serde::Deserialize;
use serde::de::IgnoredAny;
use serde_json::json;
use ureq::http::Response;
use ureq::unversioned::multipart::{Form, Part};
use ureq::{Body, Error};

use crate::api::Api;
use crate::settings::Settings;

const WORKER: &str = include_str!("../worker/worker.mjs");

/// 설정을 끝까지 적용하지 못한 이유
#[derive(Debug)]
pub struct Failure {
    pub problem: String,
    /// Worker는 이미 새 설정으로 돈다. 그 뒤의 예약이나 저장이 실패했다
    pub deployed: bool,
}

impl From<String> for Failure {
    fn from(problem: String) -> Self {
        Self {
            problem,
            deployed: false,
        }
    }
}

impl Api {
    /// 토큰으로 Worker를 올릴 계정을 찾는다
    pub fn cloudflare_account(&self, token: &str) -> Result<String, String> {
        #[derive(Deserialize)]
        struct Account {
            id: String,
        }
        let get = |path: &str| {
            let url = format!("{}/accounts{path}", self.hosts.cloudflare);
            self.agent
                .get(url)
                .header("Authorization", format!("Bearer {token}"))
                .call()
        };
        let accounts: Vec<Account> = read(get(""))?;
        let [Account { id }] = accounts.as_slice() else {
            return Err(if accounts.is_empty() {
                "이 토큰으로 볼 수 있는 계정이 없습니다. 아래 링크에서 다시 만드세요.".into()
            } else {
                "계정이 여러 개입니다. 토큰을 만들 때 Account Resources에서 하나만 고르세요.".into()
            });
        };
        read::<IgnoredAny>(get(&format!("/{id}/workers/scripts")))?; // Worker 권한이 없으면 여기서 거절된다
        Ok(id.clone())
    }

    /// Worker를 지금 설정으로 올린다. 이미 있으면 바꾼다
    pub fn deploy(&self, settings: &Settings) -> Result<(), Failure> {
        let url = format!(
            "{}/accounts/{}/workers/scripts/avatar-shuffle",
            self.hosts.cloudflare, settings.account_id
        );
        let put = |path: &str| {
            let token = format!("Bearer {}", settings.cloudflare_token);
            self.agent
                .put(format!("{url}{path}"))
                .header("Authorization", token)
        };
        let metadata = json!({
            "main_module": "worker.mjs",
            "compatibility_date": "2026-12-01",
            "compatibility_flags": ["nodejs_compat"],
            "observability": { "enabled": true }, // 안 바뀔 때 Cloudflare 화면에서 이유를 볼 수 있다
            "bindings": [
                { "type": "secret_text", "name": "GRAVATAR_TOKEN", "text": settings.gravatar_token },
                { "type": "plain_text", "name": "EMAIL_HASH", "text": settings.email_hash },
                { "type": "plain_text", "name": "START", "text": settings.schedule.start.to_string() },
                { "type": "plain_text", "name": "EVERY", "text": settings.schedule.every.to_string() },
            ],
        })
        .to_string();
        let metadata = Part::text(&metadata)
            .mime_str("application/json")
            .map_err(offline)?;
        let worker = Part::text(WORKER)
            .file_name("worker.mjs")
            .mime_str("application/javascript+module")
            .map_err(offline)?;
        let form = Form::new()
            .part("metadata", metadata)
            .part("worker.mjs", worker);
        read::<IgnoredAny>(put("").send(form))?; // 올리는 즉시 새 설정으로 돈다
        read::<IgnoredAny>(put("/schedules").send_json(json!([{ "cron": "*/30 * * * *" }])))
            .map(drop)
            .map_err(|problem| Failure {
                problem,
                deployed: true,
            })
    }
}

fn offline(error: Error) -> String {
    format!("Cloudflare에 연결하지 못했습니다. 인터넷을 확인하세요. ({error})")
}

/// 답에서 결과만 꺼낸다. 거절당했으면 이유를 돌려준다
fn read<T: serde::de::DeserializeOwned>(
    response: Result<Response<Body>, Error>,
) -> Result<T, String> {
    #[derive(Deserialize)]
    struct Answer<T> {
        result: T,
    }
    #[derive(Default, Deserialize)]
    struct Refusal {
        errors: Vec<Reason>,
    }
    #[derive(Deserialize)]
    struct Reason {
        code: i64,
        message: String,
    }
    let mut response = response.map_err(offline)?;
    let status = response.status();
    if status.is_success() {
        let answer: Answer<T> = response.body_mut().read_json().map_err(offline)?;
        return Ok(answer.result);
    }
    let refusal: Refusal = response.body_mut().read_json().unwrap_or_default();
    Err(match refusal.errors.first() {
        Some(Reason { code: 6003 | 9109 | 10000, .. }) => {
            "API 토큰이 맞지 않거나 권한이 모자랍니다. ‘Cloudflare에서 토큰 만들기’로 새로 만드세요.".into()
        }
        Some(Reason { code: 10063, .. }) => {
            "Workers를 처음 쓰는 계정입니다. Cloudflare에서 Workers & Pages를 한 번 연 뒤 다시 시도하세요.".into()
        }
        Some(Reason { code, message }) => format!("Cloudflare가 거절했습니다: {message} ({code})"),
        None => format!("Cloudflare가 거절했습니다. ({status})"),
    })
}
