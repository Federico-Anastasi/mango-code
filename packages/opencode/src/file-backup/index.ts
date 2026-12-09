import { LayerNode } from "@opencode-ai/core/effect/layer-node"
import { Cause, Context, Duration, Effect, Layer, Schedule, Schema } from "effect"
import { sql } from "drizzle-orm"
import path from "path"
import { randomUUID } from "crypto"
import { FSUtil } from "@opencode-ai/core/fs-util"
import { Hash } from "@opencode-ai/core/util/hash"
import { Global } from "@opencode-ai/core/global"
import { Database } from "@opencode-ai/core/database/database"
import type { SessionV1 } from "@opencode-ai/core/v1/session"

/** What a tool did to one file: the hash of its bytes before (`null`: it did not exist) and after. */
export const Entry = Schema.Struct({
  file: Schema.String,
  before: Schema.NullOr(Schema.String),
  after: Schema.String,
})
export type Entry = typeof Entry.Type

export interface Change {
  /** The file as the last tool of the range spelled it. */
  readonly file: string
  /** The bytes the file had before the first tool of the range changed it; `null`: it did not exist. */
  readonly before: string | null
  /** The bytes the last tool of the range left. */
  readonly after: string
  /** Someone else changed the file between two tools of the range: `before` is then the bytes they left, not the file's first state. */
  readonly broken: boolean
}

const ROOT = path.join(Global.Path.data, "file-backup")
const OLD_STORE = path.join(Global.Path.data, "snapshot")
const MIN_AGE = Duration.toMillis(Duration.days(1))
const HASH = /^[0-9a-f]{64}$/

const blobPath = (hash: string) => path.join(ROOT, hash.slice(0, 2), hash)

const isEntry = Schema.is(Entry)

/** The copies the tool parts of a conversation carry, in the order the tools ran. */
export function entries(parts: readonly SessionV1.Part[]): Entry[] {
  return parts.flatMap((part) => {
    if (part.type !== "tool") return []
    const backup = "metadata" in part.state ? part.state.metadata?.backup : undefined
    return isEntry(backup) ? [backup] : []
  })
}

const identity = (file: string) =>
  process.platform === "win32" ? path.resolve(file).toLowerCase() : path.resolve(file)

/** The entries of one file as runs of tools whose copies link up (what one left is what the next found), in the order they ran. */
function runs(group: readonly Entry[]) {
  const rest = [...group]
  const result: Entry[][] = []
  while (rest.length) {
    // The first of a run is the entry that found the file as no other entry left it; in a loop, the first that ran.
    const head = rest.findIndex((item, at) => !rest.some((other, from) => from !== at && other.after === item.before))
    const run = rest.splice(Math.max(head, 0), 1)
    let next = rest.findIndex((item) => item.before === run[0].after)
    while (next >= 0) {
      run.push(...rest.splice(next, 1))
      next = rest.findIndex((item) => item.before === run.at(-1)!.after)
    }
    result.push(run)
  }
  return result
}

/**
 * Per file: how it was before the tools of the range and how the last one left it. A file left as it was is not there.
 * Parallel tools take the file in any order, so the entries are ordered by their copies, not by their parts; where they do
 * not link, someone else changed the file between two tools and the change starts after that.
 */
export function changes(list: readonly Entry[]): Change[] {
  const files = new Map<string, Entry[]>()
  for (const item of list) files.set(identity(item.file), [...(files.get(identity(item.file)) ?? []), item])
  return [...files.values()].flatMap((group) => {
    const all = runs(group)
    const last = all.at(-1)!
    const before = last[0].before
    const final = last.at(-1)!
    return before === final.after ? [] : [{ file: final.file, before, after: final.after, broken: all.length > 1 }]
  })
}

/** A file as the interface shows it: from the project folder when it is inside, whole when it is not. */
export function shown(directory: string, file: string) {
  const relative = path.relative(directory, file)
  return relative.startsWith("..") || path.isAbsolute(relative) ? file : relative.replaceAll("\\", "/")
}

export interface Interface {
  /** Keeps the file as it is, just before a tool changes it: its hash, or `null` when there is no file. */
  readonly keep: (file: string) => Effect.Effect<string | null>
  /** Keeps the file as the tool left it. The entry goes into the metadata of the tool's part. */
  readonly record: (file: string, before: string | null) => Effect.Effect<Entry>
  /** The hash of the file as it is now, without keeping it; `null`: there is no file. */
  readonly current: (file: string) => Effect.Effect<string | null>
  /** The bytes of a copy; `undefined` when it is gone. */
  readonly read: (hash: string) => Effect.Effect<Uint8Array | undefined>
  /** Puts a copy back in the file, whole or not at all; `null` removes the file. */
  readonly put: (file: string, hash: string | null) => Effect.Effect<void>
  /** Removes the copies that no stored tool part names and that are more than a day old. */
  readonly sweep: () => Effect.Effect<void>
}

export class Service extends Context.Service<Service, Interface>()("@opencode/FileBackup") {}

