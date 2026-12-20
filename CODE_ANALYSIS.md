# menv code analysis (post-1.0.0)

Date: 2026-12-20
Scope: `src/` as shipped in menv 1.0.0, including the new `indicatif` console layer.

This is a working list of issues and hardening opportunities to address in a
later release. Severity is about impact when `menv` is used normally; the trust
model matters because `menv build` intentionally runs build and install commands
from `menv.toml` and from the checked-out branch.

## Priority summary

| ID | Area | Severity | Finding | Location |
| --- | --- | --- | --- | --- |
| FS-01 | Build / filesystem | High | `dist_dir` is not validated; absolute paths or `..` can delete directories outside the worktree | `build.rs:531`, `config.rs` |
| FS-02 | Clean / filesystem | High | `clean` will delete any non-git directory passed as `--output-dir`, including source trees or shared cache roots | `clean.rs:67`, `util.rs:149` |
| FS-03 | Build / filesystem | Medium | Existing non-menv directories used as output can have `branches/*` pruned or overwritten | `build.rs:560`, `build.rs:940` |
| FS-04 | Build / filesystem | Medium | Copying `dist_dir` follows symlinks and has no cycle protection | `util.rs:240` |
| CONC-01 | Build / clean | High | No locking around shared worktrees, output, or cache; concurrent runs race and can corrupt output | `build.rs`, `clean.rs` |
| EXEC-01 | Build / shell | Medium | `{branch}` is substituted raw into shell commands, and replacement is sequential | `build.rs:707` |
| GIT-01 | Git integration | Medium | Git inherits `GIT_DIR`/`GIT_WORK_TREE` and similar environment variables; branch listing parses human-oriented `git branch` output | `git.rs:24`, `git.rs:50` |
| GIT-02 | Git integration | Medium | Merge/date commands use ref names instead of resolved SHAs, and conflict parsing is newline-based | `git.rs:155`, `build.rs:365` |
| CACHE-01 | Incremental cache | Medium | `build_hash` omits branch name and other build inputs; changing branch names can reuse stale artifacts | `build.rs:686` |
| CACHE-02 | Incremental cache | Medium | Cache skip ignores extra files in mode output and does not verify `.meta.json` identity fields | `build.rs:467`, `build.rs:916` |
| CACHE-03 | Incremental cache | Medium | Ignored/untracked files survive worktree resets; `git clean` failures are ignored | `git.rs:119` |
| META-01 | Metadata | Low | Metadata removal/write failures are silently discarded when recording failed/conflicting modes | `build.rs:671` |
| SRV-01 | HTTP server | Medium | `serve` can expose any non-dot files in an arbitrary directory once a manifest exists | `serve.rs:51`, `serve.rs:160` |
| SRV-02 | HTTP server | Medium | No Host/Origin validation; DNS rebinding can read local preview output | `serve.rs:119` |
| SRV-03 | HTTP server | Medium | Unbounded request threads and whole-file reads into memory; no timeouts or range support | `serve.rs:109`, `serve.rs:239` |
| SRV-04 | Preview isolation | Medium | Boot screen, modules, and iframes share one origin; iframes are not sandboxed | `shell.html:1039` |
| SRV-05 | Browser launch | Low | Windows browser launch goes through `cmd /C start`, and `::` is mapped to `127.0.0.1` | `serve.rs:294`, `serve.rs:307` |
| SRV-06 | HTTP server | Low | Directory index is served without a trailing-slash redirect, breaking relative URLs for bare directory requests | `serve.rs:191` |
| BOOT-01 | Boot screen | Low | Manifest shape and `root_selector` are not validated; malformed data can leave a blank/partial page | `shell.html:916`, `shell.html:969` |
| FS-05 | Cache isolation | Low | Cache key is a truncated hash of a lossy path string; shared cache directories assume no hostile writers | `util.rs:195` |
| PERF-01 | Performance | Low | Dependency and artifact hashing read entire files into memory | `util.rs:111`, `build.rs:903` |
| DOC-01 | Docs / accuracy | Low | Git module comment says only `.git/info/exclude` is mutated, but merge/commit-tree also write git objects | `git.rs:3` |
| UX-01 | Usability | Low | Relative `--config` resolves against the current directory, not `--input-dir` | `cli.rs`, `config.rs` |
| UX-02 | Usability | Low | `{mode}` means `env_mode`, while `MENV_MODE` is `isolated`/`merged` | `build.rs:707` |
| TRUST-01 | Trust model | Informational | Build and install commands run with full user privileges, environment, and network | `util.rs:37`, `build.rs:520` |

