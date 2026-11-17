//! Capability names for a server's tools. A model sees `mcp.github.search_issues` as the
//! tool `mcp_github_search_issues`; providers take tool names of letters, digits, `_` and
//! `-`, at most 64 of them. A tool name that does not fit is shortened and given a mark
//! made from the whole name, so it stays the same from one listing to the next.

use std::collections::BTreeSet;

/// The longest tool name model providers accept.
pub const MOST: usize = 64;

/// FNV-1a: short, stable across runs and builds.
fn mark(text: &str) -> String {
    let mut hash: u32 = 0x811c_9dc5;
    for byte in text.bytes() {
        hash ^= u32::from(byte);
        hash = hash.wrapping_mul(0x0100_0193);
    }
    format!("{hash:08x}")
}

/// `mcp.<server>.<tool>`, unlike every name in `taken`.
pub fn capability(server: &str, tool: &str, taken: &BTreeSet<String>) -> String {
    let plain: String = tool.chars().map(|c| if c.is_ascii_alphanumeric() || c == '_' || c == '-' { c } else { '_' }).collect();
    let name = format!("mcp.{server}.{plain}");
    if name.len() <= MOST && plain == tool && !taken.contains(&name) {
        return name;
    }
    // Shortened, or changed, or like another: marked with the tool's own name.
    let mark = mark(tool);
    let room = MOST - format!("mcp.{server}._{mark}").len();
    let mut name = format!("mcp.{server}.{}_{mark}", &plain[..plain.len().min(room)]);
    let mut n = 2;
    while taken.contains(&name) {
        name = format!("mcp.{server}.{}_{mark}{n}", &plain[..plain.len().min(room.saturating_sub(2))]);
        n += 1;
    }
    name
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_plain_tool_keeps_its_name() {
        assert_eq!(capability("github", "search_issues", &BTreeSet::new()), "mcp.github.search_issues");
    }

    #[test]
    fn other_tools_get_names_a_model_takes_and_that_do_not_change() {
        let none = BTreeSet::new();
        let dotted = capability("fs", "files.read", &none);
        assert!(dotted.starts_with("mcp.fs.files_read_"), "{dotted}");
        assert_eq!(dotted, capability("fs", "files.read", &none));
        // Two tools that would look alike stay apart.
        let taken = BTreeSet::from(["mcp.fs.files_read".to_string()]);
        assert_ne!(capability("fs", "files_read", &taken), "mcp.fs.files_read");
        let long = capability("a-long-server-name12", &"word_".repeat(20), &none);
        assert_eq!(long.len(), MOST);
        let model = long.replace('.', "_");
        assert!(model.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-'));
    }
}
