import { describe, expect, test } from "bun:test"
import { dict as en } from "@/i18n/en"
import { parseState } from "@/utils/mango-state"
import { arrivingParts, barDescription, barDownload, barParts, barTone, composerParts, menuTag, modelTag } from "./mango-model-bar"
import { cardsText, downloadParts, etaText, fitsText, onWhere, queueText, secondsText, stateNotice, statusLine, whereLine } from "./mango-text"

// The English sentences of the app, filled like the interface fills them.
const t = ((key: string, params?: Record<string, string | number>) =>
  Object.entries(params ?? {}).reduce(
    (text, [name, value]) => text.replaceAll(`{{${name}}}`, String(value)),
    (en as Record<string, string>)[key] ?? key,
  )) as never
const language = { t, intl: () => "en" } as never

const where = { placement: "gpu", gpus: ["RTX 3060 Ti", "GTX 1080"], context: 131072 }
const state = (model: unknown, downloads: unknown[] = []) =>
  parseState({ revision: 1, catalog_revision: 1, model, default_model: "3.6", downloads })!
const line = (
  s: ReturnType<typeof state>,
  extra: {
    downloaded?: string[]
    justReady?: boolean
    empty?: boolean
    coming?: boolean
  } = {},
) =>
  statusLine(
    {
      state: s,
      downloaded: new Set(extra.downloaded ?? []),
      justReady: extra.justReady ?? false,
      empty: extra.empty,
      coming: extra.coming ? s.downloads[0] : undefined,
    },
    language,
  )
const GB = 1024 ** 3

