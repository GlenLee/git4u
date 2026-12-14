English | [简体中文](./README.zh-CN.md)

# Git4U (Git tool built for you)

> A cross-platform desktop Git client built with Rust, Tauri 2, and Vue 3.

Git4U's goal is simple: **be easier to use than SourceTree, IDEA's built-in Git, GitHub Desktop, and other leading tools.**

"Easier to use" means four concrete things:

- **Fast**: Rust backend + system WebView, without Electron / JVM startup and idle overhead. Opening a repo, checking status, and browsing history do not start with a spinner.
- **Direct**: commit, read history, and switch branches without launching an IDE. Common actions take one or two steps.
- **Clear**: errors come with a cause chain, suggested actions, and the equivalent git command, not a raw `fatal:` line.
- **Reversible**: commits are logged; amend, undo, merge, and conflict resolution create backup refs first.

Git4U does not reimplement Git. All reads and writes go through the system git CLI; the UI explains the result. It is for people who want a GUI but expect behavior to match the command line, and for anyone tired of slow large repos, vague errors, and buttons that cannot be taken back.

The app is usable day to day, but not yet formally released. This feature list tracks the actual code. Design notes live in the local `docs/` directory and are not versioned.

## Layout

```text
rust/                  # Rust workspace (Cargo.toml / Cargo.lock / target live here)
  crates/
    g4u-model/         # Domain model + IPC contracts (serde camelCase, no IO)
    g4u-core/          # GitRead / GitWrite traits + system git CLI engine
    g4u-cred/          # Per-address credential metadata + OS Keychain + askpass injection
    g4u-ops/           # Repo session pool, version counter, write lock, use cases
    g4u-server/        # Thin Tauri command layer (commands submodule)
app/                   # Official Tauri root
  src/                 # Vue 3 + TypeScript + Naive UI (Vite)
    lib/               # i18n, AI requests, commit prefixes, graph layout, problem mapping
  src-tauri/           # Tauri 2 shell (windows, capabilities, icons)
docs/                  # Design notes (local only)
```

Dependency direction: `server → ops → core → model`. The frontend reaches the backend only through `app/src/ipc/` and contains no Git semantics.
`app/src-tauri` joins the workspace via `package.workspace = "../../rust"`; all build output goes to `rust/target`.

## Running

Prerequisites: Node 22+, pnpm 11+, Rust stable, system git ≥ 2.34, WebView2 (bundled with Windows).

```bash
pnpm --dir app install
pnpm --dir app tauri dev         # start Vite + the Tauri window
```

Visual preview only (in-memory demo data, no repositories on disk):

```bash
pnpm --dir app dev               # http://localhost:1420
```

## Verified

```bash
cargo test --manifest-path rust/Cargo.toml --workspace   # 31 passed, 1 keychain test skipped as needed
pnpm --dir app test              # 10 test files / 56 frontend tests
pnpm --dir app build             # vue-tsc + Vite production build
pnpm --dir app tauri build --debug --no-bundle
```

## What works

### Repositories and workspace

- Open / remove local repositories; the list persists in the app data directory (`repos.json`). The dashboard shows branch, uncommitted and conflict counts, repo size, commit count, latest commit, and invalid paths.
- Import from URL with `git clone` (HTTPS / SSH, matching credentials and proxy by address); the user chooses the target folder and confirms the final path; a default working directory can be set.
- The workspace groups staged / unstaged (including untracked) / conflicts, supports list and tree views, expands untracked files into individual entries, and stages or unstages at file and directory level.
- `.gitignore` templates (language / IDE / OS) can generate, append to, or overwrite the file.
- Auto-refresh can be set to 3 / 5 / 10 seconds or off (5 seconds by default); operations refresh immediately.

### Diffs and file preview

- Side-by-side / inline diff, synthesized diffs for untracked files, binary detection, line numbers, and add/delete stats.
- Images preview via data URL; SVG diffs render the before and after versions.
- Read-only file preview in Tools and Branches: 512 KB truncation, binary detection, path traversal rejection, and syntax highlighting for common languages.
- Line-level / hunk-level staging and discard are not implemented; diffs are read-only.

### Commits and history

