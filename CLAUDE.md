# Working on Recursion

## Testing the UI: never on the Recursion in use

The human uses Recursion while you work on it. A dev page joined to their daemon (`~/.recursion`)
shares their windows, chats and settings: its reloads can switch their app to another page, and
what you click there changes their real data.

- See a change running with `pnpm dev:isolated` only: its own daemon and data (`~/.recursion-dev`),
  a test project (`~/.recursion-dev/projects/demo`), the UI at http://localhost:1421 (titled
  `[DEV]`), joined to that daemon and no other.
- Never open a dev page with `?port=…&token=…` from `~/.recursion/daemon.json`, and never restart,
  replace or kill the human's daemon, unless the human asks for exactly that.
- Open only test folders in the dev Recursion: a project folder's own `.recursion/` (workflows,
  knowledge) is shared with the Recursion in use when both open it.
- Make code changes in a git worktree of your own, not in the human's checkout.

(The same rules are in AGENTS.md, for the other agents.)
