//! Observe only the opening PTY record. The worker owns metadata writes, so the
//! reader cannot race the startup handshake, a stop or verification.
use super::plain::PlainTextFilter;
use crate::adapter::session::{valid_id, Capture, SessionPlan};
use std::{
    io::{self, Write},
    path::{Path, PathBuf},
    sync::mpsc::{self, Receiver, Sender},
};

const HEADER_BYTES: usize = 16 * 1024;
const HEADER_LINES: usize = 24;

type Sink = Option<Box<dyn Write + Send>>;

pub(super) fn observe(
    plan: &SessionPlan,
    cwd: &Path,
    log: Sink,
) -> (Sink, Option<Receiver<String>>) {
    let SessionPlan::Observe(Some(kind)) = plan else {
        return (log, None);
    };
    let (tx, rx) = mpsc::channel();
    let reader = HeaderReader {
        log,
        pending: Some((Header::new(*kind, cwd), tx)),
    };
    (Some(Box::new(reader)), Some(rx))
}

struct HeaderReader {
    log: Sink,
    pending: Option<(Header, Sender<String>)>,
}

impl Write for HeaderReader {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if let Some((header, tx)) = self.pending.as_mut() {
            match header.feed(bytes) {
                Parse::More => {}
                Parse::Stop => self.pending = None,
                Parse::Found(id) => {
                    let _ = tx.send(id);
                    self.pending = None;
                }
            }
        }
        if let Some(log) = self.log.as_mut() {
            log.write_all(bytes)?;
        }
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        self.log.as_mut().map_or(Ok(()), Write::flush)
    }
}

enum Parse {
    More,
    Stop,
    Found(String),
}

enum Stage {
    Banner,
    Separator,
    Directory,
    Fields,
    Closing(String),
}

struct Header {
    kind: Capture,
    cwd: PathBuf,
    filter: PlainTextFilter,
    stage: Stage,
    remaining: usize,
    lines: usize,
}

impl Header {
    fn new(kind: Capture, cwd: &Path) -> Self {
        Self {
            kind,
            cwd: cwd.into(),
            filter: PlainTextFilter::new(),
            stage: Stage::Banner,
            remaining: HEADER_BYTES,
            lines: 0,
        }
    }

    fn feed(&mut self, bytes: &[u8]) -> Parse {
        let n = bytes.len().min(self.remaining);
        self.remaining -= n;
        let plain = self.filter.feed(&bytes[..n]);
        let Ok(text) = std::str::from_utf8(&plain) else {
            return Parse::Stop;
        };
        for line in text.lines() {
            self.lines += 1;
            if self.lines > HEADER_LINES {
                return Parse::Stop;
            }
            let line = line.trim();
            if line.is_empty() && matches!(self.stage, Stage::Banner) {
                continue;
            }
            if !matches!(self.kind, Capture::Codex) {
                return self.event(line);
            }
            match self.codex_line(line) {
                Parse::More => {}
                done => return done,
            }
        }
        if self.remaining == 0 {
            Parse::Stop
        } else {
            Parse::More
        }
    }

    fn codex_line(&mut self, line: &str) -> Parse {
        self.stage = match &self.stage {
            Stage::Banner
                if line
                    .strip_prefix("OpenAI Codex v")
                    .is_some_and(|v| v.starts_with(|c: char| c.is_ascii_digit())) =>
            {
                Stage::Separator
            }
            Stage::Separator if line == "--------" => Stage::Directory,
            Stage::Directory
                if line
                    .strip_prefix("workdir:")
                    .is_some_and(|value| same_directory(&self.cwd, value.trim())) =>
            {
                Stage::Fields
            }
            Stage::Fields => {
                let Some((field, value)) = line.split_once(':') else {
                    return Parse::Stop;
                };
                match field {
                    "session id" if valid_id("codex", value.trim()) => {
                        Stage::Closing(value.trim().into())
                    }
                    "model"
                    | "provider"
                    | "approval"
                    | "sandbox"
                    | "reasoning effort"
                    | "reasoning summaries" => Stage::Fields,
                    _ => return Parse::Stop,
                }
            }
            Stage::Closing(id) if line == "--------" => return Parse::Found(id.clone()),
            _ => return Parse::Stop,
        };
        Parse::More
    }

    fn event(&self, line: &str) -> Parse {
        let (agent, kind, field) = match self.kind {
            Capture::Codex => return Parse::Stop,
            Capture::CodexJson => ("codex", "thread.started", "thread_id"),
            Capture::Gemini => ("gemini", "init", "session_id"),
            Capture::Dsh => ("dsh", "session", "sessionId"),
            Capture::OpenCode => ("opencode", "step_start", "sessionID"),
        };
        let Ok(event) = serde_json::from_str::<serde_json::Value>(line) else {
            return Parse::Stop;
        };
        if event["type"] != kind || event["truncated"] == true {
            return Parse::Stop;
        }
        match event[field].as_str().filter(|id| valid_id(agent, id)) {
            Some(id) => Parse::Found(id.into()),
            None => Parse::Stop,
        }
    }
}

#[cfg(not(windows))]
fn same_directory(cwd: &Path, value: &str) -> bool {
    cwd == Path::new(value)
}

