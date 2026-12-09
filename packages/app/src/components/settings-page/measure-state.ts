// mango-code: what Settings › Computer knows of the measure: the state it is in (read once, then followed through the
// window's event, never asked again, and which carries the rows kept in the file), the models that can be measured and where each
// runs today. Without the app's bridge there is none of it.
import { createEffect, createSignal, on, onCleanup } from "solid-js"
import { mangoDesktopError } from "@/utils/mango-desktop"
import {
  newerState,
  parseCandidates,
  parseMeasureState,
  parsePlan,
  parseSend,
  type Candidate,
  type MeasureState,
  type Plan,
  type Send, computerBridge } from "@/utils/mango-measure"

const bridge = computerBridge

/**
 * `present`: a key that changes when the models on the computer change (what can be measured then changes too);
 * `refresh`: reads the computer again, which carries the advice, when a measure ends.
 */
export function createMeasure(options: { present: () => string; refresh: () => Promise<unknown> }) {
  const [state, setState] = createSignal<MeasureState>()
  const [candidates, setCandidates] = createSignal<Candidate[]>()
  const [plan, setPlan] = createSignal<Plan>()
  const [send, setSend] = createSignal<Send>()
  const [modelsFailed, setModelsFailed] = createSignal<string>()
  const [stateFailed, setStateFailed] = createSignal<string>()
  let reads = 0

  /** The models that can be measured and what measuring all of them would try; a failure is said, not hidden. */
  async function readModels() {
    const asked = ++reads
    try {
      const found = parseCandidates(await bridge()?.measureModels())
      const next = found.length ? parsePlan(await bridge()?.measurePlan(found.map((model) => model.key))) : undefined
      if (asked !== reads) return
      setCandidates(found)
      setPlan(next)
      setModelsFailed(undefined)
    } catch (cause) {
      if (asked === reads) setModelsFailed(mangoDesktopError(cause).message)
    }
  }

  /** The measure is over: the models and the advice are read again (the rows are in the state). */
  const readAll = () => Promise.all([readModels(), options.refresh()])

  function take(next: MeasureState | undefined) {
    const before = state()
    if (!next || !newerState(before, next)) return
    setState(next)
    if (before && before.status !== "idle" && next.status === "idle") void readAll()
  }

  const onMeasure = (event: Event) => take(parseMeasureState((event as CustomEvent).detail))
  const onSend = (event: Event) => {
    const next = parseSend((event as CustomEvent).detail)
    if (!next) return
    sendHeard += 1
    setSend(next)
  }

  let sendHeard = 0
  async function start() {
    window.addEventListener("mango-measure", onMeasure)
    window.addEventListener("mango-measure-send", onSend)
    try {
      const first = parseMeasureState(await bridge()?.measureState())
      if (!first) throw new Error("measureState: unexpected answer")
      take(first)
    } catch (cause) {
      setStateFailed(mangoDesktopError(cause).message)
    }
    await readModels()
    const heard = sendHeard
    try {
      const first = parseSend(await bridge()?.measureSendState())
      // an event that came while the state was read is newer than it
      if (sendHeard === heard) setSend(first)
    } catch {
      // an app without the sending: the section is not shown, unless an event said otherwise
      if (sendHeard === heard) setSend(undefined)
    }
  }
  if (bridge()) void start()
  onCleanup(() => {
    window.removeEventListener("mango-measure", onMeasure)
    window.removeEventListener("mango-measure-send", onSend)
  })
  createEffect(on(options.present, () => bridge() && void readModels(), { defer: true }))

  /** Why what was asked of the app is not read, when it is not. */
  const failed = () => stateFailed() ?? modelsFailed()
  return { state, candidates, plan, send, setSend, failed }
}
