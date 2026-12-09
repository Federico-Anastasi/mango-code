// mango-code: the model in the top bar, from every screen: its name and what it is doing (loading with its seconds, a
// download, the engine the app came with), and its menu. At the first start, before any model, the language of the
// interface is there instead. Choosing a model uses it now: the load in progress stops (`POST /mango/model/use`). The
// menu is the one under the composer (`ModelSelectorPopoverV2`): the same list, search and marks, then the downloads on
// their way («Arriving: …», each leading to its row in Models), and «Manage models…», which opens the settings on Models.
import { For, Show } from "solid-js"
import { ButtonV2 } from "@opencode-ai/ui/v2/button-v2"
import { Icon } from "@opencode-ai/ui/v2/icon"
import { MenuV2 } from "@opencode-ai/ui/v2/menu-v2"
import { useLanguage } from "@/context/language"
import { failureText, useMango } from "@/context/mango"
import { useModels } from "@/context/models"
import { isServerProvider, MANGO_PROVIDER, offeredProvider } from "@/utils/model-info"
import { mangoDesktopError } from "@/utils/mango-desktop"
import { showToast } from "@/utils/toast"
import { comingDownload, failedModelEngine, homeView, type Download, type MangoState } from "@/utils/mango-state"
import { ModelSelectorPopoverV2 } from "./dialog-select-model"
import { LanguagePicker } from "./mango-home"
import { downloadPercent, secondsText } from "./mango-text"
import { arrivingRows } from "./settings-page/lines"

type Translate = ReturnType<typeof useLanguage>["t"]

/**
 * What the bar says: the model and, while it is not simply ready, what it is doing (`status`). They are drawn apart so
 * that in a narrow window the name gives way and the state (a percentage, the seconds) stays seen.
 */
export function barParts(state: MangoState, t: Translate): { name: string; status?: string } {
  // the model of new conversations is a server's: the bar names it, as the Home and the menu under the chat do, also
  // while a local model stays loaded for the conversations that use it
  if (state.server_model && state.model.phase !== "remote") return { name: state.server_label ?? state.server_model }
  return engineParts(state, t)
}

/**
 * What the engine of this PC is doing, by its model; a server's model of new conversations when it has none. `answering`: the
 * conversation that asks is the one the engine is answering, so while the model picked waits it names the model that answers.
 */
function engineParts(state: MangoState, t: Translate, answering = false): { name: string; status?: string } {
  const model = state.model
  switch (model.phase) {
    case "ready":
      return { name: model.label }
    case "switching":
      return answering ? { name: model.label } : { name: model.nextLabel, status: t("mango.bar.status.switching") }
    case "loading":
      return { name: model.label, status: t("mango.bar.status.loading", { time: secondsText(model.seconds, t) }) }
    case "lent":
      return { name: model.label, status: t("mango.bar.status.lent") }
    case "remote":
      return { name: t("mango.bar.remote") }
  }
  if (state.server_model) return { name: state.server_label ?? state.server_model }
  const engine = failedModelEngine(state)
  if (engine && model.phase === "failed")
    return { name: model.label, status: t("mango.bar.status.engine", { percent: downloadPercent(engine) }) }
  const download = barDownload(state)
  if (download?.engine_only) return { name: t("mango.engine.updating"), status: `${downloadPercent(download)}%` }
  if (download)
    return { name: download.label, status: t("mango.bar.status.downloading", { percent: downloadPercent(download) }) }
  // a start or a download that failed too: the line above the box and the Home say why
  return { name: t("mango.bar.none") }
}

/**
 * What the button under the composer says for a model of this PC: the same words as the bar, the load without its
 * seconds. With no model on the computer the agent still offers its catalog: this keeps the button from
 * naming a model that is neither there nor coming.
 */
export function composerParts(state: MangoState, t: Translate, answering = false) {
  if (state.model.phase === "loading") return { name: state.model.label, status: t("mango.composer.status.loading") }
  return engineParts(state, t, answering)
}

