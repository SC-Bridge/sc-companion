use crate::Parser;
use companion_core::Event;
use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::PathBuf;
use std::time::Duration;

const LOGIN_MARKER: &[u8] = br#"nickname=""#;
const CHUNK: usize = 64 * 1024;

/// Follows a `Game.log` and hands each event to a callback.
///
/// On start it replays from the last login line, so the session's state
/// (handle, ship, location) is known straight away. Only whole lines reach
/// the parser: a line the game has half written waits for its newline. When
/// the game starts again and the file shrinks, the tailer starts from the top.
pub struct Tailer {
    path: PathBuf,
    parser: Parser,
    offset: u64,
    partial: Vec<u8>,
}

impl Tailer {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into(), parser: Parser::new(), offset: 0, partial: Vec::new() }
    }

    /// Positions the tailer at the start of the last login line, or at the
    /// end of the file when there is none.
    pub fn seek_to_last_session(&mut self) -> io::Result<()> {
        let mut file = File::open(&self.path)?;
        self.offset = last_session_start(&mut file)?;
        self.partial.clear();
        Ok(())
    }

    /// How far into the file the tailer has read, counting only whole lines.
    pub fn offset(&self) -> u64 {
        self.offset - self.partial.len() as u64
    }

    /// Carries on from an [`offset`](Self::offset) saved earlier, so lines
    /// already handled are not handled again.
    pub fn resume_at(&mut self, offset: u64) {
        self.offset = offset;
        self.partial.clear();
    }

    /// Reads what has been written since the last call and returns the events
    /// it completed.
    pub fn poll(&mut self) -> io::Result<Vec<Event>> {
        let mut file = File::open(&self.path)?;
        let len = file.metadata()?.len();
        if len < self.offset {
            // The game started a new log over the old one.
            self.offset = 0;
            self.partial.clear();
            self.parser = Parser::new();
        }
        if len == self.offset {
            return Ok(Vec::new());
        }
        file.seek(SeekFrom::Start(self.offset))?;
        let mut buf = Vec::with_capacity((len - self.offset) as usize);
        file.take(len - self.offset).read_to_end(&mut buf)?;
        self.offset += buf.len() as u64;
        Ok(self.feed(&buf))
    }

    /// Polls until `keep_going` returns false, sending each event to `on_event`.
    pub fn run(
        &mut self,
        interval: Duration,
        mut keep_going: impl FnMut() -> bool,
        mut on_event: impl FnMut(Event),
    ) -> io::Result<()> {
        while keep_going() {
            for event in self.poll()? {
                on_event(event);
            }
            std::thread::sleep(interval);
        }
        Ok(())
    }

    fn feed(&mut self, bytes: &[u8]) -> Vec<Event> {
        self.partial.extend_from_slice(bytes);
        let mut events = Vec::new();
        let mut start = 0;
        while let Some(nl) = self.partial[start..].iter().position(|&b| b == b'\n') {
            let line = String::from_utf8_lossy(&self.partial[start..start + nl]);
            if let Some(event) = self.parser.parse(&line) {
                events.push(event);
            }
            start += nl + 1;
        }
        self.partial.drain(..start);
        events
    }
}

/// Byte offset of the start of the last line holding a login marker, or the
/// file's length when there is none.
fn last_session_start(file: &mut File) -> io::Result<u64> {
    let size = file.seek(SeekFrom::End(0))?;
    let mut end = size;
    let mut buf = vec![0u8; CHUNK + LOGIN_MARKER.len()];
    while end > 0 {
        let start = end.saturating_sub(CHUNK as u64);
        // Overlap chunks by the marker's length so a marker split across a
        // chunk boundary is still found.
        let read_end = (end + LOGIN_MARKER.len() as u64).min(size);
        let len = (read_end - start) as usize;
        file.seek(SeekFrom::Start(start))?;
        file.read_exact(&mut buf[..len])?;
        let chunk = &buf[..len];
        if let Some(at) = chunk.windows(LOGIN_MARKER.len()).rposition(|w| w == LOGIN_MARKER) {
            return line_start(file, start + at as u64);
        }
        end = start;
    }
    Ok(size)
}

