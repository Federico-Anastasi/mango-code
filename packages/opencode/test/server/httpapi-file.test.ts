import { afterEach, describe, expect, test } from "bun:test"
import { Context, Effect } from "effect"
import fs from "fs/promises"
import path from "path"
import { HttpApiApp } from "../../src/server/routes/instance/httpapi/server"
import { FilePaths } from "../../src/server/routes/instance/httpapi/groups/file"
import { resetDatabase } from "../fixture/db"
import { disposeAllInstances, tmpdir } from "../fixture/fixture"
import { pollWithTimeout } from "../lib/effect"

const context = Context.empty() as Context.Context<unknown>

function request(route: string, directory: string, query?: Record<string, string>) {
  const url = new URL(`http://localhost${route}`)
  for (const [key, value] of Object.entries(query ?? {})) {
    url.searchParams.set(key, value)
  }
  return HttpApiApp.webHandler().handler(
    new Request(url, {
      headers: {
        "x-opencode-directory": directory,
      },
    }),
    context,
  )
}

afterEach(async () => {
  await disposeAllInstances()
  await resetDatabase()
})

describe("file HttpApi", () => {
  test("serves read endpoints", async () => {
    await using tmp = await tmpdir({ git: true })
    await Bun.write(path.join(tmp.path, "hello.txt"), "hello")

    const [list, content, status] = await Promise.all([
      request(FilePaths.list, tmp.path, { path: "." }),
      request(FilePaths.content, tmp.path, { path: "hello.txt" }),
      request(FilePaths.status, tmp.path),
    ])

    expect(list.status).toBe(200)
    expect(await list.json()).toContainEqual(
      expect.objectContaining({ name: "hello.txt", path: "hello.txt", type: "file" }),
    )

    expect(content.status).toBe(200)
    expect(await content.json()).toMatchObject({ type: "text", content: "hello" })

    expect(status.status).toBe(200)
    expect(await status.json()).toEqual([])
  })

  test("serves search endpoints", async () => {
    await using tmp = await tmpdir({ git: true })
    await Bun.write(path.join(tmp.path, "hello.txt"), "needle")

    const text = await request(FilePaths.findText, tmp.path, { pattern: "needle" })
    const files = await Effect.runPromise(
      pollWithTimeout(
        Effect.promise(async () => {
          const response = await request(FilePaths.findFile, tmp.path, { query: "hello", type: "file" })
          const body = await response.json()
          return body.includes("hello.txt") ? { response, body } : undefined
        }),
        "file search index was not ready",
      ),
    )

    expect(text.status).toBe(200)
    expect(await text.json()).toContainEqual(expect.objectContaining({ line_number: 1 }))

    expect(files.response.status).toBe(200)
    expect(files.body).toContain("hello.txt")
  })

  test("finds a file created or removed in the folder after the first search", async () => {
    await using tmp = await tmpdir({ git: true })
    await Bun.write(path.join(tmp.path, "marker.txt"), "m")
    const search = (query: string) =>
      request(FilePaths.findFile, tmp.path, { query, type: "file" }).then(
        (response) => response.json() as Promise<string[]>,
      )
    const until = (check: (found: string[]) => boolean, query: string, message: string) =>
      Effect.runPromise(
        pollWithTimeout(
          Effect.promise(async () => {
            const found = await search(query)
            return check(found) ? found : undefined
          }),
          message,
          "10 seconds",
        ),
      )
    await until((found) => found.includes("marker.txt"), "marker", "file search index was not ready")
    // The folder watcher subscribes a moment after the agent starts: a file it reports, with no announcement, shows it listens.
    let sentinel = 0
    await Effect.runPromise(
      pollWithTimeout(
        Effect.promise(async () => {
          sentinel += 1
          await Bun.write(path.join(tmp.path, `sentinella-${sentinel}.txt`), "x")
          await Bun.sleep(300)
          return (await search(`sentinella-${sentinel}`)).length > 0 ? true : undefined
        }),
        "the folder watcher is not listening",
        "10 seconds",
      ),
    )

    await Bun.write(path.join(tmp.path, "cena-di-pesce.md"), "pesce")
    expect(await until((found) => found.includes("cena-di-pesce.md"), "cena", "a new file was not found")).toEqual([
      "cena-di-pesce.md",
    ])

    await Bun.sleep(500)
    await fs.rm(path.join(tmp.path, "cena-di-pesce.md"))
    expect(await until((found) => found.length === 0, "cena", "a removed file is still found")).toEqual([])
  }, 30_000)
})
