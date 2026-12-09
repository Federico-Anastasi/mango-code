import { $ } from "bun"
import { describe, expect } from "bun:test"
import fs from "fs/promises"
import path from "path"
import { Deferred, Effect, Exit, Fiber, Layer, Schedule, Stream } from "effect"
import { AppNodeBuilder } from "@opencode-ai/core/effect/app-node-builder"
import { LayerNode } from "@opencode-ai/core/effect/layer-node"
import { EventV2 } from "@opencode-ai/core/event"
import { FSUtil } from "@opencode-ai/core/fs-util"
import { FileSystemSearch } from "@opencode-ai/core/filesystem/search"
import { Watcher } from "@opencode-ai/core/filesystem/watcher"
import { Location } from "@opencode-ai/core/location"
import { Ignore } from "@opencode-ai/core/filesystem/ignore"
import { Config } from "@opencode-ai/core/config"
import { Git } from "@opencode-ai/core/git"
import { Ripgrep } from "@opencode-ai/core/ripgrep"
import { AbsolutePath, RelativePath } from "@opencode-ai/core/schema"
import { Entry } from "@opencode-ai/schema/filesystem"
import { location } from "../fixture/location"
import { tmpdir } from "../fixture/tmpdir"
import { testEffect } from "../lib/effect"

const it = testEffect(Layer.empty)

const configLayer = Layer.succeed(Config.Service, Config.Service.of({ entries: () => Effect.succeed([]) }))

// The search service as the agent builds it for a folder, with the folder watcher beside it.
function withIndex<A, E, R>(
  f: (directory: string, events: EventV2.Interface) => Effect.Effect<A, E, R>,
  options: { git: boolean },
) {
  return Effect.acquireRelease(
    Effect.promise(async () => {
      const tmp = await tmpdir()
      if (options.git) {
        await $`git init`.cwd(tmp.path).quiet()
        await $`git config core.fsmonitor false`.cwd(tmp.path).quiet()
      }
      return tmp
    }),
    (tmp) => Effect.promise(() => tmp[Symbol.asyncDispose]()),
  ).pipe(
    Effect.flatMap((tmp) => {
      const vcs = options.git
        ? { type: "git" as const, store: AbsolutePath.make(path.join(tmp.path, ".git")) }
        : undefined
      const locationLayer = Layer.succeed(
        Location.Service,
        Location.Service.of(location({ directory: AbsolutePath.make(tmp.path) }, { vcs })),
      )
      const layer = Layer.mergeAll(
        FileSystemSearch.ripgrepLayer,
        AppNodeBuilder.build(Watcher.node, [
          [Config.node, configLayer],
          [Location.node, locationLayer],
        ]),
      ).pipe(
        Layer.provideMerge(AppNodeBuilder.build(LayerNode.group([FSUtil.node, EventV2.node, Ripgrep.node, Git.node]))),
        Layer.provideMerge(locationLayer),
      )
      return Effect.gen(function* () {
        yield* FileSystemSearch.Service
        return yield* f(tmp.path, yield* EventV2.Service)
      }).pipe(Effect.provide(layer))
    }),
  )
}

const find = (query: string, type: "file" | "directory" = "file") =>
  FileSystemSearch.Service.use((search) => search.find({ query, type, limit: 20 })).pipe(
    Effect.map((entries) => entries.map((entry) => entry.path as string)),
  )

const eventually = <R>(check: Effect.Effect<boolean, never, R>, message: string) =>
  check.pipe(
    Effect.repeat({ until: (done) => done, schedule: Schedule.spaced("50 millis") }),
    Effect.timeoutOrElse({ duration: "10 seconds", orElse: () => Effect.fail(new Error(message)) }),
  )

const write = (file: string) =>
  Effect.promise(() => fs.mkdir(path.dirname(file), { recursive: true }).then(() => fs.writeFile(file, "x")))

// Waits for the first listing, so the changes of a test are changes and not part of it. The marker is announced: the first
// listing may have passed the folder before it was written.
const listed = (directory: string, events: EventV2.Interface) => {
  const file = path.join(directory, "marker.md")
  return write(file).pipe(
    Effect.andThen(events.publish(Watcher.Event.Updated, { file, event: "add" })),
    Effect.andThen(eventually(find("marker").pipe(Effect.map((paths) => paths.length > 0)), "first listing")),
  )
}

