import { afterEach, beforeEach, describe, expect, test } from "bun:test"
import { createSignal } from "solid-js"
import { render } from "solid-js/web"
import { DialogProvider } from "@opencode-ai/ui/context/dialog"
import { SettingsMeasure } from "@/components/settings-page/measure"
import { LanguageProvider } from "@/context/language"
import { PlatformProvider, type Platform } from "@/context/platform"
import type { Advice, Computer } from "@/utils/mango-state"

const one = { cards: ["RTX 3060 Ti"], threads: null }
const all = { cards: ["RTX 3060 Ti", "GTX 1080"], threads: null }
const cpu = (threads: number) => ({ cards: [], threads })
const rate = (per_s: number) => ({ per_s, spread: 0.02 })
const job = (model: string, label: string, place: object, today: boolean, estimated_seconds: number) => ({ model, label, place, today, skip: null, estimated_seconds })
const JOBS = [
  job("ling", "Ling", one, true, 240),
  job("qwen", "Qwen", all, true, 180),
  job("lfm", "LFM", all, true, 120),
  job("ling", "Ling", cpu(8), false, 60),
]
const CANDIDATES = [
  { key: "ling", label: "Ling", bytes: 1, default: true },
  { key: "qwen", label: "Qwen", bytes: 2, default: false },
  { key: "lfm", label: "LFM", bytes: 3, default: false },
]
const row = (model: string, place: object, over: object = {}) => ({
  model,
  place,
  conditions: { cards: [], engine: "e", context: 65536, args: [] },
  outcome: { state: "measured", read_1k: rate(3338), read_8k: null, write: rate(206), drifted: false },
  at: "2026-11-29T20:10:00+01:00",
  current: true,
  today: false,
  ...over,
})
const idle = (over: object = {}) => ({ revision: 1, status: "idle", model: null, label: null, place: null, step: null, done: 0, total: 0, estimated_seconds_left: null, results: [], tries: [], rows: [], end: null, automatic: false, ...over })
const TRIES = JOBS.map((j) => ({ model: j.model, label: j.label, place: j.place }))

const advice = (id: string, kind: object, over: Partial<Advice> = {}) => ({ id, kind, today_tok_s: 11, proposed_tok_s: 13, gain: 0.18, already: false, applied: false, ...over }) as Advice
const computer = (list: Advice[] = []) => ({ measure: { advice: list } }) as unknown as Computer

/** The window's bridge for the measure, as the app answers it; every call is kept in `calls`. */
/** One object as the app would send it (`docs/INTEGRATION.md`, «What we send»). */
const ITEM = {
  schema: 1,
  app: "0.2.1",
  origin: "measure",
  date: "2026-12-05",
  system: { name: "Windows 11", build: 26300 },
  cpu: { name: "Fake CPU", performance_cores: 8, efficiency_cores: 0, threads: 16 },
  ram: { gib: 32, raw_bandwidth_gib_s: 40 },
  gpus: [{ name: "Fake GPU", vendor: "nvidia", memory_mib: 12288, driver: "12.6", integrated: false }],
  model: { key: "ling", quant: "Q4_K_M" },
  engine: { name: "llamacpp", version: "b12986", build: "cuda-12" },
  place: { gpus: [0], threads: null },
  context: 65536,
  speed: { read: [{ tokens: 1000, tok_s: 3338, noise: 0.01 }], write: { tokens: 128, tok_s: 206, noise: 0.01 }, repeats: 3, drifted: false },
}

