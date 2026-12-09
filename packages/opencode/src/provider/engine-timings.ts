// mango-code: the real timings of the local engine (llama-server). The engine writes them in the `timings`
// field of the response chunks; with `timings_per_token` it sends them with every token, so the speed can be
// read live without querying other endpoints, and it is the same figure as in its log (`prompt eval time` /
// `eval time`). The ai-sdk provider does not keep them: this extractor collects them and hands them over as
// end-of-step metadata, which the processor saves on the message.

import { speedChanged } from "./engine-speed-changes"

export type EngineTimings = {
  promptTokens: number
  promptMs: number
  predictedTokens: number
  predictedMs: number
}

export type EngineLive = EngineTimings & { updatedAt: number }

/**
 * Prefill in progress. The tokens are the ones that really have to be read: the part already in the engine's
 * cache (conversation identical to before) does not count, so after an app restart "to read" is the whole
 * conversation and usually a new message.
 */
export type EngineReading = { doneTokens: number; totalTokens: number; ms: number }

let live: EngineLive | undefined
let reading: EngineReading | undefined

/** The numbers of the stream are over: it ended, or its request left the queue (stopped, crashed). */
export function forgetLive() {
  if (!live && !reading) return
  live = undefined
  reading = undefined
  speedChanged()
}

function num(value: unknown) {
  return typeof value === "number" && Number.isFinite(value) && value >= 0 ? value : undefined
}

/** From the engine's `timings` field (llama-server names). */
export function parseTimings(value: unknown): EngineTimings | undefined {
  if (!value || typeof value !== "object") return
  const raw = value as Record<string, unknown>
  const promptTokens = num(raw.prompt_n)
  const predictedTokens = num(raw.predicted_n)
  if (promptTokens === undefined || predictedTokens === undefined) return
  return {
    promptTokens,
    // With the whole prompt in cache the engine does not measure the prefill: 0 ms, not a missing value.
    promptMs: num(raw.prompt_ms) ?? 0,
    predictedTokens,
    predictedMs: num(raw.predicted_ms) ?? 0,
  }
}

/** From the end-of-step metadata, already in the names of EngineTimings. */
export function savedTimings(value: unknown): EngineTimings | undefined {
  if (!value || typeof value !== "object") return
  const raw = value as Record<string, unknown>
  const promptTokens = num(raw.promptTokens)
  const promptMs = num(raw.promptMs)
  const predictedTokens = num(raw.predictedTokens)
  const predictedMs = num(raw.predictedMs)
  if (promptTokens === undefined || promptMs === undefined) return
  if (predictedTokens === undefined || predictedMs === undefined) return
  return { promptTokens, promptMs, predictedTokens, predictedMs }
}

/**
 * The step's timings with the system prompt the app's engine read for the request before it (the reply's
 * `X-Mango-Prefix-Read` header, in the engine's names): the engine's own timings count only what the request read after.
 */
export function withPrefixRead(timings: EngineTimings | undefined, headers: Record<string, string> | undefined) {
  const header = headers?.["x-mango-prefix-read"]
  if (!timings || !header) return timings
  const read = (() => {
    try {
      return JSON.parse(header) as Record<string, unknown>
    } catch {
      return undefined
    }
  })()
  const tokens = num(read?.prompt_n)
  const ms = num(read?.prompt_ms)
  if (tokens === undefined || ms === undefined) return timings
  return { ...timings, promptTokens: timings.promptTokens + tokens, promptMs: timings.promptMs + ms }
}

/** Live speed of the stream in progress, or undefined if the engine is not writing. */
export function liveTimings(): EngineLive | undefined {
  return live
}

/** The context being read before the answer, or undefined when the engine is not reading it. */
export function readingNow(): EngineReading | undefined {
  return reading
}

/**
 * From the engine's `prompt_progress` field (`return_progress` asks for it, in the chunks of a stream): only the tokens that
 * really need reading count, not the part already in the engine's cache.
 */
