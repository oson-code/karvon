use std::{env, error::Error, fmt::Write as _, fs, path::Path};

const LOCALES: &str = "../locales";

fn main() -> Result<(), Box<dyn Error>> {
    list_locales()?;
    tauri_build::build();
    Ok(())
}

/// Generates the list of bundled languages, so adding a file to `locales/` is enough.
fn list_locales() -> Result<(), Box<dyn Error>> {
    println!("cargo:rerun-if-changed={LOCALES}");
    let mut files = fs::read_dir(LOCALES)?
        .map(|entry| entry?.path().canonicalize())
        .collect::<Result<Vec<_>, _>>()?;
    files.retain(|path| {
        path.extension()
            .is_some_and(|extension| extension == "json")
    });
    files.sort();

    let mut list = String::from("&[");
    for path in &files {
        let code = path.file_stem().and_then(|stem| stem.to_str());
        let code = code.ok_or("locale file names must be UTF-8")?;
        write!(list, "({code:?}, include_str!({path:?})),")?;
    }
    list.push(']');
    fs::write(Path::new(&env::var("OUT_DIR")?).join("locales.rs"), list)?;
    Ok(())
}