/// Walks back from `pos` to the byte after the previous newline.
fn line_start(file: &mut File, pos: u64) -> io::Result<u64> {
    let mut cursor = pos;
    let mut buf = vec![0u8; CHUNK];
    while cursor > 0 {
        let start = cursor.saturating_sub(CHUNK as u64);
        let len = (cursor - start) as usize;
        file.seek(SeekFrom::Start(start))?;
        file.read_exact(&mut buf[..len])?;
        if let Some(nl) = buf[..len].iter().rposition(|&b| b == b'\n') {
            return Ok(start + nl as u64 + 1);
        }
        cursor = start;
    }
    Ok(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    struct TempLog(PathBuf);

    impl TempLog {
        fn new(name: &str) -> Self {
            let path = std::env::temp_dir().join(format!("gamelog-test-{}-{name}.log", std::process::id()));
            let _ = std::fs::remove_file(&path);
            File::create(&path).unwrap();
            Self(path)
        }
        fn append(&self, text: &str) {
            let mut f = std::fs::OpenOptions::new().append(true).open(&self.0).unwrap();
            f.write_all(text.as_bytes()).unwrap();
        }
        fn replace(&self, text: &str) {
            std::fs::write(&self.0, text).unwrap();
        }
    }

    impl Drop for TempLog {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.0);
        }
    }

    const LOGIN: &str = "<2026-12-19T04:55:41.662Z> [Notice] <Expect Incoming Connection> nickname=\"TestPilot\" playerGEID=200000000001 [Team_Network]\r\n";
    const ARMISTICE: &str = "<2026-12-19T05:00:00.000Z> Added notification \"Entering Armistice Zone\"\r\n";

    #[test]
    fn half_written_line_waits_for_its_newline() {
        let log = TempLog::new("partial");
        let mut t = Tailer::new(&log.0);
        log.append("<2026-12-19T05:00:00.000Z> Added notification \"Entering Arm");
        assert!(t.poll().unwrap().is_empty());
        log.append("istice Zone\"\r\n");
        let events = t.poll().unwrap();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].kind, "armistice_entered");
    }

    #[test]
    fn starts_at_the_last_login() {
        let log = TempLog::new("session");
        log.replace(&format!("{LOGIN}{ARMISTICE}{LOGIN}{ARMISTICE}"));
        let mut t = Tailer::new(&log.0);
        t.seek_to_last_session().unwrap();
        let kinds: Vec<_> = t.poll().unwrap().into_iter().map(|e| e.kind).collect();
        assert_eq!(kinds, ["player_login", "armistice_entered"]);
    }

    #[test]
    fn no_login_means_only_new_lines() {
        let log = TempLog::new("nologin");
        log.replace(ARMISTICE);
        let mut t = Tailer::new(&log.0);
        t.seek_to_last_session().unwrap();
        assert!(t.poll().unwrap().is_empty());
        log.append(ARMISTICE);
        assert_eq!(t.poll().unwrap().len(), 1);
    }

    #[test]
    fn login_far_back_across_chunks_is_found() {
        let log = TempLog::new("chunks");
        let filler = "<2026-12-19T05:00:00.000Z> [Notice] filler line\r\n".repeat(5000);
        log.replace(&format!("{LOGIN}{filler}"));
        let mut t = Tailer::new(&log.0);
        t.seek_to_last_session().unwrap();
        assert_eq!(t.offset, 0);
    }

    #[test]
    fn resuming_skips_lines_already_read_but_not_a_half_line() {
        let log = TempLog::new("resume");
        log.replace(&format!("{LOGIN}{ARMISTICE}<2026-12-19T05:00:00.000Z> Added notification \"Entering Arm"));
        let mut first = Tailer::new(&log.0);
        assert_eq!(first.poll().unwrap().len(), 2);
        let saved = first.offset();
        assert_eq!(saved, (LOGIN.len() + ARMISTICE.len()) as u64);

        log.append("istice Zone\"\r\n");
        let mut second = Tailer::new(&log.0);
        second.resume_at(saved);
        let kinds: Vec<_> = second.poll().unwrap().into_iter().map(|e| e.kind).collect();
        assert_eq!(kinds, ["armistice_entered"]);
    }

    #[test]
    fn a_new_shorter_log_starts_from_the_top() {
        let log = TempLog::new("restart");
        log.replace(&format!("{LOGIN}{ARMISTICE}{ARMISTICE}"));
        let mut t = Tailer::new(&log.0);
        t.poll().unwrap();
        log.replace(LOGIN);
        let kinds: Vec<_> = t.poll().unwrap().into_iter().map(|e| e.kind).collect();
        assert_eq!(kinds, ["player_login"]);
    }
}