function fakeBridge(world: { rows?: unknown[]; state?: unknown; candidates?: unknown; send?: unknown; preview?: unknown }) {
  const calls: string[] = []
  const answer = (what: string, value: unknown) => {
    calls.push(what)
    return value instanceof Error ? Promise.reject(value) : Promise.resolve(value)
  }
  const computer = {
    measureModels: () => answer("measureModels", world.candidates ?? CANDIDATES),
    measurePlan: (models: string[]) => {
      const jobs = JOBS.filter((j) => models.includes(j.model))
      return answer(`measurePlan ${models.join(",")}`, { jobs, estimated_seconds: jobs.reduce((sum, j) => sum + j.estimated_seconds, 0) })
    },
    measure: (models: string[]) => answer(`measure ${models.join(",")}`, undefined),
    measureCancel: () => answer("measureCancel", undefined),
    measureState: () => answer("measureState", world.state instanceof Error ? world.state : (world.state ?? idle({ rows: world.rows ?? [] }))),
    adviceApply: (id: string) => answer(`adviceApply ${id}`, undefined),
    adviceRemove: (id: string) => answer(`adviceRemove ${id}`, undefined),
    measureSendState: () => answer("measureSendState", world.send ?? { on: false, sent: 0, pending: 0, last: null }),
    measureSendSet: (on: boolean) => answer(`measureSendSet ${on}`, { on, sent: 2, pending: 1, last: "2026-12-01T10:00:00+01:00" }),
    measureSendPreview: () => answer("measureSendPreview", world.preview ?? { items: [ITEM] }),
  }
  window.__MANGO_DESKTOP__ = { computer } as never
  return calls
}

let dispose: (() => void) | undefined
let opened: string[] = []
beforeEach(() => {
  opened = []
})
afterEach(() => {
  dispose?.()
  dispose = undefined
  document.body.replaceChildren()
  delete window.__MANGO_DESKTOP__
})

const settle = (ms = 80) => new Promise((resolve) => setTimeout(resolve, ms))
async function until(condition: () => boolean, what: string) {
  for (let i = 0; i < 60 && !condition(); i++) await settle(25)
  if (!condition()) throw new Error(`waited too long for: ${what}\n${document.body.textContent}`)
}

function mount(initial = computer()) {
  const [pc, setPc] = createSignal(initial)
  const refreshed: number[] = []
  const host = document.createElement("div")
  document.body.append(host)
  dispose = render(
    () => (
      <PlatformProvider value={{ platform: "web", openExternal: (url: string) => opened.push(url) } as unknown as Platform}>
        <LanguageProvider locale="en">
          <DialogProvider>
            <SettingsMeasure computer={pc()} present="ling,qwen,lfm" refresh={async () => void refreshed.push(refreshed.length)} />
          </DialogProvider>
        </LanguageProvider>
      </PlatformProvider>
    ),
    host,
  )
  return { host, setPc, refreshed }
}

const q = <T extends Element = HTMLElement>(selector: string) => document.querySelector<T>(selector)
const qa = (selector: string) => [...document.querySelectorAll<HTMLElement>(selector)]
const view = () => q('[data-component="settings-measure"]')?.getAttribute("data-state")
const event = (name: string, detail: unknown) => window.dispatchEvent(new CustomEvent(name, { detail }))
const click = (selector: string) => q<HTMLButtonElement>(selector)!.click()
const pick = (key: string) => q<HTMLInputElement>(`[data-model="${key}"] input`)!

