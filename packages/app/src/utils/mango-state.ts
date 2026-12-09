// mango-code: the model, the downloads and the catalog as the agent's `/mango/state`, `/mango/models` and
// `/mango/computer` tell them, read without trusting the shape: what is not right is left out,
// so a screen shows less and never breaks, and the log says how many models were left out. Only pure functions here: the
// reading is in `context/mango.tsx`.
import type { MangoModelChoices } from "@/utils/mango-desktop"

export type Where = { placement: "gpu" | "cpu"; gpus: string[]; context: number }
export type Proposal = { model: string; label: string; where: Where }

export type ModelState =
  | { phase: "none" }
  | { phase: "loading"; model: string; label: string; seconds: number; where: Where | null }
  /** The model picked waits for the answer in progress of `model`, which runs; `next` starts when that answer ends. */
  | { phase: "switching"; model: string; label: string; where: Where; next: string; nextLabel: string }
  | { phase: "ready"; model: string; label: string; where: Where; notice: string | null }
  | { phase: "failed"; model: string; label: string; reason: string; detail: string | null; taken: string | null; proposal: Proposal | null }
  | { phase: "lent"; model: string; label: string }
  | { phase: "remote"; models: string[]; reachable: boolean }

export type Download = {
  model: string
  label: string
  state: "active" | "waiting" | "paused" | "failed"
  done: number
  total: number
  bytes_per_second: number
  error: string | null
  /** The model's files are on the disk: it brings only the engine the app came with. */
  engine_only: boolean
  /** With `waiting`: the label of the download it waits behind; `null` when it waits for no other. */
  waiting_for: string | null
}

export type MangoState = {
  revision: number
  catalog_revision: number
  model: ModelState
  default_model: string | null
  /** The model of new conversations when it is an external server's, `<server>/<model>`. */
  server_model: string | null
  /** The name the user reads for `server_model`. */
  server_label: string | null
  downloads: Download[]
  /** The model of the image engine that stayed on after a picture; none while the engine is off. */
  image_loaded: string | null
  /** While a side request has the engine on another model: the model the conversations stay on. */
  conversation_model: string | null
}

export type Verdict = {
  fits: boolean
  where: Where | null
  reason: string
  speed: "very_slow" | "slow" | "fair" | "quick" | null
  fastest: boolean
  /** A model of the user that the count does not know: its memory is estimated, the verdict may be wrong. */
  estimated: boolean
}

export const SAMPLING_KEYS = ["temperature", "top_p", "top_k", "min_p", "presence_penalty", "repeat_penalty"] as const

export type Sampling = Partial<Record<(typeof SAMPLING_KEYS)[number], number>>

export type CatalogEntry = {
  key: string
  label: string
  about: string
  images: boolean
  /** Added by the user («Another model»). */
  user: boolean
  /** Its files that the user chose on the computer, where they are: «Remove» takes it off the list and leaves them. */
  ownFiles: string[]
  /** The folder that holds its downloaded files when the user moved them out of the models folder. */
  placedIn?: string
  present: boolean
  /** On the computer, waiting for the new version of its engine, which the update brings: it stays in its row. */
  waitsEngine: boolean
  /** Its files are on the computer: downloading it brings only its engine, and `bytes` is the engine's. */
  weightsOnDisk: boolean
  /** The harness the model is trained on, when the catalog gives it: the user cannot change it. */
  harness: string | null
  /** What a download brings here: its files and the engine that are missing; for a model on the computer, its files. */
  bytes: number
  /** What its files weigh, wherever they are. */
  fileBytes: number
  verdict: Verdict
  recommended: boolean
  choices: MangoModelChoices
  /**
   * The choices possible here: places, contexts offered with the current choice, and the levels of reasoning the model's
   * template offers: `["off", "on"]` or `["low", "medium", "high"]`, none when it offers nothing (or the model is not on the
   * computer yet).
   */
  limits: {
    where: MangoModelChoices["where"][]
    context: number[]
    reasoning: string[]
    /** The level of `reasoning` the model takes when none is chosen; `null` when it is not known. */
    reasoningDefault: string | null
  }
  sampling: Sampling | null
}

