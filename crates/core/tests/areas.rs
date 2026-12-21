use llmcorpus_core::{
    AreaPageDocument, AreaPageLink, Sensitivity, list_area_documents, parse_area_page,
    render_area_page,
};

#[test]
fn area_pages_round_trip_durable_identity_and_sections() {
    let mut document = AreaPageDocument::new(
        "area_01EXAMPLEULID0000000000",
        "Distributed Systems",
        vec!["Distribution".to_string()],
        "Evidence about consensus, replication, or failure recovery.",
        Sensitivity::LocalOnly,
        "2026-12-17T00:00:00Z",
    );
    document.purpose = "Classify distributed-systems knowledge.".to_string();
    document.related_pages.push(AreaPageLink {
        object_id: "page_01EXAMPLEULID0000000000".to_string(),
        title: "Raft Page".to_string(),
    });
    let markdown = render_area_page(&document);
    let parsed = parse_area_page(&markdown).unwrap();
    assert_eq!(parsed, document);
    assert!(document.matches_name(" distribution "));
    assert!(
        list_area_documents(std::path::Path::new("/does/not/exist"))
            .unwrap()
            .is_empty()
    );
}

#[test]
fn area_pages_reject_unknown_lifecycle_states() {
    let document = AreaPageDocument::new(
        "area_01EXAMPLEULID0000000000",
        "Distributed Systems",
        Vec::new(),
        "Consensus evidence only.",
        Sensitivity::LocalOnly,
        "2026-12-17T00:00:00Z",
    );
    let markdown = render_area_page(&document).replace("status: active", "status: archived");
    let error = parse_area_page(&markdown).unwrap_err();
    assert!(
        error
            .to_string()
            .contains("outside the controlled lifecycle")
    );
}
