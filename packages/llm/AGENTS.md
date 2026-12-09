# LLM package

An Effect Schema-first core for talking to model providers. The Schema classes in `src/schema/` are the data model;
the functions in `src/llm.ts` only build those same classes.

The agent uses it through two files of `packages/opencode`: `src/session/llm.ts` runs the AI SDK, and
`src/session/llm/ai-sdk.ts` converts the AI SDK's stream into this package's `LLMEvent`s. Keep the package free of
session concerns: authentication, permissions, plugins and request headers belong to those files.

## Rules

- Use `HttpClient` and `HttpClientResponse` at the package boundary, `Stream` for streaming data, Effect Schema codecs
  (`Schema.fromJsonString`) for JSON, and `yield* new MyError(...)` for early failures.
- Constructors live on their type (`Message.user(...)`, `Model.make(...)`, `ToolDefinition.make(...)`). The top-level
  `LLM` namespace is only for request-shaped calls: `LLM.request`, `LLM.generate`, `LLM.stream`, `LLM.updateRequest`,
  `LLM.generateObject`.
- A route (`Route.make`) composes four pieces from `src/route/`: a `Protocol` (request body and stream events), an
  `Endpoint` (URL), an `Auth` and a `Framing`. A new provider that speaks an existing protocol is a short `Route.make`
  call, not a copy of a route.
- Narrow an event stream with `LLMEvent.is.*` (for example `events.filter(LLMEvent.is.toolCall)`).

## Tests

Use `testEffect(...)` from `test/lib/effect.ts`. Provider tests are fixture-first: a live call needs `RECORD=true` and
the provider's key.
