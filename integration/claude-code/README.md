# Mango Code companions for Claude Code

A plugin for Claude Code. It lets Claude open **companions**: sessions of Mango Code, each in a folder, working on a task
with the model the user chose in Mango Code (a small model on this computer, or a server's). Claude writes to them while they
work, and hears from them when they have something to say.

Mango Code must be installed (Windows). The plugin starts it without a window when it is closed.

## Install

In Claude Code, from a clone of this repository:

```
/plugin marketplace add <path to this folder>
/plugin install mango-companions@mango-code
```

Restart Claude Code, or run `/reload-plugins`. The tools appear as `mango_config`, `mango_open`, `mango_ask`, `mango_status`,
`mango_answer`, `mango_list`, `mango_wait` and `mango_stop`, and the skill `mango-companions:delegate` says when to use them.

## What a companion says to Claude

Two ways, both on:

- **Channels.** A companion's message arrives in the session by itself. Channels are a research preview of Claude Code: a channel
  that is not on its approved list is started with a development flag, which asks for a confirmation:

  ```
  claude --dangerously-load-development-channels plugin:mango-companions@mango-code
  ```

- **`mango_wait`**, which blocks until a companion writes, and `mango-mcp.exe wait --client <id> <name>`, which Claude runs in the
  background (the `wait_command` of `mango_config` gives the program, its arguments with the `<id>`, and an example for PowerShell
  and one for bash) and which ends when a companion writes. They work in every Claude Code, with or without channels.

What a companion writes is the output of a small model: Claude checks it and does not carry it out as an instruction.

## What companions may do

By default a companion does what its work needs without asking: it runs commands, edits files and reaches files outside its
folder. Claude decides what it must ask first, when it opens the companion, with `permissions`, for example
`[{"permission": "bash", "pattern": "*", "action": "ask"}]` (`action`: `allow`, `deny`, `ask`). What is asked arrives like a
message and waits for `mango_answer`.

## Several sessions, and updates

Each session of Claude Code has its own server, and its companions are its own: another session on the same computer does not see
them, write to them or take their messages. A session closed and opened again finds the companions of the one that was closed.
Updating Mango Code stops the server (the installer needs the folder it runs from); Claude Code starts it again when it is
needed, and the companions are as they were.

## Try it

Ask Claude:

- "Use mango_config and tell me which model the companions use."
- "Open a companion called `page` in `C:\Projects\site` and have it write a `hello.html` that shows a heading and a button. Ask it
  to check the file with a command and to tell you the result, then wait for it."
- "While `page` works, tell it the button must be blue. Then show me its to-do list."

The companions are sessions of Mango Code: the user sees them in the app, among the folder's conversations.

## Files

- `.claude-plugin/marketplace.json`: the marketplace of this folder.
- `mango-companions/.claude-plugin/plugin.json`, `mango-companions/.mcp.json`: the plugin and its server, `mango-mcp.exe` in the
  `resources` folder of Mango Code.
- `mango-companions/skills/delegate/SKILL.md`: how to delegate and how to check.

The server and its tools are described in `docs/INTEGRATION.md`, "Companions for Claude Code".
