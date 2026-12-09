import { createSignal } from "solid-js"
import { previewKind } from "@opencode-ai/session-ui/project-file"
import type { Platform } from "@/context/platform"
import type { UpdaterPlatform, UpdaterState } from "@/updater"
import type { Sampling } from "@/utils/mango-state"

/** The user's choices for one model. */
export type MangoModelChoices = {
  where: "auto" | "one" | "all" | "cpu" | "pick"
  /** The cards by name, only with `where: "pick"`. */
  gpus: string[]
  /** `null`: the largest that fits. */
  context: number | null
  style: "recommended" | "precise" | "creative"
  /** A level the model's template offers (`limits.reasoning`): `off` or `on`, or `low`, `medium` or `high`. `null`: as the model wants, which is its last level. */
  reasoning: string | null
  /** The values the user chose one by one, over the style's; a missing one is the style's. */
  sampling: Sampling
  /** The harness the agent uses with the model (`/mango/harness`); `null`: the default one. */
  harness: string | null
}

/** Bridge to the Mango Code desktop app: the app (Tauri) defines it in every page, a normal browser does not. */
export type MangoDesktop = {
  pickDirectories(opts?: { title?: string; multiple?: boolean; directory?: string }): Promise<string[] | null>
  /** Where "New project" creates projects when no other folder is chosen. */
  projectsFolder(): Promise<string>
  /** Creates `<parent>\<name>` (without `parent`, in the default folder) and returns its path. */
  createProject(name: string, parent?: string): Promise<string>
  /**
   * Files for a message, chosen in the Windows picker: one body (the length of a JSON header in 4 bytes, the header
   * `[{ name, size }]`, the files' bytes one after the other), or null if the user cancels. `extensions` are listed before all files.
   */
  pickFiles(opts: { title: string; extensions: string[] }): Promise<ArrayBuffer | null>
  readClipboardImage(): Promise<ArrayBuffer | null>
  openExternal(url: string): Promise<void>
  /** A notification of Windows with the app's name and icon; `onClick` runs when it is clicked, once the window is in front. */
  notify?(title: string, body: string, onClick?: () => void): Promise<void>
  /** The last section of the settings the tray asked and not read yet; reading it empties it. */
  pendingSettings(): Promise<{ section: string } | null>
  /**
   * The size of the window's page: the browser's zoom (1 = 100%), the same as Ctrl+ and Ctrl-. `set` gives the zoom set,
   * within 25% and 500%; every change, from here or from the keys, arrives as "mango-zoom" on window with the zoom.
   */
  zoom?: { get(): Promise<number>; set(zoom: number): Promise<number> }
  /**
   * "Report a problem": logs, PC details, (if asked) the window and the files the user chose go to Mango Code, the
   * first three anonymized and the files as they are: `{ sent: true }`.
   * A build without the report address saves a file on the Desktop and opens a GitHub issue: `{ sent: false, file }`.
   */
  reportProblem(report?: { error?: string; note?: string; screenshot?: boolean; files?: File[] }): Promise<{ sent: boolean; file?: string }>
  /** What a report may carry (`maxBytes`: the user's files together). */
  reportInfo(): Promise<{ maxBytes: number; attachments: boolean; screenshot: boolean }>
  /** The app's logs folder in File Explorer. */
  openLogs(): Promise<void>
  /** The answer to `mango-close-notice`: `true` the notice is up and the window stays, `false` the window goes now. */
  closeNoticeAnswer?(shown: boolean): Promise<void>
  /** "OK" on the notice of the first X: the app remembers it was read and hides the window. */
  closeNoticeSeen?(): Promise<void>
  /** Automatic updates: the app checks the GitHub releases and downloads the new version; install() restarts into it.
   *  `automatic`: the check of each start is on; setAutomatic() saves that choice. */
  updates?: {
    state(): Promise<MangoUpdateReport>
    check(): Promise<MangoUpdateReport>
    /**
     * Turns the check at each start on or off, and gives the new report. It rejects like `models`. An app before 0.1.4
     * has neither this nor `automatic` in its report: the page then leaves the choice off.
     */
    setAutomatic?(automatic: boolean): Promise<MangoUpdateReport>
    install(): Promise<void>
  }
  /** The files the agent wrote, by absolute path: they reject with { code, message } (not_found, blocked_type, ...). */
  fileInfo(path: string): Promise<{ size: number; isDir: boolean }>
  openPath(path: string): Promise<void>
  revealPath(path: string): Promise<void>
  /**
   * The models to download: one runs at a time, the others wait. The downloads themselves are in the control server's
   * state (`/mango/state`). They reject with `{ code: "refused", message }`, where `message` is the sentence to show;
   * `code` is `"token"` for a refusal of Hugging Face that the user's token answers.
   */
  models?: {
    download(keys: string[]): Promise<void>
    /** Keeps what has arrived. */
    pause(key: string): Promise<void>
    resume(key: string): Promise<void>
    /** Deletes what has arrived. */
    cancel(key: string): Promise<void>
    /** The model loaded when the app opens; `null`: the first on the computer. */
    setDefault(key: string | null): Promise<void>
    /** The model that makes a picture when a request names none; `null`: the catalog's. */
    setImageDefault(key: string | null): Promise<void>
    /** Where the model runs and how. If it is the one in use and its place or context changed, it loads again after the answer in progress. */
    setChoices(key: string, choices: MangoModelChoices): Promise<void>
    /** «Use the processor» after a start refused for the cards: «Where it runs» becomes the processor, its engine comes if missing, it starts. */
    runOnProcessor(key: string): Promise<void>
    /**
     * Takes the model off the computer; if it is the one in use it is stopped first. A model the user added also leaves
     * the list, and the files the user chose stay where they are.
     */
    remove(key: string): Promise<void>
    openFolder(): Promise<void>
  }
  /**
   * Where the models are kept. They reject like `models`. `move` and `use` start the app again on the new folder (the page
   * is reloaded), `moveModel` does not. The progress and the end of a move arrive as `mango-models-dir` on window, with a
   * `MangoModelsDirMove` as `detail`; the end of the last move stays in `state()` until the next one begins. A move that left
   * something in the old folder, or whose app could not start again by itself (`reason`), waits in `moved` until `restart`.
   */
  modelsDir?: {
    state(): Promise<MangoModelsDir>
    /** What moving the models to `dir` would do; nothing changes. */
    preview(dir: string): Promise<MangoMovePreview>
    /** Moves the models and starts the app again. Answers as soon as it has begun. */
    move(dir: string): Promise<void>
    /** Uses a folder that has files of its own as it is (nothing moves) and starts the app again. */
    use(dir: string): Promise<void>
    /** Stops a move that has not written the choice yet. */
    cancel(): Promise<void>
    /** Starts the app again after a move that is `moved`, once the user has seen what stayed behind. */
    restart(): Promise<void>
    /** What putting one model's files in `dir` (without it: back in the models folder) would do. */
    previewModel(key: string, dir?: string): Promise<MangoPlacePreview>
    /** Puts one model's files there; the app goes on, and the model starts, downloads and is removed there. */
    moveModel(key: string, dir?: string): Promise<void>
  }
  /**
   * «Another model»: a model from Hugging Face or a GGUF on the computer, added to the user's list. They reject like
   * `models`: `code` `"token"` when the user's token answers the refusal.
   */
  otherModels?: {
    /**
     * A name searches Hugging Face; a link (or `owner/name`, a result's id) gives the analysis of that repo at once, or
     * the model of the catalog it is the repo of.
     */
    search(text: string): Promise<MangoOtherFound>
    /** The analysis of a GGUF on the computer. */
    analyze(what: { file: string }): Promise<MangoAnalysis>
    /** The Windows file picker for a GGUF; `null` if the user cancels. */
    pickFile(): Promise<string | null>
    /**
     * Puts a quantization of an analysis in the user's list: the models list shows it, to download or ready. Answers the key of
     * the catalog's model instead when the files chosen are that model's own: nothing is added, the model runs from them.
     */
    add(candidate: { key: string; entry: unknown }): Promise<string | null>
    /** Takes a model that is not on the computer out of the user's list (`models.remove` takes one that is there). */
    remove(key: string): Promise<void>
  }
  /** The Hugging Face token, kept in the Windows Credential Manager: the page never reads it back. They reject like `models`. */
  token?: {
    status(): Promise<boolean>
    /** Checks it with Hugging Face, then saves it. */
    save(token: string): Promise<void>
    remove(): Promise<void>
  }
  /** The computer's choices about the models. They reject like `models`. */
  computer?: {
    /** A graphics card, by name, is used by the models or left out of them. */
    setGpuUsed(name: string, used: boolean): Promise<void>
    /** Where a model that fits one card runs. */
    setSmallModels(smallModels: "one" | "all"): Promise<void>
    /** «How it is tuned»: the folder of the skill that tunes Mango Code on this PC, to give to a frontier AI. */
    openOptimize(): Promise<void>
    /**
     * «Update the engine»: the models on the disk that wait for the engine the app came with are queued, their download
     * brings only the engine. It answers the sentence to show.
     */
    updateEngine(): Promise<string>
    /**
     * «Measure this computer». The answers are read by `utils/mango-measure.ts`. `measureModels`: what can be measured;
     * `measurePlan`: the tries, with their estimate, before anything starts; `measure` starts and answers at once, rejecting
     * with the sentence that says why it did not start; `measureState`, and `mango-measure` on the window at every change of it;
     * `adviceApply` takes a piece of advice as a choice, `adviceRemove` puts it back.
     */
    measureModels(): Promise<unknown>
    measurePlan(models: string[]): Promise<unknown>
    measure(models: string[]): Promise<void>
    measureCancel(): Promise<void>
    measureState(): Promise<unknown>
    adviceApply(id: string): Promise<void>
    adviceRemove(id: string): Promise<void>
    /**
     * «Send the measures anonymously»: `measureSendState` and `mango-measure-send` on the window at every change of it;
     * `measureSendSet` answers the new state; `measureSendPreview` the exact lines that would go now.
     */
    measureSendState(): Promise<unknown>
    measureSendSet(on: boolean): Promise<unknown>
    measureSendPreview(): Promise<unknown>
  }
  /** «Lend the engine to my PCs»: the other PCs of the user use this one's models with a code. */
  engineShare?: MangoEngineShare
  /** «Use the engine of another PC»: connect checks the code with that PC and the app starts again on its engine. */
  engineRemote?: MangoEngineRemote
  /** «Use a server»: OpenAI-compatible servers whose models the agent uses beside the local ones. */
  servers?: MangoServers
  /** The "Preview" panel (native browser inside the window). Only in the desktop app. */
  preview?: MangoPreview
  /** "Also in my Chrome" in the settings: the choice applies to the next browser request. */
  chrome?: MangoChrome
  /** The Team: the OpenRouter key and the choices of the "Team" settings page. */
  team?: MangoTeam
  /** "From your phone" in the settings: the service that brings the web UI to the phone. */
  phone?: MangoPhone
  /** Dictation (the microphone in the chat), a choice of the user: its models download in the background when it is turned on. */
  dictation?: MangoDictation
  /** What the interface remembers, kept by the app on disk (`ui-state.ts` reads and writes it). */
  uiState?: MangoUiState
}

