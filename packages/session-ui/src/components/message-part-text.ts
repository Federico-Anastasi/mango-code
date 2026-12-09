export function readPartText(accum: Record<string, string> | undefined, part: { id: string; text?: string }): string {
  return (accum?.[part.id] ?? part.text ?? "").trim()
}

// A code block with nothing inside is drawn as an empty dark box: a reply made only of those has nothing to show.
const emptyCodeBlock = /^[ \t]{0,3}(`{3,}|~{3,})[^\n`]*\n(?:[ \t]*\n)*[ \t]{0,3}\1[`~]*[ \t]*$/gm

export function hasContent(text: string | undefined): boolean {
  return !!text?.replace(emptyCodeBlock, "").trim()
}

/** Tools the chat does not draw: a turn that only used these shows nothing of them. */
export const HIDDEN_TOOLS: ReadonlySet<string> = new Set(["todowrite"])

/** What a group of tools that gathered context is called: a group of reads alone is not «searching the files». */
export function contextTitleKeys(summary: { read: number; search: number; list: number }) {
  if (summary.search || summary.list || !summary.read)
    return { active: "ui.sessionTurn.status.gatheringContext", done: "ui.sessionTurn.status.gatheredContext" } as const
  if (summary.read === 1)
    return { active: "ui.sessionTurn.status.readingFile", done: "ui.sessionTurn.status.readFile" } as const
  return { active: "ui.sessionTurn.status.readingFiles", done: "ui.sessionTurn.status.readFiles" } as const
}
