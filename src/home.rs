use super::*;
use std::sync::{Arc, LazyLock};

fn artwork(mut pixels: image::RgbaImage) -> Arc<RenderImage> {
    for pixel in pixels.pixels_mut() {
        pixel.0.swap(0, 2);
    }
    Arc::new(RenderImage::new([image::Frame::new(pixels)]))
}

// Reuse the decoded image and the GPU atlas entry on timer and hover updates.
static BANNER: LazyLock<Arc<RenderImage>> = LazyLock::new(|| {
    artwork(
        image::load_from_memory(include_bytes!("../assets/vista.png"))
            .expect("Embedded Vista artwork")
            .into_rgba8(),
    )
});
static MARK: LazyLock<Arc<RenderImage>> = LazyLock::new(|| artwork(desktop::cue(48)));

pub(super) fn toggle(label: &'static str, on: bool, keyboard: bool, cx: &App) -> Switch {
    Switch::new(label)
        .color(cx.theme().primary)
        .checked(on)
        .accessibility_label(label)
        .focus_ring(keyboard)
}

pub(super) fn divider(cx: &App) -> Div {
    div().flex_none().w_px().h_3().bg(cx.theme().border)
}

#[derive(Clone, Copy, PartialEq)]
enum Toggle {
    System,
    Microphone,
    Replay,
}

