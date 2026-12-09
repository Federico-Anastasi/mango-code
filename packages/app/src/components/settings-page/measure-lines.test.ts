import { describe, expect, test } from "bun:test"
import type { Advice } from "@/utils/mango-state"
import type { Candidate, Plan, Row } from "@/utils/mango-measure"
import {
  adviceLine,
  elsewhereLines,
  minutes,
  modelLines,
  pickLine,
  placeText,
  startAgain,
  startedOn,
} from "./measure-lines"

/** The words of the interface, with the keys in place of the sentences. */
const t = (key: string, params?: Record<string, unknown>) => (params ? `${key} ${JSON.stringify(params)}` : key)
const plural = (key: string, count: number, params?: Record<string, unknown>) => t(`${key}.${count === 1 ? "one" : "other"}`, { ...params, count })
const language = { t, plural, locale: () => "en" } as never

const one = { cards: ["RTX 3060 Ti"], threads: null }
const all = { cards: ["RTX 3060 Ti", "GTX 1080", "GTX 1660 SUPER"], threads: null }
const cpu = (threads: number) => ({ cards: [], threads })
const rate = (per_s: number) => ({ per_s, spread: 0.02 })

const row = (model: string, place: Row["place"], over: Partial<Row> = {}): Row => ({
  model,
  place,
  context: 65536,
  outcome: { state: "measured", read_1k: rate(3338), read_8k: null, write: rate(206) },
  at: "2026-11-29T20:10:00+01:00",
  stale: false,
  today: false,
  ...over,
})
const job = (model: string, place: Row["place"], today: boolean) => ({ model, label: model.toUpperCase(), place, today, estimated_seconds: 60 })
const candidates: Candidate[] = [
  { key: "ling", label: "Ling", default: true },
  { key: "qwen", label: "Qwen", default: false },
  { key: "lfm", label: "LFM", default: false },
]
const plan: Plan = {
  estimated_seconds: 600,
  jobs: [job("ling", one, true), job("qwen", all, true), job("lfm", all, true), job("ling", cpu(8), false), job("ling", cpu(16), false), job("ling", all, false)],
}

describe("the lines of the measure", () => {
  test("minutes are rounded and never say zero", () => {
    expect([0, 20, 29, 30, 90, 600].map(minutes)).toEqual([1, 1, 1, 1, 2, 10])
  })

  test("a place is its card, or the cards together, or the processor with its threads", () => {
    expect(placeText(one, language)).toBe("RTX 3060 Ti")
    expect(placeText(all, language)).toBe('settings.measure.place.cards {"count":3}')
    expect(placeText(cpu(8), language)).toBe('settings.measure.place.cpu.other {"count":8}')
    expect(placeText(cpu(1), language)).toBe('settings.measure.place.cpu.one {"count":1}')
    expect(placeText({ cards: [], threads: null }, language)).toBe("settings.measure.place.processor")
  })

  test("each model to measure: the seconds of its own tries in the plan of the models chosen, and where it is tried", () => {
    expect(candidates.map((model) => pickLine(model, plan))).toEqual([
      { seconds: 240, note: "settings.measure.pick.defaultCards" },
      { seconds: 60, note: "settings.measure.pick.other" },
      { seconds: 60, note: "settings.measure.pick.other" },
    ])
    // the default left out: the places beyond its own go to another model; a model left out has no seconds
    const without = { estimated_seconds: 180, jobs: [job("qwen", all, true), job("lfm", all, true), job("lfm", cpu(8), false)] }
    expect(candidates.map((model) => pickLine(model, without))).toEqual([
      { seconds: undefined, note: "settings.measure.pick.default" },
      { seconds: 60, note: "settings.measure.pick.other" },
      { seconds: 120, note: "settings.measure.pick.otherProcessor" },
    ])
    expect(pickLine(candidates[0], undefined)).toEqual({ seconds: undefined, note: "settings.measure.pick.default" })
  })

  test("each model on the computer has its line: its row where it runs, to measure again, or not measured", () => {
    const rows = [row("ling", one, { today: true }), row("qwen", all, { stale: true, today: true }), row("ling", cpu(8))]
    const lines = modelLines(candidates, plan, rows)
    expect(lines.map((l) => [l.key, l.state])).toEqual([
      ["ling", "measured"],
      ["qwen", "stale"],
      ["lfm", "none"],
    ])
    expect(lines[0].row?.place).toEqual(one)
    expect(lines[2].place).toEqual(all)
  })

  test("a model that failed or was skipped says so, and a model with no row is not measured", () => {
    const rows = [row("ling", one, { today: true, outcome: { state: "failed", reason: "The engine closed." } }), row("qwen", all, { today: true, outcome: { state: "skipped", reason: "No room." } })]
    expect(modelLines(candidates, plan, rows).map((l) => l.state)).toEqual(["failed", "skipped", "none"])
    // with no plan a model that has no row has no place to show either
    expect(modelLines(candidates, undefined, rows).map((l) => [l.state, l.place])).toEqual([["failed", one], ["skipped", all], ["none", undefined]])
  })

  test("the places the default model was tried at: the card, the cards together, the processor by threads, with what each found", () => {
    const rows = [row("ling", cpu(16)), row("ling", one), row("ling", all), row("ling", cpu(8), { stale: true }), row("qwen", all)]
    expect(elsewhereLines(rows, "ling").map((l) => [placeText(l.place, language), l.stale])).toEqual([
      ["RTX 3060 Ti", false],
      ['settings.measure.place.cards {"count":3}', false],
      ['settings.measure.place.cpu.other {"count":8}', true],
      ['settings.measure.place.cpu.other {"count":16}', false],
    ])
    expect(elsewhereLines([row("ling", one)], "ling")).toEqual([])
    expect(elsewhereLines(rows, undefined)).toEqual([])
  })

  test("measuring again takes the models whose row is missing, old or failed, or all of them when none is", () => {
    const rows = [row("ling", one, { today: true }), row("qwen", all, { stale: true, today: true })]
    expect(startAgain(modelLines(candidates, plan, rows))).toEqual(["qwen", "lfm"])
    const fine = [row("ling", one, { today: true }), row("qwen", all, { today: true }), row("lfm", all, { today: true })]
    expect(startAgain(modelLines(candidates, plan, fine))).toEqual(["ling", "qwen", "lfm"])
  })

  test("the day of the measure is the last row's, written in the language", () => {
    const rows = [row("ling", one, { at: "2026-11-29T20:10:00+01:00" }), row("qwen", all, { at: "2026-12-01T09:00:00+01:00" })]
    expect(startedOn(rows, "en-GB")).toContain("2026")
    expect(startedOn(rows, "en-GB")).toContain("1 December")
    expect(startedOn([], "en-GB")).toBeUndefined()
    expect(startedOn([row("ling", one, { at: "not a date" })], "en-GB")).toBeUndefined()
  })
})

