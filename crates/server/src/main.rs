use std::{
    net::TcpStream,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

use anyhow::Context;
use clap::{Parser, Subcommand};
use llmcorpus_core::{
    Config, DaemonLock, DisabledStorage, ExtractionService, GitSyncService, HumanEditService,
    KnowledgeIndex, OpenAiCompatibleModelClient, RawBlobStorage, RawIngestionService, RuntimeStore,
    WebDavStorage, initialize_repository, retry_due, shared_operation_lock,
};
use serde_json::json;
use url::Url;

#[derive(Debug, Parser)]
#[command(name = "llmcorpus", version, about = "Local governed corpus daemon")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    Init {
        #[arg(long)]
        path: Option<PathBuf>,
        #[arg(long)]
        runtime_home: Option<PathBuf>,
    },
    Status {
        #[arg(long, default_value = ".")]
        path: PathBuf,
        #[arg(long)]
        json: bool,
    },
    Doctor {
        #[arg(long, default_value = ".")]
        path: PathBuf,
        #[arg(long)]
        json: bool,
    },
    RebuildIndex {
        #[arg(long, default_value = ".")]
        path: PathBuf,
        #[arg(long)]
        json: bool,
    },
    Daemon {
        #[arg(long, default_value = ".")]
        path: PathBuf,
    },
}

#[tokio::main]
async fn main() {
    tracing_subscriber::fmt()
        .with_target(false)
        .with_env_filter(tracing_subscriber::EnvFilter::from_default_env())
        .init();
    let cli = Cli::parse();
    let result = run(cli.command).await;
    if let Err(error) = result {
        let exit_code = if error.to_string().contains("already initialized") {
            3
        } else if error.to_string().contains("schema version") {
            4
        } else if error.to_string().contains("lock") {
            5
        } else {
            1
        };
        eprintln!("llmcorpus: {error:#}");
        std::process::exit(exit_code);
    }
}

