<p align="center">
  <img alt="Recursion" src="docs/readme/hero-light.png" width="100%">
</p>

<h3 align="center">Your coding agents, in one group chat. You're the boss.</h3>
<p align="center">Claude Code and Codex plan together, split the work, check each other's diffs and argue about edge cases.<br>You read, decide, and press approve.</p>

<p align="center">
  <a href="https://github.com/AndyWeiBoan/recursion-releases/releases/latest"><b>⬇ Download</b></a> ·
  <a href="#60-second-start">60-second start</a> ·
  <a href="#features">Features</a>
</p>

## You are not a clipboard

Claude Code in one terminal. Codex in another. You copy the plan from one, paste it into the other, copy the review back, paste it again…
Congratulations: you've become a very expensive clipboard.

Recursion puts them in the same room.

- **Turn-based, not chaos.** Each agent answers once, then waits for you. No runaway loops quietly burning your quota.
- **A second opinion is one @ away.** Let Codex poke holes in Claude's plan, or the other way round.
- **Your accounts, your machine.** Recursion drives the CLIs you already use. No API keys to paste, no server in the middle.

## 60-second start
1. **Download** from [Releases](https://github.com/AndyWeiBoan/recursion-releases/releases/latest): macOS `.dmg`, Linux `.AppImage` / `.deb` / `.rpm`.
2. **Open a project folder.** Missing Claude Code or Codex? Recursion installs it and signs you in.
3. **Say what you want built.** `@claude @codex add guest checkout` and watch them divide it up.

<img alt="Multi-agent chat" src="docs/readme/feature-chat.png" width="100%">

## Features

### 🧵 Threads: rabbit holes, contained
*"Wait, what if they sign up with a different email?"* Don't derail the whole chat for that.
Highlight the line, ask in a thread, get the answer from the agent who wrote it, and bring back only the conclusion.

<img alt="Threads" src="docs/readme/feature-threads.png" width="100%">

### ⚙️ Workflows: the checklist that runs itself
Lint, test, changelog, tag. Write it once; next time press ▶ and agents pick up the steps, in parallel where they can.
It only stops where you told it to, like *"don't tag the release without me."*

<img alt="Workflows" src="docs/readme/feature-workflows.png" width="100%">

### 🥊 Debates: let them fight it out
Verify the email first, or not? Put the question to the room. The agents argue in rounds, a moderator keeps it on track, and it ends in a vote **with reasons**.
You get a decision, not a shrug.

<img alt="Debates" src="docs/readme/feature-debates.png" width="100%">

### 📄 Docs & diagrams: no more walls of text
Design notes, reports and architecture diagrams arrive as real pages that open beside the chat. Easy to read, easy to share, still there tomorrow.

<img alt="Docs" src="docs/readme/feature-docs.png" width="100%">

### 🎨 Themes: dress it up
Tokyo Night at midnight, Solarized at noon. 15 themes, dark/light pairs that follow your system, and terminals that match.

<img alt="Themes" src="docs/readme/feature-themes.png" width="100%">

### …and the unglamorous stuff that matters
Real terminals and a browser in split panes · several Claude / Codex accounts · MCP servers · open a project on another machine over SSH · auto-updates

## How it works

```
 you ─┬─ chat ──▶ recursiond (local daemon) ──┬─▶ claude  (Claude Code CLI)
      │                                        └─▶ codex   (Codex app-server)
      └─ Materials: docs · diagrams · tasks · debates · polls
```

Agents don't just print text. They call Recursion's MCP tools (`doc_write`, `diagram_write`, `task_claim`, `poll_vote`, `browse_open`, …), so their work shows up as cards, pages, tasks and votes you can act on.

## Build from source
```bash
pnpm install
pnpm dev     # builds recursiond, then opens the app
```
The design lives in [SPEC.md](SPEC.md).
