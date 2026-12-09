import fs from "node:fs"

const HELD = ["EPERM", "EACCES", "EBUSY"]

/**
 * Puts `temporary` in the place of `file`. On Windows the rename is refused while another program has `file` open, even only
 * to read it for an instant: it is tried again for up to half a second.
 */
export function replaceFile(temporary: string, file: string, attempts = 50) {
  try {
    fs.renameSync(temporary, file)
  } catch (error) {
    if (attempts === 0 || !HELD.includes((error as NodeJS.ErrnoException).code ?? "")) throw error
    Bun.sleepSync(10)
    replaceFile(temporary, file, attempts - 1)
  }
}
