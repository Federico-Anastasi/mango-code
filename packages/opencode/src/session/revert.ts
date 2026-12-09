import { LayerNode } from "@opencode-ai/core/effect/layer-node"
import { Cause, Effect, Layer, Context, Schema } from "effect"
import { SessionV1 } from "@opencode-ai/core/v1/session"
import { EventV2Bridge } from "@/event-v2-bridge"
import { FileBackup } from "@/file-backup"
import { InstanceState } from "@/effect/instance-state"
import { NamedError } from "@opencode-ai/core/util/error"
import { tr } from "@/util/mango-language"
import { Session } from "./session"
import { SessionID, MessageID, PartID } from "./schema"
import { SessionRunState } from "./run-state"
import { SessionSummary } from "./summary"

export const RevertInput = Schema.Struct({
  sessionID: SessionID,
  messageID: MessageID,
  partID: Schema.optional(PartID),
})
export type RevertInput = Schema.Schema.Type<typeof RevertInput>

export interface Interface {
  readonly revert: (input: RevertInput) => Effect.Effect<Session.Info, Session.BusyError>
  readonly unrevert: (input: { sessionID: SessionID }) => Effect.Effect<Session.Info, Session.BusyError>
  readonly cleanup: (session: Session.Info) => Effect.Effect<void>
}

export class Service extends Context.Service<Service, Interface>()("@opencode/SessionRevert") {}

// The tools that change no file, and the two whose changes are kept (`edit` and `write`, also the harness's): a call of any
// other tool (a shell, a sub-agent, a tool of an MCP server) may change files that an undo cannot put back.
const ACCOUNTED_FOR = new Set([
  "edit",
  "write",
  "read",
  "glob",
  "grep",
  "list",
  "webfetch",
  "websearch",
  "question",
  "todowrite",
  "todoread",
  "skill",
  "invalid",
  "plan_exit",
  "search",
  "web_search",
  "web_open",
  "page_look",
  "page_act",
  "ask",
  "plan",
])

// A change with no copy in the conversation: its file cannot be put back.
const unkept = (part: SessionV1.Part) =>
  part.type === "patch" ||
  (part.type === "tool" &&
    ["edit", "write"].includes(part.tool) &&
    part.state.status === "completed" &&
    FileBackup.entries([part]).length === 0)

/** The messages that go from the revert point on, the first one cut at the point's part: what is undone, and no more. */
function rangeFrom(all: SessionV1.WithParts[], point: { messageID: string; partID?: string }) {
  const index = all.findIndex((msg) => msg.info.id === point.messageID)
  if (index < 0) return []
  return all.slice(index).map((msg, at) => {
    if (at > 0 || !point.partID) return msg
    const first = msg.parts.findIndex((part) => part.id === point.partID)
    return first < 0 ? msg : { ...msg, parts: msg.parts.slice(first) }
  })
}

const partsFrom = (all: SessionV1.WithParts[], point: { messageID: string; partID?: string }) =>
  rangeFrom(all, point).flatMap((msg) => msg.parts)

// A failure of one file or of the diff must not stop the undo half way: the interruption alone goes on.
const survive =
  <B>(fallback: B, what: string, fields: Record<string, unknown>) =>
  <A, E, R>(effect: Effect.Effect<A, E, R>) =>
    effect.pipe(
      Effect.catchCause((cause) =>
        Cause.hasInterruptsOnly(cause)
          ? Effect.failCause(cause)
          : Effect.logWarning(what, { ...fields, cause: Cause.pretty(cause) }).pipe(Effect.as(fallback)),
      ),
    )

