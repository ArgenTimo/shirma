//! The window. All logic lives in `shirma_core::desk`; this only connects it to the system.
#![deny(unsafe_code)]
#![cfg_attr(windows, windows_subsystem = "windows")]

mod notify;

use serde_json::{Value, json};
use shirma_core::desk::{self, Desk};
use shirma_core::texts;
use shirma_update::{Release, UpdateError, Updates};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, PoisonError};
use tauri::{Manager, State};
use tauri_plugin_dialog::{DialogExt, MessageDialogButtons, MessageDialogKind};
use tauri_plugin_opener::OpenerExt;

struct Office {
    desk: Desk,
}

/// Where releases live. To test updating, set the address and the key at build time.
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
    /// The release the person was shown: exactly this one gets installed.
    found: Mutex<Option<Release>>,
    percent: AtomicU64,
}

fn explain(e: UpdateError) -> String {
    match e {
        UpdateError::Network => texts::UPDATE_NETWORK,
        UpdateError::Untrusted => texts::UPDATE_UNTRUSTED,
        UpdateError::Disk => texts::UPDATE_DISK,
    }
    .into()
}

#[tauri::command(async)]
fn update_check(updater: State<'_, Updater>) -> Result<Value, String> {
    if !cfg!(windows) {
        return Err(texts::UPDATE_WINDOWS_ONLY.into());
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

/// Downloads, verifies and starts the installer. It waits for the program to exit and reopens it.
#[tauri::command(async)]
fn update_install(app: tauri::AppHandle, updater: State<'_, Updater>) -> Result<(), String> {
    let found = updater.found.lock().unwrap_or_else(PoisonError::into_inner).take();
    let release = found.ok_or(texts::UPDATE_AGAIN)?;
    updater.percent.store(0, Ordering::Relaxed);
    let installer = updater
        .updates
        .download(&release, &updater.folder, |done, all| {
            updater.percent.store(done * 100 / all.max(1), Ordering::Relaxed);
        })
        .map_err(|e| {
            notify::say(&app, texts::UPDATE_NOT_LOADED);
            explain(e)
        })?;
    notify::say(&app, texts::UPDATE_LOADED);
    run_installer(&installer).map_err(|_| texts::UPDATE_NOT_STARTED.to_string())?;
    app.exit(0);
    Ok(())
}

fn run_installer(installer: &Path) -> std::io::Result<()> {
    let options = ["/SILENT", "/SUPPRESSMSGBOXES", "/NORESTART", "/RELAUNCH=1"];
    std::process::Command::new(installer).args(options).spawn().map(|_| ())
}

#[tauri::command]
fn version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

#[tauri::command(async)]
fn call(app: tauri::AppHandle, office: State<'_, Office>, command: String, args: Value) -> Result<Value, String> {
    let answer = office.desk.call(&command, &args);
    notify::after(&app, &command, &answer);
    answer
}

#[tauri::command(async)]
fn pick(app: tauri::AppHandle) -> Option<PathBuf> {
    let mut dialog = app.dialog().file().add_filter(texts::OPEN_FILTER, &["docx", "docm", "dotx", "pdf"]);
    // Without a parent the dialog may open behind the window.
    if let Some(window) = app.get_webview_window("main") {
        dialog = dialog.set_parent(&window);
    }
    dialog.blocking_pick_file().and_then(|f| f.into_path().ok())
}

/// The window may open only what the program itself saved to its own folder.
fn ours(office: &Office, path: &Path) -> Result<PathBuf, String> {
    office.desk.saved(path).then(|| path.to_path_buf()).ok_or_else(|| texts::FILE_GONE.to_string())
}

#[tauri::command(async)]
fn reveal(app: tauri::AppHandle, office: State<'_, Office>, path: PathBuf) -> Result<(), String> {
    let path = ours(&office, &path)?;
    app.opener().reveal_item_in_dir(path).map_err(|_| texts::FOLDER_NOT_OPENED.to_string())
}

#[tauri::command(async)]
fn open_file(app: tauri::AppHandle, office: State<'_, Office>, path: PathBuf) -> Result<(), String> {
    let path = ours(&office, &path)?;
    let path = path.to_string_lossy().into_owned();
    app.opener().open_path(path, None::<&str>).map_err(|_| texts::FILE_NOT_OPENED.to_string())
}

/// Why the window cannot open.
enum Trouble {
    Message(String),
    /// Program files are missing, but the installer of the last update is still here.
    Unfinished(PathBuf),
}

impl From<String> for Trouble {
    fn from(text: String) -> Self {
        Self::Message(text)
    }
}

/// Everything the window needs.
fn prepare(app: &tauri::App) -> Result<(Office, Updater), Trouble> {
    let folders = app.path();
    let data = folders.app_local_data_dir().map_err(|_| texts::no_folder(texts::VAULT_IO))?;
    let updater = Updater {
        updates: Updates { address: RELEASES.into(), key: KEY.into(), current: env!("CARGO_PKG_VERSION").into() },
        folder: data.join("update"),
        found: Mutex::new(None),
        percent: AtomicU64::new(0),
    };
    let programs = folders.resource_dir().map_err(|_| texts::INCOMPLETE.to_string())?.join("llama");
    let binary = programs.join(if cfg!(windows) { "llama-server.exe" } else { "llama-server" });
    let pdfium = programs.join(if cfg!(windows) { "pdfium.dll" } else { "libpdfium.so" });
    let model = data.join("models").join("Qwen3.5-4B-Q4_K_M.gguf");
    if !binary.is_file() || !pdfium.is_file() || !model.is_file() {
        let kept = updater.updates.unfinished(&updater.folder);
        return Err(kept.map_or_else(|| Trouble::Message(texts::INCOMPLETE.into()), Trouble::Unfinished));
    }
    // The system may have no Documents folder, or it may refuse to write there.
    let clouds: Vec<PathBuf> = ["OneDrive", "OneDriveConsumer", "OneDriveCommercial"]
        .into_iter()
        .filter_map(|name| std::env::var_os(name).map(PathBuf::from))
        .collect();
    let documents = desk::folders(folders.document_dir().ok(), folders.home_dir().ok(), &data, &clouds);
    let desk = Desk::new(&data, &documents, &pdfium, desk::wake(binary, model, std::env::var("SHIRMA_DEVICE").ok()))?;
    Ok((Office { desk }, updater))
}

fn finish_update(app: tauri::AppHandle, installer: PathBuf) -> impl FnOnce(bool) + Send + 'static {
    move |pressed| {
        if !pressed {
            std::process::exit(1);
        }
        if run_installer(&installer).is_ok() {
            std::process::exit(0);
        }
        let end = |_| std::process::exit(1);
        app.dialog().message(texts::INCOMPLETE).title(texts::APP).kind(MessageDialogKind::Error).show(end);
    }
}

fn main() {
    // The default message of a panic may quote the document. Only the place in the code is written.
    std::panic::set_hook(Box::new(|info| {
        if let Some(place) = info.location() {
            eprintln!("panic at {place}");
        }
    }));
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
            if let Some(w) = app.get_webview_window("main") {
                let _ = w.set_title(texts::APP);
            }
            // Dialogs here must not block: the main thread draws them.
            let say = |text: &str| app.dialog().message(text).title(texts::APP);
            match prepare(app) {
                Ok((office, updater)) => {
                    if let Some(text) = office.desk.warning() {
                        say(text).kind(MessageDialogKind::Warning).show(|_| ());
                    }
                    app.manage(office);
                    app.manage(updater);
                    notify::follow(app.handle().clone());
                }
                Err(trouble) => {
                    if let Some(w) = app.get_webview_window("main") {
                        let _ = w.hide();
                    }
                    match trouble {
                        Trouble::Message(text) => {
                            say(&text).kind(MessageDialogKind::Error).show(|_| std::process::exit(1));
                        }
                        // Only on a press: started by itself, a failing installer would open the program again and again.
                        Trouble::Unfinished(installer) => say(texts::UNFINISHED)
                            .kind(MessageDialogKind::Warning)
                            .buttons(MessageDialogButtons::OkCancelCustom(
                                texts::FINISH_UPDATE.into(),
                                texts::CLOSE.into(),
                            ))
                            .show(finish_update(app.handle().clone(), installer)),
                    }
                }
            }
            Ok(())
        })
        .run(tauri::generate_context!());
    if app.is_err() {
        std::process::exit(1);
    }
}