/** A model that makes pictures, as the settings list it (`image_models` of `/mango/models`). */
export type ImageModelEntry = {
  key: string
  label: string
  /** The catalog's line under its name; empty if it has none. */
  about: string
  license: string | null
  /** Its files and the image engine are on the computer. */
  present: boolean
  /** Its files are on the computer: downloading it brings only the image engine, and `bytes` is the engine's. */
  weightsOnDisk: boolean
  /** What a download brings; for a model that is there, what its files weigh. */
  bytes: number
  /** Where it draws: the cards, or the processor. Whether it fits is not told: it is not measured. */
  draws: { placement: "gpu" | "cpu"; gpus: string[] }
}

export type ImageModels = {
  models: ImageModelEntry[]
  /** The model that makes a picture when a request names none. */
  default: string | null
}

/** Where a model runs in a measure: the cards by name, none for the processor, and the threads of the processor. */
export type MeasurePlace = { cards: string[]; threads: number | null }

/**
 * What the measure proposes, with the two numbers that justify it, in tokens written each second. `gain`: how much more the
 * proposal writes, as a fraction of what is there. `already`: what is there is the proposal. `applied`: it was taken from here
 * and can be put back.
 */
export type Advice = {
  id: string
  kind:
    | { kind: "threads"; today: number; proposed: number }
    | { kind: "small_models"; proposed: "one" | "all"; card: string }
    | { kind: "place"; model: string; place: MeasurePlace }
  today_tok_s: number
  proposed_tok_s: number
  gain: number
  already: boolean
  applied: boolean
}

export type Computer = {
  /** `shared`: the integrated graphics that borrows the PC's memory; `memory_mib` is then what a model can count on. */
  gpus: { name: string; memory_mib: number; shared: boolean; used: boolean; note: string }[]
  small_models: "one" | "all"
  cpu: string
  cores: number
  ram_mib: number
  /** `drives`: the real files of the models by drive, the largest first, those behind links in the folder included. */
  disk: { path: string; used_bytes: number; free_bytes: number; drives: { drive: string; bytes: number }[] }
  /** `update`: the app came with a new version of the engine, and models on the disk wait for it. */
  engine: { label: string; installed: boolean; update: boolean }
  tailored: { models: number } | null
  /** Cards left out by their number among identical ones (`name #2`) that are not here, while one of that name is. */
  gone: string[]
  measure: { advice: Advice[] }
}

export const record = (value: unknown) =>
  value && typeof value === "object" && !Array.isArray(value) ? (value as Record<string, unknown>) : undefined
export const text = (value: unknown) => (typeof value === "string" ? value : undefined)
export const count = (value: unknown) =>
  typeof value === "number" && Number.isFinite(value) && value >= 0 ? value : undefined
export const strings = (value: unknown) =>
  Array.isArray(value) ? value.filter((v): v is string => typeof v === "string") : []

export function parseWhere(value: unknown): Where | null {
  const raw = record(value)
  const context = count(raw?.context)
  if (!raw || (raw.placement !== "gpu" && raw.placement !== "cpu") || context === undefined) return null
  return { placement: raw.placement, gpus: strings(raw.gpus), context }
}

export function parseModelState(value: unknown): ModelState {
  const raw = record(value)
  const model = text(raw?.model)
  const label = text(raw?.label) ?? model
  switch (raw?.phase) {
    case "loading":
      if (!model || !label) break
      return { phase: "loading", model, label, seconds: count(raw.seconds) ?? 0, where: parseWhere(raw.where) }
    case "switching": {
      const where = parseWhere(raw.where)
      const next = text(raw.next)
      if (!model || !label || !where || !next) break
      return { phase: "switching", model, label, where, next, nextLabel: text(raw.next_label) ?? next }
    }
    case "ready": {
      const where = parseWhere(raw.where)
      if (!model || !label || !where) break
      return { phase: "ready", model, label, where, notice: text(raw.notice) ?? null }
    }
    case "failed": {
      if (!model || !label) break
      const proposal = record(raw.proposal)
      const proposed = text(proposal?.model)
      const where = parseWhere(proposal?.where)
      return {
        phase: "failed",
        model,
        label,
        reason: text(raw.reason) ?? "",
        detail: text(raw.detail) || null,
        taken: text(raw.taken) || null,
        proposal: proposed && where ? { model: proposed, label: text(proposal?.label) ?? proposed, where } : null,
      }
    }
    case "lent":
      if (!model || !label) break
      return { phase: "lent", model, label }
    case "remote":
      // An app older than `reachable` does not say it: the other PC is taken as answering.
      return {
        phase: "remote",
        models: strings(raw.models),
        reachable: raw.reachable !== false,
      }
  }
  return { phase: "none" }
}

