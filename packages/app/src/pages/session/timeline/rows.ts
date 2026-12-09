import { parseCommentNote, readCommentMetadata } from "@/utils/comment-note"
import type { SessionMessageInfo } from "@opencode-ai/client/promise"
import { AssistantMessage, CompactionPart, Part, SessionStatus, UserMessage } from "@opencode-ai/sdk/v2"
import { groupParts, renderable, type PartGroup } from "@opencode-ai/session-ui/message-part"
import { HIDDEN_TOOLS, hasContent } from "@opencode-ai/session-ui/message-part-text"
import { TimelineRow, type SummaryDiff } from "./timeline-row"
import { uniqueSummaryDiffs } from "./summary-diffs"
import { producedFiles } from "./produced-files"
import { compareMessages } from "@/utils/session-message"
import { waitingState } from "./waiting"
import { repeatedPart } from "./resumes"
import { teamNotice } from "./team-notice"

export { TimelineRow, type SummaryDiff } from "./timeline-row"

export type TimelineRowMap = {
  TurnGap: { userMessageID: string }
  UserMessage: {
    userMessageID: string
  }
  TurnDivider: {
    userMessageID: string
    label: "compaction" | "interrupted"
    loweredTo: number | undefined
  }
  AssistantPart: {
    userMessageID: string
    group: PartGroup
    previousAssistantPart: boolean
  }
  Thinking: { userMessageID: string; since: number | undefined; afterParts: boolean }
  Retry: { userMessageID: string }
  DiffSummary: { userMessageID: string; diffs: SummaryDiff[]; produced: string[] }
  Error: { userMessageID: string; text: string }
}

export namespace Timeline {
  export function constructSessionMessageRows(
    messages: SessionMessageInfo[],
    getMessage: (messageID: string) => UserMessage | AssistantMessage | undefined,
    getMessageParts: (messageID: string) => Part[],
    status: SessionStatus["type"],
    projectedUserMessages: UserMessage[],
  ) {
    const turns: { user: UserMessage; assistants: AssistantMessage[] }[] = []
    const turnByUserID = new Map<string, (typeof turns)[number]>()
    messages.forEach((message) => {
      const projected = getMessage(message.id)
      if (message.type === "shell" && projected?.role === "user") {
        const assistant = getMessage(`${message.id}:assistant`)
        const turn = { user: projected, assistants: assistant?.role === "assistant" ? [assistant] : [] }
        turns.push(turn)
        turnByUserID.set(projected.id, turn)
        return
      }
      if (projected?.role === "user") {
        if (turnByUserID.has(projected.id)) return
        const turn = { user: projected, assistants: [] }
        turns.push(turn)
        turnByUserID.set(projected.id, turn)
        return
      }
      if (projected?.role !== "assistant") return
      const existing = turnByUserID.get(projected.parentID)
      if (existing) {
        existing.assistants.push(projected)
        return
      }
      const user = getMessage(projected.parentID)
      if (user?.role !== "user") return
      const turn = { user, assistants: [projected] }
      turns.push(turn)
      turnByUserID.set(user.id, turn)
    })
    projectedUserMessages.forEach((user) => {
      if (turnByUserID.has(user.id)) return
      const turn = { user, assistants: [] }
      const index = turns.findIndex((item) => compareMessages(user, item.user) < 0)
      if (index < 0) turns.push(turn)
      if (index >= 0) turns.splice(index, 0, turn)
      turnByUserID.set(user.id, turn)
    })
    const activeMessageID = turns.at(-1)?.user.id
    return {
      activeMessageID,
      rows: turns.flatMap((turn, index) =>
        constructMessageRows(
          turn.user,
          getMessageParts,
          turn.assistants,
          index,
          status,
          turn.user.id === activeMessageID,
        ),
      ),
    }
  }

