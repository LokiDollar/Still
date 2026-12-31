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
fn shell_text<const N: usize>(text: &str) -> [u16; N] {
    let mut buf = [0; N];
    let mut used = 0;
    for ch in text.chars() {
        if ch == '\0' || used + ch.len_utf16() >= N {
            break;
        }
        used += ch.encode_utf16(&mut buf[used..]).len();
    }
    buf
}

// Explorer handles desktop notifications. Fullscreen clip confirmations
// use the non-activating banner because Windows may suppress tray balloons.
pub fn notify(tray: &TrayIcon, message: &str, error: bool) -> bool {
    use windows_sys::Win32::UI::Shell::*;

    // tray-icon 0.21 allocates the builder's PID-counter ID and then the
    // native uID from the same counter. Still builds one icon on the UI thread.
    let Some(id) = tray
        .id()
        .0
        .rsplit_once('-')
        .and_then(|(_, n)| n.parse::<u32>().ok())
        .and_then(|n| n.checked_add(1))
    else {
        return false;
    };
    let data = NOTIFYICONDATAW {
        cbSize: size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: tray.window_handle(),
        uID: id,
        uFlags: NIF_INFO | NIF_REALTIME,
        dwInfoFlags: NIIF_NOSOUND
            | NIIF_RESPECT_QUIET_TIME
            | if error { NIIF_ERROR } else { NIIF_INFO },
        szInfoTitle: shell_text(if error { "Still error" } else { "Still" }),
        szInfo: shell_text(message),
        ..Default::default()
    };
    unsafe { Shell_NotifyIconW(NIM_MODIFY, &data) != 0 }
}

#[test]
fn shell_text_reserves_terminator_and_preserves_surrogate_pairs() {
    assert_eq!(shell_text::<4>("a🎮b"), [97, 0xd83c, 0xdfae, 0]);
    assert_eq!(shell_text::<3>("a🎮"), [97, 0, 0]);
    assert_eq!(shell_text::<3>("a\0b"), [97, 0, 0]);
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