const DOWNLOAD_STATES = new Set(["active", "waiting", "paused", "failed"])

export function parseState(value: unknown): MangoState | undefined {
  const raw = record(value)
  const revision = count(raw?.revision)
  if (!raw || revision === undefined) return
  const downloads = (Array.isArray(raw.downloads) ? raw.downloads : []).flatMap((item): Download[] => {
    const d = record(item)
    const model = text(d?.model)
    if (!d || !model || !DOWNLOAD_STATES.has(d.state as string)) return []
    return [
      {
        model,
        label: text(d.label) ?? model,
        state: d.state as Download["state"],
        done: count(d.done) ?? 0,
        total: count(d.total) ?? 0,
        bytes_per_second: count(d.bytes_per_second) ?? 0,
        error: text(d.error) ?? null,
        engine_only: d.engine_only === true,
        waiting_for: text(d.waiting_for) ?? null,
      },
    ]
  })
  return {
    revision,
    catalog_revision: count(raw.catalog_revision) ?? 0,
    model: parseModelState(raw.model),
    default_model: text(raw.default_model) ?? null,
    server_model: text(raw.server_model) ?? null,
    server_label: text(raw.server_label) ?? null,
    downloads,
    image_loaded: text(raw.image_loaded) ?? null,
    conversation_model: text(raw.conversation_model) ?? null,
  }
}

const SPEEDS = new Set(["very_slow", "slow", "fair", "quick"])
const WHERE_CHOICES = new Set(["auto", "one", "all", "cpu", "pick"])
const STYLES = new Set(["recommended", "precise", "creative"])
const REASONING_LEVELS = new Set(["off", "on", "low", "medium", "high"])

/**
 * The models that read: one without its verdict, its choices or its limits is left out (the settings could not show it
 * whole), and the log (the app's `ui.log`) says how many. `undefined` when the answer is not a list of models, or none of
 * its models reads: the interface then says it cannot read them, not that there are none.
 */
export function parseCatalog(value: unknown): CatalogEntry[] | undefined {
  const items = record(value)?.models
  if (!Array.isArray(items)) return
  const read = items.flatMap((item): CatalogEntry[] => {
    const m = record(item)
    const key = text(m?.key)
    const verdict = record(m?.verdict)
    const choices = parseChoices(m?.choices)
    const limits = parseLimits(m?.limits)
    if (!m || !key || typeof m.present !== "boolean" || !verdict || !choices || !limits) return []
    return [
      {
        key,
        label: text(m.label) ?? key,
        about: text(m.about) ?? "",
        images: m.images === true,
        user: m.user === true,
        ownFiles: strings(m.own_files),
        placedIn: text(m.placed_in),
        present: m.present,
        waitsEngine: m.waits_engine === true,
        weightsOnDisk: m.present === true || m.waits_engine === true || m.weights_on_disk === true,
        harness: text(m.harness) ?? null,
        bytes: count(m.bytes) ?? 0,
        fileBytes: count(m.files_bytes) ?? 0,
        recommended: m.recommended === true,
        verdict: {
          fits: verdict.fits === true,
          where: parseWhere(verdict.where),
          reason: text(verdict.reason) ?? "",
          speed: SPEEDS.has(verdict.speed as string) ? (verdict.speed as Verdict["speed"]) : null,
          fastest: verdict.fastest === true,
          estimated: verdict.estimated === true,
        },
        choices,
        limits,
        sampling: parseSampling(m.sampling),
      },
    ]
  })
  if (read.length < items.length)
    console.error(`/mango/models: ${items.length - read.length} of the models could not be read and were left out`)
  if (items.length > 0 && read.length === 0) return
  return read
}

