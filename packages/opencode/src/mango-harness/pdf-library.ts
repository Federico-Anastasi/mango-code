import fs from "node:fs"
import { fileURLToPath } from "node:url"

/** The text of pdf.js, taken as a macro while the agent is built: an import of the same file as text would leave the
 *  bundle with the text only, and `unpdf` would find no functions in it. */
export const pdfLibrary = () => fs.readFileSync(fileURLToPath(import.meta.resolve("unpdf/pdfjs")), "utf8")