- Commit: empty-message and nothing-staged guards, hooks toggle, Amend with a rewrite risk confirmation, draft persistence, Ctrl+Enter; the commit panel slides out from the top bar.
- Commit prefixes: built-in feat / fix / refa / doc / sty / test / chore / perf / build / release; custom types, names, and prefixes; icon or text display.
- AI commit messages: generated from the staged diff, with a custom prompt and connection test; a matching prefix is applied automatically; nothing is sent unless you click.
- History: lane-based commit graph, search by message / hash / author, commit details (multi-line body, parents, author, file stats), pushed / unpushed / merge badges and legend, copy hash and the `git show` command.
- Undo from history: undo back to an unpushed ancestor commit; preview the number of commits to undo; a backup ref is created first; changes stay in the index; pushed commits are rejected.

### Branches and tags

- Local / remote / tag listing with upstream and ahead/behind; check out local branches and create branches from HEAD; confirm before checkout when the worktree is dirty.
- Browse the file tree of a branch or tag commit and preview files read-only.
- Annotated tags show tagger, date, message, and the target commit's info and file stats.
- Manual branch merge has a backend command but no UI yet; remote-branch checkout, delete, rename, and standalone rebase are not implemented (Pull can use the rebase strategy); tags are read-only.

### Conflict handling

- Whenever the repo is in a merge / rebase / cherry-pick / revert state, open the conflict wizard from the workspace conflict group, the mid-state banner, or the problem drawer; a conflicting pull opens it automatically. Closing the wizard does not lose the state.
- Five steps: diagnose → overview → resolve file by file → safety check → finish. Per file, choose keep mine / keep theirs / keep both; binary files, delete-vs-modify, and similar cases have dedicated options; a preview is shown before writing.
- Before finishing, check for leftover conflict markers, unresolved files, and consistent line endings; merges ask for a commit message and commit, while rebase and similar flows continue; abort requires typing a confirmation word.
- Entering the wizard creates a backup ref; per-file resolutions, finish, and abort are all logged.
- Only the simple mode is available; guided block-by-block resolution and direct editing of the merge result are not open; bisect cannot be finished in the wizard.

### Sync, proxy, and credentials

- Fetch / Pull / Push; pull strategy merge / rebase / ff-only; protected branches, pre-push audit (behind remote / large files / common secret patterns), and an auto-fetch interval.
- Single remote by default; force push is not available.
- Proxy: one proxy list (http / https / socks5 / socks5h), with a global default and per-repo direct / specific proxy; injected through environment variables, never written to `.gitconfig`.
- Credentials: per-address matching (longest path wins), password / access token, OS Keychain storage, one-time askpass injection; clones match by address too.
- Credential validation runs a read-only `ls-remote` against the matching remote in the repository with a Basic auth header, so public repos still validate the token; the "needs update" mark appears only on real authentication failures.
- Settings links to credential pages for GitHub / GitLab / Gitee / Bitbucket, opened in the system browser; the matching origin is filled in when the address is empty.

### Tools

- "Tools" in the top bar opens a three-pane page: workspace file tree on the left, read-only preview in the middle, maintenance tools on the right.
- Repo checkup, large-file scan, backup refs (create a recovery branch, clean expired entries), `.gitignore` editor, ignore-rule check, line-ending check, object stats / fsck, reflog (create a recovery branch), locks and mid-state, environment report, and secret scan with clickable hits.
- Diagnostics are read-only by default; recovery branches only create a new branch and never touch commits or the worktree; destructive cleanup still shows commands only.

### Settings, errors, and logs

- A separate settings window (top bar or Ctrl+,) with Appearance & language / Accounts & credentials / Proxy / Repository defaults / Shortcuts / AI / Automation / Workspace / About; search and per-section reset, saves immediately, and syncs across both windows.
- Repository-level settings override global settings and persist to `settings.json`; UI preferences live in `localStorage["git4u.settings"]`.
- One structured error shape end to end: `G4uError { kind, human, causeChain, suggestions, cliEquivalent }`.
- The problem drawer collects the structured error, technical details, and the equivalent command; suggestions such as `repo.refresh` / `repo.pick` / `app.retry` are executable; authentication failures jump to the matching credential editor; conflict problems open the conflict wizard.
- The activity log sits before Settings in the top bar. It records user actions with the actual git command, duration, and result; automatic polling, auto-fetch, and post-operation refreshes are excluded. Search, failures-only, copy command, and clear.
- The theme comes from `styles/tokens.ts` as the single source for CSS variables and Naive UI `themeOverrides`; dark / light / system.

### Safety net