impl Still {
    pub(super) fn brand(&self, show_status: bool, cx: &App) -> Div {
        div()
            .flex()
            .flex_1()
            .min_w_0()
            .items_center()
            .gap_2()
            .h_full()
            .window_control_area(WindowControlArea::Drag)
            .child(img(MARK.clone()).size_6())
            .child(
                div()
                    .text_size(px(17.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("Still"),
            )
            .when(show_status, |el| el.child(self.status(cx)))
    }
    fn quick(&self, name: &'static str, value: String, cx: &mut Context<Self>) -> Button {
        let replay = name == "Replay length";
        let locked = (self.pending || self.state.active) && !replay;
        let t = cx.theme().clone();
        Button::new(name)
            .small()
            .ghost()
            .h_8()
            .when(!replay, |b| b.flex_1())
            .accessibility_label(format!("{} {value}", setting_title(name)))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .text_xs()
                    .text_color(if replay { t.primary } else { t.foreground })
                    .when(!replay, |v| {
                        v.child(
                            Icon::new(match name {
                                "Resolution" => I::Monitor,
                                "Frame rate" => I::Gauge,
                                _ => I::ChartNoAxesColumn,
                            })
                            .small()
                            .text_color(t.muted_foreground),
                        )
                    })
                    .child(value)
                    .when(!locked, |v| v.child(Icon::new(I::ChevronDown).xsmall())),
            )
            .disabled(locked || self.overlay())
            .on_click(cx.listener(move |this, _, window, cx| {
                this.from_home = true;
                this.open_manual(name, window, cx);
            }))
    }
    fn update_toggle(&mut self, kind: Toggle, checked: bool) {
        let mut next = self.c.clone();
        match kind {
            Toggle::System => next.system = checked,
            Toggle::Microphone => next.mic = checked,
            Toggle::Replay => {
                self.action(Action::Replay(checked));
                return;
            }
        }
        self.apply_settings(next);
    }
    fn toggle_row(&self, kind: Toggle, width: f32, keyboard: bool, cx: &mut Context<Self>) -> Div {
        let (id, icon, on) = match kind {
            Toggle::System => ("System audio", I::Volume2, self.c.system),
            Toggle::Microphone => ("Microphone", I::Mic, self.c.mic),
            Toggle::Replay => ("Instant replay", I::RotateCcw, self.state.replay),
        };
        let replay = kind == Toggle::Replay;
        let disabled = self.pending
            || self.overlay()
            || if replay {
                self.source.filter.is_empty()
            } else {
                self.state.active
            };
        let t = cx.theme().clone();
        row()
            .min_h(px(44.))
            .px_0p5()
            .when(width < 20., |v| v.flex_wrap())
            .child(
                div()
                    .flex()
                    .items_center()
                    .flex_1()
                    .min_w_0()
                    .min_h_9()
                    .gap_3()
                    .when(width >= 15., |v| {
                        v.child(
                            Icon::new(icon)
                                .small()
                                .text_color(t.foreground.opacity(0.8)),
                        )
                    })
                    .child(id)
                    .id(("toggle-label", kind as usize))
                    .when(!disabled, |v| {
                        v.cursor_pointer()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.update_toggle(kind, !on);
                                cx.notify();
                            }))
                    }),
            )
            .when(replay, |v| {
                v.child(self.quick(
                    "Replay length",
                    format!(
                        "{} second{}",
                        self.c.seconds,
                        if self.c.seconds == 1 { "" } else { "s" }
                    ),
                    cx,
                ))
            })
            .when(kind == Toggle::System && width >= 21., |v| {
                v.child(
                    Button::new("home-mixer")
                        .small()
                        .ghost()
                        .disabled(self.overlay())
                        .child(
                            div()
                                .flex()
                                .gap_1p5()
                                .items_center()
                                .text_xs()
                                .text_color(t.muted_foreground)
                                .child(Icon::new(I::SlidersHorizontal).xsmall())
                                .child("Mixer"),
                        )
                        .on_click(cx.listener(|this, _, win, cx| {
                            this.from_home = true;
                            this.page = Page::Mixer;
                            this.open_mixer(win, cx);
                            cx.notify()
                        })),
                )
            })
            .child(
                toggle(id, on, keyboard, cx)
                    .disabled(disabled)
                    .on_change(cx.listener(move |this, value: &bool, window, cx| {
                        if !window.last_input_was_keyboard() {
                            this.root_focus.focus(window, cx)
                        }
                        this.update_toggle(kind, *value);
                        cx.notify()
                    })),
            )
    }
    pub(super) fn status(&self, cx: &App) -> Div {
        let s = &self.state;
        let t = cx.theme();
        let status = if self.source.filter.is_empty() {
            "No source".into()
        } else if self.pending {
            "Starting…".into()
        } else if s.recording {
            format!(
                "{}{:02}:{:02}:{:02}",
                if s.paused { "Paused " } else { "" },
                s.elapsed / 3600,
                s.elapsed / 60 % 60,
                s.elapsed % 60
            )
        } else if s.replay {
            format!("{} s buffered", s.buffered)
        } else {
            "Ready".into()
        };
        let color = if s.recording {
            t.danger
        } else if s.replay {
            t.success
        } else {
            t.muted_foreground
        };
        div()
            .flex()
            .items_center()
            .min_w_0()
            .gap_1p5()
            .pl_1()
            .text_xs()
            .text_color(if s.recording {
                t.danger
            } else {
                t.muted_foreground
            })
            .child(div().flex_none().size_1p5().rounded_full().bg(color))
            .child(div().min_w_0().truncate().child(status))
    }

    fn source_panel(&self, width: f32, cx: &mut Context<Self>) -> Div {
        let t = cx.theme().clone();
        let locked = self.pending || self.state.active;
        let label = self.source.label.clone();
        let (kind, title) = if game::is_game(&self.source) {
            (I::Gamepad2, "Game capture")
        } else if self.source.filter.starts_with("hwnd") {
            (I::Video, "Window capture")
        } else if self.source.filter.contains("crop_left") {
            (I::Scan, "Region capture")
        } else if self.source.filter.is_empty() {
            (I::Monitor, "Capture source")
        } else {
            (I::Monitor, "Entire display")
        };
        let height = if self.c.height == 0 {
            "Native".into()
        } else {
            format!("{}p", self.c.height)
        };
        let banner = div()
            .relative()
            .h(px(111.))
            .w_full()
            .flex_none()
            .child(
                img(BANNER.clone())
                    .rounded_t(px(12.))
                    .absolute()
                    .inset_0()
                    .size_full()
                    .object_fit(ObjectFit::Cover),
            )
            .child(
                stack()
                    .relative()
                    .justify_center()
                    .h_full()
                    .px_4()
                    .gap_1p5()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1p5()
                            .text_xs()
                            .text_color(rgb(0xe0d8ff))
                            .child(Icon::new(kind).small())
                            .child(title),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .text_color(gpui_kit::white())
                            .child(
                                div()
                                    .min_w_0()
                                    .max_w(relative(0.60))
                                    .truncate()
                                    .text_size(px(22.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(label.clone()),
                            )
                            .when(!locked, |el| el.child(Icon::new(I::ChevronDown).small())),
                    ),
            );
        let banner = Button::new("source")
            .ghost()
            .p_0()
            .w_full()
            .h(px(111.))
            .tooltip(label.clone())
            .accessibility_label(format!("{title} {label}"))
            .child(banner)
            .on_click(cx.listener(|this, _, _, cx| {
                if !this.state.active && !this.pending && !this.overlay() {
                    this.page = Page::Sources;
                    cx.notify()
                }
            }));
        stack()
            .rounded(px(12.))
            .overflow_hidden()
            .bg(t.secondary)
            .child(banner)
            .child(
                row()
                    .px_1()
                    .py_1()
                    .min_h(px(43.))
                    .gap_0()
                    .when(width < 24., |v| v.flex_wrap())
                    .child(self.quick("Resolution", height, cx))
                    .when(width >= 24., |v| v.child(divider(cx)))
                    .child(self.quick("Frame rate", format!("{} fps", self.c.fps), cx))
                    .when(width >= 24., |v| v.child(divider(cx)))
                    .child(self.quick(
                        if self.c.quality.rate == encoding::RateControl::Cqp {
                            "Quality level"
                        } else {
                            "Bitrate"
                        },
                        self.c.rate_summary(),
                        cx,
                    )),
            )
    }
    fn action_label(&self, idx: usize, icon: I, label: &'static str, hint: bool) -> Div {
        let binding = self.c.shortcuts.label(idx);
        let keys = binding.replace(" + ", " ");
        div()
            .flex()
            .items_center()
            .gap_2()
            .w_full()
            .px_1()
            .text_sm()
            .font_weight(FontWeight::SEMIBOLD)
            .child(Icon::new(icon).small())
            .child(label)
            .when(hint && binding != "Unassigned" && keys.len() <= 12, |v| {
                v.child(div().flex_1()).child(
                    div()
                        .flex_none()
                        .text_size(px(10.))
                        .font_weight(FontWeight::MEDIUM)
                        .px_1()
                        .py_0p5()
                        .rounded_sm()
                        .border_1()
                        .border_color(rgba(0x88889955))
                        .child(keys),
                )
            })
    }
    pub(super) fn home(&self, width: f32, keyboard: bool, cx: &mut Context<Self>) -> Div {
        let s = &self.state;
        let dense = width < 22.;
        let hint = width >= 27.;
        stack()
            .gap_2p5()
            .child(self.source_panel(width, cx))
            .child(
                stack()
                    .child(self.toggle_row(Toggle::System, width, keyboard, cx))
                    .child(self.toggle_row(Toggle::Microphone, width, keyboard, cx))
                    .child(self.toggle_row(Toggle::Replay, width, keyboard, cx)),
            )
            .child(
                row()
                    .mt_1()
                    .gap_2p5()
                    .flex_wrap()
                    .child(
                        Button::new("record")
                            .when_else(dense, |b| b.w_full(), |b| b.flex_1())
                            .h(px(46.))
                            .rounded(px(10.))
                            .when_else(
                                s.recording,
                                |b| {
                                    b.danger().child(self.action_label(
                                        1,
                                        I::Square,
                                        "Stop & save",
                                        false,
                                    ))
                                },
                                |b| {
                                    b.primary().child(self.action_label(
                                        1,
                                        I::CircleDot,
                                        "Record",
                                        hint,
                                    ))
                                },
                            )
                            .tooltip(format!("Record / stop · {}", self.c.shortcuts.label(1)))
                            .disabled(
                                self.pending || self.source.filter.is_empty() || self.overlay(),
                            )
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.action(Action::Record);
                                cx.notify()
                            })),
                    )
                    .when(s.recording, |r| {
                        r.child(
                            Button::new("pause")
                                .size(px(46.))
                                .disabled(self.overlay())
                                .icon(if s.paused { I::Play } else { I::Pause })
                                .tooltip(format!("Pause / resume · {}", self.c.shortcuts.label(2)))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.action(Action::Pause);
                                    cx.notify()
                                })),
                        )
                    })
                    .child(
                        Button::new("clip")
                            .secondary()
                            .h(px(46.))
                            .rounded(px(10.))
                            .flex_1()
                            .child(self.action_label(0, I::Clapperboard, "Save clip", hint))
                            .tooltip(format!(
                                "Save {} s · {}",
                                self.c.seconds,
                                self.c.shortcuts.label(0)
                            ))
                            .disabled(!s.replay || s.buffered == 0 || self.overlay())
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.action(Action::Clip);
                                cx.notify()
                            })),
                    ),
            )
    }
}
