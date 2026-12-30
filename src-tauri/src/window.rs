//! Essenv's window. Closing it hides it in the tray. Its page takes nearly all of Essenv's memory (WebView2:
//! about 165 MB, Essenv itself 6 MB), so after a while there the page is asked (`InTray`) and, when it holds
//! nothing only it knows (`src/lib/in-tray.ts`), given up. Opening Essenv makes a new window: the same page,
//! size and place. Started with Windows, no window is made before it is opened.

use std::sync::Mutex;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use tauri::webview::PageLoadEvent;
use tauri::{AppHandle, Manager, WebviewUrl, WebviewWindow, WebviewWindowBuilder};
use tauri_specta::Event;
use windows_sys::Win32::UI::WindowsAndMessaging::{GetWindowPlacement, SW_HIDE, SW_SHOWMAXIMIZED, SetWindowPlacement, WINDOWPLACEMENT, WPF_RESTORETOMAXIMIZED};

use crate::error::Invalid;
use crate::events::InTray;
use crate::tray;

const LABEL: &str = "main";
/// How long a closed window keeps its page: opened again soon, it is there at once.
const KEEP_PAGE: Duration = Duration::from_secs(60);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Page {
    /// Made when Essenv is opened.
    None,
    /// Being made: also while Essenv starts, so a second essenv.exe makes no second window.
    #[default]
    Opening,
    /// There, shown or hidden.
    There,
}

/// The window's state (managed by Tauri). Never locked while the window is shown, made or destroyed: Windows
/// calls back into Essenv then.
#[derive(Default)]
pub struct Window(Mutex<State>);

#[derive(Default)]
struct State {
    page: Page,
    /// Counts each close and each opening: the wait of an earlier close ends.
    turn: u64,
    /// What the given-up page showed, as the page says it (`node`, `node,collapsed`).
    view: String,
    place: Option<Place>,
}

/// The window's size and place as Windows keeps them: also of a maximized window the normal ones.
#[derive(Clone, Copy)]
struct Place(WINDOWPLACEMENT);

impl Place {
    fn of(window: &WebviewWindow) -> Option<Self> {
        let hwnd = window.hwnd().ok()?;
        // SAFETY: a plain struct that Windows fills; it wants its size in `length`.
        let mut place: WINDOWPLACEMENT = unsafe { std::mem::zeroed() };
        place.length = size_of::<WINDOWPLACEMENT>() as u32;
        (unsafe { GetWindowPlacement(hwnd.0, &mut place) } != 0).then_some(Self(place))
    }

    /// Closed while maximized, or while minimized from maximized.
    fn maximized(&self) -> bool {
        self.0.showCmd == SW_SHOWMAXIMIZED as u32 || self.0.flags & WPF_RESTORETOMAXIMIZED != 0
    }

    /// Windows itself moves a place that is on no screen any more.
    fn restore(&self, window: &WebviewWindow) {
        let Ok(hwnd) = window.hwnd() else { return };
        let hidden = WINDOWPLACEMENT { showCmd: SW_HIDE as u32, flags: 0, ..self.0 };
        // Twice: moving to a screen with another scale changes the size the first time.
        for _ in 0..2 {
            unsafe { SetWindowPlacement(hwnd.0, &hidden) };
        }
        if self.maximized() {
            let _ = window.maximize();
        }
    }
}

/// What the page may ask to see again: it becomes the `#...` of the new page's address.
pub fn check_view(view: &str) -> Result<(), Invalid> {
    let ok = view.len() <= 64 && view.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == ',');
    if ok { Ok(()) } else { Err(Invalid(format!("'{view}' is not a page of Essenv"))) }
}

/// `KEEP_PAGE`, or `ESSENV_KEEP_PAGE` seconds (the e2e does not wait a minute).
fn keep_page(set: Option<String>) -> Duration {
    set.and_then(|s| s.parse().ok()).filter(|s| *s > 0).map_or(KEEP_PAGE, Duration::from_secs)
}

fn state<T>(app: &AppHandle, f: impl FnOnce(&mut State) -> T) -> T {
    f(&mut app.state::<Window>().0.lock().unwrap())
}

/// The window of tauri.conf.json, still hidden. `loaded` hears when its page is there.
fn make(app: &AppHandle, view: &str, loaded: Option<mpsc::Sender<()>>) -> tauri::Result<WebviewWindow> {
    let mut config = app.config().app.windows[0].clone();
    if !view.is_empty() {
        config.url = WebviewUrl::App(format!("#{view}").into());
    }
    let mut window = WebviewWindowBuilder::from_config(app, &config)?;
    if let Some(loaded) = loaded {
        window = window.on_page_load(move |_, page| {
            if page.event() == PageLoadEvent::Finished {
                let _ = loaded.send(());
            }
        });
    }
    window.build()
}

/// The window when Essenv starts (in Tauri's setup).
pub fn start(app: &AppHandle) -> tauri::Result<()> {
    make(app, "", None)?.show()?;
    state(app, |s| s.page = Page::There);
    Ok(())
}

/// Essenv starts in the tray only (with Windows): the window is made when it is opened.
pub fn start_in_tray(app: &AppHandle) {
    state(app, |s| s.page = Page::None);
}