describe("the line above the composer", () => {
  test("a load says the model, the cards, the context and the seconds; after a download, «Downloaded.»", () => {
    const loading = state({ phase: "loading", model: "3.6", label: "Qwen", seconds: 20, where })
    expect(line(loading)).toEqual({ kind: "text", text: "Loading Qwen · RTX 3060 Ti + GTX 1080 · 128K · 20 s" })
    expect(line(loading, { downloaded: ["3.6"] })?.text).toBe(
      "Downloaded. Loading Qwen · RTX 3060 Ti + GTX 1080 · 128K · 20 s",
    )
    // before the plan is made it says only what it knows
    expect(line(state({ phase: "loading", model: "3.6", label: "Qwen", seconds: 1, where: null }))?.text).toBe(
      "Loading Qwen · 1 s",
    )
  })

  test("a load that lasts minutes says minutes and seconds", () => {
    const long = (seconds: number) => state({ phase: "loading", model: "3.6", label: "Qwen", seconds, where: null })
    expect(line(long(59))?.text).toBe("Loading Qwen · 59 s")
    expect(line(long(60))?.text).toBe("Loading Qwen · 1 min 0 s")
    expect(line(long(312))?.text).toBe("Loading Qwen · 5 min 12 s")
    expect(barParts(long(312), t)).toEqual({ name: "Qwen", status: "loading, 5 min 12 s" })
    expect(secondsText(125, t)).toBe("2 min 5 s")
  })

  test("a model picked during an answer: the answering conversation names the model that answers, the others say when the picked one starts", () => {
    const waiting = state({ phase: "switching", model: "3.6", label: "Qwen", where, next: "ling", next_label: "Ling" })
    expect(composerParts(waiting, t, true)).toEqual({ name: "Qwen" })
    expect(composerParts(waiting, t)).toEqual({ name: "Ling", status: "starts when the answer in progress ends" })
    expect(barParts(waiting, t)).toEqual({ name: "Ling", status: "starts when the answer in progress ends" })
    expect(line(waiting)).toEqual({ kind: "text", text: "Ling starts when the answer in progress ends." })
    expect(barTone(waiting)).toBe("progress")
    expect(modelTag("ling", waiting, t)).toBe("loading")
    expect(modelTag("3.6", waiting, t)).toContain("In use")
    // when the answer ends the real load begins, with its seconds
    const loading = (seconds: number) => state({ phase: "loading", model: "ling", label: "Ling", seconds, where: null })
    expect(barParts(loading(0), t)).toEqual({ name: "Ling", status: "loading, 0 s" })
    expect(barParts(loading(7), t)).toEqual({ name: "Ling", status: "loading, 7 s" })
  })

  test("the first model's download: bytes and how long still, without the speed, and how far for the bar", () => {
    const active = {
      model: "3.6",
      label: "Qwen",
      state: "active",
      done: 0.5 * GB,
      total: 18 * GB,
      bytes_per_second: 24 * 1024 ** 2,
      error: null,
    }
    expect(line(state({ phase: "none" }, [active]))).toEqual({
      kind: "text",
      text: "Downloading Qwen · 512 MB of 18 GB · about 13 minutes",
      progress: 2,
    })
    expect(line(state({ phase: "none" }, [{ ...active, state: "failed", error: "No network." }]))?.text).toBe(
      "The download of Qwen did not succeed: No network.",
    )
    // without its sentence it does not end with a colon
    expect(line(state({ phase: "none" }, [{ ...active, state: "failed", error: "" }]))?.text).toBe(
      "The download of Qwen did not succeed.",
    )
    expect(line(state({ phase: "none" }))).toBeUndefined()
    // the Home's card says the speed too
    expect(downloadParts(state({ phase: "none" }, [active]).downloads[0], language)).toEqual({
      amount: "512 MB of 18 GB",
      speed: "24 MB per second",
      eta: "about 13 minutes",
    })
  })

  test("the models chosen together: the Home says which comes next, or how many", () => {
    const one = (model: string, label: string, st: string) => ({
      model,
      label,
      state: st,
      done: 0,
      total: 100,
      bytes_per_second: 0,
      error: null,
    })
    const first = state({ phase: "none" }, [one("ling", "Ling", "active"), one("4b", "Qwen 4B", "waiting")])
    expect(queueText(first, first.downloads[0], language)).toBe("Qwen 4B comes next.")
    const three = state({ phase: "none" }, [
      one("ling", "Ling", "active"),
      one("4b", "Qwen 4B", "waiting"),
      one("2b", "Qwen 2B", "waiting"),
      // one in pause does not come by itself
      one("3.6", "Qwen", "paused"),
    ])
    expect(queueText(three, three.downloads[0], language)).toBe("2 more models come next.")
    const alone = state({ phase: "none" }, [one("ling", "Ling", "active")])
    expect(queueText(alone, alone.downloads[0], language)).toBeUndefined()
  })

  test("a wait: «about» only before a number, no «0 min»", () => {
    expect(etaText(20, language)).toBe("less than a minute")
    expect(etaText(60, language)).toBe("about 1 minute")
    expect(etaText(7200, language)).toBe("about 2 h")
    expect(etaText(7200 + 300, language)).toBe("about 2 h 5 min")
  })

  test("the cards a model runs on are named", () => {
    const one = { placement: "gpu" as const, gpus: ["NVIDIA GeForce RTX 3060 Ti"], context: 131072 }
    const two = { placement: "gpu" as const, gpus: ["RTX 3060 Ti", "GTX 1080"], context: 65536 }
    const cpu = { placement: "cpu" as const, gpus: [], context: 32768 }
    expect(cardsText(one, language)).toBe("NVIDIA GeForce RTX 3060 Ti")
    expect(cardsText(two, language)).toBe("2 cards: RTX 3060 Ti + GTX 1080")
    expect(cardsText(cpu, language)).toBe("Processor")
    // the menu says the context; where the model runs only when that is the processor, where it is much slower
    expect(whereLine(one, language)).toBe("128K")
    expect(whereLine(two, language)).toBe("64K")
    expect(whereLine(cpu, language)).toBe("Processor · 32K")
    expect(whereLine(null, language)).toBeUndefined()
  })

  test("where a model loads or fits", () => {
    const one = { placement: "gpu" as const, gpus: ["RTX 3060 Ti"], context: 65536 }
    const two = { placement: "gpu" as const, gpus: ["RTX 3060 Ti", "GTX 1080"], context: 65536 }
    const cpu = { placement: "cpu" as const, gpus: [], context: 32768 }
    expect(fitsText(one, language)).toBe("It fits on the RTX 3060 Ti alone.")
    expect(fitsText(two, language)).toBe("It fits on the cards RTX 3060 Ti + GTX 1080.")
    expect(fitsText(cpu, language)).toBe("It fits on the processor.")
    expect(onWhere(one, language)).toBe("on the RTX 3060 Ti")
    expect(onWhere(cpu, language)).toBe("on the processor")
  })

  test("the other PC's engine that does not answer says why the messages wait", () => {
    expect(line(state({ phase: "remote", address: "192.168.1.5:47098", models: [], reachable: false }))?.text).toBe(
      "The other PC's engine does not answer: the messages leave when it does.",
    )
    expect(line(state({ phase: "remote", address: "192.168.1.5:47098", models: [] }))).toBeUndefined()
  })

  test("a failed start says why and offers the model that fits now", () => {
    const proposal = {
      model: "ling",
      label: "Ling",
      where: { placement: "gpu", gpus: ["RTX 3060 Ti"], context: 65536 },
    }
    expect(
      line(state({ phase: "failed", model: "3.6", label: "Qwen", reason: "Another program uses 5 GB.", proposal })),
    ).toMatchObject({
      kind: "failed",
      text: "Qwen does not start: Another program uses 5 GB.",
      proposal: { model: "ling", label: "Ling", where: { gpus: ["RTX 3060 Ti"], context: 65536 } },
    })
    expect(line(state({ phase: "failed", model: "3.6", label: "Qwen", reason: "No." }))).toMatchObject({
      proposal: null,
    })
    // another program on the card: its sentence; no reason at all: nothing after «does not start»
    expect(
      line(state({ phase: "failed", model: "3.6", label: "Qwen", reason: "CUDA error", taken: "Close it." }))?.text,
    ).toBe("Qwen does not start: Close it.")
    expect(line(state({ phase: "failed", model: "3.6", label: "Qwen", reason: "" }))?.text).toBe("Qwen does not start.")
  })

  test("after «Use the processor», the download of its engine in place of the failure, without Retry", () => {
    const engine = {
      model: "3.6",
      label: "Qwen",
      state: "active",
      done: 100 * 1024 ** 2,
      total: 400 * 1024 ** 2,
      bytes_per_second: 0,
      error: null,
      engine_only: true,
    }
    const refused = (download: unknown) =>
      state({ phase: "failed", model: "3.6", label: "Qwen", reason: "No.", taken: "Close it." }, [download])
    expect(line(refused(engine), { coming: true })).toEqual({
      kind: "text",
      text: "Downloading the processor engine: Qwen starts when it arrives · 100 MB of 400 MB",
      progress: 25,
    })
    expect(line(refused({ ...engine, state: "waiting" }), { coming: true })?.kind).toBe("text")
    expect(line(refused({ ...engine, state: "paused" }), { coming: true })).toEqual({
      kind: "text",
      text: "The download of the processor engine is paused",
    })
    expect(line(refused({ ...engine, state: "failed", error: "No network." }), { coming: true })?.text).toBe(
      "The download of the processor engine did not succeed: No network.",
    )
    expect(line(refused({ ...engine, state: "failed", error: "" }), { coming: true })?.text).toBe(
      "The download of the processor engine did not succeed.",
    )
    expect(line(refused(engine))?.kind).toBe("failed")
    // the bar names the model and the engine coming, not «no model in use»
    expect(barParts(refused(engine), t)).toEqual({ name: "Qwen", status: "downloading the engine 25%" })
    expect(barTone(refused(engine))).toBe("progress")
    expect(barParts(refused({ ...engine, state: "failed" }), t)).toEqual({ name: "No model in use" })
  })

  test("a model just ready says where it runs and how much it remembers; then the line goes away", () => {
    const ready = state({ phase: "ready", model: "3.6", label: "Qwen", where })
    expect(line(ready, { justReady: true })).toEqual({
      kind: "ready",
      text: "Qwen is ready: it runs on RTX 3060 Ti + GTX 1080 and remembers 128K tokens.",
    })
    expect(line(ready)).toBeUndefined()
    const cpu = state({
      phase: "ready",
      model: "ling",
      label: "Ling",
      where: { placement: "cpu", gpus: [], context: 32768 },
    })
    expect(line(cpu, { justReady: true })?.text).toBe(
      "Ling is ready: it runs on the processor and remembers 32K tokens.",
    )
  })

  test("the engine the app came with, for the models on the disk: «Updating the engine», never the first model's download", () => {
    const engine = {
      model: "3.6",
      label: "Qwen",
      state: "active",
      done: 100 * 1024 ** 2,
      total: 400 * 1024 ** 2,
      bytes_per_second: 0,
      error: null,
      engine_only: true,
    }
    expect(line(state({ phase: "none" }, [engine]))).toEqual({
      kind: "text",
      text: "Updating the engine · 100 MB of 400 MB",
      progress: 25,
    })
    expect(line(state({ phase: "none" }, [{ ...engine, state: "paused" }]))?.text).toBe("The engine update is paused")
    expect(line(state({ phase: "none" }, [{ ...engine, state: "failed", error: "No network." }]))?.text).toBe(
      "The engine update did not succeed: No network.",
    )
    expect(barParts(state({ phase: "none" }, [engine]), t)).toEqual({ name: "Updating the engine", status: "25%" })
  })

  test("the cards on loan, to another program or to Mango Code's pictures", () => {
    expect(line(state({ phase: "lent", model: "3.6", label: "Qwen" }))?.text).toBe(
      "The graphics cards are on loan: Qwen starts again when they come back.",
    )
  })
})

