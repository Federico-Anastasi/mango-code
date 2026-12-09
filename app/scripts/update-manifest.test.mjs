// Tests of update-manifest.mjs, the script that writes latest.json: node --test app/scripts/update-manifest.test.mjs
// The script finds the installer from its own place (app/target/release/bundle/nsis), so it runs from a copy in a
// temporary folder that has the same shape: the real build folder is never read or written.
import assert from "node:assert/strict"
import { spawnSync } from "node:child_process"
import fs from "node:fs"
import os from "node:os"
import path from "node:path"
import test, { after } from "node:test"
import { fileURLToPath } from "node:url"

const source = path.join(path.dirname(fileURLToPath(import.meta.url)), "update-manifest.mjs")
const work = fs.mkdtempSync(path.join(os.tmpdir(), "mango-update-manifest-"))
after(() => fs.rmSync(work, { recursive: true, force: true }))

/** A folder shaped like `app` with the installers and signatures given, and the script run in it. */
function run(files, args, env = {}) {
  const app = fs.mkdtempSync(path.join(work, "app-"))
  const nsis = path.join(app, "target", "release", "bundle", "nsis")
  fs.mkdirSync(nsis, { recursive: true })
  fs.mkdirSync(path.join(app, "scripts"))
  fs.copyFileSync(source, path.join(app, "scripts", "update-manifest.mjs"))
  for (const [name, text] of Object.entries(files)) fs.writeFileSync(path.join(nsis, name), text)
  const done = spawnSync(process.execPath, [path.join(app, "scripts", "update-manifest.mjs"), ...args], {
    encoding: "utf8",
    env: { ...process.env, GITHUB_REPOSITORY: "", ...env },
  })
  const manifest = path.join(nsis, "latest.json")
  return { ...done, manifest: fs.existsSync(manifest) ? JSON.parse(fs.readFileSync(manifest, "utf8")) : undefined }
}

const INSTALLER = "Mango Code_0.4.2_x64-setup.exe"

test("latest.json has the version of the installer, its signature and the address of the asset of that release", () => {
  const done = run({ [INSTALLER]: "installer", [`${INSTALLER}.sig`]: "  the-signature\r\n" }, ["--notes", "A change."], { GITHUB_REPOSITORY: "someone/some-repo" })
  assert.equal(done.status, 0, done.stderr)
  assert.equal(done.manifest.version, "0.4.2")
  assert.equal(done.manifest.notes, "A change.")
  assert.ok(!Number.isNaN(Date.parse(done.manifest.pub_date)))
  assert.deepEqual(done.manifest.platforms, {
    "windows-x86_64": { signature: "the-signature", url: "https://github.com/someone/some-repo/releases/download/v0.4.2/Mango.Code_0.4.2_x64-setup.exe" },
  })
})

test("a test before publishing can name another address, and a pre-release keeps its tail in the version", () => {
  const name = "Mango Code_0.5.0-rc.1_x64-setup.exe"
  const done = run({ [name]: "installer", [`${name}.sig`]: "sig" }, ["--notes", "n", "--url", "http://127.0.0.1:8765/installer.exe"])
  assert.equal(done.status, 0, done.stderr)
  assert.equal(done.manifest.version, "0.5.0-rc.1")
  assert.equal(done.manifest.platforms["windows-x86_64"].url, "http://127.0.0.1:8765/installer.exe")
})

test("the notes can come from the list of changes in the release notes", () => {
  const notes = path.join(work, "v0.4.2.md")
  fs.writeFileSync(notes, ["Text.", "", "**Changed since 0.4.1**", "- One [thing](https://example.com).", "- Another.", "", "**Install**", "- Not this."].join("\n"))
  const done = run({ [INSTALLER]: "installer", [`${INSTALLER}.sig`]: "sig" }, ["--notes-file", notes])
  assert.equal(done.status, 0, done.stderr)
  assert.equal(done.manifest.notes, "- One thing.\n- Another.")
})

test("an installer that was not signed gets no manifest: the signature is made by the build's own phase", () => {
  const done = run({ [INSTALLER]: "installer" }, ["--notes", "n"])
  assert.notEqual(done.status, 0)
  assert.match(done.stderr, /is missing: the installer is signed by build\.ps1 -Phase Sign/)
  assert.equal(done.manifest, undefined)
})

test("it needs exactly one installer, and notes", () => {
  const none = run({}, ["--notes", "n"])
  assert.notEqual(none.status, 0)
  assert.match(none.stderr, /one installer expected .*found: none/)
  const two = run({ [INSTALLER]: "a", "Mango Code_0.4.3_x64-setup.exe": "b" }, ["--notes", "n"])
  assert.notEqual(two.status, 0)
  assert.match(two.stderr, /one installer expected/)
  const noNotes = run({ [INSTALLER]: "installer", [`${INSTALLER}.sig`]: "sig" }, [])
  assert.notEqual(noNotes.status, 0)
  assert.match(noNotes.stderr, /--notes-file <release notes> or --notes <text> is required/)
  const noVersion = run({ "Mango Code-setup.exe": "x" }, ["--notes", "n"])
  assert.notEqual(noVersion.status, 0)
  assert.match(noVersion.stderr, /no version in the installer's name/)
})
