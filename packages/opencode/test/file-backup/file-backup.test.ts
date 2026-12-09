import { describe, expect } from "bun:test"
import { LayerNode } from "@opencode-ai/core/effect/layer-node"
import { CrossSpawnSpawner } from "@opencode-ai/core/cross-spawn-spawner"
import { SessionProjector } from "@opencode-ai/core/session/projector"
import { Global } from "@opencode-ai/core/global"
import { Hash } from "@opencode-ai/core/util/hash"
import { Effect } from "effect"
import fs from "fs/promises"
import path from "path"
import { FileBackup } from "../../src/file-backup"
import { Session } from "../../src/session/session"
import { MessageID, PartID } from "../../src/session/schema"
import { ProviderV2 } from "@opencode-ai/core/provider"
import { ModelV2 } from "@opencode-ai/core/model"
import { provideTmpdirInstance, tmpdirScoped } from "../fixture/fixture"
import { testEffect } from "../lib/effect"

const it = testEffect(
  LayerNode.compile(LayerNode.group([FileBackup.node, Session.node, SessionProjector.node, CrossSpawnSpawner.node])),
)

// Every start of the service removes the old store: this one is started by the test itself.
const bare = testEffect(LayerNode.compile(CrossSpawnSpawner.node))

const root = path.join(Global.Path.data, "file-backup")
const blob = (hash: string) => path.join(root, hash.slice(0, 2), hash)
const exists = (file: string) =>
  Effect.promise(() =>
    fs.access(file).then(
      () => true,
      () => false,
    ),
  )
const DAY = 24 * 60 * 60 * 1000
const CRLF = String.fromCharCode(13, 10)

const entry = (file: string, before: string | null, after: string): FileBackup.Entry => ({ file, before, after })

