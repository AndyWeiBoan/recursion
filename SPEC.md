# How Recursion is put together

As of 2.1. What was planned for v1 is in this file's history.

Recursion is a group chat for one person and several coding agents. It runs on macOS and on Linux with a
desktop.

## The parts

A daemon does the work and keeps the data. The window shows it, and can be closed and opened again without
stopping an agent or a terminal.

| Program | Where | What it does |
|---|---|---|
| `recursiond` | `crates/recursiond` | The daemon: projects, chats, agents, terminals, permissions, recaps, the Wiki, statistics, and the MCP tools agents are given. One for each data folder. |
| `recursion-cpui` | `crates/recursion-cpui` | The window, drawn with CPUI (0.4.3 with our patches, `cpui-*.patch`; fetched by `scripts/vendor-cpui.sh`). The whiteboard and the terminals' screens are drawn here too. |
| `recursion-doc` | `crates/recursion-doc` | Draws the documents agents write, with Blitz. Begun with the first document. It can run scripts, but takes nothing from the net. |
| `recursion-web` | `crates/recursion-web` | On Linux, draws websites and documents Blitz can't, with the system's WebKit. The packages don't carry WebKit: the window offers to install it. On a Mac the window uses the system's own views (`src/mac.rs`). |
| `recursion-updater` | `crates/recursion-updater` | Finds and installs releases, and changes the running daemon for the new one. If that one doesn't start, the data and the old daemon are put back. |
| `recursion-agent` | `crates/recursion-agent` | The built-in agent, for models behind an OpenAI-compatible address (Ollama, LM Studio, vLLM and others), spoken to over the Agent Client Protocol. |
| `recursion-stt` | `tools/recursion-stt` | Dictation, on this computer. Its model is loaded only while someone dictates. |
| `recursion-rules` | `tools/recursion-rules` | Runs the checks of a workflow's steps, written in Starlark, with no net and no files written. |

Two more folders are not the app's window:

- `ui/src` (React) is built into the daemon, which serves it to a browser on another computer when
  `~/.recursion/listen.json` lets it be reached (`crates/recursiond/src/webui.rs`).
- `src-tauri` is the window from before 2.0. It isn't in the packages. Its icons, `Info.plist` and version
  number still are used.

## How they talk

- **Window and daemon:** JSON over a WebSocket on this computer. `~/.recursion/daemon.json` has the port and
  a token.
- **Another computer:** the window reaches its daemon through a port forwarded by SSH, in a window of its own
  (`src/remote.rs`). Its files, agents and terminals stay there.
- **Window and its helpers:** `recursion-doc` and `recursion-web` are told what to do in JSON lines on stdin,
  and answer with pictures on stdout.
- **Daemon and agents:** the CLIs the person installed and signed in to. Claude Code by
  `claude -p` with stream-json, Codex by `codex app-server`, others over the Agent Client Protocol. Each agent
  gets Recursion's tools from the daemon's own MCP server.

## How a chat works

- A project is a folder. It has chats, and each chat has its own agents.
- A message goes to the agents it names with `@`, or to all of them. Each answers once, at the same time as the
  others, and then waits for the person. An `@` in an agent's answer doesn't wake the other one: it is read in
  the next round.
- Agents see what was said, and each other's tool calls only as a line.
- A thread continues from one answer in a copy of its agent's conversation. The rest of the chat doesn't see it.
- Long or visual answers are documents, kept by the daemon and shown beside the chat. A document can send an
  answer back with `recursion.reply(data)`, or write to the chat with `recursion.sendPrompt(text)`.
- Messages put away become a recap. Decisions from recaps go to the project's Wiki. What failed and what worked
  is kept in its memory.

## Memory

A website costs much more memory than a document drawn by Blitz. So documents try Blitz first, helpers run only
while something is shown, and at most three of WebKit's pages are awake in a window (`src/web.rs`).

## Data

Everything is in `~/.recursion`, or the folder `RECURSION_HOME` names. Dev builds use folders of their own: see
`AGENTS.md`. More accounts of a CLI have a config folder each in `~/.recursion/accounts`.

## Releases

`gh workflow run release.yml` builds macOS (Apple silicon) and Linux (ARM64, x86_64) with
`scripts/pack-cpui.sh`, and publishes to the public
[recursion-releases](https://github.com/AndyWeiBoan/recursion-releases), where installed apps look for updates.
