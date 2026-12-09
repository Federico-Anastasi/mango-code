# Web interface

The SolidJS interface the desktop app shows. It is built with `bun run build` and embedded in the agent's binary by
`app\scripts\build-agent.ps1`.

- Test with `bun run test` from this folder: it runs the unit, browser and component suites with the preloads they
  need. `bun test src` alone fails on tests that need them.
- Text the user reads comes from an i18n key; the dictionaries are `src/i18n/en.ts` and `src/i18n/it.ts`, and
  `src/i18n/parity.test.ts` fails when a key is in one and not in the other. Do not change existing English text or
  keys to make a translation easier. Prefer a complete translated phrase to fragments joined in code, and keep locale
  logic (plurals, grammar) inside the shared language API (`language.t`, `language.plural`).
- Prefer `createStore` over several `createSignal` for related state.
- Nothing clickable may fail: a component does not compute its state from data that can be missing (a model without a
  context, a removed card, a stopped server).
- Colours, type and marks come only from the tokens in `suite/` (`--mango-*`); `src/mango-colors.test.ts` checks it.
