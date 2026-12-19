use super::*;
use gpui_kit::component::input::{Escape, Input, InputEvent, InputState};

struct NumericSetting {
    field: fn(&mut Config) -> &mut u32,
    max: u32,
    even: bool,
    hint: &'static str,
}

fn setting(name: &str) -> NumericSetting {
    match name {
        "Quality level" => NumericSetting {
            field: |c| &mut c.quality.qp,
            max: 51,
            even: false,
            hint: "Enter 1 to 51. Lower values keep more detail and use more space.",
        },
        "Peak bitrate" => NumericSetting {
            field: |c| &mut c.quality.peak_mbps,
            max: 100,
            even: false,
            hint: "Enter the target bitrate or higher, up to 100 Mbps.",
        },
        "Bitrate" | "Target bitrate" => NumericSetting {
            field: |c| &mut c.mbps,
            max: 100,
            even: false,
            hint: "Enter 1 to 100 Mbps.",
        },
        "Frame rate" => NumericSetting {
            field: |c| &mut c.fps,
            max: 120,
            even: false,
            hint: "Enter 1 to 120 frames per second.",
        },
        "Replay length" => NumericSetting {
            field: |c| &mut c.seconds,
            max: 300,
            even: false,
            hint: "Enter 1 to 300 seconds.",
        },
        "Resolution" => NumericSetting {
            field: |c| &mut c.height,
            max: 4320,
            even: true,
            hint: "Maximum height must be even, from 2 to 4320 pixels.",
        },
        _ => unreachable!("unsupported manual setting"),
    }
}

impl NumericSetting {
    fn parse(&self, text: &str) -> Option<u32> {
        let text = text.trim();
        if !text.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        let n = text.parse::<u32>().ok()?;
        (n > 0 && n <= self.max && (!self.even || n.is_multiple_of(2))).then_some(n)
    }
}

impl Still {
    fn numeric_value(&self, name: &str) -> u32 {
        match name {
            "Resolution" => self.c.height,
            "Frame rate" => self.c.fps,
            "Bitrate" | "Target bitrate" => self.c.mbps,
            "Quality level" => self.c.quality.qp,
            "Peak bitrate" => self.c.peak_mbps(),
            "Replay length" => self.c.seconds,
            _ => unreachable!(),
        }
    }

    pub(super) fn overlay(&self) -> bool {
        self.page == Page::Sources || self.from_home && matches!(self.page, Page::Manual(_))
    }

    pub(super) fn dismiss_popup(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.editor = None;
        self.page = Page::Home;
        self.root_focus.focus(window, cx);
        cx.notify();
    }

