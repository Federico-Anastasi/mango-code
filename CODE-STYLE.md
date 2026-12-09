# Code style of the Mango apps

The same file sits at the root of every Mango app and is kept identical in all of them. Each app adds what is its own
(stack, boundaries, commands) in its contributor guide.

## Principles

- **First the test that fails, then the code.** A test is never weakened to make it pass.
- **Cause before fix.** After two failed attempts, stop and investigate (code, documentation, logs) before trying again.
- **A defect teaches its class.** Search the code for every assumption of the same kind, remove it at the root, and
  delete what existed only to work around it. A defect that shows up all over is a design defect: redesign the flow,
  do not patch the symptom.
- **Standard before custom.** If a standard exists (a format, a library, how the reference projects do it), follow it.
  A solution of our own needs a reason that holds everywhere.
- **No deferred work**: no TODO, placeholder, unwired function or dead file.
- **No compatibility layer** for a case that no longer exists. **No single-use helpers**: the logic stays at the call
  site unless it is reused or hides a real boundary.
- **The contract lives in the documents.** Whoever changes a shape (an API, a schema, a file format) changes its
  document and its schema in the same change. Documents describe what the app does today: no history, no plans.

## Comments

Default: none. At most one or two lines on a non-obvious why: a hidden constraint, a workaround, a surprising
behaviour. Never the what, never the history, never the task or the caller.

## TypeScript

- No `any`. Types are inferred; annotate only what an export needs.
- No aliased imports and no `import * as`. A namespace is imported by name from the module that exports it. Heavy
  modules used by one branch only are imported dynamically inside that branch.
- `const`, never reassignment; early return instead of `else`; `flatMap`, `filter`, `map` instead of loops.
- A value used once is written inline; no destructuring that only renames (`obj.a`, not `const { a } = obj`).
- `try`/`catch` only where the error is handled there.
- Bun's APIs where they exist (`Bun.file()`). Typecheck and tests run from the package folder, never from the root.

## Python

A package launched from the repository root (`python -m package.module`); no edits to `sys.path`.

## Servers

- No synchronous I/O and no spawned process on a hot path (a route, an event, a turn).
- State derived from disk has one owner in memory, kept current by a watcher, never recomputed per call.
- No polling, in the server or in the interface: whoever changes a state announces it.
- A read does not write.

## Interface

- Colours, type and marks only from the tokens in `suite/` (`--mango-*`), the same in every app.
- Every text the user reads (including the messages the server sends) exists in Italian and English, plain, without
  jargon.
- Nothing clickable fails: a component never computes its state from data that may be missing.

## Tests

- Tests never touch the real thing: graphics cards, local models, the user's data folders, real ports, the app's own
  configuration. Each test process gets its own temporary folder and acts only on what it created.
- The real code is tested, not a copy of its logic; mocks only where nothing else is possible.
- A test that starts processes opens no window and gives them no console of their own.
- Test data is invented: no real names, addresses, machines or secrets.