describe("the model in the top bar", () => {
  test("the dot beside the model: green when ready, amber while on its way, red when it did not start, grey when off", () => {
    expect(barTone(state({ phase: "ready", model: "3.6", label: "Qwen", where }))).toBe("ready")
    expect(barTone(state({ phase: "loading", model: "3.6", label: "Qwen", seconds: 12 }))).toBe("progress")
    expect(barTone(state({ phase: "lent", model: "3.6", label: "Qwen" }))).toBe("off")
    expect(barTone(state({ phase: "none" }))).toBe("off")
    expect(barTone(state({ phase: "failed", model: "3.6", label: "Qwen", reason: "" }))).toBe("error")
    const coming = { model: "3.6", label: "Qwen", state: "active", done: 3, total: 100, bytes_per_second: 1 }
    expect(barTone(state({ phase: "none" }, [coming]))).toBe("progress")
    // a download that stopped is not on its way
    expect(barTone(state({ phase: "none" }, [{ ...coming, state: "paused" }]))).toBe("off")
    expect(barTone(state({ phase: "remote", models: [], reachable: true }))).toBe("ready")
    expect(barTone(state({ phase: "remote", models: [], reachable: false }))).toBe("off")
  })

  test("those who do not see the dot are told when a model is ready or did not start", () => {
    expect(barDescription(state({ phase: "ready", model: "3.6", label: "Qwen", where }), t)).toBe("In use")
    expect(barDescription(state({ phase: "failed", model: "3.6", label: "Qwen", reason: "" }), t)).toBe(
      "Qwen does not start",
    )
    expect(barDescription(state({ phase: "loading", model: "3.6", label: "Qwen", seconds: 1 }), t)).toBeUndefined()
    expect(barDescription(state({ phase: "none" }), t)).toBeUndefined()
  })

  test("its name, and what it is doing while it is not simply ready, apart: the name gives way first", () => {
    expect(barParts(state({ phase: "ready", model: "3.6", label: "Qwen", where }), t)).toEqual({ name: "Qwen" })
    expect(barParts(state({ phase: "loading", model: "3.6", label: "Qwen", seconds: 12 }), t)).toEqual({
      name: "Qwen",
      status: "loading, 12 s",
    })
    expect(barParts(state({ phase: "lent", model: "3.6", label: "Qwen" }), t)).toEqual({
      name: "Qwen",
      status: "cards lent",
    })
    // a start that failed: no model in use
    expect(barParts(state({ phase: "failed", model: "3.6", label: "Qwen", reason: "" }), t)).toEqual({
      name: "No model in use",
    })
    expect(
      barParts(
        state({ phase: "none" }, [
          { model: "3.6", label: "Qwen", state: "active", done: 3, total: 100, bytes_per_second: 1 },
        ]),
        t,
      ),
    ).toEqual({ name: "Qwen", status: "downloading 3%" })
    // a download that stopped is not «downloading»
    expect(
      barParts(
        state({ phase: "none" }, [
          { model: "3.6", label: "Qwen", state: "failed", done: 3, total: 100, bytes_per_second: 0 },
        ]),
        t,
      ),
    ).toEqual({ name: "No model in use" })
    expect(barParts(state({ phase: "none" }), t)).toEqual({ name: "No model in use" })
  })

  test("a server's model of new conversations is what the bar and the button under the chat say, never «No model in use»", () => {
    const server = (model: unknown, downloads: unknown[] = []) => ({
      ...state(model, downloads),
      server_model: "server-1/D:\\models\\Qwen3.5-4B-Q4_K_M.gguf",
      server_label: "Qwen3.5-4B-Q4_K_M",
    })
    expect(barParts(server({ phase: "none" }), t)).toEqual({ name: "Qwen3.5-4B-Q4_K_M" })
    expect(composerParts(server({ phase: "none" }), t)).toEqual({ name: "Qwen3.5-4B-Q4_K_M" })
    expect(barTone(server({ phase: "none" }))).toBe("ready")
    const download = { model: "ling", label: "Ling", state: "active", done: 7, total: 100, bytes_per_second: 1 }
    expect(barParts(server({ phase: "none" }, [download]), t)).toEqual({ name: "Qwen3.5-4B-Q4_K_M" })
    expect(barDownload(server({ phase: "none" }, [download]))).toBeUndefined()
    expect(modelTag("3.6", { ...server({ phase: "none" }), default_model: "3.6" }, t)).toBeUndefined()
    // a local model still loaded: the bar says the server's, which new conversations use; the button of a conversation
    // on the local model says the local one
    expect(barParts(server({ phase: "ready", model: "3.6", label: "Qwen", where }), t)).toEqual({ name: "Qwen3.5-4B-Q4_K_M" })
    expect(barTone(server({ phase: "loading", model: "3.6", label: "Qwen", seconds: 3 }))).toBe("ready")
    expect(composerParts(server({ phase: "ready", model: "3.6", label: "Qwen", where }), t)).toEqual({ name: "Qwen" })
    // before the app says the name the model's own is better than nothing
    expect(barParts({ ...server({ phase: "none" }), server_label: null }, t).name).toBe("server-1/D:\\models\\Qwen3.5-4B-Q4_K_M.gguf")
  })

  test("under the composer the same words as the bar, the load without its seconds", () => {
    const download = { model: "ling", label: "Ling", state: "active", done: 7, total: 100, bytes_per_second: 1 }
    // no model on the computer: the model coming, never one of the catalog the agent would pick
    expect(composerParts(state({ phase: "none" }, [download]), t)).toEqual({ name: "Ling", status: "downloading 7%" })
    expect(composerParts(state({ phase: "loading", model: "ling", label: "Ling", seconds: 3 }), t)).toEqual({
      name: "Ling",
      status: "loading",
    })
    expect(composerParts(state({ phase: "ready", model: "ling", label: "Ling", where }), t)).toEqual({ name: "Ling" })
    expect(composerParts(state({ phase: "none" }), t)).toEqual({ name: "No model in use" })
  })

  test("the label of a download leads to its row: only while it names one", () => {
    const active = { model: "3.6", label: "Qwen", state: "active", done: 3, total: 100, bytes_per_second: 1 }
    expect(barDownload(state({ phase: "none" }, [active]))?.model).toBe("3.6")
    expect(barDownload(state({ phase: "none" }, [{ ...active, state: "paused" }]))).toBeUndefined()
    expect(barDownload(state({ phase: "ready", model: "ling", label: "Ling", where }, [active]))).toBeUndefined()
  })

  test("the menu says which model is in use, which is the default, which is loading", () => {
    const loading = state({ phase: "loading", model: "3.6", label: "Qwen", seconds: 2 })
    expect(modelTag("3.6", loading, t)).toBe("Default · loading")
    expect(modelTag("ling", state({ phase: "ready", model: "ling", label: "Ling", where }), t)).toBe("In use")
    expect(modelTag("4b", loading, t)).toBeUndefined()
  })

  test("the bar and the composer mark a model the same way, a server's too", () => {
    const loading = state({ phase: "loading", model: "3.6", label: "Qwen", seconds: 2 })
    expect(menuTag({ id: "3.6", provider: { id: "mango" } }, loading, t)).toBe("Default · loading")
    const onServer = { ...state({ phase: "none" }), server_model: "server-1/big" }
    expect(menuTag({ id: "big", provider: { id: "server-1" } }, onServer, t)).toBe("Default")
    expect(menuTag({ id: "small", provider: { id: "server-1" } }, onServer, t)).toBeUndefined()
    expect(menuTag({ id: "big", provider: { id: "other" } }, onServer, t)).toBeUndefined()
  })

  test("under the models the menu lists the downloads on their way: how far, waiting, paused, failed", () => {
    const coming = {
      model: "3.6",
      label: "Qwen",
      state: "active",
      done: 42,
      total: 100,
      bytes_per_second: 1,
      error: null,
    }
    const row = (extra: Record<string, unknown>) => {
      const s = state({ phase: "ready", model: "ling", label: "Ling", where }, [{ ...coming, ...extra }])
      return arrivingParts(s.downloads[0], s, t)
    }
    expect(row({})).toEqual({ name: "Arriving: Qwen", status: "42%" })
    expect(row({ state: "waiting" })).toEqual({ name: "Arriving: Qwen", status: "waiting" })
    expect(row({ state: "paused" })).toEqual({ name: "Arriving: Qwen", status: "paused" })
    expect(row({ state: "failed", error: "No." })).toEqual({ name: "Arriving: Qwen", status: "failed" })
    expect(row({ engine_only: true })).toEqual({ name: "Updating the engine", status: "42%" })
    // the engine of the model whose start failed, after «Use the processor»: the engine by its name
    const refused = state({ phase: "failed", model: "3.6", label: "Qwen", reason: "No." }, [
      { ...coming, engine_only: true, label: "llama.cpp for the processor" },
    ])
    expect(arrivingParts(refused.downloads[0], refused, t)).toEqual({ name: "Arriving: llama.cpp for the processor", status: "42%" })
  })
})

