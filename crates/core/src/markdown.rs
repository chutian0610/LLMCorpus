use crate::repo::{ConfigError, other_error};

/// Splits a Markdown record into its YAML frontmatter and its body.
pub fn split_frontmatter(content: &str) -> Result<(&str, &str), ConfigError> {
    let content = content.trim_start();
    let rest = content
        .strip_prefix("---\n")
        .or_else(|| content.strip_prefix("---\r\n"))
        .ok_or_else(|| other_error("the record has no YAML frontmatter"))?;
    let end = rest
        .find("\n---")
        .ok_or_else(|| other_error("the record frontmatter is unterminated"))?;
    let frontmatter = &rest[..end];
    let body = rest[end + 4..].trim_start_matches(['\n', '\r']);
    Ok((frontmatter, body))
}

/// Splits a Markdown body into its level two sections, keeping their order.
pub fn split_sections(body: &str) -> Vec<(String, String)> {
    let mut sections: Vec<(String, String)> = Vec::new();
    let mut heading: Option<String> = None;
    let mut content = String::new();
    for line in body.lines() {
        if line.starts_with("## ") {
            if let Some(heading) = heading.take() {
                sections.push((heading, content.clone()));
            }
            heading = Some(line.trim().to_string());
            content.clear();
            continue;
        }
        content.push_str(line);
        content.push('\n');
    }
    if let Some(heading) = heading {
        sections.push((heading, content));
    }
    sections
}