/**
 * The models that make pictures, from the same answer as the catalog. `undefined` when the answer has none (an app older
 * than the pictures): the settings then show no group, rather than an empty one. One that does not read is left out, and
 * the log says how many.
 */
export function parseImageModels(value: unknown): ImageModels | undefined {
  const raw = record(value)
  const items = raw?.image_models
  if (!Array.isArray(items)) return
  const models = items.flatMap((item): ImageModelEntry[] => {
    const m = record(item)
    const key = text(m?.key)
    const draws = record(m?.where)
    if (!m || !key || typeof m.present !== "boolean" || (draws?.placement !== "gpu" && draws?.placement !== "cpu"))
      return []
    return [
      {
        key,
        label: text(m.label) ?? key,
        about: text(m.about) ?? "",
        license: text(m.license) ?? null,
        present: m.present,
        weightsOnDisk: m.weights_on_disk === true,
        bytes: count(m.bytes) ?? 0,
        draws: { placement: draws.placement, gpus: strings(draws.gpus) },
      },
    ]
  })
  if (models.length < items.length)
    console.error(
      `/mango/models: ${items.length - models.length} of the picture models could not be read and were left out`,
    )
  return { models, default: text(raw?.image_default) ?? null }
}

function parseChoices(value: unknown): MangoModelChoices | undefined {
  const raw = record(value)
  if (!raw || !WHERE_CHOICES.has(raw.where as string) || !STYLES.has(raw.style as string)) return
  if (raw.context !== null && count(raw.context) === undefined) return
  if (raw.reasoning !== null && !REASONING_LEVELS.has(raw.reasoning as string)) return
  // absent when the model uses the default harness (the app leaves it out of the file)
  if (raw.harness !== undefined && raw.harness !== null && typeof raw.harness !== "string") return
  const sampling = parseSampling(raw.sampling)
  if (!sampling) return
  return {
    where: raw.where as MangoModelChoices["where"],
    gpus: strings(raw.gpus),
    context: raw.context as number | null,
    style: raw.style as MangoModelChoices["style"],
    reasoning: raw.reasoning as string | null,
    sampling,
    harness: (raw.harness as string | undefined) ?? null,
  }
}

function parseLimits(value: unknown): CatalogEntry["limits"] | undefined {
  const raw = record(value)
  if (!raw || !Array.isArray(raw.where) || !Array.isArray(raw.context)) return
  if (!raw.where.every((w) => WHERE_CHOICES.has(w)) || !raw.context.every((c) => count(c) !== undefined)) return
  return {
    where: raw.where as MangoModelChoices["where"][],
    context: raw.context as number[],
    reasoning: strings(raw.reasoning).filter((level) => REASONING_LEVELS.has(level)),
    reasoningDefault: REASONING_LEVELS.has(raw.reasoning_default as string) ? (raw.reasoning_default as string) : null,
  }
}

function parseSampling(value: unknown): Sampling | null {
  const raw = record(value)
  if (!raw) return null
  return Object.fromEntries(SAMPLING_KEYS.flatMap((key) => (typeof raw[key] === "number" ? [[key, raw[key]]] : [])))
}

export function parsePlace(value: unknown): MeasurePlace | undefined {
  const raw = record(value)
  if (!raw || !Array.isArray(raw.cards)) return
  return { cards: strings(raw.cards), threads: count(raw.threads) ?? null }
}

