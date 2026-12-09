export * as FileSystemSearch from "./search"

import { makeLocationNode } from "../effect/app-node"
import path from "path"
import { Context, Deferred, Duration, Effect, Exit, Layer, Scope } from "effect"
import { Fff } from "#fff"
import fuzzysort from "fuzzysort"
import { Entry, Match } from "@opencode-ai/schema/filesystem"
import { FileSystemWatcher } from "@opencode-ai/schema/filesystem-watcher"
import type { FileSystem } from "../filesystem"
import { EventV2 } from "../event"
import { FSUtil } from "../fs-util"
import { Location } from "../location"
import { Ripgrep } from "../ripgrep"
import { RelativePath } from "../schema"
import { Flag } from "../flag/flag"
import { Ignore } from "./ignore"

export interface Interface {
  readonly find: (input: FileSystem.FindInput) => Effect.Effect<FileSystem.Entry[]>
  readonly glob: (input: FileSystem.GlobInput) => Effect.Effect<readonly FileSystem.Entry[]>
  readonly grep: (input: FileSystem.GrepInput) => Effect.Effect<readonly FileSystem.Match[]>
}

export class Service extends Context.Service<Service, Interface>()("@opencode/v2/FileSystem/Search") {}

const CHANGE_DELAY = Duration.millis(150)

