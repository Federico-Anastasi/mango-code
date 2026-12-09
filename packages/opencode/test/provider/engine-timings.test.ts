import { afterAll, beforeAll, describe, expect, test } from "bun:test"
import { announceSpeed } from "@/provider/engine-speed-changes"
import { enqueueEngineRequest } from "@/provider/engine-queue"
import {
  engineIsRemote,
  engineTimingsExtractor,
  engineWait,
  liveTimings,
  parseProgress,
  parseTimings,
  parseWait,
  readingNow,
  savedTimings,
  setEngineOrigin,
  withPrefixRead,
} from "@/provider/engine-timings"

// Final chunk as llama-server sends it (same numbers as its `eval time` log).
const final = {
  timings: { prompt_n: 21, prompt_ms: 857.86, predicted_n: 94, predicted_ms: 4588.31, predicted_per_second: 20.49 },
}

describe("engine timings", () => {
  test("reads the engine fields and discards incomplete data", () => {
    expect(parseTimings(final.timings)).toEqual({
      promptTokens: 21,
      promptMs: 857.86,
      predictedTokens: 94,
      predictedMs: 4588.31,
    })
    expect(parseTimings({ prompt_n: 21 })).toBeUndefined()
    expect(parseTimings({ prompt_n: null, predicted_n: 3 })).toBeUndefined()
    expect(parseTimings(undefined)).toBeUndefined()
  })

  test("whole prompt in cache: prefill at zero, not a missing value", () => {
    expect(parseTimings({ prompt_n: 0, prompt_ms: 0, prompt_per_second: null, predicted_n: 5, predicted_ms: 100 })).toEqual({
      promptTokens: 0,
      promptMs: 0,
      predictedTokens: 5,
      predictedMs: 100,
    })
  })

  test("the stream exposes the numbers live and hands them over as metadata at the end of the step", () => {
    const extractor = engineTimingsExtractor("mango").createStreamExtractor()
    expect(liveTimings()).toBeUndefined()
    extractor.processChunk({ choices: [] })
    expect(liveTimings()).toBeUndefined()
    extractor.processChunk({ timings: { prompt_n: 21, prompt_ms: 857.86, predicted_n: 3, predicted_ms: 140 } })
    expect(liveTimings()?.predictedTokens).toBe(3)
    extractor.processChunk(final)
    expect(liveTimings()?.predictedTokens).toBe(94)
    expect(extractor.buildMetadata()).toEqual({
      mango: { timings: { promptTokens: 21, promptMs: 857.86, predictedTokens: 94, predictedMs: 4588.31 } },
    })
    expect(liveTimings()).toBeUndefined()
  })

  test("the end-of-step metadata reads back unchanged (it is what the processor saves)", () => {
    const extractor = engineTimingsExtractor("mango").createStreamExtractor()
    extractor.processChunk(final)
    const metadata = extractor.buildMetadata()
    expect(savedTimings(metadata?.mango?.timings)).toEqual(parseTimings(final.timings))
    expect(savedTimings({ promptTokens: 1 })).toBeUndefined()
    expect(savedTimings(undefined)).toBeUndefined()
  })

  test("the system prompt the engine read before the request counts in the step's reading", () => {
    const step = savedTimings({ promptTokens: 345, promptMs: 16_000, predictedTokens: 107, predictedMs: 7_400 })
    const header = { "x-mango-prefix-read": JSON.stringify({ prompt_n: 14_325, prompt_ms: 330_000 }) }
    expect(withPrefixRead(step, header)).toEqual({ promptTokens: 14_670, promptMs: 346_000, predictedTokens: 107, predictedMs: 7_400 })
    expect(withPrefixRead(step, {})).toEqual(step)
    expect(withPrefixRead(step, undefined)).toEqual(step)
    expect(withPrefixRead(step, { "x-mango-prefix-read": "not json" })).toEqual(step)
    expect(withPrefixRead(undefined, header)).toBeUndefined()
  })

  test("a stream without timings leaves no metadata", () => {
    const extractor = engineTimingsExtractor("mango").createStreamExtractor()
    extractor.processChunk({ choices: [{ delta: { content: "hello" } }] })
    expect(extractor.buildMetadata()).toBeUndefined()
  })

  test("each change of the numbers is announced, and a stream that ends says so", () => {
    let announced = 0
    const stop = announceSpeed(async () => ++announced, () => {})
    const extractor = engineTimingsExtractor("mango").createStreamExtractor()
    extractor.processChunk({ choices: [] })
    expect(announced).toBe(0)
    extractor.processChunk(final)
    expect(announced).toBe(1)
    stop()
  })

  test("non-streaming response", async () => {
    expect(await engineTimingsExtractor("mango").extractMetadata({ parsedBody: final })).toEqual({
      mango: { timings: { promptTokens: 21, promptMs: 857.86, predictedTokens: 94, predictedMs: 4588.31 } },
    })
    expect(await engineTimingsExtractor("mango").extractMetadata({ parsedBody: {} })).toBeUndefined()
  })
})

