//! 연결 정보와 주기. 토큰이 들어 있어 파일로 두지 않고 Windows 자격 증명 관리자나 Mac 키체인에 통째로 저장한다.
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
    /// 이 설정을 Worker에 끝까지 적용하지 못했다. 앱을 다시 켜도 잊지 않게 함께 저장한다
    #[serde(default)]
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

    /// Worker에 적용하고 저장한다. `current`는 지금 저장된 설정이다.
    /// 저장된 것이 바뀌었으면 바뀐 설정을, 끝까지 적용하지 못했으면 그 이유를 준다
    pub fn apply(
        &self,
        current: Option<&Self>,
        api: &Arc<Api>,
        cx: &App,
    ) -> Task<(Option<Self>, Option<String>)> {
        let (new, current, api) = (self.clone(), current.cloned(), api.clone());
        cx.spawn(async move |cx| {
            let save = async |settings: Option<&Self>| {
                let saved = cx.update(|cx| match settings {
                    Some(settings) => {
                        let bytes = serde_json::to_vec(settings).expect("글자와 숫자뿐이다");
                        cx.write_credentials(&api.hosts.saved_as, "avatar-shuffle", &bytes)
                    }
                    None => cx.delete_credentials(&api.hosts.saved_as),
                });
                saved
                    .await
                    .map_err(|error| format!("이 PC에 저장하지 못했습니다. ({error})"))
            };
            let deploy = async |settings: &Self| {
                let (api, settings) = (api.clone(), settings.clone());
                cx.background_spawn(async move { api.deploy(&settings) })
                    .await
            };
            deploy_and_save(new, current, save, deploy).await
        })
    }
}

/// 기록이 Worker보다 뒤처지지 않게, 올리기 전에 못 마쳤다고 먼저 적는다.
/// 그래서 도중에 실패하거나 앱이 닫혀도 다시 켜서 마저 적용할 수 있다
async fn deploy_and_save(
    new: Settings,
    current: Option<Settings>,
    save: impl AsyncFn(Option<&Settings>) -> Result<(), String>,
    deploy: impl AsyncFn(&Settings) -> Result<(), Failure>,
) -> (Option<Settings>, Option<String>) {
    let trying = Settings {
        unfinished: true,
        ..new.clone()
    };
    let done = Settings {
        unfinished: false,
        ..new
    };
    // 다른 계정으로 옮기는 것이면 쓰던 Worker는 그대로다. 끝까지 적용하기 전에는 그 기록을 덮어쓰지 않는다
    let moving = current
        .as_ref()
        .is_some_and(|current| current.account_id != done.account_id);
    if !moving && let Err(problem) = save(Some(&trying)).await {
        return (None, Some(problem));
    }
    let result = match deploy(&done).await {
        Ok(()) => save(Some(&done)).await.map_err(|problem| Failure {
            problem,
            deployed: true,
        }),
        refused => refused,
    };
    match result {
        Ok(()) => (Some(done), None),
        Err(failure) if moving => (None, Some(failure.problem)),
        Err(failure) if failure.deployed => (Some(trying), Some(failure.problem)),
        // Worker는 그대로이니 되돌린다. 되돌리지 못하면 먼저 적어둔 것이 남는다
        Err(Failure { problem, .. }) => match save(current.as_ref()).await {
            Ok(()) => (None, Some(problem)),
            Err(unsaved) => (Some(trying), Some(format!("{problem} {unsaved}"))),
        },
    }
}

#[cfg(test)]
mod tests {
    use std::cell::{Cell, RefCell};

    use futures::executor::block_on;

    use super::*;

    fn settings(account: &str, every: i64, unfinished: bool) -> Settings {
        Settings {
            gravatar_token: "a".into(),
            email_hash: "b".into(),
            cloudflare_token: "c".into(),
            account_id: account.into(),
            schedule: Schedule {
                start: 0,
                every,
                applied: 0,
            },
            unfinished,
        }
    }

    fn brief(settings: &Settings) -> String {
        let mark = if settings.unfinished {
            " 못 마침"
        } else {
            ""
        };
        format!("{} {}{mark}", settings.account_id, settings.schedule.every)
    }

