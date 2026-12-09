// mango-code: the sentences the bar, the Home and the status line share about the model and the downloads.
import { formatFileSize } from "@opencode-ai/session-ui/project-file"
import type { useLanguage } from "@/context/language"
import {
  contextLabel,
  etaParts,
  etaSeconds,
  mainDownload,
  whereCards,
  type Download,
  type MangoState,
  type Proposal,
  type Where,
} from "@/utils/mango-state"

type Language = Pick<ReturnType<typeof useLanguage>, "t" | "intl">

/** The cards a model runs on, by name: «RTX 3060 Ti», «2 cards: RTX 3060 Ti + GTX 1080», or «Processor». */
export function cardsText(where: Pick<Where, "placement" | "gpus"> & { context?: number }, language: Language) {
  if (where.placement === "cpu" || where.gpus.length === 0) return language.t("mango.where.cpu")
  return where.gpus.length === 1
    ? where.gpus[0]
    : language.t("mango.where.cards.named", { count: where.gpus.length, cards: where.gpus.join(" + ") })
}

/** What the model menu says after a model's name: «128K», or «Processor · 32K» for a model that runs much slower there. */
export function whereLine(where: Where | null, language: Language) {
  if (!where) return
  if (where.placement === "cpu" || where.gpus.length === 0) return `${language.t("mango.where.cpu")} · ${contextLabel(where.context)}`
  return contextLabel(where.context)
}

/** Where a model loads, as a sentence goes on: «on the RTX 3060 Ti», «on the cards RTX 3060 Ti + GTX 1080», «on the processor». */
export function onWhere(where: Where, language: Language) {
  const cards = whereCards(where)
  if (!cards || where.gpus.length === 0) return language.t("mango.on.cpu")
  return where.gpus.length === 1
    ? language.t("mango.on.card", { card: cards })
    : language.t("mango.on.cards", { cards })
}

/** The model proposed after a failed start: «It fits on the RTX 3060 Ti alone.» */
export function fitsText(where: Where, language: Language) {
  const cards = whereCards(where)
  if (!cards || where.gpus.length === 0) return language.t("mango.fits.cpu")
  return where.gpus.length === 1
    ? language.t("mango.fits.card", { card: cards })
    : language.t("mango.fits.cards", { cards })
}

/** «45 s», «5 min 12 s»: a time that may last minutes. */
export function secondsText(seconds: number, t: Language["t"]) {
  return seconds < 60
    ? t("mango.status.seconds", { seconds })
    : t("mango.status.minutes", { minutes: Math.floor(seconds / 60), seconds: seconds % 60 })
}

/** «less than a minute», «about 12 minutes», «about 2 h», «about 2 h 5 min». */
export function etaText(seconds: number, language: Language) {
  const eta = etaParts(seconds)
  if (eta.kind === "lessThanMinute") return language.t("mango.eta.lessThanMinute")
  if (eta.kind === "minutes")
    return eta.count === 1 ? language.t("mango.eta.minute") : language.t("mango.eta.minutes", { count: eta.count })
  if (eta.kind === "hours") return language.t("mango.eta.hours", { hours: eta.hours })
  return language.t("mango.eta.hoursMinutes", { hours: eta.hours, minutes: eta.minutes })
}

/** «0.5 of 18.2 GB», «24 MB per second», «about 12 minutes»: what has arrived, how fast, how long still, when known. */
export function downloadParts(download: Download, language: Language) {
  const locale = language.intl()
  const eta = etaSeconds(download)
  return {
    amount: language.t("mango.status.amount", {
      done: formatFileSize(download.done, locale),
      total: formatFileSize(download.total, locale),
    }),
    speed:
      download.bytes_per_second > 0
        ? language.t("mango.status.speed", { speed: formatFileSize(download.bytes_per_second, locale) })
        : undefined,
    eta: eta === undefined ? undefined : etaText(eta, language),
  }
}

/** How far a download is, from 0 to 100. */
export const downloadPercent = (download: Pick<Download, "done" | "total">) =>
  download.total > 0 ? Math.min(100, Math.floor((download.done / download.total) * 100)) : 0

/** A download that did not succeed, with its sentence when it has one. */
export function downloadFailedText(download: Download, language: Language) {
  if (download.engine_only)
    return download.error
      ? language.t("mango.engine.failed", { error: download.error })
      : language.t("mango.engine.failed.bare")
  return download.error
    ? language.t("mango.status.downloadFailed", { model: download.label, error: download.error })
    : language.t("mango.status.downloadFailed.bare", { model: download.label })
}

/** What a download does, as the Home and the status line say it: «Downloading Qwen3.6», «Updating the engine». */
export const downloadTitle = (download: Download, language: Language) =>
  download.engine_only
    ? language.t("mango.engine.updating")
    : language.t("mango.status.download", { model: download.label })

/**
 * The models chosen together that wait for this download to end, said under it: «Qwen3.5-4B comes next.», «2 more
 * models come next.». Nothing for the engine the app came with, or when none waits.
 */
