// mango-code: Settings › Computer, «Sharing»: the switch that sends the measures, off until the person has seen what would go.
// «What we send» opens the lines in short, field by field, and the words that tell what happens to them; turning the switch on goes through the
// same window, with its two answers.
import { useDialog } from "@opencode-ai/ui/context/dialog"
import { ButtonV2 } from "@opencode-ai/ui/v2/button-v2"
import { Dialog, DialogBody, DialogFooter, DialogHeader, DialogTitle } from "@opencode-ai/ui/v2/dialog-v2"
import { Switch } from "@opencode-ai/ui/v2/switch-v2"
import { type Component, createResource, createSignal, For, Show } from "solid-js"
import { useLanguage } from "@/context/language"
import { formatRate, formatTokens } from "@/utils/engine-speed"
import { quiet } from "@/utils/quiet-resource"
import { usePlatform } from "@/context/platform"
import { mangoDesktopError } from "@/utils/mango-desktop"
import { parsePreview, parseSend, type Send, computerBridge } from "@/utils/mango-measure"
import { text } from "@/utils/mango-state"
import { SettingsListV2 } from "../settings-v2/parts/list"
import { SettingsRowV2 } from "../settings-v2/parts/row"
import { createCommands } from "./control"

export const PRIVACY_URL = "https://ciaomango.com/mango-code/measures/privacy"

const bridge = computerBridge

type Field = "gpus" | "cpu" | "system" | "model" | "place" | "speed" | "day"
const FIELDS: Field[] = ["gpus", "cpu", "system", "model", "place", "speed", "day"]

const record = (value: unknown): Record<string, unknown> => (value && typeof value === "object" && !Array.isArray(value) ? (value as Record<string, unknown>) : {})
const list = (value: unknown): unknown[] => (Array.isArray(value) ? value : [])
const said = (...parts: unknown[]) => parts.filter((p) => typeof p === "string" || typeof p === "number").join(" · ")

/** One line that would go, as the person reads it: each field of the list with its value, never the raw object. */
function fieldsOf(line: unknown, language: ReturnType<typeof useLanguage>): Record<Field, string> {
  const l = record(line)
  const model = record(record(l.model).catalog ?? record(l.model).other ?? l.model)
  const place = record(l.place)
  const speed = record(l.speed)
  const number = (value: unknown) => (typeof value === "number" ? value : undefined)
  const rate = (value: unknown) => (number(value) === undefined ? undefined : language.t("settings.measure.rate", { rate: formatRate(number(value)!, language.locale()) }))
  const tokens = (value: unknown) => (number(value) === undefined ? undefined : formatTokens(number(value)!, language.locale()))
  // `place.gpus` are positions in `gpus`
  const cards = list(place.gpus).flatMap((at) => (number(at) === undefined ? [] : [text(record(list(l.gpus)[number(at)!]).name) ?? String(at)]))
  const where = cards.length ? cards.join(" + ") : number(place.threads) === undefined ? undefined : language.plural("settings.measure.place.cpu", number(place.threads)!)
  const reads = list(speed.read).flatMap((r) => {
    const [count, value] = [tokens(record(r).tokens), rate(record(r).tok_s)]
    return count && value ? [language.t("settings.measure.send.read", { tokens: count, rate: value })] : []
  })
  const writes = rate(record(speed.write).tok_s)
  return {
    gpus: list(l.gpus).map((g) => said(record(g).name, typeof record(g).memory_mib === "number" ? `${Math.round(Number(record(g).memory_mib) / 1024)} GB` : undefined)).join(", ") || "—",
    cpu: said(record(l.cpu).name, typeof record(l.ram).gib === "number" ? `${record(l.ram).gib} GB` : undefined) || "—",
    system: said(record(l.system).name, record(l.system).build) || "—",
    model: said(model.key ?? model.architecture, model.quant) || "—",
    place: said(where, tokens(l.context) && language.t("settings.measure.context", { tokens: tokens(l.context)! })) || "—",
    speed: said(...reads, writes && language.t("settings.measure.send.write", { rate: writes })) || "—",
    day: typeof l.date === "string" ? l.date : "—",
  }
}

/**
 * What would go, and what happens to it. With `onAccept` the window asks (turn the sending on, or not); without it only shows.
 * A refusal of `onAccept` is said in the window, which stays.
 */
