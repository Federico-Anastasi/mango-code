import { afterAll, afterEach, beforeEach, describe, expect, mock, test } from "bun:test"
import { createSignal } from "solid-js"
import { render } from "solid-js/web"
import { DialogProvider } from "@opencode-ai/ui/context/dialog"
import { LanguageProvider } from "@/context/language"
import { PlatformProvider, type Platform } from "@/context/platform"
import { dict as it } from "@/i18n/it"
import type { CatalogEntry, Download, MangoState } from "@/utils/mango-state"

const [state, setState] = createSignal<MangoState>()
const [catalog, setCatalog] = createSignal<CatalogEntry[]>()
const refreshed: number[] = []

// The page reads everything through the app's context; the parts that need the rest of the app are left out here.
const realMango = await import("@/context/mango")
const realModelChoices = await import("@/components/settings-page/model-choices")
const realAnswering = await import("@/components/settings-page/answering")
const realImages = await import("@/components/settings-page/images")
const realOtherModel = await import("@/components/settings-page/other-model")
mock.module("@/context/mango", () => ({
  ...realMango,
  useMango: () => ({
    state,
    catalog,
    imageModels: () => undefined,
    computer: () => ({
      gpus: ["Card A", "Card B", "Card C"].map((name) => ({ name, used: true })),
      disk: { path: "C:\\models", used_bytes: 66e9, free_bytes: 1, drives: [{ drive: "D:", bytes: 60e9 }, { drive: "C:", bytes: 6e9 }] },
    }),
    failed: () => false,
    computerFailed: () => false,
    catalogFailed: () => false,
    refresh: async () => void refreshed.push(refreshed.length),
    use: async () => undefined,
  }),
}))
mock.module("@/components/settings-page/model-choices", () => ({ ...realModelChoices, HarnessField: () => null }))
mock.module("@/components/settings-page/answering", () => ({ ...realAnswering, useAnswering: () => () => undefined }))
mock.module("@/components/settings-page/images", () => ({ ...realImages, SettingsImages: () => null }))
mock.module("@/components/settings-page/other-model", () => ({ ...realOtherModel, OtherModel: () => null }))
// each test reads the page's module anew: what it keeps between visits (the row left open) starts empty
let SettingsModels: typeof import("@/components/settings-page/models").SettingsModels
let loads = 0

afterAll(() => {
  mock.module("@/context/mango", () => realMango)
  mock.module("@/components/settings-page/model-choices", () => realModelChoices)
  mock.module("@/components/settings-page/answering", () => realAnswering)
  mock.module("@/components/settings-page/images", () => realImages)
  mock.module("@/components/settings-page/other-model", () => realOtherModel)
})

const sleep = () => new Promise((resolve) => setTimeout(resolve, 0))
const settle = async () => {
  for (const _ of Array(5)) await sleep()
}

const entry = (key: string, over: Partial<CatalogEntry> = {}) =>
  ({
    key,
    label: key.toUpperCase(),
    about: `about ${key}`,
    images: false,
    user: false,
    ownFiles: [],
    present: false,
    waitsEngine: false,
    weightsOnDisk: false,
    bytes: 28 * 1024 ** 3,
    fileBytes: 28 * 1024 ** 3,
    recommended: false,
    sampling: null,
    verdict: { fits: true, where: { placement: "gpu", gpus: ["Card A", "Card B", "Card C"], context: 131072 }, reason: "It fits.", speed: null, fastest: false, estimated: false },
    choices: { where: "auto", gpus: [], context: null, style: "recommended", reasoning: null, sampling: {} },
    limits: { where: ["auto", "pick"], context: [32768, 131072], reasoning: [], reasoningDefault: null },
    ...over,
  }) as unknown as CatalogEntry

const download = (model: string, over: Partial<Download> = {}): Download => ({
  model,
  label: model,
  state: "active",
  done: 0,
  total: 578,
  bytes_per_second: 1,
  error: null,
  engine_only: false,
  waiting_for: null,
  ...over,
})

const appState = (downloads: Download[] = []) =>
  ({
    revision: 1,
    catalog_revision: 1,
    model: { phase: "none" },
    default_model: null,
    server_model: null,
    server_label: null,
    downloads,
    image_loaded: null,
    conversation_model: null,
  }) as unknown as MangoState

const saved: { key: string; gpus: string[] }[] = []
const cancelled: string[] = []
let release: (() => void)[] = []

