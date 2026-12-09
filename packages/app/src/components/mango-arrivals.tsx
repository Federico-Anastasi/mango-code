// mango-code: a download that ends says so, whatever page the user is on: the model is on the computer, or the engine of
// the models that were waiting for it is updated, or the processor's engine of a model moved there has come. The reader (`context/mango.tsx`) tells what arrived.
import { createEffect } from "solid-js"
import { useLanguage } from "@/context/language"
import { useMango } from "@/context/mango"
import { showToast } from "@/utils/toast"

export function MangoArrivals() {
  const mango = useMango()
  const language = useLanguage()
  createEffect(() => {
    const arrived = mango.arrivals()
    if (!arrived.length) return
    mango.announced()
    arrived
      .filter((one) => !one.engine)
      .forEach((one) =>
        showToast({ variant: "success", title: language.t("settings.models.download.done", { model: one.label }) }),
      )
    arrived
      .filter((one) => one.engine === "processor")
      .forEach((one) =>
        showToast({ variant: "success", title: language.t("settings.models.download.processorDone", { model: one.label }) }),
      )
    if (arrived.some((one) => one.engine === "update"))
      showToast({ variant: "success", title: language.t("settings.models.download.engineDone") })
  })
  return null
}
