// mango-code: Settings › Computer, «Speed»: what measuring the computer asks (which models), what it is doing (the tries as they
// finish, «Cancel»), what it found (tokens read and written each second by model and by place), and the advice the numbers
// give. It exists only in the app's window: the measure goes through the bridge, and its state arrives as an event.
import { Tag } from "@opencode-ai/ui/v2/badge-v2"
import { ButtonV2 } from "@opencode-ai/ui/v2/button-v2"
import { ProgressBarV2 } from "@opencode-ai/ui/v2/progress-bar-v2"
import { type Component, createEffect, createMemo, createSignal, For, on, Show } from "solid-js"
import { useLanguage } from "@/context/language"
import { formatRate, formatTokens } from "@/utils/engine-speed"
import { mangoDesktopError } from "@/utils/mango-desktop"
import { parsePlan, type Plan, type Row, computerBridge } from "@/utils/mango-measure"
import type { Advice, Computer } from "@/utils/mango-state"
import { SettingsListV2 } from "../settings-v2/parts/list"
import { SettingsRowV2 } from "../settings-v2/parts/row"
import { createCommands } from "./control"
import { adviceLine, elsewhereLines, minutes, modelLines, pickLine, placeText, startAgain, startedOn, type ModelLine } from "./measure-lines"
import { createMeasure } from "./measure-state"
import { Sharing } from "./measure-send"

const bridge = computerBridge

