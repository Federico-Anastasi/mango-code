import { expect, test } from "bun:test"
import fs from "node:fs"
import os from "node:os"
import path from "node:path"
import { replaceFile } from "@/util/replace-file"

test("a file that another program keeps reading is replaced every time", async () => {
  const folder = fs.mkdtempSync(path.join(os.tmpdir(), "replace-file-"))
  const file = path.join(folder, "settings.json")
  fs.writeFileSync(file, "start")
  const reader = Bun.spawn(
    [process.execPath, "-e", `console.log("reading"); for (;;) { try { require("fs").readFileSync(${JSON.stringify(file)}) } catch {} }`],
    { stdout: "pipe", stderr: "ignore", windowsHide: true },
  )
  try {
    await reader.stdout.getReader().read()
    Array.from({ length: 200 }, (_, i) => {
      fs.writeFileSync(`${file}.tmp`, String(i))
      replaceFile(`${file}.tmp`, file)
      expect(fs.readFileSync(file, "utf8")).toBe(String(i))
    })
  } finally {
    reader.kill()
    await reader.exited
    fs.rmSync(folder, { recursive: true, force: true })
  }
})

test("what cannot be replaced is an error at once", () => {
  const missing = path.join(os.tmpdir(), "replace-file-not-there.tmp")
  expect(() => replaceFile(missing, `${missing}.json`)).toThrow("ENOENT")
})
