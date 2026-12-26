//! Capped append-only text log (the pages' own errors in `ui.log`).

use std::io::Write;
use std::path::Path;

const CAP_BYTES: u64 = 200_000;

/// Append `YYYY-MM-DD HH:MM:SS <line>`; the file is emptied first when it is over 200 000 bytes.
/// Newlines in `line` become spaces and it is cut to 500 chars. I/O errors are ignored.
pub fn append_capped(path: &Path, line: &str) {
    let line: String = line.chars().take(500).collect::<String>().replace('\n', " ");
    let _ = write(path, &line);
}

fn write(path: &Path, line: &str) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    if std::fs::metadata(path).is_ok_and(|m| m.len() > CAP_BYTES) {
        std::fs::write(path, "")?;
    }
    let mut f = std::fs::OpenOptions::new().create(true).append(true).open(path)?;
    writeln!(f, "{} {}", chrono::Local::now().format("%Y-%m-%d %H:%M:%S"), line)
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_line_says_the_day_as_well_as_the_time() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("hud.log");
        super::append_capped(&p, "hello");
        let line = std::fs::read_to_string(&p).unwrap();
        let stamp = line.strip_suffix(" hello\n").unwrap();
        assert!(chrono::NaiveDateTime::parse_from_str(stamp, "%Y-%m-%d %H:%M:%S").is_ok(), "{line}");
    }
}
