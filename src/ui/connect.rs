//! Gravatar와 Cloudflare를 연결한다. 처음 한 번, 그리고 연결이 끊겼을 때 쓴다.
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use chrono::Local;
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::form::{field, v_form};
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::link::Link;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon, Sizable as _, StyledExt as _, h_flex, v_flex,
};
use gpui_kit::{
    AnyElement, App, AppContext as _, Context, Entity, EventEmitter, InteractiveElement as _,
    IntoElement, ParentElement as _, Render, SharedString, Styled as _, Window, div,
    prelude::FluentBuilder as _, rems,
};

use super::{problem, status};
use crate::api::Api;
use crate::gravatar::email_hash;
use crate::schedule::Schedule;
use crate::settings::Settings;

const GRAVATAR_APPS: &str = "https://gravatar.com/developers/applications";
/// 필요한 권한(Workers Scripts 편집, Account Settings 읽기)이 채워진 토큰 만들기 화면
const CLOUDFLARE_TOKENS: &str = "https://dash.cloudflare.com/profile/api-tokens?permissionGroupKeys=%5B%7B%22key%22%3A%22workers_scripts%22%2C%22type%22%3A%22edit%22%7D%2C%7B%22key%22%3A%22account_settings%22%2C%22type%22%3A%22read%22%7D%5D&accountId=*&zoneId=all&name=avatar-shuffle";
/// 처음 시작할 때의 주기 (3시간)
const FIRST_EVERY: i64 = 6;

/// 연결을 마쳤거나, 바꾸지 않고 돌아간다
pub struct Connected(pub Settings);

enum Step<T> {
    Form(Option<SharedString>),
    Working,
    Done(T),
}

impl<T> Step<T> {
    fn after(result: Result<T, String>) -> Self {
        match result {
            Ok(done) => Self::Done(done),
            Err(problem) => Self::Form(Some(problem.into())),
        }
    }
}

pub struct ConnectView {
    api: Arc<Api>,
    /// 다시 연결하러 왔으면, 취소할 때 돌아갈 설정
    current: Option<Settings>,
    email: Entity<InputState>,
    client_id: Entity<InputState>,
    client_secret: Entity<InputState>,
    api_token: Entity<InputState>,
    /// 토큰과 이메일 해시
    gravatar: Step<(String, String)>,
    /// 토큰과 계정 번호
    cloudflare: Step<(String, String)>,
    /// 켜면 브라우저 승인을 그만 기다린다
    stop: Arc<AtomicBool>,
    start: Step<()>,
}

impl EventEmitter<Connected> for ConnectView {}

impl Drop for ConnectView {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

impl ConnectView {
    pub fn new(
        api: Arc<Api>,
        current: Option<Settings>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let email = cx.new(|cx| InputState::new(window, cx).placeholder("name@example.com"));
        let (gravatar, cloudflare) = match current.clone() {
            Some(settings) => (
                Step::Done((settings.gravatar_token, settings.email_hash)),
                Step::Done((settings.cloudflare_token, settings.account_id)),
            ),
            None => {
                email.update(cx, |email, cx| email.focus(window, cx));
                (Step::Form(None), Step::Form(None))
            }
        };
        Self {
            api,
            current,
            email,
            client_id: cx.new(|cx| InputState::new(window, cx)),
            client_secret: cx.new(|cx| InputState::new(window, cx).masked(true)),
            api_token: cx.new(|cx| InputState::new(window, cx).masked(true)),
            gravatar,
            cloudflare,
            stop: Arc::default(),
            start: Step::Form(None),
        }
    }

