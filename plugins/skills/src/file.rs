//! The `SKILL.md` text form of a skill (agentskills format): YAML front matter with
//! `name` and `description`, then the Markdown body. Other front matter fields
//! (license, metadata, allowed tools) are not kept, and neither are files that sit
//! beside a `SKILL.md` in a skill folder: a skill here is its text.

use axon_contracts::skills::Skill;
use yaml_rust2::YamlLoader;

/// Longest name the format allows.
pub const NAME_CHARS: usize = 64;
/// Longest description the format allows.
pub const DESCRIPTION_CHARS: usize = 1024;

/// Whether `name` is a name the format allows: lowercase letters, digits and single
/// hyphens, not at either end.
pub fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= NAME_CHARS
        && !name.starts_with('-')
        && !name.ends_with('-')
        && !name.contains("--")
        && name.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

/// The nearest allowed name: "Reply to Landlord" → "reply-to-landlord". Empty when
/// nothing of the name survives.
pub fn slug(name: &str) -> String {
    let mut out = String::new();
    for c in name.trim().chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_lowercase());
        } else if !out.is_empty() && !out.ends_with('-') {
            out.push('-');
        }
    }
    out.truncate(NAME_CHARS);
    out.trim_end_matches('-').to_string()
}

/// One line, single spaces.
pub fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// A skill from the text of a `SKILL.md`. None when the text has no front matter with
/// a usable name and a description.
pub fn parse(text: &str) -> Option<Skill> {
    let text = text.trim_start_matches('\u{feff}').replace("\r\n", "\n");
    let rest = text.trim_start().strip_prefix("---")?;
    let rest = rest.strip_prefix('\n')?;
    // The front matter ends at the first line that is only `---`.
    let mut front_len = None;
    let mut at = 0;
    for line in rest.split_inclusive('\n') {
        if line.trim_end() == "---" {
            front_len = Some((at, at + line.len()));
            break;
        }
        at += line.len();
    }
    let (front_end, body_start) = front_len?;
    let docs = YamlLoader::load_from_str(&rest[..front_end]).ok()?;
    let front = docs.first()?;
    let name = slug(front["name"].as_str()?);
    let description = one_line(front["description"].as_str()?);
    if name.is_empty() || description.is_empty() {
        return None;
    }
    Some(Skill { name, description, body: rest[body_start..].trim().to_string() })
}

/// The skill as the text of a `SKILL.md`.
pub fn format(skill: &Skill) -> String {
    // A JSON string is a YAML double-quoted scalar, which keeps any description safe.
    let description = serde_json::to_string(&skill.description).unwrap_or_default();
    format!("---\nname: {}\ndescription: {}\n---\n\n{}\n", skill.name, description, skill.body.trim())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_written_for_another_assistant_is_read() {
        let text = "\u{feff}---\r\nname: Reply to Landlord\r\ndescription: >\r\n  How to answer the landlord:\r\n  tone and format.\r\nlicense: MIT\r\nmetadata:\r\n  author: someone\r\n---\r\n\r\n# Steps\r\n\r\n1. Thank them.\r\n---\r\nnot front matter\r\n";
        let s = parse(text).unwrap();
        assert_eq!(s.name, "reply-to-landlord");
        assert_eq!(s.description, "How to answer the landlord: tone and format.");
        assert_eq!(s.body, "# Steps\n\n1. Thank them.\n---\nnot front matter");
    }

    #[test]
    fn what_is_written_reads_back_the_same() {
        let s = Skill {
            name: "weekly-report".into(),
            description: "When the user asks for \"the report\": what goes in, and in which order".into(),
            body: "1. Numbers first.\n2. Then risks.".into(),
        };
        assert_eq!(parse(&format(&s)).unwrap(), s);
    }

    #[test]
    fn text_without_front_matter_is_not_a_skill() {
        assert!(parse("# Just a document").is_none());
        assert!(parse("---\nname: x\n").is_none(), "front matter never closed");
        assert!(parse("---\nname: x\n---\nbody").is_none(), "no description");
        assert!(parse("---\nname: 房东\ndescription: d\n---\nbody").is_none(), "nothing of the name is allowed");
    }

    #[test]
    fn names_follow_the_format() {
        assert!(valid_name("reply-to-landlord") && valid_name("a1"));
        for bad in ["", "-a", "a-", "a--b", "Reply", "a b", "房东", &"a".repeat(65)] {
            assert!(!valid_name(bad), "{bad}");
        }
        assert_eq!(slug("  PDF: fill & sign  "), "pdf-fill-sign");
    }
}