function SendDialog(props: { onAccept?: () => Promise<unknown> }) {
  const dialog = useDialog()
  const language = useLanguage()
  const platform = usePlatform()
  const [busy, setBusy] = createSignal(false)
  const [refused, setRefused] = createSignal<string>()
  const [linesRead] = createResource(async () => parsePreview(await bridge()?.measureSendPreview()), { initialValue: undefined })
  const lines = quiet(linesRead)

  const accept = async () => {
    setBusy(true)
    setRefused(undefined)
    try {
      await props.onAccept?.()
      dialog.close()
    } catch (cause) {
      setRefused(mangoDesktopError(cause).message)
      setBusy(false)
    }
  }

  return (
    <Dialog fit>
      <DialogHeader>
        <DialogTitle>{language.t(props.onAccept ? "settings.measure.send.ask" : "settings.measure.send.what")}</DialogTitle>
      </DialogHeader>
      <DialogBody class="flex w-full flex-col gap-3 px-4 pt-4 pb-1">
        <p class="settings-page-send-text" data-slot="settings-measure-send-text">
          {language.t("settings.measure.send.text")}
        </p>
        <Show
          when={!lines.error}
          fallback={
            <p class="settings-page-error" role="alert">
              {language.t("settings.measure.send.failed", { reason: mangoDesktopError(lines.error).message })}
            </p>
          }
        >
          <Show when={!lines.loading} fallback={<p class="settings-page-note">{language.t("settings.measure.send.loading")}</p>}>
            <Show when={lines()?.length} fallback={<p class="settings-page-note">{language.t("settings.measure.send.empty")}</p>}>
              <p class="settings-page-send-text">{language.t("settings.measure.send.lines")}</p>
              <div class="settings-page-send-lines" data-slot="settings-measure-send-lines" tabindex="0">
                <For each={lines()}>
                  {(line) => {
                    const fields = fieldsOf(line, language)
                    return (
                      <table class="settings-page-send-line" data-slot="settings-measure-send-line">
                        <tbody>
                          <For each={FIELDS}>
                            {(field) => (
                              <tr>
                                <th scope="row">{language.t(`settings.measure.send.field.${field}`)}</th>
                                <td>{fields[field]}</td>
                              </tr>
                            )}
                          </For>
                        </tbody>
                      </table>
                    )
                  }}
                </For>
              </div>
            </Show>
          </Show>
        </Show>
        <p class="settings-page-send-text" data-slot="settings-measure-send-public">
          <strong>{language.t("settings.measure.send.public")}</strong>
        </p>
        <p class="settings-page-send-text" data-slot="settings-measure-send-how">
          {language.t("settings.measure.send.how")}
        </p>
        <button class="settings-page-link self-start text-[13px]" onClick={() => platform.openExternal(PRIVACY_URL)} data-action="settings-measure-privacy">
          {language.t("settings.measure.send.privacy")}
        </button>
        <Show when={refused()}>
          {(message) => (
            <p class="settings-page-error" role="alert">
              {message()}
            </p>
          )}
        </Show>
      </DialogBody>
      <DialogFooter>
        <ButtonV2 type="button" variant="ghost" disabled={busy()} onClick={() => dialog.close()} data-action="settings-measure-send-decline">
          {language.t(props.onAccept ? "settings.measure.send.decline" : "common.close")}
        </ButtonV2>
        <Show when={props.onAccept}>
          <ButtonV2
            type="button"
            variant="primary"
            disabled={busy() || lines.loading || !!lines.error}
            onClick={() => void accept()}
            data-action="settings-measure-send-accept"
          >
            {language.t("settings.measure.send.accept")}
          </ButtonV2>
        </Show>
      </DialogFooter>
    </Dialog>
  )
}

/** The row that sends the measures, and the window that shows what goes. `onChange`: the state after a change the person made. */
export const Sharing: Component<{ send: Send; onChange: (send: Send) => void }> = (props) => {
  const dialog = useDialog()
  const language = useLanguage()
  const commands = createCommands()
  // the answer is the new state; if it is not understood, the event that tells every change brings it
  const set = async (on: boolean) => {
    const next = parseSend(await bridge()?.measureSendSet(on))
    if (next) props.onChange(next)
  }
  const turnOn = () => dialog.show(() => <SendDialog onAccept={() => set(true)} />)
  const day = () => {
    const at = props.send.last ? Date.parse(props.send.last) : Number.NaN
    return Number.isFinite(at) ? new Intl.DateTimeFormat(language.locale(), { dateStyle: "long" }).format(at) : undefined
  }
  const status = () => {
    const date = day()
    return date
      ? language.t("settings.measure.send.statusLast", { sent: props.send.sent, pending: props.send.pending, date })
      : language.t("settings.measure.send.status", { sent: props.send.sent, pending: props.send.pending })
  }

  return (
    <div class="settings-v2-section" data-slot="settings-measure-send">
      <h3 class="settings-v2-section-title">{language.t("settings.measure.send.title")}</h3>
      <SettingsListV2>
        <SettingsRowV2
          title={language.t("settings.measure.send.row")}
          description={
            <>
              {language.t("settings.measure.send.description")}{" "}
              <button class="settings-page-link" onClick={() => dialog.show(() => <SendDialog />)} data-action="settings-measure-send-what">
                {language.t("settings.measure.send.what")}
              </button>
              <Show when={props.send.on}>
                <span class="settings-page-row-line" data-slot="settings-measure-send-status">
                  {status()}
                </span>
              </Show>
              <Show when={commands.error("send")}>{(message) => <span class="settings-page-error block">{message()}</span>}</Show>
            </>
          }
        >
          <Switch
            checked={props.send.on}
            disabled={commands.busy("send")}
            onChange={(checked) => (checked ? turnOn() : void commands.run("send", () => set(false)))}
            aria-label={language.t("settings.measure.send.row")}
            data-action="settings-measure-send"
          />
        </SettingsRowV2>
      </SettingsListV2>
    </div>
  )
}
