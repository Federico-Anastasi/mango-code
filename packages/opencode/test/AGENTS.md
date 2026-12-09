# Writing the agent's tests

Run them from `packages/opencode` with `bun run test`; a single file with `bun test <file>`.

## Temporary folders

- `tmpdir()` (`fixture/fixture.ts`) creates a folder in the system temp folder (prefix `opencode-test-`) and removes it
  when the test ends: `await using tmp = await tmpdir({ git: true })`. Options: `git` (a repository with a root commit),
  `config` (writes an `opencode.json`), `init` (setup; its result is `tmp.extra`) and `dispose`.
- In Effect tests, `tmpdirScoped(options?)` does the same and closes with the Effect scope.

## Effect tests

Use `testEffect(layer)` from `lib/effect.ts` and define `const it = testEffect(...)` at the top of the file.

- `it.effect` runs with `TestClock` and `TestConsole`.
- `it.live` runs on real time: use it when the test depends on the clock of the OS, file times, child processes, git or
  locks.
- `it.instance` is `it.live` with a temporary folder bound as the active project; `yield* TestInstance` gives its
  `directory`. Use `provideTmpdirInstance` or `tmpdirScoped` with `provideInstance` when a test needs several folders or
  tests the disposal of an instance, and `provideTmpdirServer` to add the test LLM server.
- Keep the body in `Effect.gen`, yield services directly, and do not build a runtime of your own when `testEffect`
  provides one.
- To replace part of a service, use `Layer.mock(Service, { method })`: a method the test did not give throws, which is
  the signal wanted.

## Waiting for concurrent work

Never use `Effect.sleep` or `setTimeout` to wait for a forked fiber: on a slow machine it races the scheduler. Wait for
a signal the code publishes:

- `pollWithTimeout(effect, message)` and `awaitWithTimeout(effect, message)` (`lib/effect.ts`);
- `llm.wait(n)` (`lib/llm-server.ts`): until the test LLM server has received `n` calls;
- `SessionStatus.Service` `.get(sessionID)`, `BackgroundJob.wait({ id, timeout })`, a `Deferred` or a `Latch`.

A fixed sleep is right only when the sleep is the test (a debounce) or when the clock must pass a real timestamp
resolution.

## Server tests

- Test a middleware with a tiny `HttpApiBuilder` group and `NodeHttpServer.layerTest`, not with the whole route tree;
  declare the middleware in the order production uses.
- Keep Effect HTTP tests in the Effect stack; do not reach for `Bun.serve`.
- Use scoped layers for flags and database resets, and restore them in the finalizer.
