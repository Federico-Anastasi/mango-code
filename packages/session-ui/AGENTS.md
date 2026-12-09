# Session UI

The components that draw a conversation: messages, tool calls, diffs, the timeline.

- Text the user reads comes from an i18n key through `useI18n()` (`@opencode-ai/ui/context/i18n`); the dictionaries are in
  `packages/ui/src/i18n/` (English and Italian).
- Colours, type and marks come only from the tokens in `suite/` (`--mango-*`).
- Typecheck and tests run from this folder (`bun run typecheck`, `bun run test`).
