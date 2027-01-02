//! 메인 화면. 왼쪽은 지금 사진과 다음 교체, 오른쪽은 올려둔 사진이다.
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use chrono::Local;
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariant, ButtonVariants as _};
use gpui_kit::component::empty::{Empty, EmptyContent, EmptyHeader, EmptyMedia, EmptyTitle};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::slider::{Slider, SliderEvent, SliderState};
use gpui_kit::component::spinner::Spinner;
use gpui_kit::component::status_bar::StatusBar;
use gpui_kit::component::tag::Tag;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon, Sizable as _, StyledExt as _, WindowExt as _, h_flex,
    v_flex,
};
use gpui_kit::{
    AnyElement, AppContext as _, AsyncWindowContext, Context, Entity, EventEmitter, ExternalPaths,
    Image, InteractiveElement as _, IntoElement, ObjectFit, ParentElement as _, PathPromptOptions,
    Render, SharedString, Styled as _, StyledImage as _, Subscription, Task, TestSupportExt as _,
    WeakEntity, Window, div, img, prelude::FluentBuilder as _, rems,
};

use super::{crop, drawable, problem, status};
use crate::api::Api;
use crate::gravatar::Photo;
use crate::photo;
use crate::schedule::{Schedule, every_at, every_text, local, remaining_text, step_of, time_text};
use crate::settings::Settings;

const MINUTE: i64 = 60_000;
/// 창을 열어둔 동안 사진과 마지막 교체 시각을 다시 확인하는 간격
const REFRESH: i64 = 5 * MINUTE;

/// 연결 화면을 연다
pub struct Reconnect(pub Settings);

pub struct MainView {
    api: Arc<Api>,
    settings: Settings,
    /// 아직 못 받았으면 `None`
    photos: Option<Vec<Photo>>,
    /// 사진 목록을 받지 못한 이유. 다시 받으면 지운다
    refresh_problem: Option<SharedString>,
    /// 사진 번호와 그림
    pictures: HashMap<String, Arc<Image>>,
    picked: Option<String>,
    /// 프로필 사진이 마지막으로 바뀐 시각과, 그것을 확인한 시각
    changed: Option<i64>,
    checked: i64,
    refresh_at: i64,
    interval: Entity<SliderState>,
    /// 슬라이더를 누르고 있다. 놓아야 고른 것이다
    choosing: bool,
    applying: bool,
    interval_problem: Option<SharedString>,
    /// 사진을 올리거나 바꾸거나 지우는 중이면 그 설명
    busy: Option<SharedString>,
    /// 그 일이 실패한 이유. 다음 일을 하거나 닫으면 지운다
    photos_problem: Option<SharedString>,
    /// 사진을 바꾼 횟수. 그사이 받아온 옛 목록을 버리는 데 쓴다
    edits: usize,
    _events: Subscription,
    _clock: Task<()>,
}

impl EventEmitter<Reconnect> for MainView {}

fn now() -> i64 {
    Local::now().timestamp_millis()
}