/**
 * One change of the interface's state: `value` set, or the key removed when there is none. `superseded` holds the old
 * values that the copy of the browser's storage found replaced by the app's own (`entries/<key>`, `drafts/<key>`).
 */
export type MangoUiStateOp = { area: "entries" | "drafts" | "superseded"; key: string; value?: string }

/**
 * `preferred`: the page is served from the port the app prefers, the one the browser's old storage belongs to, and
 * `oldOrigin` is the address of that origin.
 * `imported`: that old storage was already copied. `old`: that storage as the app read it, while it is not copied.
 * `restored`: the state file could not be read and this is the copy kept before the last write.
 */
export type MangoUiStateSnapshot = {
  entries: Record<string, string>
  drafts: Record<string, string>
  imported: boolean
  preferred: boolean
  oldOrigin: string
  restored: boolean
  old: { entries: Record<string, string>; drafts: Record<string, string> } | null
}

/**
 * They reject with { code, message }: `unreadable` is a state file the app cannot read (`message` says which, and what to
 * do). The attachments of the drafts are named by the hex SHA-256 of their bytes.
 */
export type MangoUiState = {
  load(): Promise<MangoUiStateSnapshot>
  apply(ops: MangoUiStateOp[]): Promise<void>
  markImported(): Promise<void>
  putBlob(id: string, bytes: ArrayBuffer): Promise<void>
  getBlob(id: string): Promise<ArrayBuffer | null>
  /** The answer to the app's request to write what the page holds (the window event `mango-ui-state-flush`): `written` is false when it could not. */
  flushed(token: number, written: boolean): Promise<void>
}