export function queueText(state: MangoState, current: Download, language: Language) {
  if (current.engine_only) return
  const waiting = state.downloads.filter((d) => d.model !== current.model && d.state === "waiting" && !d.engine_only)
  if (waiting.length === 0) return
  return waiting.length === 1
    ? language.t("mango.home.queue.one", { model: waiting[0].label })
    : language.t("mango.home.queue.other", { count: waiting.length })
}

/** A download in pause: «The download of Qwen3.6 is paused», «The engine update is paused». */
export const downloadPausedText = (download: Download, language: Language) =>
  download.engine_only
    ? language.t("mango.engine.paused")
    : language.t("mango.status.downloadPaused", { model: download.label })

export type StatusLine =
  | { kind: "failed"; text: string; proposal: Proposal | null }
  | { kind: "text"; text: string; progress?: number }
  | { kind: "ready"; text: string }
  /** No model on the computer and none coming: the line leads to Models, and the composer does not send. */
  | { kind: "empty"; text: string }

/**
 * The line above the composer, from the most urgent: the download of the processor's engine after «Use the processor»
 * (`coming`), a start that failed (with the proposed model), a load with its
 * seconds («Downloaded.» if the model has just arrived), the cards lent, the other PC's engine that does not answer, the
 * first model's download or the engine the app came with, no model on the computer (`empty`: with a download that
 * stopped, its sentence), a model just ready. Nothing when all is quiet.
 */
export function statusLine(
  input: { state: MangoState; downloaded: ReadonlySet<string>; justReady: boolean; empty?: boolean; coming?: Download },
  language: Language,
): StatusLine | undefined {
  const model = input.state.model
  // After «Use the processor» (`processorEngineComing`): the download of the processor's engine stands where the failure was.
  const coming = input.coming
  if (model.phase === "failed" && coming) {
    if (coming.state === "paused") return { kind: "text", text: language.t("mango.status.processorEngine.paused") }
    if (coming.state === "failed")
      return {
        kind: "text",
        text: coming.error
          ? language.t("mango.status.processorEngine.failed", { error: coming.error })
          : language.t("mango.status.processorEngine.failed.bare"),
      }
    const parts = downloadParts(coming, language)
    return {
      kind: "text",
      text: [language.t("mango.status.processorEngine", { model: model.label }), parts.amount, parts.eta].filter(Boolean).join(" · "),
      progress: downloadPercent(coming),
    }
  }
  if (model.phase === "failed") {
    const reason = model.taken ?? model.reason
    return {
      kind: "failed",
      text: reason
        ? language.t("mango.status.failed", { model: model.label, reason })
        : language.t("mango.status.failed.bare", { model: model.label }),
      proposal: model.proposal,
    }
  }
  if (model.phase === "loading") {
    const where = model.where
    const parts = [
      language.t("mango.status.loading", { model: model.label }),
      where && (whereCards(where) ?? language.t("mango.where.cpu")),
      where && contextLabel(where.context),
      secondsText(model.seconds, language.t),
    ].filter(Boolean)
    const prefix = input.downloaded.has(model.model) ? `${language.t("mango.status.downloaded")} ` : ""
    return { kind: "text", text: prefix + parts.join(" · ") }
  }
  if (model.phase === "switching")
    return { kind: "text", text: language.t("mango.status.switching", { model: model.nextLabel }) }
  if (model.phase === "lent") return { kind: "text", text: language.t("mango.status.lent", { model: model.label }) }
  if (model.phase === "remote" && !model.reachable)
    return { kind: "text", text: language.t("mango.status.remoteDown") }
  if (model.phase === "none") {
    const download = mainDownload(input.state)
    const stopped = input.empty ? ("empty" as const) : ("text" as const)
    if (!download) return input.empty ? { kind: "empty", text: language.t("mango.status.empty") } : undefined
    if (download.state === "failed") return { kind: stopped, text: downloadFailedText(download, language) }
    if (download.state === "paused") return { kind: stopped, text: downloadPausedText(download, language) }
    const parts = downloadParts(download, language)
    return {
      kind: "text",
      text: [downloadTitle(download, language), parts.amount, parts.eta]
        .filter(Boolean)
        .join(" · "),
      progress: downloadPercent(download),
    }
  }
  if (model.phase !== "ready" || !input.justReady) return
  const context = contextLabel(model.where.context)
  if (model.where.placement === "cpu" || model.where.gpus.length === 0)
    return { kind: "ready", text: language.t("mango.status.ready.cpu", { model: model.label, context }) }
  return {
    kind: "ready",
    text: language.t("mango.status.ready.gpu", {
      model: model.label,
      cards: model.where.gpus.join(" + "),
      context,
    }),
  }
}

/** The one-line notice the engine's state may carry: the model runs, the user should know. */
export function stateNotice(state: MangoState) {
  if (state.model.phase !== "ready") return
  return state.model.notice?.trim() || undefined
}
