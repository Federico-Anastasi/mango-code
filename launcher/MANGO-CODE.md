# launcher: what the app installs as resources

A real coding agent, opencode, running against a **local model** on your own hardware, or against a server you add. This folder is the tree
the desktop app installs as its `resources` (and reads live from the repo when it is built there): the model and engine
catalogs, the profiles, the agent's template, plugins and instructions, the MCP servers and the skills. The app is in
`app/README.md`; using Mango Code from another program is in `docs/INTEGRATION.md`.

```
opencode  --provider mango, /v1 OpenAI-compatible-->  llama-server (official, prism, prism2, toq or fusion)
                                                      model from mango-models.json
opencode  --provider server-<n>, /v1 ---------------> a server the user added (Settings › Connections)
```

The engine and agent binaries and the GGUF files are not in git: the repo has the code that gets them (the fork tags in
`mango-engines.json`, the Hugging Face repos in `mango-models.json`). `mango-paths.json` (ignored by git, optional) moves
engines, models and agent on a development PC (`app/README.md`, "Where it takes the files from"). The agent is built with
`app/scripts/build-agent.ps1`; an engine fork from source, for whoever works on the forks, with
`app/scripts/build-engines.ps1 prism|prism2|toq`.

## The agent (opencode)

opencode v1.19.5 with Mango Code's changes, built from the sources in `packages/` into one binary,
`<opencode>\web\mango-code.exe` (by default `launcher/opencode`; what it brings and how it is built is in `app/README.md`,
"The agent"). The app starts it as `serve`, with the config it generates (below). No subagents (`task` is off): the same
model would serve them in series, and it only makes it derail.

### Isolation

The app starts the agent as on a PC where nothing has ever been: `OPENCODE_CONFIG_DIR` is the agent's whole home
(config, plugins, agents, commands) and the `XDG_*` variables put its conversations, cache and state under
`<data>\agent`. The user's own opencode (`~\.config\opencode`) stays untouched and sees neither our skills nor our plugins;
Claude Code's skills and `CLAUDE.md` of the user's home and the external skills are not read (`OPENCODE_DISABLE_CLAUDE_CODE`,
`_EXTERNAL_SKILLS`), nor opencode's own commands. It talks to no server but the local engine (and the web, when the agent
searches): `OPENCODE_DISABLE_MODELS_FETCH` and `_SHARE`. The list is in `agent-cfg`.

`OPENCODE_DISABLE_PROJECT_CONFIG` is set: the project's own `opencode.json` and `.opencode` folder are not read, because
they could start plugins, MCP servers and other providers with nothing asked. The project's context (`AGENTS.md`,
`CLAUDE.md`, `.claude/`, `.mcp.json`) comes through `opencode-home/plugin/mango-project.js`.

### The config is generated, not written

`opencode.json` **is generated** from `opencode-home/opencode.template.json` at every start (the `agent-cfg` crate), with
the numbers of the model that is running at that moment (the context changes with it). The template is edited by hand, and
its `_` keys are notes for whoever edits it, each one a constraint (the generated file drops them). The generated file has
absolute paths, i.e. machine state: it lives in `<data>`, never in the repo. The OpenRouter key is not in it: the config says
`{env:MANGO_OPENROUTER_KEY}` and the app puts the key from the Credential Manager in the agent's environment, only for the Team.

### The discipline plugin, and why it injects at the end

`opencode-home/plugin/mango-discipline.js` is loaded once inside opencode, with its state in memory. It re-injects the
discipline reminder and adds the web instructions of the request's model to the system prompt. The reminder belongs to
Mango Harness 1 (the hooks `discipline-messages` and `discipline-calls`, with their texts, in `harness/mango-harness-1/`):
Mango Harness 2 has hooks of its own and no discipline reminder.

