#![windows_subsystem = "windows"]
mod audio;
mod buffer;
mod desktop;
mod engine;
mod home;
mod lifetime;
mod manual;
mod source;
#[cfg(debug_assertions)]
mod stress;
use engine::{Action, Config, Event, Notify, State};
use gpui_kit::assets::IconName as I;
use gpui_kit::{
    component::{
        ActiveTheme, Disableable, Icon, Sizable, Theme, ThemeMode,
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
    Discard,
}
struct Still {
    root_focus: FocusHandle,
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
}
fn row() -> Div {
    div().flex().items_center().justify_between().gap_2()
}
fn stack() -> Div {
    div().flex().flex_col()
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
            t.background.l = 0.088;
            t.background.s = 0.065;
            t.background.h = 0.65;
            t.secondary.l = 0.145;
            t.secondary.h = 0.68;
            t.secondary.s = 0.085;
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
        if self.fixture.is_some() {
            return;
        }
        self.list = source::sources();
    }
    fn action(&mut self, a: Action) {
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
            Action::Clip(_) if !self.state.replay => {
                self.note("Enable replay first", true);
                return;
            }
            _ => a,
        };
        self.note("", false);
        if matches!(a, Action::Start(..)) {
            self.pending = true;
        }
        if matches!(a, Action::Clip(_)) || (matches!(a, Action::Record) && self.state.recording) {
            self.note("Saving…", false)
        }
        let _ = self.tx.send(a);
    }
    fn event(&mut self, e: Event, cx: &mut Context<Self>) {
        match e {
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
            Event::Key(a) => self.action(a),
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
            Event::Region(Some(s)) if !self.state.active => {
                self.source = s;
                self.page = Page::Home;
            }
            _ => {}
        }
        cx.notify()
    }
    fn nav(&self, page: Page, icon: I, label: &'static str, cx: &mut Context<Self>) -> Button {
        Button::new(label)
            .ghost()
            .icon(icon)
            .tooltip(label)
            .accessibility_label(label)
            .on_click(cx.listener(move |this, _, _, cx| {
                this.editor = None;
                this.page = page;
                cx.notify();
            }))
    }
    fn settings(&self, dense: bool, cx: &mut Context<Self>) -> Div {
        let mut body = stack().gap_1();
        for name in [
            "Appearance",
            "Resolution",
            "Frame rate",
            "Quality",
            "Bitrate",
            "Codec",
            "Encoder",
            "Include cursor",
            "Replay length",
            "Notifications",
        ] {
            let current = choices(name, &self.c)
                .into_iter()
                .find(|e| e.1)
                .map(|e| e.0)
                .unwrap_or_else(|| match name {
                    "Bitrate" => format!("{} Mbps", self.c.mbps),
                    "Resolution" => format!("Up to {}p", self.c.height),
                    "Frame rate" => format!("{} fps", self.c.fps),
                    "Replay length" => format!("{} s", self.c.seconds),
                    _ => "Custom".into(),
                });
            let disabled = (self.state.active || self.pending)
                && !matches!(name, "Appearance" | "Notifications");
            body = body.child(
                Button::new(name)
                    .ghost()
                    .when_else(dense, |b| b.h_16(), |b| b.h_8())
                    .disabled(disabled)
                    .accessibility_label(format!("{name} {current}"))
                    .child(
                        row()
                            .when(dense, |v| v.flex_col().gap_0())
                            .w_full()
                            .text_sm()
                            .child(name)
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
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.from_home = false;
                        this.page = Page::Options(name);
                        cx.notify()
                    })),
            );
        }
        body.child(
            div()
                .text_xs()
                .text_color(cx.theme().muted_foreground)
                .pt_2()
                .child(if self.state.active {
                    "Stop capture to change video settings."
                } else {
                    "Alt + F9   Record / stop      ·      Alt + F11   Pause / resume"
                }),
        )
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
            view = view.child(
                Button::new(("option", i))
                    .ghost()
                    .label(label)
                    .when(checked, |b| b.secondary().icon(I::Check))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if this.state.active && !matches!(name, "Appearance" | "Notifications") {
                            this.page = if this.from_home {
                                Page::Home
                            } else {
                                Page::Settings
                            };
                            cx.notify();
                            return;
                        }
                        this.c = value.clone();
                        if name == "Appearance" {
                            theme(this.c.light, cx);
                        }
                        if this.c.save().is_err() {
                            this.note("Cannot save preferences", true);
                        } else {
                            this.note("", false);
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
            view=view.child(div().text_xs().text_color(cx.theme().muted_foreground).child("The 128 MB memory limit can shorten long clips. Alt + F8 and Alt + F10 always request 15 and 30 seconds."));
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
                [3, 5, 8, 10, 15, 20, 30, 50, 75, 100].map(|n| (n, format!("{n} Mbps")))
            );
        }
        "Replay length" => {
            options!(
                seconds,
                [15, 30, 45, 60, 90, 120].map(|n| (n, format!("{n} s")))
            );
        }
        "Codec" => {
            options!(codec, engine::CODECS.into_iter().enumerate());
        }
        "Encoder" => {
            options!(encoder, engine::ENCODERS.into_iter().enumerate());
        }
        "Include cursor" => {
            options!(cursor, [(true, "Yes"), (false, "No")]);
        }
        "Notifications" => {
            options!(notifications, [(true, "On"), (false, "Off")]);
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
        let width = window.viewport_size().width / window.rem_size();
        let dense = width < 19.;
        let head = if self.page == Page::Home {
            row()
                .flex_wrap()
                .child(
                    div()
                        .flex()
                        .gap_2()
                        .items_center()
                        .text_lg()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(Icon::new(I::RotateCcw).text_color(t.primary))
                        .child("Still")
                        .when(!dense && !(width < 24. && self.state.recording), |v| {
                            v.child(self.status(cx))
                        }),
                )
                .child(
                    div()
                        .flex()
                        .gap_1()
                        .child(
                            Button::new("folder")
                                .ghost()
                                .icon(I::Folder)
                                .tooltip("Open recordings")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.event(Event::Folder, cx);
                                })),
                        )
                        .when(self.state.recording, |v| {
                            v.child(self.nav(Page::Discard, I::Trash, "Discard recording", cx))
                        })
                        .child(self.nav(Page::Settings, I::Settings, "Settings", cx)),
                )
        } else {
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(self.nav(
                    if let Page::Manual(name) = self.page {
                        Page::Options(name)
                    } else if matches!(self.page, Page::Options(_)) && !self.from_home {
                        Page::Settings
                    } else {
                        Page::Home
                    },
                    I::ArrowLeft,
                    "Back",
                    cx,
                ))
                .child(match self.page {
                    Page::Sources => "Capture source",
                    Page::Options(name) => name,
                    Page::Manual(name) => name,
                    Page::Discard => "Discard recording?",
                    _ => "Settings",
                })
        };
        let body = match self.page {
            Page::Home => self.home(width, cx),
            Page::Settings => self.settings(dense, cx),
            Page::Options(name) => self.options(name, cx),
            Page::Manual(name) => self.manual(name, cx),
            Page::Sources => {
                let mut view = stack().gap_1().child(
                    Button::new("region")
                        .icon(I::Scan)
                        .label("Select a region")
                        .on_click(cx.listener(|this, _, _, _| {
                            #[cfg(debug_assertions)]
                            if this.fixture.is_some() {
                                return;
                            }
                            let tx = this.events.clone();
                            std::thread::spawn(move || {
                                let _ = tx.try_send(Event::Region(source::region()));
                            });
                        })),
                );
                const PAGE_SIZE: usize = 8;
                let pages = self.list.len().div_ceil(PAGE_SIZE);
                if pages > 1 {
                    view = view.child(
                        row()
                            .child(
                                Button::new("previous")
                                    .icon(I::ChevronLeft)
                                    .disabled(self.source_page == 0)
                                    .tooltip("Previous sources")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.source_page = this.source_page.saturating_sub(1);
                                        cx.notify()
                                    })),
                            )
                            .child(div().text_xs().child(format!(
                                "{} / {}",
                                self.source_page + 1,
                                pages
                            )))
                            .child(
                                Button::new("next")
                                    .icon(I::ChevronRight)
                                    .disabled(self.source_page + 1 >= pages)
                                    .tooltip("Next sources")
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.source_page = (this.source_page + 1).min(pages - 1);
                                        cx.notify()
                                    })),
                            ),
                    );
                }
                for (i, s) in self
                    .list
                    .iter()
                    .enumerate()
                    .skip(self.source_page * PAGE_SIZE)
                    .take(PAGE_SIZE)
                {
                    let mut s = s.clone();
                    if self
                        .list
                        .iter()
                        .filter(|entry| entry.label == s.label)
                        .nth(1)
                        .is_some()
                    {
                        let ordinal = self.list[..=i]
                            .iter()
                            .filter(|entry| entry.label == s.label)
                            .count();
                        s.label = format!("#{ordinal}  {}", s.label);
                    }
                    view = view.child(
                        Button::new(("source", i))
                            .ghost()
                            .tooltip(s.label.clone())
                            .accessibility_label(s.label.clone())
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .w_full()
                                    .min_w_0()
                                    .child(
                                        Icon::new(if s.filter.starts_with("hwnd") {
                                            I::Video
                                        } else {
                                            I::Monitor
                                        })
                                        .small(),
                                    )
                                    .child(
                                        div().flex_1().min_w_0().truncate().child(s.label.clone()),
                                    ),
                            )
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if !this.state.active {
                                    this.source = s.clone();
                                    if s.filter.starts_with("hmonitor") {
                                        this.c.monitor = s.label.clone();
                                        let _ = this.c.save();
                                    }
                                }
                                this.page = Page::Home;
                                cx.notify()
                            })),
                    );
                }
                if self.list.is_empty() {
                    view = view.child(div().text_sm().child("No sources available."));
                }
                view
            }
            Page::Discard => {
                stack()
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
                    )
            }
        };
        let layout = stack()
            .size_full()
            .max_w(rems(34.))
            .bg(t.background)
            .text_color(t.foreground)
            .text_sm()
            .when_else(dense, |v| v.p_2().gap_2(), |v| v.px_5().py_4().gap_3())
            .child(head)
            .when(
                self.page == Page::Home && (dense || (width < 24. && self.state.recording)),
                |v| v.child(div().flex().child(self.status(cx))),
            )
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .when(
                        self.error && !self.note.is_empty() && self.page == Page::Home,
                        |v| {
                            v.child(
                                row()
                                    .mb_2()
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .text_xs()
                                            .text_color(t.danger)
                                            .child(self.note.clone()),
                                    )
                                    .child(
                                        Button::new("dismiss-error")
                                            .ghost()
                                            .small()
                                            .icon(I::X)
                                            .accessibility_label("Dismiss message")
                                            .tooltip("Dismiss")
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.note("", false);
                                                cx.notify()
                                            })),
                                    ),
                            )
                        },
                    )
                    .child(body)
                    .when(
                        !self.error && !self.note.is_empty() && self.page == Page::Home,
                        |v| {
                            v.child(
                                div()
                                    .mt_2()
                                    .text_xs()
                                    .text_color(t.muted_foreground)
                                    .child(self.note.clone()),
                            )
                        },
                    )
                    .overflow_y_scrollbar()
                    .id(match self.page {
                        Page::Sources => "source-list",
                        Page::Home => "home",
                        Page::Settings => "preferences",
                        Page::Manual(_) => "manual-body",
                        Page::Options(n) => n,
                        Page::Discard => "discard-body",
                    }),
            )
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
            .track_focus(&self.root_focus)
            .child(layout)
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
    let bounds = Bounds::centered(None, size(px(406.), px(362.)), cx);
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        window_min_size: Some(size(px(320.), px(360.))),
        icon: Some(desktop::window_icon()),
        titlebar: Some(TitlebarOptions {
            title: Some("Still".into()),
            ..Default::default()
        }),
        ..Default::default()
    };
    gpui_kit::open_window(options, cx, |window, cx| {
        view.read(cx).root_focus.clone().focus(window, cx);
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
            let desktop = desktop::setup(events.clone()).ok();
            if desktop.is_none() {
                cx.set_quit_mode(QuitMode::LastWindowClosed);
            }
            let view = cx.new(|cx| Still {
                root_focus: cx.focus_handle(),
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
