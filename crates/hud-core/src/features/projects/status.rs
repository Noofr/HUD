//! A project's status file (`<projects folder>/status/<project>.md`): stage, next step and milestones.
//! Parsed line by line; edits change only the line they touch, so hand-written notes survive.

use serde_json::{json, Value};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stage {
    Planning,
    Designing,
    Development,
    Refining,
    Live,
}

impl Stage {
    pub fn parse(s: &str) -> Option<Stage> {
        match s.trim().to_lowercase().as_str() {
            "planning" => Some(Stage::Planning),
            "designing" => Some(Stage::Designing),
            "development" => Some(Stage::Development),
            "refining" => Some(Stage::Refining),
            "live" => Some(Stage::Live),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Stage::Planning => "planning",
            Stage::Designing => "designing",
            Stage::Development => "development",
            Stage::Refining => "refining",
            Stage::Live => "live",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Milestone {
    pub text: String,
    pub due: Option<String>,
    pub done: bool,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Status {
    pub stage: Option<Stage>,
    pub next: Option<String>,
    pub milestones: Vec<Milestone>,
}

impl Status {
    pub fn to_json(&self) -> Value {
        let done = self.milestones.iter().filter(|m| m.done).count();
        json!({
            "stage": self.stage.map(Stage::as_str),
            "next": self.next,
            "milestones": self.milestones.iter().map(|m| json!({"text": m.text, "due": m.due, "done": m.done})).collect::<Vec<_>>(),
            "done": done,
            "total": self.milestones.len(),
        })
    }
}

pub const TEMPLATE: &str = "# Status\n\nstage: \nnext: \n\n## Milestones\n";

/// A line without its ending ("\n" or "\r\n").
fn body(line: &str) -> &str {
    line.trim_end_matches('\n').trim_end_matches('\r')
}

/// The value of a `key:` line, if this line is one.
fn field<'a>(line: &'a str, key: &str) -> Option<&'a str> {
    let b = body(line).trim_start();
    let rest = b.strip_prefix(key)?.strip_prefix(':')?;
    Some(rest.trim())
}

/// `(done, due, text)` when the line is a `- [ ]` / `- [x]` milestone.
fn milestone(line: &str) -> Option<(bool, Option<&str>, &str)> {
    let b = body(line).trim_start();
    let (done, rest) = match b.strip_prefix("- [ ] ") {
        Some(r) => (false, r),
        None => (
            true,
            b.strip_prefix("- [x] ")
                .or_else(|| b.strip_prefix("- [X] "))?,
        ),
    };
    let rest = rest.trim();
    let is_date = rest.len() >= 10
        && rest.is_char_boundary(10)
        && rest[..10].char_indices().all(|(i, c)| {
            if i == 4 || i == 7 {
                c == '-'
            } else {
                c.is_ascii_digit()
            }
        });
    if is_date {
        Some((done, Some(&rest[..10]), rest[10..].trim()))
    } else {
        Some((done, None, rest))
    }
}

pub fn parse(text: &str) -> Status {
    let mut s = Status::default();
    for line in text.split_inclusive('\n') {
        if let Some((done, due, t)) = milestone(line) {
            s.milestones.push(Milestone {
                text: t.to_string(),
                due: due.map(str::to_string),
                done,
            });
        } else if s.stage.is_none() && field(line, "stage").is_some() {
            s.stage = field(line, "stage").and_then(Stage::parse);
        } else if s.next.is_none() {
            if let Some(v) = field(line, "next").filter(|v| !v.is_empty()) {
                s.next = Some(v.to_string());
            }
        }
    }
    s
}

/// The line ending the file uses ("\r\n" if its first line has one).
fn eol(text: &str) -> &'static str {
    if text
        .split_inclusive('\n')
        .next()
        .is_some_and(|l| l.ends_with("\r\n"))
    {
        "\r\n"
    } else {
        "\n"
    }
}

/// Replace the first `key:` line (keeping its line ending), or insert one after the first `# ` heading, or at the top.
pub fn set_field(text: &str, key: &str, value: &str) -> String {
    let value = value.replace(['\r', '\n'], " ");
    let lines: Vec<&str> = text.split_inclusive('\n').collect();
    let mut out = String::with_capacity(text.len() + value.len() + 8);
    if let Some(i) = lines.iter().position(|l| field(l, key).is_some()) {
        for (j, l) in lines.iter().enumerate() {
            if j == i {
                out.push_str(&format!("{key}: {value}{}", &l[body(l).len()..]));
            } else {
                out.push_str(l);
            }
        }
        return out;
    }
    let new = format!("{key}: {value}{}", eol(text));
    match lines.iter().position(|l| body(l).starts_with("# ")) {
        Some(h) => {
            for (j, l) in lines.iter().enumerate() {
                out.push_str(l);
                if j == h {
                    if !l.ends_with('\n') {
                        out.push_str(eol(text));
                    }
                    out.push_str(&new);
                }
            }
        }
        None => {
            out.push_str(&new);
            out.push_str(text);
        }
    }
    out
}

/// Flip milestone number `index`, refusing if it is gone, its text is no longer `expect_text`, or its box is no
/// longer `expect_done` (someone else ticked or unticked it since the page last read the file).
pub fn toggle(
    text: &str,
    index: usize,
    expect_text: &str,
    expect_done: bool,
) -> Result<String, &'static str> {
    const STALE: &str = "File changed, refresh";
    let mut seen = 0;
    let mut out = String::with_capacity(text.len());
    let mut hit = false;
    for line in text.split_inclusive('\n') {
        if let Some((done, _, t)) = milestone(line) {
            if seen == index {
                if t != expect_text.trim() || done != expect_done {
                    return Err(STALE);
                }
                let pos = line.find("- [").ok_or(STALE)? + 3;
                let flipped = if &line[pos..pos + 1] == " " { "x" } else { " " };
                out.push_str(&line[..pos]);
                out.push_str(flipped);
                out.push_str(&line[pos + 1..]);
                hit = true;
                seen += 1;
                continue;
            }
            seen += 1;
        }
        out.push_str(line);
    }
    if hit {
        Ok(out)
    } else {
        Err(STALE)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const EX: &str = "# Status\n\nstage: development\nnext: Add the search box\n\n## Milestones\n- [x] 2026-12-01 Offline maps\n- [ ] 2026-12-20 Trip planner\n- [ ] Polish the README\n";

    #[test]
    fn parses_stage_next_and_milestones() {
        let s = parse(EX);
        assert_eq!(s.stage, Some(Stage::Development));
        assert_eq!(s.next.as_deref(), Some("Add the search box"));
        assert_eq!(s.milestones.len(), 3);
        assert!(s.milestones[0].done);
        assert_eq!(s.milestones[0].due.as_deref(), Some("2026-12-01"));
        assert_eq!(s.milestones[2].due, None);
        assert_eq!(s.milestones[2].text, "Polish the README");
        let j = s.to_json();
        assert_eq!(
            (j["done"].as_u64(), j["total"].as_u64()),
            (Some(1), Some(3))
        );
        assert_eq!(j["stage"], "development");
    }

    #[test]
    fn unknown_stage_is_none() {
        assert_eq!(parse("stage: shipping\n").stage, None);
        assert_eq!(parse("stage: LIVE\n").stage, Some(Stage::Live));
    }

    #[test]
    fn set_field_replaces_inserts_and_keeps_other_lines() {
        let out = set_field(EX, "next", "Ship it");
        assert_eq!(
            out,
            EX.replace("next: Add the search box", "next: Ship it")
        );
        assert_eq!(
            set_field("# Status\nnotes\n", "stage", "live"),
            "# Status\nstage: live\nnotes\n"
        );
        assert_eq!(
            set_field("notes\n", "stage", "live"),
            "stage: live\nnotes\n"
        );
    }

    #[test]
    fn toggle_flips_one_line() {
        let out = toggle(EX, 1, "Trip planner", false).unwrap();
        assert_eq!(
            out,
            EX.replace(
                "- [ ] 2026-12-20 Trip planner",
                "- [x] 2026-12-20 Trip planner"
            )
        );
        let back = toggle(&out, 1, "Trip planner", true).unwrap();
        assert_eq!(back, EX);
    }

    #[test]
    fn toggle_refuses_when_text_differs() {
        assert_eq!(
            toggle(EX, 1, "Old text", false),
            Err("File changed, refresh")
        );
        assert_eq!(toggle(EX, 9, "x", false), Err("File changed, refresh"));
    }

    #[test]
    fn toggle_refuses_when_done_state_differs() {
        // an agent already ticked it; a stale page asking to tick it again must not reopen it
        let ticked = toggle(EX, 1, "Trip planner", false).unwrap();
        assert_eq!(
            toggle(&ticked, 1, "Trip planner", false),
            Err("File changed, refresh")
        );
        assert_eq!(toggle(&ticked, 1, "Trip planner", true).unwrap(), EX);
    }

    #[test]
    fn edits_keep_crlf_and_missing_newline() {
        let t = "stage: planning\r\n- [ ] a";
        assert_eq!(
            toggle(t, 0, "a", false).unwrap(),
            "stage: planning\r\n- [x] a"
        );
        assert_eq!(set_field(t, "stage", "live"), "stage: live\r\n- [ ] a");
        let p = parse(t);
        assert_eq!(
            (p.stage, p.milestones[0].text.as_str()),
            (Some(Stage::Planning), "a")
        );
    }
}