describe("file backup", () => {
  it.effect("keeps a file under its hash, and puts it back byte for byte", () =>
    Effect.gen(function* () {
      const backups = yield* FileBackup.Service
      const dir = yield* tmpdirScoped()
      const file = path.join(dir, "a.bin")
      const bytes = new Uint8Array([0, 255, 13, 10, 1, 2, 3])
      yield* Effect.promise(() => fs.writeFile(file, bytes))

      const hash = yield* backups.keep(file)

      expect(hash).toBe(Hash.sha256(bytes))
      expect(path.basename(path.dirname(blob(hash!)))).toBe(hash!.slice(0, 2))
      expect(new Uint8Array(yield* Effect.promise(() => fs.readFile(blob(hash!))))).toEqual(bytes)

      yield* Effect.promise(() => fs.writeFile(file, "something else"))
      yield* backups.put(file, hash)
      expect(new Uint8Array(yield* Effect.promise(() => fs.readFile(file)))).toEqual(bytes)
    }),
  )

  it.effect(
    "a path with spaces and non-ASCII characters is kept and put back, and CRLF bytes come back as they were",
    () =>
      Effect.gen(function* () {
        const backups = yield* FileBackup.Service
        const dir = yield* tmpdirScoped()
        const file = path.join(dir, "mia cartella", "città – è già.txt")
        const bytes = new TextEncoder().encode("prima" + CRLF + "seconda" + CRLF + "è ✓" + CRLF)
        yield* Effect.promise(async () => {
          await fs.mkdir(path.dirname(file), { recursive: true })
          await fs.writeFile(file, bytes)
        })

        const hash = yield* backups.keep(file)
        yield* Effect.promise(() => fs.writeFile(file, "changed"))
        yield* backups.put(file, hash)

        expect(new Uint8Array(yield* Effect.promise(() => fs.readFile(file)))).toEqual(bytes)
        expect(yield* backups.current(file)).toBe(hash)
      }),
  )

  it.effect("put leaves no temporary file next to the file, also when it fails", () =>
    Effect.gen(function* () {
      const backups = yield* FileBackup.Service
      const dir = yield* tmpdirScoped()
      const file = path.join(dir, "a.txt")
      yield* Effect.promise(() => fs.writeFile(file, "kept"))
      const hash = yield* backups.keep(file)
      yield* Effect.promise(() => fs.writeFile(file, "changed"))
      yield* backups.put(file, hash)
      expect(yield* Effect.promise(() => fs.readdir(dir))).toEqual(["a.txt"])

      // a folder with that name: the file cannot be put there, and the old state is untouched
      const folder = path.join(dir, "folder")
      yield* Effect.promise(() => fs.mkdir(folder))
      const exit = yield* Effect.exit(backups.put(folder, hash))
      expect(exit._tag).toBe("Failure")
      expect((yield* Effect.promise(() => fs.readdir(dir))).sort()).toEqual(["a.txt", "folder"])
    }),
  )

  it.effect("a file that is not there is null, and putting null removes the file", () =>
    Effect.gen(function* () {
      const backups = yield* FileBackup.Service
      const dir = yield* tmpdirScoped()
      const file = path.join(dir, "nested", "made.txt")

      expect(yield* backups.keep(file)).toBeNull()
      expect(yield* backups.current(file)).toBeNull()

      yield* Effect.promise(() => fs.mkdir(path.dirname(file), { recursive: true }))
      yield* Effect.promise(() => fs.writeFile(file, "x"))
      expect(yield* backups.current(file)).toBe(Hash.sha256(new TextEncoder().encode("x")))
      yield* backups.put(file, null)
      expect(yield* exists(file)).toBe(false)
      yield* backups.put(file, null)
    }),
  )

  it.effect("the same bytes are stored once, and a copy is read back or reported gone", () =>
    Effect.gen(function* () {
      const backups = yield* FileBackup.Service
      const dir = yield* tmpdirScoped()
      const one = path.join(dir, "one.txt")
      const two = path.join(dir, "two.txt")
      yield* Effect.promise(() => Promise.all([fs.writeFile(one, "same"), fs.writeFile(two, "same")]))

      const [first, second] = yield* Effect.all([backups.keep(one), backups.keep(two)], { concurrency: 2 })

      expect(first).toBe(second)
      expect(new TextDecoder().decode(yield* backups.read(first!))).toBe("same")
      expect(yield* backups.read("0".repeat(64))).toBeUndefined()
      const left = yield* Effect.promise(() => fs.readdir(path.dirname(blob(first!))))
      expect(left.filter((name) => name.endsWith(".tmp"))).toEqual([])
    }),
  )

  it.effect("record keeps the file as the tool left it", () =>
    Effect.gen(function* () {
      const backups = yield* FileBackup.Service
      const dir = yield* tmpdirScoped()
      const file = path.join(dir, "a.txt")
      yield* Effect.promise(() => fs.writeFile(file, "before"))
      const before = yield* backups.keep(file)
      yield* Effect.promise(() => fs.writeFile(file, "after"))

      const recorded = yield* backups.record(file, before)

      expect(recorded).toEqual({
        file,
        before: Hash.sha256(new TextEncoder().encode("before")),
        after: Hash.sha256(new TextEncoder().encode("after")),
      })
      expect(new TextDecoder().decode(yield* backups.read(recorded.after))).toBe("after")
    }),
  )

  describe("what the tool parts hold", () => {
    const part = (metadata: Record<string, unknown> | undefined, status: "completed" | "pending" = "completed") =>
      ({
        id: PartID.ascending(),
        messageID: MessageID.ascending(),
        sessionID: "ses_x",
        type: "tool",
        tool: "write",
        callID: "c",
        state:
          status === "pending"
            ? { status, input: {}, raw: "" }
            : { status, input: {}, output: "", title: "", metadata, time: { start: 0, end: 1 } },
      }) as never

    it.effect("entries reads the copies from the parts that carry them, in order", () =>
      Effect.sync(() => {
        const a = entry("/p/a", null, "h1")
        const b = entry("/p/a", "h1", "h2")
        expect(
          FileBackup.entries([
            part({ backup: a }),
            part({ other: true }),
            part(undefined),
            part(undefined, "pending"),
            part({ backup: { file: "/p/x" } }),
            part({ backup: b }),
          ]),
        ).toEqual([a, b])
      }),
    )

    it.effect(
      "changes keeps, for each file, the first before and the last after, and drops a file left as it was",
      () =>
        Effect.sync(() => {
          const changes = FileBackup.changes([
            entry("/p/a", null, "h1"),
            entry("/p/b", "b0", "b1"),
            entry("/p/a", "h1", "h2"),
            entry("/p/b", "b1", "b0"),
            entry("/p/c", "c0", "c1"),
          ])
          expect(changes.map(({ file, before, after, broken }) => ({ file, before, after, broken }))).toEqual([
            { file: "/p/a", before: null, after: "h2", broken: false },
            { file: "/p/c", before: "c0", after: "c1", broken: false },
          ])
        }),
    )

    it.effect("changes orders the entries of a file by their copies: parallel tools take the file in any order", () =>
      Effect.sync(() => {
        // the second tool to run was admitted first to the file but its part comes last
        expect(FileBackup.changes([entry("/p/a", "hB", "hA"), entry("/p/a", "h0", "hB")])).toMatchObject([
          { before: "h0", after: "hA", broken: false },
        ])
        expect(
          FileBackup.changes([entry("/p/a", "h2", "h3"), entry("/p/a", "h1", "h2"), entry("/p/a", "h0", "h1")]),
        ).toMatchObject([{ before: "h0", after: "h3", broken: false }])
        // a file that went round and came back to where it was is not changed
        expect(FileBackup.changes([entry("/p/a", "h1", "h0"), entry("/p/a", "h0", "h1")])).toEqual([])
        expect(
          FileBackup.changes([entry("/p/a", "h0", "h1"), entry("/p/a", "h1", "h0"), entry("/p/a", "h0", "h2")]),
        ).toMatchObject([{ before: "h0", after: "h2", broken: false }])
      }),
    )

    it.effect("changes starts again after a break: someone else changed the file between two tools", () =>
      Effect.sync(() => {
        expect(FileBackup.changes([entry("/p/a", "h0", "h1"), entry("/p/a", "h9", "h2")])).toMatchObject([
          { before: "h9", after: "h2", broken: true },
        ])
        expect(
          FileBackup.changes([entry("/p/a", "h0", "h1"), entry("/p/a", "h9", "h2"), entry("/p/a", "h2", "h3")]),
        ).toMatchObject([{ before: "h9", after: "h3", broken: true }])
      }),
    )

    it.effect("changes takes spellings of one path for one file, and keeps the last one", () =>
      Effect.sync(() => {
        const base = path.resolve("project", "a.ts")
        const spellings =
          process.platform === "win32"
            ? [base, base.replace(/^C:/i, "c:"), base.replaceAll("\\", "/"), path.resolve("project", "x", "..", "a.ts")]
            : [base, path.resolve("project", ".", "a.ts"), path.resolve("project", "x", "..", "a.ts")]
        const list = spellings.map((file, at) => entry(file, `h${at}`, `h${at + 1}`))
        const found = FileBackup.changes(list)
        expect(found).toHaveLength(1)
        expect(found[0]).toMatchObject({ file: spellings.at(-1), before: "h0", after: `h${spellings.length}` })
      }),
    )

    it.effect("shown gives a path from the project folder, or the whole path outside it", () =>
      Effect.sync(() => {
        const project = path.resolve("project")
        expect(FileBackup.shown(project, path.join(project, "src", "a.ts"))).toBe("src/a.ts")
        const outside = path.resolve("elsewhere", "b.ts")
        expect(FileBackup.shown(project, outside)).toBe(outside)
      }),
    )
  })

  describe("the sweep", () => {
    const keepText = (backups: FileBackup.Interface, dir: string, text: string) =>
      Effect.gen(function* () {
        const file = path.join(dir, `${Math.random()}.txt`)
        yield* Effect.promise(() => fs.writeFile(file, text))
        return (yield* backups.keep(file))!
      })
    const age = (hash: string, ms: number) =>
      Effect.promise(() => fs.utimes(blob(hash), new Date(Date.now() - ms), new Date(Date.now() - ms)))

    it.live("removes the copies no stored tool part names that are more than a day old, and only those", () =>
      provideTmpdirInstance((dir) =>
        Effect.gen(function* () {
          const backups = yield* FileBackup.Service
          const sessions = yield* Session.Service
          const [named, forgotten, young, after] = yield* Effect.all(
            ["named", "forgotten", "young", "after"].map((text) => keepText(backups, dir, `${text} ${Math.random()}`)),
          )
          yield* Effect.all([age(named, 2 * DAY), age(forgotten, 2 * DAY), age(after, 2 * DAY)])
          const stale = path.join(path.dirname(blob(forgotten)), `${"f".repeat(64)}.x.tmp`)
          yield* Effect.promise(() => fs.writeFile(stale, "left by a crash"))
          yield* Effect.promise(() => fs.utimes(stale, new Date(Date.now() - 2 * DAY), new Date(Date.now() - 2 * DAY)))

          const info = yield* sessions.create({})
          const message = yield* sessions.updateMessage({
            id: MessageID.ascending(),
            role: "user" as const,
            sessionID: info.id,
            agent: "default",
            model: { providerID: ProviderV2.ID.make("openai"), modelID: ModelV2.ID.make("gpt-4") },
            time: { created: Date.now() },
          })
          yield* sessions.updatePart({
            id: PartID.ascending(),
            messageID: message.id,
            sessionID: info.id,
            type: "tool" as const,
            tool: "write",
            callID: "call-1",
            state: {
              status: "completed" as const,
              input: {},
              output: "",
              title: "",
              metadata: { backup: entry(path.join(dir, "f.txt"), named, after) },
              time: { start: 0, end: 1 },
            },
          })

          yield* backups.sweep()

          expect(yield* exists(blob(named))).toBe(true)
          expect(yield* exists(blob(after))).toBe(true)
          expect(yield* exists(blob(young))).toBe(true)
          expect(yield* exists(blob(forgotten))).toBe(false)
          expect(yield* exists(stale)).toBe(false)
        }),
      ),
    )

    it.effect("a copy asked for again after it grew old is not removed", () =>
      Effect.gen(function* () {
        const backups = yield* FileBackup.Service
        const dir = yield* tmpdirScoped()
        const file = path.join(dir, "again.txt")
        yield* Effect.promise(() => fs.writeFile(file, `again ${Math.random()}`))
        const hash = (yield* backups.keep(file))!
        yield* age(hash, 3 * DAY)

        yield* backups.keep(file)
        yield* backups.sweep()

        expect(yield* exists(blob(hash))).toBe(true)
      }),
    )
  })

  bare.live("at start the old snapshot store is removed, and its absence is no error", () =>
    Effect.gen(function* () {
      const store = path.join(Global.Path.data, "snapshot", "project", "tree", "objects", "ab")
      yield* Effect.promise(async () => {
        await fs.mkdir(store, { recursive: true })
        const object = path.join(store, "cdef")
        await fs.writeFile(object, "git object")
        await fs.chmod(object, 0o444)
      })

      const started = Effect.gen(function* () {
        for (let i = 0; i < 100; i++) {
          if (!(yield* exists(path.join(Global.Path.data, "snapshot")))) return true
          yield* Effect.sleep("50 millis")
        }
        return false
      }).pipe(Effect.provide(LayerNode.compile(FileBackup.node)))
      expect(yield* started).toBe(true)

      // a second start finds nothing to remove
      yield* Effect.sleep("100 millis").pipe(Effect.provide(LayerNode.compile(FileBackup.node)))
      expect(yield* exists(path.join(Global.Path.data, "snapshot"))).toBe(false)
    }),
  )
})
