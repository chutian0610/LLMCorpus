# Guide the first run through the embedded web UI instead of the command line

LLMCorpus is a local-first personal corpus system whose daily surface is the embedded web
UI, so the first run should not be a command-line ritual. Requiring a user to create a Git
work tree, to choose two absolute paths, to export an API token from a file, and to paste
that token into the browser teaches the wrong mental model: it presents the authority
boundary as an operator task rather than as an installation step.

The daemon therefore has two modes. In the unbound mode it owns only its own daemon state
and serves a setup API together with the frontend. The setup API can list, create, and open
a Knowledge Base, and it is the only API that exists while the daemon is unbound. In the
bound mode the daemon loads one Knowledge Base and serves the ordinary versioned API.

`llmcorpus` without a subcommand resolves the Knowledge Base: an explicit `--path` wins,
otherwise the daemon reads its binding pointer and resumes the last bound Knowledge Base,
otherwise it starts unbound and waits for the browser. The binding pointer lives in the
daemon state directory and records a repository path, so the next launch resumes the same
Knowledge Base without asking again. `llmcorpus init` and `llmcorpus daemon --path` remain
available for scripts, CI, and remote starts; they are the same code path as the setup
API, not a parallel implementation.

The setup wizard is the first-run surface. It asks for the Knowledge Base path, shows
whether the path is inside a Git work tree, initializes the work tree when it is not,
lets the user confirm the local model endpoint, creates the runtime home, and reports what
was created. Creating a Knowledge Base from the browser runs exactly the same
initialization that `llmcorpus init` runs, so both paths produce the same authority
layout, the same configuration, and the same schema records.

The daemon binds a Knowledge Base in process. After the wizard succeeds, the daemon builds
the bound services and swaps the router, so the page the user is already looking at
becomes the ordinary application without a restart, a lost token, or a second command.
The token that the browser uses is the token the daemon itself uses, so the wizard hands
the effective token to the browser and the browser keeps it in local storage.

While the daemon is unbound, the setup API is protected by the loopback binding, by
`Host` header validation that rejects requests addressed to any other name, and by
`Origin` validation for state-changing requests. These checks are what stop another
website on the machine from creating a Knowledge Base through the browser. They are not
meant to stop a local process, which can already read the runtime home. Once the daemon is
bound, the setup API is not mounted at all and every `/api/v1` route except `/healthz`
keeps requiring the bearer token. The browser receives the token once, during setup, and
no route discloses it afterwards.

The daemon state directory is separate from any Knowledge Base runtime home, so a daemon
that has never been bound still has a home for its binding pointer and setup token. The
default runtime home of a newly created Knowledge Base is derived from the Knowledge Base
path instead of being one fixed directory, because two Knowledge Bases that share one
runtime home would share one SQLite index, one API token, and one device identity. The
recorded runtime home in `llmcorpus.toml` remains authoritative for an existing Knowledge
Base, and the CLI default changes only for Knowledge Bases created from now on.

The setup wizard does not and cannot use a browser directory picker as the source of
truth. The File System Access API is unavailable in some browsers and does not expose an
absolute path, so the path stays a validated text field and the daemon performs the Git
and filesystem checks.
