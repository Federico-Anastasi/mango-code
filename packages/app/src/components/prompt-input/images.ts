import { createEffect, untrack } from "solid-js"
import type { Prompt } from "@/context/prompt"

/** A model is held back only when its capabilities say it reads no images: one that says nothing is not. */
export const modelSeesImages = (model: { capabilities?: { input?: { image?: boolean } } } | undefined) =>
  model?.capabilities?.input?.image !== false

/** Images already in the box when the model changes to one that cannot see them: taken out, and the user told. */
export function dropImagesForBlindModel(input: {
  sees: () => boolean
  prompt: () => Prompt
  cursor: () => number | undefined
  set: (prompt: Prompt, cursor?: number) => void
  say: () => void
}) {
  createEffect(() => {
    if (input.sees()) return
    const prompt = input.prompt()
    const isImage = (part: Prompt[number]) => part.type === "image" && part.mime.startsWith("image/")
    if (!prompt.some(isImage)) return
    input.set(
      prompt.filter((part) => !isImage(part)),
      untrack(input.cursor),
    )
    input.say()
  })
}
