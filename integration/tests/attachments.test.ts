// The user attaches files to a message, in the app's real window, with the real mouse: «Immagini e file» in the box's «+» menu
// opens the app's own file picker, centred over the window (the test answers the real dialog with the paths), or a file is dropped on the box; a picture,
// a text file and a PDF each show as a chip, a chip can be removed before sending, a file the app cannot take says so and adds
// no chip, the same file twice is one chip. What leaves with the message reaches the engine: for a model that sees pictures the
// picture itself; for one that does not the box offers no pictures (the menu says «File», a picture chosen, pasted or dropped is not
// attached and a line names the model) and none is sent; the text file's words and the PDF's text are in the request; what was
// removed is nowhere in it. A picture already in the box leaves it, with a line, when the conversation moves to a model that does not see
// pictures.
// The conversation shows the chips again after the page is loaded anew. Fake engine, window driven over CDP.
// `off-screen bun test --cwd integration tests/attachments.test.ts`.

import { afterAll, beforeAll, describe, expect, setDefaultTimeout, test } from "bun:test";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { windowPage, type Page } from "./cdp";
import { answer } from "./dialog";
import { photo, start, waitUntil, type Environment } from "./environment";

setDefaultTimeout(120_000);

const PNG = Buffer.from("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==", "base64");
const NOTE = "Remember the milk and the eggs.\n";

/** A PDF with one page and this content stream, offsets and all. */
function pdf(content: string) {
  const objects = [
    "<</Type/Catalog/Pages 2 0 R>>",
    "<</Type/Pages/Kids[3 0 R]/Count 1>>",
    "<</Type/Page/Parent 2 0 R/MediaBox[0 0 300 200]/Contents 4 0 R/Resources<</Font<</F1 5 0 R>>>>>>",
    `<</Length ${content.length}>>\nstream\n${content}\nendstream`,
    "<</Type/Font/Subtype/Type1/BaseFont/Helvetica>>",
  ];
  let out = "%PDF-1.4\n";
  const at = objects.map((o, i) => {
    const offset = out.length;
    out += `${i + 1} 0 obj\n${o}\nendobj\n`;
    return offset;
  });
  const xref = out.length;
  out += `xref\n0 ${objects.length + 1}\n0000000000 65535 f \n${at.map((o) => `${String(o).padStart(10, "0")} 00000 n \n`).join("")}`;
  out += `trailer\n<</Size ${objects.length + 1}/Root 1 0 R>>\nstartxref\n${xref}\n%%EOF\n`;
  return out;
}

const root = fs.mkdtempSync(path.join(os.tmpdir(), "mango-attach-"));
const things = path.join(root, "things");
fs.mkdirSync(things);
const file = (name: string) => path.join(things, name);
fs.writeFileSync(file("dot.png"), PNG);
fs.writeFileSync(file("note.txt"), NOTE);
fs.writeFileSync(file("figures.pdf"), pdf("BT /F1 18 Tf 20 100 Td (Quarterly figures are up nine percent) Tj ET"));
// a binary with zeros in it: neither a picture, nor a document, nor text
fs.writeFileSync(file("blob.bin"), Buffer.from(Array.from({ length: 600 }, (_, i) => (i % 7 === 0 ? 0 : (i * 37) % 256))));
// a PDF of a scan (a page and no text) and one that is not a PDF inside: the user attaches both as they are
fs.writeFileSync(file("scan.pdf"), pdf("0 0 10 10 re f"));
fs.writeFileSync(file("broken.pdf"), "%PDF-1.4\nthis is not a document at all\n");

afterAll(() => fs.rmSync(root, { recursive: true, force: true }));

