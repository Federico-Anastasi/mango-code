import { GlobalBus } from "@/bus/global"

// mango-code: the app announces each change of the model state on a stream of its control server
// (`GET /control/events`, server-sent events, each one the JSON of `/control/state`). The agent keeps that one stream open
// and republishes what comes on its own event stream, where every interface (the app's window, the phone's page) already
// listens: `mango.state` carries the state, `mango.state.lost` says the stream to the app was cut. A cut stream is opened
// again after a pause that grows to a few seconds; the app tells the state it has the moment it is opened.
export const STATE_EVENT = "mango.state"
export const STATE_LOST_EVENT = "mango.state.lost"

const RETRY_MS = [500, 1000, 2000, 5000]

/** The `data:` of each event of a server-sent stream; comment lines (`:`) and other fields are left out. */
export async function* sseData(body: ReadableStream<Uint8Array>) {
  const decoder = new TextDecoder()
  const reader = body.getReader()
  let pending = ""
  while (true) {
    const chunk = await reader.read()
    if (chunk.done) return
    pending += decoder.decode(chunk.value, { stream: true })
    const events = pending.split(/\r?\n\r?\n/)
    pending = events.pop() ?? ""
    for (const event of events) {
      const data = event
        .split(/\r?\n/)
        .filter((line) => line.startsWith("data:"))
        .map((line) => line.slice(5).replace(/^ /, ""))
      if (data.length > 0) yield data.join("\n")
    }
  }
}

const json = (text: string) => {
  try {
    return JSON.parse(text) as unknown
  } catch {
    return undefined
  }
}

const publish = (type: string, properties: unknown) =>
  GlobalBus.emit("event", { directory: "global", payload: { type, properties } })

/**
 * Keeps the app's stream open and republishes it. Without `base` (an agent started by hand, with no app behind) nothing
 * starts. Returns what stops it.
 */
export function startMangoStateFeed(
  base: string | undefined = process.env.MANGO_CONTROL_URL,
  emit: (type: string, properties: unknown) => void = publish,
) {
  if (!base) return () => {}
  const stopped = new AbortController()
  void (async () => {
    let up = false
    let failures = 0
    while (!stopped.signal.aborted) {
      const response = await fetch(new URL("/control/events", base), { signal: stopped.signal }).catch(() => undefined)
      const body = response?.ok ? response.body : null
      if (body) {
        up = true
        failures = 0
        // a stream cut in the middle ends the loop the same way as one the app closed
        await (async () => {
          for await (const data of sseData(body)) {
            const state = json(data)
            if (state !== undefined) emit(STATE_EVENT, state)
          }
        })().catch(() => undefined)
      }
      if (stopped.signal.aborted) return
      if (up) emit(STATE_LOST_EVENT, {})
      up = false
      await new Promise((resolve) => setTimeout(resolve, RETRY_MS[Math.min(failures, RETRY_MS.length - 1)]))
      if (!body) failures++
    }
  })()
  return () => stopped.abort()
}
