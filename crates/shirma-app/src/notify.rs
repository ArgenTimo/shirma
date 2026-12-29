//! Tells a person who is busy elsewhere that a step has ended: a system notification and a blinking taskbar button.
//! The system keeps notifications in a list, so they never name a document.

use crate::Office;
use serde_json::Value;
use shirma_core::texts;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use tauri::{AppHandle, Manager, UserAttentionType};

/// Whether the person waits for a translation to be read, not for a document.
static TRANSLATION: AtomicBool = AtomicBool::new(false);

/// Follows the long work of the core. The window cannot do it: a minimised page is put to sleep.
pub fn follow(app: AppHandle) {
    std::thread::spawn(move || {
        let mut working = false;
        loop {
            std::thread::sleep(Duration::from_millis(300));
            let status = app.state::<Office>().desk.call("status", &Value::Null).unwrap_or_default();
            let state = status["state"].as_str().unwrap_or_default();
            if working {
                match state {
                    "ready" if TRANSLATION.load(Ordering::Relaxed) => say(&app, texts::TRANSLATION_READ),
                    "ready" => say(&app, texts::DOCUMENT_READ),
                    "failed" => say(&app, texts::STEP_FAILED),
                    _ => {}
                }
            }
            working = state == "working";
        }
    });
}

/// Commands that begin or end a step.
pub fn after(app: &AppHandle, command: &str, answer: &Result<Value, String>) {
    match (command, answer) {
        ("open", Ok(_)) => TRANSLATION.store(false, Ordering::Relaxed),
        ("translated" | "pasted", Ok(_)) => TRANSLATION.store(true, Ordering::Relaxed),
        ("save", Ok(v)) if v["path"].is_string() => say(app, texts::MASKED_READY),
        ("save", Ok(_)) => say(app, texts::ANSWER_NEEDED),
        ("finish", Ok(_)) => say(app, texts::TRANSLATION_READY),
        ("save" | "finish", Err(_)) => say(app, texts::STEP_FAILED),
        _ => {}
    }
}

/// Only when the person does not look at the window: otherwise they see the result themselves.
pub fn say(app: &AppHandle, text: &'static str) {
    let Some(window) = app.get_webview_window("main") else { return };
    if window.is_focused().unwrap_or(false) && !window.is_minimized().unwrap_or(false) {
        return;
    }
    // Notifications may be switched off in the system, and then the button is the only sign.
    let _ = window.request_user_attention(Some(UserAttentionType::Informational));
    show(app, text);
}

#[cfg(windows)]
fn show(app: &AppHandle, text: &str) {
    let app = app.clone();
    // The installer gives the same name to the shortcut in the Start menu: without it Windows shows nothing.
    let _ = tauri_winrt_notification::Toast::new("app.shirma.desktop")
        .title(texts::APP)
        .text1(text)
        .on_activated(move |_| {
            if let Some(window) = app.get_webview_window("main") {
                let _ = window.unminimize();
                let _ = window.set_focus();
            }
            Ok(())
        })
        .show();
}

#[cfg(not(windows))]
fn show(_: &AppHandle, text: &str) {
    if let Ok(mut sent) = std::process::Command::new("notify-send").args(["-a", texts::APP, texts::APP, text]).spawn() {
        let _ = sent.wait();
    }
}
