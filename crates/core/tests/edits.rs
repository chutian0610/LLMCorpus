use std::path::PathBuf;

use llmcorpus_core::{
    EditState, HumanEditService, ProposalKind, ProposalService, ProposalStatus, RuntimeStore,
    SearchQuery, Sensitivity, initialize_repository,
};
use tempfile::TempDir;

const PAGE_ID: &str = "page_01ARZ3NDEKTSV4RRFFQ69G5FAV";
const OTHER_PAGE_ID: &str = "page_01ARZ3NDEKTSV4RRFFQ69G5FB";
const ASSERTION_ID: &str = "as_01ARZ3NDEKTSV4RRFFQ69G5FAV";

struct TestSystem {
    _workspace: TempDir,
    repository: PathBuf,
    config: llmcorpus_core::Config,
    store: RuntimeStore,
}

fn test_system() -> TestSystem {
    let workspace = TempDir::new().unwrap();
    let repository = workspace.path().join("knowledge");
    std::process::Command::new("git")
        .arg("init")
        .arg(&repository)
        .output()
        .unwrap();
    initialize_repository(&repository, &workspace.path().join("runtime")).unwrap();
    let config = llmcorpus_core::Config::load(&repository).unwrap();
    let store = RuntimeStore::open(&config.runtime.home).unwrap();
    std::fs::write(
        repository.join("wiki").join(format!("{PAGE_ID}.md")),
        wiki_page(
            PAGE_ID,
            "Example Topic",
            "The governed summary.",
            Vec::new(),
        ),
    )
    .unwrap();
    commit_all(&repository, "chore(test): seed the knowledge base");
    TestSystem {
        _workspace: workspace,
        repository,
        config,
        store,
    }
}

fn commit_all(repository: &PathBuf, message: &str) -> String {
    let output = std::process::Command::new("git")
        .arg("-C")
        .arg(repository)
        .args([
            "-c",
            "user.name=LLMCorpus Tests",
            "-c",
            "user.email=tests@local",
            "add",
            "-A",
        ])
        .output()
        .unwrap();
    assert!(output.status.success());
    let output = std::process::Command::new("git")
        .arg("-C")
        .arg(repository)
        .args([
            "-c",
            "user.name=LLMCorpus Tests",
            "-c",
            "user.email=tests@local",
            "commit",
            "-m",
            message,
        ])
        .output()
        .unwrap();
    assert!(output.status.success());
    std::process::Command::new("git")
        .arg("-C")
        .arg(repository)
        .args(["rev-parse", "HEAD"])
        .output()
        .unwrap()
        .stdout
        .iter()
        .map(|byte| *byte as char)
        .collect::<String>()
        .trim()
        .to_string()
}

fn head_file(repository: &PathBuf, relative: &str) -> String {
    let output = std::process::Command::new("git")
        .arg("-C")
        .arg(repository)
        .args(["show", &format!("HEAD:{relative}")])
        .output()
        .unwrap();
    assert!(output.status.success());
    String::from_utf8_lossy(&output.stdout).to_string()
}

fn wiki_page(page_id: &str, title: &str, summary: &str, assertions: Vec<(&str, &str)>) -> String {
    let mut page = format!(
        "---\npage_id: {page_id}\ntitle: {title}\nlanguage: en\nsensitivity: local-only\nstatus: active\ncreated_at: 2026-01-01T00:00:00Z\nupdated_at: 2026-01-01T00:00:00Z\n---\n\n# {title}\n\n## Summary\n\n{summary}\n\n## Assertions\n\n"
    );
    if assertions.is_empty() {
        page.push_str("_None_\n\n");
    } else {
        for (assertion_id, text) in assertions {
            page.push_str(&format!(
                "### {text}\n\n{text}\n\n- status: active\n\n^{assertion_id}\n\n"
            ));
        }
    }
    page.push_str("## Relationships\n\n_None_\n\n## Disputes\n\n_None_\n\n## Sources\n\n_None_\n");
    page
}

