// What only a development build may do is compiled out of a release: node --test app/scripts/debug-only.test.mjs
import assert from "node:assert/strict"
import fs from "node:fs"
import path from "node:path"
import test from "node:test"
import { fileURLToPath } from "node:url"

const app = path.join(path.dirname(fileURLToPath(import.meta.url)), "..")
const sources = ["src-tauri", "crates"].flatMap((dir) =>
  fs
    .readdirSync(path.join(app, dir), { recursive: true })
    .map((name) => path.join(dir, name))
    .filter((name) => name.endsWith(".rs") && !name.split(path.sep).includes("target")),
)

test("the variable that swaps the public key of the updates exists only in code that a release build does not compile", () => {
  const found = sources.flatMap((name) => {
    const lines = fs.readFileSync(path.join(app, name), "utf8").split(/\r?\n/)
    return lines.flatMap((line, i) => (line.includes("MANGO_UPDATE_PUBKEY") && !line.trim().startsWith("//") ? [{ name, i, lines }] : []))
  })
  assert.ok(found.length > 0, "the variable is read somewhere")
  for (const { name, i, lines } of found) {
    // the nearest `fn` above the use carries the attribute that leaves it out of a release build
    let at = i
    while (at > 0 && !/^\s*(pub(\(crate\))? )?(async )?fn /.test(lines[at])) at--
    let attributes = at - 1
    while (attributes > 0 && /^\s*(#\[|\/\/\/)/.test(lines[attributes])) attributes--
    const block = lines.slice(attributes + 1, at).join("\n")
    assert.match(block, /#\[cfg\(debug_assertions\)\]/, `${name}:${i + 1} is in a function that a release build compiles`)
  }
})

test("a release build has no debug assertions", () => {
  const release = fs.readFileSync(path.join(app, "Cargo.toml"), "utf8").split(/^\[profile\.release/m)
  assert.equal(release.length, 2, "one [profile.release] in app/Cargo.toml")
  assert.doesNotMatch(release[1].split(/^\[/m)[0], /debug-assertions/)
})
