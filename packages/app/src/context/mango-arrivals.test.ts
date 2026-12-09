import { afterAll, expect, test } from "bun:test"
import http from "node:http"
import type { AddressInfo } from "node:net"
import { createRoot } from "solid-js"
import { createReader } from "./mango"

// A local server stands in for the agent, with a download that is coming, then ends or is cancelled.
let step: "coming" | "arrived" | "cancelled" = "coming"
const entry = (key: string, present: boolean) => ({
  key,
  label: key.toUpperCase(),
  present,
  bytes: 1,
  verdict: { fits: true, where: null, reason: "", speed: null, fastest: false },
  choices: { where: "auto", gpus: [], context: null, style: "recommended", reasoning: null, sampling: {} },
  limits: { where: ["auto"], context: [32768], reasoning: [] },
})
const computer = {
  gpus: [],
  cpu: "cpu",
  cores: 8,
  ram_mib: 1024,
  disk: { path: "C:\\m", used_bytes: 1, free_bytes: 1 },
  engine: { label: "llama.cpp", installed: true },
}
const download = (model: string) => ({ model, label: model, state: "active", done: 1, total: 10, bytes_per_second: 1, error: null })
const server = http.createServer((request, response) => {
  if (request.method === "OPTIONS") {
    response.writeHead(204, { "access-control-allow-origin": "*", "access-control-allow-headers": "*" })
    return response.end()
  }
  const path = new URL(request.url ?? "", "http://localhost").pathname
  const answer = (body: unknown) => {
    response.writeHead(200, { "content-type": "application/json", "access-control-allow-origin": "*" })
    response.end(JSON.stringify(body))
  }
  const revision = step === "coming" ? 1 : 2
  if (path === "/mango/state")
    return answer({
      revision,
      catalog_revision: revision,
      model: { phase: "none" },
      default_model: null,
      downloads: step === "coming" ? [download("kept"), download("dropped")] : [],
    })
  if (path === "/mango/models") return answer({ models: [entry("kept", step === "arrived"), entry("dropped", false)] })
  answer(computer)
})
await new Promise<void>((ready) => server.listen(0, "127.0.0.1", ready))
const url = `http://127.0.0.1:${(server.address() as AddressInfo).port}/`
afterAll(() => {
  server.closeAllConnections()
  server.close()
})

test("a download that ends is announced from the state, once; one that was cancelled is not", async () => {
  const { reader, dispose } = createRoot((dispose) => ({ reader: createReader(() => ({ url, http: {} })), dispose }))
  while (reader.catalog() === undefined || reader.state() === undefined) await Bun.sleep(10)
  expect(reader.arrivals()).toEqual([])
  step = "arrived"
  await reader.refresh()
  expect(reader.arrivals()).toEqual([{ key: "kept", label: "KEPT", engine: false }])
  reader.announced()
  await reader.refresh()
  expect(reader.arrivals()).toEqual([])
  dispose()
})