async fn run(cli: Command) -> anyhow::Result<()> {
    match cli {
        Command::Init { path, runtime_home } => {
            let path = match path {
                Some(path) => path,
                None => prompt_path("Knowledge Base path")?,
            };
            ensure_git_work_tree(&path)?;
            let runtime_home = match runtime_home {
                Some(runtime_home) => expand_home(&runtime_home)?,
                None => expand_home(&PathBuf::from("~/.local/state/llmcorpus"))?,
            };
            initialize_repository(&path, &runtime_home)?;
            if llmcorpus_server::FRONTEND_ASSETS
                .get_file("index.html")
                .is_none()
            {
                anyhow::bail!("embedded frontend index is missing");
            }
            println!("Initialized LLMCorpus at {}", path.display());
        }
        Command::Status { path, json } => {
            let config = Config::load(&path).context("load configuration")?;
            let store = RuntimeStore::open(&config.runtime.home)?;
            let status = llmcorpus_server::system_status(&config, &store)?;
            if json {
                println!("{}", json!({"data": status, "error": null}));
            } else {
                println!("Schema: {}", status.schema_version);
                println!("Daemon: {}", status.daemon_id);
                println!("Index ready: {}", status.index_ready);
            }
        }
        Command::Doctor { path, json } => {
            let config_result = Config::load(&path);
            let mut configuration = false;
            let mut index = false;
            let mut lock = false;
            let mut model_reachable = false;
            let mut dead_letter_task_count = 0_usize;
            if let Ok(config) = &config_result {
                configuration = true;
                if let Ok(store) = RuntimeStore::open(&config.runtime.home) {
                    index =
                        store.schema_version()? == llmcorpus_core::runtime::RUNTIME_SCHEMA_VERSION;
                    lock = DaemonLock::acquire(&config.runtime.home).is_ok();
                    dead_letter_task_count = store
                        .list_tasks()?
                        .iter()
                        .filter(|task| task.state == "dead_letter")
                        .count();
                }
                model_reachable = model_endpoint_reachable(&config.model.endpoint);
            }
            let git = if git_work_tree(&path) {
                "ready"
            } else {
                "unavailable"
            };
            let webdav = match config_result.as_ref() {
                Ok(config) if config.webdav.enabled => {
                    if model_endpoint_reachable(&config.webdav.endpoint) {
                        "reachable"
                    } else {
                        "unreachable"
                    }
                }
                Ok(_) => "disabled",
                Err(_) => "unavailable",
            };
            let payload = json!({
                "data": {
                    "configuration": configuration,
                    "index": index,
                    "index_freshness": if index { "ready" } else { "unavailable" },
                    "task_dead_letter": dead_letter_task_count,
                    "lock_available": lock,
                    "schema_compatible": index,
                    "git": git,
                    "webdav": webdav,
                    "model_reachable": model_reachable
                },
                "error": null
            });
            if json {
                println!("{payload}");
            } else {
                println!(
                    "Configuration: {}",
                    if configuration { "ok" } else { "failed" }
                );
                println!("Index: {}", if index { "ready" } else { "unavailable" });
                println!("Lock: {}", if lock { "available" } else { "held" });
                println!(
                    "Model endpoint: {}",
                    if model_reachable {
                        "reachable"
                    } else {
                        "unreachable"
                    }
                );
            }
            if !json {
                println!("Dead-letter tasks: {dead_letter_task_count}");
            }
            if !configuration || !index {
                anyhow::bail!("doctor found an unhealthy component");
            }
        }
        Command::RebuildIndex { path, json } => {
            let config = Config::load(&path).context("load configuration")?;
            let _lock = DaemonLock::acquire(&config.runtime.home)?;
            let store = RuntimeStore::open(&config.runtime.home)?;
            let storage: Arc<dyn RawBlobStorage> = Arc::new(DisabledStorage);
            let ingestion = RawIngestionService::new(
                path.canonicalize()?,
                config.clone(),
                store.clone(),
                storage,
            );
            let extraction = ExtractionService::new(
                path.canonicalize()?,
                config.clone(),
                store.clone(),
                Arc::new(OpenAiCompatibleModelClient::new(
                    config.model.endpoint.clone(),
                )),
            );
            let report = ingestion.rebuild_index().await?;
            extraction.reconcile_extraction_projections()?;
            let knowledge = KnowledgeIndex::new(path.canonicalize()?, store.clone());
            let knowledge_report = knowledge.rebuild()?;
            let payload = json!({ "data": { "ingestion": report, "knowledge": knowledge_report }, "error": null });
            if json {
                println!("{payload}");
            } else {
                println!("Raws: {}", report.raw_count);
                println!("Chunk Sets: {}", report.chunk_set_count);
                println!("Chunks: {}", report.chunk_count);
                println!("Tasks: {}", report.task_count);
                println!("Wiki Pages: {}", knowledge_report.wiki_page_count);
                println!("Assertions: {}", knowledge_report.assertion_count);
                println!("Sources: {}", knowledge_report.source_count);
                println!("Candidates: {}", knowledge_report.candidate_count);
                println!(
                    "Search documents: {}",
                    knowledge_report.search_document_count
                );
            }
        }
        Command::Daemon { path } => {
            let config = Config::load(&path)?;
            let _lock = DaemonLock::acquire(&config.runtime.home)?;
            let store = RuntimeStore::open(&config.runtime.home)?;
            if store.schema_version()? != llmcorpus_core::runtime::RUNTIME_SCHEMA_VERSION {
                anyhow::bail!(
                    "runtime schema version is incompatible; migrate or rebuild the runtime index"
                );
            }
            let knowledge = KnowledgeIndex::new(path.canonicalize()?, store.clone());
            knowledge.rebuild().context("rebuild the derived index")?;
            let token = match std::env::var(&config.runtime.bearer_token_env) {
                Ok(token) if !token.trim().is_empty() => token.trim().to_string(),
                _ => std::fs::read_to_string(llmcorpus_core::api_token_path(&config.runtime.home))
                    .context("generated API token is unavailable")?,
            }
            .trim()
            .to_string();
            if token.is_empty() {
                anyhow::bail!("bearer token is empty");
            }
            let storage: Arc<dyn RawBlobStorage> = if config.webdav.enabled {
                let username = std::env::var(&config.webdav.username_env)
                    .context("WebDAV username is unavailable")?;
                let password = std::env::var(&config.webdav.password_env)
                    .context("WebDAV password is unavailable")?;
                Arc::new(
                    WebDavStorage::new(config.webdav.endpoint.clone(), username, password)
                        .with_max_download_bytes(config.webdav.max_download_bytes),
                )
            } else {
                Arc::new(DisabledStorage)
            };
            let repository_path = path.canonicalize()?;
            let ingestion = Arc::new(RawIngestionService::new(
                repository_path.clone(),
                config.clone(),
                store.clone(),
                storage.clone(),
            ));
            let extraction = Arc::new(ExtractionService::new(
                repository_path.clone(),
                config.clone(),
                store.clone(),
                Arc::new(OpenAiCompatibleModelClient::new(
                    config.model.endpoint.clone(),
                )),
            ));
            let background_interval = Duration::from_secs(
                config
                    .tasks
                    .stability_interval_seconds
                    .max(1)
                    .saturating_mul(2),
            );
            let background_ingestion = ingestion.clone();
            let background_extraction = extraction.clone();
            let background_edits = Arc::new(HumanEditService::new(
                repository_path.clone(),
                config.clone(),
                store.clone(),
            ));
            let mut observed_hashes: std::collections::HashMap<String, String> =
                std::collections::HashMap::new();
            tokio::spawn(async move {
                let mut interval = tokio::time::interval(background_interval);
                loop {
                    interval.tick().await;
                    if let Err(error) = background_ingestion.run_once().await {
                        tracing::warn!("Raw ingestion scan failed: {error}");
                    }
                    if let Err(error) = background_extraction.run_once().await {
                        tracing::warn!("Source extraction failed: {error}");
                    }
                    match background_edits.observe() {
                        Ok(observations) => {
                            let mut stable = Vec::new();
                            let mut current = std::collections::HashMap::new();
                            for observation in observations {
                                let hash = observation.content_hash();
                                current.insert(observation.file_path.clone(), hash.clone());
                                if observed_hashes.get(&observation.file_path) == Some(&hash) {
                                    stable.push(observation);
                                }
                            }
                            observed_hashes = current;
                            if !stable.is_empty()
                                && let Err(error) =
                                    background_edits.capture_observations(stable, None)
                            {
                                tracing::warn!("Direct edit capture failed: {error}");
                            }
                        }
                        Err(error) => tracing::warn!("Direct edit observation failed: {error}"),
                    }
                }
            });
            let git_sync_interval = Duration::from_secs(config.git_sync.interval_seconds.max(1));
            let background_git_sync = GitSyncService::new(
                repository_path.clone(),
                config.clone(),
                store.clone(),
                shared_operation_lock(),
            );
            let git_sync_store = store.clone();
            tokio::spawn(async move {
                let mut interval = tokio::time::interval(git_sync_interval);
                loop {
                    interval.tick().await;
                    let Ok(Some(status)) = git_sync_store.git_sync_status() else {
                        continue;
                    };
                    if !status.enabled || !retry_due(&status) {
                        continue;
                    }
                    let service = background_git_sync.clone();
                    if let Err(error) =
                        tokio::task::spawn_blocking(move || service.run_once()).await
                    {
                        tracing::warn!("Git synchronization failed: {error}");
                    }
                }
            });
            let bind = config.runtime.api_bind.get();
            let listener = tokio::net::TcpListener::bind(bind).await?;
            let proposal_service = Arc::new(llmcorpus_core::ProposalService::new(
                repository_path.clone(),
                config.clone(),
                store.clone(),
            ));
            let router = llmcorpus_server::create_router_with_extraction(
                config,
                repository_path.clone(),
                token,
                store,
                ingestion,
                extraction,
                proposal_service,
            );
            tracing::info!("LLMCorpus listening on {bind}");
            axum::serve(listener, router)
                .with_graceful_shutdown(async {
                    tokio::signal::ctrl_c().await.ok();
                })
                .await?;
        }
    }
    Ok(())
}