function parseAdvice(value: unknown): Advice | undefined {
  const raw = record(value)
  const kind = record(raw?.kind)
  const id = text(raw?.id)
  const [today, proposed, gain] = [count(raw?.today_tok_s), count(raw?.proposed_tok_s), count(raw?.gain)]
  if (!raw || !kind || !id || today === undefined || proposed === undefined || gain === undefined) return
  const common = { id, today_tok_s: today, proposed_tok_s: proposed, gain, already: raw.already === true, applied: raw.applied === true }
  if (kind.kind === "threads") {
    const [now, next] = [count(kind.today), count(kind.proposed)]
    return now === undefined || next === undefined ? undefined : { ...common, kind: { kind: "threads", today: now, proposed: next } }
  }
  if (kind.kind === "small_models") {
    return kind.proposed === "one" || kind.proposed === "all" ? { ...common, kind: { kind: "small_models", proposed: kind.proposed, card: text(kind.card) ?? "" } } : undefined
  }
  const [model, place] = [text(kind.model), parsePlace(kind.place)]
  return kind.kind === "place" && model && place ? { ...common, kind: { kind: "place", model, place } } : undefined
}

/** The computer, or `undefined` when what Computer and the Home show of it is missing: processor, memory, disk, engine. */
export function parseComputer(value: unknown): Computer | undefined {
  const raw = record(value)
  const disk = record(raw?.disk)
  const engine = record(raw?.engine)
  const cpu = text(raw?.cpu)
  const cores = count(raw?.cores)
  const ram = count(raw?.ram_mib)
  if (!raw || !disk || !engine || cpu === undefined || cores === undefined || ram === undefined) return
  const tailored = count(record(raw.tailored)?.models)
  const advice = record(raw.measure)?.advice
  return {
    gpus: (Array.isArray(raw.gpus) ? raw.gpus : []).flatMap((item) => {
      const g = record(item)
      const name = text(g?.name)
      return g && name
        ? [
            {
              name,
              memory_mib: count(g.memory_mib) ?? 0,
              shared: g.shared === true,
              used: g.used !== false,
              note: text(g.note) ?? "",
            },
          ]
        : []
    }),
    small_models: raw.small_models === "all" ? "all" : "one",
    cpu,
    cores,
    ram_mib: ram,
    disk: {
      path: text(disk.path) ?? "",
      used_bytes: count(disk.used_bytes) ?? 0,
      free_bytes: count(disk.free_bytes) ?? 0,
      drives: (Array.isArray(disk.drives) ? disk.drives : []).flatMap((item) => {
        const entry = record(item)
        const drive = text(entry?.drive)
        const bytes = count(entry?.bytes)
        return drive && bytes !== undefined ? [{ drive, bytes }] : []
      }),
    },
    engine: { label: text(engine.label) ?? "", installed: engine.installed === true, update: engine.update === true },
    tailored: tailored === undefined ? null : { models: tailored },
    gone: (Array.isArray(raw.gone) ? raw.gone : []).flatMap((item) => text(item) ?? []),
    measure: { advice: (Array.isArray(advice) ? advice : []).flatMap((item) => parseAdvice(item) ?? []) },
  }
}

/** Answers do not overtake each other: one older than the state shown (a slow read after a choice) is left out. */
export const newer = (shown: MangoState | undefined, next: MangoState) => !shown || next.revision >= shown.revision

/**
 * The model has just become ready, from the state shown before: no model was ready then, or another one. Not only
 * after a load seen: a load can end between two reads (a small model, or a read slowed by the catalog that a model
 * just arrived changes), and a download would go straight to ready. The first read, with nothing shown, is not a change.
 */
export function becameReady(shown: MangoState | undefined, next: MangoState) {
  if (!shown || next.model.phase !== "ready") return false
  return shown.model.phase !== "ready" || shown.model.model !== next.model.model
}

/** A download that will bring a model: one that runs or waits its turn. */
export const downloading = (state: MangoState) =>
  state.downloads.some((d) => d.state === "active" || d.state === "waiting")

/**
 * A message sent now waits in the interface instead of going to the engine: the model is loading, the cards are
 * lent, a download will bring the first model, the start failed (it leaves when another model is chosen or a retry
 * works), or the other PC's engine does not answer. With a model ready, or nothing on the way, it goes as usual.
 */
