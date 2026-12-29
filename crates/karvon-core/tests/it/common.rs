//! What the tests with the real engine share.

use std::{
    fs,
    io::{Read as _, Write as _},
    net::{Ipv4Addr, TcpListener},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicU16, AtomicU32, Ordering},
        mpsc,
    },
    thread,
};

use karvon_core::system_proxy::{Desktop, DesktopProxy};

/// `src-tauri`, which holds the built engine and plugins.
pub(crate) fn tauri_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../src-tauri")
}

/// The engine built for this system.
pub(crate) fn engine_binary() -> PathBuf {
    fs::read_dir(tauri_dir().join("binaries"))
        .expect("the engine is built")
        .map(|entry| entry.expect("readable folder").path())
        .find(|path| {
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            name.starts_with("karvon-proxy-") && name.contains(std::env::consts::ARCH)
        })
        .expect("the engine is built for this system")
}

/// A port for one test. It is lower than those the system chooses itself, so that no server of
/// another test can get it before it is used, and far from the next one, because a session takes
/// the port after it if this one is busy.
pub(crate) fn free_port() -> u16 {
    static NEXT: AtomicU16 = AtomicU16::new(21_000);
    loop {
        let port = NEXT.fetch_add(50, Ordering::Relaxed);
        if TcpListener::bind((Ipv4Addr::LOCALHOST, port)).is_ok() {
            return port;
        }
    }
}

/// A folder of one test, deleted with it.
pub(crate) struct TempDir(PathBuf);

impl TempDir {
    pub(crate) fn new() -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let name = format!(
            "karvon-test-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        );
        let dir = std::env::temp_dir().join(name);
        fs::create_dir_all(&dir).expect("a writable temporary folder");
        Self(dir)
    }

    pub(crate) fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// Answers every request with `answer`; returns the server's address and the requests it gets.
pub(crate) fn serve(answer: String) -> (String, mpsc::Receiver<String>) {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).expect("a free port");
    let address = listener.local_addr().expect("a bound socket");
    let (sender, requests) = mpsc::channel();
    thread::spawn(move || {
        for client in listener.incoming() {
            let mut client = client.expect("a connection");
            let mut request = [0; 4096];
            let length = client.read(&mut request).unwrap_or(0);
            let _ = sender.send(String::from_utf8_lossy(&request[..length]).into_owned());
            let _ = client.write_all(answer.as_bytes());
        }
    });
    (format!("http://{address}/s3cret?token=s3cret"), requests)
}

/// An answer with `headers`, each ending in a line break.
pub(crate) fn ok(headers: &str, body: &str) -> String {
    let length = body.len();
    format!(
        "HTTP/1.1 200 OK\r\nContent-Length: {length}\r\nConnection: close\r\n{headers}\r\n{body}"
    )
}

/// A desktop that exists only in one test.
#[derive(Clone, Default)]
pub(crate) struct FakeDesktop {
    settings: Arc<Mutex<DesktopProxy>>,
    /// Reports success without changing anything, as `gsettings` does without a session.
    pub(crate) ignores_changes: bool,
}

impl FakeDesktop {
    pub(crate) fn get(&self) -> DesktopProxy {
        self.settings
            .lock()
            .expect("no test panics with this lock")
            .clone()
    }

    pub(crate) fn set(&self, settings: DesktopProxy) {
        *self.settings.lock().expect("no test panics with this lock") = settings;
    }
}

impl Desktop for FakeDesktop {
    fn read(&self) -> Result<DesktopProxy, sysproxy::Error> {
        Ok(self.get())
    }

    fn write(&self, settings: &DesktopProxy) -> Result<(), sysproxy::Error> {
        if !self.ignores_changes {
            self.set(settings.clone());
        }
        Ok(())
    }
}