    pub(super) fn popup(&self, cx: &mut Context<Self>) -> Div {
        let (title, body) = match self.page {
            Page::Sources => ("Capture source", self.source_types(cx)),
            Page::Manual(name) => {
                let values: &[u32] = match name {
                    "Resolution" => &[0, 720, 1080, 1440, 2160],
                    "Frame rate" => &[24, 30, 60, 90, 120],
                    "Quality level" => &[14, 16, 18, 20, 22, 24, 28],
                    "Bitrate" => &[10, 20, 25, 35, 50, 100],
                    "Replay length" => &[5, 10, 15, 30, 60, 120],
                    _ => unreachable!(),
                };
                let locked = (self.pending || self.state.active) && name != "Replay length";
                let current = self.numeric_value(name);
                let mut choices = div().flex().flex_wrap().gap_1p5();
                for &value in values {
                    let label = if value == 0 {
                        "Native".into()
                    } else {
                        value.to_string()
                    };
                    choices = choices.child(
                        Button::new(("preset", value as usize))
                            .small()
                            .when(value == current, |b| b.primary())
                            .label(label)
                            .disabled(locked)
                            .on_click(cx.listener(move |this, _, window, cx| {
                                let mut next = this.c.clone();
                                *(setting(name).field)(&mut next) = value;
                                if this.apply_settings(next) {
                                    this.dismiss_popup(window, cx);
                                }
                                cx.notify();
                            })),
                    );
                }
                (
                    setting_title(name),
                    stack()
                        .p_1()
                        .gap_3()
                        .when(name == "Resolution", |v| v.child(self.output_summary(cx)))
                        .child(choices)
                        .child(self.manual(name, cx)),
                )
            }
            _ => unreachable!(),
        };
        let t = cx.theme();
        div()
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .p_3()
            .occlude()
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .bg(rgba(0x070811aa))
                    .id("scrim")
                    .on_click(cx.listener(|this, _, window, cx| this.dismiss_popup(window, cx))),
            )
            .child(
                stack()
                    .relative()
                    .w(px(380.))
                    .max_w_full()
                    .h(px(if self.page == Page::Sources {
                        350.
                    } else if self.page == Page::Manual("Resolution") {
                        298.
                    } else if self.page == Page::Manual("Quality level") {
                        250.
                    } else {
                        224.
                    }))
                    .max_h_full()
                    .p_4()
                    .gap_2()
                    .rounded(px(14.))
                    .bg(t.background)
                    .border_1()
                    .border_color(t.border)
                    .text_sm()
                    .text_color(t.foreground)
                    .occlude()
                    .child(
                        row()
                            .flex_none()
                            .child(div().font_weight(FontWeight::SEMIBOLD).child(title))
                            .child(
                                Button::new("close-popup")
                                    .small()
                                    .ghost()
                                    .icon(I::X)
                                    .accessibility_label("Close")
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.dismiss_popup(window, cx)
                                    })),
                            ),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_h_0()
                            .child(body)
                            .overflow_y_scrollbar()
                            .id("popup-body"),
                    ),
            )
    }

    pub(super) fn open_manual(
        &mut self,
        name: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let current = self.numeric_value(name);
        let initial = if current == 0 {
            String::new()
        } else {
            current.to_string()
        };
        let editor = cx.new(|cx| InputState::new(window, cx).default_value(initial));
        cx.subscribe_in(
            &editor,
            window,
            move |this, input, event: &InputEvent, window, cx| {
                if this.page != Page::Manual(name) || this.editor.as_ref() != Some(input) {
                    return;
                }
                match event {
                    InputEvent::PressEnter { .. } => this.submit_manual(name, window, cx),
                    InputEvent::Change => cx.notify(),
                    _ => {}
                }
            },
        )
        .detach();
        // Opening the choices does not mean the user wants to edit the value.
        self.root_focus.focus(window, cx);
        self.editor = Some(editor);
        self.page = Page::Manual(name);
        cx.notify();
    }

    pub(super) fn close_manual(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.editor = None;
        self.root_focus.focus(window, cx);
        self.page = if self.from_home {
            Page::Home
        } else if matches!(
            self.page,
            Page::Manual("Target bitrate" | "Peak bitrate" | "Quality level")
        ) {
            Page::Options("Quality")
        } else {
            Page::Settings
        };
        cx.notify();
    }

    fn manual_value(&self, name: &str, value: &str) -> Option<u32> {
        setting(name)
            .parse(value)
            .filter(|&n| name != "Peak bitrate" || n >= self.c.mbps)
    }

    fn submit_manual(&mut self, name: &'static str, window: &mut Window, cx: &mut Context<Self>) {
        if (self.state.active || self.pending) && name != "Replay length" {
            self.close_manual(window, cx);
            return;
        }
        let Some(editor) = &self.editor else { return };
        let spec = setting(name);
        let Some(value) = self.manual_value(name, &editor.read(cx).value()) else {
            editor.update(cx, |input, cx| {
                input.focus(window, cx);
                input.select_all(window, cx);
            });
            cx.notify();
            return;
        };
        let mut next = self.c.clone();
        *(spec.field)(&mut next) = value;
        if !self.apply_settings(next) {
            cx.notify();
            return;
        }
        self.close_manual(window, cx);
    }

    pub(super) fn manual(&self, name: &'static str, cx: &mut Context<Self>) -> Div {
        let editor = self.editor.as_ref().expect("manual editor opened");
        let spec = setting(name);
        let invalid = self.manual_value(name, &editor.read(cx).value()).is_none();
        stack()
            // Place the keyboard starting point just before the input in tab order.
            .track_focus(&self.root_focus)
            // Leave room for the focus ring inside the scroll viewport.
            .when(!self.from_home, |v| v.p_1())
            .gap_3()
            .capture_action(cx.listener(move |this, _: &Escape, window, cx| {
                cx.stop_propagation();
                this.close_manual(window, cx);
            }))
            .child(
                div()
                    .on_mouse_down_out(cx.listener(|this, event: &MouseDownEvent, window, cx| {
                        if event.button == MouseButton::Left
                            && let Some(editor) = &this.editor
                            && editor.focus_handle(cx).is_focused(window)
                        {
                            this.root_focus.focus(window, cx);
                        }
                    }))
                    .child(Input::new(editor).aria_label(name)),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(if invalid {
                        cx.theme().danger
                    } else {
                        cx.theme().muted_foreground
                    })
                    .child(if name == "Peak bitrate" && !invalid {
                        let target = self.c.mbps;
                        if target == 100 {
                            "To set a lower peak, first lower the target bitrate.".to_owned()
                        } else if self.c.encoder == 3 {
                            format!("Enter {target} to 100 Mbps. Use {target} for an automatic peak on Intel.")
                        } else {
                            format!("Enter {target} to 100 Mbps. Use {target} to follow the target bitrate.")
                        }
                    } else {
                        spec.hint.to_owned()
                    }),
            )
            .child(
                row()
                    .child(
                        Button::new("cancel-manual")
                            .ghost()
                            .label("Cancel")
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.close_manual(window, cx)
                            })),
                    )
                    .child(
                        Button::new("save-manual")
                            .primary()
                            .label("Save")
                            .disabled(
                                invalid
                                    || (self.state.active || self.pending)
                                        && name != "Replay length",
                            )
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.submit_manual(name, window, cx)
                            })),
                    ),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::setting;

    #[test]
    fn numeric_limits_are_inclusive() {
        for (name, min, max) in [
            ("Bitrate", 1, 100),
            ("Target bitrate", 1, 100),
            ("Peak bitrate", 1, 100),
            ("Quality level", 1, 51),
            ("Frame rate", 1, 120),
            ("Replay length", 1, 300),
            ("Resolution", 2, 4320),
        ] {
            let spec = setting(name);
            assert_eq!(spec.parse(&min.to_string()), Some(min));
            assert_eq!(spec.parse(&max.to_string()), Some(max));
            assert_eq!(spec.parse(&(max + 1).to_string()), None);
            for invalid in ["", " ", "0", "-2", "+2", "2.5", "2s", "4294967296"] {
                assert_eq!(spec.parse(invalid), None);
            }
        }
    }

    #[test]
    fn only_height_requires_even_numbers() {
        let height = setting("Resolution");
        assert_eq!(height.parse("1"), None);
        assert_eq!(height.parse("1079"), None);
        assert_eq!(height.parse(" 1080 "), Some(1080));
        assert_eq!(height.parse("4322"), None);
        assert_eq!(setting("Frame rate").parse("59"), Some(59));
    }
}