export function parseProgress(value: unknown): EngineReading | undefined {
  if (!value || typeof value !== "object") return
  const raw = value as Record<string, unknown>
  const total = num(raw.total)
  const processed = num(raw.processed)
  const cache = num(raw.cache)
  const ms = num(raw.time_ms)
  if (total === undefined || processed === undefined || cache === undefined || ms === undefined) return
  if (processed >= total) return
  return { doneTokens: Math.max(0, processed - cache), totalTokens: Math.max(1, total - cache), ms }
}

function chunkTimings(chunk: unknown) {
  if (!chunk || typeof chunk !== "object") return
  return parseTimings((chunk as { timings?: unknown }).timings)
}

/** Metadata extractor for @ai-sdk/openai-compatible: `{ [provider]: { timings } }`. */
export function engineTimingsExtractor(providerID: string) {
  return {
    async extractMetadata({ parsedBody }: { parsedBody: unknown }) {
      const timings = chunkTimings(parsedBody)
      return timings ? { [providerID]: { timings } } : undefined
    },
    createStreamExtractor() {
      let last: EngineTimings | undefined
      return {
        processChunk(chunk: unknown) {
          const progress = parseProgress((chunk as { prompt_progress?: unknown } | undefined)?.prompt_progress)
          if (progress) {
            reading = progress
            return speedChanged()
          }
          const timings = chunkTimings(chunk)
          if (!timings) return
          last = timings
          live = { ...timings, updatedAt: Date.now() }
          reading = undefined
          speedChanged()
        },
        buildMetadata() {
          forgetLive()
          return last ? { [providerID]: { timings: last } } : undefined
        },
      }
    },
  }
}

// The engine is the same llama-server as the timings above; its address is the provider's.
let engineOrigin: string | undefined

// The engine may be another PC's: the app then gives the agent its key (`MANGO_ENGINE_KEY`, in the environment only), and every
// call to the engine's own routes carries it. On this PC's engine there is no key and nothing is added.
const engineKey = () => process.env["MANGO_ENGINE_KEY"] || undefined

export const engineIsRemote = () => engineKey() !== undefined

function engineHeaders(): Record<string, string> {
  const key = engineKey()
  return key ? { Authorization: `Bearer ${key}` } : {}
}

export function setEngineOrigin(baseURL: string) {
  engineOrigin = new URL(baseURL).origin
}

/** The engine's address, known after the first request to the local model. */
export const engineOriginUrl = () => engineOrigin

/**
 * Why the engine is not answering yet: the GPUs are on loan to another app (`who`, since `since`), or the model
 * is loading. It comes from the app's engine manager (`GET /engine`).
 */
export type EngineWait = { kind: "cards"; who?: string; since?: string } | { kind: "loading" }

/** From the engine manager's state: the wait in progress, or undefined if the engine is on. */
export function parseWait(engine: unknown): EngineWait | undefined {
  if (!engine || typeof engine !== "object") return
  const raw = engine as Record<string, unknown>
  if (raw.phase === "starting") return { kind: "loading" }
  if (raw.phase !== "releasing" && raw.phase !== "released") return
  const first = Array.isArray(raw.loans) ? (raw.loans[0] as Record<string, unknown> | undefined) : undefined
  return {
    kind: "cards",
    ...(typeof first?.who === "string" && first.who ? { who: first.who } : {}),
    ...(typeof first?.since === "string" ? { since: first.since } : {}),
  }
}

/** The engine's wait, asked to the manager. It answers at once even when the engine is off. */
export function engineWait(): Promise<EngineWait | undefined> {
  if (!engineOrigin) return Promise.resolve(undefined)
  return fetch(`${engineOrigin}/engine`, { headers: engineHeaders(), signal: AbortSignal.timeout(2000) })
    .then((response) => (response.ok ? response.json() : undefined))
    .then(parseWait)
    // An engine without a manager (llama-server alone): no wait to report.
    .catch(() => undefined)
}
