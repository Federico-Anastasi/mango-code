# Mango Code: guide for contributors and coding agents

Mango Code is a Windows desktop app that runs local models and an agent (a fork of opencode) and shows both in a web
interface. The common coding style is in [CODE-STYLE.md](CODE-STYLE.md). This file holds what is specific to this
repository. The default branch is `master`; use it (or `origin/master`) for diffs.

## Where things are

- `app/`: the desktop app and its Rust crates (engine manager, models and downloads, settings, voice, phone access).
- `launcher/`: what the app installs as resources: model catalog, profiles, the agent's plugins and tools, the
  harnesses, MCP servers, skills.
- `packages/opencode`: the agent (Bun, TypeScript, Effect). `packages/core`, `schema`, `llm`, `plugin`, `protocol`,
  `server` and `sdk` are the libraries it is built from, with `effect-drizzle-sqlite`, `effect-sqlite-node`,
  `http-recorder` and `script`.
- `packages/app`, `packages/ui`, `packages/session-ui`: the web interface (SolidJS), embedded in the agent's binary;
  `packages/storybook` shows its components.
- `integration/`: the client for other programs, examples, and the end-to-end tests that start the real app with a
  fake engine.
- `suite/`: the look shared by the Mango apps. `optimize/`: the tuning skill. `docs/`: the integration contract.

The app starts the agent only as `serve` and as `run --attach`.

## Commands

Tests never run from the repository root (the root refuses them): run them from the folder of the package.

- One package: `bun run typecheck` in its folder. The one exception to CODE-STYLE.md's rule of the package folder is
  the typecheck of everything, `bun run typecheck` from the root (it runs each package's own). Never `tsc`.
- Agent: `cd packages/opencode; bun run test`. Other packages: `bun run test` in their folders (`packages/app` runs
  three suites in that one command, so never `bun test src` there).
- Build the agent: `app\scripts\build-agent.ps1` (it needs the Bun that `packageManager` names, or a later one).
- Rust: `cd app; cargo test --workspace`. On a fresh clone create `app/scripts/staging/resources` first.
- End-to-end: build the app and the fake engines (`cargo build -p mango-code -p engine -p images -p mango-mcp` in `app`) and the
  agent, then `bun test --cwd integration <file>` from the root. To keep the windows off the screen start it as
  `off-screen bun test --cwd integration <file>` (`off-screen.exe` is in the `debug` folder of the cargo target).
- The agent's OpenAPI document and its two generated SDKs (`packages/sdk/openapi.json`, `packages/sdk/js/src`) follow the
  server's routes: when a route changes, change them in the same commit.
- The request the agent sends to a model is fixed by `integration/tests/capture-requests.test.ts` and the fixtures in
  `app/crates/engine-cfg/tests/requests/`; `UPDATE_FIXTURES=1` rewrites them after a change that is meant.

## This repository's rules for TypeScript

On top of [CODE-STYLE.md](CODE-STYLE.md):

- In Effect generators, bind a service to a variable before calling it; never `yield* (yield* Foo.Service).bar()`.
  Helpers that parse, validate or build options stay synchronous; they do not return an `Effect`.
- Untrusted JSON is read with Effect schemas (`Schema.UnknownFromJsonString`, `Schema.decodeUnknownOption`), not with
  `JSON.parse` inside `Effect.try`.
- Where the reason of a failure reaches the model, the user or the log, use `Effect.tryPromise({ try, catch: (e) => e })`:
  the short form wraps the error in "An error occurred in Effect.tryPromise" and loses its text.
- In `packages/opencode/src/config`, a new module starts with the self-export used by the others
  (`export * as ConfigAgent from "./agent"`).
- Drizzle tables use snake_case field names, so the column names are not written again as strings.
- Runtime dependencies point one way: Schema, then Core and Protocol, then Server.
- A test uses the real implementation and creates what it acts on. No `globalThis` tricks, no mocks where the real
  thing can run.

## Branches and commits

- Branch names: at most three words joined by hyphens, no slashes and no `feat/` style prefixes (`session-recovery`,
  `fix-scroll-state`).
- Commits and pull request titles: `type(scope): summary`, with `feat`, `fix`, `docs`, `chore`, `refactor` or `test`;
  the scope is optional and names the package or area (`fix(app): keep the panel visible on small screens`).
