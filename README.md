<p align="center">
  <img src="docs/images/banner.png" alt="mango code: an AI agent on your own computer" width="100%">
</p>

<p align="center">
  <a href="LICENSE"><img alt="License: AGPL-3.0-or-later" src="https://img.shields.io/badge/license-AGPL--3.0--or--later-blue"></a>
  <a href="https://github.com/Federico-Anastasi/mango-code/releases"><img alt="Latest release" src="https://img.shields.io/github/v/release/Federico-Anastasi/mango-code?include_prereleases&label=release&color=FFA61F"></a>
  <img alt="Windows 10 and 11" src="https://img.shields.io/badge/Windows-10%20%C2%B7%2011-0078d4">
  <img alt="Models run locally" src="https://img.shields.io/badge/models-run%20locally-FFA61F">
  <img alt="Engines: llama.cpp" src="https://img.shields.io/badge/engines-llama.cpp-1f1f2e">
</p>

<p align="center">
  <b>Local models that fit your PC, an agent you can see into, and a desktop app that sets it all up.</b>
</p>

<p align="center">
  <a href="#features">Features</a> ·
  <a href="#screenshots">Screenshots</a> ·
  <a href="#speed">Speed</a> ·
  <a href="#tune-it-for-your-pc">Tune it for your PC</a> ·
  <a href="#install">Install</a> ·
  <a href="#privacy">Privacy</a> ·
  <a href="#build-from-source">Build from source</a> ·
  <a href="#license">License</a>
</p>

