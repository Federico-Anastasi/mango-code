// mango-code: what Settings › Computer says of the measure, from its rows, its plan and the advice. The words are the
// interface's (`language`); nothing here reads the bridge.
import type { useLanguage } from "@/context/language"
import type { Candidate, Plan, Row } from "@/utils/mango-measure"
import { formatRate } from "@/utils/engine-speed"
import type { Advice, MeasurePlace } from "@/utils/mango-state"

type Language = Pick<ReturnType<typeof useLanguage>, "t" | "plural" | "locale">

export const minutes = (seconds: number) => Math.max(1, Math.round(seconds / 60))

/** «RTX 3060 Ti», «3 cards together», «Processor, 8 threads». */
export function placeText(place: MeasurePlace, language: Language) {
  if (place.cards.length === 1) return place.cards[0]
  if (place.cards.length > 1) return language.t("settings.measure.place.cards", { count: place.cards.length })
  return place.threads === null ? language.t("settings.measure.place.processor") : language.plural("settings.measure.place.cpu", place.threads)
}

export type ModelLine = {
  key: string
  label: string
  /** Where the user's choices put the model: its row's, or the plan's when it has none; none without either. */
  place: MeasurePlace | undefined
  row: Row | undefined
  state: "measured" | "stale" | "failed" | "skipped" | "none"
}

/**
 * What the list of models to measure says of one, from the plan of the models chosen: the seconds of its own tries (those of
 * the chosen models add up to the estimate) and where it is tried. The places beyond its own go to the default model, or to the
 * smallest one chosen when the default is left out; a model left out has no seconds.
 */
export function pickLine(model: Candidate, plan: Plan | undefined) {
  const jobs = plan?.jobs.filter((job) => job.model === model.key) ?? []
  const extra = jobs.filter((job) => !job.today)
  const where = extra.some((job) => job.place.cards.length) ? "Cards" : extra.length ? "Processor" : ""
  return {
    seconds: jobs.length ? jobs.reduce((sum, job) => sum + job.estimated_seconds, 0) : undefined,
    note: `settings.measure.pick.${model.default ? "default" : "other"}${where}` as const,
  }
}

/** Each model on the computer: its row where it runs now. */
export function modelLines(candidates: Candidate[], plan: Plan | undefined, rows: Row[]): ModelLine[] {
  return candidates.map((model) => {
    const row = rows.find((r) => r.model === model.key && r.today)
    const place = row?.place ?? plan?.jobs.find((job) => job.model === model.key && job.today)?.place
    const state = !row ? "none" : row.outcome.state === "measured" ? (row.stale ? "stale" : "measured") : row.outcome.state
    return { key: model.key, label: model.label, place, row, state }
  })
}

/** The places the model was tried at, in the order a person reads them: each card, the cards together, the processor by threads. */
export function elsewhereLines(rows: Row[], model: string | undefined) {
  const rank = (place: MeasurePlace) => (place.cards.length === 1 ? 0 : place.cards.length > 1 ? 1 : 2)
  const own = rows.filter((row) => row.model === model).toSorted((a, b) => rank(a.place) - rank(b.place) || (a.place.threads ?? 0) - (b.place.threads ?? 0))
  return own.length > 1 ? own : []
}

/** The models «Measure again» takes: those whose row is missing, old or failed; all of them when every row is good. */
export function startAgain(lines: ModelLine[]) {
  const behind = lines.filter((line) => line.state !== "measured")
  return (behind.length ? behind : lines).map((line) => line.key)
}

/** The day of the last row, in the language; none when no row has one. */
export function startedOn(rows: Row[], locale: string) {
  const last = rows.map((r) => Date.parse(r.at)).filter(Number.isFinite).sort((a, b) => b - a)[0]
  return last === undefined ? undefined : new Intl.DateTimeFormat(locale, { dateStyle: "long" }).format(last)
}

/** What a piece of advice is called and the two numbers that justify it. */
export function adviceLine(advice: Advice, labels: ReadonlyMap<string, string>, language: Language) {
  const { t, plural } = language
  const rate = (value: number) => formatRate(value, language.locale())
  const kind = advice.kind
  if (kind.kind === "threads") {
    return {
      title: plural("settings.measure.advice.threads.title", kind.proposed),
      description: advice.already
        ? t("settings.measure.advice.threads.already", { best: rate(advice.proposed_tok_s) })
        : plural("settings.measure.advice.threads.than", kind.today, { best: rate(advice.proposed_tok_s), today: rate(advice.today_tok_s) }),
    }
  }
  if (kind.kind === "small_models") {
    // what is there already is the proposal: the other number is the one it beats by `gain`
    const other = advice.already ? advice.proposed_tok_s / (1 + advice.gain) : advice.today_tok_s
    const numbers = { best: rate(advice.proposed_tok_s), other: rate(other) }
    return kind.proposed === "one"
      ? { title: t("settings.measure.advice.smallOne", { card: kind.card }), description: t("settings.measure.advice.smallOneAgainst", numbers) }
      : { title: t("settings.measure.advice.smallAll"), description: t("settings.measure.advice.smallAllAgainst", numbers) }
  }
  return {
    title: `${labels.get(kind.model) ?? kind.model} · ${placeText(kind.place, language)}`,
    description: t("settings.measure.advice.place", { best: rate(advice.proposed_tok_s), other: rate(advice.today_tok_s) }),
  }
}