export const ripgrepLayer = Layer.effect(
  Service,
  Effect.gen(function* () {
    const fs = yield* FSUtil.Service
    const location = yield* Location.Service
    const ripgrep = yield* Ripgrep.Service
    const events = yield* EventV2.Service
    const scope = yield* Scope.Scope
    let index = { files: [] as string[], names: new Set<string>(), directories: new Set<string>() }
    let initialized = false
    // What the announcements since a listing began say exists (path in the listing's form, with `/`): the next listing covers them.
    // `covering`: the same for the listing in progress, whose index is not there yet.
    let announced = new Map<string, boolean>()
    let covering = new Map<string, boolean>()
    // The changes announced since the last listing began: the next listing covers them, and settles this when it ends.
    let pending: Deferred.Deferred<void> | undefined
    // The listing in progress, settled when it ends.
    let current: Deferred.Deferred<void> | undefined
    let running = false
    // The last listing failed: the next search lists again instead of reading an index that may be empty or old.
    let failed = false

    const list = Effect.gen(function* () {
      const next = { files: [] as string[], names: new Set<string>(), directories: new Set<string>() }
      // The first listing is searchable while it grows; a later one replaces the index whole, so a search never sees half of it.
      if (!initialized) index = next
      yield* ripgrep.find({
        cwd: location.directory,
        pattern: "*",
        limit: location.vcs ? Number.MAX_SAFE_INTEGER : 100_000,
        // The folder watcher does not look where `Ignore` says (build outputs, dependencies): what is there could not be kept current.
        exclude: Ignore.GLOBS,
        onEntry: (entry) =>
          Effect.sync(() => {
            next.files.push(entry.path)
            next.names.add(entry.path)
            const parts = entry.path.split("/")
            parts
              .slice(0, -1)
              .forEach((_, offset) => next.directories.add(parts.slice(0, offset + 1).join("/") + path.sep))
          }),
      })
      index = next
      initialized = true
      failed = false
    }).pipe(
      // Any end but a listing marks it failed, a defect too: the rounds go on, and the next search lists again.
      Effect.catchCause((cause) =>
        Effect.logWarning("file index listing failed", { cause }).pipe(Effect.andThen(Effect.sync(() => (failed = true)))),
      ),
    )

    const settle = (round: Deferred.Deferred<void> | undefined) => round && Deferred.doneUnsafe(round, Exit.void)

    // A listing covers the changes announced before it began; those announced while it runs, or while the pause before it gathers a
    // burst, wait for the next one.
    const drain = (delay: Duration.Input): Effect.Effect<void> =>
      Effect.sleep(delay).pipe(
        Effect.andThen(
          Effect.suspend(() => {
            const round = pending ?? Deferred.makeUnsafe<void>()
            pending = undefined
            current = round
            covering = announced
            announced = new Map()
            return list.pipe(
              Effect.ensuring(
                Effect.sync(() => {
                  current = undefined
                  covering = new Map()
                  settle(round)
                }),
              ),
            )
          }),
        ),
        Effect.andThen(Effect.suspend(() => (pending ? drain(CHANGE_DELAY) : Effect.sync(() => (running = false))))),
      )

    // One listing at a time, the next one only for what was announced after the last began.
    const refresh = (delay: Duration.Input) =>
      Effect.suspend(() => {
        pending ??= Deferred.makeUnsafe<void>()
        if (running) return Effect.void
        running = true
        return drain(delay).pipe(
          Effect.onInterrupt(() =>
            Effect.sync(() => {
              running = false
              settle(current)
              settle(pending)
            }),
          ),
          Effect.forkIn(scope),
          Effect.asVoid,
        )
      })

    yield* refresh(0)
    // A listener, not a stream: it runs inside the publish, so a search made right after an announced change already waits for it.
    const unsubscribe = yield* events.listen((event) => {
      if (event.type !== FileSystemWatcher.Event.Updated.type || event.location?.directory !== location.directory)
        return Effect.void
      const data = event.data as { file: string; event: string }
      const relative = path.relative(location.directory, data.file)
      if (
        relative === "" ||
        relative.startsWith("..") ||
        path.isAbsolute(relative) ||
        Ignore.match(relative) ||
        relative.split(/[/\\]/).some((part) => part.startsWith("."))
      )
        return Effect.void
      // The index lists names: an announcement that says what the index lists, or will list, changes nothing. The write tool and the
      // folder watcher both report one write, and a file that is only changed stays where it is.
      const name = relative.replaceAll("\\", "/")
      const exists = data.event !== "unlink"
      if ((announced.get(name) ?? covering.get(name) ?? (index.names.has(name) || index.directories.has(name + path.sep))) === exists)
        return Effect.void
      announced.set(name, exists)
      return refresh(CHANGE_DELAY)
    })
    yield* Effect.addFinalizer(() => unsubscribe)
    return Service.of({
      glob: (input) =>
        Effect.gen(function* () {
          const target = path.resolve(location.directory, input.path ?? ".")
          const info = yield* fs.stat(target).pipe(Effect.orDie)
          const cwd = info.type === "File" ? path.dirname(target) : target
          return yield* ripgrep
            .glob({
              cwd,
              pattern: input.pattern,
              limit: input.limit ?? Number.MAX_SAFE_INTEGER,
            })
            .pipe(
              Effect.map((result) =>
                result.map((entry) =>
                  Entry.make({
                    ...entry,
                    path: RelativePath.make(path.relative(location.directory, path.resolve(cwd, entry.path))),
                  }),
                ),
              ),
              Effect.orDie,
            )
        }),
      grep: (input) =>
        Effect.gen(function* () {
          const target = path.resolve(location.directory, input.path ?? ".")
          const info = yield* fs.stat(target).pipe(Effect.orDie)
          const cwd = info.type === "File" ? path.dirname(target) : target
          return yield* ripgrep
            .grep({
              cwd,
              pattern: input.pattern,
              file: info.type === "File" ? path.basename(target) : undefined,
              include: input.include,
              limit: input.limit ?? Number.MAX_SAFE_INTEGER,
            })
            .pipe(
              Effect.map((result) =>
                result.map((match) =>
                  Match.make({
                    ...match,
                    entry: Entry.make({
                      ...match.entry,
                      path: RelativePath.make(path.relative(location.directory, path.resolve(cwd, match.entry.path))),
                    }),
                  }),
                ),
              ),
              Effect.orDie,
            )
        }),
      find: (input) =>
        Effect.gen(function* () {
          if (failed && !running) yield* refresh(0)
          // What was announced before the search: the listing that covers it, at most the one after the listing in progress.
          const round = pending ?? current
          if ((initialized || failed) && round) yield* Deferred.await(round)
          const items =
            input.type === "file"
              ? index.files
              : input.type === "directory"
                ? Array.from(index.directories)
                : [...index.files, ...index.directories]
          return fuzzysort.go(input.query, items, { limit: input.limit ?? 50 }).map((item) => {
            const relative = item.target
            const type = relative.endsWith(path.sep) ? ("directory" as const) : ("file" as const)
            return Entry.make({
              path: RelativePath.make(relative),
              type,
            })
          })
        }),
    })
  }),
)

