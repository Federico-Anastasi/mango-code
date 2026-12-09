import { afterAll, expect, test } from "bun:test"
import http from "node:http"
import type { AddressInfo } from "node:net"
import { createRoot } from "solid-js"
import { createReader } from "./mango"

// A local server stands in for the agent. Each read of the catalog and of the computer answers with its own number; the
// third read of each is slow, so a read asked after it is the one that answers first.
const reads = { models: 0, computer: 0 }
const entry = (label: string) => ({
  key: "a",
  label,
  present: true,
  bytes: 1,
  verdict: { fits: true, where: null, reason: "", speed: null, fastest: false },
  choices: { where: "auto", gpus: [], context: null, style: "recommended", reasoning: null, sampling: {} },
  limits: { where: ["auto"], context: [32768], reasoning: [] },
})
const computer = (cpu: string) => ({
  gpus: [],
  cpu,
  cores: 8,
  ram_mib: 1024,
  disk: { path: "C:\\m", used_bytes: 1, free_bytes: 1 },
  engine: { label: "llama.cpp", installed: true },
})
const server = http.createServer(async (request, response) => {
  if (request.method === "OPTIONS") {
    response.writeHead(204, { "access-control-allow-origin": "*", "access-control-allow-headers": "*" })
    return response.end()
  }
  const path = new URL(request.url ?? "", "http://localhost").pathname
  const answer = (body: unknown) => {
    response.writeHead(200, { "content-type": "application/json", "access-control-allow-origin": "*" })
    response.end(JSON.stringify(body))
  }
  if (path === "/mango/state")
    return answer({ revision: 1, catalog_revision: 1, model: { phase: "none" }, default_model: null, downloads: [] })
  const n = path === "/mango/models" ? reads.models++ : reads.computer++
  if (n === 2) await Bun.sleep(300)
  answer(path === "/mango/models" ? { models: [entry(`read ${n}`)] } : computer(`read ${n}`))
})
await new Promise<void>((ready) => server.listen(0, "127.0.0.1", ready))
const url = `http://127.0.0.1:${(server.address() as AddressInfo).port}/`
afterAll(() => {
  server.closeAllConnections()
  server.close()
})

test("a refresh that another one replaced ends when the replacing one is shown", async () => {
  const { reader, dispose } = createRoot((dispose) => ({ reader: createReader(() => ({ url, http: {} })), dispose }))
  while (reader.catalog() === undefined || reader.computer() === undefined) await Bun.sleep(10)
  // the second refresh replaces the first, and its answer comes later
  const replaced = reader.refresh()
  const replacing = reader.refresh()
  await replaced
  expect(`${reader.catalog()?.[0].label} / ${reader.computer()?.cpu}`).toBe("read 2 / read 2")
  await replacing
  expect(`${reader.catalog()?.[0].label} / ${reader.computer()?.cpu}`).toBe("read 2 / read 2")
  dispose()
})