Mango Code is a desktop app for Windows, with an HTTP interface and a one-shot command for other programs. The agent is a fork of
[opencode](https://github.com/anomalyco/opencode); the models run on [llama.cpp](https://github.com/ggml-org/llama.cpp)
and on four engines of our own derived from it; the pictures are drawn by
[stable-diffusion.cpp](https://github.com/leejet/stable-diffusion.cpp). The app is in English and Italian.

<p align="center">
  <img src="docs/images/home.png" alt="Mango Code: a new conversation, with the local model Qwen3.6-35B-A3B and the project invoice-tool" width="100%">
  <br>
  <sub>A new conversation: the local model, ready on the PC's own cards, and the project.</sub>
</p>

## Features

**Local models, set up for your PC**
- At first run the Home tells you what it found (graphics cards, processor, memory, free space) and recommends one
  model with one button, or a list to choose more than one: for each it says whether it fits, where it runs and how
  many tokens of conversation it remembers. It downloads the right engine (CUDA for NVIDIA, Vulkan for AMD and Intel, or the processor alone) and the
  models you choose, with resume and checksum, and the app can be used meanwhile. A model runs entirely on the
  graphics cards, with the largest context that fits, or entirely on the processor.
- **Integrated graphics.** "Use for the models" in Settings › Computer lets the processor's integrated graphics run the
  models on the PC's memory. When a model does not fit there, or the start does not hold, it starts once on the
  processor and a line says so.
- **Measure this computer.** "Measure" in Settings › Computer runs your models where Mango Code runs them (each card,
  all of them, the processor) and shows how fast each one reads and writes, with advice you can apply and undo. Sending
  the results is off until you turn it on: see [Sending the measures](#sending-the-measures).
- **No waiting at start.** The app opens on the Home at once and loads the default model in the background; its name
  and what it is doing are in the top bar, where you can change it without waiting. A message sent before the model is
  ready waits and leaves by itself. If the model does not start, the app says why (also when another program is using
  a card's memory) and offers one that fits.
- **Recommended models**, each with arguments tuned for it: Qwen3.6-35B-A3B (the default), Qwen4-35B-A3B, Inkling 2 Mini, Qwen3.8-27B, Ternary
  Bonsai 2 27B, Qwen3.8-27B-TOQ-v1 (our 2-bit trellis quantization), LFM2.5-24B-A2B, Ling 3.0 Tiny
  (small and fast, also on a laptop's processor), Mango Fusion 0.1 (Ling 3.0 Tiny with vision, experimental), Qwen3.5-4B and Qwen3.5-2B (for 4 GB graphics cards). Most of them read images.
- **Other open models.** Search Hugging Face, paste a link or pick a GGUF file already on your PC: before adding it,
  the app tells you whether it fits in memory and whether its chat template handles tools and long conversations.
- **Pictures, made on your PC.** The box of a conversation has a "Picture" side: describe a picture and Z-Image Turbo
  or FLUX.2 klein 4B draws it on your graphics card (10 to 20 seconds on an 8 GB card, one to three minutes on a 4 GB
  one), in three formats and two sizes. A model that writes turns your words into the description the image model
  draws best, which you can read and correct; the agent can also make a picture by itself while it works.
- **Conversations that resume instantly.** Before the engine stops or switches model, it saves the conversation's
  state to disk; when you come back, it rereads only the new tokens instead of the whole conversation. The system
  prompt a model reads is kept on disk too: a new conversation, in any project and on any day, starts from it in about
  a second instead of reading it again.

**An agent you can see into**
- **Harnesses.** What a model reads and what it can do (prompt, tools, hooks) is its harness, chosen for each model
  under "Harness" in Settings › Models and shown in Settings › Agent: Mango Harness 1 (the agent's own tools with
  discipline reminders) and Mango Harness 2 (a terminal and a few commands of its own). Duplicate one to change it.
- **You decide what goes in the prompt.** Every built-in tool, MCP server, skill, instruction file and plugin can be
  turned on or off, for all folders or for one, and the settings page shows how many tokens each one costs.
- **Settings in one page**: six sections (Models, Computer, Agent, Connections, General, Help) and a search that finds
  every setting. For each model you choose where it runs, how many tokens it remembers, the style of its answers (or
  its six sampling values) and how it reasons, and you can put its files in another folder; for the computer,
  which graphics cards the models leave alone and the folder the models are kept in.
- **Projects are git repositories**: a folder you open becomes one if it isn't (with an empty first commit), so you can
  see what the agent changed, and undo what its file tools did. Never in a folder too broad to be a project (your user folder,
  Desktop, Documents, Downloads, OneDrive, a drive root: the app says so and offers a subfolder), nor in a folder that
  holds other repositories.
- **Built-in tools**: a browser the agent drives in the app's preview panel (or in your own Chrome), web search, Word,
  Excel, PowerPoint and PDF documents (a click on the card of a PDF, a picture or a web page shows it in that panel, also on the
  phone), voice dictation, and a set of skills for disciplined work (tests first,
  systematic debugging, verification before claiming success).

**Wherever you work**
- **Projects like a desktop app.** Open a folder, create a new project anywhere, or right-click a folder in File
  Explorer and choose "Open with Mango Code". Or just start writing: with no project yet, "New conversation" opens one
  in a "Conversations" folder ("Conversazioni" in Italian) inside Documents\Mango Code, a project like the others.
- **Team mode.** A cloud manager (DeepSeek V4.1 Flash through [OpenRouter](https://openrouter.ai), with your key) plans
  and checks, a local model does the hands-on work, and the manager can open up to four more cloud agents.
- **From your phone.** The same interface on your phone, over your Wi-Fi or from outside with
  [Tailscale](https://tailscale.com). Off by default; when you turn it on, access needs a random key.
- **The engine of another PC.** A PC with graphics cards can share its models with your other PCs, at home or with
  Tailscale: off by default, with a random key in a code you copy ("Lend the engine to my PCs", in the settings under
  Connections). On the other PC, even a laptop without a graphics card, you paste the code in "Use the engine of
  another PC" (under Connections; on the Home of the first start the button is "Use the engine of another PC of
  mine"): no model and no engine to download, and
  the way back to the engine of that PC is one button.
- **A server instead of a local model.** "Use a server" in Settings › Connections adds the models of an
  OpenAI-compatible server (llama-server, LM Studio, a cloud service with your key) beside those of this PC; the app
  checks it with a real request before saving it.
- **For other apps.** A documented HTTP contract and a TypeScript client let another app start conversations, follow
  their events, answer permissions and borrow the graphics cards from the model when they need them:
  [`docs/INTEGRATION.md`](docs/INTEGRATION.md).
- **Tuning for your hardware**, with the `optimize` skill: see [Tune it for your PC](#tune-it-for-your-pc).

## Screenshots

| | |
|---|---|
| ![The agent writes a page and checks it in the built-in browser](docs/images/browser.png) | ![What the model reads: the token cost of every tool, switchable per project](docs/images/prompt.png) |
| The agent writes a page and checks it in the built-in browser. | What the model reads: the token cost of every tool, on or off per project. |
| ![Mango Code fixing a bug with Qwen3.6 running locally](docs/images/chat.png) | ![Team mode: a cloud manager and cloud agents through OpenRouter](docs/images/team.png) |
| Qwen3.6-35B-A3B, on the PC's own graphics cards, finds a bug, fixes it and runs the tests. | Team mode: a cloud manager and up to four cloud agents, through OpenRouter. |
| ![A picture asked in the box and made on the PC with Z-Image Turbo](docs/images/pictures.png) | |
| A picture asked in the box, made on the PC's own graphics card by Z-Image Turbo. | |

## Speed

Measured on an RTX 3060 Ti + GTX 1080 + GTX 1660 SUPER with the profiles in
[`launcher/profiles/3060ti-1080-1660s/`](launcher/profiles/3060ti-1080-1660s), using `mango-bench`: the model started as
the app starts it, real text cut to the exact number of tokens, temperature 0, no prompt cache. Tokens per second.

| Model | Context | Prefill 1k / 32k / 64k | Decode 1k / 32k / 64k |
|---|---|---|---|
| Qwen3.6-35B-A3B (MoE) | 128k | 551 / 636 / 472 | 62.8 / 46.6 / 42.3 |
| Qwen3.8-27B (dense) | 92k | 267 / 258 / 204 | 25.4 / 16.8 / 13.1 |
| Ternary Bonsai 2 27B | 256k | 250 / 320 / 254 | 25.3 / 16.6 / 12.9 |
| Qwen3.8-27B-TOQ-v1 | 120k | 567 / 649 / 533 | 27.5 / 26.5 / 23.2 |
| LFM2.5-24B-A2B (MoE) | 128k | 1063 / 1496 / 1142 | 93.0 / 76.3 / 64.1 |

On other hardware the app uses a general plan, which works everywhere but is not tuned; the profiles above are a
starting point for PCs with the same cards.

## Tune it for your PC

Out of the box, Mango Code runs each model with a general plan that works on any PC but is not tuned for yours. The
[`optimize`](optimize/SKILL.md) skill closes that gap. Give it to a frontier coding agent (for example Claude Code) and
ask: "Optimize Mango Code on my PC". The agent asks which models you use and for permission to use your graphics cards,
then measures each model as the app starts it, changes one setting at a time, keeps only what is faster within the
measured noise and writes a profile for your hardware, which the app uses from then on.

The skill brings the knowledge base behind our own profiles: what we measured on NVIDIA cards from three generations,
the settings that paid off, the ones that did not and why. The installed app includes the skill and its measuring tool
(`mango-tune`): the settings, under Computer, have a link to the skill's folder ("How it is tuned").

## Install

1. Download `Mango.Code_<version>_x64-setup.exe` from the
   [latest release](https://github.com/Federico-Anastasi/mango-code/releases) (Windows 10 or 11, 64-bit).
2. Windows may show "Windows protected your PC": the installer has no paid code-signing certificate. Click "More info",
   then "Run anyway".
3. Open Mango Code. The engine and the models are downloaded at first run, only the ones that
   suit your PC.

Closing the window with X keeps the app in the tray (it says so the first time); "Quit" in the tray icon's menu closes
it, with the programs the agent left running.

Once per start the app looks for a newer release and offers to install it; updates carry their own signature, which
the app checks before installing. The automatic update can be turned off in the settings, under Help.

## Privacy

The models run on your computer: your files, your prompts and the model's answers do not leave it. What goes online:

- **Downloads**: the engines from GitHub and the models from Hugging Face, the ones you choose.
- **Updates**: once per start, the app reads the latest release's `latest.json` from this repository.
- **Web search**, when the agent uses it: the query goes to DuckDuckGo, Bing and Startpage.
- **Team mode**, only when you turn it on: the conversation goes to OpenRouter, with your key.
- **A server you add** in Settings › Connections › "Use a server": the conversation goes to that server, with its key if you gave one.
- **"Report a problem"**, only when you click Send: the logs, the PC details and, if you leave the switch on, a
  screenshot of the window. Your user name, PC name, emails, network addresses and keys are removed before sending.
- **Sending the measures**, only when you turn it on (Settings › Computer): the speeds measured on your computer, with its
  hardware, go to our server in Germany. See below.

### Sending the measures

Off until you turn it on, and you can turn it off at any time; before you turn it on, the app shows the lines that would go
(Settings › Computer › "What we send").

- **What goes**: for each speed measured, the computer's hardware (processor, memory, graphics cards and their driver
  versions, Windows build), the model (its name only if it is one of the catalog's), the engine, where it ran, the context
  and the speeds, with the day. No name, account, computer name, path, file, conversation text or identifier of the
  computer or of the installation. The full list of fields is in [docs/measures-privacy.md](docs/measures-privacy.md).
- **Where**: a server in Germany, hosted by Hetzner. It keeps each line as sent and the moment it arrived; it does not keep
  your IP address, which it only uses (scrambled with a key held in memory) to limit the requests of one address.
- **Public, without an end date**: anyone can search the lines by exact hardware. If your hardware is rare, someone who knows
  you have it can recognise it. Turning the sending off stops what comes next; it does not delete what was sent, because
  nothing in a line tells which are yours.
- **Basis and rights**: your consent, which turning the switch off withdraws. The data controller is Federico Anastasi; how to
  ask about your data is in [docs/measures-privacy.md](docs/measures-privacy.md) (also in
  [Italian](docs/measures-privacy.it.md)); the app links to it as <https://ciaomango.com/mango-code/measures/privacy>.

Access from your phone and sharing the engine with your other PCs are off by default. What the app protects, and what it does not: [SECURITY.md](SECURITY.md).

## Build from source

Requirements: Windows, git, Bun 1.4.4 or later, Rust, tauri-cli 2.13.0 (`cargo install tauri-cli --version 2.13.0 --locked`)
and Node.js 24 or later (an older npm does not accept the lock files).

```powershell
npm ci --prefix launcher; npm ci --prefix launcher/opencode-home   # the node packages of the resources
app\scripts\build-agent.ps1       # the agent
app\scripts\build.ps1             # the desktop app's installer
```

The engines and the models are not part of the build (the models alone are ~60 GB): the app's first run downloads what a
model needs. Building the forks `prism`, `prism2` and `toq` from source is only for whoever works on them
(`app\scripts\build-engines.ps1 prism|prism2|toq`, which also needs CMake, Ninja, Visual Studio with the C++ tools, the CUDA 12
toolkit and clang-cl). Details: [`app/README.md`](app/README.md) for the app, [`launcher/MANGO-CODE.md`](launcher/MANGO-CODE.md)
for what it installs as resources.
How to contribute and run the tests: [CONTRIBUTING.md](CONTRIBUTING.md).

## Repository

```
mango-code/
├── app/          the desktop app (Rust, Tauri): engine manager, models and downloads, settings, voice, phone access
├── launcher/     what the app installs as resources: model catalog, profiles, agent plugins, the harnesses
│                 (`harness/`: what each model reads and what it can do), MCP servers, skills
├── packages/     the agent: opencode with Mango Code's changes
├── integration/  the client for other apps (TypeScript), examples and end-to-end tests
├── optimize/     the tuning skill and its knowledge base
├── suite/        the look shared by the Mango apps: colors, fonts, marks
└── docs/         the integration contract
```

## License

AGPL-3.0-or-later, with a few parts under other licenses: see [NOTICE.md](NOTICE.md). The name and logo follow
[TRADEMARKS.md](TRADEMARKS.md).