- commit / amend / undo / merge / conflict resolution write `journal.jsonl` (pre/post oid, op, backup ref); amend, undo, merge, and the conflict wizard create `refs/git4u/backup/*` first.
- A toast after commit can undo (soft reset, index preserved, backup taken before undo); history can undo back to unpushed commits.
- Backup refs have a retention period and can be viewed, turned into recovery branches, or cleaned from Tools; backup refs are excluded from history.
- Destructive actions such as reset, standalone rebase, branch delete, stash, and force push are not available; the unified Precheck is not wired yet.

## Known limits

| Area | Status | Notes |
|---|---|---|
| Git engine | System git CLI only | Reads and writes sit behind `GitRead` / `GitWrite`; gitoxide for reads and git2 for writes are left for later evaluation |
| Live refresh | Polling + post-operation refresh | 3 / 5 / 10 seconds or off, 5 seconds by default; the `notify` watcher (300 ms debounce) is not wired |
| Journal / backup refs / undo | Partial coverage | commit / amend / undo / merge / conflict are covered; reset, branch delete, stash, push and others still lack Precheck and Journal |
| Line / hunk staging | Not implemented | Needs a patch engine (`git apply --cached --unidiff-zero`) plus hunk / line operations; discard is also unavailable |
| Conflict wizard | Basic implementation | Covers merge / rebase / cherry-pick / revert conflicts; only the simple mode exists, and guided block editing, direct editing, and bisect finish are not open |
| Remote branch checkout / branch delete | Not implemented | Local checkout and branch creation only; delete, rename, and standalone rebase are not open, and manual merge has a backend command only |
| Tag CRUD | Not implemented | Tags are read-only; no create / delete / push |
| Stash | Not implemented | Stash is not wired; conflicts go through the conflict wizard |
| Fetch / Pull / Push | Basic implementation | Single remote by default; no force push; the pre-push audit covers protected branches, behind-remote, large files, and common secret patterns; proxy supported |
| AI | Basic implementation (optional) | Commit message generation for OpenAI-compatible / OpenAI Responses / Anthropic / Gemini / custom endpoints; only the staged diff is sent, and only when the user clicks; config (including the API key) stays in local `localStorage`, not the Keychain, and is not used for other scenarios |
| Proxy | Basic implementation | One proxy list plus per-repo direct / specific proxy; injected through environment variables, never written to `.gitconfig` |
| Credentials | Basic implementation | Per-address HTTPS matching + Keychain + one-time askpass injection; auth failures jump to credentials, while explicit repo binding and OAuth are not wired |
| Tools | Read-only diagnostics + safe recovery | Checkup, large files, backups, ignore, EOL, objects, fsck, reflog, locks, environment, and secret scan are wired; moving branches, deleting locks, gc, and untracked cleanup need the safety layer |
| i18n | Simplified Chinese / English | UI, error titles, and suggestions are covered; raw backend details and some data remain Chinese |
| Problem handling | Unified problem drawer | Mid-state command guidance, error suggestions, auth-failure credential jump, and the conflict-wizard entry are wired; deeper linking between conflicts and error sources is still pending |
| CI / CSP | Not wired / disabled in development | No CI, no differential tests; CSP is `null` and must be tightened before release |
| Release | Scripted | `node scripts/release.mjs x.y.z` bumps the version, builds installers, tags, pushes, and creates a GitHub Release when `gh` is installed; auto-update and code signing are not wired |

## Next

- **Safety layer**: wire the unified Precheck (dirty worktree / mid-state / protected branches), extend backup refs, Journal, and Undo to reset, branch delete, stash, and push; add CI, golden-repo differential tests, and IPC contract tests; tighten CSP and clean up processes.
- **Daily operations**: hunk / line staging, discard, fuller pre-commit checks, remote branch checkout, safe branch delete, manual merge UI, basic tags, and i18n for raw backend error details.
- **Conflicts and mid-state**: guided block editing and direct result editing in the wizard, bisect finish, and earlier routing for more conflict sources.
- **AI**: move the API key into the OS keychain or equivalent secure storage; keep it off by default, send only on explicit action, and show exactly what is sent.

## Development rules

- All writes belong in `g4u-ops`; do not assemble git commands in `g4u-server` or the frontend.
- New errors must include `kind` / `human` / `causeChain` / `suggestions` / `cliEquivalent` and surface executable suggestions in the UI.
- Frontend colors must reference semantic tokens, never raw values; replace large array state wholesale with `shallowRef`.
- AI may only send data the user explicitly triggers; API keys / tokens must never appear in logs, URLs, or command previews.
- Run Rust commands under `rust/`; run Tauri commands under `app/`.