describe("no model on the computer", () => {
  test("the line says it and leads to Models; with a download that stopped, its sentence", () => {
    expect(line(state({ phase: "none" }), { empty: true })).toEqual({
      kind: "empty",
      text: "There is no model on this computer: writing needs one.",
    })
    const paused = {
      model: "3.6",
      label: "Qwen",
      state: "paused",
      done: 5,
      total: 10,
      bytes_per_second: 0,
      error: null,
    }
    expect(line(state({ phase: "none" }, [paused]), { empty: true })?.kind).toBe("empty")
    expect(line(state({ phase: "none" }, [paused]))?.kind).toBe("text")
    // models on the disk and none in use: nothing to say
    expect(line(state({ phase: "none" }))).toBeUndefined()
  })
})

describe("the engine's notice", () => {
  const ready = state({ phase: "ready", model: "3.6", label: "Qwen", where })
  const says = (notice: unknown) => stateNotice(state({ phase: "ready", model: "3.6", label: "Qwen", where, notice }))

  test("it is the line the state carries", () => {
    expect(says("Memory of the cards not read.")).toBe("Memory of the cards not read.")
  })

  test("a state with no line, an empty one or one that is not text has no notice", () => {
    expect(stateNotice(ready)).toBeUndefined()
    expect(says("  ")).toBeUndefined()
    expect(says(3)).toBeUndefined()
  })
})