/**
 * A model's name and what it is doing, on one line: the name is cut first, and a cut name shows whole under the pointer.
 * Whole, it has no title of its own, and the button's (the bar's «change it here») stays.
 */
export function ModelLabel(props: { name: string; status?: string; class?: string }) {
  return (
    <span class={`flex min-w-0 ${props.class ?? ""}`}>
      <span
        class="truncate"
        onMouseEnter={(event) => {
          const name = event.currentTarget
          if (name.scrollWidth > name.clientWidth) name.title = props.name
          else name.removeAttribute("title")
        }}
      >
        {props.name}
      </span>
      <Show when={props.status}>{(status) => <span class="shrink-0 whitespace-pre">{` · ${status()}`}</span>}</Show>
    </span>
  )
}

/**
 * The colour of the dot beside the model in the bar: ready is green, a load or a download on its way is amber, a model
 * that did not start is red, and anything off (nothing chosen, the cards lent away, a remote engine out of reach) is grey.
 */
export function barTone(state: MangoState): "ready" | "progress" | "error" | "off" {
  const model = state.model
  if (state.server_model && model.phase !== "remote") return "ready"
  if (model.phase === "ready") return "ready"
  if (model.phase === "loading" || model.phase === "switching") return "progress"
  if (model.phase === "failed") return failedModelEngine(state) ? "progress" : "error"
  if (model.phase === "remote") return model.reachable ? "ready" : "off"
  if (model.phase === "none" && barDownload(state)) return "progress"
  return "off"
}

/**
 * What the dot says to those who do not see it, where the visible words do not say it already: a model that did not
 * start (the bar then reads «no model in use») and a model that is ready.
 */
export function barDescription(state: MangoState, t: Translate) {
  if (state.model.phase === "failed") return t("mango.failed.title", { model: state.model.label })
  if (barTone(state) === "ready") return t("mango.menu.inUse")
}

/** The download the bar names when no model is in use and one is coming: its label leads to its row in Models. */
export function barDownload(state: MangoState) {
  if (state.server_model) return
  const download = comingDownload(state)
  if (download && download.total > 0) return download
}

/** The tag of a model in the menu: in use, the default, loading. */
export function modelTag(key: string, state: MangoState, t: Translate) {
  const model = state.model
  const loading = (model.phase === "loading" && model.model === key) || (model.phase === "switching" && model.next === key)
  const inUse = (model.phase === "ready" || model.phase === "switching") && model.model === key
  const tags = [
    state.default_model === key && !state.server_model ? t("mango.menu.default") : undefined,
    inUse ? t("mango.menu.inUse") : undefined,
    loading ? t("mango.menu.loading") : undefined,
  ].filter(Boolean)
  return tags.length ? tags.join(" · ") : undefined
}

/**
 * A download in the menu, under the models: «Arriving: Qwen» with how far it is, or that it waits its turn, is paused
 * or did not succeed. With a model in use the bar names only that model: the menu is where the downloads show. The engine
 * of the model whose start failed (after «Use the processor») is named; any other engine alone is the engine's update.
 */
export function arrivingParts(download: Download, state: MangoState | undefined, t: Translate) {
  const update = download.engine_only && (!state || failedModelEngine(state)?.model !== download.model)
  return {
    name: update ? t("mango.engine.updating") : t("mango.menu.arriving", { model: download.label }),
    status:
      download.state === "active"
        ? `${downloadPercent(download)}%`
        : t(
            download.state === "waiting"
              ? "settings.models.download.waiting"
              : download.state === "paused"
                ? "settings.models.download.paused"
                : "mango.menu.arriving.failed",
          ),
  }
}

/** A model's mark in the menus, on this PC's models and on the external servers': the same in the bar and under the composer. */
export function menuTag(item: { id: string; provider: { id: string } }, state: MangoState, t: Translate) {
  if (item.provider.id === MANGO_PROVIDER) return modelTag(item.id, state, t)
  if (isServerProvider(item.provider.id) && state.server_model === `${item.provider.id}/${item.id}`) return t("mango.menu.default")
}

