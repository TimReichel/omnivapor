//! Icon in the notification area.
pub enum Event {
    None,
    Open,
    Quit,
}

#[cfg(not(windows))]
pub struct Tray;
#[cfg(not(windows))]
impl Tray {
    pub fn new() -> Self {
        Tray
    }
    pub fn announce(&mut self, _: &str) {}
    pub fn poll(&mut self) -> Event {
        if false {
            return Event::Open;
        }
        if false {
            return Event::Quit;
        }
        Event::None
    }
}

#[cfg(windows)]
pub struct Tray {
    icon: Option<tray_icon::TrayIcon>,
    open: tray_icon::menu::MenuItem,
    quit: tray_icon::menu::MenuId,
}

#[cfg(windows)]
impl Tray {
    pub fn new() -> Self {
        use tray_icon::menu::{Menu, MenuItem};
        let (open, quit) = (MenuItem::new(t!("Open Omnivapor"), true, None), MenuItem::new(t!("Quit and remove theme"), true, None));
        let menu = Menu::new();
        let _ = menu.append_items(&[&open, &quit]);
        let mut icon = None;
        // Right after signing in, the taskbar is sometimes not ready yet.
        for _ in 0..20 {
            icon = tray_icon::TrayIconBuilder::new()
                .with_menu(Box::new(menu.clone()))
                .with_menu_on_left_click(false)
                .with_tooltip("Omnivapor")
                .with_icon(tray_icon::Icon::from_rgba(crate::icon(32), 32, 32).expect("icon size"))
                .build()
                .ok();
            if icon.is_some() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_secs(1));
        }
        Tray { icon, open, quit: quit.id().clone() }
    }

    /// Points out a new version. It is installed from the window.
    pub fn announce(&mut self, version: &str) {
        self.open.set_text(t!("Open Omnivapor (update {})", version));
        if let Some(i) = &self.icon {
            let _ = i.set_tooltip(Some(t!("Omnivapor: update {} is available", version)));
        }
    }

    pub fn poll(&mut self) -> Event {
        use tray_icon::{menu::MenuEvent, MouseButton, MouseButtonState, TrayIconEvent};
        use windows_sys::Win32::UI::WindowsAndMessaging::{DispatchMessageW, PeekMessageW, TranslateMessage, MSG, PM_REMOVE};
        // SAFETY: ordinary message loop in the thread that created the icon.
        unsafe {
            let mut m: MSG = std::mem::zeroed();
            while PeekMessageW(&mut m, std::ptr::null_mut(), 0, 0, PM_REMOVE) != 0 {
                TranslateMessage(&m);
                DispatchMessageW(&m);
            }
        }
        let mut out = Event::None;
        while let Ok(e) = TrayIconEvent::receiver().try_recv() {
            if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = e {
                out = Event::Open;
            }
        }
        while let Ok(e) = MenuEvent::receiver().try_recv() {
            if e.id == *self.open.id() {
                out = Event::Open;
            } else if e.id == self.quit {
                return Event::Quit;
            }
        }
        out
    }
}
