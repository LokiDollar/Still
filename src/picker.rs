use super::*;

impl Still {
    pub(super) fn source_types(&self, cx: &mut Context<Self>) -> Div {
        let mut body = stack().gap_2();
        for (label, hint, icon, page) in [
            (
                "Entire display",
                "Everything on one screen",
                I::Monitor,
                Page::Displays,
            ),
            (
                "Game",
                "A running game, windowed or fullscreen",
                I::Gamepad2,
                Page::Games,
            ),
            ("Window", "One app window", I::Video, Page::Windows),
            (
                "Region",
                "Drag to select part of a screen",
                I::Scan,
                Page::Sources,
            ),
        ] {
            body = body.child(
                Button::new(label)
                    .ghost()
                    .min_h_16()
                    .disabled(self.selecting_region || self.pending || self.state.active)
                    .accessibility_label(format!("{label}. {hint}"))
                    .child(
                        row()
                            .gap_3()
                            .w_full()
                            .child(Icon::new(icon).text_color(cx.theme().primary))
                            .child(
                                stack()
                                    .flex_1()
                                    .min_w_0()
                                    .gap_1()
                                    .child(div().text_sm().child(label))
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(cx.theme().muted_foreground)
                                            .child(hint),
                                    ),
                            )
                            .child(
                                Icon::new(I::ChevronRight)
                                    .small()
                                    .text_color(cx.theme().muted_foreground),
                            ),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if page != Page::Sources {
                            this.page = page;
                            this.refresh_sources();
                            cx.notify();
                            return;
                        }
                        #[cfg(debug_assertions)]
                        if this.fixture.is_some() {
                            return;
                        }
                        if this.selecting_region {
                            return;
                        }
                        this.selecting_region = true;
                        cx.notify();
                        let tx = this.events.clone();
                        std::thread::spawn(move || {
                            let _ = tx.try_send(Event::Region(source::region()));
                        });
                    })),
            );
        }
        body
    }

    pub(super) fn source_list(&self, cx: &mut Context<Self>) -> Div {
        let t = cx.theme().clone();
        let mut view = stack().gap_1();
        if self.page == Page::Games {
            view = view.child(div().text_xs().text_color(t.muted_foreground).px_2().pb_2()
                .child("Select the game by its window title. If Still falls back to display capture, it includes overlays and stops when you switch apps."));
        }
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
                    .child(
                        div()
                            .text_xs()
                            .child(format!("{} / {}", self.source_page + 1, pages)),
                    )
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
                    .h_11()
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
                                Icon::new(if game::is_game(&s) {
                                    I::Gamepad2
                                } else if s.filter.starts_with("hwnd") {
                                    I::Video
                                } else {
                                    I::Monitor
                                })
                                .small(),
                            )
                            .child(div().flex_1().min_w_0().truncate().child(s.label.clone()))
                            .when(s.filter == self.source.filter, |v| {
                                v.child(Icon::new(I::Check).small().text_color(t.primary))
                            }),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if !this.state.active && !this.pending {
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
            let message = match self.page {
                Page::Games => "Open or restore your game, then refresh.",
                Page::Windows => "Open or restore a window, then refresh.",
                _ => "No displays found.",
            };
            view = view.child(div().p_2().text_color(t.muted_foreground).child(message));
        }
        view.child(
            Button::new("refresh")
                .ghost()
                .icon(I::RotateCcw)
                .label("Refresh")
                .on_click(cx.listener(|this, _, _, cx| {
                    this.refresh_sources();
                    cx.notify()
                })),
        )
    }
}