describe("the announcement of the speed", () => {
  test("a change is told at once, and the changes of the next 250 ms are told together after it", async () => {
    const told: unknown[] = []
    const stop = announceSpeed(async () => told.length, (snapshot) => told.push(snapshot))
    const extractor = engineTimingsExtractor("mango").createStreamExtractor()
    for (let i = 0; i < 10; i++) extractor.processChunk(final)
    await Bun.sleep(50)
    expect(told).toEqual([0])
    await Bun.sleep(300)
    expect(told).toEqual([0, 1])
    await Bun.sleep(300)
    expect(told).toEqual([0, 1])
    stop()
  })

  test("a look that answers late is not told after a newer one, and a look that fails is not told", async () => {
    const told: unknown[] = []
    const answers = [() => Bun.sleep(400).then(() => "old"), async () => "new", () => Promise.reject(new Error("no database")), async () => "last"]
    let asked = 0
    const stop = announceSpeed(() => (answers[asked++] ?? answers[3]!)(), (snapshot) => told.push(snapshot))
    const extractor = engineTimingsExtractor("mango").createStreamExtractor()
    extractor.processChunk(final)
    await Bun.sleep(20)
    extractor.processChunk(final)
    await Bun.sleep(300)
    expect(told).toEqual(["new"])
    await Bun.sleep(200)
    expect(told).toEqual(["new"])
    extractor.processChunk(final)
    await Bun.sleep(300)
    extractor.processChunk(final)
    await Bun.sleep(300)
    expect(told).toEqual(["new", "last"])
    extractor.buildMetadata()
    stop()
  })
})

describe("prompt prefill", () => {
  const progress = (extra: Record<string, unknown>) => ({ total: 72000, cache: 0, processed: 31000, time_ms: 50000, ...extra })

  test("reads the tokens done and to do, not counting the part already in cache", () => {
    expect(parseProgress(progress({}))).toEqual({ doneTokens: 31000, totalTokens: 72000, ms: 50000 })
    expect(parseProgress(progress({ cache: 70000, processed: 70400, total: 70600 }))).toEqual({
      doneTokens: 400,
      totalTokens: 600,
      ms: 50000,
    })
  })

  test("no prefill once it has finished reading or if data is missing", () => {
    expect(parseProgress(progress({ processed: 72000 }))).toBeUndefined()
    expect(parseProgress({ total: 10 })).toBeUndefined()
    expect(parseProgress(undefined)).toBeUndefined()
  })

  test("the stream tells how far the reading is, announces it, and the first token ends it", () => {
    let announced = 0
    const stop = announceSpeed(async () => ++announced, () => {})
    const extractor = engineTimingsExtractor("mango").createStreamExtractor()
    extractor.processChunk({ choices: [], prompt_progress: progress({}) })
    expect(readingNow()).toEqual({ doneTokens: 31000, totalTokens: 72000, ms: 50000 })
    expect(announced).toBe(1)
    extractor.processChunk(final)
    expect(readingNow()).toBeUndefined()
    extractor.buildMetadata()
    stop()
  })
  test("a reading that waits long between two parts (a processor) stays shown until its request ends", async () => {
    const done = enqueueEngineRequest("ses_slow")
    const extractor = engineTimingsExtractor("mango").createStreamExtractor()
    extractor.processChunk({ choices: [], prompt_progress: progress({}) })
    await Bun.sleep(5300)
    expect(readingNow()).toEqual({ doneTokens: 31000, totalTokens: 72000, ms: 50000 })
    // a stream cut without its end (stopped, crashed) leaves the queue: its numbers go with it
    done()
    expect(readingNow()).toBeUndefined()
    expect(liveTimings()).toBeUndefined()
  }, 10_000)
})

describe("the engine of another PC", () => {
  const KEY = "0123456789abcdef0123456789abcdef0123456789abcdef"
  const seen: Record<string, string | null> = {}
  let manager: ReturnType<typeof Bun.serve>

  beforeAll(() => {
    manager = Bun.serve({
      port: 0,
      fetch(req) {
        const path = new URL(req.url).pathname
        seen[path] = req.headers.get("authorization")
        if (path === "/engine") return Response.json({ phase: "starting" })
        return new Response("not found", { status: 404 })
      },
    })
    setEngineOrigin(`http://127.0.0.1:${manager.port}/v1`)
  })

  afterAll(() => {
    delete process.env.MANGO_ENGINE_KEY
    manager.stop(true)
  })

  test("the read of the manager carries the key when the engine is another PC's, and nothing on this PC", async () => {
    delete process.env.MANGO_ENGINE_KEY
    expect(engineIsRemote()).toBe(false)
    expect(await engineWait()).toEqual({ kind: "loading" })
    expect(seen).toEqual({ "/engine": null })

    process.env.MANGO_ENGINE_KEY = KEY
    expect(engineIsRemote()).toBe(true)
    expect(await engineWait()).toEqual({ kind: "loading" })
    expect(seen).toEqual({ "/engine": `Bearer ${KEY}` })
  })
})
