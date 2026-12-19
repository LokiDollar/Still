use super::*;
use encoding::{Quality, RateControl};

fn hint(text: &'static str, cx: &App) -> Div {
    div()
        .text_xs()
        .text_color(cx.theme().muted_foreground)
        .child(text)
}

impl Still {
    pub(super) fn output_summary(&self, cx: &App) -> Div {
        let source = &self.source;
        let (width, height) = self.c.dimensions(source);
        stack().gap_1().pb_1()
            .when(source.width > 0 && source.height > 0, |v| {
                v.child(div().text_sm().font_weight(FontWeight::MEDIUM)
                    .child(format!("{} × {}  →  {width} × {height}", source.width, source.height)))
            })
            .child(hint("Sets the maximum height of saved videos. Still keeps the source proportions and never upscales.", cx))
    }

    fn change_quality(&mut self, update: impl FnOnce(&mut Quality), cx: &mut Context<Self>) {
        if self.state.active || self.pending {
            return;
        }
        let mut next = self.c.clone();
        update(&mut next.quality);
        self.apply_settings(next);
        cx.notify();
    }

    fn segments<T: Copy + PartialEq + 'static>(
        &self,
        title: &'static str,
        selected: T,
        items: &[(T, &'static str)],
        set: fn(&mut Quality, T),
        cx: &mut Context<Self>,
    ) -> Div {
        let mut strip = div()
            .flex()
            .flex_wrap()
            .gap_1()
            .p_1()
            .rounded_lg()
            .bg(cx.theme().secondary);
        for (index, &(value, label)) in items.iter().enumerate() {
            strip = strip.child(
                Button::new((title, index))
                    .small()
                    .compact()
                    .flex_1()
                    .min_w(px(match label.chars().count() {
                        0..=3 => 32.,
                        4..=8 => 75.,
                        _ => 106.,
                    }))
                    .label(label)
                    .accessibility_label(format!("{title} {label}"))
                    .when_else(selected == value, |b| b.primary(), |b| b.ghost())
                    .disabled(self.state.active || self.pending)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.change_quality(|q| set(q, value), cx)
                    })),
            );
        }
        stack()
            .gap_1p5()
            .child(div().text_sm().child(title))
            .child(strip)
    }

    fn quality_number(&self, name: &'static str, value: String, cx: &mut Context<Self>) -> Button {
        let muted = cx.theme().muted_foreground;
        Button::new(name)
            .ghost()
            .h_9()
            .disabled(self.state.active || self.pending)
            .accessibility_label(format!("{name} {value}"))
            .child(
                row().w_full().text_sm().child(name).child(
                    row()
                        .text_color(muted)
                        .child(value)
                        .child(Icon::new(I::Pencil).small()),
                ),
            )
            .on_click(cx.listener(move |this, _, window, cx| this.open_manual(name, window, cx)))
    }

    fn quality_toggle(
        &self,
        label: &'static str,
        on: bool,
        set: fn(&mut Quality, bool),
        keyboard: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        row().min_h_9().child(label).child(
            home::toggle(label, on, keyboard, cx)
                .disabled(self.state.active || self.pending)
                .on_change(cx.listener(move |this, value: &bool, _, cx| {
                    this.change_quality(|q| set(q, *value), cx)
                })),
        )
    }

    pub(super) fn quality_page(&self, dense: bool, keyboard: bool, cx: &mut Context<Self>) -> Div {
        let c = &self.c;
        let q = &c.quality;
        let nvidia = c.encoder == 1;
        let crf = c.encoder == 4 && c.codec == 2;
        let fixed_qp = q.rate == RateControl::Cqp;
        let locked = self.state.active || self.pending;
        let mut body = stack().gap_3().px_1()
            .when(locked, |v| v.child(hint("Stop recording and replay to edit quality.", cx)))
            .child(stack()
                .child(self.setting_row("Encoder", Page::Options("Encoder"), dense, cx))
                .child(self.setting_row("Codec", Page::Options("Codec"), dense, cx)))
            .child(stack().gap_1p5()
                .child(self.segments("Rate control", q.rate, &[
                    (RateControl::Vbr, "VBR"),
                    (RateControl::Cbr, "CBR"),
                    (RateControl::Cqp, if crf { "CRF" } else { "CQP" }),
                ], |q, value| q.rate = value, cx))
                .child(hint(match q.rate {
                    RateControl::Vbr => "Variable bitrate. Allow a higher peak for fast motion.",
                    RateControl::Cbr => "Constant bitrate. Keeps file sizes more predictable.",
                    RateControl::Cqp => "Lower values keep more detail. Larger frames can shorten the replay buffer.",
                }, cx)));
        if fixed_qp {
            body = body.child(self.quality_number("Quality level", c.rate_summary(), cx));
        } else {
            let mut rates =
                stack().child(self.quality_number("Target bitrate", c.rate_summary(), cx));
            if q.rate == RateControl::Vbr {
                rates = rates.child(self.quality_number(
                    "Peak bitrate",
                    if c.encoder == 3 && q.peak_mbps == 0 {
                        "Automatic".into()
                    } else {
                        format!("{} Mbps", c.peak_mbps())
                    },
                    cx,
                ));
            }
            body = body.child(rates);
        }
        if nvidia {
            body = body
                .child(
                    stack()
                        .gap_1()
                        .child(self.segments(
                            "Encoder preset",
                            q.nv_preset,
                            &[
                                (1, "P1"),
                                (2, "P2"),
                                (3, "P3"),
                                (4, "P4"),
                                (5, "P5"),
                                (6, "P6"),
                                (7, "P7"),
                            ],
                            |q, value| q.nv_preset = value,
                            cx,
                        ))
                        .child(hint(
                            "P1 is fastest. P7 spends more GPU time on detail.",
                            cx,
                        )),
                )
                .child(self.segments(
                    "Tuning",
                    q.high_quality,
                    &[(false, "Low latency"), (true, "High quality")],
                    |q, value| q.high_quality = value,
                    cx,
                ));
        } else {
            body = body.child(self.segments(
                "Encoder preset",
                q.speed,
                &[(0, "Fast"), (1, "Balanced"), (2, "Quality")],
                |q, value| q.speed = value,
                cx,
            ));
            if c.encoder == 0 {
                body = body.child(hint(
                    "Select NVIDIA under Encoder for P1–P7 and NVENC controls.",
                    cx,
                ));
            }
        }
        body = body.child(stack().gap_1()
            .child(self.segments("Keyframe interval", q.keyframe_ms,
                &[(500, "0.5 s"), (1000, "1 s"), (2000, "2 s")],
                |q, value| q.keyframe_ms = value, cx))
            .child(hint("Short intervals make replay cuts more precise. Longer intervals improve compression.", cx)));
        if nvidia && !fixed_qp {
            body = body.child(self.segments(
                "Multipass",
                q.multipass,
                &[(0, "Single"), (1, "¼ resolution"), (2, "Full resolution")],
                |q, value| q.multipass = value,
                cx,
            ));
        }
        if nvidia && q.high_quality {
            body = body.child(self.segments(
                "Max B-frames",
                q.b_frames,
                &[(0, "0"), (1, "1"), (2, "2")],
                |q, value| q.b_frames = value,
                cx,
            ));
        }
        if nvidia && !fixed_qp {
            let mut switches = stack().child(self.quality_toggle(
                "Adaptive quantization",
                q.spatial_aq,
                |q, value| q.spatial_aq = value,
                keyboard,
                cx,
            ));
            if q.high_quality {
                switches = switches.child(self.quality_toggle(
                    "Lookahead",
                    q.lookahead,
                    |q, value| q.lookahead = value,
                    keyboard,
                    cx,
                ));
            }
            body = body.child(switches);
        }
        body.child(
            Button::new("reset-quality")
                .ghost()
                .icon(I::RotateCcw)
                .label("Restore quality defaults")
                .disabled(locked)
                .on_click(cx.listener(|this, _, _, cx| {
                    if this.state.active || this.pending {
                        return;
                    }
                    let defaults = Config::default();
                    let mut next = this.c.clone();
                    next.quality = defaults.quality;
                    next.mbps = defaults.mbps;
                    next.encoder = defaults.encoder;
                    next.codec = defaults.codec;
                    this.apply_settings(next);
                    cx.notify();
                })),
        )
    }
}
