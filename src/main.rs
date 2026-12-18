#![windows_subsystem = "windows"]
mod audio;
mod buffer;
mod desktop;
mod engine;
mod game;
mod home;
mod layout;
mod lifetime;
mod manual;
mod mixer;
mod picker;
mod process_audio;
mod shortcuts;
mod source;
#[cfg(debug_assertions)]
mod stress;
mod update;
use engine::{Action, Config, Event, Notify, State};
use gpui_kit::assets::IconName as I;
use gpui_kit::{
    component::{
        ActiveTheme, Disableable, FocusableExt, Icon, Sizable, Theme, ThemeMode,
        button::{Button, ButtonVariants},
        scroll::ScrollableElement,
        switch::Switch,
    },
    prelude::FluentBuilder,
    *,
};
use std::sync::mpsc;
#[derive(Clone, Copy, PartialEq)]
enum Page {
    Manual(&'static str),
    Options(&'static str),
    Home,
    Settings,
    Sources,
    Games,
    Displays,
    Windows,
    Shortcuts,
    Mixer,
    Discard,
}
struct Still {
    root_focus: FocusHandle,
    shape: layout::Shape,
    advanced: bool,
    update: update::Phase,
    binding: Option<usize>,
    mixer: mixer::Panel,
    editor: Option<Entity<gpui_kit::component::input::InputState>>,
    from_home: bool,
    #[cfg(debug_assertions)]
    fixture: Option<usize>,
    page: Page,
    c: Config,
    source: source::Source,
    list: Vec<source::Source>,
    source_page: usize,
    state: State,
    tx: mpsc::Sender<Action>,
    events: Notify,
    note: String,
    error: bool,
    desktop: Option<desktop::Desktop>,
    pending: bool,
    selecting_region: bool,
}
fn row() -> Div {
    div().flex().items_center().justify_between().gap_2()
}
fn stack() -> Div {
    div().flex().flex_col()
}
fn section(title: &'static str, cx: &App) -> Div {
    div()
        .px_2()
        .pt_2()
        .pb_1()
        .text_xs()
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(cx.theme().muted_foreground)
        .child(title)
}
fn theme(light: bool, cx: &mut App) {
    Theme::change(
        if light {
            ThemeMode::Light
        } else {
            ThemeMode::Dark
        },
        None,
        cx,
    );
    Theme::update(cx, |t| {
        t.font_family = "Inter".into();
        let mut violet = t.primary;
        violet.h = 0.707;
        violet.s = 0.88;
        violet.l = if light { 0.54 } else { 0.79 };
        t.primary = violet;
        t.primary_hover = violet;
        t.primary_hover.l += if light { -0.05 } else { 0.065 };
        t.primary_active = violet;
        t.primary_active.l -= if light { 0.10 } else { 0.055 };
        t.ring = violet;
        t.primary_foreground = t.background;
        t.accent = violet.opacity(if light { 0.085 } else { 0.115 });
        t.secondary_hover = t.background.blend(violet.opacity(0.20));
        t.secondary_active = t.background.blend(violet.opacity(0.29));
        if !light {
            t.background.l = 0.107;
            t.background.s = 0.126;
            t.background.h = 0.674;
            t.secondary.l = 0.157;
            t.secondary.h = 0.68;
            t.secondary.s = 0.125;
            t.muted.l = 0.19;
            t.border.l = 0.21;
        }
        t.button_primary = t.primary;
        t.button_primary_hover = t.primary_hover;
        t.button_primary_active = t.primary_active;
        t.button_primary_foreground = t.primary_foreground;
        t.button_secondary = t.secondary;
        t.button_secondary_hover = t.secondary_hover;
        t.button_secondary_active = t.secondary_active;
        t.button_secondary_foreground = t.foreground;
    });
}
impl Still {
    fn note(&mut self, n: impl Into<String>, error: bool) {
        self.note = n.into();
        self.error = error;
    }
    fn refresh_sources(&mut self) {
        self.source_page = 0;
        #[cfg(debug_assertions)]
        if let Some(n) = self.fixture {
            self.list = stress::fixture(n);
            self.list.retain(|item| {
                item.filter.starts_with("hmonitor") == (self.page == Page::Displays)
            });
            return;
        }
        self.list = if self.page == Page::Games {
            game::games()
        } else {
            source::sources()
                .into_iter()
                .filter(|s| s.filter.starts_with("hmonitor") == (self.page == Page::Displays))
                .collect()
        };
    }
    fn action(&mut self, a: Action) {
        if matches!(self.update, update::Phase::Installing) {
            return;
        }
        #[cfg(debug_assertions)]
        if self.fixture.is_some() {
            self.note("Preview only", false);
            return;
        }
        if self.source.filter.is_empty() && !matches!(a, Action::Quit) {
            self.note("Select a source first", true);
            return;
        }
        if self.pending && !matches!(a, Action::Quit) {
            return;
        }
        let a = match a {
            Action::Replay(_) if self.state.active => Action::Replay(!self.state.replay),
            Action::Replay(_) | Action::Record if !self.state.active => Action::Start(
                self.c.clone(),
                self.source.clone(),
                matches!(a, Action::Replay(_)),
            ),
            Action::Clip if !self.state.replay => {
                self.note("Enable replay first", true);
                return;
            }
            _ => a,
        };
        self.note("", false);
        if matches!(a, Action::Start(..)) {
            self.pending = true;
        }
        if matches!(a, Action::Clip) || (matches!(a, Action::Record) && self.state.recording) {
            self.note("Saving…", false)
        }
        let _ = self.tx.send(a);
    }
    fn event(&mut self, e: Event, cx: &mut Context<Self>) {
        match e {
            Event::Update(phase) => self.update = phase,
            Event::Status(s) => {
                if s == self.state && !self.pending {
                    return;
                }
                if let Some(d) = &self.desktop
                    && (s.recording != self.state.recording
                        || s.replay != self.state.replay
                        || s.paused != self.state.paused)
                {
                    let _ = d
                        .tray
                        .set_icon(Some(desktop::icon(s.recording && !s.paused, s.replay)));
                    d.record.set_text(if s.recording {
                        "Stop and save"
                    } else {
                        "Start recording"
                    });
                    d.replay.set_text(if s.replay {
                        "Disable replay"
                    } else {
                        "Enable replay"
                    });
                }
                if !s.recording && self.page == Page::Discard {
                    self.page = Page::Home;
                }
                self.state = s;
                self.pending = false;
            }
            Event::Key(a) => self.shortcut_action(a, cx),
            Event::Folder => {
                let path = engine::folder();
                if std::fs::create_dir_all(&path)
                    .and_then(|_| std::process::Command::new("explorer.exe").arg(path).spawn())
                    .is_err()
                {
                    self.note("Cannot open folder", true);
                }
            }
            Event::Note(n) => {
                if self.error {
                    return;
                }
                self.note(n.clone(), false);
                cx.spawn(async move |this, cx| {
                    cx.background_executor()
                        .timer(std::time::Duration::from_secs(4))
                        .await;
                    let _ = this.update(cx, |state, cx| {
                        if !state.error && state.note == n {
                            state.note("", false);
                            cx.notify();
                        }
                    });
                })
                .detach();
            }
            Event::Error(e) => self.note(e, true),
            Event::Region(region) => {
                self.selecting_region = false;
                if let Some(s) = region
                    && !self.state.active
                    && !self.pending
                {
                    self.source = s;
                    self.page = Page::Home;
                }
            }
            Event::Show | Event::Exit => {}
        }
        if let Some(installer) =
            self.update
                .take_ready(self.state.active, self.pending, self.selecting_region)
        {
            let tray = !cx
                .windows()
                .iter()
                .any(|w| !w.root_entity_type_name().ends_with("Notice"));
            if self.tx.send(Action::Install(installer, tray)).is_err() {
                self.update = update::Phase::Failed("Restart Still and try again.");
            }
        }
        cx.notify()
    }
    fn nav(&self, page: Page, icon: I, label: &'static str, cx: &mut Context<Self>) -> Button {
        Button::new(label)
            .ghost()
            .icon(icon)
            .tooltip(label)
            .accessibility_label(label)
            .on_click(cx.listener(move |this, _, window, cx| {
                this.editor = None;
                this.binding = None;
                if this.page == Page::Mixer {
                    this.close_mixer(window, cx);
                }
                this.page = page;
                cx.notify();
            }))
    }
    fn setting_row(
        &self,
        name: &'static str,
        page: Page,
        dense: bool,
        cx: &mut Context<Self>,
    ) -> Button {
        let current = match name {
            "Bitrate" => format!("{} Mbps", self.c.mbps),
            "Resolution" if self.c.height == 0 => "Native".into(),
            "Resolution" => format!("{}p", self.c.height),
            "Frame rate" => format!("{} fps", self.c.fps),
            "Replay length" => format!("{} s", self.c.seconds),
            "Encoder" => engine::ENCODERS[self.c.encoder].into(),
            "Codec" => engine::CODECS[self.c.codec].into(),
            "Appearance" => if self.c.light { "Light" } else { "Dark" }.into(),
            "Quality" => choices(name, &self.c)
                .into_iter()
                .find(|e| e.1)
                .map(|e| e.0)
                .unwrap_or_else(|| "Custom".into()),
            _ => String::new(),
        };
        let disabled = (self.state.active || self.pending)
            && matches!(page, Page::Options(_))
            && !matches!(name, "Appearance" | "Replay length");
        let stacked = dense && !current.is_empty();
        Button::new(name)
            .ghost()
            .when_else(stacked, |b| b.h_16(), |b| b.h_9())
            .disabled(disabled)
            .accessibility_label(format!("{name} {current}"))
            .child(
                row()
                    .w_full()
                    .text_sm()
                    .when(stacked, |r| r.flex_col().gap_0())
                    .child(
                        div()
                            .flex()
                            .gap_2()
                            .items_center()
                            .child(
                                Icon::new(match name {
                                    "Keyboard shortcuts" => I::Keyboard,
                                    "Audio mixer" => I::SlidersHorizontal,
                                    "Replay length" => I::RotateCcw,
                                    "Resolution" => I::Monitor,
                                    "Frame rate" => I::Gauge,
                                    "Bitrate" => I::ChartNoAxesColumn,
                                    "Appearance" => I::Palette,
                                    "Encoder" => I::Cpu,
                                    "Quality" => I::SlidersHorizontal,
                                    _ => I::Film,
                                })
                                .small()
                                .text_color(cx.theme().muted_foreground),
                            )
                            .child(name),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .text_color(cx.theme().muted_foreground)
                            .child(current)
                            .child(Icon::new(I::ChevronRight).small()),
                    ),
            )
            .on_click(cx.listener(move |this, _, window, cx| {
                this.from_home = false;
                this.page = page;
                if page == Page::Mixer {
                    this.open_mixer(window, cx);
                }
                cx.notify()
            }))
    }

    fn settings(&self, dense: bool, keyboard: bool, cx: &mut Context<Self>) -> Div {
        let mut body = stack()
            .child(section("Recording", cx))
            .child(self.setting_row("Replay length", Page::Options("Replay length"), dense, cx))
            .child(self.setting_row("Audio mixer", Page::Mixer, dense, cx))
            .child(self.setting_row("Keyboard shortcuts", Page::Shortcuts, dense, cx))
            .child(self.preference("Show cursor", self.c.cursor, keyboard, cx))
            .child(section("Video", cx));
        for name in ["Quality", "Resolution", "Frame rate", "Bitrate"] {
            body = body.child(self.setting_row(name, Page::Options(name), dense, cx));
        }
        body = body.child(
            Button::new("encoding")
                .ghost()
                .h_9()
                .accessibility_label("Advanced video settings")
                .child(
                    row().w_full().text_sm().child("Advanced").child(
                        Icon::new(if self.advanced {
                            I::ChevronDown
                        } else {
                            I::ChevronRight
                        })
                        .small()
                        .text_color(cx.theme().muted_foreground),
                    ),
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.advanced = !this.advanced;
                    cx.notify()
                })),
        );
        if self.advanced {
            for name in ["Encoder", "Codec"] {
                body = body.child(self.setting_row(name, Page::Options(name), dense, cx));
            }
        }
        if self.state.active || self.pending {
            body = body.child(
                div()
                    .px_2()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child("Stop recording and replay to change video settings."),
            );
        }
        body.child(section("General", cx))
            .child(self.setting_row("Appearance", Page::Options("Appearance"), dense, cx))
            .child(self.preference("Notifications", self.c.notifications, keyboard, cx))
    }