  export function constructMessageRows(
    userMessage: UserMessage,
    getMessageParts: (messageID: string) => Part[],
    assistantMessages: AssistantMessage[],
    index: number,
    status: SessionStatus["type"],
    isActive: boolean,
  ) {
    const rows: TimelineRow.TimelineRow[] = []

    const previousUserMessage = index > 0
    const userParts = getMessageParts(userMessage.id)
    const asked = userParts.find((p): p is CompactionPart => p.type === "compaction")
    const compaction = asked !== undefined
    const loweredTo = asked?.lowered_to
    const interruptedMessageIndex = assistantMessages.findIndex((m) => m.error?.name === "MessageAbortedError")
    const interrupted = interruptedMessageIndex !== -1
    const latestError = assistantMessages.at(-1)?.error
    const error = latestError?.name === "MessageAbortedError" ? undefined : latestError

    // the text of a summary is for the model: the turn shows where it happened (`summarized`), not what it says; the
    // request for it shows only until the summary is there, so that one summary is one row
    const summarized = assistantMessages.some((message) => message.summary && !message.error)
    const assistantPartRefs = assistantMessages.flatMap((message, messageIndex) =>
      (message.summary ? [] : getMessageParts(message.id))
        .filter((part) => renderable(part))
        .map((part) => ({ messageID: message.id, messageIndex, part })),
    )
    // where the turn has a line between two answers: it was interrupted there, or the answer was cut for its length and
    // the turn took it up again; and after an answer cut because it kept writing the same text, where the turn ends or goes on
    const cuts = [
      ...(interrupted && !compaction ? [{ index: interruptedMessageIndex, item: { type: "interrupted" as const } }] : []),
      ...assistantMessages.flatMap((message, index) =>
        index < assistantMessages.length - 1 && message.finish === "length" && !message.error
          ? [{ index, item: { type: "resumed" as const, messageID: message.id } }]
          : [],
      ),
      ...assistantMessages.flatMap((message, index) =>
        message.summary && !message.error ? [{ index, item: { type: "summarized" as const, messageID: message.id } }] : [],
      ),
      ...assistantMessages.flatMap((message, index) =>
        !message.error && getMessageParts(message.id).some(repeatedPart)
          ? [{ index, item: { type: "repeated" as const, messageID: message.id } }]
          : [],
      ),
    ].toSorted((a, b) => a.index - b.index)
    const assistantItems = [...cuts, { index: assistantMessages.length - 1, item: undefined }].flatMap((cut, position) => {
      const from = position === 0 ? -1 : cuts[position - 1].index
      const parts = groupParts(assistantPartRefs.filter((ref) => ref.messageIndex > from && ref.messageIndex <= cut.index))
      return [...parts.map((group) => ({ type: "part" as const, group })), ...(cut.item ? [cut.item] : [])]
    })
    if (previousUserMessage) rows.push(new TimelineRow.TurnGap({ userMessageID: userMessage.id }))

    const notice = teamNotice(userParts)
    rows.push(
      notice
        ? new TimelineRow.TeamNotice({ userMessageID: userMessage.id, kind: notice.kind, agent: notice.agent, text: notice.text, excerpt: notice.excerpt, left: notice.left })
        : new TimelineRow.UserMessage({ userMessageID: userMessage.id }),
    )

    if (compaction && !latestError && !summarized) {
      rows.push(
        new TimelineRow.TurnDivider({
          userMessageID: userMessage.id,
          label: "compaction",
          loweredTo,
        }),
      )
    }

    let assistantGroupIndex = 0
    assistantItems.forEach((item) => {
      if (item.type === "interrupted") {
        rows.push(
          new TimelineRow.TurnDivider({
            userMessageID: userMessage.id,
            label: "interrupted",
            loweredTo: undefined,
          }),
        )
        return
      }
      if (item.type === "resumed") {
        rows.push(new TimelineRow.Resumed({ userMessageID: userMessage.id, messageID: item.messageID }))
        return
      }
      if (item.type === "repeated") {
        rows.push(new TimelineRow.Repeated({ userMessageID: userMessage.id, messageID: item.messageID }))
        return
      }
      if (item.type === "summarized") {
        rows.push(new TimelineRow.Summarized({ userMessageID: userMessage.id, messageID: item.messageID, loweredTo }))
        return
      }

      rows.push(
        new TimelineRow.AssistantPart({
          userMessageID: userMessage.id,
          group: item.group,
          previousAssistantPart: assistantGroupIndex > 0,
        }),
      )
      assistantGroupIndex += 1
    })

    // The row stays for the whole turn: when it appears and disappears at every quick action, the chat rises and falls by its height.
    if (isActive && status === "busy" && !error) {
      const waiting = waitingState(userMessage, assistantMessages, getMessageParts)
      rows.push(
        new TimelineRow.Thinking({
          userMessageID: userMessage.id,
          since: waiting?.since,
          afterParts: waiting?.afterParts ?? true,
        }),
      )
    }

    if (isActive && status === "retry") rows.push(new TimelineRow.Retry({ userMessageID: userMessage.id }))

    const finished = !(isActive && status !== "idle")
    const last = assistantMessages.at(-1)
    const cutShort = typeof last?.time.completed === "number" && last.finish === "length"
    if (finished && !error && !interrupted && !compaction && cutShort)
      rows.push(
        new TimelineRow.LengthStop({
          userMessageID: userMessage.id,
          again: assistantMessages.slice(0, -1).some((message) => message.finish === "length"),
        }),
      )
    else if (finished && !error && !interrupted && !compaction && silent(assistantMessages, getMessageParts))
      rows.push(new TimelineRow.EmptyAnswer({ userMessageID: userMessage.id }))

    // mango-code: duration and speed of the engine under the finished answer
    if (finished && assistantMessages.some((message) => message.timings))
      rows.push(new TimelineRow.TurnStats({ userMessageID: userMessage.id }))

    const diffs = uniqueSummaryDiffs(userMessage.summary?.diffs)
    const produced = producedFiles(assistantMessages.flatMap((message) => getMessageParts(message.id)))
    if ((diffs.length > 0 || produced.length > 0) && (status === "idle" || !isActive)) {
      rows.push(
        new TimelineRow.DiffSummary({
          userMessageID: userMessage.id,
          diffs,
          produced,
        }),
      )
    }

    if (error) {
      const data = error.data?.message
      rows.push(
        new TimelineRow.Error({
          userMessageID: userMessage.id,
          overflow: error.name === "ContextOverflowError",
          size:
            error.name === "ContextOverflowError" && typeof error.data?.tokens === "number" && typeof error.data?.context === "number"
              ? { tokens: error.data.tokens, context: error.data.context }
              : undefined,
          // mango-code: this PC's model closed in the middle of the answer (the agent marks it): «Retry» sends it again
          retry: error.name === "APIError" && error.data?.metadata?.engine === "closed",
          text: unwrapErrorMessage(
            typeof data === "string" ? data : data === undefined || data === null ? "" : String(data),
          ),
        }),
      )
    }

    return rows
  }

