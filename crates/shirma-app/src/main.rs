//! Окно. Логика целиком в `shirma_core::desk`, здесь только связь с системой.
#![deny(unsafe_code)]
#![cfg_attr(windows, windows_subsystem = "windows")]

use serde_json::{Value, json};
use shirma_core::desk::{self, Desk};
use shirma_update::{Release, UpdateError, Updates};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, PoisonError};
use tauri::{Manager, State};
use tauri_plugin_dialog::{DialogExt, MessageDialogKind};
use tauri_plugin_opener::OpenerExt;

struct Office {
    desk: Desk,
    documents: PathBuf,
}

/// Где лежат выпуски. Для проверки обновления адрес и ключ можно задать при сборке.
const RELEASES: &str = match option_env!("SHIRMA_RELEASES") {
    Some(address) => address,
    None => "https://github.com/ArgenTimo/shirma/releases/latest/download",
};
const KEY: &str = match option_env!("SHIRMA_KEY") {
    Some(key) => key,
    None => include_str!("../release-key.pub"),
};

struct Updater {
    updates: Updates,
    folder: PathBuf,
    /// Выпуск, который человеку показали: ставим именно его.
    found: Mutex<Option<Release>>,
    percent: AtomicU64,
}

fn explain(e: UpdateError) -> String {
    match e {
        UpdateError::Network => "Не получилось связаться с сайтом обновлений. Проверьте интернет и попробуйте ещё раз. Программой можно пользоваться дальше.",
        UpdateError::Untrusted => "Обновление не прошло проверку, поэтому не установлено. Программой можно пользоваться дальше.",
        UpdateError::Disk => "Не получилось сохранить обновление. Проверьте, есть ли место на диске.",
    }
    .into()
}

#[tauri::command(async)]
fn update_check(updater: State<'_, Updater>) -> Result<Value, String> {
    if !cfg!(windows) {
        return Err("Кнопка обновления работает только в Windows.".into());
    }
    let found = updater.updates.check().map_err(explain)?;
    let answer = found.as_ref().map_or(Value::Null, |r| json!({"version": r.version, "notes": r.notes}));
    *updater.found.lock().unwrap_or_else(PoisonError::into_inner) = found;
    Ok(answer)
}

#[tauri::command(async)]
fn update_percent(updater: State<'_, Updater>) -> u64 {
    updater.percent.load(Ordering::Relaxed)
}

/// Скачивает, проверяет и запускает установщик. Он дождётся выхода программы и откроет её снова.
#[tauri::command(async)]
fn update_install(app: tauri::AppHandle, updater: State<'_, Updater>) -> Result<(), String> {
    let found = updater.found.lock().unwrap_or_else(PoisonError::into_inner).take();
    let release = found.ok_or("Нажмите «Обновить» ещё раз.")?;
    updater.percent.store(0, Ordering::Relaxed);
    let installer = updater
        .updates
        .download(&release, &updater.folder, |done, all| {
            updater.percent.store(done * 100 / all.max(1), Ordering::Relaxed);
        })
        .map_err(explain)?;
    std::process::Command::new(installer)
        .args(["/SILENT", "/SUPPRESSMSGBOXES", "/NORESTART", "/RELAUNCH=1"])
        .spawn()
        .map_err(|_| "Не получилось запустить установку обновления. Попробуйте ещё раз.".to_string())?;
    app.exit(0);
    Ok(())
}

#[tauri::command]
fn version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

#[tauri::command(async)]
fn call(office: State<'_, Office>, command: String, args: Value) -> Result<Value, String> {
    office.desk.call(&command, &args)
}

#[tauri::command(async)]
fn pick(app: tauri::AppHandle) -> Option<PathBuf> {
    let dialog = app.dialog().file().add_filter("Word и PDF", &["docx", "pdf"]);
    dialog.blocking_pick_file().and_then(|f| f.into_path().ok())
}

/// Окно может открыть только то, что программа сама сохранила в свою папку.
fn ours(office: &Office, path: &Path) -> Result<PathBuf, String> {
    let gone = || "Файл не нашёлся. Возможно, его переместили или удалили.".to_string();
    let path = path.canonicalize().map_err(|_| gone())?;
    let folder = office.documents.canonicalize().map_err(|_| gone())?;
    let word = path.extension().is_some_and(|e| e == "docx");
    if word && path.starts_with(folder) { Ok(path) } else { Err(gone()) }
}

#[tauri::command(async)]
fn reveal(app: tauri::AppHandle, office: State<'_, Office>, path: PathBuf) -> Result<(), String> {
    ours(&office, &path)?;
    app.opener().reveal_item_in_dir(path).map_err(|_| "Не получилось открыть папку.".to_string())
}

#[tauri::command(async)]
fn open_file(app: tauri::AppHandle, office: State<'_, Office>, path: PathBuf) -> Result<(), String> {
    ours(&office, &path)?;
    let path = path.to_string_lossy().into_owned();
    app.opener().open_path(path, None::<&str>).map_err(|_| "Не получилось открыть файл в Word.".to_string())
}

fn main() {
    let app = tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _, _| {
            if let Some(w) = app.get_webview_window("main") {
                let _ = w.unminimize();
                let _ = w.set_focus();
            }
        }))
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .invoke_handler(tauri::generate_handler![
            call,
            pick,
            reveal,
            open_file,
            version,
            update_check,
            update_percent,
            update_install
        ])
        .setup(|app| {
            let data = app.path().app_local_data_dir()?;
            let documents = app.path().document_dir()?.join("Ширма");
            let programs = app.path().resource_dir()?.join("llama");
            let binary = programs.join(if cfg!(windows) { "llama-server.exe" } else { "llama-server" });
            let pdfium = programs.join(if cfg!(windows) { "pdfium.dll" } else { "libpdfium.so" });
            let model = data.join("models").join("Qwen3.5-4B-Q4_K_M.gguf");
            let missing = !binary.is_file() || !pdfium.is_file() || !model.is_file();
            match Desk::new(&data, &documents, &pdfium, desk::wake(binary, model, std::env::var("SHIRMA_DEVICE").ok())) {
                Ok(desk) if !missing => {
                    app.manage(Office { desk, documents });
                    let current = env!("CARGO_PKG_VERSION").to_string();
                    app.manage(Updater {
                        updates: Updates { address: RELEASES.into(), key: KEY.into(), current },
                        folder: data.join("update"),
                        found: Mutex::new(None),
                        percent: AtomicU64::new(0),
                    });
                    Ok(())
                }
                other => {
                    let text = other.err().unwrap_or_else(|| {
                        "Программа установлена не полностью. Запустите установочный файл ещё раз: ваши документы сохранятся.".into()
                    });
                    app.dialog().message(text).kind(MessageDialogKind::Error).title("Ширма").blocking_show();
                    std::process::exit(1);
                }
            }
        })
        .run(tauri::generate_context!());
    if app.is_err() {
        std::process::exit(1);
    }
}
