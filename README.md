# Recursion

**A native desktop group chat for Claude Code and Codex, with a whiteboard and a project Wiki.**

[Download for macOS or Linux](https://github.com/AndyWeiBoan/recursion-releases/releases/latest) · [Quick start](#quick-start) · [Project Wiki](#project-wiki) · [Spells](#spells) · [Development](#development)

![Claude Code and Codex review the same guest checkout question in Recursion](docs/readme/hero.png)

Ask the room a question, or mention one agent by name. In ordinary chat, each addressed agent answers once and waits. Agents replying at the same time see each other’s answers on the next turn. You choose when to continue.

The examples below follow one sample project. A shopper loses their connection during checkout. Can they retry without paying twice?

## Quick start

1. [Install Recursion](https://github.com/AndyWeiBoan/recursion-releases/releases/latest). Choose the Apple Silicon DMG for macOS or an AppImage, DEB or RPM for Linux on x86_64 or ARM64.
2. Open a project folder and start a chat. Add Claude Code, Codex or both, then sign in with the accounts you want to use.
3. Ask a question about the code. Use the aliases shown in your chat.

```text
@claude @codex Where could a payment retry create a second order?
Read the checkout code and compare the risks. Leave the files unchanged.
```

## Project Wiki

**Find the decision behind a change.** Chat recaps feed a shared project Wiki. Browse decisions by chapter, search with terms and their aliases, or follow a message number back to the discussion. A new checkout chat can pick up a decision made in a separate review.

![Project Wiki with four checkout decisions, their source messages and the originating review chat](docs/readme/wiki.png)

### Lessons and mistakes

A decision records what the team chose. A lesson records what failed and which fix worked. In this example, disabling the Pay button missed refreshes. Reusing a payment key covered both paths.

![A saved lesson with the failed attempt, working fix and source message](docs/readme/memory.png)

Open **Dashboard → Mistakes** to inspect recorded failures and feedback by category, date, model or agent. Check whether the same kind of problem recurred after a lesson. Run **Tidy memory** to regroup similar mistakes when you choose.

![Example dashboard showing mistake categories and daily counts](docs/readme/dashboard.png)

## Spells

**Save instructions you use often.** Pick a spell from the menu in the composer. Edit the instructions in **Settings → Spells**, or create your own. Spells are shared across chats. Image and video output depends on the tools available to the agent.

![Spells settings with draw, Doc, Image, Video, Swarm and Review](docs/readme/spells.png)

### A whiteboard in every chat

Open the board beside the Skill button. Sketch a flow, drag connected shapes, label arrows or draw freehand. Use the paper plane to ask an agent to look at the current board while your text stays in the composer. Export a PNG to attach a fixed copy.

Pick the **draw** spell, then say what to draw:

```text
@claude Draw Cart → Payment. Branch to Receipt if paid
and Retry if the card is declined.
```

![Editable whiteboard with a payment flow, labeled branches and drawing tools](docs/readme/board.png)

Keep the chat and board open while the agent draws. New objects are appended to the existing board. You can move them or undo the addition.

### Interactive documents

Pick the **Doc** spell, then ask:

```text
Write a release checklist with a rollback plan and a sign-off form.
```

Open the document beside the conversation. A form can send your selection back to the agent. Reopen the result from **Materials**.

![A Doc spell produces a release checklist card in chat](docs/readme/docs.png)

## Review together

### Threads and quotes

Select a sentence to ask its author a follow-up in a thread. The rest of the chat isn’t interrupted. Quote the original line in the main chat for a second opinion.

![A side thread about a pending payment](docs/readme/thread.png)

### Polls

Ask agents to vote on a specific choice. Read each reason before you make the call.

![Two agents explain why account creation should come after payment](docs/readme/poll.png)

## Your workspace

Switch themes, follow the system appearance or keep terminals dark. Check usage, and how agents work together, in **Dashboard**.

- **Split the window** to keep a terminal, a browser or another chat beside the conversation.
- **See what an agent changed.** A turn that touched files ends with a card. Open it to compare each file before and after.
- **Follow the work in Tasks.** One page shows what every agent is on, what is done and what waits for your approval.
- **Speak instead of typing.** Dictation runs on your computer, without sending audio anywhere.
- **Work on another computer.** Add it under **Settings → Remote hosts** and open its projects over SSH.

![The same checkout conversation using Claude Dark](docs/readme/dark.png)

*Images were made with Recursion 1.2.44, before the native window of 2.0, so details look different now. Conversations, settings and statistics are samples. The dashboard numbers illustrate the interface and do not benchmark models.*

## Development

The window is written in Rust and drawn with [CPUI](https://github.com/DEEIX-AI/cpui). A local Rust daemon connects the chat to Claude Code and the Codex app server, and keeps running when the window is closed. The agents use their configured providers.

With Rust, Node.js and pnpm installed, run these commands from the repository root.

```bash
pnpm install
pnpm dev:cpui
```

This opens a window with a daemon and data of its own in `~/.recursion-dev-cpui`, apart from the Recursion you use. It is built and opened again on every save. Use the demo project there so project files stay separate from your regular workspace.

Run the window’s tests with:

```bash
bash scripts/vendor-cpui.sh
cargo test --manifest-path crates/recursion-cpui/Cargo.toml
```

Run `pnpm test` for the daemon and the page it serves to browsers. See [SPEC.md](SPEC.md) for how the parts fit together.
