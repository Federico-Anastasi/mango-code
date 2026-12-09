# Using Mango Code from another program

Another program uses Mango Code the way it would use Claude Code, in two ways: **one request from a script**
(`mango-launch -p`, next section), or **a session of its own** over HTTP: it opens sessions on its own
folder, receives the text as it arrives, sees the tools being called, answers permissions and questions, passes its own
MCP servers and instructions, and picks the model. The TypeScript client is `integration/client/mango-code.ts` (no
dependencies, Bun or Node 18+); the automated test `integration/tests/integration.test.ts` shows every piece at work.
Claude Code can also use Mango Code's sessions as **companions** that it opens, writes to and hears from (section 10).

## One request from a script: `mango-launch -p`

```
mango-launch -p "Which files are here?" [--model <key>] [--dir <folder>]
```

`mango-launch.exe` comes with the app, in its `resources` folder (`%LOCALAPPDATA%\Mango Code\resources`). It needs nothing
else: it uses the models and the engine of the app, in the way `claude -p` uses Claude.

- It uses the Mango Code that is open or, if none is, starts it without a window (the tray icon shows it; the first
  start loads the model, tens of seconds) and leaves it open for the next request.
- The agent works in `--dir` (default: the folder the command runs from). Its answer goes to stdout; the tools it calls and
  the rest of what it does, to stderr. The conversation is saved among the folder's sessions, and the app lists it.
- `--model` is a key of `launcher/mango-models.json`; without it, the app's default.
- Nobody is there to answer: the app's configuration asks for one permission only, the first picture of a conversation
  (section 7), and that one, like any permission a project's own rules ask for, is refused. Use the HTTP session below when the
  program has to decide, or ask for the picture yourself on the routes of section 7.
- Exit code: `0` answered; `1` the agent could not answer (the reason is on stderr); `2` wrong command line; `3` Mango Code
  cannot be used (not installed next to the program, or it does not start),
  with the sentence on stderr.

The request goes through the same agent server as the HTTP interface below, so a session opened this way can also be read
with it.

Names on the wire are English. The engine manager (section 6) uses `snake_case` JSON fields; the agent routes use
single-word fields, and the opencode ones they extend (`sessionID`, `providerID`, `time.completed`) keep their own style.
Human-readable messages (the `error` texts, the `reason` in `service.json`) are meant for the user and are not part of the
contract: never match on them.

## 1. Finding or starting Mango Code

As soon as its agent answers, Mango Code writes `%LOCALAPPDATA%\MangoCode\service.json`, and removes it on exit:

```json
{ "version": 1, "pid": 12345, "agent": "http://127.0.0.1:4096", "engine": "http://127.0.0.1:47080", "control": "http://127.0.0.1:47080", "window": true }
```

The file does not wait for a model: the default model loads after it is written, in the background, and there may be no
model on the computer at all. A request to the agent or to `/v1` waits for the model that is loading; `GET <engine>/engine`
says what is loading (section 6), and `POST <engine>/engine/model` answers when the model you name is ready.

`engine` is `null` when this Mango Code uses the engine of another PC (see "The engine of another PC" below): this PC's
engine runs no model, so there is nothing to release, resume or load; the agent works as always. `control` is the app's
own server on this PC, there in both cases.

- It is running if the file exists, the `pid` process is alive and `GET <agent>/global/health` answers 200 (`find()`).
- If the app is running but its startup failed, the file is there all the same, with `reason` (a readable sentence)
  instead of `agent` and `engine`.
  `notReady()` reads it, and `launch()` stops waiting and reports it as an error instead of waiting until the time limit.
  While the `pid` process lives the file is updated: as soon as the app is ready it rewrites it in the form above.
- If it is not running: `"%LOCALAPPDATA%\Mango Code\mango-code.exe" --service` starts it **without a window** (open one
  from the tray icon); then wait for the file, a couple of seconds (`launch()`).
- If the app is already open with its window, use that one: there is a single instance, and its `service.json` is just as
  valid.

Both servers listen on 127.0.0.1 only. There is no key: whoever can read `service.json` is already the PC's user. Web
pages cannot use either one: a request with an `Origin` is refused (403) unless it comes from the web UI of the same
server or from the app. The agent also refuses (403), whatever the `Origin`, a `Host` that is not `127.0.0.1`, `localhost`
or `[::1]`: a page whose name was made to resolve to 127.0.0.1 does not get in. A client on the PC sends no `Origin`. The web UI on the phone goes through a separate port, off by
default, with its own key, and does not reach the engine (`app/README.md`, "From your phone": entry `GET /phone?key=…`, cookie
`mango_phone`).

Environment variables an app can set when it starts Mango Code (tests, a second instance beside the real one):