fn service(system: &TestSystem) -> HumanEditService {
    HumanEditService::new(
        system.repository.clone(),
        system.config.clone(),
        system.store.clone(),
    )
}

fn proposals(system: &TestSystem) -> ProposalService {
    ProposalService::new(
        system.repository.clone(),
        system.config.clone(),
        system.store.clone(),
    )
}

fn write_page(system: &TestSystem, page_id: &str, content: &str) {
    std::fs::write(
        system.repository.join("wiki").join(format!("{page_id}.md")),
        content,
    )
    .unwrap();
}

#[tokio::test]
async fn a_valid_direct_edit_becomes_a_human_edit_proposal() {
    let system = test_system();
    let edited = wiki_page(
        PAGE_ID,
        "Example Topic",
        "The governed summary.",
        vec![(ASSERTION_ID, "The direct edit states a new fact.")],
    );
    write_page(&system, PAGE_ID, &edited);

    let report = service(&system).capture(None).unwrap();
    assert_eq!(report.observed, 1);
    assert_eq!(report.proposals.len(), 1);
    assert_eq!(report.quarantined.len(), 0);

    let outcome = &report.proposals[0];
    assert_eq!(outcome.state, EditState::Proposal);
    assert_eq!(outcome.file_path, format!("wiki/{PAGE_ID}.md"));
    let proposal_id = outcome.proposal_id.clone().unwrap();

    let view = proposals(&system).get(&proposal_id).unwrap().unwrap();
    assert_eq!(view.kind, ProposalKind::HumanEdit);
    assert_eq!(view.status, ProposalStatus::Proposed);
    assert_eq!(view.created_from, "human_edit");
    assert_eq!(view.target.object_id, PAGE_ID);
    assert_eq!(
        view.target.file_path.as_deref(),
        Some(format!("wiki/{PAGE_ID}.md").as_str())
    );
    assert!(view.before.contains("The governed summary."));
    assert!(view.after.contains("The direct edit states a new fact."));
    assert!(view.affected_ids.contains(&PAGE_ID.to_string()));
    assert!(view.affected_ids.contains(&ASSERTION_ID.to_string()));
    assert!(view.validation.contains("result: passed"));
    assert!(view.reason.contains("wiki/"));
    assert!(!view.created_at.is_empty());

    assert_eq!(
        head_file(&system.repository, &format!("wiki/{PAGE_ID}.md")),
        wiki_page(
            PAGE_ID,
            "Example Topic",
            "The governed summary.",
            Vec::new()
        ),
        "the authoritative file stays at Git HEAD until the proposal is approved"
    );
    assert!(
        std::fs::read_to_string(system.repository.join("wiki").join(format!("{PAGE_ID}.md")))
            .unwrap()
            .contains("The direct edit states a new fact."),
        "the provisional edit stays in the working tree"
    );
}

#[tokio::test]
async fn a_valid_direct_edit_does_not_touch_the_derived_index() {
    let system = test_system();
    let knowledge =
        llmcorpus_core::KnowledgeIndex::new(system.repository.clone(), system.store.clone());
    knowledge.rebuild().unwrap();
    let before = system.store.search_document_count().unwrap();

    write_page(
        &system,
        PAGE_ID,
        &wiki_page(
            PAGE_ID,
            "Example Topic",
            "The governed summary.",
            vec![(ASSERTION_ID, "The direct edit states a new fact.")],
        ),
    );
    service(&system).capture(None).unwrap();

    assert_eq!(
        system.store.search_document_count().unwrap(),
        before,
        "the derived index is unchanged before approval"
    );
    let hits = system
        .store
        .search(&SearchQuery::new("new fact", Sensitivity::LocalOnly))
        .unwrap();
    assert!(hits.groups.is_empty(), "the new text is not indexed yet");
}

