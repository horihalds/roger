mod audio;
mod identity;
mod open_link;
mod settings;
mod util;
mod voice;

use std::path::PathBuf;

use tauri::async_runtime::spawn_blocking;
use tauri::{AppHandle, Manager};

fn app_data_dir(app: &AppHandle) -> Result<PathBuf, String> {
    app.path()
        .app_data_dir()
        .map_err(|err| format!("failed to resolve app data directory: {err}"))
}

async fn run_blocking<T, F>(func: F) -> Result<T, String>
where
    T: Send + 'static,
    F: FnOnce() -> Result<T, String> + Send + 'static,
{
    spawn_blocking(func)
        .await
        .map_err(|err| format!("background task failed: {err}"))?
}

#[tauri::command]
fn identity_status(app: AppHandle) -> Result<identity::IdentityStatus, String> {
    identity::identity_status(&app_data_dir(&app)?)
}

#[tauri::command]
fn identity_generate(app: AppHandle) -> Result<identity::IdentityStatus, String> {
    identity::generate_identity(&app_data_dir(&app)?)
}

#[tauri::command]
fn identity_import(
    app: AppHandle,
    private_key_hex: String,
) -> Result<identity::IdentityStatus, String> {
    identity::import_identity(&app_data_dir(&app)?, &private_key_hex)
}

#[tauri::command]
fn identity_export(app: AppHandle) -> Result<identity::IdentityExport, String> {
    identity::export_identity(&app_data_dir(&app)?)
}

#[tauri::command]
fn identity_sign(app: AppHandle, purpose: String, challenge_hex: String) -> Result<String, String> {
    identity::sign_challenge(&app_data_dir(&app)?, &purpose, &challenge_hex)
}

#[tauri::command]
fn settings_load(app: AppHandle) -> Result<settings::Settings, String> {
    settings::load_settings(&app_data_dir(&app)?)
}

#[tauri::command]
fn settings_save(
    app: AppHandle,
    settings: settings::Settings,
) -> Result<settings::Settings, String> {
    settings::save_settings(&app_data_dir(&app)?, &settings)
}

#[tauri::command]
fn audio_list_devices() -> Result<Vec<audio::AudioDeviceInfo>, String> {
    audio::list_audio_devices()
}

#[tauri::command]
fn open_external_link(url: String) -> Result<(), String> {
    open_link::open_external_url(&url)
}

#[tauri::command]
async fn voice_start(
    app: AppHandle,
    args: voice::VoiceStartArgs,
) -> Result<voice::VoiceStarted, String> {
    let handle = app.clone();
    run_blocking(move || voice::start_voice(&handle, args)).await
}

#[tauri::command]
async fn voice_stop(app: AppHandle) -> Result<(), String> {
    let handle = app.clone();
    run_blocking(move || {
        voice::stop_voice(&handle.state::<voice::AppState>());
        Ok(())
    })
    .await
}

#[tauri::command]
fn voice_set_muted(app: AppHandle, muted: bool) -> Result<(), String> {
    voice::set_muted(&app.state::<voice::AppState>(), muted)
}

#[tauri::command]
fn voice_set_deafened(app: AppHandle, deafened: bool) -> Result<(), String> {
    voice::set_deafened(&app.state::<voice::AppState>(), deafened)
}

#[tauri::command]
fn voice_set_user_volume(app: AppHandle, stream_id: String, volume: f64) -> Result<(), String> {
    voice::set_stream_volume(&app.state::<voice::AppState>(), &stream_id, volume)
}

#[tauri::command]
async fn voice_set_input_device(
    app: AppHandle,
    device_id: String,
) -> Result<voice::DeviceInUse, String> {
    let handle = app.clone();
    run_blocking(move || voice::set_input_device(&handle.state::<voice::AppState>(), device_id))
        .await
}

#[tauri::command]
async fn voice_set_output_device(
    app: AppHandle,
    device_id: String,
) -> Result<voice::DeviceInUse, String> {
    let handle = app.clone();
    run_blocking(move || voice::set_output_device(&handle.state::<voice::AppState>(), device_id))
        .await
}

pub fn run() {
    let app = tauri::Builder::default()
        .manage(voice::AppState::default())
        .invoke_handler(tauri::generate_handler![
            identity_status,
            identity_generate,
            identity_import,
            identity_export,
            identity_sign,
            settings_load,
            settings_save,
            audio_list_devices,
            open_external_link,
            voice_start,
            voice_stop,
            voice_set_muted,
            voice_set_deafened,
            voice_set_user_volume,
            voice_set_input_device,
            voice_set_output_device,
        ])
        .build(tauri::generate_context!())
        .expect("error while building roger desktop");
    app.run(|app_handle, event| {
        if matches!(
            event,
            tauri::RunEvent::Exit | tauri::RunEvent::ExitRequested { .. }
        ) {
            voice::stop_voice(&app_handle.state::<voice::AppState>());
        }
    });
}
