import { afterEach, describe, expect } from "bun:test"
import { Config } from "@opencode-ai/core/config"
import { AppNodeBuilder } from "@opencode-ai/core/effect/app-node-builder"
import { LayerNode } from "@opencode-ai/core/effect/layer-node"
import { EventV2 } from "@opencode-ai/core/event"
import { CrossSpawnSpawner } from "@opencode-ai/core/cross-spawn-spawner"
import { FileSystemSearch } from "@opencode-ai/core/filesystem/search"
import { Watcher } from "@opencode-ai/core/filesystem/watcher"
import { FSUtil } from "@opencode-ai/core/fs-util"
import { Git } from "@opencode-ai/core/git"
import { Location } from "@opencode-ai/core/location"
import { Project } from "@opencode-ai/core/project"
import { Ripgrep } from "@opencode-ai/core/ripgrep"
import { AbsolutePath } from "@opencode-ai/core/schema"
import { Deferred, Effect, Fiber, Layer, Schedule } from "effect"
import path from "path"
import { Agent } from "../../src/agent/agent"
import { EventV2Bridge } from "../../src/event-v2-bridge"
import { Format } from "../../src/format"
import { FileBackup } from "../../src/file-backup"
import { SessionID, MessageID } from "../../src/session/schema"
import { Truncate } from "@/tool/truncate"
import { WriteTool } from "../../src/tool/write"
import { disposeAllInstances, TestInstance } from "../fixture/fixture"
import { testEffect } from "../lib/effect"

const ctx = {
  sessionID: SessionID.make("ses_test-write-index"),
  messageID: MessageID.make("msg_test"),
  callID: "",
  agent: "build",
  abort: AbortSignal.any([]),
  messages: [],
  metadata: () => Effect.void,
  ask: () => Effect.void,
}

afterEach(async () => {
  await disposeAllInstances()
})

const it = testEffect(
  LayerNode.compile(
    LayerNode.group([
      FSUtil.node,
      EventV2.node,
      EventV2Bridge.node,
      Format.node,
      CrossSpawnSpawner.node,
      Truncate.node,
      Agent.node,
      Ripgrep.node,
      Git.node,
      FileBackup.node,
    ]),
  ),
)

const eventually = <R>(check: Effect.Effect<boolean, never, R>, message: string) =>
  check.pipe(
    Effect.repeat({ until: (done) => done, schedule: Schedule.spaced("25 millis") }),
    Effect.timeoutOrElse({ duration: "10 seconds", orElse: () => Effect.fail(new Error(message)) }),
  )

const find = (query: string) =>
  FileSystemSearch.Service.use((search) => search.find({ query, type: "file", limit: 20 })).pipe(
    Effect.map((entries) => entries.map((entry) => entry.path as string)),
  )

// The file search of the folder of the test instance, as the agent builds it with the folder watcher beside it, over a ripgrep
// that counts its listings and can hold the next one until the test lets it end. Runs `f` with the first listing done and the
// folder watcher listening.
const withSearch = <A, E, R>(
  f: (control: { listings: number; gate: Deferred.Deferred<void> | undefined }, directory: string) => Effect.Effect<A, E, R>,
) =>
  Effect.gen(function* () {
    const test = yield* TestInstance
    const real = yield* Ripgrep.Service
    const control = { listings: 0, gate: undefined as Deferred.Deferred<void> | undefined }
    const counting = Layer.succeed(
      Ripgrep.Service,
      Ripgrep.Service.of({
        ...real,
        find: (input) =>
          Effect.suspend(() => {
            control.listings += 1
            const gate = control.gate
            control.gate = undefined
            return (gate ? Deferred.await(gate) : Effect.void).pipe(Effect.andThen(real.find(input)))
          }),
      }),
    )
    const directory = AbsolutePath.make(test.directory)
    const locationLayer = Layer.succeed(
      Location.Service,
      Location.Service.of({
        directory,
        workspaceID: undefined,
        project: { id: Project.ID.global, directory },
        vcs: { type: "git", store: AbsolutePath.make(path.join(test.directory, ".git")) },
      }),
    )
    const config = Layer.succeed(Config.Service, Config.Service.of({ entries: () => Effect.succeed([]) }))
    const layer = Layer.mergeAll(
      FileSystemSearch.ripgrepLayer,
      AppNodeBuilder.build(Watcher.node, [
        [Config.node, config],
        [Location.node, locationLayer],
      ]),
    ).pipe(
      Layer.provideMerge(counting),
      Layer.provideMerge(Layer.succeed(FSUtil.Service, yield* FSUtil.Service)),
      Layer.provideMerge(Layer.succeed(EventV2.Service, yield* EventV2.Service)),
      Layer.provideMerge(Layer.succeed(Git.Service, yield* Git.Service)),
      Layer.provideMerge(locationLayer),
    )
    return yield* Effect.gen(function* () {
      yield* FileSystemSearch.Service
      // A file written outside the tool is reported by the folder watcher alone: found, it listens.
      let sentinel = 0
      yield* eventually(
        Effect.gen(function* () {
          sentinel += 1
          yield* Effect.promise(() => Bun.write(path.join(test.directory, `sentinella-${sentinel}.txt`), "x"))
          yield* Effect.sleep("300 millis")
          return (yield* find(`sentinella-${sentinel}`)).length > 0
        }),
        "the folder watcher is not listening",
      )
      yield* Effect.sleep("700 millis")
      return yield* f(control, test.directory)
    }).pipe(Effect.provide(layer))
  })

describe("tool.write and the file search index", () => {
  it.instance(
    "a file the write tool creates is listed once, also when the tool announces it after the folder watcher reported it",
    () =>
      withSearch((control, directory) =>
        Effect.gen(function* () {
          const events = yield* EventV2.Service
          const formatted = yield* Deferred.make<void>()
          const slowFormat = Format.Service.of({
            ...(yield* Format.Service),
            file: () => Deferred.await(formatted).pipe(Effect.as(false)),
          })
          const write = yield* (yield* WriteTool.pipe(Effect.provideService(Format.Service, slowFormat))).init()

          const file = path.join(directory, "cena-di-pesce.md")
          const seen: string[] = []
          const unsubscribe = yield* events.listen((event) => {
            if (event.type === Watcher.Event.Updated.type && (event.data as { file: string }).file === file)
              seen.push((event.data as { event: string }).event)
            return Effect.void
          })
          const before = control.listings
          // The tool writes the file, and the formatter takes its time before the tool announces the write: the folder watcher has
          // reported it, and its listing has begun, by then.
          const listing = yield* Deferred.make<void>()
          control.gate = listing
          const tool = yield* Effect.forkChild(write.execute({ filePath: file, content: "pesce" }, ctx))
          yield* eventually(
            Effect.sync(() => control.listings === before + 1 && seen.length > 0),
            "the folder watcher did not report the write",
          )
          yield* Deferred.succeed(formatted, undefined)
          yield* Fiber.join(tool)
          yield* Deferred.succeed(listing, undefined)
          expect(yield* find("cena")).toEqual(["cena-di-pesce.md"])

          yield* Effect.sleep("800 millis")
          yield* unsubscribe
          expect(seen.length).toBeGreaterThanOrEqual(2)
          expect(control.listings - before).toBe(1)
        }),
      ),
    { git: true },
    30_000,
  )
})