const layer = Layer.effect(
  Service,
  Effect.gen(function* () {
    const sessions = yield* Session.Service
    const backups = yield* FileBackup.Service
    const events = yield* EventV2Bridge.Service
    const summary = yield* SessionSummary.Service
    const state = yield* SessionRunState.Service

    // Puts the files of the range back as they were before it, or after it. A file that is not as the range left it
    // (or as the undo left it) has been changed by someone else: it stays as it is and comes back in the list, and so
    // does a file that could not be moved, or that someone else changed between two tools of the range.
    const move = Effect.fn("SessionRevert.move")(function* (parts: SessionV1.Part[], to: "before" | "after") {
      const from = to === "before" ? "after" : "before"
      const directory = yield* InstanceState.directory
      const left = yield* Effect.forEach(FileBackup.changes(FileBackup.entries(parts)), (change) => {
        const shown = FileBackup.shown(directory, change.file)
        return Effect.gen(function* () {
          const now = yield* backups.current(change.file)
          if (now === change[to]) return []
          if (now !== change[from]) return [shown]
          yield* backups.put(change.file, change[to])
          return to === "before" && change.broken ? [shown] : []
        }).pipe(survive([shown], "a file could not be moved", { file: change.file }))
      })
      return left.flat()
    })

    const revert = Effect.fn("SessionRevert.revert")(function* (input: RevertInput) {
      yield* state.assertNotBusy(input.sessionID)
      const all = yield* sessions.messages({ sessionID: input.sessionID }).pipe(Effect.orDie)
      let lastUser: SessionV1.User | undefined
      const session = yield* sessions.get(input.sessionID).pipe(Effect.orDie)

      let rev: Session.Info["revert"]
      for (const msg of all) {
        if (msg.info.role === "user") lastUser = msg.info
        const remaining = []
        for (const part of msg.parts) {
          if (rev) continue
          if ((msg.info.id === input.messageID && !input.partID) || part.id === input.partID) {
            const partID = remaining.some((item) => ["text", "tool"].includes(item.type)) ? input.partID : undefined
            rev = {
              messageID: !partID && lastUser ? lastUser.id : msg.info.id,
              partID,
            }
          }
          remaining.push(part)
        }
      }

      if (!rev) return session

      const range = rangeFrom(all, rev)
      const reverted = range.flatMap((msg) => msg.parts)
      // Putting the files of an earlier undo back comes first: the new undo starts from the end of the conversation.
      const staged = session.revert ? yield* move(partsFrom(all, session.revert), "after") : []
      const left = [...staged, ...(yield* move(reverted, "before"))]
      rev.changed = left.length ? [...new Set(left)] : undefined
      rev.commands = reverted.some((part) => part.type === "tool" && !ACCOUNTED_FOR.has(part.tool)) || undefined
      rev.oldHistory = reverted.some(unkept) || undefined
      const diffs = yield* summary
        .computeDiff({ messages: range })
        .pipe(survive([], "the diff of the undone messages could not be made", { sessionID: input.sessionID }))
      yield* events.publish(Session.Event.Diff, { sessionID: input.sessionID, diff: diffs })
      yield* sessions.setRevert({
        sessionID: input.sessionID,
        revert: rev,
        summary: {
          additions: diffs.reduce((sum, x) => sum + x.additions, 0),
          deletions: diffs.reduce((sum, x) => sum + x.deletions, 0),
          files: diffs.length,
        },
      })
      return yield* sessions.get(input.sessionID).pipe(Effect.orDie)
    })

    const unrevert = Effect.fn("SessionRevert.unrevert")(function* (input: { sessionID: SessionID }) {
      yield* Effect.logInfo("unreverting", { sessionID: input.sessionID })
      yield* state.assertNotBusy(input.sessionID)
      const session = yield* sessions.get(input.sessionID).pipe(Effect.orDie)
      if (!session.revert) return session
      const all = yield* sessions.messages({ sessionID: input.sessionID }).pipe(Effect.orDie)
      const left = yield* move(partsFrom(all, session.revert), "after")
      yield* sessions.clearRevert(input.sessionID)
      const notes = [
        session.revert.snapshot
          ? tr(
              "I messaggi sono tornati, ma i file no: l'annullamento è stato fatto da una versione precedente dell'app.",
              "The messages are back, but the files are not: the undo was made by an older version of the app.",
            )
          : undefined,
        left.length
          ? tr(
              `File lasciati come sono, perché sono stati modificati dopo l'annullamento o non si sono potuti ripristinare: ${left.join(", ")}.`,
              `Files left as they are, because they were changed after the undo or could not be put back: ${left.join(", ")}.`,
            )
          : undefined,
      ].filter((note) => note !== undefined)
      if (notes.length)
        yield* events.publish(Session.Event.Error, {
          sessionID: input.sessionID,
          error: new NamedError.Unknown({ message: notes.join(" ") }).toObject(),
        })
      return yield* sessions.get(input.sessionID).pipe(Effect.orDie)
    })

    const cleanup = Effect.fn("SessionRevert.cleanup")(function* (session: Session.Info) {
      if (!session.revert) return
      const sessionID = session.id
      const msgs = yield* sessions.messages({ sessionID }).pipe(Effect.orDie)
      const messageID = session.revert.messageID
      const index = msgs.findIndex((msg) => msg.info.id === messageID)
      const target = index < 0 ? undefined : msgs[index]
      const remove = index < 0 ? [] : msgs.slice(index + (session.revert.partID ? 1 : 0))
      for (const msg of remove) {
        yield* sessions.removeMessage({ sessionID, messageID: msg.info.id })
      }
      if (session.revert.partID && target) {
        const partID = session.revert.partID
        const idx = target.parts.findIndex((part) => part.id === partID)
        if (idx >= 0) {
          const removeParts = target.parts.slice(idx)
          target.parts = target.parts.slice(0, idx)
          for (const part of removeParts) {
            yield* sessions.removePart({ sessionID, messageID: target.info.id, partID: part.id })
          }
        }
      }
      yield* sessions.clearRevert(sessionID)
    })

    return Service.of({ revert, unrevert, cleanup })
  }),
)

export const node = LayerNode.make({
  service: Service,
  layer: layer,
  deps: [Session.node, FileBackup.node, EventV2Bridge.node, SessionSummary.node, SessionRunState.node],
})

export * as SessionRevert from "./revert"