beforeEach(async () => {
  SettingsModels = (await import(`../src/components/settings-page/models.tsx?load=${++loads}`)).SettingsModels
  saved.length = 0
  cancelled.length = 0
  release = []
  setCatalog(undefined)
  setState(appState())
  Object.assign(window, {
    __MANGO_DESKTOP__: {
      models: {
        setChoices: (key: string, choices: { gpus: string[] }) => {
          saved.push({ key, gpus: choices.gpus })
          return new Promise<void>((resolve) =>
            release.push(() => {
              // the view the app reads again after the command
              setCatalog((list) => list?.map((m) => (m.key === key ? { ...m, choices: { ...m.choices, ...JSON.parse(JSON.stringify(choices)) } } : m)))
              resolve()
            }),
          )
        },
        download: async () => undefined,
      },
    },
  })
})

let dispose: (() => void) | undefined
afterEach(() => {
  dispose?.()
  dispose = undefined
  document.body.replaceChildren()
})

const folderAsked: number[] = []

function mount() {
  const host = document.createElement("div")
  document.body.append(host)
  dispose = render(
    () => (
      <PlatformProvider value={{ platform: "web" } as Platform}>
        <LanguageProvider>
          <DialogProvider>
            <realControl.ControlProvider>
              <SettingsModels onChangeFolder={() => void folderAsked.push(folderAsked.length)} />
            </realControl.ControlProvider>
          </DialogProvider>
        </LanguageProvider>
      </PlatformProvider>
    ),
    host,
  )
  return host
}
const realControl = await import("@/components/settings-page/control")