## Detailed findings

### FS-01: `dist_dir` can delete directories outside the worktree

**Severity:** High (data loss, config-driven)

`Config::dist_dir` is an unvalidated `String`. In `attempt_mode_build`:

```rust
let dist_dir_name = ctx.config.dist_dir.as_deref().unwrap_or(DEFAULT_DIST_DIR);
let worktree_dist_dir = worktree.join(dist_dir_name);
util::remove_directory_if_exists(&worktree_dist_dir)?;
```

`Path::join` replaces the base when given an absolute path, and `..` components
walk out of the worktree. On a normal build `dist_dir = "dist"`; with
`dist_dir = ".."` the cleanup step targets the shared `worktrees` directory
(all cached worktrees for that repository), and an absolute path targets that
path directly. The subsequent build/copy steps also operate on that path.

**Recommendation:** Validate `dist_dir` and `entry` at config load (or before
use): reject absolute paths, prefixes, `.`/`..`, empty paths, and anything that
does not resolve inside the worktree/output directory. Canonicalize or normalize
with a component allowlist and re-check containment before deleting or copying.

### FS-02: `clean` accepts arbitrary non-git directories as `--output-dir`

**Severity:** High (data loss)

`validate_output_directory` only rejects:

- the repository root, or a parent that contains the repository;
- a directory that contains a `.git` entry.

Any other existing directory is accepted and `clean` calls
`remove_directory_if_exists(&output_dir)`. Examples:

- `menv clean --output-dir src` deletes the repository's `src/` directory.
- `menv clean --output-dir <cache-base>` deletes the entire cache base,
  including other repositories' caches.
- If the repository is not under `$HOME`, `menv clean --output-dir "$HOME"`
  is accepted and deletes the home directory.

**Recommendation:** Before deleting an output directory, require a menv-owned
marker (for example `manifest.json`/a versioned marker or a verified output
layout), or require an explicit `--force` for pre-existing directories that do
not look like menv output. Refuse paths that are ancestors of the cache
directory or unrelated user directories. Consider moving output only into
paths the user explicitly opted into and always printing the resolved path.

### FS-03: Build pruning assumes ownership of existing output directories

**Severity:** Medium (data loss in custom output directories)

`validate_output_directory` similarly allows an existing arbitrary directory
inside the repository (or outside it). `prune_stale_output` then walks
`<output>/branches` and removes entries not in the new manifest. If a user
points `--output-dir` at an existing project subdirectory that happens to have
a `branches/` folder, entries there can be deleted; configured branch/mode
directories are replaced.

**Recommendation:** Treat output as append-only only when it contains a menv
ownership marker; otherwise refuse to write into a non-empty directory unless
`--force` is passed. Validate missing/legacy markers before pruning.

### FS-04: `copy_directory_recursive` follows symlinks

**Severity:** Medium

`copy_directory_recursive` uses `fs::metadata(&from)`, which follows symlinks.
A symlink in `dist_dir` pointing to a host directory is recursively copied into
the served output; symlink loops recurse until stack/OS limits are hit. A
branch build could also create a symlink that pulls host files into `menv_dist`
(although build scripts already have arbitrary execution privileges, this also
affects tracked symlinks copied by builds). `collect_artifacts_into` ignores
symlink entries via `DirEntry::file_type`, so the copied-then-materialized tree
and the artifact list can diverge.

**Recommendation:** Use `symlink_metadata`, reject or safely recreate symlinks
without following them, and detect visited directory identities/ancestors to
prevent cycles.

### CONC-01: No locking around shared worktrees, output, or cache

**Severity:** High (corruption/races)

All worktrees live in a per-repository cache path, and the output directory is
shared by subsequent builds. There is no lock file or ownership check:

- Two `menv build` runs can reset/clean/remove each other's worktrees while a
  build is running.
- `menv clean` during a build removes worktrees and output under the running
  build.
- A concurrent `serve` auto-build can race with an explicit build.
- A process with write access to `MENV_CACHE_DIR` can replace a worktree path
  with another repository/symlink; `ensure_worktree` only checks that
  `<worktree>/.git` exists before running `git reset --hard` there.

**Recommendation:** Add a per-repository lock (build/clean mutual exclusion,
with clear timeout/error behavior), verify a worktree's git common directory and
ownership before resetting it, and create cache directories with restrictive
permissions where supported.

### FS-05: Cache identity and permissions

**Severity:** Low to Medium

