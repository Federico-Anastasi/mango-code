import { describe, expect, test } from "bun:test"
import { directoryPickerKind, pickerStart } from "./directory-picker-policy"

const local = {
  type: "sidecar",
  variant: "base",
  http: { url: "http://localhost:4096" },
} as const
const remote = {
  type: "ssh",
  host: "example.test",
  http: { url: "http://localhost:4096" },
} as const

describe("directoryPickerKind", () => {
  test("uses the native picker only for local desktop projects", () => {
    expect(directoryPickerKind("desktop", local)).toBe("native")
    expect(directoryPickerKind("desktop", remote)).toBe("server")
    expect(directoryPickerKind("web", local)).toBe("server")
  })

  test("uses the native picker on the web UI only with the desktop bridge", () => {
    expect(directoryPickerKind("web", local, true)).toBe("native")
    expect(directoryPickerKind("web", remote, true)).toBe("server")
  })
})

describe("pickerStart", () => {
  test("a picker opens where it was asked to, else where the projects are, else where Windows puts it", async () => {
    const projects = async () => "C:\\Users\\ada\\Documents\\Mango Code"
    expect(await pickerStart("D:\\work", projects)).toBe("D:\\work")
    expect(await pickerStart(undefined, projects)).toBe("C:\\Users\\ada\\Documents\\Mango Code")
    expect(await pickerStart(undefined, () => Promise.reject(new Error("no")))).toBeUndefined()
    expect(await pickerStart(undefined, undefined)).toBeUndefined()
  })
})
