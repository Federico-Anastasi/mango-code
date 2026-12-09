import { describe, expect, test } from "bun:test"
import { createRoot, createSignal } from "solid-js"
import type { Prompt } from "@/context/prompt"
import { dropImagesForBlindModel, modelSeesImages } from "@/components/prompt-input/images"

const text = { type: "text", content: "guarda", start: 0, end: 6 } as const
const picture = (id: string, mime = "image/png") =>
  ({ type: "image", id, filename: `${id}.png`, mime, blob: { id, url: `blob:${id}` } }) as const
const pdf = picture("guida", "application/pdf")

describe("modelSeesImages", () => {
  test("only a model whose capabilities say no is held back", () => {
    expect(modelSeesImages({ capabilities: { input: { image: false } } })).toBe(false)
    expect(modelSeesImages({ capabilities: { input: { image: true } } })).toBe(true)
    expect(modelSeesImages({ capabilities: {} })).toBe(true)
    expect(modelSeesImages(undefined)).toBe(true)
  })
})

describe("dropImagesForBlindModel", () => {
  function box(initial: Prompt, sees: boolean) {
    const said: number[] = []
    const control = createRoot((dispose) => {
      const [prompt, setPrompt] = createSignal<Prompt>(initial)
      const [seen, setSeen] = createSignal(sees)
      dropImagesForBlindModel({
        sees: seen,
        prompt,
        cursor: () => 6,
        set: (next) => setPrompt(next),
        say: () => said.push(1),
      })
      return { prompt, setPrompt, setSeen, dispose }
    })
    return { ...control, said }
  }

  test("with a model that sees, nothing changes", () => {
    const view = box([text, picture("a")], true)
    expect(view.prompt()).toEqual([text, picture("a")])
    expect(view.said).toEqual([])
    view.dispose()
  })

  test("when the model changes to one that does not see, the images go out, the rest stays, and one line is said", () => {
    const view = box([text, picture("a"), pdf, picture("b")], true)
    view.setSeen(false)
    expect(view.prompt()).toEqual([text, pdf])
    expect(view.said).toEqual([1])
    view.dispose()
  })

  test("a draft that arrives with images for a model that does not see is cleaned too", () => {
    const view = box([text], false)
    view.setPrompt([text, picture("a")])
    expect(view.prompt()).toEqual([text])
    expect(view.said).toEqual([1])
    view.dispose()
  })

  test("with nothing to take out, nothing is said", () => {
    const view = box([text, pdf], false)
    expect(view.prompt()).toEqual([text, pdf])
    expect(view.said).toEqual([])
    view.dispose()
  })
})
