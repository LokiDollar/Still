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
        "Bitrate" => NumericSetting {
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
    pub(super) fn open_manual(
        &mut self,
        name: &'static str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let current = *(setting(name).field)(&mut self.c);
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
        editor.update(cx, |input, cx| {
            input.focus(window, cx);
            input.select_all(window, cx);
        });
        self.editor = Some(editor);
        self.page = Page::Manual(name);
        cx.notify();
    }

    fn close_manual(&mut self, cx: &mut Context<Self>) {
        self.editor = None;
        self.page = if self.from_home {
            Page::Home
        } else {
            Page::Settings
        };
        cx.notify();
    }

    fn submit_manual(&mut self, name: &'static str, window: &mut Window, cx: &mut Context<Self>) {
        if self.state.active || self.pending {
            self.close_manual(cx);
            return;
        }
        let Some(editor) = &self.editor else { return };
        let spec = setting(name);
        let Some(value) = spec.parse(&editor.read(cx).value()) else {
            editor.update(cx, |input, cx| {
                input.focus(window, cx);
                input.select_all(window, cx);
            });
            cx.notify();
            return;
        };
        let mut next = self.c.clone();
        *(spec.field)(&mut next) = value;
        if next.save().is_err() {
            self.note("Cannot save preferences", true);
            cx.notify();
            return;
        }
        self.c = next;
        self.note("", false);
        self.close_manual(cx);
    }

    pub(super) fn manual(&self, name: &'static str, cx: &mut Context<Self>) -> Div {
        let editor = self.editor.as_ref().expect("manual editor opened");
        let spec = setting(name);
        let invalid = spec.parse(&editor.read(cx).value()).is_none();
        stack()
            .gap_3()
            .capture_action(cx.listener(move |this, _: &Escape, _, cx| {
                cx.stop_propagation();
                this.close_manual(cx);
            }))
            .child(Input::new(editor).aria_label(name))
            .child(
                div()
                    .text_xs()
                    .text_color(if invalid {
                        cx.theme().danger
                    } else {
                        cx.theme().muted_foreground
                    })
                    .child(spec.hint),
            )
            .child(
                row()
                    .child(
                        Button::new("cancel-manual")
                            .ghost()
                            .label("Cancel")
                            .on_click(cx.listener(move |this, _, _, cx| this.close_manual(cx))),
                    )
                    .child(
                        Button::new("save-manual")
                            .primary()
                            .label("Save")
                            .disabled(invalid || self.state.active || self.pending)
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
