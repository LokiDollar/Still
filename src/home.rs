use super::*;

fn symbol(icon: I, cx: &App) -> Icon {
    Icon::new(icon)
        .small()
        .text_color(cx.theme().muted_foreground)
}
#[derive(Clone, Copy, PartialEq)]
enum Toggle {
    System,
    Microphone,
    Replay,
}
impl Still {
    fn quick(&self, name: &'static str, value: String, cx: &mut Context<Self>) -> Button {
        Button::new(name)
            .small()
            .text()
            .min_h_6()
            .disabled(self.pending || self.state.active)
            .accessibility_label(format!("{name} {value}"))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .text_xs()
                    .px_1()
                    .text_color(cx.theme().muted_foreground)
                    .child(value)
                    .child(Icon::new(I::ChevronDown).xsmall()),
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                this.from_home = true;
                this.page = Page::Options(name);
                cx.notify()
            }))
    }

    fn update_toggle(&mut self, kind: Toggle, checked: bool) {
        match kind {
            Toggle::System => self.c.system = checked,
            Toggle::Microphone => self.c.mic = checked,
            Toggle::Replay => {
                self.action(Action::Replay(checked));
                return;
            }
        }
        if self.c.save().is_err() {
            self.note("Cannot save preferences", true);
        }
    }
    fn toggle_row(&self, kind: Toggle, width: f32, cx: &mut Context<Self>) -> Div {
        let (id, icon, on) = match kind {
            Toggle::System => ("System audio", I::Volume2, self.c.system),
            Toggle::Microphone => ("Microphone", I::Mic, self.c.mic),
            Toggle::Replay => ("Instant replay", I::RotateCcw, self.state.replay),
        };
        let replay = kind == Toggle::Replay;
        let stacked = width < 16.;
        let icons = width >= 13.;
        let disabled = self.pending
            || if replay {
                self.source.filter.is_empty()
            } else {
                self.state.active
            };
        row()
            .min_h_10()
            .rounded_md()
            .gap_1()
            .when(stacked && replay, |v| v.flex_wrap())
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .min_h_10()
                    .items_center()
                    .gap_3()
                    .pl_2()
                    .when(icons, |v| v.child(symbol(icon, cx)))
                    .child(div().min_w_0().flex_1().child(id))
                    .id(("toggle-label", kind as usize))
                    .when(!disabled, |v| {
                        v.cursor_pointer()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.update_toggle(kind, !on);
                                cx.notify();
                            }))
                    }),
            )
            .when(replay && !stacked, |v| {
                v.child(self.quick("Replay length", format!("{} s", self.c.seconds), cx))
            })
            .child(
                div().flex().items_center().pr_2().pl_1().child(
                    Switch::new(id)
                        .checked(on)
                        .accessibility_label(id)
                        .disabled(disabled)
                        .on_change(cx.listener(move |this, value: &bool, window, cx| {
                            if !window.last_input_was_keyboard() {
                                this.root_focus.focus(window, cx);
                            }
                            this.update_toggle(kind, *value);
                            cx.notify()
                        })),
                ),
            )
            .when(replay && stacked, |v| {
                v.child(div().w_full().flex().justify_end().pb_1().child(self.quick(
                    "Replay length",
                    format!("{} s", self.c.seconds),
                    cx,
                )))
            })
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
                "{}  {:02}:{:02}:{:02}",
                if s.paused { "Paused" } else { "Recording" },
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
            .gap_1p5()
            .rounded_full()
            .px_2()
            .py_0p5()
            .bg(color.opacity(0.11))
            .text_xs()
            .text_color(if s.recording || s.replay {
                color
            } else {
                t.muted_foreground
            })
            .child(div().size_1p5().rounded_full().bg(color))
            .child(status)
    }
    pub(super) fn home(&self, width: f32, cx: &mut Context<Self>) -> Div {
        let s = &self.state;
        let t = cx.theme().clone();
        let compact = width < 24.;
        let dense = width < 19.;
        let busy = self.pending || s.active;
        let label = self.source.label.clone();
        let kind = if self.source.filter.starts_with("hwnd") {
            I::Video
        } else if self.source.filter.contains("crop_left") {
            I::Scan
        } else {
            I::Monitor
        };
        let height = if self.c.height == 0 {
            "Native".to_owned()
        } else {
            format!("{}p", self.c.height)
        };
        let source = Button::new("source")
            .secondary()
            .w_full()
            .h_11()
            .disabled(busy)
            .tooltip(label.clone())
            .accessibility_label(label.clone())
            .child(
                row()
                    .w_full()
                    .min_w_0()
                    .child(Icon::new(kind).text_color(t.primary))
                    .child(div().flex_1().min_w_0().truncate().child(label))
                    .child(symbol(I::ChevronsUpDown, cx)),
            )
            .on_click(cx.listener(|this, _, _, cx| {
                this.refresh_sources();
                this.page = Page::Sources;
                cx.notify()
            }));
        stack()
            .gap_3()
            .child(
                stack()
                    .border_1()
                    .border_color(t.border)
                    .rounded_lg()
                    .overflow_hidden()
                    .child(source)
                    .child(
                        row()
                            .px_1()
                            .py_1()
                            .gap_0()
                            .flex_wrap()
                            .child(self.quick("Resolution", height, cx))
                            .child(self.quick("Frame rate", format!("{} fps", self.c.fps), cx))
                            .child(self.quick("Bitrate", format!("{} Mbps", self.c.mbps), cx)),
                    ),
            )
            .child(
                stack()
                    .gap_0p5()
                    .child(self.toggle_row(Toggle::System, width, cx))
                    .child(self.toggle_row(Toggle::Microphone, width, cx))
                    .child(self.toggle_row(Toggle::Replay, width, cx)),
            )
            .child(
                row()
                    .flex_wrap()
                    .child(
                        Button::new("record")
                            .when_else(dense, |b| b.w_full(), |b| b.flex_1())
                            .h_10()
                            .when_else(
                                s.recording,
                                |b| b.danger().icon(I::Square).label("Stop & save"),
                                |b| b.primary().icon(I::CircleDot).label("Record"),
                            )
                            .tooltip("Alt + F9")
                            .disabled(self.pending || self.source.filter.is_empty())
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.action(Action::Record);
                                cx.notify()
                            })),
                    )
                    .when(s.recording, |r| {
                        r.child(
                            Button::new("pause")
                                .h_10()
                                .when(dense, |b| {
                                    b.w_full().label(if s.paused { "Resume" } else { "Pause" })
                                })
                                .icon(if s.paused { I::Play } else { I::Pause })
                                .tooltip("Pause or resume · Alt + F11")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.action(Action::Pause);
                                    cx.notify()
                                })),
                        )
                    })
                    .child(
                        Button::new("clip")
                            .secondary()
                            .h_10()
                            .when_else(
                                dense || (s.recording && compact),
                                |b| b.w_full(),
                                |b| b.flex_1(),
                            )
                            .icon(I::RotateCcw)
                            .label("Save clip")
                            .tooltip(format!(
                                "Save {} s  ·  Alt + F8 for 15 s  ·  Alt + F10 for 30 s",
                                self.c.seconds
                            ))
                            .disabled(!s.replay || s.buffered == 0)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.action(Action::Clip(this.c.seconds));
                                cx.notify()
                            })),
                    ),
            )
    }
}
