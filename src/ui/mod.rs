//! 창. 연결 화면(connect.rs)과 메인 화면(main_view.rs) 가운데 하나를 보여준다.
mod connect;
mod crop;
mod main_view;

use std::sync::Arc;

use gpui_kit::assets::{AllAssets, IconName};
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, Theme, TitleBar, h_flex, v_flex};
use gpui_kit::{
    App, AppContext as _, Bounds, Context, Div, Entity, Image, ImageFormat,
    InteractiveElement as _, IntoElement, KeyBinding, Menu, MenuItem, ParentElement as _, QuitMode,
    Render, Role, SharedString, StatefulInteractiveElement, Styled, Subscription,
    TestSupportExt as _, TitlebarOptions, Window, WindowBounds, WindowOptions, actions, div, px,
    size,
};

use crate::api::Api;
use crate::settings::Settings;
use connect::{ConnectView, Connected};
use main_view::{MainView, Reconnect};

actions!(avatar_shuffle, [Quit]);

/// 저장한 연결 정보를 읽어 창을 열고, 닫힐 때까지 돈다
pub fn run(api: Arc<Api>) {
    gpui_kit::application()
        .with_assets(AllAssets) // 기본 묶음에는 섞기 아이콘이 없다
        .run(|cx| {
            gpui_kit::init(cx);
            cx.set_quit_mode(QuitMode::LastWindowClosed);
            // Mac은 메뉴가 없으면 ⌘Q를 듣지 않는다. 메뉴는 먼저 등록한 단축키만 보여준다
            if cx.platform_info().is_mac() {
                cx.on_action(|_: &Quit, cx| cx.quit());
                cx.bind_keys([KeyBinding::new("cmd-q", Quit, None)]);
                cx.set_menus([Menu::new("avatar-shuffle")
                    .items([MenuItem::action("avatar-shuffle 종료", Quit)])]);
            }
            let saved = Settings::load(&api, cx);
            cx.spawn(async move |cx| {
                let settings = saved.await;
                cx.update(|cx| open(api, settings, cx));
            })
            .detach();
        });
}

pub fn open(api: Arc<Api>, settings: Option<Settings>, cx: &mut App) {
    let bounds = Bounds::centered(None, size(px(920.), px(640.)), cx);
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        window_min_size: Some(size(px(820.), px(600.))),
        titlebar: Some(TitlebarOptions {
            title: Some("avatar-shuffle".into()), // 작업 표시줄에 보이는 이름
            ..TitleBar::title_bar_options()
        }),
        ..TitleBar::window_options()
    };
    gpui_kit::open_window(options, cx, |window, cx| {
        Theme::sync_system_appearance(Some(window), cx);
        cx.new(|cx| AppView::new(api, settings, window, cx))
    })
    .expect("창을 열지 못했습니다");
}

pub struct AppView {
    api: Arc<Api>,
    screen: Screen,
    _events: Subscription,
}

enum Screen {
    Connect(Entity<ConnectView>),
    Main(Entity<MainView>),
}

impl AppView {
    /// `settings`가 없으면 연결 화면부터 시작한다
    pub fn new(
        api: Arc<Api>,
        settings: Option<Settings>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.observe_window_appearance(window, |_, window, cx| {
            Theme::sync_system_appearance(Some(window), cx);
        })
        .detach();
        let (screen, events) = match settings {
            Some(settings) => Self::main(&api, settings, window, cx),
            None => Self::connect(&api, None, window, cx),
        };
        Self {
            api,
            screen,
            _events: events,
        }
    }

    fn connect(
        api: &Arc<Api>,
        current: Option<Settings>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> (Screen, Subscription) {
        let view = cx.new(|cx| ConnectView::new(api.clone(), current, window, cx));
        let events = cx.subscribe_in(&view, window, |this, _, event: &Connected, window, cx| {
            (this.screen, this._events) = Self::main(&this.api, event.0.clone(), window, cx);
            cx.notify();
        });
        (Screen::Connect(view), events)
    }

    fn main(
        api: &Arc<Api>,
        settings: Settings,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> (Screen, Subscription) {
        let view = cx.new(|cx| MainView::new(api.clone(), settings, window, cx));
        let events = cx.subscribe_in(&view, window, |this, _, event: &Reconnect, window, cx| {
            let current = Some(event.0.clone());
            (this.screen, this._events) = Self::connect(&this.api, current, window, cx);
            cx.notify();
        });
        (Screen::Main(view), events)
    }
}

impl Render for AppView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let title = h_flex()
            .gap_2()
            .text_xs()
            .child(Icon::new(IconName::Shuffle).xsmall())
            .child("avatar-shuffle");
        v_flex()
            .size_full()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .text_sm()
            .child(TitleBar::new().child(title))
            .child(match &self.screen {
                Screen::Connect(view) => view.clone().into_any_element(),
                Screen::Main(view) => view.clone().into_any_element(),
            })
    }
}

/// 내려받았거나 만든 그림 파일을 화면에 그릴 수 있게
fn drawable(file: Vec<u8>) -> Option<Arc<Image>> {
    let mime = image::guess_format(&file).ok()?.to_mime_type();
    let format = ImageFormat::from_mime_type(mime)?;
    Some(Arc::new(Image::from_bytes(format, file)))
}

/// 화면 낭독기도 읽을 수 있는 글
fn status(
    id: impl Into<SharedString>,
    text: impl Into<SharedString>,
) -> impl IntoElement + StatefulInteractiveElement + Styled {
    let text = text.into();
    div()
        .id(id.into())
        .role(Role::Status)
        .test_support()
        .aria_label(text.clone())
        .child(text)
}

/// 실패한 이유. 색만으로 알리지 않게 아이콘을 함께 둔다
fn problem(id: impl Into<SharedString>, text: &SharedString, cx: &App) -> Div {
    h_flex()
        .items_start()
        .gap_2()
        .child(
            Icon::new(IconName::CircleX)
                .flex_none()
                .mt_1()
                .text_color(cx.theme().danger),
        )
        .child(
            status(id, text.clone())
                .role(Role::Alert)
                .flex_1()
                .min_w_0(),
        )
}