/** The downloads on their way, as rows at the end of a model menu: each leads to its row in Models. */
export function ArrivingItems() {
  const mango = useMango()
  const language = useLanguage()
  return (
    <For each={arrivingRows(mango.state()?.downloads ?? [])}>
      {(download) => (
        <MenuV2.Item
          data-action="mango-arriving"
          data-option-key={download.model}
          onSelect={() => mango.openModelRow(download.model)}
        >
          <span class="min-w-0 flex-1 truncate leading-5">
            {arrivingParts(download, mango.state(), language.t).name}
          </span>
          <span data-slot="model-tag" class="shrink-0 text-[12px] leading-4 text-v2-text-text-muted">
            {arrivingParts(download, mango.state(), language.t).status}
          </span>
        </MenuV2.Item>
      )}
    </For>
  )
}

export function MangoModelBar() {
  const mango = useMango()
  const language = useLanguage()
  const models = useModels()
  const failed = (description: string) =>
    showToast({ variant: "error", title: language.t("mango.use.failed"), description })
  // The menu is the one under the composer, over the models the app offers. Choosing here uses the model for the whole
  // app, not for a conversation: a model of this PC loads now, a server's becomes the one of new conversations.
  const source = {
    list: models.list,
    visible: models.visible,
    // only a model ready or on its way is «in use»: one that failed or lent its cards is not
    current: () => {
      const model = mango.state()?.model
      if (model?.phase === "ready" || model?.phase === "loading")
        return models.find({ providerID: MANGO_PROVIDER, modelID: model.model })
      if (model?.phase === "switching") return models.find({ providerID: MANGO_PROVIDER, modelID: model.next })
      const server = mango.state()?.server_model
      if (!server) return
      const slash = server.indexOf("/")
      return models.find({ providerID: server.slice(0, slash), modelID: server.slice(slash + 1) })
    },
    set: (item: { providerID: string; modelID: string } | undefined) => {
      if (!item) return
      if (item.providerID === MANGO_PROVIDER) return void mango.use(item.modelID).catch((error: unknown) => failed(failureText(error, language.t)))
      void Promise.resolve(mango.bridge()?.servers?.setDefault(item.providerID, item.modelID))
        .then(() => mango.refresh())
        .catch((error: unknown) => failed(mangoDesktopError(error).message))
    },
  }

  return (
    <Show
      when={!["welcome", "pending"].includes(homeView(mango.state(), mango.catalog(), mango.catalogFailed(), mango.computerPending()))}
      fallback={<LanguagePicker />}
    >
      <Show when={mango.state()}>
        {(state) => {
          const button = (triggerProps: object) => (
            <ButtonV2
              {...triggerProps}
              variant="ghost-muted"
              size="large"
              class="min-w-0 max-w-[320px] shrink justify-start ![font-weight:400]"
              data-action="titlebar-model"
              data-phase={state().model.phase}
              aria-description={barDescription(state(), language.t)}
              title={state().model.phase === "remote" ? undefined : language.t("mango.bar.tooltip")}
              disabled={state().model.phase === "remote"}
            >
              <ModelLabel {...barParts(state(), language.t)} />
              <span data-slot="state-dot" data-tone={barTone(state())} aria-hidden="true" />
              <Show when={state().model.phase !== "remote"}>
                <Icon name="chevron-down" />
              </Show>
            </ButtonV2>
          )
          // with no model in use and one coming, the button leads to its row in Models instead of a menu
          return (
            <Show
              when={barDownload(state())}
              fallback={
                <ModelSelectorPopoverV2
                  model={source}
                  providers={offeredProvider}
                  placement="bottom-end"
                  manageLabel={language.t("mango.menu.manage")}
                  onManage={mango.openModels}
                  tag={(item) => menuTag(item, state(), language.t)}
                  after={<ArrivingItems />}
                  trigger={button}
                />
              }
            >
              {(download) => button({ onClick: () => mango.openModelRow(download().model) })}
            </Show>
          )
        }}
      </Show>
    </Show>
  )
}