for (const sees of [true, false]) {
  describe(sees ? "a model that sees pictures" : "a model that reads only text", () => {
    let env: Environment;
    let p: Page;
    let site: string;

    const exists = (selector: string) => p.evaluate(`!!document.querySelector(${JSON.stringify(selector)})`) as Promise<boolean>;
    const body = () => p.evaluate("document.body.innerText") as Promise<string>;
    const centre = (find: string) =>
      p.evaluate(`(() => { const el = ${find}; if (!el) return null; el.scrollIntoView({ block: "center" }); const q = el.getBoundingClientRect(); return { x: q.x + q.width / 2, y: q.y + q.height / 2 }; })()`) as Promise<{ x: number; y: number } | null>;
    async function click(find: string, what: string) {
      const at = await centre(find);
      if (!at) throw new Error(`not on the page: ${what}`);
      for (const type of ["mouseMoved", "mousePressed", "mouseReleased"]) await p.send("Input.dispatchMouseEvent", { type, x: at.x, y: at.y, button: "left", clickCount: 1 });
    }
    const q = (selector: string) => `document.querySelector(${JSON.stringify(selector)})`;
    /** The attach item of the «+» menu, and the line a picture left out gets. */
    const attachItem = sees ? "Immagini e file" : "File";
    const refusal = "non vede le immagini";

    /** What the box shows as attached: the file names of its chips, in order. */
    const chips = () =>
      p.evaluate(`[...document.querySelectorAll('[data-component="prompt-input-v2-attachments"] [data-slot="prompt-attachments-scroll"] > div')].map((c) => c.querySelector("img")?.alt ?? c.querySelector('[data-slot="attachment-card-v2-title"]')?.textContent ?? "?")`) as Promise<string[]>;

    /** The title of the picker the last `attach` opened. */
    let pickerTitle = "";
    /** «+» then «Immagini e file», as a person does; the Windows picker the app opens is answered with `paths`, as a person would type them. */
    async function attach(...paths: string[]) {
      await click(q('[data-action="prompt-attach"]'), "the + button");
      await waitUntil(() => exists('[role="menuitem"]'), "the menu of the + button");
      await click(`[...document.querySelectorAll('[role="menuitem"]')].find((e) => e.textContent.trim() === ${JSON.stringify(attachItem)})`, attachItem);
      const pid = JSON.parse(fs.readFileSync(path.join(env.data, "service.json"), "utf8")).pid as number;
      const picked = await answer(pid, "-Path", paths.map((one) => `"${one}"`).join(" "));
      expect(picked.code, picked.output).toBe(0);
      pickerTitle = /^picker: (.*)$/m.exec(picked.output)?.[1]?.trim() ?? "";
    }

    /** A drop of real files on the box, as the pointer does it. */
    async function drop(...paths: string[]) {
      const at = (await centre(q('[data-component="prompt-input-v2"]')))!;
      const data = { items: [], files: paths, dragOperationsMask: 1 };
      await p.send("Input.dispatchDragEvent", { type: "dragEnter", x: at.x, y: at.y, data });
      await p.send("Input.dispatchDragEvent", { type: "dragOver", x: at.x, y: at.y, data });
      await p.send("Input.dispatchDragEvent", { type: "drop", x: at.x, y: at.y, data });
    }

    async function write(words: string) {
      await click(q('[data-component="prompt-input"]'), "the box");
      await p.send("Input.insertText", { text: words });
    }
    const send = () => click(q('[data-action="prompt-submit"]'), "the send button");
    const sendOn = () => p.evaluate(`${q('[data-action="prompt-submit"]')}?.disabled === false`) as Promise<boolean>;

    const requests = () =>
      (fs.existsSync(env.engineLog) ? fs.readFileSync(env.engineLog, "utf8").split("\n").filter(Boolean).map((l) => JSON.parse(l)) : []).filter((r: { route: string }) => r.route.startsWith("/v1/chat/completions"));
    /** The request in which the user's message with `words` reached the engine. */
    const requestWith = async (words: string) => {
      await waitUntil(() => requests().some((r: { body: unknown }) => JSON.stringify(r.body).includes(words)), `the message «${words}» at the engine`);
      return requests().find((r: { body: unknown }) => JSON.stringify(r.body).includes(words)) as { body: { messages: { role: string; content: unknown }[] } };
    };
    const lastUser = (r: { body: { messages: { role: string; content: unknown }[] } }) => r.body.messages.filter((m) => m.role === "user").at(-1)!;

    /** «Nuova conversazione», and the box of the new one: the page has changed (a box of the old page would be replaced under the hands). */
    async function freshBox() {
      const before = (await p.evaluate("location.href")) as string;
      await click(q('[aria-label="Nuova conversazione"]'), "Nuova conversazione");
      await waitUntil(async () => (await p.evaluate("location.href")) !== before && ((await p.evaluate("location.pathname")) as string).endsWith("/new-session") && (await exists('[data-component="prompt-input"]')), "the box of a new conversation");
      await Bun.sleep(500);
    }
    async function newConversation() {
      await waitUntil(async () => (await body()).includes("my-site"), "the project open", 60_000);
      await freshBox();
    }
    /** The toast the page shows, by its words. */
    const toast = (words: string) => waitUntil(async () => (await body()).includes(words), `the notice «${words}»`, 10_000);
    /** A notice still on the page from an earlier test would answer for the next one: it is waited out first. */
    const noToast = (words: string) => waitUntil(async () => !(await body()).includes(words), `the notice «${words}» gone`, 30_000);

    beforeAll(async () => {
      site = path.join(root, `my-site-${sees ? "eyes" : "text"}`);
      fs.mkdirSync(site, { recursive: true });
      fs.writeFileSync(path.join(site, "a.txt"), "x");
      env = await start([{ text: "Got your files." }], { window: true, vision: sees, otherModels: sees ? ["plain"] : [], args: [`${site}\\.`] });
      p = await windowPage(env.cdp!, env.agent, 120_000);
      await newConversation();
    }, 240_000);

    afterAll(() => {
      p?.close();
      env?.close();
    });

    test(`«${attachItem}» opens the picker and the chosen files show as chips; a picture shows as itself, the others as cards with their kind; a model that does not see pictures takes none and says so`, async () => {
      await attach(file("dot.png"), file("note.txt"), file("figures.pdf"));
      expect(pickerTitle, "the picker says what it picks").toBe(sees ? "Scegli immagini e file" : "Scegli i file");
      if (sees) {
        await waitUntil(async () => (await chips()).length === 3, "three chips");
        expect(await chips()).toEqual(["dot.png", "note.txt", "figures.pdf"]);
      } else {
        await waitUntil(async () => (await chips()).length === 2, "two chips, without the picture");
        expect(await chips()).toEqual(["note.txt", "figures.pdf"]);
        await toast(refusal);
      }
      await photo(p, sees ? "02-attachments-chips-model-sees-pictures" : "03-attachments-chips-model-text-only-no-pictures");
      const cards = await p.evaluate(`[...document.querySelectorAll('[data-component="attachment-card-v2"]')].map((c) => c.textContent)`);
      expect(cards).toEqual(["note.txtTXT", "figures.pdfPDF"]);
      // the picture is drawn: its blob loaded
      if (sees) expect(await p.evaluate(`(() => { const i = document.querySelector('[data-slot="prompt-attachments"] img'); return i.complete && i.naturalWidth > 0; })()`)).toBe(true);
      // with only attachments in the box, there is something to send
      expect(await sendOn()).toBe(true);
      // nothing is said under the chips: a model that does not see pictures was never given one
      expect(await exists('[data-slot="prompt-attachments-note"]')).toBe(false);
    });

    test("a chip is removed with its own button, before sending; the others stay", async () => {
      // the button shows when the pointer is on the chip
      const chip = `[...document.querySelectorAll('[data-slot="prompt-attachments-scroll"] > div')].find((c) => c.textContent.includes("figures.pdf"))`;
      const at = (await centre(chip))!;
      await p.send("Input.dispatchMouseEvent", { type: "mouseMoved", x: at.x, y: at.y });
      await click(`${chip}.querySelector('button[aria-label="Rimuovi allegato"]')`, "the remove button of the PDF");
      await waitUntil(async () => (await chips()).length === (sees ? 2 : 1), "the chips after the PDF is removed");
      expect(await chips()).toEqual(sees ? ["dot.png", "note.txt"] : ["note.txt"]);
      // the same file comes back when attached again
      await attach(file("figures.pdf"));
      await waitUntil(async () => (await chips()).length === (sees ? 3 : 2), "the PDF attached again");
      await click(`[...document.querySelectorAll('[data-slot="prompt-attachments-scroll"] > div')].find((c) => c.textContent.includes("figures.pdf")).querySelector('button[aria-label="Rimuovi allegato"]')`, "the remove button of the PDF");
      await waitUntil(async () => (await chips()).length === (sees ? 2 : 1), "the PDF removed again");
    });

    test("what is sent reaches the engine, what was removed does not, and the box is empty afterwards", async () => {
      await write("Please look at the files DOTNOTE");
      await send();
      const request = await requestWith("DOTNOTE");
      const text = JSON.stringify(request.body);
      // the removed PDF is nowhere
      expect(text).not.toContain("figures.pdf");
      expect(text).not.toContain("Quarterly figures");
      // the text file's words are in the message
      expect(text).toContain("Remember the milk and the eggs.");
      const parts = lastUser(request).content as { type: string; text?: string; image_url?: { url: string } }[];
      const images = parts.filter((part) => part.type === "image_url");
      if (sees) {
        expect(images.map((i) => i.image_url!.url)).toEqual([`data:image/png;base64,${PNG.toString("base64")}`]);
      } else {
        expect(images).toEqual([]);
        // the picture was never attached: the model hears nothing of it
        expect(text).not.toContain("dot.png");
      }
      if (sees) {
        // the copy in the project is the file, byte for byte
        await waitUntil(() => fs.existsSync(path.join(site, "Attachments", "dot.png")), "the copy of the picture in the project");
        expect(fs.readFileSync(path.join(site, "Attachments", "dot.png")).equals(PNG)).toBe(true);
      } else {
        expect(fs.existsSync(path.join(site, "Attachments", "dot.png"))).toBe(false);
      }
      // the box is clean and the conversation shows what was sent
      expect(await chips()).toEqual([]);
      await waitUntil(async () => (await body()).includes("Got your files."), "the answer");
      expect(await body()).toContain("note.txt");
    });

    test("the conversation, loaded again, shows the files that were sent with the message", async () => {
      const url = (await p.evaluate("location.href")) as string;
      await p.send("Page.navigate", { url });
      await waitUntil(async () => (await body()).includes("Please look at the files DOTNOTE"), "the conversation");
      await waitUntil(async () => (await body()).includes("note.txt"), "the text file among the files of the message");
      expect(await p.evaluate(`[...document.querySelectorAll('img')].some((i) => i.alt === "dot.png")`)).toBe(sees);
      expect(await body()).not.toContain("figures.pdf");
    });

    test("a PDF is read: its text reaches the engine", async () => {
      await freshBox();
      await attach(file("figures.pdf"));
      await waitUntil(async () => (await chips()).length === 1, "the chip of the PDF");
      await write("Sum up the PDF PDFASK");
      await send();
      const request = await requestWith("PDFASK");
      const text = JSON.stringify(lastUser(request).content);
      expect(text, "the text of the PDF, in the message that carries it").toContain("Quarterly figures are up nine");
      expect(text).not.toContain("could not read");
    });

    test("a PDF with no text (a scan) and a PDF that cannot be opened each reach the model with a sentence that says what is wrong, not the reader's internals", async () => {
      await freshBox();
      await attach(file("scan.pdf"), file("broken.pdf"));
      await waitUntil(async () => (await chips()).length === 2, "two chips");
      await write("Read both PDFASK2");
      await send();
      const request = await requestWith("PDFASK2");
      const told = (lastUser(request).content as { text?: string }[]).map((part) => part.text ?? "").filter((t) => t.includes("scan.pdf") || t.includes("broken.pdf"));
      await photo(p, "04-scanned-pdf-sent-conversation");
      expect(told.join("\n")).toContain("no selectable text");
      for (const sentence of told) expect(sentence, "no internal error text of the reader").not.toContain("Effect.tryPromise");
      expect(told.find((t) => t.includes("«broken.pdf» (saved in")), "a sentence for the PDF that cannot be opened").toBeTruthy();
    });

    test("files dropped on the box become chips, a picture and a text file alike; a model that does not see pictures takes the text file only", async () => {
      await freshBox();
      if (!sees) await noToast(refusal);
      await drop(file("dot.png"), file("note.txt"));
      await waitUntil(async () => (await chips()).length === (sees ? 2 : 1), "the chips from the drop");
      expect(await chips()).toEqual(sees ? ["dot.png", "note.txt"] : ["note.txt"]);
      if (!sees) await toast(refusal);
      await write("A dropped message DROPASK");
      await send();
      const request = await requestWith("DROPASK");
      expect(JSON.stringify(request.body)).toContain("Remember the milk and the eggs.");
      expect(await chips()).toEqual([]);
    });

    test("a file that is neither a picture, a document nor text says so and adds no chip", async () => {
      await freshBox();
      await attach(file("blob.bin"));
      await toast("Allegato non supportato");
      expect(await body()).toContain(
        sees
          ? "Qui è possibile allegare solo immagini, PDF, Word, Excel, PowerPoint o file di testo."
          : "Qui è possibile allegare solo PDF, Word, Excel, PowerPoint o file di testo.",
      );
      expect(await chips()).toEqual([]);
      expect(await sendOn()).toBe(false);
    });

    test("the same file attached twice is one chip, and the notice says it was there", async () => {
      await attach(file("note.txt"));
      await waitUntil(async () => (await chips()).length === 1, "the chip");
      await attach(file("note.txt"));
      await toast("Questo file è già stato caricato");
      expect(await chips()).toEqual(["note.txt"]);
    });

    if (sees)
      test("a picture in the box, then a model that cannot see pictures: the picture leaves the box and a line says so; the text file stays", async () => {
        await freshBox();
        await attach(file("dot.png"), file("note.txt"));
        await waitUntil(async () => (await chips()).length === 2, "two chips");
        await click(q('[data-action="prompt-model"]'), "the model button");
        await waitUntil(() => exists('[role="menu"] [data-option-key="mango:plain"]'), "the model without vision in the menu");
        await click(q('[role="menu"] [data-option-key="mango:plain"]'), "Model plain");
        await waitUntil(async () => (await chips()).length === 1, "the picture taken out");
        expect(await chips()).toEqual(["note.txt"]);
        await toast("Model plain non vede le immagini: le ho tolte dal messaggio.");
      });
  });
}
