//! 앱이 통신하는 곳. 하는 일은 gravatar.rs와 cloudflare.rs에 있다.
//! 모두 끝날 때까지 기다리는 함수이고, 실패는 화면에 그대로 보여줄 글로 돌려준다.
use std::time::Duration;

use ureq::tls::{RootCerts, TlsConfig, TlsProvider};

/// 서버 주소와 저장하는 곳. 테스트와 미리보기는 가짜 서버로 바꾼다
pub struct Hosts {
    pub gravatar_api: String,
    pub gravatar: String,
    pub wordpress: String,
    pub cloudflare: String,
    /// Windows 자격 증명 관리자나 Mac 키체인에 연결 정보를 저장하는 이름
    pub saved_as: String,
}

impl Default for Hosts {
    fn default() -> Self {
        Self {
            gravatar_api: "https://api.gravatar.com/v3".into(),
            gravatar: "https://gravatar.com".into(),
            wordpress: "https://public-api.wordpress.com".into(),
            cloudflare: "https://api.cloudflare.com/client/v4".into(),
            saved_as: "https://github.com/100rootrain/avatar-shuffle".into(),
        }
    }
}

pub struct Api {
    pub(crate) agent: ureq::Agent,
    pub(crate) hosts: Hosts,
}

impl Api {
    pub fn new(hosts: Hosts) -> Self {
        // 회사 인증서까지 운영체제가 믿는 것을 그대로 믿는다
        let tls = TlsConfig::builder()
            .provider(TlsProvider::NativeTls)
            .root_certs(RootCerts::PlatformVerifier)
            .build();
        let agent = ureq::Agent::config_builder()
            .tls_config(tls)
            .timeout_global(Some(Duration::from_secs(60)))
            .http_status_as_error(false) // 거절한 이유가 본문에 있다
            .user_agent(concat!("avatar-shuffle/", env!("CARGO_PKG_VERSION")))
            .build()
            .into();
        Self { agent, hosts }
    }
}