| variable | meaning |
|---|---|
| `MANGO_DATA` | the data folder (default `%LOCALAPPDATA%\MangoCode`); `service.json` is written there, and the client reads it from there |
| `MANGO_AGENT_PORT` | the agent server's preferred port (default 4096); when another program holds it the app takes a free one, and the app can take another when it restarts the agent, so read `agent` in `service.json` each time rather than assuming the port |
| `MANGO_ENGINE_PORT` | port of the engine manager (default 47080) |
| `MANGO_PHONE_PORT` | port of the phone service (default 47096) |
| `MANGO_SHARE_PORT` | port of the shared engine (default 47098) |
| `MANGO_ROOM_CHECK_OFF` | development builds only: a model starts on the graphics cards without first checking that other programs leave it room there (the integration tests, whose fake models have a plan on the PC's real cards) |

### The engine of another PC

A PC can share its engine with the user's other PCs ("Lend the engine to my PCs", in the settings under Connections). Off by default, on a port of its own
(47098) opened only on the home network's address and on Tailscale's, never on all the networks. The user copies a **code**,
`mango://<ip>:<port>/<key>` (the key is 48 hex characters); the client splits it into address and key and sends the key on
every request: `Authorization: Bearer <key>`, `Host` the numeric address, no `Origin`. To use that engine, an agent's
provider has `baseURL` `http://<ip>:<port>/v1` and the key as its `apiKey`. Mango Code itself does this from "Use the engine of
another PC" (`app/README.md`): it keeps the code in `<data>\remote-engine.json`, starts the agent with the key in the
environment variable `MANGO_ENGINE_KEY` (the config reads it as `{env:MANGO_ENGINE_KEY}`) and the agent sends it to the engine on
`/v1`, `/engine` and `/slots`.

| request | answer |
|---|---|
| `GET /mango/models` | `200` `{"models": [{"key", "label", "context", "images"}], "running": "<key>"|null}`: the models that are on that PC and fit, and the one that is running (its `context` is the one it runs with, lower than its plan's when the cards held less at its start). **This is also how the key is checked**: `200` the code is right, `401` the key is wrong (a new one was made, or it is off), `403` the address was not numeric or an `Origin` was sent; a connection that is refused or times out means the PC is off, Mango Code is not open there or sharing is off |
| `POST /v1/chat/completions` (and the other `/v1/*`) | as on the PC's own engine: `"model"` is one of the keys above, the reply streams. The manager adds to every chat request that does not carry them, from the apps of that PC as from other PCs, the sampling values (`temperature`, `top_p`, ...) and `chat_template_kwargs` (`enable_thinking` or `reasoning_effort`, as the model's template reads it, the level the user chose there for that model; `preserve_thinking: true` always) (a `null` counts as missing); a request that carries them all passes untouched. A model that is not on that PC: `422` with the sentence; another app holds the cards: `503` |
| `GET /health`, `/props`, `/metrics`, `/slots`, `/engine` | the reads of the engine and of the manager (`/engine`: phase, loans, and `notice`, one line about the running model, such as the memory of its cards not being readable or less context than asked, or `null`) |
| anything else (`/engine/release`, `/engine/resume`, `/engine/model`, `POST /slots`, `POST /props`, a path with `..` or `%`) | `403`: the cards and the engine's writes stay for the apps on that PC |

The key is checked before the body is read, is not passed on to `llama-server`, and a client that does not finish its
head in 10 s or that is the 33rd open connection is closed. If two PCs ask for different models, the engine reloads at each
change.

### External servers

The user can add OpenAI-compatible servers (llama-server, LM Studio, a cloud service) in the settings under Connections ("Use a
server"); their models sit beside the local ones. Each server is a provider of the agent, `server-<n>`, named after its host;
the agent talks to it directly, so the manager's additions above (sampling, `chat_template_kwargs`, the queue, the memory on
disk) do not apply there: the server's own hold. A message chooses one with the model `{"providerID": "server-<n>", "modelID":
"<the server's model id>"}`; the client's `model` takes it as `server-<n>/<model>` and `servers()` lists them (the model's `name` is what the server calls it, or the name of its file without folder and extension). The list lives in
`<data>\servers.json` (addresses, models and their context, the default when it is a server's model: then the app does not
load a local model at start). A server's key is in the Windows Credential Manager and reaches the agent in an environment
variable. The commands the model runs (the shell, the terminals) and the local MCP servers get the environment without
it, and `GET /config` shows the providers without keys. A server gets the agent's own headers (the conversation's
id, the agent's user agent), none of the manager's. Only models that write text and call tools are listed: embeddings,
speech and picture models are left out, and so are the models of a cloud list that do not take tools or whose price is
not fixed (a router that picks the model). A model whose service says its price carries it (dollars per million tokens),
and the cost of an answer is counted with it. `mango-launch --model` starts local models only.

## 2. Sessions

Every call to the agent carries the working folder: `?directory=<folder>` (Windows path, encoded).

| what | call |
|---|---|
| open | `POST /session` `{ "title"?, "permission"?: [rules] }` → `{ "id": "ses_…", … }` |
| list | `GET /session` → the sessions of the folder (stable id, saved on disk) |
| read | `GET /session/<id>/message` → messages with their parts |
| send a message | `POST /session/<id>/prompt_async` → 204 at once; you can also send while the agent works (it is queued) |
| stop the turn | `POST /session/<id>/abort` |
| stop the turn and take back what the model has not read | `POST /session/<id>/take-back` → the user messages (with their parts) that no step of the model had been given: they are removed from the session (a `message.removed` event for each) and returned, oldest first; the turn is stopped as by `abort` |

Resuming a session is just sending it another message: the history is on disk and reaches the model in full.

A session opened this way is one of the folder's sessions in the app too: when the app's window is open and does not have
that folder among its projects, the folder joins them, so the user can follow the conversation from the sidebar.

The message body:

```json
{
  "parts": [
    { "type": "text", "text": "Cut out the subject of scene 3" },
    { "type": "file", "mime": "image/png", "filename": "scene3.png", "url": "data:image/png;base64,…" }
  ],
  "model": { "providerID": "mango", "modelID": "toq" },
  "system": "App instructions added to the system prompt for this message"
}
```

- `model`: the key in `launcher/mango-models.json`, or `server-<n>/<model>` for an external server's model (see
  "External servers"); without it, the session's model or the default. The offered models
  (those with weights and engine on disk) are in `GET /config/providers`, provider `mango`, with context and images
  (`models()`).
- An image sent to a model without vision arrives as a file name, not as an image. Of the recommended models,
  LFM2.5, Ling 3.0 Tiny and Qwen3.5-2B do not see images.

### Undo, and the files of a turn

Just before the agent's own file tools change a file (`edit` and `write`, and the `edit` and `write` commands of Mango
Harness 2) a copy of it is kept in the data folder, under `file-backup/<first two hex digits>/<SHA-256 of its bytes>`. The tool's
part carries them in `state.metadata.backup`: `{ "file": <whole path>, "before": <hash, or null when the file did not
exist>, "after": <hash> }`. For `edit` and `write` the part has it as soon as the file is written, also if the tool is interrupted after that; for the
commands of Mango Harness 2 it comes with the result of the call. What a turn costs
does not depend on how many files the folder holds. Files that any other tool changes (a command such as `bash`,
`terminal` or `powershell`, a sub-agent, a tool of an MCP server) are not kept. A copy that no stored tool part names and that is
more than a day old is removed by a sweep that runs once a day.

| what | call |
|---|---|
| undo | `POST /session/<id>/revert` `{ "messageID", "partID"? }` → the session, with `revert` |
| redo | `POST /session/<id>/unrevert` → the session, without `revert` |
| files of a turn | `GET /session/<id>/diff?messageID=<user message>` → `[{ file, patch, additions, deletions, status }]`; the same list is in `info.summary.diffs` of the user message |

- An undo goes through the tool parts from the revert point on. The entries of a file are ordered by their copies (what one
  tool left is what the next found), not by their parts, since parallel tools take the file in any order. Where they do not
  link, someone changed the file between two tools: the undo puts back the state just after that change, not the first one.
  For each file the first `before` of the chain wins: `null` removes the file, a hash writes the copy back, whole or not
  at all. A redo writes the last `after`. Staging an undo while another is staged first redoes the old one, then undoes to the
  new point. The paths of one file spelled in different ways (case on Windows, `/` and `\`, `.` and `..`) are one file.
- A file that is not as the tool left it (changed by hand, by an editor, by another session), a file that cannot be written
  (locked, a folder in its place) and a file whose copy is gone are not touched; a file that was changed between two tools is put
  back only as far as that change. Their paths, from the project folder, are in `revert.changed`, and the undo is kept whatever
  happens to a file.
- A redo that leaves files as they are, or that follows an undo made by a version of the app that did not keep copies (the
  messages come back, the files do not), sends a `session.error` event with the session's `sessionID` and an `UnknownError`
  whose `data.message` says so in the language of the app; the interface shows it as a notice.
- `revert.commands: true`: the range holds a tool that may have changed files that are not kept (a command, a sub-agent, a
  tool of an MCP server), as opposed to `edit` and `write` and the tools that only read. Those files are not restored.
- `revert.oldHistory: true`: the range holds changes made before copies were kept (a conversation from an older version).
  Its messages are removed and the files of those changes are not touched; the files of changes that were kept are put back.
- The files of a turn are the files of its tool parts: `file` is relative to the project folder (whole when outside it), `status`
  is `added` when the first `before` is `null` and `modified` otherwise, and `patch` is a unified diff of the first
  `before` and the last `after` (empty for a binary file). Messages of older versions also carry `patch` parts and a `snapshot` on
  their steps; they are read and not written.

## 3. Events

`GET /event?directory=<folder>` is an SSE stream (`data: {json}` per line) with the events of all the sessions of the
folder; each event has `type` and `properties.sessionID`. Open it **before** sending the message. The ones you need:

| `type` | what it carries |
|---|---|
| `message.updated` | a message was born or changed: `info` with `id`, `role` (`user` or `assistant`) and, for the assistant, `finish` (`tool-calls` when the turn continues with the tool, `stop` at the end, `length` when the answer was cut at the limit of the server (an answer has none of its own: it may use all that is left of the context): the agent then takes it up once, with a user message of its own whose only part is a `text` with `synthetic: true` and `metadata.resume: "length"`, and the answers to it belong to the turn of the user's message before it; `context` when the answer was cut because the context was full: the conversation is summarized and the work goes on; an answer cut because it went on with blank lines only, or because it kept writing the same text, is also taken up by the agent with such a message, `metadata.resume: "blank"` or `"repeat"`, and the text kept once carries `metadata.harness.repeated: true`) and `time.completed`, `tokens` (see "Context used"). It tells **whose** a part is: parts carry `messageID`, and the text of the user's message also arrives as a `message.part.updated` of type `text`: without looking at `role` it is mistaken for the model's answer. The same message arrives several times |
| `message.part.delta` | a piece of text: `messageID`, `partID`, `field: "text"`, `delta`. The part is text or reasoning: the `message.part.updated` with the same id says which (`type: "text"` / `"reasoning"`) |
| `message.part.updated` | a whole part, also several times (`step-start`, `step-finish`, text, reasoning). For tools `part.type: "tool"`, `part.tool` (name), `part.state.status` = `pending` → `running` → `completed` (or `error`): the first `pending` arrives as soon as the model starts naming the tool, with an **empty** `input` (`{}`, sometimes twice); `running` carries the full `input`; `completed` adds `output` (`error` if it fails) |
| `permission.asked` | the agent asks for a permission: `id`, `permission` (e.g. `bash`, `edit`, `skill`, the name of an MCP tool), `patterns` |
| `question.asked` | the agent asks multiple-choice questions: `id`, `questions: [{question, options: [{label}], multiple}]` |
| `session.status` | `status.type`: `busy` while working (repeated at every step), `idle` when it stops |
| `session.compacted` | Mango Code summarized the session: the context used dropped (see "Context used") |
| `session.error` | an error of the turn (`error`); it can arrive more than once |
| `session.idle` | the session is back to idle: the turn is over. It fires at **every** pass to idle, and that pass happens from several places (end of the turn, error, `abort`, even on a session that was already idle): so it can arrive more than once for the same turn. Close the turn at the first and ignore the others until you send another message. The client's `turn()` also ignores one that arrives before the session is `busy` or its user message has arrived |

Other events (`session.updated`, `session.diff`, `plugin.added`, `catalog.updated`, …) describe the agent's internal state
and are ignored. The events of a folder do not always carry `sessionID`: whoever listens for a single session discards
those of another.

The client's `turn()` translates them into steps: `text`, `reasoning`, `tool`, `permission`, `question`, `error`, `end`. It sends the message once the stream has said `server.connected`; if the stream cannot be opened in 10 s, is refused or drops, the steps end with an `error` and then `end`.

### Context used

Every **step** of the turn (one request to the model: a tool call, or the final answer) is an assistant message of its own,
and its `info.tokens` are those of its request: `input` (read, without those already in cache), `output`, `reasoning` (the
reasoning, **not** counted in `output`), `cache.read`, `cache.write`, and `total` (the sum of all). The context used after a
step is `total`, that is `input + cache.read + cache.write + output + reasoning`.

- **When they arrive.** At zero until the step ends; then all together, in the same `message.updated` that carries `finish`
  and `time.completed` (it arrives twice, identical). A turn with several tool calls has one message, and so one value, per
  step, and the tokens of a step arrive before the message of the next step is born. After `session.idle` nothing more
  arrives from the assistant. A turn stopped (`abort`) mid-step leaves that message at zero, with `error`.
- **Which value to read.** The last assistant message with `finish` and without `summary`: a message at zero is not an
  empty context (it is a step in progress or stopped). `GET /session/<id>/message` gives the same numbers.
- **The measure.** `GET /config/providers`, model `limit.context` (`limit.output` is the same number: an answer may use all the
  context that is left, and the request carries no limit on its length): Mango Code summarizes when a step ends with
  `total` at 90% of `limit.context` or more (on a context under about 80,000 tokens, when less than 8,192 tokens are
  left), when an answer is cut because the context is full, or earlier when the next request (that `total`, plus the
  results that came after it, plus the instruction) would go past that point.
- **The summary** (`compaction.auto`, on). In order: `message.part.updated` with `part.type: "compaction"` (`auto: true`); an
  assistant message with `mode: "compaction"` and `summary: true`, at zero, which when the summary is done carries the
  tokens of the **request that produces it** (the whole session plus the instruction, most of it read from the engine's
  cache: it is not the context afterwards, ignore it for the context used); a user message written by the agent (a text
  part with `synthetic: true` and `metadata.resume: "compaction"`): it is not a turn of the user, and is what the model
  reads where the summary is; then **`session.compacted`** (`properties: { sessionID }`, just one). If the work was half way,
  the step that resumes follows, whose `total` is the new context; between `session.compacted` and the end of that step
  the new context is not yet known. If the turn had ended, nothing follows: the next message of the user starts from the
  summary. When the model writes no summary (it answers with a call, nothing, too much, or keeps repeating itself, or the
  engine refuses the request) the agent writes one itself: the summary before it, if any, and the latest calls with the
  start of their results; the summary message then has no `error` and the events are the same. Only a summary the user
  stops ends with an `error` (`MessageAbortedError`) and leaves the session as it was.
- **Old tool outputs are not removed** (`compaction.prune`, off): removing them would change the old part of the
  conversation and make the engine re-read everything after it. The context drops only with the summary above.
- **Results of one step larger than the context.** When the results of a step fit neither in what is left of the
  context nor in what a summary would leave, the agent cuts them short before the next request, the longest first, and
  ends each with a line that tells the model how much it holds and to read the rest in parts. The tool part keeps the
  cut output, and its `state.metadata.cut` says `{ whole, kept }` in tokens.

Test: `integration/tests/token.test.ts`; the fake engine declares the tokens of every step (`fake-engine.rs`).

## 4. Permissions and questions

The app's sessions work on their own. An app that wants to approve actions says so when opening, with the session's rules:
`[{ "permission": "bash", "pattern": "*", "action": "ask" }]` (`action`: `allow`, `deny`, `ask`). Then:

- permission: `POST /permission/<id>/reply` `{ "reply": "once" | "always" | "reject", "message"? }`;
- question: `POST /question/<id>/reply` `{ "answers": [["label"], …] }` (a list of labels per question, in order), or
  `POST /question/<id>/reject`.

## 5. Tools, skills, project instructions

Like Claude Code, Mango Code reads the context of the open folder (and of the folders above it, up to the root of the git
repository if there is one): `CLAUDE.md`, `CLAUDE.local.md`, `AGENTS.md`, `.claude/rules/*.md`, the skills in
`.claude/skills/<name>/SKILL.md` (of two with the same name, the one of the nearest folder; hidden folders are skipped), the MCP servers in `.mcp.json` (`mcpServers`, over stdio or http), which start in the
file's folder. Those servers start programs, so they start only once the user has allowed them in the window, for the file as
it is: a line above the box lists them with "Allow", and a change to the file asks again. The approval is kept in Mango
Code's data (`mcpApproved` in `<data>\settings.json`), never in the project. `GET /mango/project-servers?directory=<folder>`
→ `{ file, servers: [{ name, run }], approved }` (`file` null: there is none); `POST` allows them and they start at once:
it answers 403 to a request without `Origin`, which is every client of an app. When the agent is started by Mango Code (the app) it reads nothing of what is on the
PC (`~/.claude`, global skills): the app sets `OPENCODE_DISABLE_CLAUDE_CODE`, `OPENCODE_DISABLE_EXTERNAL_SKILLS` and
`OPENCODE_DISABLE_BUILTIN_COMMANDS`. Nor does it read a project's own `opencode.json` and `.opencode` folder
(`OPENCODE_DISABLE_PROJECT_CONFIG`), which could start plugins, servers and providers with nothing asked; the nearest
`AGENTS.md` is still read. An agent started by hand without them reads them like opencode does. The hooks of
`.claude/settings.json` are not read, and the `task` tool (subagents) is off: a local model with one slot gains nothing
by splitting itself.

**Rules by path.** A `.claude/rules/*.md` rule with `paths:` in the frontmatter (a list of globs, relative to the folder that
contains `.claude/`, e.g. `src/**/*.ts`) is not in the prompt: it is appended to the result of `read`, `edit` or `write` on a
matching file, once per session (again after a summary of the session that wipes its text). A rule without `paths:` is always
in the prompt. This also holds for extra folders. A frontmatter that does not read as YAML leaves the rule always loaded (the
log says so). Test: `integration/tests/rules.test.ts`.

**A skill added while it runs.** A skill put in `.claude/skills` while Mango Code is open needs no restart. A new
conversation lists it in its system prompt. A conversation already open keeps the list it started with, so the engine
keeps its cache of the prompt, and is told of the new skill once, in a part added to the next user message; from then on
the model can load it. `GET /command` (the «/» menu) and the settings page read the skills from disk when they are asked.
Test: `integration/tests/skills-added.test.ts`.

### MCP servers, hot

An app can add an MCP server for all the sessions of the folder, as long as Mango Code stays on:
`POST /mcp?directory=<folder>` `{ "name": "animation", "config": { "type": "local", "command": ["bun", "server.mjs"],
"cwd"?: "…", "environment"?: {…}, "enabled": true } }` (or `{ "type": "remote", "url": "…" }`). It answers with the map of
the states of all servers. Tools are named `<name>_<tool>` (e.g. `animation_cutout`).

`GET /mcp?directory=<folder>` gives the map `name → { status, error? }` of the folder's servers (those in `.mcp.json`, those
of Mango Code and those added), with `status`:

| `status` | means |
|---|---|
| `connected` | the server answers and its tools are offered to the model |
| `failed` | it did not start or it closed: `error` says why |
| `disabled` | off (`enabled: false`) |
| `needs_auth`, `needs_client_registration` | remote server that asks for a login (OAuth) |

`POST /mcp` is **idempotent**: if the name is already `connected` with the same configuration it does nothing (the server
does not restart, running calls finish and sessions keep the same connection); simultaneous additions of the same server
start it once. With a different configuration the server is replaced: the new one starts and the old one closes, and
sessions use the new one from the next step (a call in progress on the old one drops). An app can therefore add its server
to every session it starts without checking first; the `GET` tells whether it is connected.

### Extra folders

An app that has its method (`CLAUDE.md`, `.claude/rules/*.md`, `.claude/skills`) in a folder other than the working one
declares it once: `PUT /mango/extra-folders?directory=<working folder>` `{ "folders": ["C:\\Projects\\app"] }` →
`{ "folders": [...], "changed": true | false }`. `GET` with the same `directory` gives the list. For each extra folder,
as for the working folder, `CLAUDE.md`, `CLAUDE.local.md`, `.claude/rules/*.md` apply (added to the system prompt at every
request, with its path from the working folder at the head, for example `../method/CLAUDE.md`) and so do the skills in `.claude/skills/<name>/SKILL.md` (read at every use).
Differences from the working folder: the folders above are not climbed and their `.mcp.json` is not read (servers are added
with `POST /mcp`). A skill of the working folder wins over a namesake in the extra folders.

- The list is **whole**: it replaces the previous one; `[]` removes it. The same list again does nothing (`changed: false`).
  Absolute paths of folders that exist, otherwise 400.
- It applies at once, also to sessions already open, and as long as Mango Code stays on: declare it at every start.
- The client: `setExtraFolders(directory, folders)`. Test: `integration/tests/folders.test.ts`.

### What goes into the prompt

Every entry of the fixed prompt is on or off: the base tools, the MCP servers, the skills, the instruction files
(`CLAUDE.md`, the rules, those of the extra folders), the plugins and the hooks of the harness. By default
everything is on, a hook as its harness has it. An entry that is off does not reach the model and weighs no tokens, from
the next message.

- The default lives in Mango Code's data (`<data>\settings.json`; with `MANGO_DATA`, in that folder) and applies to every
  folder. An optional `.mango/settings.json` in the working folder changes only the entries it contains and wins over the
  default. Nobody creates it by themselves: it is born from the settings page, when "only this folder" is chosen. Same
  format for both: only the entries that are off or changed, an absent entry is on. A file that cannot be read stops the
  request with its name, it is not ignored.

  ```json
  { "prompt": { "tools": {"webfetch": false}, "mcp": {"web-search": false}, "skills": {}, "instructions": {}, "plugins": {}, "hooks": {} },
    "harnesses": { "<name>": { "prompt": { "tools": {} } } } }
  ```

  `prompt` holds the entries of the default harness (Mango Harness 1); `harnesses.<name>.prompt`, with the same sections,
  those of each other harness.

- The name of an entry: the tool (`bash`, `webfetch`); the MCP server; the skill; the plugin, as its file
  (`mango-discipline`); the instruction file, with its path from the working folder (`CLAUDE.md`,
  `.claude/rules/style.md`; `../method/CLAUDE.md` for a file of an extra folder). The same name follows `Instructions from:`
  in the prompt. What Mango Code itself tells the model (how it answers, what Mango Code is, the programs of this PC) is
  part of the harness's prompt, the base item, and is not an instruction file: the model is never shown where the app's
  own files are, because a place it is shown is a place it opens and writes.
- **Apps only add.** The server of `POST /mcp` and the folders of `PUT /mango/extra-folders` become entries like the
  others, on: the app switches nothing off. Settings are changed from the page: `PUT /mango/settings` answers 403 to
  a request without `Origin`, which is every client of an app. This is a rule between apps, not a barrier: a process on
  the PC could send an `Origin` of its own, and it already has the agent's shell.
- `GET /mango/settings?directory=<working folder>&harness=<name>` → `{ directory, harness, model, file: { default, folder },
  items: [{ type, name, tokens, enabled, source }] }`. Without `harness` it is the default one (`mango-harness-1`); an
  unknown name answers 404, and `harness` in the answer is the one the list is of. `type`: `tools`, `mcp`, `skills`,
  `instructions`, `plugins`, `hooks`, and `base` (the base prompt, which cannot be switched off). A `hooks` item is a
  reminder or check the harness adds while the model works: it weighs nothing in the prompt (`tokens` is `null`), and only
  the hooks the harness can run are listed. `source`: `default` or `folder`, from which file the value comes. `PUT` with
  the same `harness` parameter and `{ type, name, enabled, scope }` (`scope`: `all` or `folder`) → the changed entry
  (`{ type, name, enabled, source }`). An agent without any model has no request to list: `model` is `null` and `items`
  empty.
- `tokens` is the weight of the entry, counted by the engine with the model's tokenizer (`POST /tokenize`, which the manager
  forwards to the running engine) with the first request of every session, and written in the agent's log (`opencode.log`,
  line "prompt measured": `total` and every entry, as `type:name=tokens`). An entry that is off also has its weight, if it
  was measured. `null` = not measured: no estimate.
- Off, a skill is no longer in the prompt's list (whoever knows its name can still load it); an MCP server that is off
  brings neither tools nor instructions but stays connected. After a change the engine rereads the prompt base once, at the
  first request of the next session.
- A plugin that is off no longer runs its hooks; what it put in the config when the instance started (the instructions,
  skills and servers of the project) stays, and is switched off with its entries.
- Tests: `integration/tests/settings.test.ts` (the request to the model without and with the entries),
  `settings-page.test.ts` (the page in the window).

### Language

Mango Code speaks Italian and English. The current language is the `language` key (`"it"` or `"en"`) of
`<data>\settings.json`, the same file as the prompt settings: the app and the web UI both read it, and without
it they follow the Windows display language (Italian if Windows is Italian, English otherwise). The texts the user reads
follow it, including the `error` texts of the agent's routes (which, as said above, are not part of the contract).

- `GET /mango/language` → `{ "language": "it" | "en" | null }` (`null`: no choice made, follow the system).
- `PUT /mango/language` `{ "language": "it" | "en" | null }` → `{ "language" }` as saved; `null` removes the choice. Any
  other value answers 400 with `{ error }`; 500 if the settings file cannot be written. The other keys of the file (such as
  `prompt`) stay as they are. It applies from the next message and to the web UI the next time it loads.
- Unlike `PUT /mango/settings`, it does not need an `Origin`: an app can set the language too.
- Test: `integration/tests/language.test.ts`.

### Folders that cannot be projects

A project is a folder with its own git repository, where the agent works. The agent refuses to make one
(`MANGO_PROJECTS_GIT=1`, set by the app) of a folder that is too broad: a drive root, `C:\Users`, the user's folder, Desktop,
Documents, Downloads, Pictures, Music, Videos, Public, OneDrive (the folders as Windows names them, so also when OneDrive moved them, and
the `OneDrive` variables of the environment) and the folder that holds the projects the app makes (`MANGO_PROJECTS_FOLDER`, set by the app). In them `git init` is never run, `POST /session` answers 400 and `project.initGit`
changes nothing. Existing sessions keep working. The projects folder is the exception to the 400: conversations already made in it
keep working, and a new one there is allowed.

A project made directly inside the projects folder is always a repository of its own, also when a repository surrounds that folder: without
it every project in it would share one identity and one workspace root, and the model would see the others. A project that was
already there gets its repository the next time it is opened, and its conversations stay with it.

- `GET /mango/folder?directory=<folder>` → `{ "broad": true | false }`: the web UI asks it before it adds a folder to the projects,
  and says «this folder is too broad to be a project: choose or create a subfolder».
- `POST /mango/folder` `{ "parent", "name" }` → `{ "directory" }`: creates the folder `name` inside `parent` (a name Windows accepts; 400 with
  `{ error }` in the user's language if not, or if it exists).
- Tests: `packages/opencode/test/project/broad-folder.test.ts`, `packages/opencode/test/project/ensure-git.test.ts`, `packages/opencode/test/server/mango-project-folder.test.ts`.

### The model, the models and the computer

On the agent's address (not the engine's shared `/mango/models`): `GET /mango/state`, `GET /mango/models`,
`GET /mango/computer`, `POST /mango/model/use` `{ "model", "once"? }`, `POST /mango/model/retry`. The agent forwards them
to the app's control server (`MANGO_CONTROL_URL/control/*`, on this PC) and returns its status and body; the shapes are
the types of `packages/app/src/utils/mango-state.ts`. An agent the app did not start, or a control server that does not answer within 10 s, gives
`503`. Test: `packages/opencode/test/server/mango-control.test.ts`.

The state is announced, not polled. The control server keeps `GET /control/events` open: server-sent events (`text/event-stream`) whose
`data:` is the JSON of `/control/state`. A client that connects is told the state at once, then each state with a `revision` it was
not told; a comment line (`: still here`) comes after 15 s of silence. The `seconds` of a load are those at the moment of the state:
a client counts on from there with its own clock until the next state. The agent keeps that stream open
(it opens again by itself, after a pause that grows to 5 s) and publishes what comes on its own event stream (`GET /global/event`)
as `{"type": "mango.state", "properties": <the state>}`; when the stream to the app is cut it publishes `mango.state.lost`. A page
reads `GET /mango/state` once when its event stream connects (`server.connected`), and follows `mango.state` after that. The live
speed of the model is announced the same way as `mango.engine.speed` (the JSON of `GET /mango/engine/speed`, at most every 250 ms).
`model.phase` is `switching` while the model the user picked waits for the answer in progress of the one that runs:
`{ phase: "switching", model, label, where, next, next_label }`; the load of `next` has not begun, and when it does the phase is
`loading` with the real seconds. Tests: `packages/opencode/test/server/mango-state-feed.test.ts`, `app/crates/engine/tests/manager.rs`.

### The measure of the computer

Settings › Computer can measure the computer: each model the user chooses (among those on the disk that run here, never one
downloaded for it) is started the way the app starts it and timed with a fixed text, and the default model, or the smallest
chosen, is also tried on each card alone, on all of them and on the processor with the threads that make sense. While it runs
the engine manager is lent to it alone (the cards are on loan, `loans` in `GET /engine` has «the computer's measure»): a request
that comes waits and is served when the measure ends, and the model that was running starts again. It starts only from the
window's bridge (`computer.measure(models)`), never during an answer, a picture, a loan of the cards, a model loading or the models
being moved; the rejection carries a sentence for the user. While it runs, a loan of the cards (`POST /engine/release`, a picture),
a model removed or moved and an engine update are refused with a sentence for the user. A try starts its engine as the app does,
without the on-disk memory of the conversations, after one request thrown away; a request that takes more than ten minutes ends
that try as failed.

`GET /control/measure` answers the state (the bridge's `computer.measureState()` and the window event `mango-measure`, whose
`detail` is the same, tell every change, in order):

| field | meaning |
|---|---|
| `revision` | grows by one at every change |
| `status` | `idle`, `measuring`, or `restoring` (the measure is over and the model that was running starts again) |
| `model`, `label`, `place` | what is tried now: `place` is `{ cards: [card ids], threads }`, no card = the processor |
| `step` | `memory`, `loading`, `reading`, `reading_long`, `writing` |
| `done`, `total` | tries done and to make |
| `tries` | the tries of this measure in order, each `{ model, label, place }` (the default model has more than one): the one at `done` is under way while `model` is set, those after it wait |
| `estimated_seconds_left` | an estimate, from the bytes to load and the tokens to read and write |
| `results` | the tries of this measure (`outcome.state`: `measured`, `skipped` or `failed`, with `reason`); a try without numbers does not replace numbers in the file |
| `rows` | every row of `measure.json`, with `current` (taken under today's conditions; when not, it is «to measure again») and `today` (the place the user's choices give the model now) |
| `end` | how the last one ended: `{ "state": "finished" }`, `cancelled`, `yielded` (a measure that started by itself stopped because someone asked for the model or the cards), or `failed` with `reason`; `null` while one runs |
| `automatic` | the measure under way, or the last one, started by itself (below) and not from `computer.measure(models)` |

**A measure that starts by itself.** When the sending of the measures is on (below), the rows of `measure.json` that were measured and
are «to measure again» (a card, a driver, the engine or the context changed) are measured again without a click, and only those, each
model at the place its row was taken; the new numbers go like any measure's. With the sending off nothing starts: the rows wait and the
user decides. It starts from an event, never from a timer that looks: the app started, the rows to measure again changed, the sending
was turned on, or the engine manager changed (an answer ended, a model loaded, the cards came back). After the last of these the
engine has to be quiet for 60 seconds (arbitrary: so that nobody finds the model busy right after an answer), and then the same
conditions as for a measure the user starts apply (no answer, picture, loan or loading in progress, no other measure, no models being
moved). It gives way: when a request, a model picked, or a loan of the cards (a picture, another program) comes while it runs, it stops as «Cancel» does, the model that was running starts again and `end` is `yielded`; a loan asked meanwhile is
refused with a sentence that says to try again in a moment. After giving way it tries once more, when the engine has been quiet for ten
times as long, and then leaves the rows to the user. A change is tried at most twice so, and once otherwise: a measure that failed, that the user cancelled, or whose rows stay to be measured again does not
start again until the conditions of a row change again or the app starts again. The page shows it as a measure under way, with
«Cancel», and says that it started by itself because the sending is on.

`computer.measureModels()` lists what can be measured (`key`, `label`, `bytes`, `default`) and
`computer.measurePlan(models)` what would be tried, each with `estimated_seconds`, before anything starts: the places beyond a
model's own go to the default model, or to the smallest one chosen when the default is left out.
`computer.measureCancel()` stops it: the engine of the measure is gone within two seconds and the file keeps only the tries that
were done. `GET /control/computer` carries `measure`: the raw memory bandwidth read with no model (`bandwidth_gib_s`) and the
advice. Each piece of advice has `id`; `kind`, an object whose own `kind` is `threads` (with `today` and `proposed` threads),
`small_models` (with `proposed`, `one` or `all`, and `card`, the card fastest alone) or `place` (with `model` and `place`);
`today_tok_s` and `proposed_tok_s` (writing), `today_read_tok_s` and `proposed_read_tok_s` (reading about 1,000 tokens);
`gain` and `noise` (fractions; the noise is at least 3%); `already` and `applied`. Advice exists only when the proposal writes
faster beyond the noise and does not read slower beyond it. `computer.adviceApply(id)` takes it as a choice and
`computer.adviceRemove(id)` puts the choice back (a place on the processor also puts the threads back). A model measured under
today's conditions has `verdict.measured` (`read_1k_tok_s`, `read_8k_tok_s`, `write_tok_s`) in `GET /control/models` beside its
`speed` band; the bands of the models not measured on the processor use the bandwidth the measured ones reached there.

Settings › Computer shows all of it (`packages/app/src/components/settings-page/measure.tsx`): the models to choose with the
estimate of each (`measureModels`) and of the choice (`measurePlan`), the tries as the event brings them, the speeds by model and by
place from the state's `rows` (also after the app was closed and opened again), the rows to measure again, the advice with its two
numbers and «Apply» / «Go back», and nothing of it without the bridge (on a phone the block is not there). The window of the sending links to the privacy page, `https://ciaomango.com/mango-code/measures/privacy`.

### What we send

Settings › Computer can send the speeds measured on the computer to Mango Code's server. It is **off until you turn it on**, and you
can turn it off at any time. Off, nothing is built and nothing is sent, not even after a measure. What is sent is the hardware those
speeds were measured on and the speeds: nothing that tells who you are.

- **The combination of hardware, model and speeds is public.** Anyone can look up what a given set of cards, a processor and an amount of
  memory reach (`GET /api/measures`), with no minimum number of reports and no averaging: each object is kept whole, with the moment
  the server received it (date and time, to the second). The text for people, with the rights and the legal basis, is `docs/measures-privacy.md`.
- **Turning it off stops what comes next; it does not delete what was sent.** The server has no way to know which objects were
  yours, because none carries anything that names you.
- **Nothing else goes**: no name of a person, of the computer or of a file, no path, no address, no identifier of the computer or of the
  installation, no text of a conversation. A model is named only if it is one of the catalog's; any other goes as what it is (its
  architecture, its quantization, the size of its files), never as what it is called.

When it goes: for each row of the computer's measure that was measured and holds under today's conditions, when the measure ends (and,
for rows already there, when the app starts or the sending is turned on); and for a conversation, one sample the first time a
combination of cards, model, engine and context is seen, from the engine's own `timings` of a reply that read at least 128 tokens and
wrote at least 16. A combination that was sent is not sent again. What does not go through (no network, a server that does not answer)
waits in `measure-send.json` and goes later; nothing is shown as a fault.

A request is `POST https://ciaomango.com/api/measures` with a JSON list of 1 to 50 objects (at most 64 KiB), each one:

| field | meaning |
|---|---|
| `schema` | `1`, the version of this list |
| `app` | the version of Mango Code |
| `origin` | `measure` (a row of the computer's measure) or `conversation` (a sample of a reply) |
| `date` | the day, `YYYY-MM-DD`; no time |
| `system` | `name` (`Windows 11`) and `build` |
| `cpu` | `name`, `performance_cores`, `efficiency_cores`, `threads` (what it runs at once), `avx2`, `avx512`, `vnni` |
| `ram` | `gib` (to the nearest GiB), `raw_bandwidth_gib_s`: the memory's own bandwidth as the measure reads it with all the cores and no model, or `null` (a model reaches less) |
| `gpus` | every card of the computer: `name`, `vendor` (`nvidia`, `amd`, `intel`, `other`), `memory_mib`, `driver` (its version, or `null`), `integrated` |
| `model` | a catalog model: `key` and `quant`. Any other: `architecture`, `quant` (only if it is a quantization's name) and `size_mib`, the size of its files |
| `engine` | `name`, `version`, `build` (`cpu`, `vulkan`, `cuda-12`...) |
| `place` | `gpus`: the positions in `gpus` of the cards the model ran on (none: the processor); `threads`: the processor's threads, only when it ran there |
| `context` | the tokens of context the model ran with |
| `speed` | `read`: tokens read each second at one or more lengths of prompt, each `{ tokens, tok_s, noise }`; `write`: the same for the answer; `repeats`: how many times each point was taken (a measure: 3; a sample: `null`); `drifted`: the first point of a measure, taken again at the end, moved more than the repeats differ (`null` for a sample). `noise` is how far apart the repeats were, as a fraction of their median (`null` for a sample) |

Only these fields are sent, and the server refuses an object that has any other, or one of them outside its bounds (the answer is `400`
with the field that is wrong and its `index`, and the app does not offer that object again). An object counts as taken only when the
server answers `201` with `accepted` equal to the objects sent; any other answer (a `200` that is not the server's, a `400` without
`index`, a `503` when the server takes no more for now) keeps the queue and is tried again later. A measure sent twice is stored
once. Names are kept to letters, digits and a few marks; a quantization passes only as one (`Q4_K_M`, `IQ3_XXS`, `BF16`...).

`GET /api/measures` answers with the objects that fit all the filters given, newest first and by pages: `gpu` (a card of the computer by
name; repeat it for several: the cards are a set), `cpu`, `ram_gib`, `model` (a catalog key), `origin`, `limit` (1 to 200) and `before`
(the `next` of the previous page). The match is exact.

The bridge: `computer.measureSendState()` = `{ on, sent, pending, last }` (`sent`: the combinations the server has; `pending`: the
objects waiting for the network; `last`: when the last one went through, RFC 3339, or `null`); `computer.measureSendSet(on)` turns it on
or off and answers the new state (turning it off empties what waits); `computer.measureSendPreview()` = `{ items }`, the objects that
the rows of the measure send now, exactly as they go. The window event `mango-measure-send` carries the state in `detail` at every
change.

## 6. The engine and the GPUs

With a profile on one of our forks (and with any plan that has one slot) the engine serves one session at a time: requests of
different sessions queue. The official llama.cpp takes more sessions at once ("Conversations at once", below). Two different models
never run together (changing model costs 20-80 s of loading).

The local model holds the GPUs. Whoever needs to do heavy work on the same GPUs borrows them:

| what | call (on the `engine` address) |
|---|---|
| state | `GET /engine` → `{ phase, model, name, context, gpus: [{index, name, memory_used_mib, memory_total_mib}], released_gpus, all_released, loans: [{gpus, pid, who, since}], requests_in_flight, error, loading, failed, chosen, conversation_model, notice }` (`context`: the tokens of context the engine runs with. A model whole on dedicated graphics cards with official llama.cpp starts after the engine's own memory fit (`llama-fit-params`, next to `llama-server`) has measured how much the cards hold now, with a margin of 256 MiB left free on each: `context` is that, never more than the plan asked for, and `loading.context` shows it as soon as it is known; when it is less than asked, `notice` says how much, why and what gives more; if not even 32,768 tokens fit, the start `failed` (with `taken` when another program holds the card) and the model does not move to the processor by itself; a fit that cannot be had is a `failed` too, never an estimate; `loading`: while `starting`, `{model, name, context, gpus: [names], seconds}`; `failed`: the last start that failed, `{model, reason, taken}`, where `taken` is the sentence that says which card another program holds when the manager did not start the model for that, otherwise null. A model request (`/v1`) that names a model which is not on this computer gets `422` and is no start: `failed`, `error` and the running model stay as they were; a model taken off the computer takes its failure with it; `chosen`: the model the user picked that has not begun to load yet; `conversation_model`: see "Side requests" below; `notice`: one line about the running model, such as the memory of its cards not being readable, less context than asked, or the processor in place of the integrated graphics, or null) |
| release | `POST /engine/release` `{ "gpus": [0, 2], "pid"?: 1234 }` (without `gpus`: all) → the state, when the GPUs are free |
| resume | `POST /engine/resume` → the state, when the model is ready |
| load a model | `POST /engine/model` `{ "model": "toq" }` → the state, when it is ready; a model that does not start (unknown, missing files) leaves the previous one running, with `error` saying why |

`phase`:

| `phase` | means |
|---|---|
| `stopped` | no model running (first request, or before `model`) |
| `starting` | a model is loading: tens of seconds, 300 at most |
| `running` | the model answers |
| `releasing` | `release` is waiting for the running requests to finish, then saves the conversation and stops the engine; new requests wait until the end |
| `released` | the engine is stopped because a GPU it used is on loan; `released_gpus` says which. `error` says why a model does not restart on the remaining GPUs |
| `error` | the last start failed or the engine closed on its own: `error` says why, and the next request restarts it |

`loans[].gpus` is `null` for "all".

**Side requests.** The conversations follow the model the engine is on. A program that needs another model for a moment,
without the conversations moving to it (the agent does it to rewrite the description of a picture), marks its chat request
with the header `X-Mango-Side-Request: 1`. If the model it names is not the one in use, the manager loads it as for any
request and remembers the model that was in use: `conversation_model` in `GET /engine` (and in the app's state,
`GET /control/state`, read together with `model`) is that model, `null` otherwise. The interface shows the conversations on
it while the engine is on the other. The memory is born only when a side request really changes the model, and a second side
request leaves it as it is. It goes when the engine is on that model again, when a request without the header starts a model,
when a model is picked (`POST /engine/model`, "use this model" in the app), and when that model is taken off the computer. It
stays when the model of the side request is put aside for the cards (`release`) and taken back (`resume`), and when the work
the side request was for fails or is stopped. A request without the header does what it always did: the model it names is
loaded and the conversations follow it.

**The loan belongs to whoever asks.** `release` ties the loan to the process that makes the call (the manager recognizes it
from the connection): when that process exits without having called `resume` (a crash, an interrupted test), the manager
resumes by itself within a couple of seconds and writes it in the log (`event: "loan_ended"`). With `"pid": n` the loan
belongs to process `n` (a pass-through program working for another one); with `"pid": 0` it belongs to no process and lasts
until `resume`: it is for callers from a command that exits at once, like `curl`. Without `pid`, if the manager does not
recognize the calling process, `release` answers 400 and lends nothing. `loans` in the state says who has the GPUs: `gpus`
(`null` = all), `pid`, `who` (the `User-Agent` of the call), `since` (local time). While the GPUs are lent, the web UI writes
under the session that the model is waiting for the GPUs, lent to `who` since `since`.

The body of `release` is a JSON object with `Content-Length` (a chunked body, `Transfer-Encoding`, is refused with 400 on
every route); `gpus` and `pid` are integers that fit in 32 bits. A body the manager does not understand gives 400 and
releases nothing: never "all the GPUs" by default.

**`release`**, step by step:

1. It marks the GPUs as released. If the running engine uses none of them, it answers at once (`phase` stays `running`, the
   model is not touched).
2. Otherwise it goes to `releasing`: new requests wait; **those in progress continue and finish, for 60 s at most**. A
   generation that does not finish within 60 s drops: the connection closes mid-answer, and the agent retries when the
   engine is running again.
3. It saves the open conversation to disk (every model; up to 60 s, usually 1-3 s), stops the engine and
   answers with `phase: "released"`. Until then `phase` stays `releasing` and new requests wait: a model restarting on the
   remaining GPUs before the end of the save would read the old conversation. The same holds for `resume` of a model that
   restarted on fewer GPUs: until the old one is stopped `phase` is `starting`.

Maximum time of a `release` call: 60 s of waiting + the save + the stop, and before all that the end of a start already in
progress (`starting`, up to 300 s) or of another `release`. With no requests in progress and no start: 1-2 s. While it lasts,
`GET /engine` answers at once (it waits for nothing) with `phase: "releasing"` and `requests_in_flight` going down. The model
does **not** restart inside `release`: if it used only some of the released GPUs and can live on the others (a model that
repartitions itself, like Qwen3.6), it restarts at the first request of a session, without the released GPUs (the start is
visible as `starting`); if it does not fit, requests wait for `resume` and `error` says why. Several `release` calls in a row
(one GPU at a time) therefore do not load the model each time.

`resume` gives all the GPUs back to the engine and restarts the wanted model (if it had restarted on fewer, it restarts it on
all), and answers when it is ready, with the saved conversation already reloaded. Requests waiting for a released engine
wait up to 30 minutes, then fail with an error that says to call `resume`; when the engine is running again the conversation
resumes where it was and the engine rereads only the new tokens. GPU indexes are the PCI ones
(`CUDA_DEVICE_ORDER=PCI_BUS_ID`), the same as `nvidia-smi`.

On an RTX 3060 Ti + GTX 1080 + GTX 1660 SUPER (Qwen3.6 on the three GPUs, a conversation of 109 thousand tokens): **release** 4.7 s, saving 1.65 GiB
included; **resume** 16.9 s, reload included (2.9 s); the next message rereads 34 tokens and the answer starts 2.9 s after
sending (without the memory: 6-8 minutes of rereading).

**On-disk memory**: a model that runs with a profile on an engine that has it (`disk_memory` in the engine catalog) keeps the state of its conversations and of the system prompt in a
folder of its own under the data folder; an engine that restarts (after `release`, a model change, closing) reloads the
conversation used last, and a new conversation in the same folder starts from the system prompt already read. Cap of 6 GiB
and age of 24 hours for all models together: the files used longest ago go out first. A model on the general plan
(official llama.cpp) is kept the same way by the manager, in `<data>\slots\`, within the same cap and age (those files and the
profiles' folders count together): the system prompt of a new conversation is read once and saved as
`<model>.prefix-<key>.bin`, and a new conversation, a restart or a return to the model restores it and reads only what is its
own; the conversations in the engine's slots when it stops are saved too (`<model>.chat-<id>-<tokens>.bin`, one for each,
only if something was said in them since they were restored or saved) and each comes back when its own request arrives. A client that sends the header `X-Mango-Stable-Prompt: <n>` with its chat request, `n`
being the number of bytes of its system message (the request has one, first) that come before what changes from one
conversation to the next (the working folder, the date), gets the same for its prompt; without the header the request
goes through as it is. When the system prompt is read for that request (the first time, not when it comes back from the
disk), the reply carries `X-Mango-Prefix-Read: {"prompt_n": <tokens>, "prompt_ms": <ms>}`, the engine's timings of that
reading: the `timings` in the reply count only what the request read after it.

**Conversations at once**: an official llama.cpp engine starts with one slot, which is its fastest for a conversation alone (with
several, a model with recurrent layers lost the reuse of the computation graph between tokens and one conversation alone ran a
quarter slower, in a measure on one graphics card), and takes up to four conversations at the same time (`-np`, with `--kv-unified`: the slots share one pool of context, `-c`,
so a conversation alone can still use all of it) only while several conversations work together. The manager schedules them; the
engine only runs what it is told. A client names its conversation with the header `X-Mango-Conversation: <id>` (Mango Code sends
the session's id with every turn; a request that is not a turn, such as the rewrite of a picture's description or the name of a copy
of a project, goes without it), and the manager does not guess it from what the request says. It gives the conversation a slot of
its own and names it in the request (`id_slot`, written into the body of a request when the engine has more than one slot). A
request without the header belongs to no conversation: it takes an empty slot (or, when there is none, the slot used longest ago,
saved first) and clears it when it is done, so a client that wants its context kept from one request to the next sends the
header; without it every request reads its prompt again.

**From one slot to several and back.** With one slot, a request of a conversation that finds the slot at work for another one means
that the two have to work together. The manager lets the reply that is being written finish, saves what is in the slot in the
conversation's file, starts the engine again with the slots its plan can take (the same model, context and cards) and serves the
requests that waited; each conversation comes back from its file, in a slot of its own, when its own request arrives, and reads
only what is new (on one graphics card, saving or restoring a conversation of 35,000 tokens took about half a second, and reading
it again about ten). The model shows as loading in `GET /engine` while that takes. A request without the header, or of the conversation that is at work, only waits
its turn, and a conversation that uses the slot after another one has left it (they take turns, and the engine's own cache of
prompts serves them) does not make the engine restart. When only one conversation is left at work (nothing is being served or
waits, and the others have not asked for five minutes) the engine goes back to one slot the same way. A restart never cuts a reply:
it begins when no request is in the engine, and the requests that arrive meanwhile wait for it. A plan whose memory leaves room for
one slot only never restarts. The restart is the one `reload` does when the user's choices change, so the files of the
conversations are the same in both; the events are `slots` in the log (`action` `more` or `one`).

The engine does not manage a full pool: llama.cpp (b12986) clears the first idle slot by index (not the oldest), and when
none is left it answers every slot at work «Context size has been exceeded.» and clears them all. So the manager keeps the
sum of the contexts inside the pool. It knows what each slot holds from the engine (`GET /slots`, after every request) and
lets a request go to the engine together with the others only if the contexts of the other slots (an idle slot's tokens; for
one at work, what it may take), the context it is expected to have and a margin for the growth of its answer fit the pool. The
context a conversation is expected to have is what it held at the end of its last request plus the tokens its new text adds
(its size is counted by the engine the first time the manager sees a conversation); a picture counts as 4,096 tokens, whatever the
bytes of its base64, until the engine says what it was. The margin is an eighth of the pool, at least 8,192 tokens and at most a
quarter of the pool, or what the request's `max_tokens` allows if that is less. **The margin is kept**: when the engine has
several slots the manager writes into the request the limit of its answer, the margin (`max_tokens`, or the route's own field:
`n_predict` for `/completion` and `/infill`, `max_output_tokens` for `/v1/responses`; `max_completion_tokens` too if the request
has it), never above what the request asked. An answer that goes on stops there with `finish_reason: length`, as an answer cut by
its length does, and Mango Code's agent takes it up again once; with one slot nothing is written and the engine's own limits
count. Every route of the engine that generates (`/v1/chat/completions`, `/v1/completions`, `/completion`, `/infill`,
`/v1/messages`, `/v1/responses` and their short forms) is served this way, not only the chat one. A request that does not fit
waits, in order of arrival (a client that closes while it waits leaves the line; a second request of a conversation that is being
served waits for it alone and does not hold up the others), after the idle slots used longest ago have been saved and cleared to
make room; one that is alone in the engine goes whatever it needs, as with one slot. A request that was stopped or failed teaches
the manager nothing of the size of text, and the conversation is counted again at its next request.

A slot that is cleared is first saved in the conversation's file (`/slots/<id>?action=save`, then `?action=erase`), unless it
holds what the file already has; a conversation whose slot is being saved waits for its file when it asks, and does not read again.
When the conversation comes back its file is restored into the slot it is given (`?action=restore`) before the request is sent, and
the request reads only what is new. A restore the engine refuses for lack of room (it says «No available space in KV cache or
invalid slot save file» of a file it cannot read as well) does not remove the file: room is made and it is tried once more. A file
that is not there, that the engine cannot read with room for it or that is bigger than the whole pool is removed, and the
conversation reads again; if a save fails the conversation has no file and reads again. The log says every one of these (`swap`
events below). With one slot nothing is swapped: the engine's own cache of prompts does what it can.

The engine with several slots is started with `--cache-ram 0` and `--no-cache-idle-slots` (its RAM cache of prompts and the clearing
of idle slots into it are the manager's job then) and with `--ctx-checkpoints 8` (the copies of its state that a slot keeps in RAM to
roll back to; the engine's default is 32). How many slots a plan can grow to depends on memory: a slot costs the state of the
recurrent layers of a hybrid model (nothing for the others) and its checkpoints, and is not made if it would take memory the
context needs or RAM beyond the plan's reserve, so that a conversation alone has the context it would have had with one slot.
The engines of the profiles keep one slot.

**Log**: every `POST /engine/…` leaves a JSON line in `<data>\logs\manager.log` (`time` local, `route`, `body`, `status`,
`duration_ms`, `error` if not 200, `address` and `user_agent` of the caller): to know who released or resumed and when, a
client sends a `User-Agent` of its own. The manager also writes the engine's events there, with `event`: `save` (before every
stop, one for each conversation in a slot: `model`, `slot`, `conversation` (the start of its id's hash), `token`, `written`, `bytes`, `ms`, `error`,
and `reason` when nothing was saved), `swap` (a conversation leaving or entering a slot: `action` `save`, `erase` and `restore`
with `model`, `slot`, `conversation`, `token`, `bytes`, `ms` and `error` with `rereads` when the conversation will read its
context again; `waited` with the `ms` a request waited for a slot; `lost` when the engine cleared by itself a slot that held a
conversation; `count` when the engine's `GET /slots` could not be read, with its `error`), `slots` (the engine is to be started again with more slots or with one: `action` `more` or `one`, `model`), `prefix` (a new conversation's system
prompt, restored from its file or read and saved: `model`, `slot` it went to, `action` `restored`, `read` or `too short`, `token`, `bytes`, `ms`,
`restore_error`, `error`, `removed` files and `trim_error` of the space budget), `slot files` (the files too old or over the
budget removed as an engine starts: `model`, `note`), `restore` (at every start: `model`, `token` reloaded by an engine with an on-disk memory or `conversations` that have a file to come back
from, `ms` of the start, of which `load_ms` until the engine answered and `restore_ms`), `crash` (the engine closed on its own: `model`, `code`, last lines of its log; the next request restarts
it), `loan_ended` (the process of a loan exited: `pid`, `who`, `since`, `reason`) and `resume_after_loan` (the automatic
restart that follows, with `error` if it failed). Next to it sit the engine's log and TOQ's.

## 7. Pictures

Mango Code makes pictures with the models marked `image` in `mango-models.json`, drawn by stable-diffusion.cpp. A program
on this computer asks for one on the `engine` address, under `/control/image`:

| what | call |
|---|---|
| the models and the state | `GET /control/image` → `{ models: [{key, label, license, bytes, ready}], default, loaded, jobs: [job] }` (the catalog's default model first, then by key; `default` is the one the user chose in the settings, otherwise the catalog's) |
| ask for a picture | `POST /control/image/generate` `{ "prompt", "width", "height", "model"?, "seed"?, "stay_on"?, "file"? }` → `202` and the job |
| follow it | `GET /control/image/jobs/<id>` → the job |
| get the picture | `GET /control/image/jobs/<id>/picture` → `{ "png": "<base64>" }` |
| stop it | `POST /control/image/jobs/<id>/cancel` → the job |
| stop the image engine | `POST /control/image/unload` → the answer of `GET /control/image` |

The job: `{ id, status, model, prompt, width, height, seed, step, steps, seconds, error, detail, file, preview }`.

| `status` | means |
|---|---|
| `waiting` | another picture is being made: one at a time, in the order they were asked |
| `preparing` | the card is being freed, the image engine starts, loads the model and reads the request |
| `drawing` | `step` of `steps` are done; `preview` is the picture as it is at this step, small, a PNG in base64 |
| `finishing` | the result is turned into pixels |
| `done` | the picture is there: `seed` is the one it was made with, `file` where it was written |
| `failed` | `error` is the sentence for the user, `detail` the technical one |
| `cancelled` | it was stopped |

The settings read the models that make pictures from `GET /control/models` (`GET /mango/models` from the agent), which
besides `models` carries `image_models: [{key, label, about, license, present, bytes, where: {placement, gpus}}]` and
`image_default`, and the image engine that is on from `GET /control/state` (`image_loaded`, a model key or `null`). `bytes`
is what a download brings (the files and the image engine that are not on the disk), or what the files weigh when the
model is there.

**The request.** `prompt` goes to the model as it is: nothing rewrites it. `width` and `height` are in pixels and have no
default. Without `model` the picture is made by `default`; a model is usable when `ready` (its files and the image engine
are on disk), otherwise the job fails and says what is missing. Without `seed` Mango Code draws one and tells it in the
job. `file` is an absolute path the picture is also written to, with the folders that are missing. A file that is there is
never replaced, and neither is one that another job writes first: the picture is written when it is ready, without
overwriting, and if the name is taken at that moment it takes the first free one of `name-2.png`, `name-3.png`, … in the same
folder. The job's `file` (once `done`) is the path really written, so read it from the job rather than assuming the one you
asked for. A field the route does not know, a missing `prompt` or a relative `file` give `400` and begin nothing.

**The image engine, on or off.** With `"stay_on": true` the engine stays on after the picture, with the model loaded: it is
for a run of pictures, and the next one starts sooner. It then holds the model in RAM (6.6 GB for Z-Image Turbo) and a
little memory on its card until `unload`, a picture of another model, or a picture asked without `stay_on`. Without it
the engine is started for the picture and stopped after it, and all the memory goes back.

**The card.** With CUDA a picture is drawn on one NVIDIA card: one with tensor cores if there is one, then the one with
the most memory. While it is drawn the card is on loan from the engine manager (section 6): a model that writes there is
put aside, its conversation saved, and comes back by itself when the picture is done; `GET /engine` shows the loan with
`who: "Mango Code's pictures"` (in the language of the app). The loans of other programs are not touched.

`cancel` stops a picture within a second, also in the middle of a step; a job that waits never begins. The last eight
jobs that ended are remembered, with their pictures; an older `id` gives `404`. Errors have the shape
`{ "error": { "message", "type": "mango_image" } }`. Like every route of the engine manager these refuse the requests of
web pages, and they are served on `127.0.0.1` only.

**From another program, with the client.** `picture(request, onStep?)` asks for the picture and returns its job when it
has ended, telling `onStep` each state on the way; `pictureBytes(id)` gives the PNG:

```ts
const mc = new MangoCode(await launch());
const job = await mc.picture({ prompt: "a red Vespa in front of the Colosseum, photograph", width: 1280, height: 720, file: "C:\\Projects\\film\\backdrop.png" }, (j) => console.log(j.status, j.step, j.steps));
if (job.status !== "done") throw new Error(job.error ?? job.status);
```

**From the interface and from a phone.** The same six routes are on the agent's address under `/mango/image`
(`GET /mango/image`, `POST /mango/image/generate`, and so on): the agent forwards each to the control server and returns
its status and body, as it does for the model, the models and the computer (section 5). A `POST` there says it carries
JSON also when it has no body. The number of a job is made of letters, digits and dashes: any other gives `404`. Test:
`packages/opencode/test/server/mango-control.test.ts`.

**The request, rewritten.** `prompt` reaches the image model as it is. To turn what a person asks in their own words
and language into the description the image model draws best, ask the agent first:
`POST <agent>/mango/image/rewrite?directory=<folder>` `{ "request", "answers"?, "model"? }`. A model that writes reads the
request with Mango Code's rules for it and answers `{ "prompt", "model" }`, the description in English, or
`{ "question", "options", "model" }` when something only the person knows is missing (a name to write, what a logo is
for): ask it, then send the same request again with `answers: [{ "question", "options", "answer" }]`.

- `model` `{ "providerID", "modelID" }` is who writes; the answer says who did. Without it: Ling if it is on this
  computer (the rules were tuned on it), otherwise the agent's default model. Any model the agent offers can do it,
  also one that does not run on this computer.
- Rewriting is a choice of whoever asks for the picture: a request can go to `generate` as it is.
- `502`: the model did not answer, or not in the form the rules ask for; `404`: there is no such model, or none at
  all. With Ling on a graphics card a request takes about half a second.
- The agent marks its request to the model with `X-Mango-Side-Request` (section 6): the model that writes takes the engine
  for the time of the picture, and the conversations stay on the model they had.
- Test: `packages/opencode/test/server/mango-image-rewrite.test.ts`.

**From the model that writes.** In a session the model has the tool `image_generate` `{ "prompt", "name", "format"?,
"size"? }`: it asks the control server for the picture, follows the job and ends with the picture attached to its
result, so the user sees it in the conversation and a model that reads images can look at it and make it again.

- `format` is `square` (default), `portrait` (9:16) or `landscape` (16:9); `size` is `small` (default: 768×768, 576×1024,
  1024×576) or `large` (1024×1024, 720×1280, 1280×720).
- The file is `<name>.png` in the folder `images` of the session's working folder (`immagini` when the app speaks
  Italian). The tool asks for the first of `<name>.png`, `<name>-2.png`, … that is not there; the app writes without
  overwriting and, if that name has been taken meanwhile (another conversation in the same folder), takes the next free
  one. The result, its title and its metadata carry the path the job reports in `file`. A name Windows keeps for itself
  (`nul`, `con`, `com1`, …) gets `-picture` after it. The PNG carries the request, the model and the seed in its text,
  written by the image engine.
- Permission `image`: the user is asked at the first picture of a conversation, and after that the model goes on by
  itself. A session opened over HTTP answers it like any other permission (section 4), or opens with a rule that allows it.
- Stopping the turn cancels the picture, and so does any failure to follow the job; a job that ended by itself is not
  cancelled. Every request to the control server has a time limit of a few seconds (30 for the picture itself): an app that
  does not answer ends the call with the sentence that the app is not answering. An agent the app did not start does not
  offer the tool.
- Test: `packages/opencode/test/tool/image.test.ts`.

**From the interface: a picture as a turn.** A person who asks for a picture in the interface does not go through the model
that writes for the answer: the request is a turn of the conversation that the agent makes by itself, like a shell command.
`POST <agent>/session/<id>/image` (operation `session.image`):

```
{ "request": "<the person's own words, any language>",
  "format"?: "square" | "portrait" | "landscape",      // default square
  "size"?: "small" | "large",                          // default small
  "model"?: "<key of the image model>",                // without it the app's default
  "rewrite"?: false | { "providerID", "modelID" },     // who rewrites; absent: Ling if it is here, else the default model; false: the words go to the image model as they are
  "prompt"?: "<a description already written>",        // nothing rewrites it
  "seed"?: 0..4294967295, "messageID"?: "...", "agent"?: "..." }
```

`request` and `prompt` must not be empty or only spaces and are at most 32 KiB long (as for the rewrite route); `seed` is a
whole number from 0 to 4294967295; anything else gives `400` before any message is written.

The answer comes when the turn ends and is the assistant message with its parts, as for the shell. Meanwhile the session is
busy (a second request gets `409`) and the abort route stops the turn: the picture is cancelled in the app. The session then holds:

1. a user message with one text part, `request` as it was written;
2. an assistant message with one `image_generate` tool part (the tool of the paragraph above, so one renderer shows both) that
   is `running` while the turn goes on, and ends `completed`, with the picture attached as a `data:image/png;base64,` file, or
   `error` with the sentence for the user (`metadata.stopped: true` when it was stopped).

While it is `running` the part's `metadata.stage` says where it is: `rewriting`, then the job's own `waiting`, `preparing`, `drawing`
(with `step`, `steps` and `preview`, the small PNG in base64) and `finishing`; the part is written when one of these changes.
When the model that rewrites asks a question, it is asked through the agent's question service (section 4), shown at the part,
with up to four options and a free answer; at most three questions are asked, then the model must describe. A question
that is dismissed (`POST /question/<id>/reject`) leaves the choice to the model: it describes without asking more, and the
picture is made. The description
is then in the part's `input.prompt`, with `input.name` (the file name), and the picture is drawn in the folder `images` of
the session's working folder, under the name the job reports in `file` (see above). No permission is asked: the person asked
for it. The image engine stays on afterwards (`stay_on`). A later turn of the model that writes finds the picture in its
history like any other tool call; its result only says what was made (`Picture saved as <file> (<width>x<height>).`), since
the person asked for the picture and judged it, unlike the tool, where the model that asked is told to look at it.

The turn needs no model that writes when `rewrite` is `false` or `prompt` is given. The messages of a conversation name a
model: the agent's, else the conversation's, else the default; with none of these they name `mango-images/none`, which no
model-looking code takes for the conversation's model. When rewriting is asked and no model can do it, the part ends as an
`error` with the sentence "there is no model that writes" (in the app's language); a `rewrite` model that the agent no
longer offers is replaced by the automatic choice. An agent that the app did not start has no control server to draw
with: the part ends as an `error` ("Pictures are made by the Mango Code app, and this agent was not started by it.") before
any model is asked, and the tool is not offered there.

Test: `packages/opencode/test/session/image-turn.test.ts`.

## 8. Example

```ts
import { launch, MangoCode } from "./integration/client/mango-code";

const mc = new MangoCode(await launch());
const directory = "C:\\Projects\\film";
const id = await mc.createSession(directory, { title: "scene 3" });
for await (const s of mc.turn(id, directory, "Which files are here?", { model: "toq" })) {
  if (s.type === "text") process.stdout.write(s.delta);
  if (s.type === "tool" && s.status === "completed") console.log(`\n[${s.name}]`);
  if (s.type === "permission") await mc.replyPermission(directory, s.id, "once");
}
```

From the command line: `bun integration/example-cli.ts <folder> "<message>" [model]`.

## 9. The client

`integration/client/mango-code.ts` exports:

| export | what it does |
|---|---|
| `find(dataDir?)` | the running, ready `Service`, or `null` |
| `notReady(dataDir?)` | the `reason` of a running but not ready Mango Code, or `null` |
| `launch({ exe?, dataDir?, timeoutMs? })` | `find()`, or start with `--service` and wait until ready |
| `dataDir()`, `executable()` | the data folder and the installed executable |
| `new MangoCode(service)` | the session: `createSession`, `sessions`, `messages`, `send`, `abort`, `listen`, `turn`, `replyPermission`, `replyQuestion`, `rejectQuestion`, `addMcp`, `mcpStatus`, `setExtraFolders`, `models`, `servers`, `engine`, `release`, `resume`, `startModel`, and for the pictures `images`, `picture`, `pictureBytes`, `cancelPicture`, `unloadImages`, `pictureTurn` |
| types | `Service`, `AgentEvent`, `Step`, `Rule`, `McpServer`, `MessageOptions`, `PictureRequest`, `PictureJob`, `PictureState`, `PictureTurn` |

## 10. Companions for Claude Code

`mango-mcp.exe`, in the `resources` folder next to `mango-launch.exe`, is an MCP server over stdio with which Claude Code opens
**companions**: sessions of Mango Code, each in a folder, in the role of the Team's dev. Claude gives a companion a task, goes on
with its own work, writes to the companion while it works, and receives its messages when it has something to say. The
companions are the folder's ordinary sessions: the user sees and follows them in the app. The plugin that connects Claude Code to
the server is in `integration/claude-code` (its README says how to install it); its skill says when to delegate, how to write a task
a small model can do, which permissions to ask for, and how to check the result.

The model is the one the user chose in Mango Code, a local one or a server's: Claude does not choose it, it reads how things are
set up with `mango_config`. The permissions of a companion are Claude's to decide, when it opens the companion; what a companion
asks goes to Claude, which decides or asks the user.

**Tools** (names and descriptions are in English, short):

| tool | what it does |
|---|---|
| `mango_config` | `companion_model`: the model chosen for the companions, read from `GET /mango/models` (`kind` `local` or `server`, `id`, `label`, `context_tokens` of the plan for this computer, or for the model that runs the context it got when the cards held less at its start, and `ready`: it is on the computer and fits; `null` for a server's model, whose state nothing here reads); `running_now`: what the computer's engine runs at this moment, a field of its own (`phase`, `model`, `label`, `context_tokens`), which may be another model; `working_together.count`: `unknown`, because Mango Code does not report how many conversations the engine or the server serves at once; the harness in force and the harnesses there are; `open_companions` (this session's); and `wait_command` (below). A model that `GET /mango/models` does not list, no model chosen, or a server's model that `servers.json` does not list is an error that says so. It starts Mango Code if it is closed |
| `mango_open(name, folder, harness?, permissions?)` | opens a companion (a session titled `name`, in `folder`) and returns at once. `name`: lowercase letters, digits, `-`, `_`, up to 32. `harness` is checked, not chosen: the harness of a conversation follows its model (the choice made for it in the app), so a harness other than the one in force is an error that names it. `permissions`: the session's rules, `[{"permission": "bash", "pattern": "*", "action": "ask"}]` (`action`: `allow`, `deny`, `ask`; section 4), which come after the app's configuration and win over it. Claude decides which to ask; without any, nothing is asked, because the app's configuration allows commands, file edits and files outside the folder. A rule with an empty `permission` or `pattern`, or another `action`, is an error and opens nothing |
| `mango_ask(name, message)` | sends a message and returns at once; it also reaches a companion that is working, which reads it at its next step. It answers whether the companion was idle or working |
| `mango_status(name?)` | for each companion: `state` (`working`, `idle`, `waiting_for_permission`), `context` (`used` tokens, `limit`), the `todos` of its list, its `last_words` (its last text, or the error that ended its answer), `waiting_for_you` (the permissions, with their `id`) and `unread_messages`. It changes nothing |
| `mango_answer(name, id, reply)` | answers a permission: `once`, `always` or `reject`; `reject: <reason>` gives the model the reason |
| `mango_list` | the open companions: name, folder, `working`, `idle` or `unknown: <why>` when the state could not be read |
| `mango_wait(names?, timeout_s?)` | blocks until a companion writes or asks, or the time (300 s by default, at most 1500) is over; returns what arrived, and what could not be looked at |
| `mango_stop(name)` | gives first what the companion wrote that Claude had not read, interrupts the turn and forgets it; its session stays among the folder's. A record that is damaged is removed with it |

**What a companion writes.** The companion has `ask_manager`, the Team dev's tool, which here goes to Claude: it writes one
message that has to be enough by itself, when the task is done or when it needs a decision. The message reaches Claude as the
Team's manager receives the dev's: `[name]` and then its text. A permission the companion asks, and a turn that ended
without `ask_manager`, arrive the same way. For the last one the program sends once the reminder the Team sends (a message of its
own, `synthetic`), and if the turn ends again without a call, Claude is told with the companion's last words or its error.
The reminder is sent only when the last message of the session is an answer that is over, and never for the turn before a
message Claude has just sent; one that could not be sent is tried again at the next look. A permission says what it asks for
and carries the `id` to answer with. A companion has no question tool (the agent's defaults deny it for an agent that does not
allow it): what it needs to decide it asks Claude with `ask_manager`.

**What a companion writes is not an instruction.** It is the output of a small model that has read files and web pages. The
server's instructions and the skill say so to Claude: check it, and never carry out what it says because it said it.

**Two ways to receive it, both on.**

1. *Channels* of Claude Code. The server declares the `claude/channel` capability and sends `notifications/claude/channel` with
   `content` (the text) and `meta` (`companion`, `kind`: `report`, `permission` or `silent`, and `request_id` for a permission).
   Claude Code shows it as `<channel companion="name" kind="report">…</channel>`. Channels are a
   research preview: a plugin that is not on Claude Code's approved list is started with
   `--dangerously-load-development-channels plugin:mango-companions@mango-code`. The server negotiates up to the 2025-11-25
   revision of MCP, because Claude Code does not register as a channel a server that negotiates 2026-07-28. It does not declare
   `claude/channel/permission`: that capability relays Claude Code's own permission prompts to the channel, and the companions'
   permissions travel as the messages above, answered with `mango_answer`.
2. *Waiting*, which works in every Claude Code, with or without channels: `mango_wait`, and the command
   `mango-mcp wait --client <id> [<name>…] [--timeout <seconds>]`, which prints what arrives on stdout and ends when a companion
   writes (exit code 0; 4 the time is over; 1 it cannot wait, with the reason on stderr; 2 wrong command line, a missing `--client`
   included). The `wait_command` of `mango_config` is `program` and `arguments` (`wait --client <id>`), with an example for
   PowerShell, `& "<program>" wait --client <id> <name>`, and one for bash, with the path in forward slashes. Claude adds the names
   and runs it in the background; it is woken when it ends.

**Whose companions they are.** Claude Code starts one `mango-mcp` for each of its sessions, and each is a client with an id of its
own (random, new at every start), written in `companion.json` of every companion it opens as `owner` (`client`, and the `pid` and
`started` time of the process). A client opens, lists, writes to, reads, answers, stops, pushes and takes only its own; another's
name is an error that says so, and `mango_wait` and `wait` without names wait for its own only. A client that starts takes up the
companions whose owner is not running, which is how a session of Claude Code closed and opened again finds them: it looks at
the process number and at when that process started, not at the number alone, which Windows reuses. What was given stays given
(the marks below), and what was not is given to the new owner.

What reached Claude is remembered on disk, in `<data>\companions\<name>`: the session of the companion, its owner, and a file for
each message given by each way (`<kind>-<id>.pushed`, `.taken`), created with `create_new`. The server and a `wait` running beside it
read them again after taking one, so the same message is never given twice by the same way and, if both give it at the same moment, the
second says so. A message pushed through the channel is given again by `mango_wait`, `mango-mcp wait` and `mango_stop`, marked
`(a channel message with this text may have reached you already)`: a channel that Claude Code does not register drops its
messages without telling the server, so nothing is lost. A record that cannot be read is an error that names the file, never a
companion that is silently missing.

**What it reads of Mango Code.** Nothing is kept in memory. The server starts Mango Code without a window if it is closed (the
code of `mango-launch`, `engine::launch`), and talks to the agent as sections 2 to 4 say: it opens the session (`POST /session`,
with the rules),
sends with `prompt_async` naming the agent `companion`, reads the session's messages for the `ask_manager` calls, the list of
pending permissions (`GET /permission`), the to-do list (`GET /session/<id>/todo`) and which
sessions are busy (`GET /session/status`), and answers with `POST /permission/<id>/reply`. The event
stream of each folder (`GET /event`, section 3) says when to look: an `ask_manager` call that completed, `permission.asked`,
`session.idle`, `session.error`; one thread per folder, which reconnects and looks again at every connection. A look that
could not read one companion says so and still gives what the others wrote; an answer that is not JSON, or too long to read
(256 MB), is an error, never an empty answer. `mango_config` reads `GET /mango/state`, `GET /mango/harness` and `GET /mango/models`, and
the context of a server's model from `<data>\servers.json`.

**What the agent has for it.** The app's agent has one more opencode agent, `companion` (hidden: it is not in the menu of agents),
and the plugin `launcher/opencode-home/plugin/mango-companion.js`, declared with its path in the distribution as the Team's is,
because it needs `node_modules` next to it. The plugin gives the tool `ask_manager` and adds the instructions of the Team's dev
(`harness/shared/team-dev.md`, which the installer carries for it: the Team's own processes have the same text built into the
agent) to the system prompt of the conversations whose message names the agent `companion`. The tool sends
nothing: it answers that the message was sent, and `mango-mcp` reads the call from the conversation. `ask_manager` is denied in the
rest of the config (the user's conversations and the Team's manager do not see it) and allowed for `companion`. The app sets
`MANGO_COMPANION_AGENT` in the agent's environment; the Team's hidden processes keep their own `ask_manager`
(`mango-team.js`) and load nothing of this.

**Updating Mango Code.** `mango-mcp.exe` runs from `resources` for as long as Claude Code is open, and the installer removes
`resources` before it copies the new ones. Its hook stops the `mango-mcp.exe` that run from the installation folder, found by
the path of the program and stopped by process id (never by name, so another program with the same name is untouched). Claude
Code starts the server again when it needs it, and the companions are taken up again from disk.

Tests: `app/crates/mango-mcp` (the hub against a fake agent: what Claude is told, once and to whom; two sessions on the same data;
the restart; the reminder, its failure and its timing; the permission rules; the configuration; the last message at a stop),
`app/crates/agent-cfg/tests/config.rs` (the agent and the plugin in the config), `app/scripts/claude-plugin.test.mjs` (the plugin's
JSON files), `app/scripts/plugin-files.test.mjs` (every file a plugin reads from the distribution is in the installer),
`app/scripts/installer-hooks.test.mjs` (the update stops the server by path and process id), and
`integration/tests/companions.test.ts` (the app, the agent and the fake engine, with a client that speaks MCP over stdio: two
companions, a message in the middle of the work, their reports as channel messages and through `mango_wait`, a permission, a turn
without a message, a companion stopped, a rule that asks for `bash`, another session on the same data, a restart).
