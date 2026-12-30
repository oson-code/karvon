//! The app without its window, for `scripts/proofs/tun-app-*.sh`.
//!
//! Reads one command a line and answers each with one line: `ok`, `error <code>: <reason>`, or
//! what was asked for. Arguments: the folder of the programs, the folder of the plugins, and the
//! folder for the data.
#![expect(clippy::print_stdout, reason = "this is how it answers")]

use std::{env::consts::EXE_SUFFIX, io, path::PathBuf};

use karvon_core::{
    session::{Folders, Problem, Session, SessionError},
    system_proxy::SystemDesktop,
};

#[tokio::main]
async fn main() -> Result<(), SessionError> {
    let mut args = std::env::args_os().skip(1).map(PathBuf::from);
    let mut folder = || args.next().ok_or(io::Error::other("a folder is missing"));
    let programs = folder()?;
    let folders = Folders {
        engine: programs.join(format!("karvon-proxy{EXE_SUFFIX}")),
        helper: programs.join(format!("karvon-service{EXE_SUFFIX}")),
        plugins: folder()?,
        data: folder()?,
    };
    let session = Session::open(&folders, SystemDesktop)?;
    let mut line = String::new();
    // Reading blocks this thread; the session works in the others.
    while tokio::task::block_in_place(|| io::stdin().read_line(&mut line))? > 0 {
        let words: Vec<&str> = line.split_whitespace().collect();
        match run(&session, &words).await {
            Ok(answer) => println!("{answer}"),
            Err(error) => {
                let Problem { code, detail } = Problem::from(&error);
                println!("error {code}: {}", detail.replace('\n', " | "));
            }
        }
        line.clear();
    }
    session.close().await;
    Ok(())
}

async fn run(session: &Session, words: &[&str]) -> Result<String, SessionError> {
    match words {
        ["import", file] => {
            let text = std::fs::read_to_string(file)?;
            session.import("Test".into(), text).await?;
        }
        ["tun", "on"] => session.turn_tun_on().await?,
        ["tun", "off"] => session.turn_tun_off().await?,
        ["helper", "install"] => session.install_helper().await?,
        ["helper", "remove"] => session.remove_helper().await?,
        ["select", group, member] => session.select(group, member).await?,
        ["mode", "direct"] => session.set_mode(karvon_core::config::Mode::Direct).await?,
        ["mode", "rule"] => session.set_mode(karvon_core::config::Mode::Rule).await?,
        ["retry"] => session.retry().await?,
        ["chosen", name] => {
            let groups = session.groups().await?;
            let group = groups.into_iter().find(|group| group.name == *name);
            return Ok(group.and_then(|group| group.now).unwrap_or_default());
        }
        ["status"] => {
            let status = serde_json::to_string(&session.status()).map_err(io::Error::from)?;
            return Ok(status);
        }
        _ => return Err(io::Error::other(format!("unknown command {words:?}")).into()),
    }
    Ok("ok".into())
}