fn ensure_git_work_tree(path: &Path) -> anyhow::Result<()> {
    let output = std::process::Command::new("git")
        .arg("-C")
        .arg(path)
        .args(["rev-parse", "--is-inside-work-tree"])
        .output()
        .context("run git to verify the Knowledge Base")?;
    if !output.status.success() {
        anyhow::bail!("Knowledge Base must be inside a Git work tree");
    }
    Ok(())
}

fn model_endpoint_reachable(endpoint: &str) -> bool {
    let Ok(url) = Url::parse(endpoint) else {
        return false;
    };
    let Some(host) = url.host_str() else {
        return false;
    };
    let display_host = if host.contains(':') {
        format!("[{host}]")
    } else {
        host.to_string()
    };
    let address = format!("{display_host}:{}", url.port().unwrap_or(80));
    let Ok(address) = address.parse() else {
        return false;
    };
    TcpStream::connect_timeout(&address, Duration::from_millis(500)).is_ok()
}

fn git_work_tree(path: &Path) -> bool {
    ensure_git_work_tree(path).is_ok()
}

fn prompt_path(label: &str) -> anyhow::Result<PathBuf> {
    println!("{label}: ");
    let mut value = String::new();
    std::io::stdin().read_line(&mut value)?;
    let value = value.trim();
    if value.is_empty() {
        anyhow::bail!("{label} is required");
    }
    Ok(PathBuf::from(value))
}

fn expand_home(path: &Path) -> anyhow::Result<PathBuf> {
    let Some(first) = path.components().next() else {
        anyhow::bail!("runtime home is empty");
    };
    if first != std::path::Component::Normal("~".as_ref()) {
        return Ok(path.to_path_buf());
    }
    let home = std::env::var("HOME").context("HOME is not set")?;
    let tail = path.components().skip(1).collect::<PathBuf>();
    Ok(PathBuf::from(home).join(tail))
}
