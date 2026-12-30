use super::*;
use crate::source::Source;
pub fn enabled() -> bool {
    std::env::args().any(|a| a == "--break-ui")
}
pub(super) fn fixture(which: usize) -> Vec<Source> {
    let names = [
        "Q3 Board Deck — FINAL (revised) v12 [approved by legal].pdf — Aleksandra Wiśniewska-Kowalczyk",
        "J",
        "Đặng Thị Ngọc Hân • 直播演示 • 👩🏽‍💻",
        "تقرير التصميم — ١٢٣",
        "IMG_20250914_183022_HDR_portrait_edited_edited.HEIC",
        "Shared screen",
        "Shared screen",
        "<b>Review</b> &amp; notes",
        "東京都千代田区丸の内プロジェクト工程表と進捗状況についてのご報告",
    ];
    let count = [3, names.len(), 0, 1, 1000][which];
    (0..count)
        .map(|i| Source {
            display_id: None,
            label: match which {
                0 => ["Display 1 · 1920 × 1080", "Notes", "Design review"][i].into(),
                3 => "J".into(),
                4 => format!("Meeting notes — Project archive {i:04}.pdf"),
                _ => names[i].into(),
            },
            width: 1920,
            height: 1080,
            filter: if which == 0 && i == 0 {
                "hmonitor=1".into()
            } else {
                format!("hwnd={}", i + 1)
            },
        })
        .collect()
}
impl Still {
    fn set_data(&mut self, n: usize) {
        self.fixture = Some(n);
        self.source_page = 0;
        self.list = fixture(n);
        self.source = self.list.first().cloned().unwrap_or_else(source::missing);
        self.state = State::default();
        self.error = false;
        self.note.clear();
        self.c = Config {
            light: self.c.light,
            ..Default::default()
        };
        if n == 1 {
            self.c.fps = 120;
            self.c.mbps = 100;
            self.c.height = 4320;
            self.c.seconds = 300;
            self.c.encoder = 4;
            self.c.mic = true;
            self.note("Unable to write the recording to the destination folder. Check available disk space and folder permissions.",true);
        }
        if n == 3 {
            self.c.seconds = 1;
            self.c.mbps = 1;
            self.c.fps = 1;
        }
        if !matches!(self.page, Page::Sources | Page::Settings) {
            self.page = Page::Home
        }
    }
    pub(super) fn toggle(&self, cx: &mut Context<Self>) -> Div {
        let mut strip = div()
            .flex()
            .flex_wrap()
            .justify_center()
            .items_center()
            .rounded_md()
            .bg(cx.theme().secondary);
        for (i, name) in ["Demo data", "Worst case", "Empty", "One", "1,000"]
            .iter()
            .copied()
            .enumerate()
        {
            strip = strip.child(
                Button::new(("fixture", i))
                    .xsmall()
                    .compact()
                    .label(name)
                    .when_else(self.fixture == Some(i), |b| b.primary(), |b| b.ghost())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.set_data(i);
                        cx.notify()
                    })),
            );
        }
        strip.child(
            Button::new("live")
                .ghost()
                .xsmall()
                .compact()
                .label("Live")
                .on_click(cx.listener(|this, _, _, cx| {
                    this.state = if this.state.active {
                        State::default()
                    } else {
                        State {
                            active: true,
                            replay: true,
                            recording: true,
                            paused: false,
                            elapsed: 3600 * 1284 + 3599,
                            buffered: 300,
                        }
                    };
                    this.page = Page::Home;
                    cx.notify()
                })),
        )
    }
}
pub fn run() {
    gpui_kit::application()
        .with_assets(assets::AllAssets)
        .run(|cx| {
            gpui_kit::init(cx);
            cx.text_system()
                .add_fonts(vec![std::borrow::Cow::Borrowed(include_bytes!(
                    "../assets/Inter.ttf"
                ))])
                .unwrap();
            let light = std::env::args().any(|a| a == "--light");
            theme(light, cx);
            if std::env::args().any(|a| a == "--zoom") {
                Theme::update(cx, |t| t.font_size = px(32.));
            }
            let view = cx.new(|cx| Still {
                root_focus: cx.focus_handle(),
                shape: Default::default(),
                update: Default::default(),
                binding: None,
                mixer: Default::default(),
                page: Page::Home,
                editor: None,
                fixture: Some(0),
                from_home: false,
                c: Config {
                    light,
                    ..Default::default()
                },
                source: source::missing(),
                list: Vec::new(),
                source_page: 0,
                state: State::default(),
                tx: engine::Commands::channel().0,
                events: async_channel::unbounded().0,
                note: String::new(),
                error: false,
                desktop: None,
                pending: false,
                selecting_region: false,
            });
            view.update(cx, |this, _| {
                this.set_data(if std::env::args().any(|a| a == "--worst") {
                    1
                } else {
                    0
                });
            });
            let width = std::env::var("STILL_WIDTH")
                .ok()
                .and_then(|n| n.parse().ok())
                .unwrap_or(512.);
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                    None,
                    size(px(width), px(if width < 380. { 520. } else { 468. })),
                    cx,
                ))),
                is_resizable: false,
                icon: Some(desktop::window_icon()),
                titlebar: Some(TitlebarOptions {
                    title: Some("Still · UI lab".into()),
                    appears_transparent: true,
                    ..Default::default()
                }),
                ..Default::default()
            };
            gpui_kit::open_window(options, cx, |window, cx| {
                view.read(cx).root_focus.clone().focus(window, cx);
                view
            })
            .unwrap();
        });
}
