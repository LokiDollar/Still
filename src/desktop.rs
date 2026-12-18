use crate::engine::{Action, Event, Notify};
use global_hotkey::{
    GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState,
    hotkey::{Code, HotKey, Modifiers},
};
use tray_icon::{
    Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent,
    menu::{Menu, MenuEvent, MenuItem},
};
pub struct Desktop {
    pub tray: TrayIcon,
    _keys: GlobalHotKeyManager,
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

pub fn icon(active: bool, replay: bool) -> Icon {
    let mut data = vec![];
    for y in -16..16 {
        for x in -16..16 {
            let d = x * x + y * y;
            data.extend_from_slice(if d > 224 {
                &[0, 0, 0, 0]
            } else if d > 151 {
                &[236, 236, 236, 255]
            } else if d > 60 {
                &[30, 30, 33, 255]
            } else if active {
                &[255, 69, 70, 255]
            } else if replay {
                &[56, 205, 148, 255]
            } else {
                &[236, 236, 236, 255]
            });
        }
    }
    Icon::from_rgba(data, 32, 32).unwrap()
}
pub fn setup(tx: Notify) -> anyhow::Result<Desktop> {
    let menu = Menu::new();
    let open = MenuItem::with_id("open", "Open Still", true, None);
    let record = MenuItem::with_id("record", "Start recording", true, None);
    let replay = MenuItem::with_id("replay", "Enable replay", true, None);
    let clip = MenuItem::with_id("clip", "Save last 30 seconds", true, None);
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
            "clip" => Event::Key(Action::Clip(30)),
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
    let mut ids = vec![];
    for (i, key) in [Code::F8, Code::F9, Code::F10, Code::F11]
        .into_iter()
        .enumerate()
    {
        let hot = HotKey::new(Some(Modifiers::ALT), key);
        if keys.register(hot).is_ok() {
            ids.push((hot.id(), i))
        } else {
            let _ = tx.try_send(Event::Error(format!("Alt + F{} is already in use", 8 + i)));
        }
    }
    GlobalHotKeyEvent::set_event_handler(Some(move |e: GlobalHotKeyEvent| {
        if e.state == HotKeyState::Pressed
            && let Some((_, index)) = ids.iter().find(|(id, _)| *id == e.id)
        {
            let _ = tx.try_send(Event::Key(match index {
                0 => Action::Clip(15),
                1 => Action::Record,
                2 => Action::Clip(30),
                _ => Action::Pause,
            }));
        }
    }));
    Ok(Desktop {
        tray,
        _keys: keys,
        record,
        replay,
    })
}
