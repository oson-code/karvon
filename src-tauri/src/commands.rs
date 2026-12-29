use std::path::PathBuf;

use karvon_core::engine::EngineCommand;
use tauri::State;

use crate::{error::CommandError, locale::Locale, tray::Tray};

/// Name of the bundled engine, which sits next to the app's own executable.
const ENGINE: &str = if cfg!(windows) {
    "karvon-proxy.exe"
} else {
    "karvon-proxy"
};

#[tauri::command(async)]
pub(crate) fn engine_version() -> Result<String, CommandError> {
    let output = EngineCommand::new(engine_path()?, std::env::temp_dir())
        .version()
        .output()?;
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_owned())
}

#[tauri::command]
pub(crate) fn set_language(language: &str, tray: State<'_, Tray>) -> Result<(), CommandError> {
    let locale =
        Locale::find(language).ok_or_else(|| CommandError::UnknownLanguage(language.to_owned()))?;
    tray.translate(&locale)?;
    Ok(())
}

fn engine_path() -> std::io::Result<PathBuf> {
    Ok(std::env::current_exe()?.with_file_name(ENGINE))
}
