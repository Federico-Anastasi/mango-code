import type { SessionInfo } from "@opencode-ai/client/promise"
import type { Session } from "@opencode-ai/sdk/v2/client"
import { withTimestampedFallback } from "./session-title"

/** What the agent's undo did not do, which the client's `SessionInfo.revert` has no field for. */
export type SessionInfoWithRevertNotes = SessionInfo & {
  revert?: Pick<NonNullable<Session["revert"]>, "oldHistory" | "commands" | "changed">
}

export function normalizeSessionInfo(input: SessionInfoWithRevertNotes | Session): Session {
  if (!("location" in input)) return input
  return {
    id: input.id,
    slug: input.id,
    projectID: input.projectID,
    workspaceID: input.location.workspaceID,
    directory: input.location.directory,
    path: input.subpath,
    parentID: input.parentID,
    cost: input.cost,
    tokens: input.tokens,
    title: withTimestampedFallback(input),
    agent: input.agent,
    model: input.model,
    version: "",
    time: input.time,
    revert: input.revert && {
      messageID: input.revert.messageID,
      partID: input.revert.partID,
      snapshot: input.revert.snapshot,
      oldHistory: input.revert.oldHistory,
      commands: input.revert.commands,
      changed: input.revert.changed,
    },
  }
}

