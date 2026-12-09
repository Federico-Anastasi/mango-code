// mango-code: the measure of the computer as the app's bridge tells it (`window.__MANGO_DESKTOP__.computer`), read without
// trusting the shape: what is not right is left out, so a screen shows less and never breaks. Pure functions only: the
// reading and the event are in `components/settings-page/measure-state.ts`.
import { count, record, text, parsePlace, type MeasurePlace } from "@/utils/mango-state"

export type Rate = { per_s: number; spread: number }

export type Outcome =
  | { state: "measured"; read_1k: Rate; read_8k: Rate | null; write: Rate }
  | { state: "skipped" | "failed"; reason: string }

/**
 * One model at one place. `stale`: the numbers were taken with another card, driver, engine or context than today's.
 * `today`: the place the user's choices give the model now.
 */
export type Row = {
  model: string
  place: MeasurePlace
  /** The context, in tokens, the model had when it was tried. */
  context: number
  outcome: Outcome
  /** RFC 3339. */
  at: string
  stale: boolean
  today: boolean
}

export type Step = "memory" | "loading" | "reading" | "reading_long" | "writing"

/** `yielded`: a measure that started by itself stopped because the model or the cards were asked for. */
export type End = { state: "finished" | "cancelled" | "yielded" } | { state: "failed"; reason: string }

/** A model at a place, as the measure under way tries it. */
export type Try = { model: string; label: string; place: MeasurePlace }

export type MeasureState = {
  revision: number
  status: "idle" | "measuring" | "restoring"
  model: string | null
  label: string | null
  place: MeasurePlace | null
  step: Step | null
  done: number
  total: number
  seconds_left: number | null
  /** The rows that arrived in this measure. */
  results: Row[]
  /** The tries of this measure, in order: the one at `done` is under way while `model` is set, those after it wait. */
  tries: Try[]
  /** Every row of the file, also after the app was closed and opened again. */
  rows: Row[]
  end: End | null
  /** The measure under way, or the last one, started by itself because the sending is on, not by the user. */
  automatic: boolean
}

/** A model the measure can try. */
export type Candidate = { key: string; label: string; default: boolean }

/** A try the measure would make: `today`: where the user's choices put the model. */
export type Job = { model: string; label: string; place: MeasurePlace; today: boolean; estimated_seconds: number }

export type Plan = { jobs: Job[]; estimated_seconds: number }

/** The measure's side of the desktop bridge; absent in a browser that is not the app's window (a phone). */
export const computerBridge = () => window.__MANGO_DESKTOP__?.computer

/** The sending of the measures: `last` is the date of the last one that went. */
export type Send = { on: boolean; sent: number; pending: number; last: string | null }

const STATUSES = new Set(["idle", "measuring", "restoring"])
const STEPS = new Set<string>(["memory", "loading", "reading", "reading_long", "writing"])

function parseRate(value: unknown): Rate | undefined {
  const raw = record(value)
  const [per, spread] = [count(raw?.per_s), count(raw?.spread)]
  return per === undefined ? undefined : { per_s: per, spread: spread ?? 0 }
}

function parseOutcome(value: unknown): Outcome | undefined {
  const raw = record(value)
  if (raw?.state === "skipped" || raw?.state === "failed") return { state: raw.state, reason: text(raw.reason) ?? "" }
  if (raw?.state !== "measured") return
  const [read, write] = [parseRate(raw.read_1k), parseRate(raw.write)]
  return read && write ? { state: "measured", read_1k: read, read_8k: parseRate(raw.read_8k) ?? null, write } : undefined
}

export function parseRow(value: unknown): Row | undefined {
  const raw = record(value)
  const [model, place, outcome, at] = [text(raw?.model), parsePlace(raw?.place), parseOutcome(raw?.outcome), text(raw?.at)]
  if (!raw || !model || !place || !outcome || !at) return
  return { model, place, context: count(record(raw.conditions)?.context) ?? 0, outcome, at, stale: raw.current !== true, today: raw.today === true }
}

export const parseRows = (value: unknown) => (Array.isArray(value) ? value : []).flatMap((item) => parseRow(item) ?? [])

function parseEnd(value: unknown): End | null {
  const raw = record(value)
  if (raw?.state === "finished" || raw?.state === "cancelled" || raw?.state === "yielded") return { state: raw.state }
  return raw?.state === "failed" ? { state: "failed", reason: text(raw.reason) ?? "" } : null
}

export function parseMeasureState(value: unknown): MeasureState | undefined {
  const raw = record(value)
  const revision = count(raw?.revision)
  if (!raw || revision === undefined || typeof raw.status !== "string" || !STATUSES.has(raw.status)) return
  return {
    revision,
    status: raw.status as MeasureState["status"],
    model: text(raw.model) ?? null,
    label: text(raw.label) ?? null,
    place: parsePlace(raw.place) ?? null,
    step: typeof raw.step === "string" && STEPS.has(raw.step) ? (raw.step as Step) : null,
    done: count(raw.done) ?? 0,
    total: count(raw.total) ?? 0,
    seconds_left: count(raw.estimated_seconds_left) ?? null,
    results: parseRows(raw.results),
    tries: (Array.isArray(raw.tries) ? raw.tries : []).flatMap((item) => {
      const one = record(item)
      const [model, place] = [text(one?.model), parsePlace(one?.place)]
      return model && place ? [{ model, label: text(one?.label) ?? model, place }] : []
    }),
    rows: parseRows(raw.rows),
    end: parseEnd(raw.end),
    automatic: raw.automatic === true,
  }
}

/** An answer older than the state shown (an event that arrives after a later read) is left out. */
export const newerState = (shown: MeasureState | undefined, next: MeasureState) => !shown || next.revision >= shown.revision

export function parseCandidates(value: unknown): Candidate[] {
  return (Array.isArray(value) ? value : []).flatMap((item) => {
    const raw = record(item)
    const [key, label] = [text(raw?.key), text(raw?.label)]
    return key ? [{ key, label: label ?? key, default: raw?.default === true }] : []
  })
}

export function parsePlan(value: unknown): Plan | undefined {
  const raw = record(value)
  const total = count(raw?.estimated_seconds)
  if (!raw || total === undefined || !Array.isArray(raw.jobs)) return
  return {
    estimated_seconds: total,
    jobs: raw.jobs.flatMap((item) => {
      const job = record(item)
      const [model, place] = [text(job?.model), parsePlace(job?.place)]
      if (!job || !model || !place) return []
      return [{ model, label: text(job.label) ?? model, place, today: job.today === true, estimated_seconds: count(job.estimated_seconds) ?? 0 }]
    }),
  }
}

export function parseSend(value: unknown): Send | undefined {
  const raw = record(value)
  if (!raw || typeof raw.on !== "boolean") return
  return { on: raw.on, sent: count(raw.sent) ?? 0, pending: count(raw.pending) ?? 0, last: text(raw.last) ?? null }
}

/** The exact objects that would go, one per line of the preview; what is not an object is left out. */
export function parsePreview(value: unknown) {
  const items = record(value)?.items
  return (Array.isArray(items) ? items : []).flatMap((item) => {
    const line = record(item)
    return line ? [line] : []
  })
}
