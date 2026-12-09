//! The Windows notification of a finished answer or a question while the window is not in front. WebView2's own `Notification`
//! gives the app no entry in Windows' settings: the toast is the app's, under its identifier, as Windows asks of an unpackaged program.

use crate::bridge::{err, BridgeError};
use mango_common::tr;
use tauri::AppHandle;
use windows::{
    core::{w, IInspectable, HSTRING, PCWSTR},
    Data::Xml::Dom::XmlDocument,
    Foundation::TypedEventHandler,
    Win32::System::Registry::{RegSetKeyValueW, HKEY_CURRENT_USER, REG_SZ},
    UI::Notifications::{ToastNotification, ToastNotificationManager},
};

const ICON: &[u8] = include_bytes!("../icons/128x128.png");

/// Where the notifications go instead of the screen. Development builds: `MANGO_NOTIFICATIONS_FILE=<file>` appends each one to
/// the file as a JSON line `{id, title, body}` and shows nothing, so the tests see what the page asked for.
pub struct Toasts(Option<std::path::PathBuf>);

impl Toasts {
    pub fn from_env() -> Self {
        Self(if cfg!(debug_assertions) { std::env::var_os("MANGO_NOTIFICATIONS_FILE").map(Into::into) } else { None })
    }
}

/// The toast's XML: a title and a line. XML does not take the control characters, and the text is the model's or the user's.
fn toast_xml(title: &str, body: &str) -> String {
    let clean = |text: &str| {
        text.chars()
            .filter(|c| !c.is_control() || matches!(c, '\n' | '\t'))
            .collect::<String>()
            .replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;")
            .replace('"', "&quot;")
            .replace('\'', "&apos;")
    };
    format!(
        r#"<toast><visual><binding template="ToastGeneric"><text>{}</text><text>{}</text></binding></visual></toast>"#,
        clean(title),
        clean(body)
    )
}

/// What the page is told when the toast `id` is clicked.
fn click_event(id: &str) -> String {
    format!("window.dispatchEvent(new CustomEvent('mango-notification-click',{{detail:{{id:{}}}}}))", serde_json::Value::from(id))
}

/// The name and the icon Windows shows for the app's notifications, under the identifier the toasts are sent with.
fn register(identifier: &str) -> anyhow::Result<()> {
    use anyhow::Context;
    let icon = mango_common::data_dir()?.join("notification-icon.png");
    if std::fs::read(&icon).ok().as_deref() != Some(ICON) {
        std::fs::write(&icon, ICON).with_context(|| icon.display().to_string())?;
    }
    let key = HSTRING::from(format!("Software\\Classes\\AppUserModelId\\{identifier}"));
    for (name, value) in [(w!("DisplayName"), "Mango Code".to_string()), (w!("IconUri"), icon.display().to_string())] {
        let wide: Vec<u16> = value.encode_utf16().chain(std::iter::once(0)).collect();
        let status = unsafe {
            RegSetKeyValueW(HKEY_CURRENT_USER, PCWSTR(key.as_ptr()), name, REG_SZ.0, Some(wide.as_ptr().cast()), (wide.len() * 2) as u32)
        };
        status.ok().with_context(|| tr!("registro di Windows", "the Windows registry"))?;
    }
    Ok(())
}

/// The last toasts shown: Windows calls a toast's click handler only while the app holds the toast.
static SHOWN: std::sync::Mutex<std::collections::VecDeque<ToastNotification>> = std::sync::Mutex::new(std::collections::VecDeque::new());

fn show_toast(app: &AppHandle, id: String, title: &str, body: &str) -> windows::core::Result<()> {
    let identifier = app.config().identifier.clone();
    let document = XmlDocument::new()?;
    document.LoadXml(&HSTRING::from(toast_xml(title, body)))?;
    let toast = ToastNotification::CreateToastNotification(&document)?;
    let handle = app.clone();
    toast.Activated(&TypedEventHandler::<ToastNotification, IInspectable>::new(move |_, _| {
        crate::tray::show(&handle);
        if let Some(window) = crate::main_window(&handle) {
            let _ = window.eval(click_event(&id));
        }
        Ok(())
    }))?;
    ToastNotificationManager::CreateToastNotifierWithId(&HSTRING::from(identifier))?.Show(&toast)?;
    let mut shown = SHOWN.lock().unwrap_or_else(|e| e.into_inner());
    shown.push_back(toast);
    if shown.len() > 20 {
        shown.pop_front();
    }
    Ok(())
}

/// The bridge's `notify(title, body, onClick)`. A command that is not `async` runs on the main thread, where Windows' toast
/// classes are ready to be used.
#[tauri::command]
pub fn notify_show(app: AppHandle, toasts: tauri::State<Toasts>, id: String, title: String, body: String) -> Result<(), BridgeError> {
    // The window decides whether it is in front: the page alone cannot tell, when the focus is in the Preview panel's own webview.
    let in_front = crate::main_window(&app).is_some_and(|w| {
        w.is_focused().unwrap_or(false) && w.is_visible().unwrap_or(false) && !w.is_minimized().unwrap_or(false)
    });
    if in_front {
        return Ok(());
    }
    if let Some(file) = &toasts.0 {
        use std::io::Write;
        let line = serde_json::json!({ "id": id, "title": title, "body": body });
        let mut out = std::fs::OpenOptions::new().create(true).append(true).open(file).map_err(|e| err("io", e.to_string()))?;
        return writeln!(out, "{line}").map_err(|e| err("io", e.to_string()));
    }
    static REGISTERED: std::sync::OnceLock<()> = std::sync::OnceLock::new();
    if REGISTERED.get().is_none() {
        register(&app.config().identifier).map_err(|e| err("io", format!("{e:#}")))?;
        let _ = REGISTERED.set(());
    }
    show_toast(&app, id, &title, &body).map_err(|e| err("io", e.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_toast_has_the_title_and_the_line_and_what_xml_does_not_take_is_escaped_or_left_out() {
        assert_eq!(
            toast_xml("Done", "R&D <1> \"a\" 'b'\u{0}\u{7}"),
            r#"<toast><visual><binding template="ToastGeneric"><text>Done</text><text>R&amp;D &lt;1&gt; &quot;a&quot; &apos;b&apos;</text></binding></visual></toast>"#
        );
    }

    /// Windows itself reads what the app wrote, with what the model and the user may put in a title (the toast is not shown).
    #[test]
    fn windows_reads_the_toast_with_any_text() {
        use windows::Win32::System::WinRT::{RoInitialize, RO_INIT_MULTITHREADED};
        let _ = unsafe { RoInitialize(RO_INIT_MULTITHREADED) };
        for (title, body) in [("Risposta pronta", "Mia conversazione"), ("<b>&\"'", "a\u{0}b\u{1f}c\nd </toast><toast>"), ("", "")] {
            let document = XmlDocument::new().unwrap();
            document.LoadXml(&HSTRING::from(toast_xml(title, body))).unwrap();
            ToastNotification::CreateToastNotification(&document).unwrap();
        }
    }

    #[test]
    fn the_click_tells_the_page_which_notification_it_was() {
        assert_eq!(
            click_event("a\"b"),
            r#"window.dispatchEvent(new CustomEvent('mango-notification-click',{detail:{id:"a\"b"}}))"#
        );
    }
}