/** «Speed» and the sections that follow from it: the speeds card by card, the advice and the sharing. */
export const SettingsMeasure: Component<{ computer: Computer; present: string; refresh: () => Promise<unknown> }> = (props) => {
  const language = useLanguage()
  const commands = createCommands(props.refresh)
  const measure = createMeasure({ present: () => props.present, refresh: props.refresh })
  const rows = () => measure.state()?.rows ?? []
  const lines = createMemo(() => modelLines(measure.candidates() ?? [], measure.plan(), rows()))
  const labels = createMemo(() => new Map(lines().map((line) => [line.key, line.label])))
  // what a person would read of the block is there together: a table with no models yet would say there are none
  const read = () => measure.state() && measure.candidates()
  const view = () => (measure.state()?.status ?? "idle") !== "idle" ? "busy" : rows().length ? "done" : "never"
  const failed = (row: string) => (
    <Show when={commands.error(row)}>{(message) => <span class="settings-page-error block">{message()}</span>}</Show>
  )

  // `unchecked`: the models left out; every model starts chosen, and a new one on the computer too
  const [unchecked, setUnchecked] = createSignal<string[]>([])
  const chosen = () => (measure.candidates() ?? []).map((model) => model.key).filter((key) => !unchecked().includes(key))
  const everything = () => chosen().length === (measure.candidates() ?? []).length
  const [partial, setPartial] = createSignal<{ plan?: Plan; failed?: string }>({})
  let asked = 0
  // the plan of the models chosen: the plan of all of them is read already, any other choice is asked
  const shown = () => (everything() ? measure.plan() : partial().plan)
  const planChosen = async () => {
    const keys = chosen()
    const turn = ++asked
    setPartial({})
    if (!keys.length || everything()) return
    const next = await bridge()
      ?.measurePlan(keys)
      .then(
        (answer) => ({ plan: parsePlan(answer) }),
        (cause) => ({ failed: mangoDesktopError(cause).message }),
      )
    if (turn === asked) setPartial(next ?? {})
  }
  // the models on the computer and their plans change under a choice already made
  createEffect(on(measure.plan, () => void planChosen(), { defer: true }))
  const toggle = (key: string, on: boolean) => {
    setUnchecked((now) => (on ? now.filter((other) => other !== key) : [...now, key]))
    void planChosen()
  }
  const only = () => (measure.candidates() ?? []).find((model) => model.default)
  const toggleOnly = () => {
    const keep = only()?.key
    setUnchecked(everything() ? (measure.candidates() ?? []).map((model) => model.key).filter((key) => key !== keep) : [])
    void planChosen()
  }

  const start = (keys: string[]) => void commands.run("measure", () => bridge()?.measure(keys))

  const ended = () => {
    const end = measure.state()?.end
    if (!end || view() === "busy") return
    if (end.state === "failed") return language.t("settings.measure.ended.failed", { reason: end.reason })
    if (end.state === "yielded") return language.t("settings.measure.ended.yielded")
    return end.state === "cancelled" ? language.t("settings.measure.ended.cancelled") : undefined
  }
  const endedNote = () => (
    <Show when={ended()}>{(note) => <span class="block" role="status" data-slot="settings-measure-ended">{note()}</span>}</Show>
  )

  const rate = (value: number) => language.t("settings.measure.rate", { rate: formatRate(value, language.locale()) })
  const where = (line: { place: Row["place"] | undefined; row: Row | undefined }) =>
    [line.place ? placeText(line.place, language) : "", line.row?.context ? language.t("settings.measure.context", { tokens: formatTokens(line.row.context, language.locale()) }) : ""]
      .filter(Boolean)
      .join(" · ")
  /** The cells of a line: the speeds when it has them, otherwise why it has none. */
  const cells = (line: { state: ModelLine["state"]; row: Row | undefined }) => {
    const outcome = line.row?.outcome
    if (outcome?.state === "measured" && line.state !== "stale")
      return (
        <>
          <td>{rate(outcome.read_1k.per_s)}</td>
          <td>{rate(outcome.write.per_s)}</td>
        </>
      )
    const note =
      line.state === "stale"
        ? language.t("settings.measure.stale")
        : outcome?.state === "failed"
          ? language.t("settings.measure.failed", { reason: outcome.reason })
          : outcome?.state === "skipped"
            ? language.t("settings.measure.skipped", { reason: outcome.reason })
            : language.t("settings.measure.notMeasured")
    return (
      <td class="settings-page-speeds-note" colspan="2">
        {note}
      </td>
    )
  }
  const head = () => (
    <thead>
      <tr>
        <th />
        <th>{language.t("settings.measure.reads")}</th>
        <th>{language.t("settings.measure.writes")}</th>
      </tr>
    </thead>
  )

  const Never = () => (
    <SettingsListV2>
      <SettingsRowV2
        title={language.t("settings.measure.never.title")}
        description={
          <>
            {language.t("settings.measure.never.description")}
            {endedNote()}
            {failed("measure")}
          </>
        }
      >
        <Show when={(measure.candidates() ?? []).length > 1 && only()}>
          <ButtonV2 variant="ghost" onClick={toggleOnly} data-action="settings-measure-only">
            {everything() ? language.t("settings.measure.only") : language.t("settings.measure.all")}
          </ButtonV2>
        </Show>
        <span class="settings-page-row-line" data-slot="settings-measure-total">
          {!(measure.candidates() ?? []).length
            ? language.t("settings.measure.noModels")
            : !chosen().length
              ? language.t("settings.measure.none")
              : partial().failed
                ? language.t("settings.measure.noEstimate", { reason: partial().failed! })
                : shown() === undefined
                  ? ""
                  : language.t("settings.measure.estimate", { minutes: minutes(shown()!.estimated_seconds) })}
        </span>
        <ButtonV2
          variant="primary"
          disabled={!chosen().length || commands.anyBusy()}
          onClick={() => start(chosen())}
          data-action="settings-measure-start"
        >
          {language.t("settings.measure.start")}
        </ButtonV2>
      </SettingsRowV2>
      <For each={measure.candidates()}>
        {(model) => {
          const line = () => pickLine(model, shown())
          return (
          <label class="settings-page-pick" data-model={model.key}>
            <input
              type="checkbox"
              checked={!unchecked().includes(model.key)}
              onChange={(event) => toggle(model.key, event.currentTarget.checked)}
              data-action="settings-measure-pick"
            />
            <span>
              {model.label}
              <small>{language.t(line().note)}</small>
            </span>
            <Show when={line().seconds}>
              {(seconds) => <em>{language.t("settings.measure.minutes", { minutes: minutes(seconds()) })}</em>}
            </Show>
          </label>
          )
        }}
      </For>
    </SettingsListV2>
  )

  const Busy = () => {
    const state = () => measure.state()!
    const restoring = () => state().status === "restoring"
    const name = (key: string) => labels().get(key) ?? key
    // the models whose tries are all over: the one in hand is not, whatever it has made already
    const modelsDone = () => new Set(state().results.map((row) => row.model).filter((model) => model !== state().model)).size
    const after = () => state().tries.slice(state().model ? state().done + 1 : state().done)
    return (
      <SettingsListV2>
        <SettingsRowV2
          title={
            restoring()
              ? language.t("settings.measure.restoring.title")
              : state().label
                ? language.t("settings.measure.busy.title", { name: state().label! })
                : language.t("settings.measure.busy.start")
          }
          description={
            <>
              {restoring()
                ? language.t("settings.measure.restoring.description")
                : [
                    language.plural("settings.measure.busy.models", new Set(state().tries.map((one) => one.model)).size, { done: modelsDone() }),
                    state().seconds_left === null ? "" : language.t("settings.measure.busy.left", { minutes: minutes(state().seconds_left!) }),
                  ]
                    .filter(Boolean)
                    .join(" · ")}
              <Show when={!restoring()}>
                <Show when={state().automatic}>
                  <span class="settings-page-row-line" data-slot="settings-measure-automatic">
                    {language.t("settings.measure.busy.automatic")}
                  </span>
                </Show>
                <span class="settings-page-row-line" data-slot="settings-measure-cancel-note">
                  {language.t("settings.measure.busy.cancel")}
                </span>
                <ProgressBarV2
                  class="settings-page-progress"
                  value={state().total ? (state().done / state().total) * 100 : 0}
                  label={language.t("settings.measure.title")}
                />
              </Show>
              {failed("cancel")}
            </>
          }
        >
          <Show when={!restoring()}>
            <ButtonV2
              variant="ghost"
              disabled={commands.busy("cancel")}
              onClick={() => void commands.run("cancel", () => bridge()?.measureCancel())}
              data-action="settings-measure-cancel"
            >
              {language.t("common.cancel")}
            </ButtonV2>
          </Show>
        </SettingsRowV2>
        <Show when={state().results.length || (!restoring() && (state().label || after().length))}>
          <table class="settings-page-speeds" data-slot="settings-measure-table">
            {head()}
            <tbody>
              <For each={state().results}>
                {(row) => (
                  <tr data-model={row.model}>
                    <td>
                      {name(row.model)}
                      <small>{where({ place: row.place, row })}</small>
                    </td>
                    {cells({ state: row.outcome.state, row })}
                  </tr>
                )}
              </For>
              <Show when={!restoring() && state().label}>
                <tr data-model={state().model ?? undefined} data-slot="settings-measure-now">
                  <td>
                    {state().label}
                    <small>{state().place ? placeText(state().place!, language) : ""}</small>
                  </td>
                  <td class="settings-page-speeds-note" colspan="2">
                    {state().step ? language.t(`settings.measure.step.${state().step!}`) : ""}
                  </td>
                </tr>
              </Show>
              <Show when={!restoring()}>
                <For each={after()}>
                  {(one) => (
                    <tr data-model={one.model} data-slot="settings-measure-after">
                      <td>
                        {one.label}
                        <small>{placeText(one.place, language)}</small>
                      </td>
                      <td class="settings-page-speeds-note" colspan="2">
                        {language.t("settings.measure.after")}
                      </td>
                    </tr>
                  )}
                </For>
              </Show>
            </tbody>
          </table>
        </Show>
      </SettingsListV2>
    )
  }

  const Done = () => {
    const day = () => startedOn(rows(), language.locale())
    const behind = () => lines().some((line) => line.state === "stale")
    return (
      <SettingsListV2>
        <Show
          when={lines().length}
          fallback={
            <SettingsRowV2 title={language.t("settings.measure.noModels")} description="">
              {null}
            </SettingsRowV2>
          }
        >
          <table class="settings-page-speeds" data-slot="settings-measure-table">
            {head()}
            <tbody>
              <For each={lines()}>
                {(line) => (
                  <tr data-model={line.key} data-state={line.state}>
                    <td>
                      {line.label}
                      <small>{where(line)}</small>
                    </td>
                    {cells(line)}
                  </tr>
                )}
              </For>
            </tbody>
          </table>
        </Show>
        <SettingsRowV2
          title=""
          description={
            <>
              {day() ? language.t(behind() ? "settings.measure.dateStale" : "settings.measure.date", { date: day()! }) : ""}
              {endedNote()}
              {failed("measure")}
            </>
          }
        >
          <ButtonV2
            variant="neutral"
            disabled={!lines().length || commands.anyBusy()}
            onClick={() => start(startAgain(lines()))}
            data-action="settings-measure-again"
          >
            {language.t("settings.measure.again")}
          </ButtonV2>
        </SettingsRowV2>
      </SettingsListV2>
    )
  }

  const each = () => elsewhereLines(rows(), only()?.key)
  const adviceRow = (advice: Advice) => {
    const line = () => adviceLine(advice, labels(), language)
    return (
      <SettingsRowV2
        title={line().title}
        description={
          <>
            {line().description}
            {failed(advice.id)}
          </>
        }
      >
        <Show
          when={!advice.applied}
          fallback={
            <>
              <Tag variant="ready">{language.t("settings.measure.advice.applied")}</Tag>
              <ButtonV2
                variant="ghost"
                disabled={commands.anyBusy()}
                onClick={() => void commands.run(advice.id, () => bridge()?.adviceRemove(advice.id))}
                data-action="settings-advice-undo"
                data-advice={advice.id}
              >
                {language.t("settings.measure.advice.undo")}
              </ButtonV2>
            </>
          }
        >
          <Show
            when={!advice.already}
            fallback={<Tag>{language.t("settings.measure.advice.already")}</Tag>}
          >
            <ButtonV2
              variant="neutral"
              disabled={commands.anyBusy()}
              onClick={() => void commands.run(advice.id, () => bridge()?.adviceApply(advice.id))}
              data-action="settings-advice-apply"
              data-advice={advice.id}
            >
              {language.t("settings.measure.advice.apply")}
            </ButtonV2>
          </Show>
        </Show>
      </SettingsRowV2>
    )
  }

  return (
    <Show when={bridge()}>
      <div class="settings-v2-section" data-component="settings-measure" data-state={read() ? view() : "reading"}>
        <h3 class="settings-v2-section-title">{language.t("settings.measure.title")}</h3>
        <Show
          when={read()}
          fallback={
            <p class={measure.failed() ? "settings-page-error" : "settings-page-note"} role={measure.failed() ? "alert" : undefined}>
              {measure.failed()
                ? `${language.t("settings.measure.unreadable")} ${measure.failed()}`
                : language.t("settings.measure.reading")}
            </p>
          }
        >
          <Show when={view() === "never"}>
            <Never />
          </Show>
          <Show when={view() === "busy"}>
            <Busy />
          </Show>
          <Show when={view() === "done"}>
            <Done />
          </Show>
        </Show>
      </div>
      <Show when={view() === "done" && each().length}>
        <div class="settings-v2-section" data-slot="settings-measure-each">
          <h3 class="settings-v2-section-title">{language.t("settings.measure.each", { name: only()?.label ?? "" })}</h3>
          <SettingsListV2>
            <table class="settings-page-speeds">
              {head()}
              <tbody>
                <For each={each()}>
                  {(row) => (
                    <tr>
                      <td>{placeText(row.place, language)}</td>
                      {cells({ state: row.stale ? "stale" : row.outcome.state, row })}
                    </tr>
                  )}
                </For>
              </tbody>
            </table>
          </SettingsListV2>
        </div>
      </Show>
      <Show when={view() === "done" && props.computer.measure.advice.length}>
        <div class="settings-v2-section" data-slot="settings-measure-advice">
          <h3 class="settings-v2-section-title">{language.t("settings.measure.advice.title")}</h3>
          <SettingsListV2>
            <For each={props.computer.measure.advice}>{adviceRow}</For>
          </SettingsListV2>
        </div>
      </Show>
      <Show when={measure.send()}>
        {(send) => <Sharing send={send()} onChange={measure.setSend} />}
      </Show>
    </Show>
  )
}
