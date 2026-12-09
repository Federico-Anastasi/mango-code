// Tests of verify-signature.mjs: node --test app/scripts/verify-signature.test.mjs
// The keys here are made up for the test, in the format Tauri's signer writes (minisign): nothing of the real key.
import assert from "node:assert/strict"
import { createHash, generateKeyPairSync, sign } from "node:crypto"
import { spawnSync } from "node:child_process"
import fs from "node:fs"
import os from "node:os"
import path from "node:path"
import test, { after } from "node:test"
import { fileURLToPath } from "node:url"

const script = path.join(path.dirname(fileURLToPath(import.meta.url)), "verify-signature.mjs")
const work = fs.mkdtempSync(path.join(os.tmpdir(), "mango-verify-signature-"))
after(() => fs.rmSync(work, { recursive: true, force: true }))

const b64 = (bytes) => Buffer.from(bytes).toString("base64")

/** A made-up key pair: the minisign public key line and a function that signs as Tauri's signer does. */
function keys(id) {
  const { publicKey, privateKey } = generateKeyPairSync("ed25519")
  const raw = publicKey.export({ format: "der", type: "spki" }).subarray(-32)
  const keyId = Buffer.alloc(8, id)
  const pub = Buffer.concat([Buffer.from("Ed"), keyId, raw])
  return {
    pubkey: b64(`untrusted comment: minisign public key: TEST${id}\n${b64(pub)}\n`),
    /** The .sig of `data`: "ED" signs the BLAKE2b-512 hash of the file (what Tauri writes), "Ed" the file itself. */
    sig(data, { algorithm = "ED", comment = "timestamp:1 file:installer.exe" } = {}) {
      const message = algorithm === "ED" ? createHash("blake2b512").update(data).digest() : data
      const signature = sign(null, message, privateKey)
      const global = sign(null, Buffer.concat([signature, Buffer.from(comment)]), privateKey)
      const body = Buffer.concat([Buffer.from(algorithm), keyId, signature])
      return b64(`untrusted comment: signature from tauri secret key\n${b64(body)}\ntrusted comment: ${comment}\n${b64(global)}\n`)
    },
  }
}

/** Writes the three files the script reads and runs it. */
function verify({ pubkey, sig, data, tamper }) {
  const dir = fs.mkdtempSync(path.join(work, "run-"))
  const [exe, sigFile, conf] = ["installer.exe", "installer.exe.sig", "tauri.conf.json"].map((n) => path.join(dir, n))
  fs.writeFileSync(exe, data)
  fs.writeFileSync(sigFile, tamper ? tamper(sig) : sig)
  fs.writeFileSync(conf, JSON.stringify({ plugins: { updater: { pubkey } } }))
  return spawnSync(process.execPath, [script, exe, sigFile, conf], { encoding: "utf8" })
}

const installer = Buffer.from("the bytes of an installer, as far as the test is concerned")

test("a signature made with the key of the app is valid on the file and on its comment", () => {
  const key = keys(1)
  const run = verify({ pubkey: key.pubkey, sig: key.sig(installer), data: installer })
  assert.equal(run.status, 0, run.stderr)
  assert.match(run.stdout, /on the file: valid; on the trusted comment: valid/)
})

test("the older form, which signs the file itself, is valid too", () => {
  const key = keys(2)
  const run = verify({ pubkey: key.pubkey, sig: key.sig(installer, { algorithm: "Ed" }), data: installer })
  assert.equal(run.status, 0, run.stderr)
})

test("a file that is not the one that was signed is refused", () => {
  const key = keys(3)
  const run = verify({ pubkey: key.pubkey, sig: key.sig(installer), data: Buffer.concat([installer, Buffer.from("!")]) })
  assert.equal(run.status, 1)
  assert.match(run.stdout, /signature on the file: INVALID/)
})

test("a signature made with another key is refused before anything is checked", () => {
  const run = verify({ pubkey: keys(4).pubkey, sig: keys(5).sig(installer), data: installer })
  assert.notEqual(run.status, 0)
  assert.match(run.stderr, /made with another key/)
})

test("a key that has the same id but is another key is refused on the file", () => {
  const run = verify({ pubkey: keys(6).pubkey, sig: keys(6).sig(installer), data: installer })
  assert.equal(run.status, 1)
  assert.match(run.stdout, /INVALID/)
})

test("a trusted comment that was changed after the signature is refused", () => {
  const key = keys(7)
  const run = verify({
    pubkey: key.pubkey,
    sig: key.sig(installer),
    data: installer,
    tamper: (sig) => b64(Buffer.from(sig, "base64").toString("utf8").replace("installer.exe", "another.exe")),
  })
  assert.equal(run.status, 1)
  assert.match(run.stdout, /on the file: valid; on the trusted comment: INVALID/)
})

test("without the three files it says how to use it", () => {
  const run = spawnSync(process.execPath, [script], { encoding: "utf8" })
  assert.notEqual(run.status, 0)
  assert.match(run.stderr, /usage: node app\/scripts\/verify-signature\.mjs/)
})