`resolve_repo_cache_dir` hashes `canonical.to_string_lossy().as_bytes()` and
takes only the first 16 hex characters (64 bits). Non-UTF-8 paths can collide
after lossy conversion, and the truncated fingerprint is weaker than SHA-256.
A shared `MENV_CACHE_DIR` also trusts any process/user that can write to it.
`looks_like_menv_cache` only checks that the parent directory is named `menv`;
it does not verify ownership or the shape of the hash segment.

**Recommendation:** Hash full path bytes (platform-specific `OsStr` bytes on
Unix, wide encoding on Windows), use a full SHA-256 or at least 128-bit prefix,
document `MENV_CACHE_DIR` as trusted storage, and consider per-user cache
permissions and a cache marker.

### EXEC-01: Raw placeholder substitution in build scripts

**Severity:** Medium (shell injection / broken quoting)

`render_build_script` replaces `{branch}` with the raw branch name:

```rust
script
    .replace("{mode}", env_mode)
    .replace("{branch}", branch)
    .replace("{sha}", sha)
```

Git accepts branch names containing shell metacharacters (`;`, `$()`, `&`,
`|`, backticks, quotes), verified with `git check-ref-format --branch`.
If a trusted `menv.toml` uses `{branch}` inside a command (for example
`npm run build -- --branch {branch}`), a branch name with spaces or shell
syntax changes the command structure or executes extra shell code. Even without
malice, legitimate names can break the build command. Sequential replacement
also means a branch name containing `{sha}` gets replaced in the second pass.

**Recommendation:** Do not interpolate branch names into shell syntax. Prefer
passing values through the already-present `MENV_*` environment variables, or
shell-quote/escape values for the active shell and document the quoting. Do a
single-pass placeholder replacement for all variables.

### GIT-01: Git environment/config inheritance and branch parsing

**Severity:** Medium (wrong repository or missed branches)

`run_git` inherits the full process environment, including `GIT_DIR`,
`GIT_WORK_TREE`, `GIT_INDEX_FILE`, `GIT_OBJECT_DIRECTORY`, and
`GIT_ALTERNATE_OBJECT_DIRECTORIES`. In shells/hooks where these are set, git
commands can operate on a different repository than `--input-dir`. The code
also parses `git branch` human output:

- `color.branch=always` can inject ANSI escapes;
- `trim_start_matches(['*', '+'])` strips a leading `+` from a real branch name
  (for example `+foo` is a valid branch name);
- lossy UTF-8 decoding can lose non-UTF-8 branch names.

**Recommendation:** Clear/override repository-selection git environment
variables for internal git calls, force non-interactive/stable git settings
(`LC_ALL=C`, `GIT_TERMINAL_PROMPT=0`, color off), and list refs with
`git for-each-ref --format=%(refname:short) refs/heads/` (or porcelain output
with `-z` where applicable) instead of parsing `git branch`.

### GIT-02: Refs resolved by name and fragile conflict parsing

**Severity:** Medium (race / mis-parsed conflicts)

`compute_merge_tree` runs `git merge-tree ... base branch` with names, and
`read_commit_date` uses `base_branch`; these are not the commit SHAs that were
resolved earlier. If a branch moves between resolution and merge, metadata
(`sha`/`base_sha`) can disagree with the built merge. Conflict paths are parsed
line-by-line until a blank line; filenames containing newlines or quoted paths
can be mis-parsed.

**Recommendation:** Resolve branch/base refs once to commit SHAs and use those
SHAs consistently for merge-tree/read_commit_date, and parse conflict output
with a NUL-delimited/structured format where the installed git supports it.

### CACHE-01: `build_hash` does not cover all inputs

**Severity:** Medium (wrong incremental result)

`compute_build_hash` hashes the raw build script, configured install script,
`dist_dir`, `entry`, `env_mode`, and mode. It does not include:

- the resolved branch name, even though `MENV_BRANCH` and `{branch}` affect the
  build; two names that sanitize to the same id (`feature/a` vs `feature__a`)
  or an edited config can reuse an artifact built under the old name;
- the effectively rendered script (placeholder values are not hashed);
- toolchain/package-manager versions and ignored or untracked files;
- `root_selector` is not part of the build inputs (normally manifest-only, but
  worth documenting).

**Recommendation:** Include the resolved branch name and effective rendered
build/install commands in the cache key; consider recording toolchain versions
or a cache schema version. Verify cache identity fields match the current
branch/mode before skipping.

### CACHE-02: Cache validation allows extra files and stale identity fields

**Severity:** Medium (served tampering/integrity gap)

The incremental check verifies that each listed artifact exists with the
recorded hash, but does not check for unlisted extra files in the mode output
directory. Added files survive an `up to date` skip and are served. Existing
`.meta.json` values `id`, `branch`, and `mode` are not compared with the current
configuration before reuse.

