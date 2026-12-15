use std::{
    path::{Path, PathBuf},
    process::Command,
};

use crate::{
    config::Config,
    repo::{ConfigError, other_error},
};

/// Returns the current HEAD commit of the repository, if the repository has any commit.
pub fn head_commit(repository: &Path) -> Result<Option<String>, ConfigError> {
    let output = run(repository, &["rev-parse", "HEAD"])?;
    if !output.status.success() {
        return Ok(None);
    }
    let commit = String::from_utf8_lossy(&output.stdout).trim().to_string();
    if commit.is_empty() {
        return Ok(None);
    }
    Ok(Some(commit))
}

/// Stages the given paths and creates exactly one commit that contains only those paths.
pub fn commit_paths(
    repository: &Path,
    config: &Config,
    paths: &[PathBuf],
    message: &str,
) -> Result<String, ConfigError> {
    let relative = relative_paths(repository, paths)?;
    if relative.is_empty() {
        return Err(other_error("a Git commit needs at least one changed path"));
    }
    let mut add_arguments = vec!["add"];
    add_arguments.extend(relative.iter().map(|path| path.as_str()));
    run_checked(repository, &add_arguments)?;
    let status = status_porcelain(repository, &relative)?;
    if status.trim().is_empty() {
        return Err(other_error(
            "a Git commit needs at least one changed path, but the working tree matches HEAD",
        ));
    }
    let author_name = format!("user.name={}", config.git_sync.author_name);
    let author_email = format!("user.email={}", config.git_sync.author_email);
    let mut commit_arguments = vec![
        "-c",
        author_name.as_str(),
        "-c",
        author_email.as_str(),
        "commit",
        "-m",
        message,
        "--",
    ];
    commit_arguments.extend(relative.iter().map(|path| path.as_str()));
    run_checked(repository, &commit_arguments)?;
    head_commit(repository)?.ok_or_else(|| other_error("the applied commit could not be resolved"))
}

/// Removes the given paths from the Git index without touching the working tree.
pub fn unstage(repository: &Path, paths: &[PathBuf]) -> Result<(), ConfigError> {
    let relative = relative_paths(repository, paths)?;
    if relative.is_empty() {
        return Ok(());
    }
    let mut arguments = vec!["reset", "--"];
    arguments.extend(relative.iter().map(|path| path.as_str()));
    run(repository, &arguments)?;
    Ok(())
}

/// Reads the content of a file at the given commit.
pub fn file_at_commit(
    repository: &Path,
    commit: &str,
    relative_path: &str,
) -> Result<Option<String>, ConfigError> {
    let output = run(repository, &["show", &format!("{commit}:{relative_path}")])?;
    if !output.status.success() {
        return Ok(None);
    }
    Ok(Some(String::from_utf8_lossy(&output.stdout).to_string()))
}

/// Restores one repository-relative path from the given commit.
pub fn restore_from_commit(
    repository: &Path,
    commit: &str,
    relative_path: &str,
) -> Result<(), ConfigError> {
    let output = run(repository, &["checkout", commit, "--", relative_path])?;
    if !output.status.success() {
        return Err(other_error(format!(
            "git checkout {commit} -- {relative_path} failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        )));
    }
    Ok(())
}

/// Returns the porcelain status of the given repository-relative paths.
pub fn status_porcelain(repository: &Path, relative: &[String]) -> Result<String, ConfigError> {
    let mut arguments = vec!["status", "--porcelain", "--"];
    arguments.extend(relative.iter().map(|path| path.as_str()));
    let output = run(repository, &arguments)?;
    Ok(String::from_utf8_lossy(&output.stdout).to_string())
}

/// Returns the number of commits reachable from HEAD.
pub fn commit_count(repository: &Path) -> Result<usize, ConfigError> {
    let output = run(repository, &["rev-list", "--count", "HEAD"])?;
    if !output.status.success() {
        return Ok(0);
    }
    Ok(String::from_utf8_lossy(&output.stdout)
        .trim()
        .parse::<usize>()
        .unwrap_or(0))
}

/// Finds the commit with the given subject whose parent is the given commit.
pub fn find_commit(
    repository: &Path,
    subject: &str,
    parent: Option<&str>,
) -> Result<Option<String>, ConfigError> {
    let output = run(repository, &["log", "--format=%H%x1f%s%x1f%P", "HEAD"])?;
    if !output.status.success() {
        return Ok(None);
    }
    let mut subject_match = None;
    for line in String::from_utf8_lossy(&output.stdout).lines() {
        let mut fields = line.split('\u{1f}');
        let Some(commit) = fields.next() else {
            continue;
        };
        let Some(commit_subject) = fields.next() else {
            continue;
        };
        let commit_parents = fields.next().unwrap_or_default();
        if commit_subject != subject {
            continue;
        }
        match parent {
            Some(parent) => {
                if commit_parents
                    .split_whitespace()
                    .any(|value| value == parent)
                {
                    return Ok(Some(commit.to_string()));
                }
            }
            None => return Ok(Some(commit.to_string())),
        }
        subject_match.get_or_insert(commit.to_string());
    }
    Ok(subject_match)
}

fn relative_paths(repository: &Path, paths: &[PathBuf]) -> Result<Vec<String>, ConfigError> {
    let mut relative = Vec::new();
    for path in paths {
        let stripped = path.strip_prefix(repository).map_err(other_error)?;
        relative.push(stripped.to_string_lossy().into_owned());
    }
    Ok(relative)
}

fn run(repository: &Path, arguments: &[&str]) -> Result<std::process::Output, ConfigError> {
    Command::new("git")
        .arg("-C")
        .arg(repository)
        .args(arguments)
        .output()
        .map_err(other_error)
}

fn run_checked(repository: &Path, arguments: &[&str]) -> Result<std::process::Output, ConfigError> {
    let output = run(repository, arguments)?;
    if !output.status.success() {
        return Err(other_error(format!(
            "git {} failed: {}",
            arguments.join(" "),
            String::from_utf8_lossy(&output.stderr).trim()
        )));
    }
    Ok(output)
}