describe("the measure in Settings › Computer", () => {
  test("never measured: every model is chosen, the estimate is told as one, and it changes with the choice", async () => {
    const calls = fakeBridge({})
    mount()
    await until(() => view() === "never" && qa(".settings-page-pick").length === 3, "the models")
    expect(qa(".settings-page-pick input").map((box) => (box as HTMLInputElement).checked)).toEqual([true, true, true])
    expect(q('[data-slot="settings-measure-total"]')!.textContent).toBe("Estimate: about 10 min")
    expect(q('[data-action="settings-measure-only"]')!.textContent).toBe("Only the default")
    // the minutes of each model add up to the estimate: the model tried everywhere carries the tries of every place
    const shownMinutes = () => qa(".settings-page-pick").map((m) => m.querySelector("em")?.textContent ?? "")
    expect(shownMinutes()).toEqual(["5 min", "3 min", "2 min"])
    expect(q('[data-model="ling"] small')!.textContent).toBe("The default · also on the processor")
    pick("qwen").click()
    await until(() => q('[data-slot="settings-measure-total"]')!.textContent === "Estimate: about 7 min", "the estimate of two models")
    expect(calls).toContain("measurePlan ling,lfm")
    expect(shownMinutes()).toEqual(["5 min", "", "2 min"])
    click('[data-action="settings-measure-start"]')
    await until(() => calls.includes("measure ling,lfm"), "the start with the models chosen")
  })

  test("the estimate of a choice follows the models when they are read again, and one that cannot be made says why", async () => {
    const calls = fakeBridge({})
    mount()
    await until(() => qa(".settings-page-pick").length === 3, "the models")
    pick("qwen").click()
    await until(() => q('[data-slot="settings-measure-total"]')!.textContent === "Estimate: about 7 min", "the estimate of two models")
    const bridge = window.__MANGO_DESKTOP__!.computer!
    bridge.measurePlan = (models: string[]) =>
      models.length === 3
        ? Promise.resolve({ jobs: JOBS, estimated_seconds: 600 })
        : Promise.reject({ code: "io", message: "The models cannot be read." })
    // a measure that ends reads the models again, and the choice is planned again with them
    event("mango-measure", idle({ revision: 2, status: "measuring", tries: TRIES }))
    event("mango-measure", idle({ revision: 3, status: "idle", end: { state: "finished" } }))
    await until(() => q('[data-slot="settings-measure-total"]')!.textContent === "No estimate: The models cannot be read.", "the refusal of the plan")
    expect(calls.filter((c) => c === "measureModels").length).toBe(2)
    expect(q<HTMLButtonElement>('[data-action="settings-measure-start"]')!.disabled).toBe(false)
  })

  test("no model chosen: the button is off and says why; the button beside it chooses only the first or all again", async () => {
    fakeBridge({})
    mount()
    await until(() => qa(".settings-page-pick").length === 3, "the models")
    click('[data-action="settings-measure-only"]')
    await until(() => !pick("qwen").checked, "only one model")
    expect(qa(".settings-page-pick input").map((box) => (box as HTMLInputElement).checked)).toEqual([true, false, false])
    expect(q('[data-action="settings-measure-only"]')!.textContent).toBe("All")
    click('[data-action="settings-measure-only"]')
    await until(() => pick("qwen").checked, "all again")
    for (const key of ["ling", "qwen", "lfm"]) pick(key).click()
    await until(() => q<HTMLButtonElement>('[data-action="settings-measure-start"]')!.disabled, "the button off")
    expect(q('[data-slot="settings-measure-total"]')!.textContent).toBe("No model chosen")
  })

  test("a computer with no model that runs: the button is off and the line says what to do", async () => {
    fakeBridge({ candidates: [] })
    mount()
    await until(() => view() === "never", "the block")
    expect(q<HTMLButtonElement>('[data-action="settings-measure-start"]')!.disabled).toBe(true)
    expect(q('[data-slot="settings-measure-total"]')!.textContent).toContain("download one from Models")
  })

  test("the measure under way follows the event, with no asking: the model, the tries, the step, then the result, and «Cancel» is told what it does", async () => {
    const calls = fakeBridge({})
    const { refreshed } = mount()
    await until(() => view() === "never", "the block")
    const asked = calls.filter((c) => c === "measureState").length
    event("mango-measure", idle({ revision: 2, status: "measuring", total: 4, done: 1, tries: [TRIES[0], TRIES[1], TRIES[2], TRIES[3]], label: "Qwen", model: "qwen", place: all, step: "reading", estimated_seconds_left: 240, results: [row("ling", one)] }))
    await until(() => view() === "busy", "the busy state")
    expect(q('[data-component="settings-measure"]')!.textContent).toContain("Measuring Qwen")
    expect(q('[data-component="settings-measure"]')!.textContent).toContain("1 of 3 models · about 4 min left")
    expect(q('[data-slot="settings-measure-cancel-note"]')!.textContent).toContain("your model starts again")
    expect(q('[data-slot="settings-measure-now"]')!.textContent).toContain("reading")
    expect(q('[data-slot="settings-measure-table"]')!.textContent).toContain("3,338 tokens/s")
    // the tries that wait come after the one in hand
    expect(qa('[data-slot="settings-measure-after"]').map((tr) => tr.textContent)).toEqual(["LFM2 cards togethernext", "LingProcessor, 8 threadsnext"])
    // an event older than the state shown is left out
    event("mango-measure", idle({ revision: 1 }))
    await settle()
    expect(view()).toBe("busy")
    click('[data-action="settings-measure-cancel"]')
    await until(() => calls.includes("measureCancel"), "the cancel")
    event("mango-measure", idle({ revision: 3, status: "restoring", total: 4, done: 1, results: [row("ling", one)] }))
    await until(() => q('[data-component="settings-measure"]')!.textContent!.includes("Starting your model again"), "restoring")
    expect(q('[data-action="settings-measure-cancel"]')).toBeNull()
    const modelsBefore = calls.filter((c) => c === "measureModels").length
    const computerBefore = refreshed.length
    event("mango-measure", idle({ revision: 4, status: "idle", end: { state: "cancelled" }, results: [row("ling", one)], rows: [row("ling", one, { today: true })] }))
    await until(() => calls.filter((c) => c === "measureModels").length > modelsBefore && refreshed.length > computerBefore, "the models and the computer read again")
    await until(() => view() === "done", "the rows the state carries")
    expect(calls.filter((c) => c === "measureState").length).toBe(asked)
  })

  test("a measure that started by itself says so and why, can be cancelled, and one that gave way says it will try again; one the user started says nothing of the kind", async () => {
    const calls = fakeBridge({ rows: [row("ling", one, { current: false, today: true })] })
    mount()
    await until(() => view() === "done", "the rows")
    event("mango-measure", idle({ revision: 2, status: "measuring", total: 1, tries: [TRIES[0]], label: "Ling", model: "ling", place: one, step: "loading", automatic: true, rows: [row("ling", one, { current: false, today: true })] }))
    await until(() => view() === "busy", "the busy state")
    expect(q('[data-slot="settings-measure-automatic"]')!.textContent).toContain("It started by itself: you turned on sending")
    expect(q('[data-slot="settings-measure-automatic"]')!.textContent).toContain("If the model is needed, it stops.")
    expect(q('[data-action="settings-measure-cancel"]')).not.toBeNull()
    click('[data-action="settings-measure-cancel"]')
    await until(() => calls.includes("measureCancel"), "the cancel")

    event("mango-measure", idle({ revision: 3, status: "idle", total: 1, end: { state: "yielded" }, automatic: true, rows: [row("ling", one, { current: false, today: true })] }))
    await until(() => view() === "done" && !!q('[data-slot="settings-measure-ended"]'), "the note")
    expect(q('[data-slot="settings-measure-ended"]')!.textContent).toBe("The measure stopped because the model or a card was needed. While sending is on, it tries once more later.")

    event("mango-measure", idle({ revision: 4, status: "measuring", total: 1, tries: [TRIES[0]], label: "Ling", model: "ling", place: one, step: "loading", automatic: false }))
    await until(() => view() === "busy", "the busy state of a measure the user started")
    expect(q('[data-slot="settings-measure-automatic"]')).toBeNull()
  })

  test("before the first try every try waits; an event that comes before the first read is not undone by it", async () => {
    fakeBridge({})
    let answer: (value: unknown) => void = () => {}
    window.__MANGO_DESKTOP__!.computer!.measureState = () => new Promise((resolve) => (answer = resolve))
    mount()
    await settle()
    event("mango-measure", idle({ revision: 3, status: "measuring", total: 4, tries: TRIES, step: "memory" }))
    answer(idle({ revision: 2 }))
    await until(() => view() === "busy", "the state of the event")
    await settle()
    expect(view()).toBe("busy")
    expect(qa('[data-slot="settings-measure-after"]').map((tr) => tr.getAttribute("data-model"))).toEqual(["ling", "qwen", "lfm", "ling"])
    expect(q('[data-component="settings-measure"]')!.textContent).toContain("0 of 3 models")
  })

  test("a measure that stopped says why, in the block it was started from", async () => {
    fakeBridge({ state: idle({ revision: 5, end: { state: "failed", reason: "The engine closed while measuring." } }) })
    mount()
    await until(() => view() === "never", "the block")
    expect(q('[data-slot="settings-measure-ended"]')!.textContent).toBe("The measure stopped: The engine closed while measuring.")
  })

  test("what the measure found: the speeds by model and by place, the rows to measure again, what was skipped or failed and why", async () => {
    fakeBridge({
      rows: [
        row("ling", one, { today: true }),
        row("qwen", all, { current: false, today: true }),
        row("lfm", all, { today: true, outcome: { state: "failed", reason: "The engine did not answer." } }),
        row("ling", cpu(8), { outcome: { state: "skipped", reason: "It does not fit." } }),
      ],
    })
    mount()
    await until(() => view() === "done", "the result")
    const lines = qa('[data-slot="settings-measure-table"] tbody tr').map((tr) => [tr.getAttribute("data-state"), tr.textContent])
    expect(lines[0]).toEqual(["measured", "LingRTX 3060 Ti · context 65,536 tokens3,338 tokens/s206 tokens/s"])
    expect(lines[1][0]).toBe("stale")
    expect(lines[1][1]).toContain("to measure again")
    expect(lines[2][1]).toContain("did not work: The engine did not answer.")
    const each = q('[data-slot="settings-measure-each"]')!
    expect(each.querySelector("h3")!.textContent).toBe("Card by card, with Ling")
    expect(each.textContent).toContain("skipped: It does not fit.")
    expect(q('[data-component="settings-measure"]')!.textContent).toContain("rows to measure again were taken with another card")
  })

  test("«Measure again» takes the models with no good row, or all of them when each has one", async () => {
    const calls = fakeBridge({ rows: [row("ling", one, { today: true }), row("qwen", all, { current: false, today: true })] })
    mount()
    await until(() => view() === "done", "the result")
    click('[data-action="settings-measure-again"]')
    await until(() => calls.some((c) => c.startsWith("measure ")), "the start")
    expect(calls).toContain("measure qwen,lfm")
  })

  test("the advice shows the two numbers; «Apply» and «Go back» call the commands and the block reads the computer again", async () => {
    const calls = fakeBridge({ rows: [row("ling", one, { today: true })] })
    const threads = advice("threads", { kind: "threads", today: 16, proposed: 8 })
    const small = advice("small_models", { kind: "small_models", proposed: "one", card: "RTX 3060 Ti" }, { already: true, today_tok_s: 206, proposed_tok_s: 206, gain: 206 / 124 - 1 })
    const { setPc, refreshed } = mount(computer([threads, small]))
    await until(() => view() === "done" && q('[data-slot="settings-measure-advice"]'), "the advice")
    const text = q('[data-slot="settings-measure-advice"]')!.textContent!
    expect(text).toContain("Processor with 8 threads")
    expect(text).toContain("Writes 13 tokens/s, with 16 threads 11.")
    expect(text).toContain("Small models on RTX 3060 Ti alone")
    expect(text).toContain("206 tokens/s against 124 on all the cards together.")
    expect(text).toContain("Already so")
    const before = refreshed.length
    click('[data-action="settings-advice-apply"]')
    await until(() => calls.includes("adviceApply threads"), "the apply")
    await until(() => refreshed.length > before, "the computer read again")
    setPc(computer([{ ...threads, applied: true }, small]))
    await until(() => q('[data-action="settings-advice-undo"]'), "«Go back»")
    expect(q('[data-slot="settings-measure-advice"]')!.textContent).toContain("Applied")
    click('[data-action="settings-advice-undo"]')
    await until(() => calls.includes("adviceRemove threads"), "the remove")
  })

  test("a refusal of the apply is told under the advice and the buttons work again", async () => {
    fakeBridge({ rows: [row("ling", one)] })
    const bridge = window.__MANGO_DESKTOP__!.computer!
    bridge.adviceApply = () => Promise.reject({ code: "io", message: "This advice is not there any more: measure again." })
    mount(computer([advice("threads", { kind: "threads", today: 16, proposed: 8 })]))
    await until(() => q('[data-action="settings-advice-apply"]'), "the advice")
    click('[data-action="settings-advice-apply"]')
    await until(() => q('[data-slot="settings-measure-advice"]')!.textContent!.includes("not there any more"), "the refusal")
    expect(q<HTMLButtonElement>('[data-action="settings-advice-apply"]')!.disabled).toBe(false)
  })

  test("the sending is off, and turning it on goes through the window that shows the lines that would go", async () => {
    const calls = fakeBridge({ rows: [row("ling", one)] })
    mount()
    await until(() => q('[data-action="settings-measure-send"]'), "the switch")
    expect(q('[data-action="settings-measure-send"]')!.getAttribute("data-checked")).toBeNull()
    click('[data-action="settings-measure-send"] [data-slot="switch-input"]')
    await until(() => q('[data-slot="settings-measure-send-lines"]'), "the lines")
    expect(calls).not.toContain("measureSendSet true")
    const lines = q('[data-slot="settings-measure-send-lines"]')!.textContent!
    // each field with its name, never the raw object
    expect(lines).toContain("Fake CPU · 32 GB")
    expect(lines).toContain("Fake GPU · 12 GB")
    expect(lines).toContain("ling · Q4_K_M")
    expect(lines).toContain("Fake GPU · context 65,536 tokens")
    expect(lines).toContain("reads 1,000 tokens at 3,338 tokens/s · writes at 206 tokens/s")
    expect(lines).not.toContain("write_tok_s")
    expect(q('[data-slot="settings-measure-send-public"]')!.textContent).toContain("public")
    expect(q('[data-slot="settings-measure-send-text"]')!.textContent).toContain("Hetzner")
    // under the lines: who is responsible, the basis, the address, what stays when it is off, and the way to the whole page
    const how = q('[data-slot="settings-measure-send-how"]')!
    for (const part of ["Federico Anastasi", "consent", "IP address", "withdraws", "nothing links it to you"]) expect(how.textContent).toContain(part)
    expect(q('[data-slot="settings-measure-send-lines"]')!.compareDocumentPosition(how) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy()
    expect(how.compareDocumentPosition(q('[data-action="settings-measure-privacy"]')!) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy()
    click('[data-action="settings-measure-privacy"]')
    expect(opened).toEqual(["https://ciaomango.com/mango-code/measures/privacy"])
    click('[data-action="settings-measure-send-accept"]')
    await until(() => calls.includes("measureSendSet true"), "the sending turned on")
    await until(() => !q('[data-slot="settings-measure-send-lines"]'), "the window closed")
    await until(() => q('[data-slot="settings-measure-send-status"]'), "the state of the sending")
    expect(q('[data-slot="settings-measure-send-status"]')!.textContent).toContain("Sent: 2 · waiting: 1 · last on")
    // the event that tells every change is what the line follows from here
    event("mango-measure-send", { on: true, sent: 5, pending: 0, last: "2026-12-01T10:00:00+01:00" })
    await until(() => q('[data-slot="settings-measure-send-status"]')!.textContent!.includes("Sent: 5 · waiting: 0"), "the event")
  })

  test("«What we send» shows the same window with no way to turn the sending on; «Don't send» leaves it off", async () => {
    const calls = fakeBridge({ rows: [row("ling", one)] })
    mount()
    await until(() => q('[data-action="settings-measure-send-what"]'), "the link")
    click('[data-action="settings-measure-send-what"]')
    await until(() => q('[data-slot="settings-measure-send-lines"]'), "the lines")
    expect(q('[data-action="settings-measure-send-accept"]')).toBeNull()
    click('[data-action="settings-measure-send-decline"]')
    await until(() => !q('[data-slot="settings-measure-send-lines"]'), "the window closed")
    click('[data-action="settings-measure-send"] [data-slot="switch-input"]')
    await until(() => q('[data-action="settings-measure-send-decline"]'), "the window")
    click('[data-action="settings-measure-send-decline"]')
    await until(() => !q('[data-action="settings-measure-send-decline"]'), "the window closed")
    expect(calls.filter((c) => c.startsWith("measureSendSet"))).toEqual([])
  })

  test("a change of the sending that comes before its first read is not undone by it", async () => {
    fakeBridge({ rows: [row("ling", one)] })
    let answer: (value: unknown) => void = () => {}
    window.__MANGO_DESKTOP__!.computer!.measureSendState = () => new Promise((resolve) => (answer = resolve))
    mount()
    await until(() => view() === "done", "the result")
    event("mango-measure-send", { on: true, sent: 4, pending: 0, last: null })
    answer({ on: false, sent: 0, pending: 0, last: null })
    await until(() => q('[data-slot="settings-measure-send-status"]'), "the sending on")
    await settle()
    expect(q('[data-slot="settings-measure-send-status"]')!.textContent).toContain("Sent: 4")
  })

  test("a date of the last sending that does not read is left out, and the line stands", async () => {
    fakeBridge({ rows: [row("ling", one)], send: { on: true, sent: 3, pending: 0, last: "not a date" } })
    mount()
    await until(() => q('[data-slot="settings-measure-send-status"]'), "the sending on")
    expect(q('[data-slot="settings-measure-send-status"]')!.textContent).toContain("Sent: 3 · waiting: 0")
  })

  test("with the sending on and nothing measured, the switch is there to turn it off", async () => {
    const calls = fakeBridge({ rows: [], send: { on: true, sent: 1, pending: 0, last: null } })
    mount()
    await until(() => q('[data-slot="settings-measure-send-status"]'), "the sending on, before any measure")
    click('[data-action="settings-measure-send"] [data-slot="switch-input"]')
    await until(() => calls.includes("measureSendSet false"), "the sending turned off")
  })

  test("turning the sending off needs no window", async () => {
    const calls = fakeBridge({ rows: [row("ling", one)], send: { on: true, sent: 3, pending: 0, last: null } })
    mount()
    await until(() => q('[data-slot="settings-measure-send-status"]'), "the sending on")
    click('[data-action="settings-measure-send"] [data-slot="switch-input"]')
    await until(() => calls.includes("measureSendSet false"), "the sending turned off")
  })

  test("with no lines to send the window says so; with lines that do not read it says why and does not break", async () => {
    fakeBridge({ rows: [row("ling", one)], preview: { items: [] } })
    mount()
    await until(() => q('[data-action="settings-measure-send-what"]'), "the link")
    click('[data-action="settings-measure-send-what"]')
    await until(() => document.body.textContent!.includes("Nothing to send yet"), "the empty window")
    click('[data-action="settings-measure-send-decline"]')
    await until(() => !q('[data-action="settings-measure-send-decline"]'), "closed")
    window.__MANGO_DESKTOP__!.computer!.measureSendPreview = () => Promise.reject({ code: "io", message: "The data could not be read." })
    click('[data-action="settings-measure-send-what"]')
    await until(() => document.body.textContent!.includes("I can't show the lines: The data could not be read."), "the refusal")
    click('[data-action="settings-measure-send-decline"]')
    await until(() => !q('[data-action="settings-measure-send-decline"]'), "closed")
    // the sending cannot be turned on without having seen the lines
    click('[data-action="settings-measure-send"] [data-slot="switch-input"]')
    await until(() => document.body.textContent!.includes("I can't show the lines"), "the window that asks, with the refusal")
    expect(q<HTMLButtonElement>('[data-action="settings-measure-send-accept"]')!.disabled).toBe(true)
  })

  test("an app without the sending shows no sharing; a measure that cannot be read says so and shows no controls; no bridge shows nothing", async () => {
    fakeBridge({ rows: [row("ling", one)] })
    window.__MANGO_DESKTOP__!.computer!.measureSendState = () => Promise.reject({ code: "unknown", message: "no such command" })
    mount()
    await until(() => view() === "done", "the result")
    await settle()
    expect(q('[data-slot="settings-measure-send"]')).toBeNull()
    dispose?.()
    document.body.replaceChildren()

    fakeBridge({ state: new Error("The measures cannot be read.") })
    mount()
    await until(() => q('[role="alert"]'), "the sentence")
    expect(q('[role="alert"]')!.textContent).toContain("I can't read the measures of this computer.")
    expect(q('[data-action="settings-measure-start"]')).toBeNull()
    dispose?.()
    document.body.replaceChildren()

    delete window.__MANGO_DESKTOP__
    mount()
    await settle()
    expect(q('[data-component="settings-measure"]')).toBeNull()
  })

  test("a state or rows that are not what was expected are left out, not shown broken", async () => {
    fakeBridge({ rows: [{ model: 3 }, "x", row("ling", one, { today: true })], candidates: [{ key: 4 }, ...CANDIDATES] })
    mount()
    await until(() => view() === "done", "the block")
    expect(q('[role="alert"]')).toBeNull()
    expect(qa('[data-slot="settings-measure-table"] tbody tr').length).toBe(3)
    dispose?.()
    document.body.replaceChildren()
    fakeBridge({ state: { revision: "last" } })
    mount()
    await until(() => q('[role="alert"]'), "the sentence for a state that is not understood")
    expect(q('[data-action="settings-measure-start"]')).toBeNull()
  })
})
