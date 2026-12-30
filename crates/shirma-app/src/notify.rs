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
/// Long work has begun and its end has not been told. The work itself may take less time than one look at it.
static BEGUN: AtomicBool = AtomicBool::new(false);

/// Follows the long work of the core. The window cannot do it: a minimised page is put to sleep.
pub fn follow(app: AppHandle) {
    std::thread::spawn(move || {
        let mut waiting = false;
        loop {
            std::thread::sleep(Duration::from_millis(300));
            // Looked at before the state: a state read earlier would belong to the work before.
            if !BEGUN.load(Ordering::Relaxed) {
                continue;
            }
            let status = app.state::<Office>().desk.call("status", &Value::Null).unwrap_or_default();
            let state = status["state"].as_str().unwrap_or_default();
            if state != "working" {
                BEGUN.store(false, Ordering::Relaxed);
                match state {
                    "ready" if TRANSLATION.load(Ordering::Relaxed) => say(&app, texts::TRANSLATION_READ),
                    "ready" => say(&app, texts::DOCUMENT_READ),
                    "failed" => say(&app, texts::STEP_FAILED),
                    _ => {}
                }
            }
            let battery = status["battery"] == true;
            if battery && !waiting {
                say(&app, texts::BATTERY);
            }
            waiting = battery;
        }
    });
}

/// Commands that begin or end a step.
pub fn after(app: &AppHandle, command: &str, answer: &Result<Value, String>) {
    // The core shows the work as begun before it answers, so an earlier result is never taken for this one.
    let begun = match (command, answer) {
        ("open" | "translated" | "pasted" | "compared" | "turn", Ok(_)) => true,
        ("resume" | "rework_take", Ok(v)) => v["step"] == "reading" || v["step"] == "matching",
        _ => false,
    };
    match (command, answer) {
        ("rework_take", Ok(v)) if v["step"] == "compare" => say(app, texts::REWORK_TAKEN),
        ("compared" | "turn" | "open" | "rework_take", Ok(_)) => TRANSLATION.store(false, Ordering::Relaxed),
        ("translated" | "pasted", Ok(_)) => TRANSLATION.store(true, Ordering::Relaxed),
        ("resume", Ok(v)) => TRANSLATION.store(v["step"] == "matching", Ordering::Relaxed),
        ("save", Ok(v)) if v["path"].is_string() => say(app, texts::MASKED_READY),
        ("save", Ok(_)) => say(app, texts::ANSWER_NEEDED),
        ("finish", Ok(_)) => say(app, texts::TRANSLATION_READY),
        ("save" | "finish", Err(_)) => say(app, texts::STEP_FAILED),
        _ => {}
    }
    if begun {
        BEGUN.store(true, Ordering::Relaxed);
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
