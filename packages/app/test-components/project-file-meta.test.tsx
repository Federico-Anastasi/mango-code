import { afterEach, describe, expect, test } from "bun:test"
import { render } from "solid-js/web"
import { DataProvider, type ProjectFiles } from "@opencode-ai/session-ui/context/data"
import { ProjectFileMeta } from "@opencode-ai/session-ui/project-file-meta"

let dispose: (() => void) | undefined
afterEach(() => {
  dispose?.()
  dispose = undefined
  document.body.replaceChildren()
})

const files: ProjectFiles = {
  info: async () => ({ size: 1024, isDir: false }),
  open: async () => {},
  reveal: async () => {},
}

function actions(path: string) {
  dispose?.()
  const host = document.createElement("div")
  document.body.append(host)
  dispose = render(
    () => (
      <DataProvider data={{} as never} directory="/project" files={files}>
        <ProjectFileMeta path={path} details />
      </DataProvider>
    ),
    host,
  )
  return Array.from(host.querySelectorAll('[data-slot="project-file-action"]')).map((action) => action.textContent)
}

describe("the actions of a file in the chat", () => {
  test("a file the panel can show has Open and Show in folder", () => {
    for (const name of ["a.pdf", "a.png", "a.jpg", "a.jpeg", "a.gif", "a.webp", "a.bmp", "a.ico", "a.svg", "a.html", "a.htm"])
      expect(actions(`/project/${name}`)).toEqual(["Open", "Show in folder"])
  })

  test("any other file has only Show in folder", () => {
    for (const name of ["a.js", "a.css", "a.md", "a.docx", "a.xlsx", "a.zip", "Makefile"])
      expect(actions(`/project/${name}`)).toEqual(["Show in folder"])
  })
})
