//! The bundled plugins, which teach the engine more protocols.

use std::{collections::BTreeMap, fs, io, path::Path};

/// Copies the plugins to `work_dir`, the only folder the engine may read them from. Returns their
/// paths there by node type.
///
/// # Errors
///
/// Fails if a plugin cannot be copied.
pub fn install(from: &Path, work_dir: &Path) -> io::Result<BTreeMap<String, String>> {
    const FOLDER: &str = "plugins";

    let target = work_dir.join(FOLDER);
    fs::create_dir_all(&target)?;
    let mut plugins = BTreeMap::new();
    let entries = match fs::read_dir(from) {
        Ok(entries) => entries,
        // Without plugins, their nodes are left out with a notice.
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(plugins),
        Err(error) => return Err(error),
    };
    for entry in entries {
        let path = entry?.path();
        let is_plugin = path
            .extension()
            .is_some_and(|extension| extension == "wasm");
        let (Some(kind), Some(file)) = (path.file_stem(), path.file_name()) else {
            continue;
        };
        if is_plugin {
            fs::copy(&path, target.join(file))?;
            let relative = format!("{FOLDER}/{}", file.to_string_lossy());
            plugins.insert(kind.to_string_lossy().into_owned(), relative);
        }
    }
    Ok(plugins)
}