    fn connect_gravatar(&mut self, cx: &mut Context<Self>) {
        let hash = email_hash(&self.email.read(cx).value());
        let client_id = text(&self.client_id, cx);
        let client_secret = text(&self.client_secret, cx);
        let login = match self.api.start_login(&client_id) {
            Ok(login) => login,
            Err(problem) => {
                self.gravatar = Step::Form(Some(problem.into()));
                return cx.notify();
            }
        };
        cx.open_url(login.url());
        self.gravatar = Step::Working;
        self.stop = Arc::default();
        cx.notify();
        let (api, stop) = (self.api.clone(), self.stop.clone());
        let work = cx.background_spawn(async move {
            let token = api.finish_login(login, &client_id, &client_secret, &hash, &stop)?;
            Ok((token, hash))
        });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            this.update(cx, |this, cx| {
                // 취소한 것은 본인이 아니까 이유를 적지 않는다
                this.gravatar = match result {
                    Err(_) if this.stop.load(Ordering::Relaxed) => Step::Form(None),
                    result => Step::after(result),
                };
                cx.notify();
            })
            .ok(); // 창을 닫았으면 할 일이 없다
        })
        .detach();
    }

    fn connect_cloudflare(&mut self, cx: &mut Context<Self>) {
        self.cloudflare = Step::Working;
        cx.notify();
        let (api, token) = (self.api.clone(), text(&self.api_token, cx));
        let work = cx.background_spawn(async move {
            let account = api.cloudflare_account(&token)?;
            Ok((token, account))
        });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            this.update(cx, |this, cx| {
                this.cloudflare = Step::after(result);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Worker를 올리고 설정을 저장한 뒤 메인 화면으로 간다
    fn start(&mut self, cx: &mut Context<Self>) {
        let (Step::Done((gravatar_token, email_hash)), Step::Done((cloudflare_token, account_id))) =
            (&self.gravatar, &self.cloudflare)
        else {
            return;
        };
        let every = self
            .current
            .as_ref()
            .map_or(FIRST_EVERY, |current| current.schedule.every);
        let settings = Settings {
            gravatar_token: gravatar_token.clone(),
            email_hash: email_hash.clone(),
            cloudflare_token: cloudflare_token.clone(),
            account_id: account_id.clone(),
            schedule: Schedule::new(every, Local::now()),
            unfinished: false,
        };
        self.start = Step::Working;
        cx.notify();
        let applied = settings.apply(&self.api, cx);
        cx.spawn(async move |this, cx| {
            let result = applied.await;
            this.update(cx, |this, cx| {
                if let Some(current) = &mut this.current
                    && current.account_id == settings.account_id
                    && result.as_ref().is_err_and(|failure| failure.deployed)
                {
                    // 쓰던 Worker가 이미 바뀌었다. 취소해도 그 설정으로 돌아가 마저 적용하게 한다
                    *current = Settings {
                        unfinished: true,
                        ..settings.clone()
                    };
                }
                // 어디서 실패했든 이 화면에 남아 `시작`으로 처음부터 다시 적용한다
                this.start = Step::after(result.map_err(|failure| failure.problem));
                if let Step::Done(()) = this.start {
                    cx.emit(Connected(settings));
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn gravatar_box(&self, cx: &mut Context<Self>) -> AnyElement {
        let waiting = matches!(self.gravatar, Step::Working);
        let empty = [&self.email, &self.client_id, &self.client_secret]
            .iter()
            .any(|input| text(input, cx).is_empty());
        let input = |id: &'static str, label: &'static str, state: &Entity<InputState>| {
            field()
                .label(label)
                .child(Input::new(state).id(id).aria_label(label).disabled(waiting))
        };
        let form = || {
            let hint = if waiting {
                div().child("브라우저에서 승인하세요.").into_any_element()
            } else {
                v_flex()
                    .items_start()
                    .child(
                        Link::new("gravatar-apps")
                            .href(GRAVATAR_APPS)
                            .child("Gravatar에서 앱 만들기"),
                    )
                    .child("Redirect URL에는 http://localhost를 넣으세요.")
                    .into_any_element()
            };
            v_flex()
                .gap_3()
                .child(
                    v_form()
                        .columns(2)
                        .child(input("email", "GitHub에 등록한 이메일", &self.email).col_span(2))
                        .child(input("client-id", "Client ID", &self.client_id))
                        .child(input("client-secret", "Client Secret", &self.client_secret)),
                )
                .child(
                    actions(hint, cx)
                        .when(waiting, |this| {
                            this.child(Button::new("cancel-gravatar").label("취소").on_click(
                                cx.listener(|this, _, _, _| {
                                    this.stop.store(true, Ordering::Relaxed)
                                }),
                            ))
                        })
                        .child(
                            Button::new("connect-gravatar")
                                .label("Gravatar 연결…")
                                .loading(waiting)
                                .disabled(empty)
                                .on_click(cx.listener(|this, _, _, cx| this.connect_gravatar(cx))),
                        ),
                )
        };
        let redo = Button::new("redo-gravatar").on_click(cx.listener(|this, _, _, cx| {
            this.gravatar = Step::Form(None);
            cx.notify();
        }));
        service(
            "gravatar",
            "Gravatar",
            "사진을 보관합니다.",
            &self.gravatar,
            form,
            redo,
            cx,
        )
    }

    fn cloudflare_box(&self, cx: &mut Context<Self>) -> AnyElement {
        let waiting = matches!(self.cloudflare, Step::Working);
        let empty = text(&self.api_token, cx).is_empty();
        let form = || {
            let hint = v_flex()
                .items_start()
                .child(
                    Link::new("cloudflare-tokens")
                        .href(CLOUDFLARE_TOKENS)
                        .child("Cloudflare에서 토큰 만들기"),
                )
                .child("권한: Workers 스크립트 편집, 계정 설정 읽기");
            let token = Input::new(&self.api_token)
                .id("api-token")
                .aria_label("API 토큰");
            v_flex()
                .gap_3()
                .child(v_form().child(field().label("API 토큰").child(token.disabled(waiting))))
                .child(
                    actions(hint, cx).child(
                        Button::new("connect-cloudflare")
                            .label("Cloudflare 연결")
                            .loading(waiting)
                            .disabled(empty)
                            .on_click(cx.listener(|this, _, _, cx| this.connect_cloudflare(cx))),
                    ),
                )
        };
        let redo = Button::new("redo-cloudflare").on_click(cx.listener(|this, _, _, cx| {
            this.cloudflare = Step::Form(None);
            cx.notify();
        }));
        service(
            "cloudflare",
            "Cloudflare",
            "시간마다 사진을 바꿉니다.",
            &self.cloudflare,
            form,
            redo,
            cx,
        )
    }
}

impl Render for ConnectView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let ready = matches!(
            (&self.gravatar, &self.cloudflare),
            (Step::Done(_), Step::Done(_))
        );
        let starting = matches!(self.start, Step::Working);
        let title = if self.current.is_some() {
            "연결"
        } else {
            "처음 한 번만 연결하면 됩니다"
        };
        let content = v_flex()
            .w_full()
            .max_w(rems(36.))
            .p_6()
            .gap_4()
            .child(div().text_lg().font_semibold().child(title))
            .child(self.gravatar_box(cx))
            .child(self.cloudflare_box(cx))
            .children(match &self.start {
                Step::Form(Some(text)) => Some(problem("start-problem", text, cx)),
                _ => None,
            })
            .child(
                actions("연결 정보는 이 PC와 내 Cloudflare에만 저장됩니다.", cx)
                    .when_some(self.current.clone(), |this, current| {
                        this.child(
                            Button::new("cancel")
                                .label("취소")
                                .disabled(starting)
                                .on_click(cx.listener(move |_, _, _, cx| {
                                    cx.emit(Connected(current.clone()))
                                })),
                        )
                    })
                    .child(
                        Button::new("start")
                            .primary()
                            .label("시작")
                            .loading(starting)
                            .disabled(!ready)
                            .on_click(cx.listener(|this, _, _, cx| this.start(cx))),
                    ),
            );
        div().flex_1().min_h_0().child(
            v_flex()
                .size_full()
                .items_center()
                .child(content)
                .overflow_y_scrollbar(),
        )
    }
}

/// 붙여넣을 때 딸려온 빈칸은 뺀다
fn text(input: &Entity<InputState>, cx: &App) -> String {
    input.read(cx).value().trim().to_owned()
}

/// 왼쪽에 설명, 오른쪽에 버튼을 두는 줄
fn actions(hint: impl IntoElement, cx: &App) -> gpui_kit::Div {
    h_flex().items_end().gap_2().child(
        div()
            .flex_1()
            .min_w_0()
            .text_color(cx.theme().muted_foreground)
            .child(hint),
    )
}

/// 연결할 곳 하나. 연결하기 전에는 `form`, 뒤에는 `연결됨`과 다시 연결하는 버튼을 보여준다
fn service<T>(
    id: &'static str,
    name: &'static str,
    role: &'static str,
    step: &Step<T>,
    form: impl FnOnce() -> gpui_kit::Div,
    redo: Button,
    cx: &App,
) -> AnyElement {
    let head = h_flex()
        .gap_2()
        .child(div().text_base().font_semibold().child(name))
        .child(
            div()
                .flex_1()
                .text_color(cx.theme().muted_foreground)
                .child(role),
        );
    let (head, form) = match step {
        Step::Done(_) => {
            let done = Icon::new(IconName::Check).text_color(cx.theme().success);
            let head = head
                .child(done)
                .child(status(format!("{id}-done"), "연결됨"))
                .child(redo.label("다시 연결").small().ghost());
            (head, None)
        }
        _ => (head, Some(form())),
    };
    v_flex()
        .id(id)
        .p_4()
        .gap_3()
        .border_1()
        .border_color(cx.theme().border)
        .rounded(cx.theme().radius_lg)
        .child(head)
        .children(form)
        .children(match step {
            Step::Form(Some(text)) => Some(problem(format!("{id}-problem"), text, cx)),
            _ => None,
        })
        .into_any_element()
}