const layer: Layer.Layer<Service, never, FSUtil.Service | Database.Service> = Layer.effect(
  Service,
  Effect.gen(function* () {
    const fs = yield* FSUtil.Service
    const { db } = yield* Database.Service

    const bytesOf = (file: string) =>
      fs.readFile(file).pipe(
        Effect.catchReason("PlatformError", "NotFound", () => Effect.succeed(undefined)),
        Effect.orDie,
      )

    const store = Effect.fn("FileBackup.store")(function* (bytes: Uint8Array) {
      const hash = Hash.sha256(bytes)
      const target = blobPath(hash)
      if (yield* fs.existsSafe(target)) {
        // A copy as old as the sweep's limit may be waiting to be removed: it is wanted again.
        const now = new Date()
        yield* fs.utimes(target, now, now).pipe(Effect.ignore)
        return hash
      }
      const temporary = `${target}.${randomUUID()}.tmp`
      yield* fs.writeWithDirs(temporary, bytes).pipe(Effect.orDie)
      yield* fs.rename(temporary, target).pipe(
        // Another turn stored the same bytes a moment ago: the copy is there.
        Effect.catch((error) =>
          fs
            .existsSafe(target)
            .pipe(Effect.flatMap((there) => (there ? fs.remove(temporary, { force: true }) : Effect.fail(error)))),
        ),
        Effect.orDie,
      )
      return hash
    })

    const keep = Effect.fn("FileBackup.keep")(function* (file: string) {
      const bytes = yield* bytesOf(file)
      return bytes ? yield* store(bytes) : null
    })

    const record = Effect.fn("FileBackup.record")(function* (file: string, before: string | null) {
      const bytes = yield* bytesOf(file)
      if (!bytes) return yield* Effect.die(new Error(`${file} is not there after the tool wrote it`))
      return { file, before, after: yield* store(bytes) } satisfies Entry
    })

    const current = Effect.fn("FileBackup.current")(function* (file: string) {
      const bytes = yield* bytesOf(file)
      return bytes ? Hash.sha256(bytes) : null
    })

    const read = Effect.fn("FileBackup.read")(function* (hash: string) {
      return yield* fs.readFile(blobPath(hash)).pipe(
        Effect.catchReason("PlatformError", "NotFound", () => Effect.succeed(undefined)),
        Effect.orDie,
      )
    })

    const put = Effect.fn("FileBackup.put")(function* (file: string, hash: string | null) {
      if (hash === null) return yield* fs.remove(file, { force: true }).pipe(Effect.orDie)
      const bytes = yield* read(hash)
      if (!bytes) return yield* Effect.die(new Error(`the copy ${hash} of ${file} is gone`))
      const temporary = `${file}.${randomUUID()}.tmp`
      const mode = yield* fs.stat(file).pipe(
        Effect.map((info) => info.mode & 0o777),
        Effect.orElseSucceed(() => undefined),
      )
      yield* fs.writeWithDirs(temporary, bytes, mode).pipe(
        Effect.andThen(fs.rename(temporary, file)),
        Effect.onError(() => fs.remove(temporary, { force: true }).pipe(Effect.ignore)),
        Effect.orDie,
      )
    })

    const sweep = Effect.fn("FileBackup.sweep")(function* () {
      const rows = yield* db
        .all<{
          before: string | null
          after: string | null
        }>(
          sql`SELECT json_extract(data, '$.state.metadata.backup.before') AS before, json_extract(data, '$.state.metadata.backup.after') AS after FROM part WHERE data LIKE '%"backup"%' AND json_extract(data, '$.state.metadata.backup') IS NOT NULL`,
        )
        .pipe(Effect.orDie)
      const named = new Set(rows.flatMap((row) => [row.before, row.after]))
      const folders = yield* fs.readDirectory(ROOT).pipe(Effect.catch(() => Effect.succeed([] as string[])))
      const now = Date.now()
      yield* Effect.forEach(
        folders,
        (folder) =>
          Effect.gen(function* () {
            const names = yield* fs.readDirectory(path.join(ROOT, folder))
            yield* Effect.forEach(names, (name) =>
              Effect.gen(function* () {
                if (HASH.test(name) && named.has(name)) return
                const file = path.join(ROOT, folder, name)
                const info = yield* fs.stat(file)
                const modified = info.mtime._tag === "Some" ? info.mtime.value.getTime() : now
                if (now - modified > MIN_AGE) yield* fs.remove(file, { force: true })
              }),
            )
          }).pipe(Effect.catch((error) => Effect.logWarning("sweep of the file copies failed", { folder, error }))),
        { discard: true },
      )
    })

    // The folder of the earlier undo store is never read: it only takes room.
    yield* fs.remove(OLD_STORE, { recursive: true, force: true }).pipe(
      Effect.catch((error) => Effect.logWarning("the old snapshot store could not be removed", { error })),
      Effect.andThen(
        sweep().pipe(
          Effect.catchCause((cause) =>
            Effect.logError("sweep of the file copies failed", { cause: Cause.pretty(cause) }),
          ),
          Effect.repeat(Schedule.spaced(Duration.days(1))),
          Effect.delay(Duration.minutes(1)),
        ),
      ),
      Effect.forkScoped,
    )

    return Service.of({ keep, record, current, read, put, sweep })
  }),
)

export const node = LayerNode.make({
  service: Service,
  layer: layer,
  deps: [FSUtil.node, Database.node],
})

export * as FileBackup from "."
