//! What the window can ask for. Each command does one thing with the session.

use std::collections::BTreeMap;

use karvon_core::{
    config::Mode,
    engine::EngineCommand,
    profiles::ProfileId,
    session::{Group, Problem, SessionError, Status},
};
use serde_json::Value;
use tauri::{AppHandle, State};

use crate::{
    core::{self, Core},
    interface,
    locale::{self, Locale},
    tray, window,
};

type Answer<T> = Result<T, Problem>;

#[tauri::command]
pub(crate) fn status(core: State<'_, Core>) -> Answer<Status> {
    Ok(core.session()?.status())
}

#[tauri::command]
pub(crate) async fn groups(core: State<'_, Core>) -> Answer<Vec<Group>> {
    answer(core.session()?.groups().await)
}

#[tauri::command]
pub(crate) async fn subscribe(link: String, core: State<'_, Core>) -> Answer<()> {
    answer(core.session()?.subscribe(&link).await)
}

#[tauri::command]
pub(crate) async fn import_profile(
    name: String,
    text: String,
    core: State<'_, Core>,
) -> Answer<()> {
    answer(core.session()?.import(name, text).await)
}

#[tauri::command]
pub(crate) async fn update_profile(id: ProfileId, core: State<'_, Core>) -> Answer<()> {
    answer(core.session()?.update(id).await)
}

#[tauri::command]
pub(crate) async fn activate_profile(id: ProfileId, core: State<'_, Core>) -> Answer<()> {
    answer(core.session()?.activate(id).await)
}

#[tauri::command]
pub(crate) async fn rename_profile(
    id: ProfileId,
    name: String,
    core: State<'_, Core>,
) -> Answer<()> {
    answer(core.session()?.rename(id, name).await)
}

#[tauri::command]
pub(crate) async fn remove_profile(id: ProfileId, core: State<'_, Core>) -> Answer<()> {
    answer(core.session()?.remove(id).await)
}

#[tauri::command]
pub(crate) async fn set_mode(mode: Mode, core: State<'_, Core>) -> Answer<()> {
    answer(core.session()?.set_mode(mode).await)
}

#[tauri::command]
pub(crate) async fn turn_proxy_on(core: State<'_, Core>) -> Answer<()> {
    answer(core.session()?.turn_proxy_on().await)
}

#[tauri::command]
pub(crate) async fn turn_proxy_off(core: State<'_, Core>) -> Answer<()> {
    answer(core.session()?.turn_proxy_off().await)
}

#[tauri::command]
pub(crate) async fn turn_tun_on(core: State<'_, Core>) -> Answer<()> {
    answer(core.session()?.turn_tun_on().await)
}

#[tauri::command]
pub(crate) async fn turn_tun_off(core: State<'_, Core>) -> Answer<()> {
    answer(core.session()?.turn_tun_off().await)
}

#[tauri::command]
pub(crate) async fn has_helper(core: State<'_, Core>) -> Answer<bool> {
    Ok(core.session()?.has_helper().await)
}

#[tauri::command]
pub(crate) async fn install_helper(core: State<'_, Core>) -> Answer<()> {
    answer(core.session()?.install_helper().await)
}

#[tauri::command]
pub(crate) async fn remove_helper(core: State<'_, Core>) -> Answer<()> {
    answer(core.session()?.remove_helper().await)
}

#[tauri::command]
pub(crate) async fn retry(core: State<'_, Core>) -> Answer<()> {
    answer(core.session()?.retry().await)
}

#[tauri::command]
pub(crate) async fn select(
    group: String,
    member: String,
    app: AppHandle,
    core: State<'_, Core>,
) -> Answer<()> {
    let session = core.session()?;
    answer(session.select(&group, &member).await)?;
    // The engine changed, not the session, so nobody else tells the tray.
    interface::refresh(&app, session).await;
    Ok(())
}

#[tauri::command]
pub(crate) async fn test_group(group: String, core: State<'_, Core>) -> Answer<()> {
    answer(core.session()?.test(&group).await)
}

#[tauri::command(async)]
pub(crate) fn engine_version() -> Answer<String> {
    answer(ask_version())
}

/// The language files the user added, by language code.
#[tauri::command(async)]
pub(crate) fn added_languages(app: AppHandle) -> BTreeMap<String, Value> {
    locale::added(&app)
}

#[tauri::command(async)]
pub(crate) fn set_language(language: &str, app: AppHandle) {
    tray::translate(&app, Locale::find(language, &app).unwrap_or_default());
}

#[tauri::command]
pub(crate) fn minimize(app: AppHandle) {
    if let Some(window) = window::main(&app) {
        let _ = window.minimize();
    }
}

#[tauri::command]
pub(crate) fn quit(app: AppHandle) {
    app.exit(0);
}

fn ask_version() -> Result<String, SessionError> {
    let command = EngineCommand::new(core::engine_path()?, std::env::temp_dir());
    let output = command.version().output()?;
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_owned())
}

fn answer<T>(result: Result<T, SessionError>) -> Answer<T> {
    result.map_err(|error| Problem::from(&error))
}
