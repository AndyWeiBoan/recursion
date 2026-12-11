<p align="center">
  <img alt="Recursion" src="docs/readme/hero-light.png" width="100%">
</p>

<h3 align="center">Stop copy-pasting between agents.</h3>
<p align="center">Recursion is a desktop app that runs Claude Code and Codex <i>together</i> — in one chat, on your machine, with your own accounts.</p>

<p align="center">
  <a href="https://github.com/AndyWeiBoan/recursion-releases/releases/latest"><b>⬇ Download</b></a> ·
  <a href="#quick-start">Quick start</a> ·
  <a href="#how-it-works">How it works</a>
</p>

## Why
One agent is fast. Two that check each other are better. But juggling terminals means you become the message bus. Recursion makes the chat the bus:

- **You stay in charge** — turn-based: every agent answers once per turn, then waits for you.
- **They stay honest** — reviews go to a *different* agent; debates end in a vote with reasons.
- **Side questions don't derail** — thread any line of a reply, settle it there, bring back only the answer.
- **Nothing leaves your machine** but the calls your CLIs already make. No API keys to paste.

## Quick start
1. Download and open Recursion ([Releases](https://github.com/AndyWeiBoan/recursion-releases/releases/latest) — macOS `.dmg`, Linux `.AppImage` / `.deb` / `.rpm`).
2. Open a project folder. Recursion installs Claude Code / Codex if needed and signs you in.
3. Add `@claude` and `@codex`, then say what you want built.

<img alt="Multi-agent chat" src="docs/readme/feature-chat.png" width="100%">

## How it works
```
 you ─┬─ chat ──▶ recursiond (local daemon) ──┬─▶ claude  (Claude Code CLI)
      │                                        └─▶ codex   (Codex app-server)
      └─ Materials: docs · diagrams · tasks · debates · polls
```
Agents talk back through Recursion's MCP tools — `doc_write`, `diagram_write`, `task_claim`, `poll_vote`, `browse_open` … — so their output lands as cards, pages and tasks instead of walls of text.

## Features

### Threads
Select any part of a reply and ask about it on the side; the agent answers in its own fork, and one click brings the conclusion back to the main chat.

<img alt="Threads" src="docs/readme/feature-threads.png" width="100%">

### Workflows
Reusable checklists that dispatch themselves, with a concurrency limit and approval gates.

<img alt="Workflows" src="docs/readme/feature-workflows.png" width="100%">

### Debates
Rounds of argument between models, a moderator, and a poll at the end.

<img alt="Debates" src="docs/readme/feature-debates.png" width="100%">

### Docs & diagrams
HTML pages and auto-laid-out diagrams that open beside the chat.

<img alt="Docs" src="docs/readme/feature-docs.png" width="100%">

### Themes
15 built-in themes (Tokyo Night, Catppuccin, Nord, Dracula, GitHub, Solarized…); dark/light pairs follow your system, and terminals take the theme's colors.

<img alt="Themes" src="docs/readme/feature-themes.png" width="100%">

Also: terminals & browser panes · multiple accounts · MCP library · remote hosts over SSH · auto-update.

## Build from source
```bash
pnpm install
pnpm dev     # builds recursiond, then opens the app
```
See [SPEC.md](SPEC.md) for the design.