/**
 * What the app says of the updates: the state, whether the check at each start is on (the user's choice), and
 * `checked_at`, when the last check that got an answer ended (milliseconds since 1970), null before one.
 */
export type MangoUpdateReport = UpdaterState & { automatic?: boolean; checked_at?: number | null }

/** A repo of Hugging Face found by name; `gated`: it asks to accept terms, and the token, to download it. */
export type MangoSearchResult = { id: string; downloads: number; likes: number; gated: boolean }

export type MangoOtherFound =
  | { type: "results"; results: MangoSearchResult[] }
  | { type: "analysis"; repo: string; analysis: MangoAnalysis }
  /** The repo of a model of the catalog: it is already among the tested ones, tuned for Mango Code. */
  | { type: "tested"; key: string; label: string }

/**
 * How a quantization would run here, with or without the image encoder; `placement` null: it does not fit. `context`:
 * the one it would run with, null if it does not fit.
 */
export type MangoFit = {
  bytes: number
  placement: "gpu" | "cpu" | null
  context: number | null
  /** The cards it would take, by name: none on the processor or when it does not fit. */
  gpus: string[]
  speed: "very_slow" | "slow" | "fair" | "quick" | null
  reason: string
  entry: unknown
}

/** A quantization, with the same one with the image encoder if the repo has it. `recommended`: the one proposed. */
export type MangoVariant = MangoFit & {
  name: string
  key: string
  recommended: boolean
  with_images: MangoFit | null
}

