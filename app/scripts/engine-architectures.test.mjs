// The architecture lists of launcher/mango-engines.json: node --test app/scripts/engine-architectures.test.mjs
import assert from "node:assert/strict"
import fs from "node:fs"
import test from "node:test"
import { architecturesIn, CATALOG, origin, problems, render, SOURCES } from "./engine-architectures.mjs"

const catalog = JSON.parse(fs.readFileSync(CATALOG, "utf8"))

test("the names come from the map of architectures, without the encoder and without the unknown one", () => {
  const source = `
static const std::map<llm_arch, const char *> LLM_ARCH_NAMES = {
    { LLM_ARCH_CLIP,             "clip"             }, // dummy, only used by llama-quantize
    { LLM_ARCH_QWEN35,           "qwen35"           },
    { LLM_ARCH_LLAMA,  "llama" },
    {LLM_ARCH_NANBEIGE,"nanbeige"},
    { LLM_ARCH_UNKNOWN,          "(unknown)"        },
};
static const std::map<llm_kv, const char *> LLM_KV_NAMES = {
    { LLM_KV_GENERAL_TYPE, "general.type" },
};`
  assert.deepEqual(architecturesIn(source), ["llama", "nanbeige", "qwen35"])
})

test("a source without the map, or with an empty one, is an error and not an empty list", () => {
  assert.throws(() => architecturesIn("int main() {}"), /LLM_ARCH_NAMES/)
  assert.throws(() => architecturesIn("LLM_ARCH_NAMES = {\n};"), /no architecture/)
})

test("writing the catalog back changes nothing of its layout", () => {
  assert.equal(render(catalog), fs.readFileSync(CATALOG, "utf8"))
  assert.match(render({ engine: { no_mmap: ["-lm", "none"] } }), /"no_mmap": \["-lm", "none"\]/)
})

test("every engine that loads GGUF models has the list of the version it downloads", () => {
  assert.deepEqual(problems(catalog), [])
  for (const engine of Object.keys(SOURCES)) {
    const { from, names } = catalog[engine].architectures
    assert.equal(from, origin(engine, catalog[engine].version))
    assert.deepEqual(names, [...new Set(names)].sort(), `${engine}: sorted, once each`)
    assert.ok(names.includes("llama"), engine)
    assert.ok(!names.includes("clip") && !names.includes("(unknown)"), engine)
  }
})

test("the engines that run Qwen4 load its architecture", () => {
  for (const engine of ["llamacpp", "prism2"]) assert.ok(catalog[engine].architectures.names.includes("qwen4exp"), engine)
})

test("prism2 reads its list from the upstream build its version starts from", () => {
  assert.equal(SOURCES.prism2.read.tag("b12986-78ab1ed-r1"), "b12986")
  assert.equal(origin("prism2", "b12986-78ab1ed-r1"), "Federico-Anastasi/mango-prism@prism2-b12986-78ab1ed-r1")
})

test("a list made for another version is a problem", () => {
  const moved = structuredClone(catalog)
  moved.llamacpp.version = "b1"
  assert.match(problems(moved).join("\n"), /llamacpp: the architectures come from ggml-org\/llama.cpp@b12986, the version is ggml-org\/llama.cpp@b1/)
  delete moved.prism.architectures
  assert.match(problems(moved).join("\n"), /prism: no architectures/)
})

test("the image engine has no list: it does not load models with llama.cpp's loader", () => {
  assert.equal(catalog.sd.architectures, undefined)
})

test("the catalog is written the way the script writes it", () => {
  assert.equal(render(catalog), fs.readFileSync(CATALOG, "utf8"))
})
