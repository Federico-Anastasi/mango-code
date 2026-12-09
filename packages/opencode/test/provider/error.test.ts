import { describe, expect, test } from "bun:test"
import { ProviderError } from "@/provider/error"

describe("provider stream errors", () => {
  test("retries provider stream errors without a code", () => {
    const messages = [
      "The model is currently at capacity due to high demand. Please try again in a few minutes, or use a higher service tier for priority processing: https://docs.x.ai/developers/advanced-api-usage/priority-processing",
      "The model is temporarily unavailable.",
    ]

    for (const message of messages)
      expect(
        ProviderError.parseStreamError({
          type: "error",
          error: { message },
        }),
      ).toEqual({
        type: "api_error",
        message,
        isRetryable: true,
        responseBody: JSON.stringify({ type: "error", error: { message } }),
      })
  })
})

describe("the sizes an engine gives of a request that did not fit", () => {
  test("are read from the fields of llama.cpp's error", () => {
    const body = JSON.stringify({
      error: { code: 400, message: "the request exceeds the available context size, try increasing it", type: "exceed_context_size_error", n_prompt_tokens: 40100, n_ctx: 32768 },
    })
    expect(ProviderError.overflowSizes(body)).toEqual({ tokens: 40100, context: 32768 })
  })

  test("are read from its sentence when the fields are not there", () => {
    const body = JSON.stringify({ error: { message: "request (40100 tokens) exceeds the available context size (32768 tokens), try increasing it" } })
    expect(ProviderError.overflowSizes(body)).toEqual({ tokens: 40100, context: 32768 })
  })

  test("are nothing when the server does not say both, or does not answer in JSON", () => {
    expect(ProviderError.overflowSizes(JSON.stringify({ error: { message: "too large", n_ctx: 32768 } }))).toBeUndefined()
    expect(ProviderError.overflowSizes("<html>413</html>")).toBeUndefined()
    expect(ProviderError.overflowSizes(undefined)).toBeUndefined()
  })
})
