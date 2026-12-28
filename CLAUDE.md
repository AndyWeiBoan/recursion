# Working on Recursion

## Which UI to change

- The app's window is `crates/recursion-cpui`: Rust, drawn with CPUI. Changes to what people see go here.
- `ui/src` (React) is the page the daemon serves to a browser on another computer
  (`crates/recursiond/src/webui.rs`). The app's window no longer shows it.
- `src-tauri` is the window from before 2.0. It isn't in the packages; its icons, `Info.plist` and
  version number still are used. How the parts fit together: `SPEC.md`.
- The window's words are written in Traditional Chinese in `tr!("…")`, each with its English in
  `crates/recursion-cpui/locales/en.json`: one without a translation doesn't build.

## Testing the UI: never on the Recursion in use

The human uses Recursion while you work on it. A dev window or page joined to their daemon
(`~/.recursion`) shares their windows, chats and settings: its reloads can switch their app to
another page, and what you click there changes their real data.

- See a change of the window running with `pnpm dev:cpui` only: its own daemon and data
  (`~/.recursion-dev-cpui`), a test project (`~/.recursion-dev-cpui/projects/demo`). It is built and
  opened again on every save. `--from <chat>` copies a chat with its logins: its agents are real and
  what is sent to them is paid for.
- See a change of the browser page (`ui/src`) running with `pnpm dev:isolated` only: its own daemon
  and data (`~/.recursion-dev`), a test project (`~/.recursion-dev/projects/demo`), the UI at
  http://localhost:1421 (titled `[DEV]`), joined to that daemon and no other.
- Never open a dev page with `?port=…&token=…` from `~/.recursion/daemon.json`, never start a dev
  window with `RECURSION_HOME` at `~/.recursion`, and never restart, replace or kill the human's
  daemon, unless the human asks for exactly that.
- Open only test folders in the dev Recursion: a project folder's own `.recursion/` (workflows,
  knowledge) is shared with the Recursion in use when both open it.
- Make code changes in a git worktree of your own, not in the human's checkout.

## Tests

- The window: `bash scripts/vendor-cpui.sh`, then
  `cargo test --manifest-path crates/recursion-cpui/Cargo.toml`. `pnpm test` doesn't run these.
  Pictures to compare with (`tests/snapshots`) aren't in git: record them once from code you haven't
  changed, with `CPUI_UPDATE_SNAPSHOTS=1` before the command.
- The daemon and the browser page: `pnpm test`.

## Releases

`scripts/release.sh`, only when the human asks: it starts `release.yml`, which packs the CPUI window. Don't use
`scripts/release-local.sh` or `linux-x86_64.yml`: they still pack the window from before 2.0.

(The same rules are in AGENTS.md, for the other agents.)