describe("the models page", () => {
  test("a model row opened stays open when the page is left and opened again", async () => {
    setCatalog([entry("a", { present: true, weightsOnDisk: true })])
    const host = mount()
    await settle()
    host.querySelector<HTMLButtonElement>('[data-model-row="a"] button')!.click()
    await settle()
    expect(host.querySelector('[data-model-row="a"]')?.hasAttribute("data-open")).toBe(true)
    dispose!()
    host.remove()
    const again = mount()
    await settle()
    expect(again.querySelector('[data-model-row="a"]')?.hasAttribute("data-open")).toBe(true)
    again.querySelector<HTMLButtonElement>('[data-model-row="a"] button')!.click()
    await settle()
  })

  test("the switches of the cards come before the sentence about fitting, and each click is applied in turn", async () => {
    setCatalog([
      entry("a", {
        present: true,
        weightsOnDisk: true,
        choices: { where: "pick", gpus: ["Card A", "Card B", "Card C"], context: null, style: "recommended", reasoning: null, sampling: {} } as never,
      }),
    ])
    const host = mount()
    await settle()
    const row = host.querySelector<HTMLButtonElement>('[data-model-row="a"] button')
    if (!host.querySelector('[data-model-row="a"][data-open]')) row!.click()
    await settle()
    const field = host.querySelector('[data-action="settings-model-where"]')!.closest(".settings-page-field")!
    const order = [...field.children].map((child) => child.className || child.tagName.toLowerCase())
    expect(order.indexOf("settings-page-cards")).toBeGreaterThan(-1)
    expect(order.indexOf("settings-page-cards")).toBeLessThan(order.indexOf("small"))
    const switches = () => [...field.querySelectorAll<HTMLInputElement>('.settings-page-cards input[type="checkbox"]')]
    expect(switches().length).toBe(3)
    // two cards switched off before the app has answered the first
    switches()[0].click()
    await settle()
    switches()[1].click()
    await settle()
    expect(switches().map((box) => box.checked)).toEqual([false, false, true])
    expect(saved.map((call) => call.gpus)).toEqual([["Card B", "Card C"]])
    release.shift()!()
    await settle()
    expect(saved.map((call) => call.gpus)).toEqual([["Card B", "Card C"], ["Card C"]])
    release.shift()!()
    await settle()
    expect(switches().map((box) => box.checked)).toEqual([false, false, true])
    // the last card stays
    expect(switches()[2].disabled).toBe(true)
  })

  test("«Recommended» marks the model also once it is on the computer", async () => {
    setCatalog([entry("a", { present: true, weightsOnDisk: true, recommended: true }), entry("b", { present: true, weightsOnDisk: true })])
    const host = mount()
    await settle()
    expect(host.querySelector('[data-model-row="a"] [data-slot="settings-model-recommended"]')?.textContent).toBe("Recommended")
    expect(host.querySelector('[data-model-row="b"] [data-slot="settings-model-recommended"]')).toBeNull()
  })

  test("while a new choice is checked, the row shows no verdict of the old one", async () => {
    const refused = { fits: false, where: null, reason: "These cards cannot run it.", speed: null, fastest: false, estimated: false }
    setCatalog([
      entry("a", {
        present: true,
        weightsOnDisk: true,
        verdict: refused as never,
        limits: { where: ["auto", "pick"], context: [], reasoning: [], reasoningDefault: null } as never,
        choices: { where: "pick", gpus: ["Card A", "Card B", "Card C"], context: null, style: "recommended", reasoning: null, sampling: {} } as never,
      }),
    ])
    const host = mount()
    await settle()
    if (!host.querySelector('[data-model-row="a"][data-open]')) host.querySelector<HTMLButtonElement>('[data-model-row="a"] button')!.click()
    await settle()
    expect(host.querySelector('[data-model-row="a"] [data-slot="settings-model-no-fit"]')).not.toBeNull()
    host.querySelector<HTMLElement>('.settings-page-card [data-slot="switch-control"]')!.click()
    await settle()
    // the app has not answered yet: neither the badge nor the context line speak of the old choice
    expect(host.querySelector('[data-model-row="a"] [data-slot="settings-model-no-fit"]')).toBeNull()
    expect(host.querySelector('[data-slot="settings-model-context-none"]')?.textContent).toBe("Checking the new choice…")
    release.shift()!()
    await settle()
    expect(host.querySelector('[data-model-row="a"] [data-slot="settings-model-no-fit"]')).not.toBeNull()
  })

  test("a click on a card's switch itself switches it off, once", async () => {
    setCatalog([
      entry("a", {
        present: true,
        weightsOnDisk: true,
        choices: { where: "pick", gpus: ["Card A", "Card B", "Card C"], context: null, style: "recommended", reasoning: null, sampling: {} } as never,
      }),
    ])
    const host = mount()
    await settle()
    if (!host.querySelector('[data-model-row="a"][data-open]')) host.querySelector<HTMLButtonElement>('[data-model-row="a"] button')!.click()
    await settle()
    host.querySelector<HTMLElement>('.settings-page-card [data-slot="switch-control"]')!.click()
    await settle()
    release.shift()!()
    await settle()
    expect(saved.map((call) => call.gpus)).toEqual([["Card B", "Card C"]])
    expect(host.querySelector<HTMLInputElement>('.settings-page-card input[type="checkbox"]')!.checked).toBe(false)
  })

  test("the page says which folder it looks for the models in, and where to change it", async () => {
    setCatalog([entry("a", { present: true, weightsOnDisk: true })])
    const host = mount()
    await settle()
    const line = host.querySelector('[data-slot="settings-models-folder-line"]')!
    expect(line.textContent).toContain("I look for the models in C:\\models.")
    expect(line.querySelector("code")?.textContent).toBe("C:\\models")
    expect(line.textContent).toContain("Change it in Computer")
    line.querySelector<HTMLButtonElement>('[data-action="settings-models-folder-change"]')!.click()
    expect(folderAsked.length).toBe(1)
  })

  test("the folder's «Change it» waits until the app says whether the folder is fixed, so a fixed folder never shows it", async () => {
    setCatalog([entry("a", { present: true, weightsOnDisk: true })])
    const answers: ((pinned: boolean) => void)[] = []
    Object.assign(window.__MANGO_DESKTOP__ as object, {
      modelsDir: {
        state: () => new Promise((resolve) => answers.push((pinned) => resolve({ path: "C:\\models", default_path: "C:\\models", chosen: false, pinned, moving: { status: "idle" } }))),
      },
    })
    const host = mount()
    await settle()
    const change = () => host.querySelector('[data-action="settings-models-folder-change"]')
    expect(host.querySelector('[data-slot="settings-models-folder-line"]')).not.toBeNull()
    expect(change()).toBeNull()
    answers[0](true)
    await settle()
    expect(change()).toBeNull()
    dispose!()
    host.remove()
    const open = mount()
    await settle()
    answers[1](false)
    await settle()
    expect(open.querySelector('[data-action="settings-models-folder-change"]')).not.toBeNull()
    delete (window.__MANGO_DESKTOP__ as { modelsDir?: unknown }).modelsDir
  })

  test("the models a user added that are not on the computer are in a group named for what it is", async () => {
    setCatalog([entry("mine", { user: true })])
    const host = mount()
    await settle()
    const titles = [...host.querySelectorAll("h3")].map((title) => title.textContent)
    expect(titles).toContain("Added by you, not on the computer")
    expect(titles.join()).not.toContain("to download")
    expect(it["settings.models.section.user"]).toBe("Aggiunti da te, non sul computer")
  })

  test("the space of the models says on which drives they are", async () => {
    setCatalog([entry("a", { present: true, weightsOnDisk: true })])
    const host = mount()
    await settle()
    expect(host.querySelector('[data-slot="settings-models-disk"]')?.textContent).toContain(
      "Space used by the models: 61 GB (56 GB on D:, 5.6 GB on C:)",
    )
  })

  test("a model whose files are on the computer is among those on the computer, offers its engine, and its progress stays in its row", async () => {
    setCatalog([
      entry("far"),
      entry("engine", { weightsOnDisk: true, bytes: 578 * 1024 ** 2, about: "Experimental." }),
      entry("mine", { user: true, weightsOnDisk: true, bytes: 578 * 1024 ** 2 }),
      entry("last"),
    ])
    const host = mount()
    await settle()
    const rows = () => [...host.querySelectorAll("[data-model-row]")].map((row) => row.getAttribute("data-model-row"))
    const groupOf = (key: string) => host.querySelector(`[data-model-row="${key}"]`)!.closest(".settings-page-box")!.previousElementSibling?.textContent
    expect(rows()).toEqual(["engine", "mine", "far", "last"])
    expect(groupOf("engine")).toBe("On the computer")
    expect(groupOf("mine")).toBe("On the computer")
    expect(groupOf("far")).toBe("Tried with Mango Code, to download")
    expect([...host.querySelectorAll("h3")].map((title) => title.textContent)).not.toContain("Added by you, not on the computer")
    expect(host.querySelector('[data-model-row="far"] [data-action="settings-model-download"]')?.textContent).toContain("Download · 28 GB")
    const engine = host.querySelector('[data-model-row="engine"]')!
    expect(engine.querySelector('[data-action="settings-model-download"]')?.textContent).toContain("Download the engine · 578 MB")
    expect(engine.textContent).toContain("already on the computer")
    // the download begins: the row goes on in its place with its progress, and no «Arriving» block pushes the list down
    setState(appState([download("engine", { label: "toq for the video cards", engine_only: true, done: 100 })]))
    await settle()
    expect(rows()).toEqual(["engine", "mine", "far", "last"])
    const coming = host.querySelector('[data-model-row="engine"]')!
    expect(coming.hasAttribute("data-download-row")).toBe(true)
    expect(coming.textContent).toContain("ENGINE")
    expect(coming.textContent).toContain("Downloading the engine")
    expect(host.querySelector('[data-action="settings-download-pause"]')).not.toBeNull()
    expect([...host.querySelectorAll("h3")].map((title) => title.textContent)).not.toContain("Arriving")
    // it ends: the row is a model of the computer that works
    setCatalog((list) => list?.map((m) => (m.key === "engine" ? { ...m, present: true } : m)))
    setState(appState())
    await settle()
    expect(rows()).toEqual(["engine", "mine", "far", "last"])
    expect(host.querySelector('[data-model-row="engine"] [data-action="settings-model-download"]')).toBeNull()
  })

  test("the engine of models on the computer stays in «Arriving», and the download of a model has its row", async () => {
    setCatalog([entry("engine", { weightsOnDisk: true }), entry("here", { present: true, weightsOnDisk: true })])
    ;(window as unknown as { __MANGO_DESKTOP__: { models: Record<string, unknown> } }).__MANGO_DESKTOP__.models.cancel = async (key: string) => void cancelled.push(key)
    const host = mount()
    await settle()
    setState(appState([download("engine", { engine_only: true }), download("here", { engine_only: true, label: "the engine" })]))
    await settle()
    expect([...host.querySelectorAll("h3")].map((title) => title.textContent)).toContain("Arriving")
    expect(host.querySelectorAll('[data-in-list]').length).toBe(1)
    host.querySelector<HTMLButtonElement>('[data-model-row="engine"] [data-action="settings-download-cancel"]')!.click()
    await settle()
    expect(cancelled).toEqual(["engine"])
  })

  test("a download that waits says what it waits for, and «Cancel» says it takes away what arrived", async () => {
    setCatalog([entry("big"), entry("engine", { weightsOnDisk: true, bytes: 358 * 1024 ** 2 })])
    const host = mount()
    await settle()
    setState(
      appState([
        download("big", { label: "Big", done: 8 * 1024 ** 3, total: 16 * 1024 ** 3 }),
        download("engine", { state: "waiting", engine_only: true, total: 358 * 1024 ** 2, waiting_for: "Big" }),
      ]),
    )
    await settle()
    const waiting = host.querySelector('[data-model-row="engine"]')!
    expect(waiting.textContent).toContain("waiting for Big")
    expect(host.querySelector('[data-model-row="big"]')!.textContent).not.toContain("waiting for")
    expect(waiting.querySelector<HTMLElement>('[data-action="settings-download-cancel"]')!.title).toBe("Cancel and delete what has arrived")
  })
})
