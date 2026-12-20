# menv — multiplex environment builder

> Version **1.0.0** (2026)

`menv` builds and previews several git branches side by side.

For every configured branch it produces two browser-loadable variants:

- **isolated** — the branch committed as-is.
- **merged** — the branch merged onto a base branch (default: `test`), computed without touching your checkout.

It then serves a boot screen that lets you open any successful build, see failed or conflicting builds at a glance, and copy shareable links pinned to a branch, mode, and commit.

Your real working tree, branches, and `dist/` are never modified. All builds happen in separate detached git worktrees stored outside the repository.

---

## Installation

`menv` is distributed as source and installed with Cargo. Requirements:

- [Rust](https://rustup.rs/) stable (edition 2024 support)
- Git (runtime: **2.38 or newer** for merged mode)

Install from a clone:

```sh
git clone https://github.com/arthuralmeidadev/menv.git
cd menv
cargo install --path .
```

Or install directly from the repository:

```sh
cargo install --git https://github.com/arthuralmeidadev/menv
```

Cargo installs the binary into its bin directory, usually `~/.cargo/bin` (`%USERPROFILE%\.cargo\bin` on Windows). Make sure that directory is on your `PATH` (rustup adds it automatically). Then verify the installation:

```sh
menv --version
# menv 1.0.0
```

For local development you can also run `cargo build --release` and use `target/release/menv` (`menv.exe` on Windows) directly.

### Windows PowerShell PATH example

If `menv` is not found after installing with Cargo, add Cargo's bin directory to the current session or permanently via the Windows environment variables UI:

```powershell
$env:Path += ";$env:USERPROFILE\.cargo\bin"
menv --version
```

---

## Quick start

Requirements for a project you want to preview:

- A git repository (normal checkout, linked worktree, or submodule) with the branches you want to build checked out locally.
- Git **2.38 or newer** for merged mode (`git merge-tree --write-tree`).
- A build command that produces the configured entry file inside `dist/` (default `dist/index.js`), plus any package manager your build uses (`npm`, `pnpm`, `yarn`, `bun`).

Create `menv.toml` at the repository root:

```toml
build_script = "node build.mjs"
base_branch = "test"

[[git_branches]]
name = "feature/a"
alias = "Feature A"

[[git_branches]]
name = "feature-b"
alias = "Feature B"
```

Build, then serve:

```sh
menv build
menv serve
```

`menv serve` prints the URL (default `http://127.0.0.1:3000/`). If no build output exists yet it runs `menv build` automatically. The browser is **not** opened automatically by default; open the printed URL yourself or pass `--auto-open` to launch your default browser.

A minimal `build.mjs` that satisfies module mode:

```js
import { mkdirSync, writeFileSync } from "node:fs";

const branch = process.env.MENV_BRANCH;
const mode = process.env.MENV_MODE;

mkdirSync("dist", { recursive: true });
writeFileSync(
  "dist/index.js",
  `document.querySelector("#root").textContent = ${JSON.stringify(`${branch} [${mode}]`)};`,
);
```

> With no `package.json`, dependency installation is skipped automatically.

---

## Commands

All commands support `menv <command> --help` (and `menv help <command>`) with detailed descriptions, options, examples, and exit-code notes.

All relative paths passed to `--input-dir`, `--output-dir`, and `--config` behave as follows:

- `--input-dir` is the repository root (default `.`).
- `--output-dir` is resolved relative to `--input-dir` unless it is absolute (default `menv_dist`).
- `--config` is used as given (default `menv.toml`).

### `menv build`

```text
menv build [--config <PATH>] [--input-dir <DIR>] [--output-dir <DIR>]
```

Builds every configured branch in both modes with `indicatif` progress bars, completion percentage, per-mode timings, and a final summary, writes `manifest.json` and the boot screen into the output directory, and exits `1` if any mode failed. Conflicts are not failures.

Interactive terminals get live progress bars and spinners; when stdout/stderr are redirected (CI, tests, pipes) or `TERM=dumb`, `menv` falls back to plain line output so logs remain readable and stable.

Before creating the output directory, `menv` refuses unsafe targets such as the repository root itself, a parent directory containing the repository, or another git repository. It also prunes stale branch/mode directories left in the output from earlier configurations.

Use `menv build --help` for options and exit-code details.

| Option | Short | Default | Meaning |
| --- | --- | --- | --- |
| `--config` | `-c` | `menv.toml` | TOML configuration file |
| `--input-dir` | `-i` | `.` | Repository to build |
| `--output-dir` | `-o` | `menv_dist` | Output directory |

### `menv serve`

```text
menv serve [--config <PATH>] [--input-dir <DIR>] [--output-dir <DIR>] [--port <PORT>] [--host <HOST>] [--auto-open]
```

Serves the generated output directory over HTTP and prints the URL. Press `Ctrl+C` to stop.

If the output directory has no `manifest.json` (for example before the first build or after `menv clean`), `menv serve` automatically runs `menv build` using the same `--config`, `--input-dir`, and `--output-dir` before starting the server.

The browser is not opened automatically by default. Pass `--auto-open` to launch your default browser after the server starts.

| Option | Short | Default | Meaning |
| --- | --- | --- | --- |
| `--config` | `-c` | `menv.toml` | Configuration used when an automatic build is needed |
| `--input-dir` | `-i` | `.` | Repository containing the output |
| `--output-dir` | `-o` | `menv_dist` | Output directory to serve |
| `--port` | `-p` | `3000` | TCP port to listen on (`0` picks a free port) |
| `--host` | — | `127.0.0.1` | Bind address (`0.0.0.0` exposes to the network) |
| `--auto-open` | — | off | Launch the default browser automatically after the server starts |

Behavior:

- Automatically builds when the output directory has no `manifest.json`.
- Supports `GET` and `HEAD` only; other methods return `405` with `Allow: GET, HEAD`.
- Serves `index.html` for directory paths.
- Rejects path traversal and symlinks escaping the output directory (`404`).
- Refuses dotfiles and hidden internal sidecars such as `.meta.json` (`404`).
- Sends `Cache-Control: no-store` so rebuilding while the server runs shows fresh output.
- Has no authentication or TLS. Keep `127.0.0.1` unless you intentionally want LAN access.

Use `menv serve --help` for options and examples.

### `menv clean`

```text
menv clean [--input-dir <DIR>] [--output-dir <DIR>] [--dry-run]
```

Removes:

1. the generated output directory (default `menv_dist`), and
2. this repository's cache directory, including its persistent worktrees, installed `node_modules`, and dependency markers.

Before deleting the cache, registered git worktrees under it are removed with `git worktree remove --force --force` and pruned, so `git worktree list` stays clean. The command is idempotent and reports `Nothing to clean.` when nothing exists.

Safety:

- Refuses to delete the repository root, any parent directory containing it, or a directory that looks like another git repository.
- Works from normal checkouts, linked worktrees, and submodules (detected with `git rev-parse --absolute-git-dir`).
- Only removes cache paths matching menv's own `<cache-base>/menv/<repo-hash>` layout.
- `--dry-run` prints what would be removed without deleting anything.
- Does not modify branches, commits, or the tracked working tree. The generated line in `.git/info/exclude` is left in place (harmless).

---

## Configuration

`menv.toml` has top-level build settings and a list of `[[git_branches]]`. Unknown top-level or branch keys are rejected with a parse error instead of being silently ignored.

### Top-level keys

| Key | Default | Description |
| --- | --- | --- |
| `build_script` | `"npm run build"` | Shell command used to build each branch/mode |
| `install_script` | auto-detected | Shell command that installs dependencies in the worktree |
| `base_branch` | `"test"` | Branch that merged mode merges onto |
| `env_mode` | `"test"` | Bundler/environment mode; exposed as `{mode}` and `MENV_ENV_MODE` |
| `dist_dir` | `"dist"` | Directory the build script writes, relative to the worktree |
| `entry` | `"index.js"` | Entry file inside `dist_dir`; `.html` selects iframe mode |
| `root_selector` | `"#root"` | DOM selector the boot screen provides for the mounted module |
| `git_branches` | required | List of branches to build |

### `[[git_branches]]` keys

| Key | Required | Description |
| --- | --- | --- |
| `name` | yes | Local git branch name exactly as git knows it (for example `feature/login`) |
| `alias` | no | Display name on the boot screen |
| `build_script` | no | Overrides the top-level `build_script` for this branch |

Example with all top-level overrides:

```toml
build_script = "npm run build -- --mode {mode}"
install_script = "npm ci"
base_branch = "test"
env_mode = "test"
dist_dir = "dist"
entry = "index.js"
root_selector = "#root"

[[git_branches]]
name = "feature/login"
alias = "Login flow"

[[git_branches]]
name = "fix/cart-totals"
alias = "Cart totals fix"
build_script = "npm run build:single -- --mode {mode}"
```

### Placeholders and environment variables

Before the build script runs, these placeholders are substituted:

| Placeholder | Value |
| --- | --- |
| `{mode}` | `env_mode` (default `test`) |
| `{branch}` | Real branch name |
| `{sha}` | Commit being built; in merged mode this is the synthetic merge commit |

The shell also receives these environment variables:

| Variable | Value |
| --- | --- |
| `MENV_BRANCH` | Real branch name |
| `MENV_MODE` | `isolated` or `merged` |
| `MENV_SHA` | Commit being built |
| `MENV_ENV_MODE` | `env_mode` |

Commands run through `cmd /C <command>` on Windows and `sh -c <command>` on other platforms, so use shell syntax compatible with that platform's shell.

### Dependency installation

If `install_script` is set, it is always used as written. Otherwise `menv` picks a command from the files present in the worktree:

| Files present | Install command |
| --- | --- |
| `pnpm-lock.yaml` | `pnpm install --frozen-lockfile` |
| `yarn.lock` | `yarn install --frozen-lockfile` |
| `bun.lockb` or `bun.lock` | `bun install --frozen-lockfile` |
| `package-lock.json` | `npm ci` |
| `package.json` only | `npm install` |
| No `package.json` | skipped |

Installation is cached in the worktree via a `.menv-deps-hash` marker. Its value hashes `package.json`, all supported lockfiles, and the effective install command (`install_script` or the auto-detected script), so install is skipped when all of those are unchanged and re-run when any of them changes.

### Cache location

Worktrees live in a per-repository cache directory, keyed by the first 16 hex characters of SHA-256 over the repository's canonical path:

```text
<cache-base>/menv/<repo-hash>/worktrees/<sanitized-branch-id>-<mode>
```

`<cache-base>` is chosen in this order:

1. `MENV_CACHE_DIR` environment variable, if set
2. Windows: `%LOCALAPPDATA%`
3. `$XDG_CACHE_HOME`
4. `$HOME/.cache`
5. OS temporary directory

Each worktree is a detached checkout. Running `menv clean` removes this repository's cache directory; the cache is safe to delete at any time because it is fully regenerable.

---

## How it works

### 1. Branch discovery and commits

`menv build` reads the config, lists **local** branches with `git branch`, and verifies every configured branch exists. Missing branches and branches that cannot resolve to a commit produce a warning and are skipped; they do not fail the run.

Every branch commit is resolved with:

```sh
git rev-parse --verify --end-of-options <branch>^{commit}
```

Only committed state is built. Uncommitted changes in your working tree are ignored.

### 2. Isolated mode

Each branch is checked out detached in its own cached worktree:

```text
<cache>/menv/<repo-hash>/worktrees/<id>-isolated
```

The target is the branch commit as-is. `base_sha` is empty for isolated mode.

### 3. Merged mode

Merged mode merges the branch onto `base_branch` in memory:

```sh
git merge-tree --write-tree --name-only <base_branch> <branch>
```

- **Exit 0 (clean merge):** the resulting tree is turned into a synthetic commit with `git commit-tree`, with parents `[base_commit, branch_commit]` and pinned identity (`menv <menv@local>`) for all author/committer name, email, and date fields. Inherited `GIT_AUTHOR_*` and `GIT_COMMITTER_*` variables cannot override it, which keeps the generated merge commit SHA deterministic so unchanged merged builds can be skipped incrementally.
- **Exit 1 (conflict):** the mode is recorded with status `conflict` and the list of conflicted files. No build is attempted for that mode, and the run still exits `0` unless something else failed.
- **Missing base branch:** a warning is printed and merged mode is omitted for all branches.

Requires Git 2.38+ for `merge-tree --write-tree`.

### 4. Persistent worktrees

Worktrees are reused between runs:

- Existing worktree: `git reset --hard <target>` and `git clean -fd -e node_modules -e .menv-deps-hash`.
- Missing or broken worktree: remove it if registered, delete the directory, `git worktree prune`, then `git worktree add --detach <path> <target>`.

`node_modules` and the dependency marker survive branch and commit switches, so dependencies are only reinstalled when `package.json` or a lockfile changes.

### 5. Building and collecting artifacts

Inside each mode worktree, `menv`:

1. Updates the worktree to the target commit.
2. Computes the dependency hash and installs only if needed.
3. Deletes any previous `dist_dir` in the worktree.
4. Renders placeholders and runs the build script with `MENV_*` variables.
5. Requires `dist_dir` to exist afterwards.
6. Replaces `menv_dist/branches/<id>/<mode>/` with a copy of `dist_dir`.
7. Detects the entry file, records the entry and SHA-256 hashes of every copied artifact in `.meta.json`, and writes the manifest.
8. Removes stale `branches/<id>` and mode directories that are not present in the new manifest.

A failed build removes any previous artifacts for that mode and records `failed` metadata, so stale output cannot remain behind a failure. Other branches and modes continue building.

### 6. Incremental skip

Before installing or building a mode, `menv` compares the existing `<mode>/.meta.json` with the current inputs. The mode is reported as `up to date` and skipped only when all of these match:

- `status` is `ok`
- `sha` equals the target commit (including the deterministic merged commit)
- `base_sha` equals the current base commit
- `deps_hash` equals the current dependency hash
- `build_hash` matches the effective build script, install script, `dist_dir`, `entry`, `env_mode`, and mode
- the recorded entry file still exists in the output directory
- every file listed in the `.meta.json` `artifacts` array still exists with its recorded SHA-256 hash

If any check fails (including missing/legacy `.meta.json` without artifact hashes), the build runs and overwrites the mode output. Deleting `.meta.json`, a copied artifact, or the whole output directory forces a rebuild.

### 7. Output layout

```text
menv_dist/
├── index.html                       # generated boot screen (embedded in the binary)
├── manifest.json                    # branch/mode index read by the boot screen
└── branches/
    └── <sanitized-branch-id>/
        ├── isolated/
        │   ├── <entry and any other files from dist_dir>
        │   └── .meta.json           # incremental-build cache record
        └── merged/
            ├── <entry and any other files from dist_dir>
            └── .meta.json
```

Branch identifiers replace `/` with `__` and any character outside `[A-Za-z0-9_-]` with `_`. For example, `feature/login` becomes `feature__login`. The original branch name is preserved in the manifest and git operations. Configuration validation rejects duplicate branch names and any two branch names that would sanitize to the same id before writing output.

### 8. `.git/info/exclude`

On build, `menv` makes sure the output directory is ignored by git without editing `.gitignore`:

- If `git check-ignore` already covers the path, nothing happens.
- Otherwise the repo-relative output path (for example `menv_dist`) is appended once to `<git-common-dir>/info/exclude`.

This file is local to your clone and applies across worktrees. Repeated builds do not duplicate the line.

### 9. Boot screen and loading

`menv build` writes a self-contained `index.html` next to `manifest.json`. The page:

- Fetches `./manifest.json` with caching disabled.
- Auto-detects the browser language and translates the interface. Supported languages: US English (default), German, Spanish, Brazilian Portuguese, Italian, French, Afrikaans, Russian, Mandarin Chinese, Cantonese, Japanese, Arabic, and Hindi. Arabic switches the page to right-to-left layout, and dates use the detected locale.
- Without query parameters, shows the branch chooser with search/filter, status badges, commit SHAs, build times, errors, and conflict file lists.
- With `?branch=<id>&mode=<isolated|merged>&sha=<sha>`, loads that build directly:
  - `kind: "module"`: ensures the configured root element exists, injects a floating toolbar, and runs `import("./<entry>?v=<sha>")`. The module is expected to mount itself into `root_selector`.
  - `kind: "iframe"`: embeds `./<entry>` in a full-page iframe.
- Switches branches by navigating to a new URL (full page reload). ES modules and their injected CSS/globals cannot be unloaded cleanly, so a reload guarantees a fresh document.
- Shows an error overlay with a "Back to chooser" action if the manifest or selected artifact cannot be loaded.

The `Copy link` button copies the absolute pinned URL. The `sha` query parameter is informational: if the manifest's current SHA differs from the one in the URL, the toolbar notes the mismatch but still loads the current build. Historical builds are not retained.

---

## Manifest reference

`manifest.json` is the machine-readable contract between the build pipeline and the boot screen. Field names are camelCase.

Example:

```json
{
  "generatedAt": 1797772153,
  "baseBranch": "test",
  "baseSha": "0123456789abcdef0123456789abcdef01234567",
  "menvVersion": "1.0.0",
  "rootSelector": "#root",
  "branches": [
    {
      "id": "feature__a",
      "name": "feature/a",
      "alias": "Feature A",
      "modes": {
        "isolated": {
          "kind": "module",
          "sha": "89abcdef0123456789abcdef0123456789abcdef",
          "baseSha": null,
          "status": "ok",
          "entry": "branches/feature__a/isolated/index.js",
          "builtAt": 1797772153,
          "error": null,
          "conflictFiles": []
        },
        "merged": {
          "kind": "module",
          "sha": "fedcba9876543210fedcba9876543210fedcba98",
          "baseSha": "0123456789abcdef0123456789abcdef01234567",
          "status": "ok",
          "entry": "branches/feature__a/merged/index.js",
          "builtAt": 1797772153,
          "error": null,
          "conflictFiles": []
        }
      }
    }
  ]
}
```

Mode fields:

- `kind`: `"module"`, `"iframe"`, or `null` when not built.
- `status`: `"ok"`, `"failed"`, or `"conflict"`.
- `entry`: path relative to the output root; `null` when there is no artifact.
- `sha`: branch commit, or the synthetic merged commit for successful merged builds.
- `baseSha`: base commit used for merged mode; `null` for isolated mode.
- `error`: message for failed/conflicting modes; otherwise `null`.
- `conflictFiles`: conflicted file paths when `status` is `"conflict"`; otherwise `[]`.

`baseBranch` is always the configured base branch name. `baseSha` is `null` if the base branch was not found locally. The `merged` mode key is absent when merged mode is disabled.

Each mode directory also contains `.meta.json` with additional cache fields (`depsHash`, `buildHash`, `branch`, `alias`, `id`, `mode`, and `artifacts`).

---

## Making your app loadable

### Module mode (default)

For `kind: "module"`, `dist_dir/<entry>` (default `dist/index.js`) must be a browser-executable ES module:

- It must mount the application into the element matching `root_selector` (or create that element itself).
- It must apply styles itself (for example inline CSS injection or a CSS-in-JS runtime), because external stylesheets are not injected by the boot screen.
- Relative imports/assets inside the bundle work because the whole `dist_dir` is copied next to the entry under `branches/<id>/<mode>/`.

Typical approaches:

- Build the app as a single-file library/bundle targeting ES modules and inline CSS into the JS bundle.
- Use a bundler plugin that injects extracted CSS into the JS bundle.
- For Vite, configure the output entry to `dist/index.js` and ensure CSS is injected by the module rather than emitted as a separate stylesheet linked from HTML. Common failure to check: the build emits only `index.html` plus separate JS/CSS.

### Iframe fallback

If `dist_dir/<entry>` is missing but `dist_dir/index.html` exists, `menv` prints a warning, classifies the build as `kind: "iframe"` with entry `index.html`, and the boot screen loads it in a full-page iframe. The build is still marked `ok`.

Setting `entry = "index.html"` explicitly chooses iframe mode without the warning.

### Entry failures

If neither the configured entry nor `index.html` exists, the mode is marked `failed` with an explanatory error. The manifest and chooser remain usable for other branches and modes.

---

## Limitations and notes

- **Merged mode requires git 2.38+** and a locally existing base branch.
- **Only local branches** are built. Remote-tracking branches are not discovered automatically.
- **Only committed state** is built; uncommitted or untracked changes in your real checkout are not included.
- **Two fixed modes per branch** (`isolated`, `merged`) and one base branch.
- **Sequential execution:** branches and modes build one after another (not in parallel).
- **No watch mode:** rebuild manually after pushing/committing changes.
- **Pinned links are not archives:** `?sha=` is informational; only the latest build in `menv_dist` is served.
- **Per-branch override is limited to `build_script`** (plus display `alias`).
- **Full reload on branch switch**, by design, to reset module and CSS state.
- **Failed modes exit 1** even though the manifest is still written and other branches are built. Conflicts and missing configured branches do not cause a nonzero exit.
- **Clean removes cached dependency installs** along with worktrees; the next build reinstalls dependencies.
- **`serve` is a development server** with no auth/TLS and only `GET`/`HEAD` support. Do not expose it publicly.
- **Trust boundary:** `menv build` executes `build_script`/`install_script` and package-manager scripts from the checked-out branch with your user privileges, full environment, and network access. It is not a sandbox; only build repositories and branches you trust. See [CODE_ANALYSIS.md](CODE_ANALYSIS.md) for known issues and a hardening roadmap.
- **Sanitized branch id collisions are rejected:** configured branch names must sanitize to unique output ids, so `feature__a` and `feature/a` cannot both be configured.
- **No historical artifact retention:** mode output directories are replaced on rebuild and branch/mode directories missing from the latest manifest are pruned.

---

## For coding agents

Useful rules when driving `menv` non-interactively:

1. **Build is non-interactive.** Run `menv build --input-dir <repo> --output-dir <dir>` and check the process exit code.
   - `0`: no failed modes (conflicts and warnings may still be present in the manifest and logs).
   - `1`: a fatal error or at least one mode has `status: "failed"`.
2. **Read `manifest.json` instead of parsing console output.** Determine success per branch/mode from `branches[].modes.<mode>.status`, error text from `error`, and conflict paths from `conflictFiles`.
3. **Use manifest fields for URLs.** Construct selection URLs as `<base>/?branch=<id>&mode=<mode>&sha=<sha>`, where `id` is the sanitized `branches[].id`, not necessarily the git branch name.
4. **Do not assume merged mode exists.** Check for the `merged` key; it is omitted when the base branch is unavailable.
5. **Do not edit `.git/info/exclude` manually for menv output.** Build handles it idempotently. `clean` intentionally leaves the line in place.
6. **Prefer `menv clean --dry-run` before `menv clean`** when cleaning paths supplied by a user. `clean` refuses unsafe targets, but dry-run makes the intended deletions explicit.
7. **`serve` blocks until terminated.** It automatically runs `build` when the output directory has no `manifest.json`, and browser launch is disabled by default (pass `--auto-open` to launch the browser). Run it in the background with a fixed `--port`; use `--config` if the automatic build should use a non-default config file.
8. **Do not place user data in the cache directory or `menv_dist`.** Both are treated as regenerable.
9. **Incremental behavior:** unchanged builds print `up to date` and do nothing. To force a rebuild, delete the output directory, run `menv clean`, or delete the affected mode's `.meta.json`.

---

## Development

```sh
cargo check
cargo build --release
```

The release binary is `target/release/menv` (`menv.exe` on Windows). The boot screen HTML is embedded into the binary at compile time from `src/dispatcher/build/shell.html`, so no asset files are needed at runtime. `menv build`, `serve`, and `clean` use `indicatif` for interactive progress (via `src/ui.rs`); `menv serve` uses `tiny_http` for HTTP handling and `mime_guess` for content types. See [CODE_ANALYSIS.md](CODE_ANALYSIS.md) for the current code analysis and issues planned for a later version.

Version 1.0.0 (2026) · Arthur Almeida (`rthi_dev`).
