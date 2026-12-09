// Every file a plugin of the agent reads from the distribution (`MANGO_HOME`) must be carried by the installer: a plugin that
// reads a file the installed app does not have fails at the agent's start.
// node --test app/scripts/plugin-files.test.mjs
import assert from "node:assert/strict"
import fs from "node:fs"
import path from "node:path"
import test from "node:test"
import { fileURLToPath } from "node:url"

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..", "..")
const plugins = path.join(root, "launcher", "opencode-home", "plugin")
const installer = fs.readFileSync(path.join(root, "app", "scripts", "prepare-installer.mjs"), "utf8")

const listed = (name) => [...installer.match(new RegExp(`const ${name} = \\[([^\\]]*)\\]`))[1].matchAll(/"([^"]+)"/g)].map((m) => m[1])
const files = listed("FILES")
const folders = listed("TRACKED_DIRS")
const carried = (file) => files.includes(file) || folders.some((folder) => file.startsWith(`${folder}/`))

/** The files a plugin reads below MANGO_HOME, by the two ways the plugins spell it. */
function readFromHome(source) {
  const joined = [...source.matchAll(/path\.join\(HOME((?:,\s*"[^"]+")+)\)/g)].map((m) => [...m[1].matchAll(/"([^"]+)"/g)].map((s) => s[1]).join("/"))
  const folder = source.match(/\$\{process\.env\.MANGO_HOME\}\\\\([\w\\]+)`/)?.[1].replaceAll("\\\\", "/")
  const inFolder = folder ? [...source.matchAll(/"([\w-]+\.md)"/g)].map((m) => `${folder}/${m[1]}`) : []
  return [...joined, ...inFolder]
}

test("every file the plugins read from the distribution is in the installer", () => {
  const plugin = fs.readdirSync(plugins).filter((f) => f.endsWith(".js"))
  const read = new Map()
  for (const name of plugin) {
    const source = fs.readFileSync(path.join(plugins, name), "utf8")
    const found = readFromHome(source)
    if (/MANGO_HOME/.test(source)) assert.ok(found.length, `${name} uses MANGO_HOME in a way this test does not read: teach it`)
    found.forEach((file) => read.set(file, name))
  }
  assert.ok(read.has("harness/shared/team-dev.md") && read.has("harness/shared/team-manager.md") && read.has("harness/shared/web-text.md"), [...read.keys()].join(", "))
  for (const [file, name] of read) assert.ok(carried(file), `${name} reads ${file}, which prepare-installer.mjs does not carry`)
})