**Recommendation:** Either prune mode output to the recorded artifact list on
a skip, or record and verify a complete directory inventory. Compare metadata
identity fields and a cache schema version as part of the skip check.

### CACHE-03: Ignored/untracked files and ignored clean failures

**Severity:** Medium (non-reproducible builds / stale leakage)

`ensure_worktree` runs `git reset --hard <rev>` and then
`git clean -fd -e node_modules -e .menv-deps-hash`, ignoring the result.
`git clean -fd` without `-x` leaves ignored files (for example local `.env`,
caches, generated config) from a previous branch in the worktree. If clean
fails, untracked files remain as well. Builds can therefore consume stale
files from an earlier branch/run.

**Recommendation:** Check and report clean/reset failures; decide explicitly
which ignored files should survive (document `node_modules` exception) and
remove or isolate all other ignored state between builds, or run builds from a
fresh staging checkout when reproducibility matters.

### META-01: Silent metadata failures

**Severity:** Low to Medium

`store_mode_metadata` ignores errors from removing the old mode directory,
creating the directory, and writing `.meta.json` (`let _ = ...`). A failed mode
can be recorded in the manifest while leaving stale artifacts/metadata or no
metadata on disk, and the operation still reports success.

**Recommendation:** Return `Result` from `store_mode_metadata` and propagate
errors (or at least print a clear warning and make the failure visible in the
build summary).

### SRV-01: `serve` serves arbitrary directories once a manifest exists

**Severity:** Medium

If `manifest.json` exists, `serve` skips auto-build and serves any non-dotfile
under `--output-dir`. It does not verify that the directory is menv-generated
or restrict serving to `index.html`, `manifest.json`, and `branches/`. Pointing
`serve` at a project directory or home directory (with a manifest present)
exposes unrelated non-dot files; `--host 0.0.0.0` exposes them on the network.

**Recommendation:** Require a generated-output marker/layout check or serve an
allowlist of menv files/directories. Warn when output is outside the default
layout or contains unexpected top-level files.

### SRV-02: No Host/Origin validation (DNS rebinding)

**Severity:** Medium

The server accepts any `Host` header and returns no restrictive origin policy.
A browser page on an attacker-controlled domain that resolves to `127.0.0.1`
(DNS rebinding) can become same-origin with the preview server and read the
manifest and built artifacts. This matters especially when `--host 0.0.0.0` or
when previews contain sensitive source maps/data.

**Recommendation:** Validate `Host` against the requested bind address/port
(and localhost aliases), reject unexpected hosts, and document that `serve` is
a local development server with no auth/TLS. Consider a per-session token or
same-site isolation for LAN use.

### SRV-03: Unbounded request threads and whole-file buffering

**Severity:** Medium (resource exhaustion)

`serve` spawns one scoped thread per incoming request with no concurrency cap.
`file_response` reads the entire file into memory for every GET and even HEAD
(the comment explains this is for Content-Length), with no streaming, range
support, or request timeouts. Large bundles or many concurrent requests can
consume significant memory/threads, and slow clients can tie up resources.

**Recommendation:** Use a bounded worker pool/semaphore, stream response bodies
from files (or use size metadata for HEAD), set connection/request timeouts,
and consider range support for large assets.

### SRV-04: No isolation between branch previews

**Severity:** Medium (High for untrusted branches)

All branches and modes are served from one origin. Modules execute in the boot
screen document, and iframe previews are not given a `sandbox` attribute.
A preview can read the manifest, other previews, and parent DOM state; all
previews share cookies/origin storage with anything else on that host/port.
This is especially relevant if menv is used to preview untrusted pull requests.

**Recommendation:** Document the trust boundary; for untrusted code, serve each
preview from a separate origin/port or sandboxed iframe without
`allow-same-origin`, and add a CSP where compatible with built apps.

### SRV-05: Browser URL / launcher hardening

**Severity:** Low

`browser_url` builds `http://{host}:{port}/` from the user-supplied `--host`
string without validation. On Windows, `open_browser` invokes
`cmd /C start "" <url>`; host values containing shell metacharacters are a
quoting/command-construction hazard if a valid host string is ever accepted.
Also, `--host ::` is mapped to `127.0.0.1` even if the server is IPv6-only on
some systems.

**Recommendation:** Validate the host as an IP/known hostname before binding,
derive the browser URL from the bound local address when possible, and use a
safer Windows launcher or strict quoting independent of user input.

### SRV-06: Directory requests without trailing slash