#[tokio::test]
async fn an_invalid_direct_edit_enters_quarantine_and_restores_the_authoritative_file() {
    let system = test_system();
    let authoritative = wiki_page(
        PAGE_ID,
        "Example Topic",
        "The governed summary.",
        Vec::new(),
    );
    write_page(
        &system,
        PAGE_ID,
        "---\npage_id: [broken\n---\n\nno frontmatter\n",
    );

    let report = service(&system).capture(None).unwrap();
    assert_eq!(report.quarantined.len(), 1);
    assert_eq!(report.proposals.len(), 0);
    let outcome = &report.quarantined[0];
    assert_eq!(outcome.state, EditState::Quarantined);
    assert!(
        outcome
            .errors
            .iter()
            .any(|error| error.rule == "malformed_frontmatter")
    );

    assert_eq!(
        std::fs::read_to_string(system.repository.join("wiki").join(format!("{PAGE_ID}.md")))
            .unwrap(),
        authoritative,
        "the authoritative file is restored from Git HEAD"
    );

    let quarantine_id = outcome.quarantine_id.clone().unwrap();
    let records = service(&system).quarantine_records().unwrap();
    assert_eq!(records.len(), 1);
    let record = &records[0];
    assert_eq!(record.quarantine_id, quarantine_id);
    assert_eq!(record.file_path, format!("wiki/{PAGE_ID}.md"));
    assert!(!record.errors.is_empty());
    assert!(record.guidance.contains("restored"));
    assert!(record.restored_from_commit.is_some());

    let (record, content) = service(&system)
        .quarantine_record(&quarantine_id)
        .unwrap()
        .unwrap();
    assert_eq!(record.quarantine_id, quarantine_id);
    assert_eq!(
        content.unwrap(),
        "---\npage_id: [broken\n---\n\nno frontmatter\n",
        "the user content is preserved separately"
    );
}

#[tokio::test]
async fn a_quarantined_edit_leaves_the_derived_index_on_git_head() {
    let system = test_system();
    let knowledge =
        llmcorpus_core::KnowledgeIndex::new(system.repository.clone(), system.store.clone());
    knowledge.rebuild().unwrap();
    let before = system.store.search_document_count().unwrap();

    write_page(
        &system,
        PAGE_ID,
        "---\npage_id: [broken\n---\n\nno frontmatter\n",
    );
    service(&system).capture(None).unwrap();

    assert_eq!(
        system.store.search_document_count().unwrap(),
        before,
        "the derived index still represents Git HEAD"
    );
    let page = system.store.get_object(PAGE_ID).unwrap().unwrap();
    assert!(page.content_hash.len() == 64);
}

#[tokio::test]
async fn a_duplicate_assertion_id_is_quarantined() {
    let system = test_system();
    write_page(
        &system,
        PAGE_ID,
        &wiki_page(
            PAGE_ID,
            "Example Topic",
            "The governed summary.",
            vec![
                (ASSERTION_ID, "The first statement."),
                (ASSERTION_ID, "The second statement."),
            ],
        ),
    );

    let report = service(&system).capture(None).unwrap();
    assert_eq!(report.quarantined.len(), 1);
    assert!(
        report.quarantined[0]
            .errors
            .iter()
            .any(|error| error.rule == "duplicate_id")
    );
}

#[tokio::test]
async fn a_broken_reference_is_quarantined() {
    let system = test_system();
    let page = wiki_page(
        PAGE_ID,
        "Example Topic",
        "The governed summary.",
        Vec::new(),
    )
    .replace(
        "_None_\n\n## Relationships",
        "- [[page_01MISSINGULID000000]]\n\n## Relationships",
    );
    write_page(&system, PAGE_ID, &page);

    let report = service(&system).capture(None).unwrap();
    assert_eq!(report.quarantined.len(), 1);
    assert!(
        report.quarantined[0]
            .errors
            .iter()
            .any(|error| error.rule == "broken_reference")
    );
}