/// Show the window, in front (the tray, a second essenv.exe).
pub fn open(app: &AppHandle) {
    let handle = app.clone();
    // On the window's thread, like `give_up`: the page cannot go between the look at it and showing it.
    let _ = app.run_on_main_thread(move || {
        let page = state(&handle, |s| {
            s.turn += 1;
            let page = s.page;
            if page == Page::None {
                s.page = Page::Opening;
            }
            page
        });
        match page {
            Page::There => handle.get_webview_window(LABEL).iter().for_each(show),
            Page::Opening => {}
            // On its own thread: made on the window's, it would wait for itself.
            Page::None => _ = std::thread::spawn(move || open_again(&handle)),
        }
    });
}

fn show(window: &WebviewWindow) {
    let _ = window.unminimize();
    let _ = window.show();
    let _ = window.set_focus();
}

fn open_again(app: &AppHandle) {
    let started = Instant::now();
    // The window that was given up a moment ago still has the name.
    while app.get_webview_window(LABEL).is_some() && started.elapsed() < Duration::from_secs(5) {
        std::thread::sleep(Duration::from_millis(20));
    }
    let (view, place) = state(app, |s| (s.view.clone(), s.place));
    let (loaded, page) = mpsc::channel();
    match make(app, &view, Some(loaded)) {
        Ok(window) => {
            if let Some(place) = place {
                place.restore(&window);
            }
            // Not an empty white window first; a page that does not load is shown as it is.
            let _ = page.recv_timeout(Duration::from_secs(3));
            state(app, |s| s.page = Page::There);
            show(&window);
            tracing::info!("window opened from the tray after {} ms", started.elapsed().as_millis());
        }
        Err(e) => {
            state(app, |s| s.page = Page::None);
            tracing::error!("the window could not be opened: {e}");
            tray::set_tooltip(app, "Essenv: its window could not be opened (see its log), click to try again");
        }
    }
}

/// The window was closed: hide it, and ask its page every `KEEP_PAGE` whether it can go.
pub fn close(window: &tauri::Window) {
    let _ = window.hide();
    tracing::info!("window closed: hidden to the tray");
    let app = window.app_handle().clone();
    let turn = state(&app, |s| {
        s.turn += 1;
        s.turn
    });
    let pause = keep_page(std::env::var("ESSENV_KEEP_PAGE").ok());
    std::thread::spawn(move || {
        loop {
            std::thread::sleep(pause);
            if !state(&app, |s| s.turn == turn && s.page == Page::There) {
                return;
            }
            let _ = InTray {}.emit(&app);
        }
    });
}

/// The page's answer to `InTray`: it holds nothing. `view`: what it shows.
pub fn give_up(app: &AppHandle, view: String) {
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || {
        let Some(window) = handle.get_webview_window(LABEL) else { return };
        // Opened again meanwhile.
        if window.is_visible().unwrap_or(true) {
            return;
        }
        let place = Place::of(&window);
        state(&handle, |s| {
            s.turn += 1;
            s.page = Page::None;
            s.view = view;
            s.place = place;
        });
        match window.destroy() {
            Ok(()) => tracing::info!("in the tray: the page was closed to free its memory"),
            Err(e) => {
                state(&handle, |s| s.page = Page::There);
                tracing::warn!("the page could not be closed: {e}");
            }
        }
    });
}

/// The last window went because its page was given up: Essenv goes on in the tray.
pub fn in_tray(app: &AppHandle) -> bool {
    app.try_state::<Window>().is_some_and(|w| w.0.lock().unwrap().page != Page::There)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_names_of_pages_become_part_of_the_address() {
        for ok in ["", "node", "node,collapsed", "android-sdk"] {
            assert!(check_view(ok).is_ok(), "{ok}");
        }
        for bad in ["../x", "a b", "http://x", "a#b", "a?b", "Node", "a\"b", &"a".repeat(65)] {
            assert!(check_view(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn the_page_is_kept_a_minute_or_as_the_test_says() {
        assert_eq!(keep_page(None), KEEP_PAGE);
        assert_eq!(keep_page(Some("4".into())), Duration::from_secs(4));
        for bad in ["", "0", "-1", "soon"] {
            assert_eq!(keep_page(Some(bad.into())), KEEP_PAGE, "{bad}");
        }
    }

    #[test]
    fn a_window_minimized_from_maximized_comes_back_maximized() {
        // SAFETY: a plain struct of numbers.
        let place = |cmd: i32, flags: u32| Place(WINDOWPLACEMENT { showCmd: cmd as u32, flags, ..unsafe { std::mem::zeroed() } });
        use windows_sys::Win32::UI::WindowsAndMessaging::{SW_SHOWMINIMIZED, SW_SHOWNORMAL};
        assert!(place(SW_SHOWMAXIMIZED, 0).maximized());
        assert!(place(SW_SHOWMINIMIZED, WPF_RESTORETOMAXIMIZED).maximized());
        assert!(!place(SW_SHOWMINIMIZED, 0).maximized());
        assert!(!place(SW_SHOWNORMAL, 0).maximized());
    }
}
