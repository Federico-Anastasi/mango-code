# Effect Drizzle SQLite

A vendored Drizzle adapter that runs SQLite through Effect.

- Keep it generic: Drizzle, Effect and SQLite only. No tables, paths, migrations or storage APIs of the agent.
- Runtime code depends on the generic `effect/unstable/sql/SqlClient`, not on a driver. A concrete client such as
  `@effect/sql-sqlite-bun` belongs in tests and examples.
- Keep Drizzle's own naming and behavior, so the package can be replaced by `drizzle-orm/effect-sqlite` when it exists.
- When you touch copied Drizzle internals, compare with the declarations and runtime JS of the installed `drizzle-orm`.

Entry points: `src/effect-sqlite/driver.ts` (`make`, `makeWithDefaults`), `src/effect-sqlite/session.ts` (executes
queries and transactions through `SqlClient`), `src/sqlite-core/effect/*` (query builders you can `yield*`),
`src/internal/drizzle-utils.ts` (typed shims for internals the declarations do not expose) and `examples/basic.ts`.
