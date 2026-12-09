# The agent

The agent is a fork of opencode. The app starts it only as `serve` and as `run --attach`. The prompt it sends to a model
is part of the product: before changing what a tool description, a system prompt or a request contains, read
`integration/tests/capture-requests.test.ts`.

Run it from source with `bun run ./src/index.ts serve --port 4096`. Typecheck with `bun run typecheck`, test with
`bun run test`, both from this folder.

## Database

- The Drizzle schema lives in `packages/core/src/**/*.sql.ts` and `packages/core/src/**/sql.ts`, the migrations in
  `packages/core`; core applies them.

## Module shape

Modules are flat top-level exports with a self-reexport at the bottom of the file, never `export namespace`:

```ts
// src/foo/foo.ts
export interface Interface { ... }
export class Service extends Context.Service<Service, Interface>()("@opencode/Foo") {}
export const layer = Layer.effect(Service, ...)

export * as Foo from "./foo"
```

Consumers import the namespace by name: `import { Foo } from "@/foo/foo"`. In an `index.ts` the source is `"."`. A
directory of independent siblings (`src/session/`, `src/config/`) has no barrel `index.ts`: each file has its own
self-reexport and consumers import the sibling they need.

## Effect

- `Effect.gen(function* () { ... })` to compose, `Effect.fn("Domain.method")` for named and traced effects,
  `Effect.fnUntraced` for internal helpers. `Effect.void`, not `Effect.succeed(undefined)`.
- `Schema.Class` for data with several fields, `Schema.brand` for single values, `Schema.TaggedErrorClass` for typed
  errors, `Schema.Defect` for defect-like causes. In a generator, `yield* new MyError(...)` rather than
  `yield* Effect.fail(new MyError(...))`.
- Prefer the Effect services (`FileSystem`, `ChildProcessSpawner` with `ChildProcess.make`, `HttpClient`, `Path`,
  `Clock`, `DateTime`) over raw `fs`, process wrappers and `fetch` inside effectful code.
- `makeRuntime` (`src/effect/run-service.ts`) builds the runtime of a service. Per-directory state lives in
  `InstanceState` (`src/effect/instance-state.ts`): one copy per open project, cleaned up when the project is disposed.
  Do the work inside the `InstanceState.make` closure, with `Effect.addFinalizer` or `Effect.acquireRelease` for cleanup
  and `Effect.forkScoped` for background consumers.
- `Effect.fork` and `Effect.forkDaemon` do not exist in this Effect version: use `Effect.forkIn(scope)`.
- `Effect.cached` shares one in-flight computation among concurrent callers.
- Native callbacks (`@parcel/watcher`, `node-pty`, `fs.watch`, plugin callbacks) re-enter Effect through
  `EffectBridge` (`src/effect/bridge.ts`).
