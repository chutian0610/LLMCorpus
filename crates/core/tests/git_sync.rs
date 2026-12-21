use std::{path::Path, sync::Arc};

use llmcorpus_core::{Config, GitSyncService, RuntimeStore, initialize_repository};
use tempfile::TempDir;

fn git(repository: &Path, arguments: &[&str]) {
    let output = std::process::Command::new("git")
        .arg("-C")
        .arg(repository)
        .args(arguments)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "git {arguments:?} failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

fn commit_file(repository: &Path, name: &str, content: &str, message: &str) {
    std::fs::write(repository.join(name), content).unwrap();
    git(repository, &["add", name]);
    git(
        repository,
        &[
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@local",
            "commit",
            "-m",
            message,
        ],
    );
}

struct Fixture {
    _workspace: TempDir,
    repository: std::path::PathBuf,
    remote: std::path::PathBuf,
    store: RuntimeStore,
}

fn fixture() -> Fixture {
    let workspace = TempDir::new().unwrap();
    let repository = workspace.path().join("knowledge");
    let remote = workspace.path().join("remote.git");
    std::process::Command::new("git")
        .arg("init")
        .arg("--initial-branch=main")
        .arg(&repository)
        .output()
        .unwrap();
    std::process::Command::new("git")
        .arg("init")
        .arg("--bare")
        .arg("--initial-branch=main")
        .arg(&remote)
        .output()
        .unwrap();
    initialize_repository(&repository, &workspace.path().join("runtime")).unwrap();
    git(&repository, &["add", "."]);
    git(
        &repository,
        &[
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@local",
            "commit",
            "-m",
            "init",
        ],
    );
    git(
        &repository,
        &["remote", "add", "origin", &remote.to_string_lossy()],
    );
    git(&repository, &["push", "-u", "origin", "main"]);
    let config = Config::load(&repository).unwrap();
    let store = RuntimeStore::open(&config.runtime.home).unwrap();
    Fixture {
        _workspace: workspace,
        repository,
        remote,
        store,
    }
}

fn enable_sync(fixture: &Fixture) -> Config {
    let path = fixture.repository.join("llmcorpus.toml");
    let generated = std::fs::read_to_string(&path).unwrap();
    std::fs::write(
        &path,
        generated
            .replace("[git_sync]\nenabled = false", "[git_sync]\nenabled = true")
            .replace("max_attempts = 5", "max_attempts = 1"),
    )
    .unwrap();
    commit_file(
        &fixture.repository,
        "llmcorpus.toml",
        &std::fs::read_to_string(&path).unwrap(),
        "enable sync",
    );
    git(&fixture.repository, &["push", "origin", "main"]);
    Config::load(&fixture.repository).unwrap()
}

#[test]
fn fast_forwards_from_remote_and_reports_success() {
    let fixture = fixture();
    let config = enable_sync(&fixture);
    let clone = fixture._workspace.path().join("advance");
    git(
        fixture._workspace.path(),
        &[
            "clone",
            &fixture.remote.to_string_lossy(),
            &clone.to_string_lossy(),
        ],
    );
    commit_file(&clone, "remote-change.md", "remote\n", "advance remote");
    git(&clone, &["push", "origin", "main"]);

    let service = GitSyncService::new(
        fixture.repository.clone(),
        config,
        fixture.store.clone(),
        Arc::new(std::sync::Mutex::new(())),
    );
    let status = service.run_once().unwrap();
    assert_eq!(status.state, "fast_forwarded");
    assert_eq!(status.behind_count, 1);
    assert_eq!(status.ahead_count, 0);
    assert_eq!(
        String::from_utf8_lossy(
            &std::process::Command::new("git")
                .arg("-C")
                .arg(&fixture.repository)
                .args(["show", "HEAD:remote-change.md"])
                .output()
                .unwrap()
                .stdout
        ),
        "remote\n"
    );
}

#[test]
fn diverged_remote_creates_backup_without_merging() {
    let fixture = fixture();
    let config = enable_sync(&fixture);
    let clone = fixture._workspace.path().join("advance");
    git(
        fixture._workspace.path(),
        &[
            "clone",
            &fixture.remote.to_string_lossy(),
            &clone.to_string_lossy(),
        ],
    );
    commit_file(
        &clone,
        "remote-divergence.md",
        "remote\n",
        "remote diverges",
    );
    git(&clone, &["push", "origin", "main"]);
    commit_file(
        &fixture.repository,
        "local-divergence.md",
        "local\n",
        "local diverges",
    );
    let local_head_before = String::from_utf8_lossy(
        &std::process::Command::new("git")
            .arg("-C")
            .arg(&fixture.repository)
            .args(["rev-parse", "HEAD"])
            .output()
            .unwrap()
            .stdout,
    )
    .trim()
    .to_string();

    let service = GitSyncService::new(
        fixture.repository.clone(),
        config,
        fixture.store.clone(),
        Arc::new(std::sync::Mutex::new(())),
    );
    let status = service.run_once().unwrap();
    assert_eq!(status.state, "diverged");
    assert_eq!(status.ahead_count, 1);
    assert_eq!(status.behind_count, 1);
    assert_eq!(
        status.backup_branch.as_deref(),
        Some(format!("llmcorpus/divergence/{local_head_before}").as_str())
    );
    let local_head_after = String::from_utf8_lossy(
        &std::process::Command::new("git")
            .arg("-C")
            .arg(&fixture.repository)
            .args(["rev-parse", "HEAD"])
            .output()
            .unwrap()
            .stdout,
    )
    .trim()
    .to_string();
    assert_eq!(local_head_before, local_head_after);
    assert!(
        status
            .divergent_paths
            .contains(&"remote-divergence.md".to_string())
    );
}

#[test]
fn dirty_worktree_refuses_to_advance() {
    let fixture = fixture();
    let config = enable_sync(&fixture);
    std::fs::write(fixture.repository.join("dirty.md"), "dirty\n").unwrap();
    git(&fixture.repository, &["add", "dirty.md"]);
    git(
        &fixture.repository,
        &[
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@local",
            "commit",
            "-m",
            "dirty baseline",
        ],
    );
    std::fs::write(fixture.repository.join("dirty.md"), "dirty working copy\n").unwrap();
    let service = GitSyncService::new(
        fixture.repository.clone(),
        config,
        fixture.store.clone(),
        Arc::new(std::sync::Mutex::new(())),
    );
    let status = service.run_once().unwrap();
    assert_eq!(status.state, "dirty_worktree");
}

#[test]
fn unreachable_remote_reaches_dead_letter_with_observed_error() {
    let fixture = fixture();
    let config = enable_sync(&fixture);
    let missing_remote = fixture._workspace.path().join("missing.git");
    git(
        &fixture.repository,
        &[
            "remote",
            "set-url",
            "origin",
            &missing_remote.to_string_lossy(),
        ],
    );
    let service = GitSyncService::new(
        fixture.repository.clone(),
        config,
        fixture.store.clone(),
        Arc::new(std::sync::Mutex::new(())),
    );
    let status = service.run_once().unwrap();
    assert_eq!(status.state, "dead_letter");
    assert_eq!(status.attempt_count, 1);
    assert!(status.last_error.is_some());
    assert_eq!(status.next_retry_at, None);
    assert_eq!(
        fixture.store.git_sync_status().unwrap().unwrap().state,
        "dead_letter"
    );
}