// The folder watcher subscribes a moment after the layer is built: files written until it reports one show it listens.
const watching = (directory: string, events: EventV2.Interface) =>
  Effect.gen(function* () {
    const seen = yield* Deferred.make<void>()
    yield* events.subscribe(Watcher.Event.Updated).pipe(
      Stream.runForEach((event) =>
        event.data.file.includes("sentinel") ? Deferred.succeed(seen, undefined) : Effect.void,
      ),
      Effect.forkScoped,
    )
    yield* Effect.yieldNow
    yield* eventually(
      write(path.join(directory, `sentinel-${Math.random()}.txt`)).pipe(
        Effect.andThen(Effect.sleep("200 millis")),
        Effect.andThen(Deferred.isDone(seen)),
      ),
      "the watcher is not listening",
    )
  })

describe("file search index", () => {
  it.live("a file the agent wrote is found once the write is announced, and gone once it is removed", () =>
    withIndex(
      (directory, events) =>
        Effect.gen(function* () {
          yield* listed(directory, events)
          expect(yield* find("cena")).toEqual([])

          const file = path.join(directory, "cena-di-pesce.md")
          yield* write(file)
          yield* events.publish(Watcher.Event.Updated, { file, event: "add" })
          expect(yield* find("cena")).toEqual(["cena-di-pesce.md"])

          yield* Effect.promise(() => fs.rm(file))
          yield* events.publish(Watcher.Event.Updated, { file, event: "unlink" })
          expect(yield* find("cena")).toEqual([])
        }),
      { git: false },
    ),
  )

  it.live("a file in a folder the folder watcher ignores is not in the index", () =>
    withIndex(
      (directory, events) =>
        Effect.gen(function* () {
          yield* listed(directory, events)
          for (const name of ["bin/avvia.sh", "build/uscita.js", "note/tmp/bozza.md", "registro.log", "script/avvio.sh"]) {
            const file = path.join(directory, name)
            yield* write(file)
            yield* events.publish(Watcher.Event.Updated, { file, event: "add" })
          }
          expect(yield* find("avvio")).toEqual(["script/avvio.sh"])
          for (const query of ["avvia.sh", "uscita", "bozza", "registro"]) expect(yield* find(query)).toEqual([])
        }),
      { git: false },
    ),
  )

  it.live("a file created in a new folder is found together with its folders", () =>
    withIndex(
      (directory, events) =>
        Effect.gen(function* () {
          yield* listed(directory, events)

          const file = path.join(directory, "ricette", "primi", "risotto.md")
          yield* write(file)
          yield* events.publish(Watcher.Event.Updated, { file, event: "add" })
          expect(yield* find("risotto")).toEqual(["ricette/primi/risotto.md"])
          expect(yield* find("primi", "directory")).toEqual([`ricette/primi${path.sep}`])
        }),
      { git: false },
    ),
  )

  it.live("a file changed from outside is found by the folder watcher, with no announcement", () =>
    withIndex(
      (directory, events) =>
        Effect.gen(function* () {
          yield* listed(directory, events)
          yield* watching(directory, events)

          // The watcher merges what happens within a few tenths of a second: a change right after the sentinel, or a file
          // made and removed at once, would never be reported.
          yield* Effect.sleep("500 millis")
          const file = path.join(directory, "forme.png")
          yield* write(file)
          yield* eventually(
            find("forme.png").pipe(Effect.map((paths) => paths.includes("forme.png"))),
            "forme.png was not found",
          )

          yield* Effect.sleep("500 millis")
          yield* Effect.promise(() => fs.rm(file))
          yield* eventually(
            find("forme.png").pipe(Effect.map((paths) => paths.length === 0)),
            "forme.png is still found",
          )
        }),
      { git: true },
    ),
  )
})