#[tokio::test]
async fn an_invalid_lifecycle_is_quarantined() {
    let system = test_system();
    let page = wiki_page(
        PAGE_ID,
        "Example Topic",
        "The governed summary.",
        Vec::new(),
    )
    .replace("status: active", "status: vanished");
    write_page(&system, PAGE_ID, &page);

    let report = service(&system).capture(None).unwrap();
    assert_eq!(report.quarantined.len(), 1);
    assert!(
        report.quarantined[0]
            .errors
            .iter()
            .any(|error| error.rule == "invalid_lifecycle")
    );
}

#[tokio::test]
async fn an_invalid_citation_is_quarantined() {
    let system = test_system();
    let page = wiki_page(
        PAGE_ID,
        "Example Topic",
        "The governed summary.",
        vec![(ASSERTION_ID, "The statement cites a missing chunk.")],
    )
    .replace(
        "- status: active",
        "- status: active\n- evidence: `chunk_01MISSINGULID000000`",
    );
    write_page(&system, PAGE_ID, &page);

    let report = service(&system).capture(None).unwrap();
    assert_eq!(report.quarantined.len(), 1);
    assert!(
        report.quarantined[0]
            .errors
            .iter()
            .any(|error| error.rule == "invalid_citation")
    );
}

#[tokio::test]
async fn a_missing_section_is_quarantined() {
    let system = test_system();
    let page = wiki_page(
        PAGE_ID,
        "Example Topic",
        "The governed summary.",
        Vec::new(),
    )
    .replace("## Disputes\n\n_None_\n\n", "");
    write_page(&system, PAGE_ID, &page);

    let report = service(&system).capture(None).unwrap();
    assert_eq!(report.quarantined.len(), 1);
    assert!(
        report.quarantined[0]
            .errors
            .iter()
            .any(|error| error.rule == "invalid_markdown")
    );
}

#[tokio::test]
async fn approving_a_human_edit_commits_the_file_and_updates_the_index() {
    let system = test_system();
    let knowledge =
        llmcorpus_core::KnowledgeIndex::new(system.repository.clone(), system.store.clone());
    knowledge.rebuild().unwrap();

    let edited = wiki_page(
        PAGE_ID,
        "Example Topic",
        "The governed summary.",
        vec![(ASSERTION_ID, "The direct edit states a new fact.")],
    );
    write_page(&system, PAGE_ID, &edited);
    let report = service(&system).capture(None).unwrap();
    let proposal_id = report.proposals[0].proposal_id.clone().unwrap();

    let outcome = proposals(&system)
        .approve(&proposal_id, "reviewer")
        .await
        .unwrap();
    assert_eq!(outcome.result, llmcorpus_core::ApplicationResult::Applied);
    assert!(outcome.commit.is_some());

    assert_eq!(
        head_file(&system.repository, &format!("wiki/{PAGE_ID}.md")),
        edited,
        "the approved edit becomes the Git authority"
    );
    let view = proposals(&system).get(&proposal_id).unwrap().unwrap();
    assert_eq!(view.status, ProposalStatus::Applied);
    assert_eq!(view.approver.as_deref(), Some("reviewer"));

    let assertion = system.store.get_assertion(ASSERTION_ID).unwrap().unwrap();
    assert_eq!(assertion.page_id, PAGE_ID);
    let hits = system
        .store
        .search(&SearchQuery::new("new fact", Sensitivity::LocalOnly))
        .unwrap();
    assert_eq!(hits.total, 1, "the derived index follows the approval");
}

