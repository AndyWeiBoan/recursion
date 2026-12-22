# Recursion

**A group chat for Claude Code and Codex, with a whiteboard and a project Wiki.**

[Download for macOS or Linux](https://github.com/AndyWeiBoan/recursion-releases/releases/latest) · [Quick start](#quick-start) · [Swarm](#swarm) · [Project Wiki](#project-wiki) · [Spells](#spells) · [Development](#development)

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

## Swarm

**Give one agent the lead.** Use `/Swarm` with exactly one mention when the work can be split. The lead plans the steps, assigns workers, reviews their results and can revise the plan. Independent tasks can run in parallel. Open the plan card to inspect a task or see what needs your input.

```text
/Swarm @claude Make guest checkout safe to retry. Test a declined card
and a lost response separately, then review the patch.
```

![Swarm plan with two tasks complete, two under way and a completed receipt plan](docs/readme/swarm.png)

The lead role lasts for the plan. Choose worker models and permissions in Settings.

## Project Wiki

**Find the decision behind a change.** Chat recaps feed a shared project Wiki. Browse decisions by chapter, search with terms and their aliases, or follow a message number back to the discussion. A new checkout chat can pick up a decision made in a separate review.

![Project Wiki with four checkout decisions, their source messages and the originating review chat](docs/readme/wiki.png)

### Lessons and mistakes

A decision records what the team chose. A lesson records what failed and which fix worked. In this example, disabling the Pay button missed refreshes. Reusing a payment key covered both paths.

![A saved lesson with the failed attempt, working fix and source message](docs/readme/memory.png)

Open **Dashboard → Mistakes** to inspect recorded failures and feedback by category, date, model or agent. Check whether the same kind of problem recurred after a lesson. Run **Tidy memory** to regroup similar mistakes when you choose.

![Example dashboard showing mistake categories and daily counts](docs/readme/dashboard.png)

## Spells

**Save instructions you use often.** Type `/` in the composer or pick a spell from the menu. Edit the instructions in **Settings → Spells**, or create your own. Spells are shared across chats. Image and video output depends on the tools available to the agent.

![Spells settings with draw, Doc, Image, Video, Swarm and Review](docs/readme/spells.png)

### A whiteboard in every chat

Open the board beside the Skill button. Sketch a flow, drag connected shapes, label arrows or draw freehand. Use the paper plane to ask an agent to look at the current board while your text stays in the composer. Export a PNG to attach a fixed copy.

```text
/draw @claude Draw Cart → Payment. Branch to Receipt if paid
and Retry if the card is declined.
```

![Editable whiteboard with a payment flow, labeled branches and drawing tools](docs/readme/board.png)

Keep the chat and board open while the agent draws. New objects are appended to the existing board. You can move them or undo the addition.

### Interactive documents

```text
/Doc Write a release checklist with a rollback plan and a sign-off form.
```

Open the document beside the conversation. A form can send your selection back to the agent. Reopen the result from **Materials**.

![A Doc spell produces a release checklist card in chat](docs/readme/docs.png)

## Review together

### Threads and quotes

Select a sentence to ask its author a follow-up in a thread. Bring the conclusion back to the main chat, or quote the original line for a second opinion.

![A side thread about a pending payment with Bring back to chat](docs/readme/thread.png)

### Polls

Ask agents to vote on a specific choice. Read each reason before you make the call.

![Two agents explain why account creation should come after payment](docs/readme/poll.png)

## Your workspace

Switch themes, follow the system appearance or keep terminals dark. Open a terminal, browser or diff alongside the conversation. Check usage and project activity in **Dashboard**.

![The same checkout conversation using Claude Dark](docs/readme/dark.png)

*Images use Recursion 1.2.44 interface components with sample conversations, settings and statistics. The dashboard numbers illustrate the interface and do not benchmark models.*

## Development

The desktop app uses Tauri and React. A local Rust daemon connects the chat to Claude Code and the Codex app server. The agents use their configured providers.

With Rust, Node.js and pnpm installed, run these commands from the repository root.

```bash
pnpm install
pnpm dev:isolated
```

Open [localhost:1421](http://localhost:1421) and check for `[DEV]` in the title. The isolated daemon uses `~/.recursion-dev`. Use the demo project there so project files stay separate from your regular workspace.

Run `pnpm typecheck` for TypeScript and `pnpm test` for the test suite. See [SPEC.md](SPEC.md) for design details.
