// mango-code: the model's working time in a session, for the web UI header.
// The page keeps in memory only the latest answers of a long conversation: the older
// steps are read from here, one by one, so the page discards them if it has already loaded them.

export type WorkStep = { id: string; ms: number }

type Row = { id: string; data: unknown }

function num(value: unknown) {
  return typeof value === "number" && Number.isFinite(value) ? value : undefined
}

function record(value: unknown): Record<string, unknown> | undefined {
  return value && typeof value === "object" ? (value as Record<string, unknown>) : undefined
}

/** Last instant recorded by a part (text, reasoning, tool): its end, or its start. */
export function partActivity(data: unknown) {
  const part = record(data)
  if (!part) return
  const time = record(part.type === "tool" ? record(part.state)?.time : part.time)
  return num(time?.end) ?? num(time?.start)
}

/** How long the model waited for the user's answers in a step: the time of its question tools, which is not work. */
export function answerWait(parts: readonly unknown[]) {
  return parts.reduce<number>((total, data) => {
    const part = record(data)
    const time = record(record(part?.state)?.time)
    const start = num(time?.start)
    const end = num(time?.end)
    return part?.type === "tool" && part.tool === "question" && start !== undefined && end !== undefined && end > start
      ? total + end - start
      : total
  }, 0)
}

/** Assistant steps that did work; `partsOf` gives the parts that tell when a step stopped (for the ones left without an end) and the questions it asked. */
export function workSteps(messages: readonly Row[], partsOf: (messageID: string) => readonly unknown[]): WorkStep[] {
  const steps: WorkStep[] = []
  for (const message of messages) {
    const data = record(message.data)
    const time = record(data?.time)
    const created = num(time?.created)
    if (data?.role !== "assistant" || created === undefined) continue
    // An interrupted answer (button or app closed) counts up to its last activity.
    const end =
      num(time?.completed) ??
      partsOf(message.id).reduce<number | undefined>((latest, part) => {
        const moment = partActivity(part)
        return moment !== undefined && (latest === undefined || moment > latest) ? moment : latest
      }, undefined)
    const ms = end === undefined ? 0 : end - created - answerWait(partsOf(message.id))
    if (ms > 0) steps.push({ id: message.id, ms })
  }
  return steps
}