/**
 * What the app says of a model before adding it (`engine_cfg::other_models::Analysis`). `estimated`: Mango Code does not
 * know this kind of model yet, its memory is estimated from the weight of its files; the first warning says so.
 */
export type MangoAnalysis = {
  name: string
  source: "hugging-face" | "local"
  gated: boolean
  estimated: boolean
  variants: MangoVariant[]
  warnings: { severe: boolean; text: string }[]
}

/** Where the other PCs reach the engine; `code` (`mango://ip:port/key`) is copied, never shown. */
export type MangoShareAccess = { address: string; code: string }

export type MangoEngineShareState = {
  enabled: boolean
  listening: boolean
  port: number
  /** Why the port is not open even though it is on. */
  error: string | null
  /** On the home network; null if off or without a network. */
  home: MangoShareAccess | null
  /** From outside with Tailscale; null if off or without Tailscale. */
  away: MangoShareAccess | null
}

/** They reject with { code, message }: `message` is the sentence to show. */
export type MangoEngineShare = {
  state(): Promise<MangoEngineShareState>
  setEnabled(enabled: boolean): Promise<MangoEngineShareState>
  /** A new key: the codes given before no longer work. */
  newKey(): Promise<MangoEngineShareState>
}

/** `price`: US dollars per million tokens, when the service says it. */
export type MangoServerModel = { id: string; label: string; ctx: number; images: boolean; price?: { input: number; output: number } }