#[cfg(windows)]
fn same_directory(cwd: &Path, value: &str) -> bool {
    fn normalize(path: &str) -> String {
        // Verbatim UNC paths use a different prefix from local drive paths.
        crate::git::strip_verbatim_prefix(PathBuf::from(path.replace('/', r"\")))
            .to_string_lossy()
            .into_owned()
    }
    cwd.to_str()
        .is_some_and(|path| normalize(path).eq_ignore_ascii_case(&normalize(value)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::git::tests::TempRepo;
    use anyhow::{Context, Result};
    use std::fs;

    const ID: &str = "019c87e1-8012-7934-b76d-d9dc3429ea3a";

    fn banner(path: &Path, id: &str) -> String {
        format!("\x1b[6n\x1b[?25l\x1b]0;title\x07OpenAI Codex v0.179.0\r\n--------\r\n\x1b[1mworkdir:\x1b[0m {}\r\nmodel: test\r\nprovider: test\r\napproval: never\r\nsandbox: danger-full-access\r\nreasoning effort: medium\r\nreasoning summaries: none\r\n\x1b[1msession id:\x1b[0m {id}\r\n--------\r\nuser\r\n",path.display())
    }

    #[test]
    fn codex_observes_all_chunk_boundaries_with_or_without_a_log() -> Result<()> {
        let repo = TempRepo::new()?;
        let raw = banner(&repo.0, ID);
        let plan = SessionPlan::Observe(Some(Capture::Codex));
        for split in 0..=raw.len() {
            let (sink, rx) = observe(&plan, &repo.0, None);
            let mut sink = sink.context("missing sink")?;
            let rx = rx.context("missing receiver")?;
            sink.write_all(&raw.as_bytes()[..split])?;
            sink.write_all(&raw.as_bytes()[split..])?;
            assert_eq!(rx.try_recv()?, ID);
            sink.write_all(raw.as_bytes())?;
            assert!(rx.try_recv().is_err());
        }
        let path = repo.0.join("output");
        let (sink, rx) = observe(&plan, &repo.0, Some(Box::new(fs::File::create(&path)?)));
        let mut sink = sink.context("missing sink")?;
        for byte in raw.bytes() {
            sink.write_all(&[byte])?;
        }
        sink.write_all(&[0xff, 0, 0x1b])?;
        sink.flush()?;
        assert_eq!(rx.context("missing receiver")?.try_recv()?, ID);
        assert_eq!(fs::read(path)?, [raw.as_bytes(), &[0xff, 0, 0x1b]].concat());
        Ok(())
    }

    #[test]
    #[cfg(windows)]
    fn codex_matches_verbatim_and_normal_unc_workdirs_without_opening_them() -> Result<()> {
        let _repo = TempRepo::new()?;
        let cwd = Path::new(r"\\test-host\share\worktree");
        assert!(same_directory(cwd, r"\\?\UNC\test-host\share\worktree"));
        assert!(!same_directory(cwd, r"\\?\UNC\other-host\share\worktree"));
        assert!(same_directory(Path::new(r"\\?\C:\worktree"), "c:/worktree"));
        Ok(())
    }

    #[test]
    fn malformed_or_excessive_initial_output_cannot_reopen_capture() -> Result<()> {
        let repo = TempRepo::new()?;
        let valid = banner(&repo.0, ID);
        for prefix in [
            banner(&repo.0.join("other"), ID),
            banner(&repo.0, "no-uuid"),
            banner(&repo.0, ""),
            valid.replace("workdir:", "provider:"),
            valid.replace("session id:", "other:"),
            valid.replace("--------", "user"),
            format!("user\nsession id: {ID}\n"),
            "\n".repeat(HEADER_LINES),
            "a".repeat(HEADER_BYTES),
            format!("\x1b]0;{}\x07", "x".repeat(HEADER_BYTES)),
        ] {
            let (sink, rx) = observe(&SessionPlan::Observe(Some(Capture::Codex)), &repo.0, None);
            let mut sink = sink.context("missing sink")?;
            sink.write_all(prefix.as_bytes())?;
            sink.write_all(valid.as_bytes())?;
            assert!(rx.context("missing receiver")?.try_recv().is_err());
        }
        Ok(())
    }

    #[test]
    fn json_capture_is_opt_in_and_only_reads_the_first_event() -> Result<()> {
        let repo = TempRepo::new()?;
        let event = b"{\"type\":\"session\",\"sessionId\":\"session-one\"}\r\n";
        let (sink, rx) = observe(&SessionPlan::Independent, &repo.0, None);
        assert!(sink.is_none() && rx.is_none());
        for prefix in [
            "{\"type\":\"text\"}\n",
            "{\"type\":\"session\",\"sessionId\":\"wrong\",\"truncated\":true}\n",
            "other output\n",
        ] {
            let (sink, rx) = observe(&SessionPlan::Observe(Some(Capture::Dsh)), &repo.0, None);
            let mut sink = sink.context("missing sink")?;
            sink.write_all(prefix.as_bytes())?;
            sink.write_all(event)?;
            assert!(rx.context("missing receiver")?.try_recv().is_err());
        }
        Ok(())
    }
}