export function messageWaits(state: MangoState | undefined) {
  if (!state) return false
  const model = state.model
  if (model.phase === "loading" || model.phase === "switching" || model.phase === "lent" || model.phase === "failed") return true
  if (model.phase === "remote") return !model.reachable
  return model.phase === "none" && downloading(state)
}

/**
 * No model on the computer, none on its way and none of a server for the new conversations: a message would have no
 * model to leave with nor one to wait for, so the composer does not send until one is chosen in Models. Before the catalog has answered nothing is known.
 */
export function noModel(state: MangoState | undefined, catalog: CatalogEntry[] | undefined) {
  if (!state || !catalog || state.model.phase !== "none" || downloading(state) || state.server_model) return false
  return !catalog.some((m) => m.present)
}

/** The waiting messages can leave: a model is ready here, or the other PC's engine answers. */
export function canSend(state: MangoState | undefined) {
  const model = state?.model
  return model?.phase === "ready" || (model?.phase === "remote" && model.reachable)
}

/**
 * The interface's first start: no model on the computer (nor the engine of another PC). Models whose files are there,
 * waiting for the engine the app came with, are not a first start.
 */
export function firstRun(state: MangoState | undefined, catalog: CatalogEntry[] | undefined) {
  if (!state || !catalog || state.model.phase !== "none" || engineUpdate(state)) return false
  return catalog.length > 0 && !catalog.some((m) => m.present)
}

/** The download that brings the engine the app came with to the models on the disk. */
export const engineUpdate = (state: MangoState) => state.downloads.find((d) => d.engine_only)

/** The model to propose at the first start: the catalog's, or the first that fits. */
export function recommended(catalog: CatalogEntry[]) {
  return catalog.find((m) => m.recommended) ?? catalog.find((m) => m.verdict.fits)
}

/** How long a download still takes, in seconds; undefined while its speed is not known. */
export function etaSeconds(download: Pick<Download, "done" | "total" | "bytes_per_second">) {
  if (download.bytes_per_second <= 0 || download.total <= download.done) return
  return Math.ceil((download.total - download.done) / download.bytes_per_second)
}

/** Context tokens as the user reads them: «128K», K being 1024 tokens. */
export const contextLabel = (tokens: number) => `${Math.round(tokens / 1024)}K`

/** The disk of the models' folder as the user names it: its drive («C:»), or the folder where it has none. */
export const diskDrive = (path: string) => /^[a-z]:/i.exec(path)?.[0].toUpperCase() ?? path

/** Where a model runs, as a line says it: the cards by name, or the processor. */
export const whereCards = (where: Where) => (where.placement === "cpu" ? undefined : where.gpus.join(" + "))

/**
 * A project whose folder is gone is told with the folder that held it, the two parts of its path before the last:
 * `C:\Users\Ada\Desktop\Progetti\sito\sito` is in «Progetti\sito».
 */
export const missingParent = (worktree: string) =>
  worktree
    .split(/[\\/]+/)
    .filter(Boolean)
    .slice(-3, -1)
    .join("\\")

/** A wait as a person says it: under a minute, minutes rounded up, whole hours, or hours and minutes. */
export function etaParts(seconds: number) {
  if (seconds < 60) return { kind: "lessThanMinute" as const }
  const minutes = Math.ceil(seconds / 60)
  if (minutes < 60) return { kind: "minutes" as const, count: minutes }
  if (minutes % 60 === 0) return { kind: "hours" as const, hours: minutes / 60 }
  return { kind: "hoursMinutes" as const, hours: Math.floor(minutes / 60), minutes: minutes % 60 }
}

/** The download the line speaks of: the one running, otherwise the first that needs the user (paused or failed). */
export function mainDownload(state: MangoState) {
  return (
    state.downloads.find((d) => d.state === "active") ??
    state.downloads.find((d) => d.state === "failed") ??
    state.downloads.find((d) => d.state === "paused") ??
    state.downloads.find((d) => d.state === "waiting")
  )
}