impl MainView {
    pub fn new(
        api: Arc<Api>,
        settings: Settings,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let step = step_of(settings.schedule.every);
        let interval = cx.new(|_| {
            SliderState::new()
                .min(0.)
                .max(24.)
                .step(1.)
                .default_value(step)
        });
        let events = cx.subscribe_in(&interval, window, |this, _, event, window, cx| {
            this.choosing = matches!(event, SliderEvent::Change(_));
            if !this.choosing {
                this.apply_interval(window, cx);
            }
            cx.notify();
        });
        let clock = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_secs(30))
                    .await;
                let ticked = this.update(cx, |this, cx| {
                    if now() >= this.refresh_at {
                        this.refresh(cx);
                    }
                    cx.notify(); // 남은 시간을 새로 그린다
                });
                if ticked.is_err() {
                    return; // 화면이 닫혔다
                }
            }
        });
        let mut this = Self {
            api,
            settings,
            photos: None,
            refresh_problem: None,
            pictures: HashMap::new(),
            picked: None,
            changed: None,
            checked: 0,
            refresh_at: 0,
            interval,
            choosing: false,
            applying: false,
            interval_problem: None,
            busy: None,
            photos_problem: None,
            edits: 0,
            _events: events,
            _clock: clock,
        };
        this.refresh(cx);
        this
    }

    fn list(&self) -> &[Photo] {
        self.photos.as_deref().unwrap_or_default()
    }

    /// 사진 목록과 마지막 교체 시각을 다시 받는다
    fn refresh(&mut self, cx: &mut Context<Self>) {
        let soon = self.settings.schedule.next(now()) + MINUTE; // 다음 교체 직후에도 확인한다
        self.refresh_at = soon.min(now() + REFRESH);
        let (api, settings, edits) = (self.api.clone(), self.settings.clone(), self.edits);
        let work = cx.background_spawn(async move {
            Ok::<_, String>((api.photos(&settings)?, api.last_changed(&settings)?))
        });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            this.update(cx, |this, cx| {
                if this.edits != edits {
                    return;
                }
                this.refresh_problem = None;
                match result {
                    Ok((photos, changed)) => {
                        this.photos = Some(photos);
                        this.changed = this.changed.max(changed); // 응답이 5분쯤 늦게 바뀐다
                        this.checked = now();
                        this.load_pictures(cx);
                    }
                    Err(problem) => {
                        this.refresh_problem = Some(problem.into());
                        this.refresh_at = now() + MINUTE;
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// 아직 없는 그림을 받는다. 못 받은 그림은 빈칸으로 두고 다음에 확인할 때 다시 받는다
    fn load_pictures(&mut self, cx: &mut Context<Self>) {
        let missing = self
            .list()
            .iter()
            .filter(|photo| !self.pictures.contains_key(&photo.image_id));
        for Photo {
            image_id,
            image_url,
            ..
        } in missing.cloned().collect::<Vec<_>>()
        {
            let api = self.api.clone();
            let work =
                cx.background_spawn(async move { api.picture(&image_url).ok().and_then(drawable) });
            cx.spawn(async move |this, cx| {
                if let Some(image) = work.await {
                    this.update(cx, |this, cx| {
                        this.pictures.insert(image_id, image);
                        cx.notify();
                    })
                    .ok();
                }
            })
            .detach();
        }
    }

    /// 사진 일은 한 번에 하나씩 한다. 실패하면 이유를 사진 위에 보여준다
    fn run(
        &mut self,
        label: &'static str,
        work: impl FnOnce(&Api, &Settings) -> Result<(), String> + Send + 'static,
        done: impl FnOnce(&mut Self) + 'static,
        cx: &mut Context<Self>,
    ) {
        self.busy = Some(label.into());
        self.photos_problem = None;
        cx.notify();
        let (api, settings) = (self.api.clone(), self.settings.clone());
        let work = cx.background_spawn(async move { work(&api, &settings) });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            this.update(cx, |this, cx| {
                this.busy = None;
                this.edits += 1;
                match result {
                    Ok(()) => done(this),
                    Err(problem) => {
                        this.photos_problem = Some(problem.into());
                        this.refresh(cx); // 다른 곳에서 바뀌어 실패했을 수 있다
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn change_to(&mut self, id: String, cx: &mut Context<Self>) {
        let chosen = id.clone();
        let done = move |this: &mut Self| {
            for photo in this.photos.iter_mut().flatten() {
                photo.selected = photo.image_id == id;
            }
            this.changed = Some(now());
            this.picked = None;
        };
        self.run(
            "바꾸는 중…",
            move |api, settings| api.select(settings, &chosen),
            done,
            cx,
        );
    }

    /// 지금 사진이 아닌 것 가운데 하나로 바꾼다. 정해둔 시각은 그대로다
    fn change_now(&mut self, cx: &mut Context<Self>) {
        let others: Vec<_> = self.list().iter().filter(|photo| !photo.selected).collect();
        let random = getrandom::u32().unwrap_or_default() as usize;
        if let Some(photo) = others.get(random % others.len().max(1)) {
            self.change_to(photo.image_id.clone(), cx);
        }
    }

    fn confirm_delete(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        let view = cx.entity();
        let picture = self.pictures.get(&id).cloned();
        window.open_alert_dialog(cx, move |alert, _, cx| {
            let (view, id) = (view.clone(), id.clone());
            alert
                .when_some(picture.clone(), |alert, picture| {
                    alert.icon(img(picture).size_16().rounded(cx.theme().radius))
                })
                .title("고른 사진을 삭제할까요?")
                .description("Gravatar에서도 지워지고 되돌릴 수 없습니다.")
                .confirm()
                .ok_text("삭제")
                .ok_variant(ButtonVariant::Danger)
                .cancel_text("취소")
                .on_ok(move |_, _, cx| {
                    view.update(cx, |this, cx| this.delete(id.clone(), cx));
                    true
                })
        });
    }

    fn delete(&mut self, id: String, cx: &mut Context<Self>) {
        let target = id.clone();
        let done = move |this: &mut Self| {
            if let Some(photos) = &mut this.photos {
                photos.retain(|photo| photo.image_id != id);
            }
            this.picked = None;
        };
        self.run(
            "삭제하는 중…",
            move |api, settings| {
                // 그사이 Worker가 이 사진으로 바꿨을 수 있다. 쓰는 사진을 지우면 프로필이 빈다
                let photos = api.photos(settings)?;
                if photos
                    .iter()
                    .any(|photo| photo.selected && photo.image_id == target)
                {
                    return Err("방금 이 사진으로 바뀌어서 삭제하지 않았습니다.".into());
                }
                api.delete(settings, &target)
            },
            done,
            cx,
        );
    }

    fn choose_files(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: None,
        });
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(paths))) = paths.await {
                this.update_in(cx, |this, window, cx| this.add(paths, window, cx))
                    .ok();
            }
        })
        .detach();
    }

    /// 한 장씩 자르고 올린다. 실패한 사진은 건너뛰고 이유를 모아 보여준다
    fn add(&mut self, paths: Vec<PathBuf>, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy.is_some() || self.photos.is_none() {
            return;
        }
        self.busy = Some("사진을 올리는 중…".into());
        self.photos_problem = None;
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            let total = paths.len();
            let mut problems = Vec::new();
            for (index, path) in paths.into_iter().enumerate() {
                let place = (total > 1).then(|| format!("{total}장 중 {}번째", index + 1));
                if let Some(place) = &place {
                    let busy = format!("{place} 사진을 올리는 중…").into();
                    this.update(cx, |this, cx| {
                        this.busy = Some(busy);
                        cx.notify();
                    })
                    .ok();
                }
                let name = path
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned();
                match Self::add_one(&this, path, place, cx).await {
                    Ok(true) => {}
                    Ok(false) => break,
                    Err(problem) => problems.push(format!("{name}: {problem}")),
                }
            }
            this.update(cx, |this, cx| {
                this.busy = None;
                this.photos_problem = (!problems.is_empty()).then(|| problems.join("\n").into());
                cx.notify();
            })
            .ok(); // 창을 닫았으면 알릴 곳이 없다
        })
        .detach();
    }

    /// 자르기를 취소하면 `false`
    async fn add_one(
        this: &WeakEntity<Self>,
        path: PathBuf,
        place: Option<String>,
        cx: &mut AsyncWindowContext,
    ) -> Result<bool, String> {
        let closed = |_| "창이 닫혔습니다.".to_owned();
        let (image, preview) = cx
            .background_spawn(async move {
                let image = photo::open(&path)?;
                // 아주 긴 사진은 그대로 그릴 수 없다
                let preview = drawable(photo::encode(&image.thumbnail(1024, 1024))?.0);
                Ok::<_, String>((image, preview.ok_or("미리 볼 그림을 만들지 못했습니다.")?))
            })
            .await?;
        let (width, height) = (image.width(), image.height());
        let mut position = 0.;
        if width != height {
            let chosen = this
                .update_in(cx, |_, window, cx| {
                    crop::choose(preview, (width, height), place, window, cx)
                })
                .map_err(closed)?;
            match chosen.await {
                Ok(chosen) => position = chosen,
                Err(_) => return Ok(false),
            }
        }
        let (api, settings) = this
            .update(cx, |this, _| (this.api.clone(), this.settings.clone()))
            .map_err(closed)?;
        let (added, picture) = cx
            .background_spawn(async move {
                let (file, mime) = photo::encode(&photo::crop(&image, position))?;
                let added = api.upload(&settings, &file, mime)?;
                Ok::<_, String>((added, drawable(file)))
            })
            .await?;
        this.update(cx, |this, cx| {
            this.edits += 1;
            this.pictures
                .extend(picture.map(|picture| (added.image_id.clone(), picture)));
            if let Some(photos) = &mut this.photos
                && photos.iter().all(|photo| photo.image_id != added.image_id)
            {
                photos.push(added);
            }
            cx.notify();
        })
        .map_err(closed)?;
        Ok(true)
    }

    fn chosen_every(&self, cx: &Context<Self>) -> i64 {
        every_at(self.interval.read(cx).value().end())
    }

    /// 슬라이더에서 고른 주기를 적용한다. 적용하는 사이에 또 바꾸면 끝난 뒤 마지막 것을 적용한다
    fn apply_interval(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let every = self.chosen_every(cx);
        if !self.applying && every != self.settings.schedule.every {
            self.apply(every, window, cx);
        }
    }

    fn apply(&mut self, every: i64, window: &mut Window, cx: &mut Context<Self>) {
        self.applying = true;
        self.interval_problem = None;
        cx.notify();
        let mut settings = self.settings.clone();
        settings.schedule = Schedule::new(every, Local::now());
        let applied = settings.apply(&self.api, cx);
        cx.spawn_in(window, async move |this, cx| {
            let result = applied.await;
            this.update_in(cx, |this, window, cx| {
                this.applying = false;
                let failure = result.err();
                if failure.as_ref().is_none_or(|failure| failure.deployed) {
                    this.settings = settings; // 끝까지 못 했어도 Worker는 이 주기로 돈다
                    this.settings.unfinished = failure.is_some();
                }
                if this.choosing {
                    // 슬라이더는 그대로 둔다. 놓으면 그때 고른 것을 적용한다
                    this.interval_problem = failure.map(|failure| failure.problem.into());
                } else if this.chosen_every(cx) != every {
                    this.apply_interval(window, cx); // 앞의 것이 실패했어도 그사이 고른 것을 적용한다
                } else if let Some(failure) = failure {
                    this.interval_problem = Some(failure.problem.into());
                    let step = step_of(this.settings.schedule.every);
                    this.interval
                        .update(cx, |interval, cx| interval.set_value(step, window, cx));
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// 바꿀 사진이 모자란다
    fn too_few(&self) -> bool {
        self.photos.as_ref().is_some_and(|photos| photos.len() < 2)
    }

    fn now_panel(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let muted = cx.theme().muted_foreground;
        let current = self.list().iter().find(|photo| photo.selected);
        let picture = current.and_then(|photo| self.pictures.get(&photo.image_id));
        let avatar = div()
            .size_48()
            .rounded_full()
            .border_1()
            .border_color(cx.theme().border)
            .bg(cx.theme().muted)
            .children(picture.map(|picture| img(picture.clone()).size_full().rounded_full()));

        let few = self.too_few();
        let next = self.settings.schedule.next(now());
        let left = remaining_text(next - now());
        let countdown = v_flex()
            .items_center()
            .gap_0p5()
            .text_color(muted)
            .map(|this| {
                if few {
                    return this.child(status("next-change", "두 장부터 바뀝니다."));
                }
                let left = status("next-change", left).text_xl().font_semibold();
                this.child("다음 교체")
                    .child(left.text_color(cx.theme().foreground))
                    .child(time_text(local(next), Local::now()))
            });
        let change_now = Button::new("change-now")
            .label("지금 바꾸기")
            .disabled(few || self.busy.is_some() || self.list().is_empty())
            .on_click(cx.listener(|this, _, _, cx| this.change_now(cx)));

        let every = self.chosen_every(cx);
        // 30분이면 아래에 더 자세한 안내가 있다
        let late = every > 1
            && self
                .changed
                .is_some_and(|changed| now() - changed < 60 * MINUTE);
        let change = v_flex()
            .items_center()
            .gap_2()
            .child(change_now)
            .when(late, |this| {
                let note = status("github-note", "GitHub에는 최대 1시간쯤 늦게 보입니다.");
                this.child(note.text_xs().text_color(muted))
            });
        let interval = v_flex()
            .gap_1p5()
            .child(
                h_flex()
                    .justify_between()
                    .child("바꾸는 주기")
                    .child(status("interval-text", every_text(every)).font_semibold()),
            )
            .child(
                div()
                    .id("interval")
                    .test_support()
                    .child(Slider::new(&self.interval).accessibility_label("바꾸는 주기")),
            )
            .child(
                h_flex()
                    .justify_between()
                    .text_xs()
                    .text_color(muted)
                    .child("30분")
                    .child("24시간"),
            )
            .when(every == 1, |this| {
                let note = "GitHub가 사진을 1시간쯤 저장해 두어\n일부는 안 보일 수 있습니다.";
                this.child(status("short-note", note).text_xs().text_color(muted))
            })
            .when_some(self.interval_problem.as_ref(), |this, text| {
                this.child(problem("interval-problem", text, cx))
            });

        let profile = v_flex()
            .items_center()
            .gap_4()
            .child(avatar)
            .child(countdown)
            .child(change);
        let content = v_flex().p_6().gap_6().child(profile).child(interval);
        div()
            .w_72()
            .flex_none()
            .bg(cx.theme().sidebar)
            .border_r_1()
            .border_color(cx.theme().sidebar_border)
            .child(div().size_full().child(content).overflow_y_scrollbar())
    }

    fn photos_panel(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let count = self.list().len();
        let picked = self
            .list()
            .iter()
            .find(|photo| !photo.selected && self.picked.as_ref() == Some(&photo.image_id));
        let note = match &self.busy {
            Some(busy) => busy.clone(),
            None if count > 1 && picked.is_none() => "무작위로 바뀝니다.".into(),
            None => "".into(),
        };
        let header = h_flex()
            .h(rems(3.5))
            .flex_none()
            .px_5()
            .gap_2()
            .when(count > 0, |this| {
                this.child(
                    status("photo-count", format!("사진 {count}장"))
                        .text_base()
                        .font_semibold(),
                )
            })
            .child(
                status("photos-note", note)
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_color(cx.theme().muted_foreground),
            )
            .when_some(picked, |this, photo| {
                let (id, target) = (photo.image_id.clone(), photo.image_id.clone());
                this.child(
                    Button::new("use")
                        .label("이 사진으로 바꾸기")
                        .disabled(self.busy.is_some())
                        .on_click(
                            cx.listener(move |this, _, _, cx| this.change_to(id.clone(), cx)),
                        ),
                )
                .child(
                    Button::new("delete")
                        .danger()
                        .outline()
                        .label("삭제…")
                        .disabled(self.busy.is_some())
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.confirm_delete(target.clone(), window, cx);
                        })),
                )
            })
            .when(count > 0, |this| this.child(self.add_button(cx)));

        let retry = Button::new("retry")
            .small()
            .label("다시 시도")
            .on_click(cx.listener(|this, _, _, cx| {
                this.refresh_problem = None;
                this.refresh(cx);
                cx.notify();
            }));
        let close = Button::new("close-problem")
            .ghost()
            .xsmall()
            .icon(IconName::Close)
            .accessibility_label("닫기")
            .on_click(cx.listener(|this, _, _, cx| {
                this.photos_problem = None;
                cx.notify();
            }));
        let problems = [
            (self.refresh_problem.as_ref())
                .map(|text| problem("refresh-problem", text, cx).child(retry)),
            (self.photos_problem.as_ref())
                .map(|text| problem("photos-problem", text, cx).child(close)),
        ];

        v_flex()
            .id("photos")
            .flex_1()
            .min_w_0()
            .child(header)
            .children(problems.into_iter().flatten().map(|row| row.px_5().pb_3()))
            .children(match &self.photos {
                None if self.refresh_problem.is_some() => None,
                None => Some(centered(
                    h_flex()
                        .gap_2()
                        .child(Spinner::new())
                        .child("사진을 불러오는 중…"),
                )),
                Some(photos) if photos.is_empty() => Some(centered(
                    div().id("no-photos").test_support().child(
                        Empty::new()
                            .header(
                                EmptyHeader::new()
                                    .media(
                                        EmptyMedia::new()
                                            .child(Icon::new(IconName::Images).large()),
                                    )
                                    .title(
                                        EmptyTitle::new().child("사진을 끌어다 놓거나 추가하세요."),
                                    ),
                            )
                            .content(EmptyContent::new().child(self.add_button(cx))),
                    ),
                )),
                Some(photos) => Some(self.grid(photos, cx)),
            })
            .when(self.photos.is_some() && self.busy.is_none(), |this| {
                this.drag_over::<ExternalPaths>(|style, _, _, cx| style.bg(cx.theme().drop_target))
                    .on_drop(cx.listener(|this, paths: &ExternalPaths, window, cx| {
                        this.add(paths.paths().to_vec(), window, cx);
                    }))
            })
    }

    fn add_button(&self, cx: &mut Context<Self>) -> Button {
        Button::new("add")
            .label("사진 추가…")
            .disabled(self.busy.is_some())
            .on_click(cx.listener(|this, _, window, cx| this.choose_files(window, cx)))
    }

    fn grid(&self, photos: &[Photo], cx: &mut Context<Self>) -> AnyElement {
        let drop_tile = Button::new("drop-tile")
            .outline()
            .border_dashed()
            .w_full()
            .h_auto()
            .aspect_square()
            .disabled(self.busy.is_some())
            .accessibility_label("사진 추가")
            .text_color(cx.theme().muted_foreground)
            .child(
                v_flex()
                    .items_center()
                    .gap_1()
                    .child(Icon::new(IconName::Plus))
                    .child("끌어다 놓기"),
            )
            .on_click(cx.listener(|this, _, window, cx| this.choose_files(window, cx)));
        let tiles = photos
            .iter()
            .enumerate()
            .map(|(index, photo)| self.tile(index, photo, cx));
        let grid = div()
            .grid()
            .grid_cols(4)
            .gap_3()
            .px_5()
            .pt_1() // 첫 줄의 초점 테두리가 잘리지 않게
            .pb_5()
            .children(tiles.collect::<Vec<_>>())
            .child(drop_tile);
        div()
            .flex_1()
            .min_h_0()
            .child(div().size_full().child(grid).overflow_y_scrollbar())
            .into_any_element()
    }

    fn tile(&self, index: usize, photo: &Photo, cx: &mut Context<Self>) -> AnyElement {
        let id = photo.image_id.clone();
        let picked = self.picked.as_ref() == Some(&id);
        let name = format!(
            "사진 {}{}",
            index + 1,
            if photo.selected {
                ", 지금 사진"
            } else {
                ""
            }
        );
        let picture = self.pictures.get(&id).cloned();
        Button::new(SharedString::from(format!("photo-{id}")))
            .ghost()
            .toggled(picked)
            .accessibility_label(name)
            .relative()
            .w_full()
            .h_auto()
            .aspect_square()
            .p_0()
            .child(match picture {
                Some(picture) => img(picture)
                    .size_full()
                    .object_fit(ObjectFit::Cover)
                    .rounded(cx.theme().radius)
                    .into_any_element(),
                None => div()
                    .size_full()
                    .rounded(cx.theme().radius)
                    .bg(cx.theme().muted)
                    .into_any_element(),
            })
            .when(picked, |this| {
                this.child(
                    div()
                        .absolute()
                        .inset_0()
                        .rounded(cx.theme().radius)
                        .border_3()
                        .border_color(cx.theme().list_active_border),
                )
            })
            .when(photo.selected, |this| {
                this.child(
                    div()
                        .absolute()
                        .left_2()
                        .bottom_2()
                        .child(Tag::primary().small().child("지금")),
                )
            })
            .on_click(cx.listener(move |this, _, _, cx| {
                this.picked = (this.picked.as_ref() != Some(&id)).then(|| id.clone());
                cx.notify();
            }))
            .into_any_element()
    }

    fn status_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        // 확인한 시각을 기준으로 본다: 인터넷이 끊긴 동안 지나간 차례를 안 바뀌었다고 하지 않는다
        let missed =
            self.list().len() > 1 && self.settings.schedule.missed(self.checked, self.changed);
        let trouble = if self.settings.unfinished {
            Some(("unfinished", "설정을 끝까지 적용하지 못했습니다."))
        } else {
            missed.then_some(("missed", "정해둔 시각에 사진이 바뀌지 않았습니다."))
        };
        let bar = if let Some((id, text)) = trouble {
            StatusBar::new()
                .left(
                    Icon::new(IconName::TriangleAlert)
                        .xsmall()
                        .text_color(cx.theme().warning),
                )
                .left(status(id, text))
                .left(
                    Button::new("apply-again")
                        .outline()
                        .xsmall()
                        .label("다시 적용")
                        .loading(self.applying)
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.apply(this.settings.schedule.every, window, cx);
                        })),
                )
        } else {
            StatusBar::new()
                .left(
                    Icon::new(IconName::Check)
                        .xsmall()
                        .text_color(cx.theme().success),
                )
                .left(if self.too_few() {
                    "Cloudflare에서 실행 중입니다."
                } else {
                    "Cloudflare에서 실행 중입니다. PC를 꺼도 계속 바뀝니다."
                })
        };
        bar.when_some(self.changed, |bar, changed| {
            let time = time_text(local(changed), Local::now());
            bar.right(status("last-change", format!("마지막 교체 {time}")))
        })
        .right(
            Button::new("reconnect")
                .outline()
                .xsmall()
                .label("연결…")
                .disabled(self.applying || self.busy.is_some())
                .on_click(cx.listener(|this, _, _, cx| cx.emit(Reconnect(this.settings.clone())))),
        )
    }
}

fn centered(content: impl IntoElement) -> AnyElement {
    v_flex()
        .flex_1()
        .min_h_0()
        .items_center()
        .justify_center()
        .child(content)
        .into_any_element()
}

impl Render for MainView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        v_flex()
            .flex_1()
            .min_h_0()
            .child(
                h_flex()
                    .flex_1()
                    .min_h_0()
                    .items_stretch()
                    .child(self.now_panel(cx))
                    .child(self.photos_panel(cx)),
            )
            .child(self.status_bar(cx))
    }
}
