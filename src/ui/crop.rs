//! 정사각형이 아닌 사진에서 쓸 곳을 고르는 대화상자.
use std::sync::Arc;

use futures::channel::oneshot;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::dialog::{DialogAction, DialogClose, DialogFooter};
use gpui_kit::component::{ActiveTheme as _, StyledExt as _, WindowExt as _, h_flex, v_flex};
use gpui_kit::{
    App, AppContext as _, Context, DragMoveEvent, Empty, FocusHandle, Image,
    InteractiveElement as _, IntoElement, KeyDownEvent, ParentElement as _, Pixels, Point, Render,
    Role, StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, Window, black, div,
    img, prelude::FluentBuilder as _, px, white,
};

/// 사진을 그리는 가장 큰 너비와 높이 (rem)
const WIDTH: f32 = 30.;
const HEIGHT: f32 = 20.;

/// 대화상자를 열고, `올리기`를 누르면 긴 쪽에서의 위치(0~1)를 보낸다. 취소하면 보낼 쪽이 사라진다.
/// `size`는 사진의 가로와 세로, `place`는 여러 장일 때 `3장 중 1번째` 같은 글이다.
pub fn choose(
    image: Arc<Image>,
    size: (u32, u32),
    place: Option<String>,
    window: &mut Window,
    cx: &mut App,
) -> oneshot::Receiver<f32> {
    let (chosen, position) = oneshot::channel();
    let view = cx.new(|cx| CropView {
        image,
        size: (size.0 as f32, size.1 as f32),
        position: 0.5,
        grabbed: px(0.),
        focus: cx.focus_handle(),
        chosen: Some(chosen),
    });
    let focus = view.read(cx).focus.clone();
    window.open_dialog(cx, move |dialog, window, cx| {
        let (confirmed, closed) = (view.clone(), view.clone());
        let title = h_flex().justify_between().child("사진 자르기").child(
            div()
                .text_sm()
                .font_normal()
                .text_color(cx.theme().muted_foreground)
                .children(place.clone()),
        );
        dialog
            .w(window.rem_size() * WIDTH + px(34.)) // 대화상자의 여백과 테두리를 더한다
            .close_button(false)
            .overlay_closable(false)
            .title(title)
            .child(view.clone())
            .footer(
                // 두 부품은 받은 칸을 꽉 채우므로 글자만큼의 칸을 준다
                DialogFooter::new()
                    .child(div().child(DialogClose::new().trigger(|button| button.label("취소"))))
                    .child(div().child(
                        DialogAction::new().child(Button::new("upload").primary().label("올리기")),
                    )),
            )
            .on_ok(move |_, _, cx| {
                confirmed.update(cx, |this, _| {
                    if let Some(chosen) = this.chosen.take() {
                        chosen.send(this.position).ok(); // 기다리던 화면이 닫혔으면 할 일이 없다
                    }
                });
                true
            })
            .on_close(move |_, _, cx| closed.update(cx, |this, _| this.chosen = None))
    });
    focus.focus(window, cx);
    position
}

struct CropView {
    image: Arc<Image>,
    size: (f32, f32),
    position: f32,
    /// 끌기 시작한 곳과 네모 사이의 거리
    grabbed: Pixels,
    focus: FocusHandle,
    chosen: Option<oneshot::Sender<f32>>,
}

/// 끌고 있다는 표시. 따라다니는 그림은 없다
struct Grip;

impl Render for Grip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        Empty
    }
}

impl CropView {
    fn on_key(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
        self.position = match event.keystroke.key.as_str() {
            "left" | "up" => (self.position - 0.05).max(0.),
            "right" | "down" => (self.position + 0.05).min(1.),
            "home" => 0.,
            "end" => 1.,
            _ => return,
        };
        cx.stop_propagation();
        cx.notify();
    }
}

impl Render for CropView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // 사진을 대화상자 안에 들어갈 크기로 줄인다
        let rem = window.rem_size();
        let scale = (rem * WIDTH / px(self.size.0)).min(rem * HEIGHT / px(self.size.1));
        let (width, height) = (px(self.size.0 * scale), px(self.size.1 * scale));
        let side = width.min(height);
        let wide = width > height;
        let room = width.max(height) - side;
        let start = room * self.position;
        let along = move |point: Point<Pixels>| if wide { point.x } else { point.y };

        // 사진 위에 그리는 것이라 테마와 상관없이 검은색과 흰색을 쓴다
        let shade = |from: Pixels, length: Pixels| {
            let shade = div().absolute().bg(black().opacity(0.6));
            if wide {
                shade.top_0().left(from).w(length).h_full()
            } else {
                shade.left_0().top(from).h(length).w_full()
            }
        };
        let square = div()
            .absolute()
            .size(side)
            .map(|this| {
                if wide {
                    this.top_0().left(start)
                } else {
                    this.left_0().top(start)
                }
            })
            .border_2()
            .border_color(if self.focus.is_focused(window) {
                cx.theme().list_active_border
            } else {
                white()
            })
            .child(
                div()
                    .size_full()
                    .rounded_full()
                    .border_2()
                    .border_dashed()
                    .border_color(white()),
            );
        let view = cx.entity();
        let photo = div()
            .id("crop-area")
            .role(Role::Slider)
            .aria_label("자를 위치")
            .aria_value(format!("{:.0}%", self.position * 100.))
            .test_support()
            .track_focus(&self.focus)
            .relative()
            .w(width)
            .h(height)
            .overflow_hidden()
            .rounded(cx.theme().radius)
            .cursor_grab()
            .child(img(self.image.clone()).size_full())
            .child(shade(px(0.), start))
            .child(shade(start + side, room - start))
            .child(square)
            .on_key_down(cx.listener(|this, event, _, cx| this.on_key(event, cx)))
            .on_drag(Grip, move |_, at, _, cx| {
                view.update(cx, |this, _| {
                    this.grabbed = along(at) - room * this.position
                });
                cx.new(|_| Grip)
            })
            .on_drag_move(
                cx.listener(move |this, event: &DragMoveEvent<Grip>, _, cx| {
                    let at = along(event.event.position - event.bounds.origin);
                    this.position = ((at - this.grabbed) / room).clamp(0., 1.);
                    cx.notify();
                }),
            );
        v_flex()
            .gap_3()
            .child(h_flex().justify_center().child(photo))
            .child(
                div()
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child(
                        "끌거나 화살표 키로 위치를 맞추세요.\nGitHub에는 동그라미 안쪽만 보입니다.",
                    ),
            )
    }
}
