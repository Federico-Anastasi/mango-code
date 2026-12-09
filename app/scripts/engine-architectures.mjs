// The architectures each llama.cpp engine loads, read from its source at the tag the catalog downloads and written into
// launcher/mango-engines.json (`architectures`), where the app compares them with the one a GGUF file says it has before
// downloading it. After a change of an engine's version: `node app/scripts/engine-architectures.mjs`; its test fails
// while a list is not the one of the version the catalog downloads.
import fs from "node:fs"
import path from "node:path"
import { fileURLToPath } from "node:url"

export const CATALOG = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..", "..", "launcher", "mango-engines.json")

// The engines that read GGUF models with llama.cpp's loader, where their source is and how a version names its tag.
// `read`: a fork that adds no architecture to the upstream build it starts from keeps that build's list, which is read
// there: its own tag is published after its line in the catalog is written.
export const SOURCES = {
  llamacpp: { repo: "ggml-org/llama.cpp", tag: (version) => version },
  prism: { repo: "Federico-Anastasi/mango-prism", tag: (version) => `prism-${version}` },
  prism2: { repo: "Federico-Anastasi/mango-prism", tag: (version) => `prism2-${version}`, read: { repo: "ggml-org/llama.cpp", tag: (version) => version.split("-")[0] } },
  toq: { repo: "Federico-Anastasi/mango-toq", tag: (version) => `toq-${version}` },
}

// `clip` is the image encoder, which the engine reads with its own loader, and `(unknown)` is no architecture.
const NOT_MODELS = new Set(["clip", "(unknown)"])

export const origin = (engine, version) => `${SOURCES[engine].repo}@${SOURCES[engine].tag(version)}`

/** The names in `LLM_ARCH_NAMES` of the text of `src/llama-arch.cpp`. */
export function architecturesIn(source) {
  const start = source.indexOf("LLM_ARCH_NAMES = {")
  const end = start < 0 ? -1 : source.indexOf("\n};", start)
  if (end < 0) throw new Error("LLM_ARCH_NAMES is not in the source")
  const names = [...source.slice(start, end).matchAll(/\{\s*LLM_ARCH_\w+\s*,\s*"([^"]+)"\s*\}/g)]
    .map((m) => m[1])
    .filter((name) => !NOT_MODELS.has(name))
  if (names.length === 0) throw new Error("LLM_ARCH_NAMES has no architecture")
  return [...new Set(names)].sort()
}

/** The catalog as the file holds it: two spaces, a list of strings on one line, and the names of an architecture list wrapped in a few lines. */
export function render(catalog) {
  const text = JSON.stringify(catalog, null, 2)
    .replace(/("(?!names")[^"]+": )\[\n((?:\s+"[^"\n]*",?\n)+)\s+\]/g, (_, key, body) => `${key}[${body.trim().split(/,\n\s+/).join(", ")}]`)
    .replace(/"names": \[([^\]]*)\]/g, (_, body) => {
      const lines = []
      let line = ""
      for (const name of body.match(/"[^"]+"/g)) {
        if (line && line.length + name.length > 100) {
          lines.push(line)
          line = ""
        }
        line += `${line ? " " : ""}${name},`
      }
      lines.push(line)
      return `"names": [\n${lines.map((l) => `        ${l}`).join("\n").replace(/,$/, "")}\n      ]`
    })
  return text + "\n"
}

/** What is wrong with the lists of `catalog`: an engine without one, or one made from another version. */
export function problems(catalog) {
  return Object.entries(SOURCES).flatMap(([engine, source]) => {
    const entry = catalog[engine]
    if (!entry) return [`${engine}: not in the catalog`]
    const expected = `${source.repo}@${source.tag(entry.version)}`
    if (!entry.architectures) return [`${engine}: no architectures`]
    if (entry.architectures.from !== expected) return [`${engine}: the architectures come from ${entry.architectures.from}, the version is ${expected}`]
    return []
  })
}

async function main() {
  const catalog = JSON.parse(fs.readFileSync(CATALOG, "utf8"))
  for (const [engine, source] of Object.entries(SOURCES)) {
    const entry = catalog[engine]
    const from = origin(engine, entry.version)
    const read = source.read ?? source
    const url = `https://raw.githubusercontent.com/${read.repo}/${read.tag(entry.version)}/src/llama-arch.cpp`
    const response = await fetch(url)
    if (!response.ok) throw new Error(`${url}: ${response.status}`)
    const { architectures: _, build, ...rest } = entry
    catalog[engine] = { ...rest, architectures: { from, names: architecturesIn(await response.text()) }, build }
    console.log(`${engine}: ${catalog[engine].architectures.names.length} architectures from ${from}`)
  }
  fs.writeFileSync(CATALOG, render(catalog))
}

if (process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url)) await main()
