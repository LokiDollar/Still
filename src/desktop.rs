use crate::{
    engine::{Action, Config, Event, Notify},
    shortcuts::Bindings,
};
use global_hotkey::{GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState, hotkey::HotKey};
use std::sync::{Arc, Mutex};
use tray_icon::{
    Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent,
    menu::{Menu, MenuEvent, MenuItem},
};
pub struct Desktop {
    pub tray: TrayIcon,
    keys: GlobalHotKeyManager,
    active: Arc<Mutex<[Option<HotKey>; 4]>>,
    pub modifiers: gpui_kit::Modifiers,
    pub record: MenuItem,
    pub replay: MenuItem,
}
pub fn window_icon() -> std::sync::Arc<image::RgbaImage> {
    let icon = image::load_from_memory_with_format(
        include_bytes!("../assets/still.ico"),
        image::ImageFormat::Ico,
    )
    .expect("Invalid embedded Still icon");
    std::sync::Arc::new(icon.into_rgba8())
}

pub fn cue(size: u32) -> image::RgbaImage {
    image::imageops::resize(
        &*window_icon(),
        size,
        size,
        image::imageops::FilterType::Lanczos3,
    )
}

pub fn icon(active: bool, replay: bool) -> Icon {
    static CUE: std::sync::LazyLock<image::RgbaImage> = std::sync::LazyLock::new(|| cue(32));
    let mut pixels = CUE.clone();
    // Keep the replay arrow visible while the center shows capture status.
    if active || replay {
        let color = if active {
            [255, 58, 73, 255]
        } else {
            [56, 220, 164, 255]
        };
        let center = (pixels.width() - 1) as f32 / 2.;
        for (x, y, pixel) in pixels.enumerate_pixels_mut() {
            let radius = (x as f32 - center).hypot(y as f32 - center);
            if radius < 5.5 {
                *pixel = image::Rgba(if radius < 4.5 { color } else { [255; 4] });
            }
        }
    }
    Icon::from_rgba(pixels.into_raw(), 32, 32).unwrap()
}
pub fn setup(tx: Notify, bindings: &Bindings) -> anyhow::Result<Desktop> {
    let menu = Menu::new();
    let open = MenuItem::with_id("open", "Open Still", true, None);
    let record = MenuItem::with_id("record", "Start recording", true, None);
    let replay = MenuItem::with_id("replay", "Enable replay", true, None);
    let clip = MenuItem::with_id("clip", "Save replay clip", true, None);
    let folder = MenuItem::with_id("folder", "Open recordings folder", true, None);
    let quit = MenuItem::with_id("quit", "Quit Still", true, None);
    menu.append_items(&[&open, &record, &replay, &clip, &folder, &quit])?;
    let tray = TrayIconBuilder::new()
        .with_icon(icon(false, false))
        .with_menu(Box::new(menu))
        .with_menu_on_left_click(false)
        .with_tooltip("Still")
        .build()?;
    let send = tx.clone();
    MenuEvent::set_event_handler(Some(move |e: MenuEvent| {
        let _ = send.try_send(match e.id.0.as_str() {
            "record" => Event::Key(Action::Record),
            "replay" => Event::Key(Action::Replay(true)),
            "clip" => Event::Key(Action::Clip),
            "quit" => Event::Key(Action::Quit),
            "folder" => Event::Folder,
            _ => Event::Show,
        });
    }));
    let send = tx.clone();
    TrayIconEvent::set_event_handler(Some(move |e: TrayIconEvent| {
        if matches!(
            e,
            TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            }
        ) {
            let _ = send.try_send(Event::Show);
        }
    }));
    let keys = GlobalHotKeyManager::new()?;
    let mut registered = [None; 4];
    let mut conflicts = Vec::new();
    for i in 0..4 {
        match bindings.key(i) {
            Ok(Some(key)) if !registered.contains(&Some(key)) && keys.register(key).is_ok() => {
                registered[i] = Some(key)
            }
            Ok(None) => (),
            _ => conflicts.push(bindings.label(i)),
        }
    }
    if !conflicts.is_empty() {
        let _ = tx.try_send(Event::Error(format!(
            "Unavailable shortcuts: {}. Change them in Settings.",
            conflicts.join(", ")
        )));
    }
    let active = Arc::new(Mutex::new(registered));
    let dispatch = active.clone();
    GlobalHotKeyEvent::set_event_handler(Some(move |e: GlobalHotKeyEvent| {
        if e.state == HotKeyState::Pressed
            && let Some(index) = dispatch
                .lock()
                .unwrap()
                .iter()
                .position(|key| key.is_some_and(|key| key.id() == e.id))
        {
            let _ = tx.try_send(Event::Key(match index {
                0 => Action::Clip,
                1 => Action::Record,
                2 => Action::Pause,
                _ => Action::Replay(true),
            }));
        }
    }));
    Ok(Desktop {
        tray,
        keys,
        active,
        modifiers: Default::default(),
        record,
        replay,
    })
}

impl Desktop {
    pub fn registered(&self, i: usize) -> bool {
        self.active.lock().unwrap()[i].is_some()
    }

    // Reserve replacements before releasing any existing keys. Unrelated startup
    // conflicts must not block editing a working shortcut.
    pub fn update_keys(&self, config: &Config, changed: Option<usize>) -> Result<(), String> {
        let old = *self.active.lock().unwrap();
        let mut next = old;
        let mut added = Vec::new();
        let result = (|| {
            for (i, slot) in next.iter_mut().enumerate() {
                if changed.is_some_and(|index| index != i) {
                    continue;
                }
                *slot = config.shortcuts.key(i)?;
                if let Some(key) = *slot {
                    config.shortcuts.check_duplicate(i, key)?;
                    if !old.contains(slot) {
                        self.keys.register(key).map_err(|_| {
                            format!(
                                "{} is reserved or already in use.",
                                config.shortcuts.label(i)
                            )
                        })?;
                        added.push(key);
                    }
                }
            }
            config
                .save()
                .map_err(|_| "Cannot save preferences".to_string())
        })();
        if let Err(error) = result {
            for key in added {
                let _ = self.keys.unregister(key);
            }
            return Err(error);
        }
        *self.active.lock().unwrap() = next;
        for key in old.into_iter().flatten() {
            if !next.contains(&Some(key)) {
                let _ = self.keys.unregister(key);
            }
        }
        Ok(())
    }
}
