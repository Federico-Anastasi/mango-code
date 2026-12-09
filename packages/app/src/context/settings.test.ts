import { describe, expect, test } from "bun:test"
import { defaultImageSettings, readRewriter } from "./settings"

describe("the settings of the pictures", () => {
  test("a request is rewritten by default, by the automatic choice", () => {
    expect(defaultImageSettings).toEqual({ rewrite: true, rewriter: null })
  })

  test("a saved rewriter is a provider and a model; anything else reads as the automatic choice", () => {
    expect(readRewriter({ providerID: "mango", modelID: "ling" })).toEqual({ providerID: "mango", modelID: "ling" })
    expect(readRewriter({ providerID: "mango", modelID: "ling", extra: 1 })).toEqual({
      providerID: "mango",
      modelID: "ling",
    })
    expect(readRewriter(null)).toBeNull()
    expect(readRewriter(undefined)).toBeNull()
    expect(readRewriter("ling")).toBeNull()
    expect(readRewriter({ providerID: "mango" })).toBeNull()
    expect(readRewriter({ providerID: "", modelID: "ling" })).toBeNull()
    expect(readRewriter({ providerID: "mango", modelID: 3 })).toBeNull()
  })
})