    fn update_footer(&self, cx: &mut Context<Self>) -> Div {
        let status = self.update.message();
        let failed = matches!(self.update, update::Phase::Failed(_));
        let theme = cx.theme().clone();
        stack()
            .flex_none()
            .gap_1()
            .pt_2()
            .pb_3()
            .px_1()
            .border_t_1()
            .border_color(theme.border)
            .child(
                row()
                    .flex_wrap()
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(concat!("Still v", env!("CARGO_PKG_VERSION"))),
                    )
                    .child(
                        Button::new("check-updates")
                            .small()
                            .secondary()
                            .icon(I::RefreshCw)
                            .label("Check for updates")
                            .disabled(self.update.busy())
                            .on_click(cx.listener(|this, _, _, cx| {
                                if !this.update.busy() {
                                    #[cfg(debug_assertions)]
                                    if this.fixture.is_some() {
                                        this.update = update::Phase::Current;
                                        cx.notify();
                                        return;
                                    }
                                    this.update = update::begin(this.events.clone());
                                    cx.notify();
                                }
                            })),
                    ),
            )
            .when(!status.is_empty(), |v| {
                v.child(
                    div()
                        .text_xs()
                        .text_color(if failed {
                            theme.danger
                        } else {
                            theme.muted_foreground
                        })
                        .child(status),
                )
            })
    }

    fn preference(
        &self,
        name: &'static str,
        on: bool,
        keyboard: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let cursor = name == "Show cursor";
        row()
            .px_2()
            .min_h_9()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        Icon::new(if cursor { I::MousePointer } else { I::Bell })
                            .small()
                            .text_color(cx.theme().muted_foreground),
                    )
                    .child(name),
            )
            .child(
                home::toggle(name, on, keyboard, cx)
                    .disabled(cursor && (self.pending || self.state.active))
                    .on_change(cx.listener(move |this, value: &bool, _, cx| {
                        let mut next = this.c.clone();
                        if cursor {
                            next.cursor = *value;
                        } else {
                            next.notifications = *value;
                        }
                        this.apply_settings(next);
                        cx.notify()
                    })),
            )
    }
    fn apply_settings(&mut self, next: Config) -> bool {
        if next.save().is_err() {
            self.note("Cannot save preferences", true);
            return false;
        }
        if self.c.seconds != next.seconds {
            let _ = self.tx.send(Action::Duration(next.seconds));
        }
        self.c = next;
        self.note("", false);
        true
    }
    fn options(&self, name: &'static str, cx: &mut Context<Self>) -> Div {
        let mut view = stack().gap_1();
        if matches!(
            name,
            "Bitrate" | "Resolution" | "Frame rate" | "Replay length"
        ) {
            let current = match name {
                "Bitrate" => format!("{} Mbps", self.c.mbps),
                "Frame rate" => format!("{} fps", self.c.fps),
                "Resolution" if self.c.height == 0 => "Native".to_owned(),
                "Resolution" => format!("{}p", self.c.height),
                _ => format!("{} s", self.c.seconds),
            };
            view = view.child(
                Button::new("manual")
                    .secondary()
                    .large()
                    .icon(I::Pencil)
                    .label(format!("Manual   ·   {current}"))
                    .on_click(cx.listener(move |this, _, win, cx| this.open_manual(name, win, cx))),
            );
        }
        for (i, (label, checked, value)) in choices(name, &self.c).into_iter().enumerate() {
            let label = if name == "Quality" {
                let size = if value.height == 0 {
                    "Native".to_owned()
                } else {
                    format!("{}p", value.height)
                };
                format!(
                    "{label}   ·   {size}, {} fps, {} Mbps",
                    value.fps, value.mbps
                )
            } else {
                label
            };
            view = view.child(
                Button::new(("option", i))
                    .ghost()
                    .label(label)
                    .when(checked, |b| b.secondary().icon(I::Check))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if (this.pending || this.state.active)
                            && !matches!(name, "Appearance" | "Notifications" | "Replay length")
                        {
                            this.page = if this.from_home {
                                Page::Home
                            } else {
                                Page::Settings
                            };
                            cx.notify();
                            return;
                        }
                        if !this.apply_settings(value.clone()) {
                            cx.notify();
                            return;
                        }
                        if name == "Appearance" {
                            theme(this.c.light, cx);
                        }
                        this.page = if this.from_home {
                            Page::Home
                        } else {
                            Page::Settings
                        };
                        cx.notify()
                    })),
            );
        }
        if name == "Bitrate" {
            view=view.child(div().text_xs().text_color(cx.theme().muted_foreground).child("Higher bitrates use more memory and disk space. Choose Manual to enter 1–100 Mbps."));
        }
        if name == "Encoder" {
            view = view.child(
                div()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child("Software encoding can substantially increase CPU use."),
            );
        }
        if name == "Replay length" {
            view=view.child(div().text_xs().text_color(cx.theme().muted_foreground).child("Save clip uses this length. The 128 MiB limit can shorten clips at high bitrates."));
        }
        view
    }
}
fn choices(name: &str, c: &Config) -> Vec<(String, bool, Config)> {
    let mut list = vec![];
    macro_rules! options {
        ($field:ident,$values:expr) => {
            for (value, label) in $values {
                let mut candidate = c.clone();
                candidate.$field = value;
                list.push((label.to_string(), c.$field == value, candidate));
            }
        };
    }
    match name {
        "Appearance" => {
            options!(light, [(false, "Dark"), (true, "Light")]);
        }
        "Resolution" => {
            options!(
                height,
                [
                    (0, "Native"),
                    (720, "Up to 720p"),
                    (1080, "Up to 1080p"),
                    (1440, "Up to 1440p"),
                    (2160, "Up to 2160p")
                ]
            );
        }
        "Frame rate" => {
            options!(
                fps,
                [15, 24, 25, 30, 48, 50, 60, 90, 120].map(|n| (n, format!("{n} fps")))
            );
        }
        "Bitrate" => {
            options!(
                mbps,
                [3, 5, 8, 10, 15, 20, 25, 30, 35, 50, 75, 100].map(|n| (n, format!("{n} Mbps")))
            );
        }
        "Replay length" => {
            options!(
                seconds,
                [5, 10, 15, 30, 45, 60, 90, 120].map(|n| (n, format!("{n} s")))
            );
        }
        "Codec" => {
            options!(codec, engine::CODECS.into_iter().enumerate());
        }
        "Encoder" => {
            options!(encoder, engine::ENCODERS.into_iter().enumerate());
        }
        "Quality" => {
            for (label, height, fps, mbps) in [
                ("Eco", 720, 30, 5),
                ("Balanced", 1080, 60, 10),
                ("High", 1440, 60, 20),
                ("Ultra", 0, 60, 50),
            ] {
                list.push((
                    label.into(),
                    (c.height, c.fps, c.mbps) == (height, fps, mbps),
                    Config {
                        height,
                        fps,
                        mbps,
                        ..c.clone()
                    },
                ));
            }
        }
        _ => {}
    }
    list
}
fn short(s: &str, n: usize) -> String {
    if s.chars().count() > n {
        format!("{}…", s.chars().take(n - 1).collect::<String>())
    } else {
        s.into()
    }
}
impl Render for Still {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = cx.theme().clone();
        let overlay = self.overlay();
        let home = self.page == Page::Home || overlay;
        self.shape
            .sync(if overlay { Page::Home } else { self.page }, window, cx);
        let keyboard = window.last_input_was_keyboard();
        let width = window.viewport_size().width / window.rem_size();
        let dense = width < 19.;
        let show_status = width >= 24. || (!dense && !self.state.recording);
        let head = if home {
            row()
                .flex_1()
                .min_w_0()
                .h_full()
                .child(self.brand(show_status, cx))
                .child(
                    div()
                        .flex()
                        .gap_0p5()
                        .child(
                            Button::new("folder")
                                .ghost()
                                .icon(I::Folder)
                                .tooltip("Open recordings")
                                .accessibility_label("Open recordings")
                                .on_click(
                                    cx.listener(|this, _, _, cx| this.event(Event::Folder, cx)),
                                ),
                        )
                        .when(self.state.recording, |v| {
                            v.child(self.nav(Page::Discard, I::Trash, "Discard recording", cx))
                        })
                        .child(self.nav(Page::Settings, I::Settings, "Settings", cx)),
                )
        } else {
            div()
                .flex()
                .flex_1()
                .h_full()
                .items_center()
                .gap_2()
                .child(self.nav(
                    if let Page::Manual(name) = self.page {
                        Page::Options(name)
                    } else if matches!(self.page, Page::Games | Page::Displays | Page::Windows) {
                        Page::Sources
                    } else if self.page == Page::Shortcuts
                        || (self.page == Page::Mixer && !self.from_home)
                        || (matches!(self.page, Page::Options(_)) && !self.from_home)
                    {
                        Page::Settings
                    } else {
                        Page::Home
                    },
                    I::ArrowLeft,
                    "Back",
                    cx,
                ))
                .child(
                    div()
                        .flex()
                        .flex_1()
                        .h_full()
                        .items_center()
                        .font_weight(FontWeight::SEMIBOLD)
                        .window_control_area(WindowControlArea::Drag)
                        .child(match self.page {
                            Page::Sources => "Capture source",
                            Page::Games => "Choose a game",
                            Page::Displays => "Choose a display",
                            Page::Windows => "Choose a window",
                            Page::Mixer => "Audio mixer",
                            Page::Shortcuts => "Keyboard shortcuts",
                            Page::Options(name) => name,
                            Page::Manual(name) => name,
                            Page::Discard => "Discard recording?",
                            _ => "Settings",
                        }),
                )
        };
        let head = row()
            .h(px(54.))
            .flex_none()
            .gap_1p5()
            .child(head)
            .when(home, |v| v.child(home::divider(cx)))
            .child(
                Button::new("minimize")
                    .ghost()
                    .icon(I::Minus)
                    .accessibility_label("Minimize")
                    .tooltip("Minimize")
                    .on_click(|_, window, _| window.minimize_window()),
            )
            .child(
                Button::new("close")
                    .ghost()
                    .icon(I::X)
                    .accessibility_label("Close")
                    .tooltip(if self.desktop.is_some() {
                        "Close to tray"
                    } else {
                        "Close"
                    })
                    .on_click(|_, window, _| layout::close(window)),
            );
        let body =
            match if overlay { Page::Home } else { self.page } {
                Page::Home => self.home(width, keyboard, cx),
                Page::Settings => self.settings(dense, keyboard, cx),
                Page::Options(name) => self.options(name, cx),
                Page::Manual(name) => self.manual(name, cx),
                Page::Shortcuts => self.shortcuts(cx),
                Page::Mixer => self.mixer_page(keyboard, cx),
                Page::Sources => self.source_types(cx),
                Page::Games | Page::Displays | Page::Windows => self.source_list(cx),
                Page::Discard => stack()
                    .gap_3()
                    .child("Delete this recording permanently?")
                    .child(
                        stack()
                            .gap_2()
                            .child(Button::new("keep").label("Keep recording").on_click(
                                cx.listener(|this, _, _, cx| {
                                    this.page = Page::Home;
                                    cx.notify()
                                }),
                            ))
                            .child(
                                Button::new("delete")
                                    .danger()
                                    .label("Discard recording")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.action(Action::Discard);
                                        this.page = Page::Home;
                                        cx.notify()
                                    })),
                            ),
                    ),
            };
        let content = div().flex_1().min_h_0().child(body).child(div().h_4());
        let scroll = if self.page == Page::Settings {
            content
                .id("preferences")
                .overflow_y_scroll()
                .into_any_element()
        } else {
            content
                .overflow_y_scrollbar()
                .id(match if overlay { Page::Home } else { self.page } {
                    Page::Sources => "source-list",
                    Page::Games => "games",
                    Page::Displays => "displays",
                    Page::Windows => "windows",
                    Page::Shortcuts => "shortcuts",
                    Page::Mixer => "mixer",
                    Page::Home => "home",
                    Page::Settings => unreachable!(),
                    Page::Manual(_) => "manual-body",
                    Page::Options(n) => n,
                    Page::Discard => "discard-body",
                })
                .into_any_element()
        };

        let layout = stack()
            .size_full()
            .max_w(rems(34.))
            .bg(t.background)
            .text_color(t.foreground)
            .text_sm()
            .when_else(dense, |v| v.px_2(), |v| v.px_5())
            .child(head)
            .when(home && !show_status, |v| {
                v.child(div().flex().child(self.status(cx)))
            })
            .child(scroll)
            .when(self.page == Page::Settings, |v| {
                v.child(self.update_footer(cx))
            })
            .when(
                !self.note.is_empty()
                    && self.page != Page::Home
                    && self.error
                    && self.note == "Cannot save preferences",
                |v| {
                    v.child(
                        div()
                            .text_xs()
                            .text_color(t.danger)
                            .child(self.note.clone()),
                    )
                },
            );
        #[cfg(debug_assertions)]
        let layout = if self.fixture.is_some() {
            layout.child(self.toggle(cx))
        } else {
            layout
        };
        div()
            .flex()
            .size_full()
            .bg(t.background)
            .justify_center()
            .when(self.editor.is_none(), |v| v.track_focus(&self.root_focus))
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                if event.keystroke.key == "escape" && matches!(this.page, Page::Manual(_)) {
                    this.close_manual(window, cx);
                    cx.stop_propagation();
                } else if event.keystroke.key == "escape" && this.overlay() {
                    this.dismiss_popup(window, cx);
                    cx.stop_propagation();
                } else {
                    this.shortcut_key(event, window, cx)
                }
            }))
            .relative()
            .child(layout)
            .when(self.page == Page::Home && !self.note.is_empty(), |v| {
                v.child(
                    row()
                        .absolute()
                        .top(px(61.))
                        .left_6()
                        .right_6()
                        .py_2()
                        .px_3()
                        .rounded_lg()
                        .bg(t.secondary)
                        .border_1()
                        .border_color(t.border)
                        .occlude()
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_sm()
                                .text_color(if self.error { t.danger } else { t.foreground })
                                .child(self.note.clone()),
                        )
                        .child(
                            Button::new("dismiss-message")
                                .ghost()
                                .small()
                                .icon(I::X)
                                .accessibility_label("Dismiss message")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.note("", false);
                                    cx.notify()
                                })),
                        ),
                )
            })
            .when(overlay, |v| v.child(self.popup(cx)))
    }
}
struct Notice(String, bool);
impl Render for Notice {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = cx.theme();
        div()
            .size_full()
            .flex()
            .items_center()
            .gap_3()
            .px_4()
            .border_1()
            .border_color(t.border)
            .bg(t.background)
            .text_color(t.foreground)
            .text_sm()
            .child(
                Icon::new(if self.1 { I::CircleAlert } else { I::Check }).text_color(if self.1 {
                    t.danger
                } else {
                    t.success
                }),
            )
            .child(short(&self.0, 66))
    }
}
fn notify(message: String, error: bool, cx: &mut App) {
    let Some(display) = cx.primary_display() else {
        return;
    };
    let screen = display.bounds();
    let bounds = Bounds::new(
        point(screen.right() - px(334.), screen.bottom() - px(136.)),
        size(px(312.), px(64.)),
    );
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        kind: WindowKind::PopUp,
        focus: false,
        titlebar: None,
        is_resizable: false,
        is_minimizable: false,
        ..Default::default()
    };
    if let Ok(handle) = cx.open_window(options, |_, cx| cx.new(|_| Notice(message, error))) {
        source::exclude_ui();
        cx.spawn(async move |cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(if error {
                    4000
                } else {
                    2100
                }))
                .await;
            let _ = handle.update(cx, |_, w, _| w.remove_window());
        })
        .detach();
    }
}
fn show(view: &Entity<Still>, cx: &mut App) {
    if let Some(w) = cx
        .windows()
        .into_iter()
        .find(|w| !w.root_entity_type_name().ends_with("Notice"))
    {
        let _ = w.update(cx, |_, window, _| window.activate_window());
        return;
    }
    let bounds = Bounds::centered(None, layout::home_size(), cx);
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        is_resizable: false,
        icon: Some(desktop::window_icon()),
        titlebar: Some(TitlebarOptions {
            title: Some("Still".into()),
            appears_transparent: true,
            ..Default::default()
        }),
        ..Default::default()
    };
    gpui_kit::open_window(options, cx, |window, cx| {
        view.read(cx).root_focus.clone().focus(window, cx);
        let owner = view.downgrade();
        window.on_window_should_close(cx, move |window, cx| {
            let _ = owner.update(cx, |this, cx| {
                this.binding = None;
                this.shape = Default::default();
                if this.page == Page::Mixer {
                    this.close_mixer(window, cx);
                    this.page = if this.from_home {
                        Page::Home
                    } else {
                        Page::Settings
                    };
                }
                if this.overlay() {
                    this.editor = None;
                    this.page = Page::Home;
                }
            });
            true
        });
        view.clone()
    })
    .expect("Could not open Still");
    #[cfg(debug_assertions)]
    if view.read(cx).fixture.is_some() {
        return;
    }
    source::exclude_ui();
}
fn main() {
    #[cfg(debug_assertions)]
    if std::env::args().any(|a| a == "--break-ui") {
        stress::run();
        return;
    }
    let Ok(_instance) = engine::instance() else {
        unsafe {
            use windows_sys::{Win32::UI::WindowsAndMessaging::*, core::w};
            let hwnd = FindWindowW(std::ptr::null(), w!("Still"));
            if !hwnd.is_null() {
                ShowWindow(hwnd, SW_RESTORE);
                SetForegroundWindow(hwnd);
            } else {
                MessageBoxW(
                    std::ptr::null_mut(),
                    w!(
                        "Check the system tray for Still. If it is closed, check write access to Local AppData."
                    ),
                    w!("Still"),
                    MB_OK | MB_ICONINFORMATION,
                );
            }
        }
        return;
    };
    gpui_kit::application()
        .with_assets(assets::AllAssets)
        .with_quit_mode(QuitMode::Explicit)
        .run(|cx| {
            gpui_kit::init(cx);
            cx.text_system()
                .add_fonts(vec![std::borrow::Cow::Borrowed(include_bytes!(
                    "../assets/Inter.ttf"
                ))])
                .unwrap();
            let c = Config::load();
            theme(c.light, cx);
            let (events, rx) = async_channel::unbounded();
            let (tx, commands) = mpsc::channel();
            let send = events.clone();
            std::thread::spawn(move || engine::worker(commands, send));
            let list = source::sources();
            let source = list
                .iter()
                .find(|s| s.label == c.monitor && s.filter.starts_with("hmonitor"))
                .or(list.first())
                .cloned()
                .unwrap_or_else(source::missing);
            let desktop = desktop::setup(events.clone(), &c.shortcuts).ok();
            if desktop.is_none() {
                cx.set_quit_mode(QuitMode::LastWindowClosed);
            }
            let view = cx.new(|cx| Still {
                root_focus: cx.focus_handle(),
                shape: Default::default(),
                advanced: false,
                update: update::startup(events.clone()),
                binding: None,
                mixer: Default::default(),
                editor: None,
                from_home: false,
                #[cfg(debug_assertions)]
                fixture: None,
                page: Page::Home,
                c,
                source,
                list,
                source_page: 0,
                tx,
                events,
                state: State::default(),
                note: String::new(),
                error: false,
                desktop,
                pending: false,
                selecting_region: false,
            });
            if view.read(cx).desktop.is_none() || !std::env::args().any(|arg| arg == "--tray") {
                show(&view, cx);
            }
            cx.spawn(async move |cx| {
                while let Ok(e) = rx.recv().await {
                    cx.update(|cx| match e {
                        Event::Exit => cx.quit(),
                        Event::Show => show(&view, cx),
                        _ => {
                            if let Event::Note(n) | Event::Error(n) = &e
                                && view.read(cx).c.notifications
                                && cx.active_window().is_none()
                            {
                                notify(n.clone(), matches!(e, Event::Error(_)), cx);
                            }
                            view.update(cx, |this, cx| this.event(e, cx))
                        }
                    });
                }
            })
            .detach();
        });
}
