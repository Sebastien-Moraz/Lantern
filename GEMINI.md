# Lantern

Jellyfin player: Rust/GPUI on the desktop (`src/`), Kotlin/Compose on Android TV
(`android/`). See `README.md` for building and testing.

In T3 Code, follow the `t3-orchestration` skill to choose who does a task.

## Finding code

- When `graphify-out/graph.json` exists, run `graphify query "<question>"` before
  the first search or source-file read, and put this rule in every brief. Use
  `graphify path "<A>" "<B>"` for relationships and `graphify explain "<concept>"`
  for one concept. Read raw files only for the lines already located.
- After modifying code, run `graphify update .`.
- `graphify-out/` is not in git: a separate worktree or another machine may not
  have it. Search normally there.

## The TV

- It is the user's own TV. Install or test on it only when the user asks.
- Never press OK blindly: take a screenshot first. On a film or episode page the
  focused button starts playback, and that changes the user's resume point.
- Do not sign out of the installed app, nor of the `.debug` one.
- Build the APK on the user's PC. It is signed with that machine's key, so the TV
  refuses an APK built elsewhere.

## Safety

- `~/.local/state/lantern/` holds access tokens: never print, copy or commit them.
- No token, local address or e-mail in a commit.
- Commit messages are in English: a short title, then what changed and why.

## Builds & worktrees

- In a separate worktree, share the main checkout's Rust `target/` directory by
  setting `CARGO_TARGET_DIR="$(cd "$(git rev-parse --git-common-dir)/.." && pwd)/target"`
  for `cargo` commands (and include this in every Rust worktree brief).
- As soon as a temporary `t3/*` worktree branch is integrated into `master` (or
  discarded), remove its worktree (`git worktree remove --force <path>`) and
  delete the branch (`git branch -D <branch>`).