export type MangoServersState = {
  list: { id: string; label: string; url: string; key: boolean; models: MangoServerModel[] }[]
  /** The model of new conversations, when it is a server's. */
  default: { server: string; model: string } | null
}

export type MangoServers = {
  state(): Promise<MangoServersState>
  /** Checks the server and saves it, then the app starts again; `context` when the server does not say it (nothing saved). */
  add(address: string, key?: string, context?: number, asDefault?: boolean): Promise<{ context: number | null }>
  /** Reads the models again: `gone` is the name of the default model of new conversations if it is no longer there, `context` the smallest context of the models before and after, if it changed. */
  refresh(id: string): Promise<{ gone: string | null; context: { from: number; to: number } | null }>
  /** The app starts again without it. */
  remove(id: string): Promise<void>
  /** `null`: back to the local default. */
  setDefault(server: string | null, model: string | null): Promise<void>
}

/** They reject with { code, message } (bad_code, rejected, unreachable, no_models, not_mango): `message` is the sentence to show. */
export type MangoEngineRemote = {
  connect(code: string): Promise<void>
  /** Back to the engine of this PC: the app starts again. */
  disconnect(): Promise<void>
}

/** `waiting`: on, it downloads as soon as the app is ready. `ready`: the microphone works. */
export type MangoDictationState = {
  enabled: boolean
  status: "off" | "waiting" | "downloading" | "ready" | "error"
  doneMb: number
  sizeMb: number
  error: string | null
}

/** Changes arrive as the `mango-dictation` event on window. */
export type MangoDictation = {
  state(): Promise<MangoDictationState>
  /** Saves the choice; off also deletes the models. */
  setEnabled(enabled: boolean): Promise<MangoDictationState>
}

/** A link for the phone (with the key) and its QR as SVG. */
export type MangoPhoneAccess = {
  address: string
  link: string
  qr: string
  /** Windows calls this network public (a café's): the link travels in the clear for whoever is on it. */
  public: boolean
}

export type MangoPhoneState = {
  enabled: boolean
  listening: boolean
  port: number
  /** Why the port is not open even though it is on. */
  error: string | null
  /** On the home network; null if off or without a network. */
  home: MangoPhoneAccess | null
  /** From outside with Tailscale; null if off or if Tailscale is not there. */
  away: MangoPhoneAccess | null
}

export type MangoPhone = {
  state(): Promise<MangoPhoneState>
  setEnabled(enabled: boolean): Promise<MangoPhoneState>
  /** A new key: the previous link is no longer valid and the phones that joined must join again. */
  newKey(): Promise<MangoPhoneState>
}

/** Address, title and loading state of the panel, as the webview engine sees them. */
export type MangoPreviewState = { url: string; title: string; loading: boolean; failed: string | null; visible: boolean }

export type MangoPreview = {
  /**
   * Rectangle of the placeholder in the page (CSS pixels), zoom, and how round its corners are (CSS pixels; the two bottom ones,
   * or all four with `roundTop`): the native panel overlaps it.
   */
  place(rect: { x: number; y: number; width: number; height: number; dpr: number; zoom: number; radius: number; roundTop: boolean; visible: boolean }): Promise<void>
  go(url: string): Promise<void>
  nav(action: "back" | "forward" | "reload" | "stop"): Promise<void>
  state(): Promise<MangoPreviewState>
  /** The page as it is, a PNG of the panel's size; rejects with { code, message } when it cannot be taken. */
  capture(): Promise<ArrayBuffer>
  /** The panel's page in the default Windows browser. */
  openExternal(): Promise<void>
  /** A PDF, a picture or a web page the agent wrote, by absolute path; rejects with { code, message } (not_found, blocked_type, too_large, ...). */
  openFile(path: string): Promise<void>
}