    #[test]
    fn the_record_never_falls_behind_the_worker() {
        // 쓰던 설정, 새 설정, 실패했으면 Worker는 바뀌었는지, 한 일의 순서, 이제부터 쓸 설정
        let cases: [(_, _, _, &[&str], _); 7] = [
            (
                Some(("a", 6)),
                ("a", 12),
                None,
                &["a 12 못 마침", "올림", "a 12"],
                Some("a 12"),
            ),
            // 예약만 거절당했다
            (
                Some(("a", 6)),
                ("a", 12),
                Some(true),
                &["a 12 못 마침", "올림"],
                Some("a 12 못 마침"),
            ),
            // 올리는 것부터 거절당했다
            (
                Some(("a", 6)),
                ("a", 12),
                Some(false),
                &["a 12 못 마침", "올림", "a 6"],
                None,
            ),
            // 처음 연결한다
            (
                None,
                ("a", 6),
                Some(true),
                &["a 6 못 마침", "올림"],
                Some("a 6 못 마침"),
            ),
            (
                None,
                ("a", 6),
                Some(false),
                &["a 6 못 마침", "올림", "지움"],
                None,
            ),
            // 다른 계정으로 옮긴다
            (
                Some(("a", 6)),
                ("b", 6),
                None,
                &["올림", "b 6"],
                Some("b 6"),
            ),
            (Some(("a", 6)), ("b", 6), Some(true), &["올림"], None),
        ];
        for (current, (account, every), failed, steps, then) in cases {
            let log = RefCell::new(Vec::new());
            let save = async |settings: Option<&Settings>| {
                log.borrow_mut().push(settings.map_or("지움".into(), brief));
                Ok(())
            };
            let deploy = async |_: &Settings| {
                log.borrow_mut().push("올림".into());
                failed.map_or(Ok(()), |deployed| {
                    let problem = "거절".into();
                    Err(Failure { problem, deployed })
                })
            };
            let current = current.map(|(account, every)| settings(account, every, false));
            let new = settings(account, every, true); // 못 마친 것을 다시 적용할 때는 표시가 켜진 채로 온다
            let (used, problem) = block_on(deploy_and_save(new, current, save, deploy));
            assert_eq!(log.into_inner(), steps);
            assert_eq!(used.as_ref().map(brief).as_deref(), then);
            assert_eq!(problem.is_some(), failed.is_some());
        }
    }

    #[test]
    fn nothing_is_deployed_if_it_cannot_be_saved() {
        let save = async |_: Option<&Settings>| Err("가득 참".to_owned());
        let deploy = async |_: &Settings| panic!("저장하지 못하면 올리지 않는다");
        let (used, problem) = block_on(deploy_and_save(
            settings("a", 12, false),
            Some(settings("a", 6, false)),
            save,
            deploy,
        ));
        assert!(used.is_none());
        assert_eq!(problem.as_deref(), Some("가득 참"));
    }

    #[test]
    fn what_is_left_in_the_record_is_used_if_it_cannot_be_written_again() {
        for (answer, problem) in [(Ok(()), "가득 참"), (Err("거절"), "거절 가득 참")] {
            let first = Cell::new(true);
            let save = async |_: Option<&Settings>| {
                let saved = first.replace(false).then_some(());
                saved.ok_or("가득 참".to_owned())
            };
            let deploy = async |_: &Settings| answer.map_err(|problem| problem.to_owned().into());
            let (new, current) = (settings("a", 12, false), settings("a", 6, false));
            let (used, reason) = block_on(deploy_and_save(new, Some(current), save, deploy));
            assert_eq!(used.as_ref().map(brief).as_deref(), Some("a 12 못 마침"));
            assert_eq!(reason.as_deref(), Some(problem));
        }
    }

    #[test]
    fn an_unfinished_change_is_remembered_and_older_records_still_load() {
        let older = r#"{"gravatar_token":"a","email_hash":"b","cloudflare_token":"c","account_id":"d","schedule":{"start":0,"every":6,"applied":0}}"#;
        assert!(!serde_json::from_str::<Settings>(older).unwrap().unfinished);
        let saved = serde_json::to_vec(&settings("a", 6, true)).unwrap();
        assert!(
            serde_json::from_slice::<Settings>(&saved)
                .unwrap()
                .unfinished
        );
    }
}
