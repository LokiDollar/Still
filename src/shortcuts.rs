use super::*;
use global_hotkey::hotkey::{Code, HotKey, Modifiers as HotMods};
use serde::{Deserialize, Serialize};

const ACTIONS: [&str; 4] = [
    "Save clip",
    "Record / stop",
    "Pause / resume",
    "Toggle replay",
];

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Bindings(Box<[Option<String>; 4]>);

impl Default for Bindings {
    fn default() -> Self {
        Self(Box::new([
            Some("Alt + F8".into()),
            Some("Alt + F10".into()),
            None,
            None,
        ]))
    }
}

impl Bindings {
    pub fn label(&self, i: usize) -> &str {
        self.0[i].as_deref().unwrap_or("Unassigned")
    }

    pub fn key(&self, i: usize) -> Result<Option<HotKey>, String> {
        let Some(label) = &self.0[i] else {
            return Ok(None);
        };
        let key = label
            .replace("Win + ", "Super + ")
            .parse::<HotKey>()
            .map_err(|_| "Choose a letter, number or function key.".to_string())?;
        if key.key == Code::F12 || (key.key == Code::F4 && key.mods == HotMods::ALT) {
            return Err(format!("{label} is reserved by Windows."));
        }
        if !key
            .mods
            .intersects(HotMods::CONTROL | HotMods::ALT | HotMods::SUPER)
            && !matches!(key.key.to_string().strip_prefix('F'), Some(n) if n.parse::<u8>().is_ok())
        {
            return Err("Include Ctrl, Alt or Win with a letter or number.".into());
        }
        Ok(Some(key))
    }

    pub fn check_duplicate(&self, i: usize, key: HotKey) -> Result<(), String> {
        for (j, name) in ACTIONS.iter().enumerate() {
            if i != j && self.key(j) == Ok(Some(key)) {
                return Err(format!("{} is assigned to {name}.", self.label(i)));
            }
        }
        Ok(())
    }
}

fn chord(m: Modifiers, key: &str) -> String {
    let mut label = String::new();
    for (on, name) in [
        (m.control, "Ctrl"),
        (m.alt, "Alt"),
        (m.shift, "Shift"),
        (m.platform, "Win"),
    ] {
        if on {
            label.push_str(name);
            label.push_str(" + ");
        }
    }
    label.push_str(&key.to_ascii_uppercase());
    label
}

impl Still {
    fn apply_shortcuts(
        &mut self,
        bindings: Bindings,
        changed: Option<usize>,
        cx: &mut Context<Self>,
    ) {
        let mut next = self.c.clone();
        next.shortcuts = bindings;
        let result = match &self.desktop {
            Some(desktop) => desktop.update_keys(&next, changed),
            #[cfg(debug_assertions)]
            None if self.fixture.is_some() => (0..4).try_for_each(|i| {
                if let Some(key) = next.shortcuts.key(i)? {
                    next.shortcuts.check_duplicate(i, key)?;
                }
                Ok(())
            }),
            None => Err("Global shortcuts are unavailable.".into()),
        };
        match result {
            Ok(()) => {
                self.c = next;
                self.binding = None;
                self.note("", false);
            }
            Err(message) => self.note(message, true),
        }
        cx.notify();
    }

    // Windows routes registered combinations directly to the global handler.
    pub(super) fn shortcut_action(&mut self, action: Action, cx: &mut Context<Self>) {
        let index = match action {
            Action::Clip => Some(0),
            Action::Record => Some(1),
            Action::Pause => Some(2),
            Action::Replay(_) => Some(3),
            _ => None,
        };
        if self.page == Page::Shortcuts
            && cx.active_window().is_some()
            && let (Some(edit), Some(i)) = (self.binding, index)
        {
            if edit == i {
                self.binding = None;
                self.note("", false);
            } else {
                self.note(
                    format!(
                        "{} is assigned to {}.",
                        self.c.shortcuts.label(i),
                        ACTIONS[i]
                    ),
                    true,
                );
            }
            cx.notify();
            return;
        }
        self.action(action);
    }

    pub(super) fn shortcut_key(
        &mut self,
        e: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(i) = self.binding else { return };
        if self.page != Page::Shortcuts {
            return;
        }
        cx.stop_propagation();
        window.prevent_default();
        if e.is_held {
            return;
        }
        let key = e.keystroke.key.as_str();
        let mut bindings = self.c.shortcuts.clone();
        match key {
            "escape" => {
                self.binding = None;
                self.note("", false);
                cx.notify();
                return;
            }
            "backspace" | "delete" => bindings.0[i] = None,
            _ => {
                let mods = self
                    .desktop
                    .as_ref()
                    .map(|d| d.modifiers)
                    .unwrap_or_default()
                    | e.keystroke.modifiers;
                bindings.0[i] = Some(chord(mods, key));
            }
        }
        self.apply_shortcuts(bindings, Some(i), cx);
    }

