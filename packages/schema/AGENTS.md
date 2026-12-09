# Schema package

`@opencode-ai/schema` holds the contracts shared by the protocol, the server, the core and the SDKs: wire and storage
shapes that are safe to load in a browser. Runtime behavior, services and side effects stay in the package that owns
them.

- Dependencies point one way: schema, then protocol, then server.
- A contract is a serializable definition, not a service or a registry. Each contract has one canonical exported value;
  a facade in another package re-exports that exact value instead of defining a second one.
- Modules are flat top-level exports with a namespace projection at the bottom
  (`export * as SessionMessage from "./session-message"`); read members through the namespace (`Plugin.ID`).
- Optional properties use the `optional(...)` helper of `src/schema.ts`, so encoded objects omit `undefined` keys. A
  default that only fills a missing external value is `Schema.withDecodingDefault(...)`.
- Contracts are readonly. Use `Schema.Json` for values that must be JSON, `Schema.Unknown` for opaque values, and
  `Schema.Any` only at a documented unsafe boundary.
- Exported schemas have stable, unique identifiers qualified by their domain (`Model.Ref`). Do not tighten the
  validator of an old identifier without a migration: existing data may rely on it.
- When you change a contract, add a focused test and update the documents and the OpenAPI document that describe it.