#[tokio::test]
async fn rejecting_a_human_edit_restores_the_authoritative_file() {
    let system = test_system();
    let authoritative = wiki_page(
        PAGE_ID,
        "Example Topic",
        "The governed summary.",
        Vec::new(),
    );
    write_page(
        &system,
        PAGE_ID,
        &wiki_page(
            PAGE_ID,
            "Example Topic",
            "The governed summary.",
            vec![(ASSERTION_ID, "The direct edit states a new fact.")],
        ),
    );
    let report = service(&system).capture(None).unwrap();
    let proposal_id = report.proposals[0].proposal_id.clone().unwrap();

    let outcome = proposals(&system)
        .reject(&proposal_id, "reviewer", "the edit is wrong")
        .await
        .unwrap();
    assert_eq!(outcome.status, ProposalStatus::Rejected);
    assert_eq!(
        std::fs::read_to_string(system.repository.join("wiki").join(format!("{PAGE_ID}.md")))
            .unwrap(),
        authoritative,
        "the provisional edit is reverted rather than silently retained"
    );
}

#[tokio::test]
async fn a_second_scan_does_not_duplicate_the_open_proposal() {
    let system = test_system();
    write_page(
        &system,
        PAGE_ID,
        &wiki_page(
            PAGE_ID,
            "Example Topic",
            "The governed summary.",
            vec![(ASSERTION_ID, "The direct edit states a new fact.")],
        ),
    );
    let edits = service(&system);
    let first = edits.capture(None).unwrap();
    assert_eq!(first.proposals.len(), 1);
    let second = edits.capture(None).unwrap();
    assert_eq!(second.proposals.len(), 0);
    assert_eq!(second.unchanged.len(), 1);
    assert_eq!(
        second.unchanged[0].proposal_id, first.proposals[0].proposal_id,
        "the concurrent observation reuses the open proposal"
    );
    assert_eq!(
        proposals(&system)
            .list(None, Some(ProposalKind::HumanEdit))
            .unwrap()
            .len(),
        1
    );
}

#[tokio::test]
async fn a_newer_direct_edit_supersedes_the_open_proposal() {
    let system = test_system();
    let edits = service(&system);
    write_page(
        &system,
        PAGE_ID,
        &wiki_page(
            PAGE_ID,
            "Example Topic",
            "The governed summary.",
            vec![(ASSERTION_ID, "The first version of the edit.")],
        ),
    );
    let first = edits.capture(None).unwrap();
    let first_id = first.proposals[0].proposal_id.clone().unwrap();

    write_page(
        &system,
        PAGE_ID,
        &wiki_page(
            PAGE_ID,
            "Example Topic",
            "The governed summary.",
            vec![(ASSERTION_ID, "The second version of the edit.")],
        ),
    );
    let second = edits.capture(None).unwrap();
    assert_eq!(second.proposals.len(), 1);
    let second_id = second.proposals[0].proposal_id.clone().unwrap();
    assert_ne!(first_id, second_id);
    assert_eq!(
        proposals(&system).get(&first_id).unwrap().unwrap().status,
        ProposalStatus::Obsolete
    );
}

#[tokio::test]
async fn replaying_an_applied_human_edit_does_not_commit_twice() {
    let system = test_system();
    write_page(
        &system,
        PAGE_ID,
        &wiki_page(
            PAGE_ID,
            "Example Topic",
            "The governed summary.",
            vec![(ASSERTION_ID, "The direct edit states a new fact.")],
        ),
    );
    let report = service(&system).capture(None).unwrap();
    let proposal_id = report.proposals[0].proposal_id.clone().unwrap();
    let service = proposals(&system);
    let first = service.approve(&proposal_id, "reviewer").await.unwrap();
    let commits = commit_count(&system.repository);
    let second = service.approve(&proposal_id, "reviewer").await.unwrap();
    assert_eq!(second.result, llmcorpus_core::ApplicationResult::Applied);
    assert_eq!(second.commit, first.commit);
    assert_eq!(
        commit_count(&system.repository),
        commits,
        "the replay does not create another commit"
    );
}