/**
 * A model of the app is offered in the menus when its files are on the disk, with its engine or without; with the other
 * PC's engine, each of the agent's. Before the catalog has answered none is: a model that is not on the disk must not be offered.
 */
export function offered(state: MangoState | undefined, catalog: CatalogEntry[] | undefined, key: string) {
  if (state?.model.phase === "remote") return true
  const model = catalog?.find((m) => m.key === key)
  return catalog !== undefined && (model === undefined || model.weightsOnDisk)
}

/** What a model that is asked to write needs: offered, and its engine there. */
export const startable = (state: MangoState | undefined, catalog: CatalogEntry[] | undefined, key: string) =>
  offered(state, catalog, key) && (state?.model.phase === "remote" || !engineMissing(catalog, key))

/** The model's files are on the disk and its engine is not, nor on its way by itself: the user must download it. */
export const engineMissing = (catalog: CatalogEntry[] | undefined, key: string) => {
  const model = catalog?.find((m) => m.key === key)
  return !!model && !model.present && !model.waitsEngine && model.weightsOnDisk
}

/**
 * The model the conversations follow, to keep their model the same as the engine's: the one a side request (the rewrite
 * of a picture's description) found in use while it has the engine on another; otherwise the one the engine is on or going
 * to, or with no model in use the one being downloaded, which the app loads as soon as it arrives. While the model picked
 * waits for an answer in progress, the conversation that is answering (`answering`) stays on the model that answers.
 */
export function conversationModel(state: MangoState | undefined, answering = false) {
  if (state?.conversation_model) return state.conversation_model
  const model = state?.model
  if (model?.phase === "switching") return answering ? model.model : model.next
  if (model?.phase === "loading" || model?.phase === "ready") return model.model
  const download = state && comingDownload(state)
  if (download && !download.engine_only) return download.model
}

/**
 * The model to put in the place of the one a conversation names when it is no longer on the computer (taken off it, or
 * its entry removed): the model of new conversations if it is there, otherwise the first that is. None when the named
 * model is there, is the one the engine runs or a download brings, or no model is left.
 */
export function replacementModel(state: MangoState | undefined, catalog: CatalogEntry[] | undefined, key: string) {
  if (!state || !catalog || state.model.phase === "remote" || conversationModel(state) === key) return
  if (catalog.find((m) => m.key === key)?.present) return
  const present = catalog.filter((m) => m.present)
  return (present.find((m) => m.key === state.default_model) ?? present[0])?.key
}

/**
 * The line that tells a replaced model is out of use: «no longer on the computer» only when its files are gone; with its
 * files on the disk it is not usable at the moment (the card is busy, or the engine it needs now has not arrived).
 */
export function replacedLine(catalog: CatalogEntry[] | undefined, key: string) {
  return catalog?.find((m) => m.key === key)?.weightsOnDisk ? "mango.unavailable" : "mango.gone"
}

/**
 * The model whose start was refused because other programs hold its cards, when it may run on the processor and does not already:
 * «Use the processor» is offered beside «Retry», and the user chooses. Nothing for any other failure.
 */
export function processorOffer(state: MangoState | undefined, catalog: CatalogEntry[] | undefined) {
  const model = state?.model
  if (model?.phase !== "failed" || !model.taken) return
  const entry = catalog?.find((m) => m.key === model.model)
  if (!entry || entry.choices.where === "cpu" || !entry.limits.where.includes("cpu")) return
  return entry
}

/**
 * After «Use the processor» (the model refused now runs on the processor), the download that brings the processor's engine:
 * it stands where the failure was, and the model starts when it arrives.
 */
export function processorEngineComing(state: MangoState | undefined, catalog: CatalogEntry[] | undefined) {
  const model = state?.model
  if (model?.phase !== "failed") return
  if (catalog?.find((m) => m.key === model.model)?.choices.where !== "cpu") return
  return state?.downloads.find((d) => d.model === model.model)
}

/** The engine on its way for the model whose start failed: the bar names the model and the download. */
export function failedModelEngine(state: MangoState) {
  const model = state.model
  if (model.phase !== "failed") return
  return state.downloads.find((d) => d.model === model.model && (d.state === "active" || d.state === "waiting"))
}

