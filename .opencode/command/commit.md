---
description: commit the current work with a `type(scope): summary` message
subtask: true
---

Commit the work below. Do not push.

The message is `type(scope): summary`:

- `type` is one of `feat`, `fix`, `docs`, `chore`, `refactor`, `test`.
- `scope` is optional: the package or area that changed, for example `app`, `opencode`, `core`, `ui`, `launcher`,
  `integration`.
- `summary` is one line in English, in the imperative, with no final period.

After the first line, a short paragraph explains why the change was made, from the point of view of whoever uses the
product, not what the diff does. No generic phrases such as "improved the agent": say what the user sees differently.

Do not add attribution lines. Do not commit secrets, generated configs, logs or binaries. If there are conflicts, do not
resolve them: stop and say which files.

## GIT STATUS --short

!`git status --short`

## GIT DIFF

!`git diff`

## GIT DIFF --cached

!`git diff --cached`
