//! 연결 정보와 주기. 토큰이 들어 있어 파일로 두지 않고 Windows 자격 증명 관리자에 통째로 저장한다.
use std::sync::Arc;

use gpui_kit::{App, AppContext as _, Task};
use serde::{Deserialize, Serialize};

use crate::api::Api;
use crate::cloudflare::Failure;
use crate::schedule::Schedule;

/// `Debug`는 일부러 없다: 토큰이 로그나 오류 글에 섞이지 않게 한다.
#[derive(Clone, Serialize, Deserialize)]
pub struct Settings {
    pub gravatar_token: String,
    pub email_hash: String,
    pub cloudflare_token: String,
    pub account_id: String,
    pub schedule: Schedule,
    /// Worker는 이 설정으로 바뀌었지만 예약이나 저장을 마치지 못했다. 화면을 오가도 따라다니게 여기 두고, 저장하지는 않는다
    #[serde(skip)]
    pub unfinished: bool,
}

impl Settings {
    /// 저장한 것이 없거나 읽을 수 없으면 `None`: 처음부터 연결한다
    pub fn load(api: &Api, cx: &App) -> Task<Option<Self>> {
        let saved = cx.read_credentials(&api.hosts.saved_as);
        cx.background_spawn(async move {
            let (_, bytes) = saved.await.ok()??;
            serde_json::from_slice(&bytes).ok()
        })
    }

    /// Worker에 적용하고, 성공하면 저장한다
    pub fn apply(&self, api: &Arc<Api>, cx: &App) -> Task<Result<(), Failure>> {
        let bytes = serde_json::to_vec(self).expect("글자와 숫자뿐이다");
        let (api, settings) = (api.clone(), self.clone());
        cx.spawn(async move |cx| {
            let deployed = api.clone();
            cx.background_spawn(async move { deployed.deploy(&settings) })
                .await?;
            cx.update(|cx| cx.write_credentials(&api.hosts.saved_as, "avatar-shuffle", &bytes))
                .await
                .map_err(|error| Failure {
                    problem: format!(
                        "Cloudflare에는 적용했지만 이 PC에 저장하지 못했습니다. ({error})"
                    ),
                    deployed: true,
                })
        })
    }
}