export type MangoChrome = {
  info(): Promise<{ installed: boolean; debugging: boolean; enabled: boolean }>
  setEnabled(enabled: boolean): Promise<void>
}

export type MangoTeamInfo = {
  /** Whether the Team has a key; it never goes through the page. */
  key: boolean
  /** The key is the one given for the OpenRouter server (Settings › Connections), not one saved on the Team page. */
  serverKey: boolean
  agents: number
  max: number
  manager: string
  agent: string
  models: { key: string; label: string }[]
}

/** setKey, removeKey and save restart the agent; they reject with { code, message }: invalid_key, invalid_choices, io. */
export type MangoTeam = {
  info(): Promise<MangoTeamInfo>
  setKey(key: string): Promise<void>
  removeKey(): Promise<void>
  save(agents: number, manager: string, agent: string): Promise<void>
}

declare global {
  interface Window {
    __MANGO_DESKTOP__?: MangoDesktop
  }
}

/** Error of the app commands: `code` chooses the text to show, `message` is the technical detail. */
export type MangoDesktopError = { code: string; message: string }

export function mangoDesktopError(cause: unknown): MangoDesktopError {
  if (cause && typeof cause === "object" && "code" in cause && "message" in cause) return cause as MangoDesktopError
  // a resource's error: Solid wraps a refusal of the bridge, which is not an Error, in one that keeps it as its cause
  if (cause instanceof Error && cause.cause && typeof cause.cause === "object" && !(cause.cause instanceof Error))
    return mangoDesktopError(cause.cause)
  return { code: "io", message: cause instanceof Error ? cause.message : String(cause) }
}

const externalProtocols = new Set(["http:", "https:", "mailto:"])

/** Functions of the web platform that go through the bridge inside the desktop app. */
export function mangoPlatform(
  bridge: MangoDesktop,
): Pick<
  Platform,
  | "pickNativeDirectories"
  | "pickNativeFiles"
  | "projectsFolder"
  | "createProjectFolder"
  | "readClipboardImage"
  | "openExternal"
  | "projectFiles"
  | "updater"
> {
  return {
    updater: bridge.updates ? mangoUpdater(bridge.updates) : undefined,
    async pickNativeDirectories(opts) {
      const picked = await bridge.pickDirectories(opts)
      if (!picked) return null
      return opts?.multiple ? picked : (picked[0] ?? null)
    },
    async pickNativeFiles(opts) {
      const body = await bridge.pickFiles(opts)
      if (!body) return null
      const headerEnd = 4 + new DataView(body).getUint32(0)
      const header: { name: string; size: number }[] = JSON.parse(new TextDecoder().decode(body.slice(4, headerEnd)))
      return header.map((file, index) => {
        const start = headerEnd + header.slice(0, index).reduce((sum, before) => sum + before.size, 0)
        return new File([body.slice(start, start + file.size)], file.name)
      })
    },
    projectsFolder: () => bridge.projectsFolder(),
    createProjectFolder: (name, parent) => bridge.createProject(name, parent),
    projectFiles: {
      info: (path) => bridge.fileInfo(path),
      // a PDF, a picture or a web page opens in the panel; the other documents in their Windows program
      open: (path) => (previewKind(path) && bridge.preview ? bridge.preview.openFile(path) : bridge.openPath(path)),
      reveal: (path) => bridge.revealPath(path),
    },
    async readClipboardImage() {
      const png = await bridge.readClipboardImage()
      if (!png) return null
      return new File([png], `pasted-image-${Date.now()}.png`, { type: "image/png" })
    },
    openExternal(value) {
      if (!URL.canParse(value)) return
      const url = new URL(value)
      if (!externalProtocols.has(url.protocol)) return
      bridge.openExternal(url.href).catch((cause: unknown) => console.error("external link not opened", cause))
    },
  }
}

