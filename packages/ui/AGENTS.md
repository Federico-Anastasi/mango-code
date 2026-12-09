# UI components

Shared SolidJS components of the web interface.

- Text the user reads (labels, placeholders, accessible names, tooltips, dialogs, empty states, errors) comes from an
  i18n key, never from a string in the component. The dictionaries are `src/i18n/en.ts` and `src/i18n/it.ts`; the app
  is in English and Italian only.
- Do not change existing English text or keys to make a translation easier.
- Colours, type and marks come only from the tokens in `suite/` (`--mango-*`).
- Typecheck and tests run from this folder (`bun run typecheck`, `bun run test`).