#[tokio::test]
async fn approving_a_human_edit_after_the_file_changed_is_refused() {
    let system = test_system();
    write_page(
        &system,
        PAGE_ID,
        &wiki_page(
            PAGE_ID,
            "Example Topic",
            "The governed summary.",
            vec![(ASSERTION_ID, "The direct edit states a new fact.")],
        ),
    );
    let report = service(&system).capture(None).unwrap();
    let proposal_id = report.proposals[0].proposal_id.clone().unwrap();

    write_page(
        &system,
        PAGE_ID,
        &wiki_page(
            PAGE_ID,
            "Example Topic",
            "The governed summary.",
            vec![(ASSERTION_ID, "A different edit.")],
        ),
    );
    let error = proposals(&system)
        .approve(&proposal_id, "reviewer")
        .await
        .unwrap_err();
    assert!(
        error
            .to_string()
            .contains("changed after the proposal was captured"),
        "the stale proposal is refused: {error}"
    );
}

#[tokio::test]
async fn a_failed_index_update_is_repaired_by_replaying_the_proposal() {
    let system = test_system();
    write_page(
        &system,
        PAGE_ID,
        &wiki_page(
            PAGE_ID,
            "Example Topic",
            "The governed summary.",
            vec![(ASSERTION_ID, "The direct edit states a new fact.")],
        ),
    );
    let report = service(&system).capture(None).unwrap();
    let proposal_id = report.proposals[0].proposal_id.clone().unwrap();

    let error = proposals(&system)
        .with_apply_fault(llmcorpus_core::ApplyFault::AfterCommitBeforeIndex)
        .approve(&proposal_id, "reviewer")
        .await
        .unwrap_err();
    assert!(
        error.to_string().contains("replay the proposal"),
        "the failure names the repair: {error}"
    );

    let repository = system.repository.clone();
    let runtime_home = system.config.runtime.home.clone();
    let runtime_config = system.config.clone();
    let reopened_store = {
        drop(system.store);
        RuntimeStore::open(&runtime_home).unwrap()
    };
    let proposals =
        ProposalService::new(repository.clone(), runtime_config, reopened_store.clone());
    let outcome = proposals.approve(&proposal_id, "reviewer").await.unwrap();
    assert_eq!(outcome.result, llmcorpus_core::ApplicationResult::Applied);
    assert!(outcome.commit.is_some());
    let hits = reopened_store
        .search(&SearchQuery::new("new fact", Sensitivity::LocalOnly))
        .unwrap();
    assert_eq!(hits.total, 1, "the replay repairs the derived index");
}

#[tokio::test]
async fn a_new_file_becomes_a_proposal_for_a_new_object() {
    let system = test_system();
    std::fs::write(
        system
            .repository
            .join("wiki")
            .join(format!("{OTHER_PAGE_ID}.md")),
        wiki_page(
            OTHER_PAGE_ID,
            "Second Topic",
            "The second summary.",
            Vec::new(),
        ),
    )
    .unwrap();

    let report = service(&system).capture(None).unwrap();
    assert_eq!(report.proposals.len(), 1);
    let proposal_id = report.proposals[0].proposal_id.clone().unwrap();
    let view = proposals(&system).get(&proposal_id).unwrap().unwrap();
    assert!(view.target.new_object);
    assert!(view.before.contains("(absent)"));

    let outcome = proposals(&system)
        .approve(&proposal_id, "reviewer")
        .await
        .unwrap();
    assert_eq!(outcome.result, llmcorpus_core::ApplicationResult::Applied);
    assert_eq!(
        head_file(&system.repository, &format!("wiki/{OTHER_PAGE_ID}.md")),
        wiki_page(
            OTHER_PAGE_ID,
            "Second Topic",
            "The second summary.",
            Vec::new(),
        )
    );
}

fn commit_count(repository: &PathBuf) -> usize {
    let output = std::process::Command::new("git")
        .arg("-C")
        .arg(repository)
        .args(["rev-list", "--count", "HEAD"])
        .output()
        .unwrap();
    String::from_utf8_lossy(&output.stdout)
        .trim()
        .parse()
        .unwrap()
}