**Severity:** Low

Requesting `/branches/<id>/<mode>` without a trailing slash returns the
directory's `index.html` at a URL whose base directory is the parent. Relative
asset URLs inside that HTML resolve one level too high. The tests currently
expect the 200 response for both forms.

**Recommendation:** Redirect directory requests without a trailing slash to the
slash-terminated URL (or document/preserve behavior deliberately).

### BOOT-01: No manifest/schema validation and selector error handling

**Severity:** Low

`startBootScreen` catches fetch/JSON errors, but not unexpected JSON shapes:
`manifest.branches.map` throws if `branches` is missing/not an array, leaving
a missing/partial screen. `ensureRoot` calls `document.querySelector(trimmed)`
without catching invalid selectors, so a bad `root_selector` rejects the boot
sequence without the error overlay.

**Recommendation:** Validate the manifest shape in the boot screen (and/or
version the schema), catch selector errors and show the existing error overlay
with a helpful message.

### PERF-01: Whole-file hashing/reading

**Severity:** Low

`hash_dependencies` and `collect_artifacts_into` / `artifacts_are_intact` read
whole files into memory before hashing; large bundles or lockfiles cause
repeated allocations and copies. Stream hashing with `BufReader`/`io::copy`
and reject unreasonable sizes if desired.

### DOC-01: Git mutation docs are incomplete

**Severity:** Low

`git.rs` says the only repository mutation is appending to `.git/info/exclude`,
but `git merge-tree --write-tree` and `git commit-tree` write git objects (and
worktree add updates git's worktree registry). Synthetic merge commits are
dangling objects until git GC. Update documentation and consider explaining
object-store growth/GC behavior.

### UX-01 / UX-02: Configuration ergonomics

- A relative `--config` is resolved against the current working directory,
  not `--input-dir`; `menv build --input-dir ../app` still looks for
  `./menv.toml`. This is documented but easy to trip over, especially with
  `serve` auto-build.
- `{mode}` in build scripts expands to `env_mode` (default `test`), while
  `MENV_MODE` is `isolated`/`merged`. This naming mismatch is easy to
  misread; consider a clearer placeholder name (for example `{env_mode}`) with
  a compatibility alias.

### TRUST-01: Build execution trust boundary

`run_shell_inherited` executes configured install/build commands and the
checked-out project's package-manager/build scripts with the user's privileges,
full environment, and network access. It is not a sandbox; build output can
also emit terminal control sequences. Document clearly that only trusted
repositories/branches should be built. Timeouts and signal-aware cleanup are
not implemented, so a hung build or interrupt can leave partial state.

## Existing controls worth preserving

- Server requests: GET/HEAD only, percent-decoding validation, rejection of NUL,
  backslashes, dotfiles/`.meta.json`, canonical path containment check, symlink
  escape protection, `Cache-Control: no-store`, and `X-Content-Type-Options:
  nosniff`.
- Build safety: output target validation for repository root/ancestors/other
  git repositories; sanitized branch id collision rejection before writes.
- Git: pinned merge identity/date, deterministic synthetic merge commits,
  `--end-of-options` on revision resolution, excluded output insertion kept in
  `.git/info/exclude` without touching tracked files.
- Cache integrity: artifact SHA-256 validation, stale output pruning, entry
  existence checks, and dependency marker keyed by dependency files plus
  effective install command.
- Boot screen: DOM construction via `createElement`/`textContent` (no
  `innerHTML`/`eval` in the boot script), localized strings inserted as text,
  13-language support with RTL handling.
- Console: `indicatif` progress bars/spinners on interactive terminals with a
  plain-line fallback when redirected or `TERM=dumb`.

## Suggested roadmap for a later version

1. **Patch/hardening release:** FS-01 (`dist_dir`/`entry` validation), FS-02/03
   (clean and output ownership markers), EXEC-01 (shell-safe placeholders),
   CONC-01 (locking), GIT-01/02 (sanitized git environment, `for-each-ref`,
   resolved SHAs), SRV-01/02/03 (output allowlist, Host validation, bounded
   streaming server), symlink-safe copy (FS-04), metadata error propagation
   (META-01), and regression tests for each case.
2. **Cache/UX release:** CACHE-01/02/03, full path hash (FS-05), schema/version
   validation in the boot screen (BOOT-01), config path/placeholder cleanup
   (UX-01/02), and docs updates (DOC-01/TRUST-01).
3. **Longer term:** per-preview origin/sandbox isolation for untrusted branch
   review (SRV-04), build timeouts/cancellation, and optional parallel builds
   with explicit concurrency controls.