/** With no model in use, the download on its way (running or waiting its turn): the one the bar names. */
export function comingDownload(state: MangoState) {
  const download = mainDownload(state)
  if (state.model.phase === "none" && (download?.state === "active" || download?.state === "waiting")) return download
}

/**
 * What the Home shows on the right: the other PC's engine that does not answer, the engine the app came with arriving
 * while no model is in use, the models that cannot be read (`unreadable`: never taken for none), the first model's
 * download, the welcome with the model to choose (nothing on the computer yet), or the Home as usual. The welcome comes
 * once the computer is read (`computerPending`: not yet, and the Home shows nothing for those few milliseconds): its card
 * is above the rest and would push it down.
 */
export function homeView(state: MangoState | undefined, catalog: CatalogEntry[] | undefined, unreadable = false, computerPending = false) {
  if (!state) return "usual" as const
  if (state.model.phase === "remote") return state.model.reachable ? ("usual" as const) : ("remote" as const)
  if (state.model.phase === "none" && engineUpdate(state)) return "engine" as const
  if (state.model.phase === "none" && !catalog && unreadable) return "unreadable" as const
  // the conversations go to a server: nothing to download first
  if (state.server_model) return "usual" as const
  if (!firstRun(state, catalog)) return "usual" as const
  if (mainDownload(state)) return "downloading" as const
  return computerPending ? ("pending" as const) : ("welcome" as const)
}

/** What the chosen models weigh together. */
export const chosenBytes = (catalog: CatalogEntry[], keys: readonly string[]) =>
  catalog.filter((m) => keys.includes(m.key)).reduce((total, m) => total + m.bytes, 0)

/** A model seen downloading: what the announcement of its arrival says, and the catalog revision at which it was seen gone. */
/** `engine`: what arrived is an engine, of the models that waited for it (`update`) or of one moved to the processor (`processor`). */
export type Watched = { label: string; engine: false | "update" | "processor"; gone?: number }
export type Arrival = { key: string; label: string; engine: Watched["engine"] }

/**
 * What arrived: the models seen downloading that are no longer in the downloads and that the catalog now has on the
 * computer, taken out of `watched`. One that is gone and is not on the computer when the catalog read at its revision
 * (cancelled, removed) is forgotten without a word. `engine`: it was the engine of a model already on the computer.
 * Read from the state and the catalog the whole app shares, so that it does not depend on the page the user is on.
 */
export function arrivalsStep(
  watched: Map<string, Watched>,
  state: MangoState,
  catalog: CatalogEntry[] | undefined,
  catalogRevision: number | undefined,
  catalogRead: boolean,
) {
  const arrived: Arrival[] = []
  const coming = new Set(state.downloads.map((download) => download.model))
  for (const download of state.downloads) {
    const entry = catalog?.find((model) => model.key === download.model)
    watched.set(download.model, {
      label: entry?.label ?? download.label,
      engine: !download.engine_only || entry?.waitsEngine !== true ? false : entry.choices.where === "cpu" ? "processor" : "update",
    })
  }
  for (const [key, one] of watched) {
    if (coming.has(key)) continue
    one.gone ??= state.catalog_revision
    if (catalog?.find((model) => model.key === key)?.present) {
      arrived.push({ key, label: one.label, engine: one.engine })
      watched.delete(key)
    } else if (catalogRead && catalogRevision !== undefined && catalogRevision >= one.gone) watched.delete(key)
  }
  return arrived
}

/**
 * The models seen downloading that have not started yet: «Downloaded.» and «Loading …» are said of them when they load. The
 * engine of a model that was already on the computer is not a model downloaded.
 */
export function downloadedModels(seen: ReadonlySet<string>, state: MangoState) {
  const model = state.model
  const ended = (model.phase === "ready" || model.phase === "failed") && model.model
  const active = state.downloads.filter((d) => d.state === "active" && !d.engine_only).map((d) => d.model)
  return [...new Set([...seen, ...active])].filter((key) => key !== ended)
}
