# Integration tests

End-to-end tests of the app: the real app, the real agent and the fake engines (`fake-engine`, `fake-sd`) that answer from a
script. Each test starts an instance of its own (`tests/environment.ts`): its own folders, free ports, a made-up computer
(`FAKE_COMPUTER`, or the `hardware` the test gives) and nothing of the PC it runs on or of an installed Mango Code.

## Running them

```powershell
cd app
cargo build -p mango-code -p engine -p images -p mango-mcp   # the app and the fake engines (with app\scripts\staging\resources)
cd ..
powershell -File app\scripts\build-agent.ps1                 # the agent: launcher\opencode, or MANGO_OPENCODE (a folder with web\mango-code.exe)
bun integration/run.ts                                       # every file, in parallel lanes
bun integration/run.ts first-start launch                    # the files whose path holds one of these words
```

`integration/run.ts` runs the files under `off-screen`, with `--timeout 120000`, in two kinds of lane at the same time:

- **The Team lane**: `team*.test.ts`, one file after the other. The app fixes the port the Team's dev listens on (4090), so two
  Team files must never run together; the tests refuse to run if the port is busy.
- **The other files**: `--lanes <n>` workers (4 by default), each file in a worker of its own. The Team lane runs beside them
  while it lasts, so up to five apps start and stop at once.
- `--timings <file>`: a file of the duration of each test file (Bun's own format). The slowest files start first, which shortens
  the run, and the file is updated at the end. Keep it outside the repository; the first run with a new name creates it.
- `--logs <folder>`: where each lane's whole output goes (a new temporary folder by default; the run prints where).

At the end it prints, for each lane, the totals and every failed test with its file, and it exits with 1 if any lane failed. A
failure under load is run again before a cause is looked for: run the file by itself, or with `--lanes 1`.

**How many lanes.** Measured on a computer with 8 cores (16 threads) and 40 GB of memory, the whole suite (120 files) with `--timings`:

| Lanes | Time of the whole suite |
| --- | --- |
| one file at a time | about 75 minutes |
| 4 (the default) | 21 to 22 minutes |
| 6 | 16 minutes |

Six lanes are a quarter faster, but the machine is then so busy that tests which wait for the app on the clock (the first answer of
a conversation, a measure of speed, a page that reloads under the test) fail before anything is wrong. On a computer with fewer cores
use fewer lanes, about a quarter of the threads, and run a failure again before looking for its cause.

By hand, one file at a time, the way `run.ts` does it:

```powershell
app\target\debug\off-screen bun test --cwd integration --timeout 120000 tests/first-start.test.ts
```

- **Always under `off-screen`**: the windows of the tests live on a desktop nobody sees. `start({ window: true })` refuses to
  open a window on the screen. The one exception is `tests/zoom.test.ts`, which turns Windows' own wheel and needs the screen
  (it skips itself under `off-screen`).
- `--timeout 120000`: closing an environment waits for Windows to let go of its files, longer than the five seconds a hook is
  given by default.
- Two files that need the same fixed resource must not share a lane. Everything a test makes is in a folder of its own and on free
  ports, so files can run side by side; a new test keeps to that, or goes with the Team's files.
- `MANGO_TEST_SCREENSHOTS=<folder>` keeps the pictures the tests take (without it they take none).
- Ports are free ones (`freePort()`), except the one the Team's dev listens on, 4090, which the app fixes: the Team tests refuse to run
  if it is busy. What a test makes is in its environment's folder in the temporary folder, and goes
  away with it.
- The shared helpers (`start`, `waitUntil`, `mouseClick`, `photo`, `b64`, `freePort`, `modelServer`) are in `tests/environment.ts`;
  the page client is `tests/cdp.ts`.
- A test that needs a model to stay «loading» holds it (`start(..., { loadHeld: true })`, or `env.loading.hold()` before the load
  begins) and lets it go with `env.loading.release()`: no clock decides how long a model loads.

## Before a tag

Every file of this list passes, one by one, on the code that is going to be tagged, with the app and the agent built from it.
A file that is not in the list is for the area it names and runs when that area changes.

| Area | Files |
| --- | --- |
| The test environment itself | `environment`, `off-screen` |
| First start | `first-start`, `first-start-list`, `first-start-paths`, `first-start-steady`, `first-run`, `servers-first-start`, `servers-first-start-many` |
| Starting, closing, restarting | `startup`, `every-start`, `launch`, `left-running`, `guardian`, `close-notice`, `app-ports`, `no-project`, `open-folder`, `folders`, `folder-spellings`, `project-in-repository`, `projects` |
| Models and downloads | `downloads`, `models-cancel`, `models-folder-ui`, `models-recovery`, `model-order`, `model-menu`, `model-removed`, `does-not-fit`, `disk-cache`, `loan-line` |
| The engine, shared and remote | `engine-remote`, `agent-ends`, `agent-proxy`, `slots` |
| Conversations | `integration`, `client`, `interface`, `conversation-manage`, `stop`, `repeat-stop`, `repeated-call`, `wait`, `length-resume`, `token`, `attachments`, `dictation`, `home-other-client` |
| What the model is sent | `capture-requests`, `harness-2-requests`, `harness-page`, `instruction-paths`, `rules`, `skills-added`, `skills-menu`, `settings` |
| Settings | `settings-page`, `settings-combinations-1` to `-4`, `settings-models`, `settings-images`, `settings-links`, `settings-context-none`, `settings-answering`, `settings-cleanup`, `choices`, `integrated-graphics`, `language`, `language-dates` |
| External servers | `servers`, `servers-card`, `server-errors`, `server-model-gone` |
| Updates | `updates` (and, from `app/scripts`, `update-manifest.test.mjs` and `verify-signature.test.mjs`) |
| Pictures | `pictures` |
| Preview panel | `preview`, `preview-files`, `preview-layers`, `preview-loading`, `preview-reload` |
| The window | `window-fill`, `window-theme`, `narrow-width`, `ui-state`, `ui-state-exit` |
| Browser, MCP and companions | `browser-mcp`, `my-chrome`, `mcp`, `companions`, `project-servers` |
| Team | `team`, `team-again`, `team-cloud`, `team-dev-start`, `team-ends`, `team-notices`, `team-server-key`, `team-summary` |
| Phone | `phone`, `phone-files` |
| On the screen, by hand | `zoom` |

`zoom` is the only file that cannot run under `off-screen`; it is run by hand on a computer with a screen, and skips itself
under `off-screen`.