  /**
   * The model finished its answer without a word and without an action the chat shows (it may have reasoned, or only
   * used a tool that is not drawn, like the todo list).
   */
  function silent(assistantMessages: AssistantMessage[], getMessageParts: (messageID: string) => Part[]) {
    if (typeof assistantMessages.at(-1)?.time.completed !== "number") return false
    return !assistantMessages
      .flatMap((message) => getMessageParts(message.id))
      .some(
        (part) =>
          (part.type === "tool" && !HIDDEN_TOOLS.has(part.tool)) ||
          (part.type === "text" && hasContent(part.text)) ||
          repeatedPart(part),
      )
  }

  function unwrapErrorMessage(message: string) {
    const text = message.replace(/^Error:\s*/, "").trim()

    const parse = (value: string) => {
      try {
        return JSON.parse(value) as unknown
      } catch {
        return undefined
      }
    }

    const read = (value: string) => {
      const first = parse(value)
      if (typeof first !== "string") return first
      return parse(first.trim())
    }

    let json = read(text)

    if (json === undefined) {
      const start = text.indexOf("{")
      const end = text.lastIndexOf("}")
      if (start !== -1 && end > start) json = read(text.slice(start, end + 1))
    }

    if (!record(json)) return message

    const err = record(json.error) ? json.error : undefined
    if (err) {
      const type = typeof err.type === "string" ? err.type : undefined
      const msg = typeof err.message === "string" ? err.message : undefined
      if (type && msg) return `${type}: ${msg}`
      if (msg) return msg
      if (type) return type
      const code = typeof err.code === "string" ? err.code : undefined
      if (code) return code
    }

    const msg = typeof json.message === "string" ? json.message : undefined
    if (msg) return msg

    const reason = typeof json.error === "string" ? json.error : undefined
    if (reason) return reason

    return message
  }

  function record(value: unknown): value is Record<string, unknown> {
    return !!value && typeof value === "object" && !Array.isArray(value)
  }
}

export namespace MessageComment {
  export type MessageComment = {
    path: string
    comment: string
    selection?: {
      startLine: number
      endLine: number
    }
  }

  export const fromPart = (part: Part): MessageComment | undefined => {
    if (part.type !== "text" || !part.synthetic) return
    const next = readCommentMetadata(part.metadata) ?? parseCommentNote(part.text)
    if (!next) return
    return {
      path: next.path,
      comment: next.comment,
      selection: next.selection
        ? {
            startLine: next.selection.startLine,
            endLine: next.selection.endLine,
          }
        : undefined,
    }
  }
}
