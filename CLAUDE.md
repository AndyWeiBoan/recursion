# Working on Recursion

## Which UI to change

- The app's window is `crates/recursion-cpui`: Rust, drawn with CPUI. Changes to what people see go here.
- A browser on another computer gets the same window as WebAssembly (`scripts/build-web.sh`), from the
  daemon at `/w/` (`crates/recursiond/src/webui.rs`).
- `packaging` holds the app's icons, `Info.plist` and where updates are asked for. How the parts fit
  together: `SPEC.md`.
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
- The daemon: `pnpm test`.

## Releases

`scripts/release.sh`, only when the human asks: it starts `release.yml`, which packs the CPUI window.

(The same rules are in AGENTS.md, for the other agents.)