/** The browser's own steps of zoom (those of Ctrl+ and Ctrl-), from 25% to 500%. */
const ZOOM_STEPS = [0.25, 0.33, 0.5, 0.67, 0.75, 0.8, 0.9, 1, 1.1, 1.25, 1.5, 1.75, 2, 2.5, 3, 4, 5]

/** The step after `zoom` going bigger (`1`) or smaller (`-1`); at an end, the end. A zoom between two steps goes to the next. */
export function nextZoom(zoom: number, direction: 1 | -1) {
  if (direction > 0) return ZOOM_STEPS.find((step) => step > zoom + 0.005) ?? ZOOM_STEPS.at(-1)!
  return ZOOM_STEPS.findLast((step) => step < zoom - 0.005) ?? ZOOM_STEPS[0]
}

/** True only inside the Mango Code desktop app (the bridge is there); a normal browser stays as it is. */
export function inMangoDesktop() {
  return typeof window !== "undefined" && !!window.__MANGO_DESKTOP__
}

/**
 * The updater of the web UI (Install-and-restart button in the title bar, notice, Settings > Help) on top of the
 * app's: the state starts from the app and then follows its "mango-update" events.
 */
function mangoUpdater(updates: NonNullable<MangoDesktop["updates"]>): UpdaterPlatform {
  const [state, setState] = createSignal<UpdaterState>({ status: "idle" })
  const [automatic, setAutomatic] = createSignal(true)
  const [checkedAt, setCheckedAt] = createSignal<number>()
  const apply = (report: MangoUpdateReport) => {
    setState(report)
    if (typeof report.automatic === "boolean") setAutomatic(report.automatic)
    if (typeof report.checked_at === "number") setCheckedAt(report.checked_at)
    return report
  }
  const choose = updates.setAutomatic
  window.addEventListener("mango-update", (event) => apply((event as CustomEvent<MangoUpdateReport>).detail))
  updates.state().then(apply, () => undefined)
  return {
    state,
    // the choice only where the app has it
    automatic: choose && automatic,
    checkedAt,
    check: () => updates.check().then(apply),
    setAutomatic: choose && (async (next) => void apply(await choose(next))),
    install: () =>
      updates.install().catch((cause: unknown) => {
        setState({ status: "error", message: mangoDesktopError(cause).message })
      }),
  }
}

/** `modelsDir.state()`. */
export type MangoModelsDir = { path: string; default_path: string; chosen: boolean; pinned: boolean; moving: MangoModelsDirMove }

/** The state of a move of the models, as the `mango-models-dir` event tells it. */
export type MangoModelsDirMove =
  | { status: "idle" | "restarting" | "cancelled" }
  | { status: "moving"; to: string; model: string | null; progress: MangoMoveProgress | null }
  | { status: "done"; model: string }
  | { status: "moved"; left: string[]; reason?: string }
  | { status: "failed"; message: string }

export type MangoMoveProgress = {
  stage: "moving" | "copying" | "verifying" | "saving" | "removing"
  done_bytes: number
  total_bytes: number
  done_files: number
  total_files: number
  current: string | null
}

/** What moving the models to a folder would do (`mango_common::models_dir::relocate::Preview`). */
export type MangoMovePreview = {
  from: string
  to: string
  files: number
  bytes: number
  free_bytes: number
  same_volume: boolean
  links: string[]
  /** The links among them that hold files of the models: those models stay behind the link. */
  model_links: string[]
  hard_links: string[]
  partial_files: number
  /** Files in the folder that are not Mango Code's: they stay where they are. */
  foreign_files: number
  staying: string | null
  destination: "empty" | "continues" | "has_files"
  warning: string | null
  refusal: string | null
  move_refusal: string | null
}

/** What putting one model's files in a folder would do (`mango_common::models_dir::place::Preview`). */
export type MangoPlacePreview = {
  model: string
  files: number
  bytes: number
  free_bytes: number
  same_volume: boolean
  staying: string[]
  warning: string | null
  refusal: string | null
  move_refusal: string | null
}
