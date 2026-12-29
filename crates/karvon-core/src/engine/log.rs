use std::{
    collections::VecDeque,
    sync::{Arc, Mutex},
};

use tokio::io::{AsyncBufReadExt as _, AsyncRead, BufReader};

/// Enough to explain why the engine stopped, without keeping a day of traffic in memory.
const LINES: usize = 200;

/// The last lines the engine wrote.
#[derive(Debug, Clone, Default)]
pub(super) struct Log {
    lines: Arc<Mutex<VecDeque<String>>>,
}

impl Log {
    /// Reads `output` until it ends. The engine would stall if nobody did.
    pub(super) async fn follow(self, output: impl AsyncRead + Unpin) {
        let mut output = BufReader::new(output);
        let mut line = Vec::new();
        while let Ok(1..) = output.read_until(b'\n', &mut line).await {
            self.push(String::from_utf8_lossy(&line).trim_end().to_owned());
            line.clear();
        }
    }

    /// The lines so far, oldest first.
    pub(super) fn text(&self) -> String {
        let lines = self.lines.lock().expect("no thread panics with this lock");
        lines
            .iter()
            .map(String::as_str)
            .collect::<Vec<_>>()
            .join("\n")
    }

    fn push(&self, line: String) {
        let mut lines = self.lines.lock().expect("no thread panics with this lock");
        if lines.len() == LINES {
            lines.pop_front();
        }
        lines.push_back(line);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn only_the_last_lines_are_kept() {
        let output: String = (0..LINES + 5)
            .map(|line| format!("line {line}\n"))
            .collect();
        let log = Log::default();
        log.clone().follow(output.as_bytes()).await;

        let text = log.text();
        assert_eq!(text.lines().count(), LINES);
        assert!(text.starts_with("line 5\n") && text.ends_with("line 204"));
    }

    #[tokio::test]
    async fn text_that_is_not_utf_8_does_not_end_the_log() {
        let log = Log::default();
        log.clone().follow(b"a\xff\nb".as_slice()).await;
        assert_eq!(log.text(), "a\u{fffd}\nb");
    }
}
