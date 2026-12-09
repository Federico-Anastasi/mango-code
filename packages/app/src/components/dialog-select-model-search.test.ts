import { describe, expect, test } from "bun:test"
import { compareModels, groupModels, matchesModelSearch, paidProviders } from "./dialog-select-model-search"

describe("matchesModelSearch", () => {
  test("matches model names across separators", () => {
    expect(matchesModelSearch("gpt 5", ["GPT-5.5"])).toBe(true)
    expect(matchesModelSearch("gpt-5", ["GPT-5.5"])).toBe(true)
    expect(matchesModelSearch("gpt5", ["GPT-5.5"])).toBe(true)
  })

  test("matches any searchable model field", () => {
    expect(matchesModelSearch("open ai", ["GPT-5.5", "gpt-5.5", "OpenAI"])).toBe(true)
    expect(matchesModelSearch("gpt 5", ["GPT-5.5", "gpt-5.5", "OpenAI"])).toBe(true)
  })

  test("does not match unrelated searches", () => {
    expect(matchesModelSearch("claude", ["GPT-5.5", "gpt-5.5", "OpenAI"])).toBe(false)
  })
})

describe("compareModels", () => {
  const model = (provider: string, name: string) => ({ provider: { id: provider }, name })

  test("local models keep the order of the configuration, the others are sorted by name", () => {
    const items = [
      model("openrouter", "Zeta"),
      model("mango", "Qwen3.8"),
      model("openrouter", "Alfa"),
      model("mango", "Bonsai 2"),
      model("mango", "Qwen3.6"),
    ]
    expect(items.sort(compareModels).map((item) => item.name)).toEqual(["Qwen3.8", "Bonsai 2", "Qwen3.6", "Alfa", "Zeta"])
  })
})

describe("the groups of the model menu", () => {
  const model = (provider: string, providerName: string, name: string, cost = { input: 0, output: 0 }) => ({
    provider: { id: provider, name: providerName },
    name,
    cost,
  })

  test("this PC first, then the servers by name, the paid ones last; each group keeps its models in order", () => {
    const groups = groupModels(
      [
        model("server-3", "zeta.example", "Beta"),
        model("mango", "Mango", "Qwen4"),
        model("server-1", "openrouter.ai", "Qwen: Qwen4 Max"),
        model("server-3", "zeta.example", "Alfa"),
        model("server-2", "lan.example", "Gamma"),
        model("mango", "Mango", "Ling"),
      ],
      new Set(["server-1"]),
    )
    expect(groups.map((group) => [group.category, group.items.map((item) => item.name)])).toEqual([
      ["mango", ["Qwen4", "Ling"]],
      ["server-2", ["Gamma"]],
      ["server-3", ["Beta", "Alfa"]],
      ["server-1", ["Qwen: Qwen4 Max"]],
    ])
  })

  test("a server is paid when one of its models has a price, even if the search shows only its free ones", () => {
    const models = [
      model("mango", "Mango", "Qwen4"),
      model("server-1", "openrouter.ai", "Qwen: Qwen4 Max", { input: 1.2, output: 6 }),
      model("server-1", "openrouter.ai", "Free one"),
      model("server-2", "lan.example", "Alfa"),
    ]
    expect([...paidProviders(models)]).toEqual(["server-1"])
  })

  test("a price only for what is written is a price; a model that says no price, or zero, is free", () => {
    const bare = { provider: { id: "server-4", name: "bare.example" }, name: "No price" }
    expect([...paidProviders([model("server-3", "out.example", "Writes", { input: 0, output: 0.5 }), bare])]).toEqual(["server-3"])
    expect(paidProviders([bare, model("server-2", "lan.example", "Alfa")]).size).toBe(0)
    expect(paidProviders([]).size).toBe(0)
  })
})
