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
    let mut fence: Option<usize> = None;
    for line in body.lines() {
        if let Some(marker) = fence_marker(line) {
            match fence {
                Some(open) if marker >= open && is_fence_close(line) => fence = None,
                Some(_) => {}
                None => fence = Some(marker),
            }
            content.push_str(line);
            content.push('\n');
            continue;
        }
        if fence.is_none() && line.starts_with("## ") {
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

/// Wraps content in a fenced code block that no fence inside the content can close.
pub fn fence_content(content: &str) -> String {
    let fence = "`".repeat(fence_length(content));
    format!("{fence}markdown\n{}\n{fence}\n", content.trim_end())
}

/// Returns the content of the first fenced code block inside the given text.
pub fn extract_fenced(content: &str) -> Option<String> {
    let lines: Vec<&str> = content.lines().collect();
    let mut index = 0;
    while index < lines.len() {
        let Some(marker) = fence_marker(lines[index]) else {
            index += 1;
            continue;
        };
        let mut body = Vec::new();
        let mut cursor = index + 1;
        while cursor < lines.len() {
            if let Some(close) = fence_marker(lines[cursor])
                && close >= marker
                && is_fence_close(lines[cursor])
            {
                break;
            }
            body.push(lines[cursor]);
            cursor += 1;
        }
        return Some(body.join("\n"));
    }
    None
}

/// Returns the length of the longest backtick run inside the content.
fn fence_length(content: &str) -> usize {
    let mut longest = 0;
    let mut current = 0;
    for character in content.chars() {
        if character == '`' {
            current += 1;
            longest = longest.max(current);
        } else {
            current = 0;
        }
    }
    longest.max(2) + 1
}

/// Returns the number of backticks that open or close a fence.
fn fence_marker(line: &str) -> Option<usize> {
    let trimmed = line.trim_start();
    if !trimmed.starts_with("```") {
        return None;
    }
    Some(
        trimmed
            .chars()
            .take_while(|character| *character == '`')
            .count(),
    )
}

/// Reports whether the line closes an open fence.
fn is_fence_close(line: &str) -> bool {
    line.trim().trim_matches('`').is_empty()
}