// A ripgrep whose listings the test lets end one at a time (`hold`), and that fails the next `failures` of them.
function gatedRipgrep(files: string[]) {
  const listings: Deferred.Deferred<void>[] = []
  const control = { hold: true, failures: 0, defects: 0, exclude: [] as readonly string[] }
  const service = Ripgrep.Service.of({
    find: (input) =>
      Effect.gen(function* () {
        const gate = Deferred.makeUnsafe<void>()
        listings.push(gate)
        control.exclude = input.exclude ?? []
        if (control.hold) yield* Deferred.await(gate)
        if (control.defects > 0) {
          control.defects -= 1
          return yield* Effect.die("the ripgrep binary cannot be read")
        }
        if (control.failures > 0) {
          control.failures -= 1
          return yield* Effect.fail(new Ripgrep.Error({ message: "the listing failed" }))
        }
        const entries = files.map((file) => Entry.make({ path: RelativePath.make(file), type: "file" }))
        yield* Effect.forEach(entries, (entry) => input.onEntry?.(entry) ?? Effect.void)
        return entries
      }),
    glob: () => Effect.die("not used"),
    grep: () => Effect.die("not used"),
  })
  return { service, listings, control, open: (n: number) => Deferred.doneUnsafe(listings[n], Exit.void) }
}

// The search service of a folder on the gated ripgrep, without the folder watcher: the test announces the changes itself.
function withGatedIndex<A, E, R>(
  rg: ReturnType<typeof gatedRipgrep>,
  f: (announce: (name: string, event?: "add" | "change" | "unlink") => Effect.Effect<void>) => Effect.Effect<A, E, R>,
) {
  return Effect.acquireRelease(
    Effect.promise(() => tmpdir()),
    (tmp) => Effect.promise(() => tmp[Symbol.asyncDispose]()),
  ).pipe(
    Effect.flatMap((tmp) => {
      const locationLayer = Layer.succeed(
        Location.Service,
        Location.Service.of(location({ directory: AbsolutePath.make(tmp.path) })),
      )
      const layer = FileSystemSearch.ripgrepLayer.pipe(
        Layer.provideMerge(Layer.succeed(Ripgrep.Service, rg.service)),
        Layer.provideMerge(AppNodeBuilder.build(LayerNode.group([FSUtil.node, EventV2.node]))),
        Layer.provideMerge(locationLayer),
      )
      return Effect.gen(function* () {
        yield* FileSystemSearch.Service
        const events = yield* EventV2.Service
        const announce = (name: string, event: "add" | "change" | "unlink" = "add") =>
          events.publish(Watcher.Event.Updated, { file: path.join(tmp.path, name), event }).pipe(Effect.asVoid)
        return yield* f(announce)
      }).pipe(Effect.provide(layer))
    }),
  )
}