export const fffLayer = Layer.effect(
  Service,
  Effect.gen(function* () {
    const location = yield* Location.Service
    const result = yield* Effect.try({
      try: () =>
        Fff.create({
          basePath: location.directory,
          aiMode: true,
          disableMmapCache: true,
          disableContentIndexing: true,
        }),
      catch: (cause) => cause,
    }).pipe(
      Effect.catch((error) => Effect.logWarning("failed to initialize fff", { error }).pipe(Effect.as(undefined))),
    )
    if (!result?.ok) {
      if (result) yield* Effect.logWarning("failed to initialize fff", { error: result.error })
      return Service.of({
        find: () => Effect.succeed([]),
        glob: () => Effect.succeed([]),
        grep: () => Effect.succeed([]),
      })
    }
    yield* Effect.addFinalizer(() => Effect.sync(() => result.value.destroy()).pipe(Effect.ignore))
    return Service.of({
      glob: (input) =>
        Effect.sync(() => {
          const prefix = input.path?.replaceAll("\\", "/").replace(/\/$/, "")
          const found = result.value.glob(prefix ? `${prefix}/${input.pattern}` : input.pattern, {
            pageIndex: 0,
            pageSize: input.limit,
          })
          if (!found.ok) throw found.error
          return found.value.items.map((item) =>
            Entry.make({
              path: RelativePath.make(item.relativePath.replaceAll("\\", "/")),
              type: "file",
            }),
          )
        }),
      grep: (input) =>
        Effect.sync(() => {
          const prefix = input.path?.replaceAll("\\", "/").replace(/\/$/, "")
          const found = result.value.grep(
            [prefix ? `${prefix}/**` : undefined, input.include, input.pattern]
              .filter((value) => value !== undefined)
              .join(" "),
            { mode: "regex", pageSize: input.limit, timeBudgetMs: 1_500 },
          )
          if (!found.ok) throw found.error
          return found.value.items.map((match) => {
            const bytes = Buffer.from(match.lineContent)
            return Match.make({
              entry: Entry.make({
                path: RelativePath.make(match.relativePath.replaceAll("\\", "/")),
                type: "file",
              }),
              line: match.lineNumber,
              offset: match.byteOffset,
              text: match.lineContent.length > 2_000 ? match.lineContent.slice(0, 2_000) + "..." : match.lineContent,
              submatches: match.matchRanges.map(([start, end]) => ({
                text: bytes.subarray(start, end).toString("utf8"),
                start,
                end,
              })),
            })
          })
        }),
      find: (input) =>
        Effect.sync(() => {
          const options = { pageIndex: 0, pageSize: input.limit ?? 50 }
          const items = (() => {
            if (input.type === "file") {
              const found = result.value.fileSearch(input.query.trim(), options)
              if (!found.ok) throw found.error
              return found.value.items.map((item, index) => ({
                path: item.relativePath,
                type: "file" as const,
                score: found.value.scores[index]?.total ?? 0,
              }))
            }
            if (input.type === "directory") {
              const found = result.value.directorySearch(input.query.trim(), options)
              if (!found.ok) throw found.error
              return found.value.items.map((item, index) => ({
                path: item.relativePath,
                type: "directory" as const,
                score: found.value.scores[index]?.total ?? 0,
              }))
            }
            const found = result.value.mixedSearch(input.query.trim(), options)
            if (!found.ok) throw found.error
            return found.value.items.map((item, index) => ({
              path: item.item.relativePath,
              type: item.type,
              score: found.value.scores[index]?.total ?? 0,
            }))
          })()
          return items
            .sort((a, b) => b.score - a.score || a.path.length - b.path.length)
            .map((item) => {
              const relative = item.path.replaceAll("\\", "/").replace(/\/$/, "")
              return Entry.make({
                path: RelativePath.make(relative + (item.type === "directory" ? path.sep : "")),
                type: item.type,
              })
            })
        }),
    })
  }),
)

const layer = Layer.unwrap(Effect.sync(() => (Flag.OPENCODE_DISABLE_FFF || !Fff.available() ? ripgrepLayer : fffLayer)))

export const locationLayer = layer

export const node = makeLocationNode({
  service: Service,
  layer,
  deps: [FSUtil.node, Location.node, Ripgrep.node, EventV2.node],
})
