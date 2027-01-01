//! 연결 정보와 주기. 토큰이 들어 있어 파일로 두지 않고 Windows 자격 증명 관리자에 통째로 저장한다.
use gpui_kit::{App, AppContext as _, Task};
use serde::{Deserialize, Serialize};

use crate::schedule::Schedule;

/// 자격 증명 관리자에 보이는 이름
const KEY: &str = "https://github.com/100rootrain/avatar-shuffle";

/// `Debug`는 일부러 없다: 토큰이 로그나 오류 글에 섞이지 않게 한다.
#[derive(Clone, Serialize, Deserialize)]
pub struct Settings {
    pub gravatar_token: String,
    pub email_hash: String,
    pub cloudflare_token: String,
    pub account_id: String,
    pub schedule: Schedule,
}

impl Settings {
    /// 저장한 것이 없거나 읽을 수 없으면 `None`: 처음부터 연결한다
    pub fn load(cx: &App) -> Task<Option<Self>> {
        let saved = cx.read_credentials(KEY);
        cx.background_spawn(async move {
            let (_, bytes) = saved.await.ok()??;
            serde_json::from_slice(&bytes).ok()
        })
    }

    pub fn save(&self, cx: &App) -> Task<Result<(), String>> {
        let bytes = serde_json::to_vec(self).expect("글자와 숫자뿐이다");
        let saved = cx.write_credentials(KEY, "avatar-shuffle", &bytes);
        cx.background_spawn(async move {
            saved
                .await
                .map_err(|error| format!("연결 정보를 저장하지 못했습니다: {error}"))
        })
    }
}