With Mango Harness 2 the model's message is the person's words as the harness writes them, followed by what their
attachments say (a document's text, where a file is). An attached picture is not put in the message: a line names the file
and the model opens it with `read`, which is how such a model is trained to see; the chat shows the picture all the same.

**The reminder is appended AT THE END** — last part of the user message, or the tail of a tool's output. **Never in
the system prompt.** The system prompt is the prefix llama.cpp keeps in cache: touching it would mean re-prefilling
the whole context at every injection. Where prefill is the bottleneck, that is the difference between a free reminder and
one that costs tens of seconds of GPU.

### What opencode brings

- **The engine's cache comes first.** `compaction.prune` is off: it replaced old tool outputs once they passed ~40k
  tokens, which changed the old part of the conversation and made the engine re-read everything after it. For the
  same reason the manager sends `chat_template_kwargs.preserve_thinking: true` with every chat request, so the chat templates
  keep the reasoning of past turns (a template that does not read it ignores it; only the Qwen3.5 template, which does
  not have it, is replaced by `chat-templates/qwen3.5-mango.jinja`).
- **Few tools in the prefill**: the tool definitions are paid for at every turn. Capturing the real request, they weighed
  twice the system prompt; the `performance` and `emulation` tools of `chrome-devtools`, which are useless here, are cut
  at the source.
- **Native skills**: `skill` is a tool of the product. It reads the `SKILL.md` files of the project and of the extra folders, and the skills built into the agent with their harness.
- **Permissions declared one by one**: full autonomy is there, but you see what you are granting and removing a
  permission is one line.

## The Team

A cloud **manager**, a local **dev** and up to 4 cloud **agents**, as peer, independent opencode sessions that talk
through the tools of `opencode-home/plugin/mango-team.js` (`ask_dev`, `ask_manager`, `launch_agent`, `ask_agent`,
`close_agent`). Whoever sends an instruction does not wait: the other side's summary arrives later, as a separate message.
The roles' instructions are `harness/shared/team-manager.md` (added by the plugin to the manager's conversations),
`team-dev.md` and `team-agent.md` (built into the agent, which puts the one of the process's role, `MANGO_TEAM_ROLE`, in the
`{{role}}` line of the prompt); how the app runs it (the manager is the
agent `team` of the app's server, dev and agents are hidden `opencode serve` processes, the ports, the keys) is in
`app/README.md`, "The Team". The agents are on OpenRouter, not on the local GPUs: the cloud entries are in `mango-models.json`
(`cloud` block), and an agent costs real tokens at every turn.

## Ports

| Port | Process | Note |
|---|---|---|
| 47080 | the app's engine manager (and under it llama-server) | the active model |
| 47096 | the phone service: the web interface | off by default |
| 47097 | the phone service: the pages of the browser panel | open only while 47096 is |
| 47098 | the engine lent to the user's other PCs | off by default |
| 4096 | the agent's server: the web interface | the preferred port: a free one when it is taken, and the port can change when the app restarts the agent (`service.json` has the current one) |
| 4097 | the dictation service | |
| 4090, 4092-4095 | the Team: the dev (4090) and the cloud agents | |

## The browser

`mango-chrome-mcp.mjs` chooses the browser the agent attaches to (the choice is written to `mcp-chrome.log`,
"browser: ..."; a port that shows Mango Code's own window is never used):

1. the app's **preview panel**: every page the agent opens goes there, sites of the internet included;
2. otherwise a browser of its own, started now, with an empty profile (no logins).

**Your Chrome** is the exception, and the agent has to ask for it: `new_page` with `userChrome: true`, for a page that
needs your sign-ins. It works if you turned on "Also in my Chrome" in the app and Chrome's remote debugging is active; if not,
the call is refused with a sentence that says what to do, and the page is not opened anywhere else. In your Chrome the
page is always a new tab, and `navigate_page` with an address works only on the tabs the agent opened itself in this
session: it never sends one of your own tabs to an address. The choice is made again at every `new_page`. If the
connection to your Chrome fails (Chrome closed, its "Allow remote debugging?" denied or left unanswered) or you turn
"Also in my Chrome" off, the agent drops it and goes back to the panel.

A file path given to a browser tool with no folder before it (`filePath`: `mail\last-run.json`) is taken from the project
folder; one that leaves the project is refused.

Your Chrome shows "Allow remote debugging?" at every connection: it does so on purpose on the default profile, and since
Chrome 136 no program can turn that debugging on for you. When the agent finishes a site it opens it in the panel, by the
page's file (the app serves its folder) or with the project's own dev server; in your own browser only if you ask.

## The models (`mango-models.json`)

The model catalog, read by the app: GGUF path, repo and files with sha256, maximum context, memory they need and, in the
entries that start with `_`, the reason for each. Adding a model = adding an entry and its place in `order`, the order in
which local models are listed everywhere, followed by the user's models (`user-models.json` in the data dir, same format,
added to the catalog; see `profiles/README.md`) and the cloud ones. `default` is the model that starts when none is chosen;
the speed of each on the development PC is in the root `README.md`.

How a model runs on a given PC (engine, arguments, measured context, the reason for each argument) is in its profile
(`profiles/3060ti-1080-1660s/<model>.json` for an RTX 3060 Ti + GTX 1080 + GTX 1660 SUPER, `measurements.note`); on
another PC the general plan applies (official llama.cpp, arguments from the hardware: `app/README.md`). When every weight
goes to dedicated cards (a profile, or the general plan on the cards) the engine reads the model instead of mapping it,
with its own option (`no_mmap` in `mango-engines.json`): mapped, the file would stay in the RAM, as large as the model,
after the copy to the cards. On the processor and on integrated graphics the weights live in the RAM and stay mapped. A model with a
profile on `prism` or `toq` keeps the conversations' **disk memory** (`--cache-disk`, `disk_memory` in `mango-engines.json`): the system prompt and the
conversations of the last 24 hours stay ready after an engine shutdown (loaned GPUs, model switch, closing). With the
general plan, or a profile on the official llama.cpp or on `prism2`, the manager keeps the files itself, in `slots\`: the system prompt of a new conversation is read once and
saved (`<model>.prefix-<key>.bin`) and every new conversation, restart or return to the model starts from it; the
conversations in the engine's slots are saved at the shutdown (`<model>.chat-<id>-<tokens>.bin`, one each) and each comes back
when its own request arrives. Same limits as the
profiles' memory: 6 GiB for everything and 24 hours; taking a model off removes its files. The agent says where its system
prompt ends (`X-Mango-Stable-Prompt`), so the working folder and the date, which come last, are not part of what is kept; the
tools, which the model's template puts after the system text, are read again by a conversation of another folder or day. The general plan's engine starts with one slot, the fastest for a conversation alone, and takes up to four conversations at the same time, each in a slot of its own that the manager gives it and names in the request (the agent sends the session's id with every turn: `X-Mango-Conversation`), only while several conversations work together: it is started again with the slots when a second one has to work with the first, and with one when only one is left at work, never in the middle of a reply. A conversation that waits for a tool does not make another read its context again. The manager keeps the contexts of the slots inside the pool the slots share, and a conversation that has to leave its slot for another is saved on disk and restored when it comes back, not read again (`docs/INTEGRATION.md`, «Conversations at once»).

Models without images get their own web instructions: `mango-discipline.js` adds `harness/shared/web-text.md` (pages are read
with `take_snapshot`) instead of `web-images.md`, depending on the request's model: whether it sees images is
in its configuration (`modalities`), which the agent reads again without restarting.

### The engines (forks `mango-prism`, `mango-toq` and `mango-fusion`)

A profile declares its engine, with no fallback to another (without a profile the official llama.cpp applies, or the engine
the model's catalog entry asks for with `requires_engine`). `prism`
([mango-prism](https://github.com/Federico-Anastasi/mango-prism), PrismML's llama.cpp) and `toq`
([mango-toq](https://github.com/Federico-Anastasi/mango-toq), ik_llama.cpp) come from our forks at the tag of
`mango-engines.json`, as zips built by the fork's GitHub Actions. What the forks change (TU116 without the `mma` kernels,
CUDA graphs below Ampere, the clock keeper, the MTP draft's buffer, the trellis weights of toq, the disk memory) and what
was measured with it: `optimize/knowledge/3060ti-1080-1660s.md`; what `prism2` adds, in its `_note` of `mango-engines.json`,
and its measures, in the notes of the `qwen4` and `inkling` profiles.

`fusion` ([mango-fusion](https://github.com/Federico-Anastasi/mango-fusion), llama.cpp b12110 with one change) is the engine of Mango Fusion: it reads Ling 3.0
in the Flash-VL format with the image positions in the order the model was trained with, which the official engine
rotates otherwise. Its options are the official engine's, so it needs no profile: the model's catalog entry asks for it
(`requires_engine`) and the general plan runs it, with every choice of where it runs.

`prism` has two CUDA 12 builds. The GTX 16 family declares the compute capability of the RTX 20 (7.5) without having
their tensor cores, and llama.cpp picks its kernels by that capability: `cuda-12-gtx16` is built without the tensor-core
kernels there, and reads the prompt about twice as fast on those cards. The choice holds for every card of that
capability, so a `cuda-12` profile runs on `cuda-12-gtx16` only where the PC's Turing cards are all without tensor cores
(`Hardware::turing_without_tensor_cores`) and the profile's engine has that build; the profile does not say it.

`prism2` is the same fork on a newer llama.cpp (b12986, which knows the Qwen4 architecture that `prism` does not), with the
same patches, two open upstream pull requests for Qwen4, and looped models (Inkling 2 Mini) split across the cards by
physical layer; its zips are made by the same workflow, from the tag `prism2-<version>`, with the same four builds. It has
no disk memory of the conversations: the manager keeps them
(`slots\`), as with the official llama.cpp. The official llama.cpp's `cuda-13` build asks for a CUDA 13.5 driver: a PC with
an older one runs the `cuda-12` build.

### The context

A model's own `ctx` is the maximum it supports (the GGUF header): the general plan takes it and goes lower only if
memory is not enough, or if the user chose a smaller context (from 32K tokens up to the maximum, in any number of
tokens). The global `ctx` in the JSON is only the maximum of a model that does not say its own. A profile has the
context measured on its hardware. The agent's config uses the **effective** ctx of the loaded model.

## Gotchas and useful truths

- **Most catalog models reason by default** (the pill beside the model chooses): it makes the model better at programming, at the price of time on short messages.
- **KV cache:** the context lives ONLY in the KV caches. A new turn goes through the model only for the new tokens; the
  past is read from the cache (prefix reuse, safe, doesn't mix). With a profile on `prism` or `toq`, disk memory (`--cache-disk`) keeps the
  conversations even after an engine restart; with the general plan the manager keeps the system prompt and the one that
  was open (`slots\`).

## Extensions (MCP + skills + plugins)

- **Web search MCP** (`mcp` block of `opencode.template.json`): `mango-websearch-mcp.js`, **home-made**. Zero cloud/key/Docker:
  **direct scrapers** + Mozilla's **Readability** + markdown. Four tools: `search` (DDG lite + Bing + Startpage in
  parallel, merge/dedup, confirmed-by-several-engines first; a broken engine = carry on with the others) · `read_url`
  (page → clean markdown, images as compact links `[img: alt](url)`, Googlebot retry on 403s, reddit→old.reddit) ·
  `research` (search + top-N already-extracted pages in ONE call, skips the anti-bot ones — fewer round trips for a slow
  model) · `search_images` (DDG Images via vqd token: direct URLs). Engines chosen by **probing**: Brave 429, Ecosia 403,
  Mojeek empty. If an engine changes markup, its parser is fixed (~15 lines each).
- **Skills** in `harness/mango-harness-1/skills/`, one file each (a `desc:` line, an empty line, the text), built into the agent: they have no file on the PC, so the prompt and the skill tool show the model no place for them. **Capabilities** (word/excel/powerpoint/pdf, which use the `documents_*` tools of the
  `mango-documents` server: no Python or LibreOffice; frontend-design) + **discipline** (verify-before-done, debugging,
  test-first). Chosen for the **absence of subagents** (disabled), for a PC without Python or Node, and for the local
  models' real flaws. Every skill's description is in the prompt at every turn: a skill earns its place or it goes.
- **Browser MCP** (`mango-chrome-mcp.mjs`): a wrapper around Google's chrome-devtools-mcp that chooses which browser to
  attach to (see The browser) and cuts the `performance` and `emulation` categories at the source. It is launched with
  `node` on a fixed path and not with `npx`: on Windows the `.cmd` shim opens a `cmd.exe` that inherits the console. Its
  stdout is written from a thread of its own (`mango-mcp-stdout.cjs`) and a guard (`mango-mcp-watchdog.cjs`) ends the
  process if the main loop freezes: on Windows a pipe that nobody reads blocks a process in the middle of a write, under
  Node and under the agent's runtime alike (`integration/tests/browser-mcp.test.ts`).
- **`mango-web-diet`**, the context diet while browsing. `wait_for` **always** appends the page's accessibility tree
  (~33,000 characters on a busy page, ~8k tokens) and nobody asks for it: there it is cut on output. `click`, `fill`,
  `press_key` have `includeSnapshot` (default **false**): if the tree is there, the model asked for it. The flag is
  turned off **on input** and the model is **told** so in the reply: that is the difference between optimizing and lying.
- **Discipline plugin** (`mango-discipline.js`): re-injects a SHORT reminder (verify / root-cause / test / no-half-done-work /
  search-after-2-fails / web for recent facts) at the 1st, 4th, 7th... user message and every 12 actions. The text stays in
  the conversation until compaction: it is kept short for that reason. **Deterministic** (not opt-in like a skill) → it
  fights the "drift" of rules in long context. It also points to the right skills.

## Files

| file | what |
|---|---|
| `opencode-home/` | the agent's home: config template, plugins |
| `opencode-home/opencode.template.json` | opencode's config **with the why of every entry**. The real file is generated |
| `opencode-home/plugin/mango-discipline.js` | the discipline reminder of Mango Harness 1 (injected at the end) and the web instructions of the request's model |
| `opencode-home/plugin/mango-web-diet.js` | removes repeated page trees from the context (not the requested ones) |
| `opencode-home/plugin/mango-project.js` | the project context as in Claude Code: `CLAUDE.md`, `.claude/rules`, `.claude/skills`, `.mcp.json` |
| `opencode-home/plugin/mango-documents.js` | Word, Excel, PowerPoint, PDF attachments converted to text for the model |
| `opencode-home/plugin/mango-team.js` | the Team's tools and the links between its sessions |
| `mango-documents/` | the MCP server for Office and PDF documents: create, read, edit, convert (MIT libraries, no Python) |
| `mango-websearch-mcp.js` | our own web search MCP: direct scrapers + Readability |
| `mango-chrome-mcp.mjs`, `mango-mcp-stdout.cjs`, `mango-mcp-watchdog.cjs` | the browser MCP wrapper, its output thread and its freeze guard |
| `harness/` | the harnesses, one folder each, built into the agent (`packages/opencode/src/session/harness-fixed.ts`). `mango-harness-1/`: opencode's own tools with the discipline reminders (`harness.json`, `hooks.md`), its skills (`skills/`, with the licenses of the ones adapted from other projects), the texts of the compaction (`compaction.md`) and everything the model reads before the project's own instructions (`prompt.md`: how it answers, what Mango Code is, how it reads files and makes documents; its lines `{{programs}}` and `{{role}}` are filled by the agent from `MANGO_PC_PROGRAMS`, the programs installed on this PC that the app detects at every start, and from `MANGO_TEAM_ROLE`). `mango-harness-2/`: the same files for the harness built on a terminal and a few commands of its own (`terminal`, `read`, `search`, `page_view`, …), plus its system prompt (`prompt.md`), the tools' declarations (`tools.json`) and its skills (`skills/`) |
| `harness/shared/` | the texts that do not depend on the harness, chosen by the process's role or by the request's model: the Team's roles (`team-manager.md`, `team-dev.md`, `team-agent.md`) and how to look at a web page (`web-text.md`, `web-images.md`). The plugins read the manager's, the dev's (the companions of Claude Code, `mango-companion.js`) and the web ones; the roles of the dev and the agents are also built into the agent, for the Team's processes |
| `mango-models.json` | **the models**: paths, HF repos with sha256 (`on_cpu` marks the piece of a split model that the engine keeps on the processor), maximum context, memory; the ones that make images are marked `image` and stay out of `order`. Single source |
| `mango-engines.json` | the engines to download: official llama.cpp, our forks (`prism`, `prism2`, `toq`, `fusion`), and stable-diffusion.cpp (`sd`) for the models that make images, with url, size and sha256 of every build, and for the four that read GGUF models the `architectures` they load, from their source at the version's tag (`app/scripts/engine-architectures.mjs`): before a GGUF is downloaded the app asks for the start of the file, reads its `general.architecture` and refuses the download if the engine does not load it (a start that can't be read goes on to the download, with a line in `startup.log`) |
| `profiles/3060ti-1080-1660s/` | **the profiles for the RTX 3060 Ti + GTX 1080 + GTX 1660 SUPER**: for each model engine, arguments, env, context and measured notes. The app reads them (`engine-cfg`) |
| `chat-templates/` | the one Jinja chat template passed to llama-server instead of a model's own: Qwen3.5's, with the reasoning of past turns kept. Every other model runs with the template in its GGUF |
| `opencode/` | the agent built from the repo, `web/mango-code.exe` (`app/scripts/build-agent.ps1`). Generated, gitignored |
| `mango-paths.json` | where binaries and weights are on THIS machine. Optional, written by hand, gitignored. When it names the models folder, the user cannot choose another one in the settings |
| `package.json` | the node dependencies (readability, jsdom, turndown, chrome-devtools-mcp, document libraries) |
