//! What only Windows needs: the calls that take the handle of a window or of the web view.

#![allow(unsafe_code)]

use crate::links;
use anyhow::Context;
use muda::Menu;
use rfd::{MessageButtons, MessageDialog, MessageDialogResult, MessageLevel};
use rustycrew_i18n::t;
use rustycrew_proto::PRODUCT;
use tao::{platform::windows::WindowExtWindows, window::Window};
use webview2_com::{
    Microsoft::Web::WebView2::Win32::{
        COREWEBVIEW2_PROCESS_FAILED_KIND, COREWEBVIEW2_PROCESS_FAILED_KIND_BROWSER_PROCESS_EXITED,
        COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_EXITED,
    },
    ProcessFailedEventHandler,
};
use wry::{WebView, WebViewExtWindows};

/// Also in the installer, which gives it to the entry of the Start menu.
pub const APP_ID: &str = "TuroYT.RustyCrew";
/// What the installer leaves next to the program.
const UNINSTALLER: &str = "unins000.exe";
const GET_WEBVIEW2: &str = "https://developer.microsoft.com/microsoft-edge/webview2/#download";

/// Whether Windows has what shows web pages in a window. If not, says so and where to get
/// it. Windows 11 always has it, and Windows 10 nearly always.
pub fn has_web_view() -> bool {
    let Err(error) = wry::webview_version() else {
        return true;
    };
    tracing::error!("no WebView2: {error}");
    let get = t!("Download WebView2", "Télécharger WebView2").to_owned();
    let answer = MessageDialog::new()
        .set_level(MessageLevel::Error)
        .set_title(PRODUCT)
        .set_description(t!(
            format!(
                "{PRODUCT} needs Microsoft Edge WebView2 to show its window, and this computer \
                 does not have it.\n\nInstall the Evergreen Runtime from Microsoft, then open \
                 {PRODUCT} again.\n\nWithout it, run \"rustycrew\" in a terminal to use \
                 {PRODUCT} in your browser."
            ),
            format!(
                "{PRODUCT} a besoin de Microsoft Edge WebView2 pour afficher sa fenêtre, et \
                 cet ordinateur ne l’a pas.\n\nInstallez Evergreen Runtime de Microsoft, puis \
                 rouvrez {PRODUCT}.\n\nSans lui, lancez « rustycrew » dans un terminal pour \
                 utiliser {PRODUCT} dans votre navigateur."
            )
        ))
        .set_buttons(MessageButtons::OkCancelCustom(
            get.clone(),
            t!("Close", "Fermer").into(),
        ))
        .show();
    if matches!(answer, MessageDialogResult::Custom(button) if button == get) {
        links::open(GET_WEBVIEW2);
    }
    false
}

/// Whether this program comes from the installer, and not from an archive.
pub fn is_installed() -> bool {
    std::env::current_exe().is_ok_and(|program| program.with_file_name(UNINSTALLER).exists())
}

/// Which part of the web view ended by itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stopped {
    /// The process of the page. The next page gets a new one.
    Page,
    /// Everything. The web view is of no use any more.
    Browser,
}

/// Calls `tell` when the web view crashes or is ended. It shows a blank window otherwise.
pub fn watch(web: &WebView, tell: impl Fn(Stopped) + 'static) -> anyhow::Result<()> {
    let handler = ProcessFailedEventHandler::create(Box::new(move |_, event| {
        let mut kind = COREWEBVIEW2_PROCESS_FAILED_KIND::default();
        if let Some(event) = event {
            // SAFETY: the event is valid during this call, and the number outlives it.
            unsafe { event.ProcessFailedKind(&mut kind) }?;
        }
        tracing::error!("a process of the web view ended: kind {}", kind.0);
        match kind {
            COREWEBVIEW2_PROCESS_FAILED_KIND_BROWSER_PROCESS_EXITED => tell(Stopped::Browser),
            COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_EXITED => tell(Stopped::Page),
            // The others start again by themselves.
            _ => {}
        }
        Ok(())
    }));
    let mut registration = 0;
    // SAFETY: called on the thread of the web view, which keeps the handler.
    unsafe { web.webview().add_ProcessFailed(&handler, &mut registration) }.context(t!(
        "cannot watch the web view",
        "impossible de surveiller la vue web"
    ))
}

/// Gives the window a menu bar, hidden for now.
pub fn attach_menu(menu: &Menu, window: &Window) -> muda::Result<()> {
    // SAFETY: the window exists, on this thread.
    unsafe {
        menu.init_for_hwnd(window.hwnd())?;
        menu.hide_for_hwnd(window.hwnd())
    }
}

pub fn is_menu_shown(menu: &Menu, window: &Window) -> bool {
    // SAFETY: the window exists, on this thread.
    unsafe { menu.is_visible_on_hwnd(window.hwnd()) }
}

/// Takes the menu bar away, to give the window another one.
pub fn detach_menu(menu: &Menu, window: &Window) -> muda::Result<()> {
    // SAFETY: the window exists, on this thread.
    unsafe { menu.remove_for_hwnd(window.hwnd()) }
}

pub fn show_menu(menu: &Menu, window: &Window, show: bool) {
    let window = window.hwnd();
    // SAFETY: the window exists, on this thread.
    let done = unsafe {
        match show {
            true => menu.show_for_hwnd(window),
            false => menu.hide_for_hwnd(window),
        }
    };
    if let Err(error) = done {
        tracing::warn!("no menu bar: {error}");
    }
}
