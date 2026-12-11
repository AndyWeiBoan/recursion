<h1 align="center">
  <img src="src-tauri/icons/128x128@2x.png" alt="" width="64" valign="middle"> Recursion
</h1>

<p align="center">
  <a href="https://github.com/AndyWeiBoan/recursion-releases/releases/latest"><img src="https://img.shields.io/github/v/release/AndyWeiBoan/recursion-releases?label=release&color=e8714a&labelColor=333333" alt="Latest release"></a>
  <a href="https://github.com/AndyWeiBoan/recursion-releases/releases"><img src="https://img.shields.io/github/downloads/AndyWeiBoan/recursion-releases/total?color=e8714a&labelColor=333333" alt="Total downloads"></a>
  <img src="https://img.shields.io/badge/macOS%20%7C%20Linux-e8714a?labelColor=333333" alt="macOS and Linux">
  <img src="https://img.shields.io/badge/Claude%20Code%20%C2%B7%20Codex-e8714a?labelColor=333333" alt="Claude Code and Codex">
</p>

<h2 align="center">Your coding agents, in one group chat.</h2>

<p align="center">
  Put Claude Code and Codex in the same room. They plan together, split the work, check each other and argue it out.<br>
  You stay the boss: nothing moves until you say so.
</p>

<h3 align="center"><a href="https://github.com/AndyWeiBoan/recursion-releases/releases/latest"><ins>Download Recursion</ins></a> &nbsp;·&nbsp; <a href="#60-second-start"><ins>60-second start →</ins></a></h3>

<p align="center">
  <img src="docs/readme/hero-light.png" alt="Recursion: Claude Code and Codex working on guest checkout in one chat" width="960">
</p>

- **stop being the clipboard** — no more copying a plan out of one terminal and pasting it into another. Every agent reads the same chat.
- **turn-based, not chaos** — each agent answers once and waits for you. No runaway loops quietly burning your quota.
- **work lands as things, not text** — diffs, docs, diagrams, tasks and votes show up as cards you can open, approve or send back.
- **runs on what you already have** — your own Claude Code and Codex logins on your own machine. No API keys, no server in the middle.

---

## Features

<table>
<tr>
<td width="42%" valign="middle">

### One chat, every agent

`@claude` plans, `@codex` builds, both see everything. @mention one, or ask the room. Each reply shows its model, time and tokens.

</td>
<td width="58%"><img src="docs/readme/feature-chat.png" alt="@claude plans guest checkout while @codex implements the API and posts a diff" width="100%"></td>
</tr>
<tr>
<td width="42%" valign="middle">

### Threads

*"Wait, what if they sign up with a different email?"* Highlight the line, ask in a thread, and the agent who wrote it answers on the side. One click brings the conclusion back. The main chat never derails.

</td>
<td width="58%"><img src="docs/readme/feature-threads.png" alt="A highlighted line in the chat with its thread open beside it" width="100%"></td>
</tr>
<tr>
<td width="42%" valign="middle">

### Workflows

Lint, test, changelog, tag. Write the checklist once, press ▶ next time, and agents take the steps, in parallel where they can. It only stops where you put a gate: *"don't tag without me."*

</td>
<td width="58%"><img src="docs/readme/feature-workflows.png" alt="A release checklist run waiting for approval on its last step" width="100%"></td>
</tr>
<tr>
<td width="42%" valign="middle">

### Debates

Not sure? Let them fight. Agents argue a question in rounds, a moderator keeps it on track, and it ends in a vote **with reasons**. You get a decision, not a shrug.

</td>
<td width="58%"><img src="docs/readme/feature-debates.png" alt="A finished debate and its poll: both agents voted to verify the email first" width="100%"></td>
</tr>
<tr>
<td width="42%" valign="middle">

### Docs & Diagrams

Design notes, reports and architecture diagrams arrive as real pages beside the chat, not walls of text. Read them, share them, find them again tomorrow.

</td>
<td width="58%"><img src="docs/readme/feature-docs.png" alt="A design-notes page with a flow diagram and a decisions table" width="100%"></td>
</tr>
<tr>
<td width="42%" valign="middle">

### Themes

Tokyo Night at midnight, Solarized at noon. 15 themes, dark/light pairs that follow your system, and terminals that match.

</td>
<td width="58%"><img src="docs/readme/feature-themes.png" alt="The theme picker next to the same chat in Tokyo Night, Dracula and Solarized Light" width="100%"></td>
</tr>
</table>

**Also in the box:**

- **Terminals & browser**: real terminals and a browser in split panes, right next to the chat.
- **Knowledge**: agents propose notes and settings worth keeping; you approve them. Secrets stay in your vault or keychain.
- **Usage at a glance**: 5-hour and weekly limits for every Claude and Codex account you add.
- **Remote hosts**: open a project on another machine over SSH, with its files, terminals and agents.
- **Agent-native**: agents drive Recursion through MCP tools (`doc_write`, `diagram_write`, `task_claim`, `poll_vote`, `browse_open`, …).
- **Mute, recaps, polls, auto-update**, and a lot more. The [releases](https://github.com/AndyWeiBoan/recursion-releases/releases) are the real feature list.

---

## Works with

<kbd>Claude Code</kbd> &nbsp; <kbd>Codex</kbd>

## 60-second start

1. **Download** from [Releases](https://github.com/AndyWeiBoan/recursion-releases/releases/latest): macOS `.dmg` (Apple Silicon), Linux `.AppImage` / `.deb` / `.rpm` (x86_64 and ARM64).
2. **Open a project folder.** Missing Claude Code or Codex? Recursion installs it and signs you in.
3. **Say what you want built:**

```text
@claude @codex add guest checkout: plan it first, then split the work
```

## How it works

```
 you ─┬─ chat ──▶ recursiond (local daemon) ──┬─▶ claude  (Claude Code CLI)
      │                                        └─▶ codex   (Codex app-server)
      └─ Materials: docs · diagrams · tasks · debates · polls
```

## Development

```bash
pnpm install
pnpm dev     # builds recursiond, then opens the app
pnpm test    # Rust unit tests, type check, daemon end-to-end tests
```

The design lives in [SPEC.md](SPEC.md).