describe("the advice", () => {
  const advice = (kind: Advice["kind"], over: Partial<Advice> = {}): Advice => ({ id: "x", kind, today_tok_s: 11, proposed_tok_s: 13, gain: 0.18, already: false, applied: false, ...over })
  const labels = new Map([["ling", "Ling"]])

  test("the threads: the best number of threads with its speed, and what the ones in use write", () => {
    const line = adviceLine(advice({ kind: "threads", today: 16, proposed: 8 }), labels, language)
    expect(line.title).toBe('settings.measure.advice.threads.title.other {"count":8}')
    expect(line.description).toContain('"best":"13"')
    expect(line.description).toContain('"today":"11"')
    expect(line.description).toContain('"count":16')
  })

  test("the threads that are already the best say that other numbers are slower", () => {
    const line = adviceLine(advice({ kind: "threads", today: 8, proposed: 8 }, { already: true, today_tok_s: 13 }), labels, language)
    expect(line.description).toBe('settings.measure.advice.threads.already {"best":"13"}')
  })

  test("the small models: one card or all together, with the speed of each; what is there already gives the other from the gain", () => {
    const toOne = adviceLine(advice({ kind: "small_models", proposed: "one", card: "RTX 3060 Ti" }, { today_tok_s: 124, proposed_tok_s: 206, gain: 206 / 124 - 1 }), labels, language)
    expect(toOne.title).toBe('settings.measure.advice.smallOne {"card":"RTX 3060 Ti"}')
    expect(toOne.description).toBe('settings.measure.advice.smallOneAgainst {"best":"206","other":"124"}')
    const already = adviceLine(advice({ kind: "small_models", proposed: "all", card: "RTX 3060 Ti" }, { already: true, today_tok_s: 206, proposed_tok_s: 206, gain: 206 / 98 - 1 }), labels, language)
    expect(already.title).toBe("settings.measure.advice.smallAll")
    expect(already.description).toBe('settings.measure.advice.smallAllAgainst {"best":"206","other":"98"}')
  })

  test("a place: the model by its name (its key when it is not on the computer) and where it would be", () => {
    const here = adviceLine(advice({ kind: "place", model: "ling", place: one }), labels, language)
    expect(here.title).toBe("Ling · RTX 3060 Ti")
    expect(here.description).toBe('settings.measure.advice.place {"best":"13","other":"11"}')
    expect(adviceLine(advice({ kind: "place", model: "gone", place: cpu(8) }), labels, language).title).toContain("gone · ")
  })
})