    pub(super) fn shortcuts(&self, cx: &mut Context<Self>) -> Div {
        let mut body = stack().gap_2();
        let muted = cx.theme().muted_foreground;
        let danger = cx.theme().danger;
        if self.error && self.note != "Cannot save preferences" {
            body = body.child(div().text_xs().text_color(danger).child(self.note.clone()));
        }
        for (i, name) in ACTIONS.into_iter().enumerate() {
            let editing = self.binding == Some(i);
            let label = self.c.shortcuts.label(i);
            let assigned = self.c.shortcuts.0[i].is_some();
            let conflict = assigned && self.desktop.as_ref().is_some_and(|d| !d.registered(i));
            body = body.child(
                row()
                    .flex_wrap()
                    .child(stack().child(name).when(conflict, |v| {
                        v.child(div().text_xs().text_color(danger).child("Unavailable"))
                    }))
                    .child(
                        row()
                            .gap_1()
                            .child(
                                Button::new(("shortcut", i))
                                    .secondary()
                                    .when(editing, |b| b.primary())
                                    .label(if editing { "Press keys..." } else { label }.to_owned())
                                    .accessibility_label(format!("Change {name}, {label}"))
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.binding = (!editing).then_some(i);
                                        if let Some(d) = &mut this.desktop {
                                            d.modifiers = Modifiers::default();
                                        }
                                        this.root_focus.focus(window, cx);
                                        this.note("", false);
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new(("clear-shortcut", i))
                                    .ghost()
                                    .small()
                                    .icon(I::X)
                                    .disabled(!assigned && !editing)
                                    .accessibility_label(if editing {
                                        format!("Cancel editing {name}")
                                    } else {
                                        format!("Clear {name}")
                                    })
                                    .tooltip(if editing { "Cancel" } else { "Clear shortcut" })
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if editing {
                                            this.binding = None;
                                            this.note("", false);
                                            cx.notify();
                                        } else {
                                            let mut bindings = this.c.shortcuts.clone();
                                            bindings.0[i] = None;
                                            this.apply_shortcuts(bindings, Some(i), cx);
                                        }
                                    })),
                            ),
                    ),
            );
            if editing {
                let Some(desktop) = &self.desktop else {
                    continue;
                };
                let m = desktop.modifiers;
                let mut buttons = div().flex().flex_wrap().gap_1();
                for (name, flag) in [
                    ("Ctrl", Modifiers::control()),
                    ("Alt", Modifiers::alt()),
                    ("Shift", Modifiers::shift()),
                    ("Win", Modifiers::windows()),
                ] {
                    buttons = buttons.child(
                        Button::new(name)
                            .small()
                            .label(name)
                            .when_else(m & flag == flag, |b| b.primary(), |b| b.secondary())
                            .on_click(cx.listener(move |this, _, window, cx| {
                                if let Some(d) = &mut this.desktop {
                                    d.modifiers ^= flag;
                                }
                                this.root_focus.focus(window, cx);
                                cx.notify();
                            })),
                    );
                }
                let hint =
                    "Hold or select modifiers, then press a key. Esc cancels. Backspace clears.";
                body = body
                    .child(buttons)
                    .child(div().text_xs().text_color(muted).child(hint));
            }
        }
        body.child(
            Button::new("restore-shortcuts")
                .ghost()
                .label("Restore defaults")
                .on_click(cx.listener(|this, _, _, cx| {
                    this.binding = None;
                    this.apply_shortcuts(Bindings::default(), None, cx);
                })),
        )
        .child(
            div()
                .text_xs()
                .text_color(muted)
                .child("Shortcuts work while Still is in the tray."),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{Bindings, Code, HotKey, HotMods, Modifiers, chord};

    #[test]
    fn defaults_and_roundtrip() {
        let mut b = Bindings::default();
        assert_eq!(
            b.key(0).unwrap(),
            Some(HotKey::new(Some(HotMods::ALT), Code::F8))
        );
        assert_eq!(
            b.key(1).unwrap(),
            Some(HotKey::new(Some(HotMods::ALT), Code::F10))
        );
        assert_eq!(b.key(2).unwrap(), None);
        assert_eq!(b.key(3).unwrap(), None);
        b.0[2] = Some(chord(
            Modifiers {
                control: true,
                alt: true,
                shift: true,
                platform: true,
                ..Default::default()
            },
            "j",
        ));
        assert_eq!(
            b.key(2).unwrap(),
            Some(HotKey::new(
                Some(HotMods::CONTROL | HotMods::ALT | HotMods::SHIFT | HotMods::SUPER),
                Code::KeyJ
            ))
        );
        assert_eq!(
            serde_json::from_str::<Bindings>(&serde_json::to_string(&b).unwrap()).unwrap(),
            b
        );
    }

    #[test]
    fn reject_duplicates_reserved_and_typing_keys() {
        let mut b = Bindings::default();
        b.0[1] = Some("alt+f8".into());
        assert!(b.check_duplicate(1, b.key(1).unwrap().unwrap()).is_err());
        for label in ["F12", "Alt + F4", "Shift + A", "3", "Ctrl +"] {
            b.0[1] = Some(label.into());
            assert!(b.key(1).is_err(), "{label}");
        }
    }
}
