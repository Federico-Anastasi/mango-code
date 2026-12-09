import { describe, expect, test } from "bun:test"
import { newerState, parseCandidates, parseMeasureState, parsePlan, parsePreview, parseRow, parseRows, parseSend } from "./mango-measure"

const rate = (per_s: number) => ({ per_s, spread: 0.03 })
const measured = { state: "measured", read_1k: rate(3338), read_8k: null, write: rate(206), drifted: false }
const row = (over: object = {}) => ({
  model: "ling",
  place: { cards: ["RTX 3060 Ti"], threads: null },
  conditions: { cards: [], engine: "e", context: 65536, args: [] },
  outcome: measured,
  at: "2026-11-29T20:10:00+01:00",
  current: true,
  today: true,
  ...over,
})

describe("the measure as the bridge tells it", () => {
  test("a row keeps its place, its context in tokens, its two speeds and whether it is to measure again", () => {
    expect(parseRow(row({ current: false }))).toEqual({
      model: "ling",
      place: { cards: ["RTX 3060 Ti"], threads: null },
      context: 65536,
      outcome: { state: "measured", read_1k: rate(3338), read_8k: null, write: rate(206) },
      at: "2026-11-29T20:10:00+01:00",
      stale: true,
      today: true,
    })
    // a row that does not say it holds is to measure again: missing data never passes as a good number
    expect(parseRow(row({ current: undefined, today: undefined }))).toMatchObject({ stale: true, today: false })
    expect(parseRow(row({ current: true }))).toMatchObject({ stale: false })
    expect(parseRow(row({ outcome: { state: "skipped", reason: "No room." } }))?.outcome).toEqual({ state: "skipped", reason: "No room." })
    expect(parseRow(row({ outcome: { state: "failed" } }))?.outcome).toEqual({ state: "failed", reason: "" })
  })

  test("a row that is not whole is left out, and the others stay", () => {
    expect(parseRow(row({ model: "" }))).toBeUndefined()
    expect(parseRow(row({ place: { threads: 4 } }))).toBeUndefined()
    expect(parseRow(row({ outcome: { state: "measured", read_1k: rate(1) } }))).toBeUndefined()
    expect(parseRow(row({ outcome: { state: "maybe" } }))).toBeUndefined()
    expect(parseRow(row({ at: undefined }))).toBeUndefined()
    expect(parseRows([row(), 7, null, row({ model: "qwen" })]).map((r) => r.model)).toEqual(["ling", "qwen"])
    expect(parseRows("nothing")).toEqual([])
  })

  test("the state of a measure under way, with the rows it took and how the last one ended", () => {
    const state = parseMeasureState({
      revision: 7,
      status: "measuring",
      model: "qwen",
      label: "Qwen",
      place: { cards: ["a", "b"], threads: null },
      step: "reading_long",
      done: 2,
      total: 9,
      estimated_seconds_left: 240,
      results: [row(), { broken: true }],
      tries: [{ model: "ling", label: "Ling", place: { cards: ["a"], threads: null } }, { model: "qwen", place: { cards: ["a", "b"], threads: null } }, { model: 4 }],
      rows: [row(), row({ model: "qwen", current: false }), "x"],
      end: null,
    })
    expect(state).toMatchObject({ revision: 7, status: "measuring", label: "Qwen", step: "reading_long", done: 2, total: 9, seconds_left: 240, end: null })
    expect(state?.results.length).toBe(1)
    expect(state?.tries.map((one) => [one.model, one.label])).toEqual([["ling", "Ling"], ["qwen", "qwen"]])
    expect(state?.rows.map((r) => [r.model, r.stale])).toEqual([["ling", false], ["qwen", true]])
    expect(parseMeasureState({ revision: 8, status: "idle", end: { state: "failed", reason: "The engine closed." } })?.end).toEqual({ state: "failed", reason: "The engine closed." })
    expect(parseMeasureState({ revision: 8, status: "idle", end: { state: "cancelled" } })?.end).toEqual({ state: "cancelled" })
    expect(parseMeasureState({ revision: 8, status: "idle", end: { state: "later" } })?.end).toBeNull()
    expect(parseMeasureState({ revision: 8, status: "idle", end: { state: "yielded" } })?.end).toEqual({ state: "yielded" })
  })

  test("a measure says whether it started by itself, and a state that does not say it did not", () => {
    expect(parseMeasureState({ revision: 8, status: "measuring", automatic: true })?.automatic).toBe(true)
    expect(parseMeasureState({ revision: 8, status: "measuring", automatic: false })?.automatic).toBe(false)
    expect(parseMeasureState({ revision: 8, status: "measuring" })?.automatic).toBe(false)
    expect(parseMeasureState({ revision: 8, status: "measuring", automatic: "yes" })?.automatic).toBe(false)
  })

  test("a state with no revision or an unknown status does not read; a step that is not known is none", () => {
    expect(parseMeasureState({ status: "idle" })).toBeUndefined()
    expect(parseMeasureState({ revision: 1, status: "paused" })).toBeUndefined()
    expect(parseMeasureState(null)).toBeUndefined()
    expect(parseMeasureState({ revision: 1, status: "measuring", step: "dancing" })?.step).toBeNull()
  })

  test("an event older than the state shown is left out", () => {
    const [old, current] = [1, 2].map((revision) => parseMeasureState({ revision, status: "idle" })!)
    expect(newerState(current, old)).toBe(false)
    expect(newerState(old, current)).toBe(true)
    expect(newerState(current, current)).toBe(true)
    expect(newerState(undefined, old)).toBe(true)
  })

  test("the models that can be measured and the plan, with what each try is and takes", () => {
    expect(parseCandidates([{ key: "ling", label: "Ling", default: true }, { key: "x" }, { label: "no key" }, 3])).toEqual([
      { key: "ling", label: "Ling", default: true },
      { key: "x", label: "x", default: false },
    ])
    expect(parseCandidates(undefined)).toEqual([])
    const plan = parsePlan({
      estimated_seconds: 90,
      jobs: [
        { model: "ling", label: "Ling", place: { cards: [], threads: 8 }, today: true, estimated_seconds: 60 },
        { model: "qwen", place: { cards: ["a"], threads: null }, today: false, estimated_seconds: 0 },
        { model: "", place: { cards: [] } },
      ],
    })
    expect(plan?.estimated_seconds).toBe(90)
    expect(plan?.jobs).toEqual([
      { model: "ling", label: "Ling", place: { cards: [], threads: 8 }, today: true, estimated_seconds: 60 },
      { model: "qwen", label: "qwen", place: { cards: ["a"], threads: null }, today: false, estimated_seconds: 0 },
    ])
    expect(parsePlan({ jobs: [] })).toBeUndefined()
  })

  test("the sending and the lines that would go: what is not an object is not a line", () => {
    expect(parseSend({ on: true, sent: 3, pending: 1, last: "2026-12-01T10:00:00+01:00" })).toEqual({ on: true, sent: 3, pending: 1, last: "2026-12-01T10:00:00+01:00" })
    expect(parseSend({ on: false })).toEqual({ on: false, sent: 0, pending: 0, last: null })
    expect(parseSend({ sent: 3 })).toBeUndefined()
    expect(parsePreview({ items: [{ a: 1 }, "x", null, [1], { b: 2 }] })).toEqual([{ a: 1 }, { b: 2 }])
    expect(parsePreview(undefined)).toEqual([])
  })
})