describe("file search index rounds", () => {
  it.live("a search waits for the listing that covers the changes announced before it, not for later ones", () => {
    const rg = gatedRipgrep(["primo.md"])
    return withGatedIndex(rg, (announce) =>
      Effect.gen(function* () {
        yield* eventually(Effect.sync(() => rg.listings.length === 1), "the first listing did not start")
        rg.open(0)
        yield* eventually(find("primo").pipe(Effect.map((paths) => paths.length === 1)), "the first listing did not end")

        yield* announce("a.md")
        const search = yield* Effect.forkChild(find("primo"))
        yield* eventually(Effect.sync(() => rg.listings.length === 2), "the change was not listed")
        yield* announce("b.md")
        rg.open(1)
        const found = yield* Fiber.join(search).pipe(
          Effect.timeoutOrElse({
            duration: "3 seconds",
            orElse: () => Effect.fail(new Error("the search waited for the listing of a later change")),
          }),
        )
        expect(found).toEqual(["primo.md"])

        yield* eventually(Effect.sync(() => rg.listings.length === 3), "the later change was not listed")
        rg.open(2)
      }),
    )
  })

  it.live("changes announced in the pause before a listing are covered by it, with no listing after", () => {
    const rg = gatedRipgrep(["primo.md"])
    rg.control.hold = false
    return withGatedIndex(rg, (announce) =>
      Effect.gen(function* () {
        yield* eventually(find("primo").pipe(Effect.map((paths) => paths.length === 1)), "the first listing did not end")
        yield* announce("a.md")
        yield* Effect.sleep("50 millis")
        yield* announce("b.md")
        yield* find("primo")
        yield* Effect.sleep("600 millis")
        expect(rg.listings.length).toBe(2)
      }),
    )
  })

  it.live("a change announced twice, the second while the listing that covers the first runs, is listed once", () => {
    const rg = gatedRipgrep(["primo.md"])
    return withGatedIndex(rg, (announce) =>
      Effect.gen(function* () {
        yield* eventually(Effect.sync(() => rg.listings.length === 1), "the first listing did not start")
        rg.open(0)
        yield* eventually(find("primo").pipe(Effect.map((paths) => paths.length === 1)), "the first listing did not end")

        yield* announce("a.md")
        yield* eventually(Effect.sync(() => rg.listings.length === 2), "the change was not listed")
        yield* announce("a.md")
        yield* announce("a.md", "change")
        rg.open(1)
        yield* Effect.sleep("600 millis")
        expect(rg.listings.length).toBe(2)
      }),
    )
  })

  it.live("an announcement of what the index lists, or of what it does not list, makes no listing", () => {
    const rg = gatedRipgrep(["primo.md", "cartella/secondo.md"])
    rg.control.hold = false
    return withGatedIndex(rg, (announce) =>
      Effect.gen(function* () {
        yield* eventually(find("primo").pipe(Effect.map((paths) => paths.length === 1)), "the first listing did not end")
        yield* announce("primo.md")
        yield* announce("primo.md", "change")
        yield* announce("cartella", "change")
        yield* announce("sconosciuto.md", "unlink")
        yield* Effect.sleep("600 millis")
        expect(rg.listings.length).toBe(1)

        yield* announce("primo.md", "unlink")
        yield* Effect.sleep("600 millis")
        expect(rg.listings.length).toBe(2)
        yield* announce("cartella", "unlink")
        yield* Effect.sleep("600 millis")
        expect(rg.listings.length).toBe(3)
      }),
    )
  })

  it.live("a listing that failed is made again by the next search", () => {
    const rg = gatedRipgrep(["primo.md"])
    rg.control.hold = false
    rg.control.failures = 1
    return withGatedIndex(rg, () =>
      Effect.gen(function* () {
        yield* eventually(Effect.sync(() => rg.listings.length === 1), "the first listing did not start")
        yield* Effect.sleep("100 millis")
        expect(yield* find("primo")).toEqual(["primo.md"])
        expect(rg.listings.length).toBe(2)
      }),
    )
  })

  it.live("the listing is told to leave out where the folder watcher does not look", () => {
    const rg = gatedRipgrep(["primo.md"])
    rg.control.hold = false
    return withGatedIndex(rg, () =>
      Effect.gen(function* () {
        yield* eventually(find("primo").pipe(Effect.map((paths) => paths.length === 1)), "the first listing did not end")
        expect(rg.control.exclude).toEqual(Ignore.GLOBS)
      }),
    )
  })

  it.live("a search made while a listing runs, with no change after it, waits for that listing", () => {
    const rg = gatedRipgrep(["primo.md"])
    return withGatedIndex(rg, (announce) =>
      Effect.gen(function* () {
        yield* eventually(Effect.sync(() => rg.listings.length === 1), "the first listing did not start")
        rg.open(0)
        yield* eventually(find("primo").pipe(Effect.map((paths) => paths.length === 1)), "the first listing did not end")
        yield* announce("a.md")
        yield* eventually(Effect.sync(() => rg.listings.length === 2), "the change was not listed")
        const search = yield* Effect.forkChild(find("primo"))
        yield* Effect.sleep("200 millis")
        expect(search.pollUnsafe()).toBeUndefined()
        rg.open(1)
        expect(yield* Fiber.join(search)).toEqual(["primo.md"])
      }),
    )
  })

  it.live("a listing that ends with a defect is made again by the next search, and the rounds go on", () => {
    const rg = gatedRipgrep(["primo.md"])
    rg.control.hold = false
    rg.control.defects = 1
    return withGatedIndex(rg, (announce) =>
      Effect.gen(function* () {
        yield* eventually(Effect.sync(() => rg.listings.length === 1), "the first listing did not start")
        yield* Effect.sleep("100 millis")
        expect(yield* find("primo")).toEqual(["primo.md"])
        yield* announce("a.md")
        yield* find("primo")
        expect(rg.listings.length).toBe(3)
      }),
    )
  })
})
