//! The tray icon. Closing the window hides it here (`window.rs`; Essenv and its servers keep running); the
//! menu has Open and Quit (Quit stops every server, as closing used to).

use tauri::image::Image;
use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::AppHandle;

use crate::window;

const ID: &str = "essenv";
pub const TOOLTIP: &str = "Essenv";

/// Whether the tray icon exists: only then does closing the window hide it (else there would be no
/// way back to it).
pub fn exists(app: &AppHandle) -> bool {
    app.tray_by_id(ID).is_some()
}

/// The tray's tooltip: what the last background run of groups did.
pub fn set_tooltip(app: &AppHandle, text: &str) {
    if let Some(tray) = app.tray_by_id(ID) {
        let _ = tray.set_tooltip(Some(text));
    }
}

/// A light taskbar (`SystemUsesLightTheme` = 1) gets the black logo, a dark one the white logo.
fn light_taskbar() -> bool {
    winreg::RegKey::predef(winreg::enums::HKEY_CURRENT_USER)
        .open_subkey(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize")
        .and_then(|k| k.get_value::<u32, _>("SystemUsesLightTheme"))
        .is_ok_and(|v| v == 1)
}

pub fn create(app: &AppHandle) -> tauri::Result<()> {
    let icon: &[u8] = if light_taskbar() { include_bytes!("../icons/tray/tray-black.png") } else { include_bytes!("../icons/tray/tray-white.png") };
    let open = MenuItem::with_id(app, "open", "Open Essenv", true, None::<&str>)?;
    let quit = MenuItem::with_id(app, "quit", "Quit (stops every server)", true, None::<&str>)?;
    let menu = Menu::with_items(app, &[&open, &PredefinedMenuItem::separator(app)?, &quit])?;
    TrayIconBuilder::with_id(ID)
        .icon(Image::from_bytes(icon)?)
        .tooltip(TOOLTIP)
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, e| match e.id().as_ref() {
            "open" => window::open(app),
            "quit" => {
                tracing::info!("quit from the tray");
                app.exit(0);
            }
            _ => {}
        })
        .on_tray_icon_event(|tray, e| {
            if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = e {
                window::open(tray.app_handle());
            }
        })
        .build(app)?;
    Ok(())
}
