import { describe, expect, test } from "bun:test"
import { createRoot } from "solid-js"
import { createStore } from "solid-js/store"
import { acceptedAttachments, acceptedExtensions, createPromptInputV2Attachments } from "./attachments"
import type { PromptInputV2Prompt } from "./types"

const word = "application/vnd.openxmlformats-officedocument.wordprocessingml.document"
const png = () => new File([Uint8Array.of(137, 80, 78, 71)], "foto.png", { type: "image/png" })
const jpg = () => new File([Uint8Array.of(255, 216, 255)], "scatto.jpg", { type: "image/jpeg" })
const note = () => new File(["ciao"], "nota.txt", { type: "text/plain" })
const pdf = () => new File(["%PDF-1.7"], "guida.pdf", { type: "application/pdf" })
const doc = () => new File([Uint8Array.of(80, 75, 3, 4)], "lettera.docx", { type: word })

function setup(images: boolean, extra: { readClipboardImage?: () => Promise<File | null> } = {}) {
  const [state, setState] = createStore<{ prompt: PromptInputV2Prompt }>({ prompt: [] })
  const calls = { warn: 0, refuse: 0, duplicate: 0 }
  const texts: string[] = []
  const attachments = createRoot(() =>
    createPromptInputV2Attachments({
      isDialogActive: () => false,
      warn: () => (calls.warn += 1),
      refuseImages: () => (calls.refuse += 1),
      duplicate: () => (calls.duplicate += 1),
      store: async (file) => ({ id: file.name, url: `blob:${file.name}` }),
      readClipboardImage: extra.readClipboardImage,
      capture: () => ({
        current: () => state.prompt,
        cursor: () => 0,
        set: (prompt) => setState("prompt", prompt),
      }),
      editor: () => ({}) as HTMLElement,
      focusEditor: () => undefined,
      addPart: (part) => part.type === "text" && texts.push(part.content) > 0,
      setDraggingType: () => undefined,
      images: () => images,
    }),
  )
  const names = () => state.prompt.flatMap((part) => (part.type === "image" ? [part.filename] : []))
  return { attachments, calls, names, texts }
}

const clipboard = (files: File[], text = "") =>
  ({
    clipboardData: {
      items: files.map((file) => ({ kind: "file", getAsFile: () => file })),
      getData: (type: string) => (type === "text/plain" ? text : ""),
    },
    preventDefault: () => undefined,
    stopPropagation: () => undefined,
  }) as unknown as ClipboardEvent

describe("attachments with a model that cannot see pictures", () => {
  test("a picture is not attached and one line says so", async () => {
    const box = setup(false)
    await box.attachments.addAttachments([png()])
    expect(box.names()).toEqual([])
    expect(box.calls).toEqual({ warn: 0, refuse: 1, duplicate: 0 })
  })

  test("two pictures and a text file: the text stays, the line is said once", async () => {
    const box = setup(false)
    await box.attachments.addAttachments([png(), note(), jpg()])
    expect(box.names()).toEqual(["nota.txt"])
    expect(box.calls.refuse).toBe(1)
    expect(box.calls.warn).toBe(0)
  })

  test("a copy from a spreadsheet, picture and text: the text is pasted, the picture refused", async () => {
    const box = setup(false)
    await box.attachments.handlePaste(clipboard([png()], "uno\tdue\ntre\tquattro"))
    expect(box.names()).toEqual([])
    expect(box.texts).toEqual(["uno\tdue\ntre\tquattro"])
    expect(box.calls.refuse).toBe(1)
  })

  test("documents stay: PDF, Word and text", async () => {
    const box = setup(false)
    await box.attachments.addAttachments([pdf(), doc(), note()])
    expect(box.names()).toEqual(["guida.pdf", "lettera.docx", "nota.txt"])
    expect(box.calls).toEqual({ warn: 0, refuse: 0, duplicate: 0 })
  })

  test("a file is told from its name and its bytes when the system gives no type, or a wrong one", async () => {
    const box = setup(false)
    const zipped = Uint8Array.of(80, 75, 3, 4, 0, 1)
    await box.attachments.addAttachments([
      new File([zipped], "balance-sheet.xlsx", { type: "" }),
      new File([zipped], "slide.PPTX", { type: "application/octet-stream" }),
      new File(["export const x = 1;"], "main.ts", { type: "video/mp2t" }),
      new File(['{"ok":true}'], "data.json", { type: "application/json" }),
    ])
    expect(box.names()).toEqual(["balance-sheet.xlsx", "slide.PPTX", "main.ts", "data.json"])
    expect(box.calls).toEqual({ warn: 0, refuse: 0, duplicate: 0 })
  })

  test("an archive and a binary file are not attached and one line says so", async () => {
    const box = setup(false)
    await box.attachments.addAttachments([
      new File([Uint8Array.of(80, 75, 3, 4, 0, 1)], "archive.zip", { type: "application/zip" }),
      new File([Uint8Array.of(0, 255, 1, 2)], "blob.bin", { type: "application/octet-stream" }),
    ])
    expect(box.names()).toEqual([])
    expect(box.calls.warn).toBe(1)
  })

  test("a picture pasted with ctrl V is not attached", async () => {
    const box = setup(false)
    await box.attachments.handlePaste(clipboard([png()]))
    expect(box.names()).toEqual([])
    expect(box.calls.refuse).toBe(1)
  })

  test("a screenshot read from the system clipboard is not attached", async () => {
    const box = setup(false, { readClipboardImage: async () => png() })
    await box.attachments.handlePaste(clipboard([]))
    expect(box.names()).toEqual([])
    expect(box.calls.refuse).toBe(1)
  })

  test("a picture dropped on the box is not attached", async () => {
    const box = setup(false)
    let prevented = false
    await box.attachments.handleDrop({
      preventDefault: () => (prevented = true),
      dataTransfer: { getData: () => "", files: [png()] },
    } as unknown as DragEvent)
    expect(prevented).toBe(true)
    expect(box.names()).toEqual([])
    expect(box.calls.refuse).toBe(1)
  })
})

describe("attachments with a model that sees pictures", () => {
  test("a picture is attached without a line", async () => {
    const box = setup(true)
    await box.attachments.addAttachments([png(), note()])
    expect(box.names()).toEqual(["foto.png", "nota.txt"])
    expect(box.calls).toEqual({ warn: 0, refuse: 0, duplicate: 0 })
  })

  test("the file input lists them", () => {
    expect(acceptedAttachments(true)).toContain("image/png")
    expect(acceptedAttachments(false)).not.toContain("image/png")
    expect(acceptedAttachments(false).some((item) => item.startsWith("image/"))).toBe(false)
    expect(acceptedAttachments(false)).toContain("application/pdf")
    expect(acceptedAttachments(false)).toContain("text/*")
  })

  test("the native picker lists the same files by their extensions, pictures only for a model that sees them", () => {
    const withPictures = acceptedExtensions(true)
    expect(withPictures).toEqual(expect.arrayContaining(["png", "jpg", "jpeg", "gif", "webp", "pdf", "docx", "xlsx", "pptx", "txt", "md", "json", "yml", "py"]))
    expect(new Set(withPictures).size).toBe(withPictures.length)
    expect(withPictures.some((extension) => extension.startsWith(".") || extension.includes("/"))).toBe(false)
    const textOnly = acceptedExtensions(false)
    for (const picture of ["png", "jpg", "jpeg", "gif", "webp"]) expect(textOnly).not.toContain(picture)
    expect(textOnly).toEqual(expect.arrayContaining(["pdf", "txt", "docx"]))
  })
})
