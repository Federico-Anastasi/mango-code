// Opening a conversation in the app's window the way a person arrives at it.

import type { Page } from "./cdp";
import { b64, waitUntil, type Environment } from "./environment";

/**
 * Takes the window to the conversation `id` and waits until the page shows it with the model in use (its label): the page
 * has then loaded what it shows and is listening to what the agent tells it.
 */
export async function openConversation(p: Page, env: Pick<Environment, "agent" | "project">, id: string, model = "Fake model") {
  await p.send("Page.navigate", { url: `${env.agent}/${b64(env.project)}/session/${id}` });
  await waitUntil(
    () => p.evaluate(`!!document.querySelector('[contenteditable="true"]') && document.querySelector('[data-action="titlebar-model"]')?.innerText.includes(${JSON.stringify(model)}) === true`),
    `the conversation open on «${model}»`,
  );
}
