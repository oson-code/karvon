use std::io;

use windows::Win32::UI::Shell::FOLDERID_System;

use super::succeeds;
use crate::windows::known_folder;

/// The system asks the engine for names. The engine sets this up for its own card, and Windows
/// forgets it together with the card when the engine ends, in whatever way.
#[derive(Debug)]
pub(crate) struct EngineDns;

impl EngineDns {
    /// Forgets the answers from before the engine, which would be used for as long as their servers
    /// allowed.
    pub(crate) async fn set() -> io::Result<Self> {
        forget_answers().await;
        Ok(Self)
    }
}

/// Removes the answers of the engine. Its card, routes and filters are gone already.
pub(crate) async fn clean_up() {
    forget_answers().await;
}

async fn forget_answers() {
    if let Ok(system) = known_folder(&FOLDERID_System) {
        succeeds(system.join("ipconfig.exe"), &["/flushdns"]).await;
    }
}
