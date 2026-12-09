// The agent ships as a bundle, where a module exists once for every way it is imported.
import { afterAll, expect, test } from "bun:test"
import fs from "node:fs"
import os from "node:os"
import path from "node:path"

const ROOT = fs.mkdtempSync(path.join(os.tmpdir(), "pdf-bundle-"))
afterAll(() => fs.rmSync(ROOT, { recursive: true, force: true }))

const SOURCE = path.resolve(import.meta.dir, "..", "..", "src").replaceAll("\\", "/")
const DRAWN = "BT /F1 18 Tf 20 100 Td (Quarterly figures) Tj ET"
const PDF = `%PDF-1.4
1 0 obj<</Type/Catalog/Pages 2 0 R>>endobj
2 0 obj<</Type/Pages/Kids[3 0 R]/Count 1>>endobj
3 0 obj<</Type/Page/Parent 2 0 R/MediaBox[0 0 300 200]/Contents 4 0 R/Resources<</Font<</F1 5 0 R>>>>>>endobj
4 0 obj<</Length ${DRAWN.length}>>stream
${DRAWN}
endstream endobj
5 0 obj<</Type/Font/Subtype/Type1/BaseFont/Helvetica>>endobj
trailer<</Root 1 0 R/Size 6>>
%%EOF`

test("the bundled agent reads a PDF and carries the library that draws its pages", async () => {
  const entry = path.join(ROOT, "entry.ts")
  const file = path.join(ROOT, "figures.pdf")
  fs.writeFileSync(file, PDF)
  fs.writeFileSync(
    entry,
    `import { documentToText } from "${SOURCE}/util/document-text"
import { pdfjs } from "${SOURCE}/mango-harness/pdfpage"
console.log(JSON.stringify({ text: await documentToText("pdf", await Bun.file(process.argv[2]).bytes()), library: pdfjs.includes("getDocument") }))`,
  )
  const built = await Bun.build({
    entrypoints: [entry],
    outdir: path.join(ROOT, "out"),
    target: "bun",
    format: "esm",
    conditions: ["bun", "node"],
    minify: true,
    splitting: true,
    tsconfig: path.resolve(SOURCE, "..", "tsconfig.json"),
    // as the agent's own build leaves it out (script/build.ts)
    external: ["@aws-sdk/client-s3"],
  })
  expect(built.success).toBe(true)
  const run = Bun.spawn([process.execPath, path.join(ROOT, "out", "entry.js"), file], {
    stdout: "pipe",
    stderr: "pipe",
    windowsHide: true,
  })
  const [out, err] = await Promise.all([new Response(run.stdout).text(), new Response(run.stderr).text()])
  expect(await run.exited, err).toBe(0)
  const read = JSON.parse(out)
  expect(read.text).toContain("Quarterly figures")
  expect(read.library).toBe(true)
}, 60_000)
