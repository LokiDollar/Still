use super::*;
use gpui_kit::component::slider::{Slider, SliderEvent, SliderState};
use std::{sync::Arc, time::Duration};

const SYSTEM: &str = "system";

#[derive(Default)]
pub(super) struct Panel {
    rows: Vec<Channel>,
    refresh: Option<Task<()>>,
    error: Option<String>,
}

struct Channel {
    key: String,
    name: String,
    active: bool,
    icon: Option<Arc<RenderImage>>,
    slider: Entity<SliderState>,
    _subscription: Subscription,
}

impl Still {
    pub(super) fn close_mixer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.mixer.refresh.take();
        for channel in self.mixer.rows.drain(..) {
            if let Some(icon) = channel.icon {
                cx.drop_image(icon, Some(window));
            }
        }
    }

    pub(super) fn open_mixer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_mixer(window, cx);
        self.mixer.error = None;
        if self.c.system && !self.c.mixer.enabled {
            self.add_channel(SYSTEM.into(), "System audio".into(), true, None, cx);
        }
        if self.c.mic {
            self.add_channel(String::new(), "Microphone".into(), true, None, cx);
        }
        if !self.c.mixer.enabled || !self.c.system || !process_audio::supported() {
            return;
        }
        self.mixer.refresh = Some(cx.spawn(async move |this, cx| {
            loop {
                let sessions = cx
                    .background_executor()
                    .spawn(async { process_audio::sessions(true) })
                    .await;
                let visible = this
                    .update(cx, |this, cx| {
                        if this.page != Page::Mixer || cx.windows().is_empty() {
                            return false;
                        }
                        match sessions {
                            Ok(apps) => {
                                let recovered = this.mixer.error.take().is_some();
                                let mut changed = recovered;
                                this.mixer.rows.retain(|row| {
                                    if row.key.is_empty()
                                        || apps.iter().any(|app| app.key == row.key)
                                    {
                                        return true;
                                    }
                                    if let Some(icon) = &row.icon {
                                        cx.drop_image(icon.clone(), None);
                                    }
                                    changed = true;
                                    false
                                });
                                for app in apps {
                                    if let Some(row) =
                                        this.mixer.rows.iter_mut().find(|row| row.key == app.key)
                                    {
                                        changed |= row.active != app.active;
                                        row.active = app.active;
                                    } else {
                                        this.add_channel(
                                            app.key, app.name, app.active, app.icon, cx,
                                        );
                                        changed = true;
                                    }
                                }
                                if changed {
                                    cx.notify();
                                }
                            }
                            Err(e) => {
                                this.mixer.error = Some(e.to_string());
                                cx.notify();
                            }
                        }
                        true
                    })
                    .unwrap_or(false);
                if !visible {
                    break;
                }
                cx.background_executor().timer(Duration::from_secs(2)).await;
            }
        }));
    }

    fn gain(&self, key: &str) -> audio::Gain {
        if key.is_empty() {
            self.c.mixer.microphone
        } else if key == SYSTEM {
            self.c.mixer.system
        } else {
            self.c.mixer.apps.get(key).copied().unwrap_or_default()
        }
    }

    fn set_gain(&mut self, key: &str, gain: audio::Gain, save: bool, cx: &mut Context<Self>) {
        if key.is_empty() {
            self.c.mixer.microphone = gain;
        } else if key == SYSTEM {
            self.c.mixer.system = gain;
        } else {
            self.c.mixer.apps.insert(key.to_owned(), gain);
        }
        if self.state.active || self.pending {
            let _ = self.tx.send(Action::Mixer(self.c.mixer.clone()));
        }
        if save && self.c.save().is_err() {
            self.note("Cannot save preferences", true);
        }
        cx.notify();
    }

    fn add_channel(
        &mut self,
        key: String,
        name: String,
        active: bool,
        image: Option<Arc<image::RgbaImage>>,
        cx: &mut Context<Self>,
    ) {
        let volume = self.gain(&key).volume.min(audio::MAX_GAIN);
        let slider = cx.new(|_| {
            SliderState::new()
                .min(0.)
                .max(audio::MAX_GAIN as f32)
                .step(1.)
                .default_value(volume as f32)
        });
        let target = key.clone();
        let subscription = cx.subscribe(&slider, move |this, _, event: &SliderEvent, cx| {
            let (SliderEvent::Change(value) | SliderEvent::Release(value)) = event;
            let mut gain = this.gain(&target);
            gain.volume = value.start().round() as u32;
            this.set_gain(&target, gain, matches!(event, SliderEvent::Release(_)), cx);
        });
        let icon = image.map(|pixels| {
            let mut pixels = Arc::unwrap_or_clone(pixels);
            for pixel in pixels.pixels_mut() {
                pixel.0.swap(0, 2);
            }
            Arc::new(RenderImage::new([image::Frame::new(pixels)]))
        });
        self.mixer.rows.push(Channel {
            key,
            name,
            active,
            slider,
            icon,
            _subscription: subscription,
        });
    }

    pub(super) fn mixer_page(&self, keyboard: bool, cx: &mut Context<Self>) -> Div {
        let t = cx.theme().clone();
        let mut body = stack().gap_2();
        let supported = process_audio::supported();
        let locked = self.pending || self.state.active;
        for (label, enabled, per_app) in [
            ("Adjust each app", self.c.mixer.enabled, true),
            ("Save separate tracks", self.c.mixer.separate, false),
        ] {
            body = body.child(
                row().min_h_8().child(label).child(
                    home::toggle(label, enabled, keyboard, cx)
                        .disabled(locked || (per_app && !supported && !enabled))
                        .on_change(cx.listener(move |this, value: &bool, window, cx| {
                            if this.pending || this.state.active {
                                return;
                            }
                            let mut next = this.c.clone();
                            if per_app {
                                next.mixer.enabled = *value;
                            } else {
                                next.mixer.separate = *value;
                            }
                            if this.apply_settings(next) && per_app {
                                this.open_mixer(window, cx);
                            }
                            cx.notify();
                        })),
                ),
            );
        }
        let help = |text: &'static str| div().text_xs().text_color(t.muted_foreground).child(text);
        if !supported {
            body = body.child(help("Per-app audio needs Windows build 20348 or later."));
        } else if !self.c.system {
            body = body.child(help(
                "Turn on System audio on the home screen to record apps.",
            ));
        }
        if self.c.mixer.separate {
            body = body.child(help(
                "The first track plays the mix. Use the other tracks for editing.",
            ));
        }
        if locked {
            body = body.child(help("Stop capture to change track options."));
        }
        if !self.mixer.rows.is_empty() {
            body = body
                .child(section("Recording levels", cx))
                .child(help("Above 100% boosts quiet audio in Still only."));
        }
        if let Some(error) = &self.mixer.error {
            body = body.child(div().text_xs().text_color(t.danger).child(error.clone()));
        } else if self.c.system
            && self.c.mixer.enabled
            && self.mixer.rows.iter().all(|r| r.key.is_empty())
        {
            body = body.child(help("Play audio in an app to see it here."));
        }
        for (i, channel) in self.mixer.rows.iter().enumerate() {
            let key = channel.key.clone();
            let gain = self.gain(&key);
            let mute = if gain.muted { "Unmute" } else { "Mute" };
            let icon = match &channel.icon {
                Some(image) => img(image.clone()).size_5().into_any_element(),
                None => Icon::new(if key.is_empty() { I::Mic } else { I::Volume2 })
                    .small()
                    .into_any_element(),
            };
            body = body.child(
                stack()
                    .gap_1()
                    .pt_2()
                    .border_t_1()
                    .border_color(t.border)
                    .child(
                        row()
                            .child(icon)
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .child(channel.name.clone())
                                    .when(!channel.active, |v| {
                                        v.text_color(t.muted_foreground).child(" (idle)")
                                    }),
                            )
                            .child(
                                Button::new(("mute", i))
                                    .small()
                                    .ghost()
                                    .label(mute)
                                    .when(gain.muted, |button| button.secondary().icon(I::VolumeX))
                                    .accessibility_label(format!("{mute} {}", channel.name))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        let mut gain = this.gain(&key);
                                        gain.muted = !gain.muted;
                                        this.set_gain(&key, gain, true, cx);
                                    })),
                            ),
                    )
                    .child(
                        row()
                            .gap_4()
                            .child(div().flex_1().min_w_0().child(Slider::new(&channel.slider)))
                            .child(
                                div()
                                    .w_10()
                                    .text_right()
                                    .text_xs()
                                    .text_color(t.muted_foreground)
                                    .child(format!("{}%", gain.volume)),
                            ),
                    ),
            );
        }
        body
    }
}
