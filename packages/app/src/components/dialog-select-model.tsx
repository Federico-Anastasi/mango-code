import { Popover as Kobalte } from "@kobalte/core/popover"
import { ComponentProps, createEffect, createMemo, For, JSX, Show } from "solid-js"
import { createStore } from "solid-js/store"
import { useLocal } from "@/context/local"
import { useDialog } from "@opencode-ai/ui/context/dialog"
import { ScrollView } from "@opencode-ai/ui/scroll-view"
import { Icon } from "@opencode-ai/ui/v2/icon"
import { Tag } from "@opencode-ai/ui/v2/badge-v2"
import { MenuV2 } from "@opencode-ai/ui/v2/menu-v2"
import { TooltipV2 } from "@opencode-ai/ui/v2/tooltip-v2"
import { ModelTooltip } from "./model-tooltip"
import { useLanguage } from "@/context/language"
import { useMango } from "@/context/mango"
import { MANGO_PROVIDER } from "@/utils/model-info"
import { engineMissing, offered } from "@/utils/mango-state"
import { whereLine } from "./mango-text"
import { handleDocumentSearchKeydown } from "@/utils/search-keydown"
import { createMenuDismissController } from "@/utils/menu-dismiss-controller"
import { createEventListener } from "@solid-primitives/event-listener"
import { compareModels, groupModels, matchesModelSearch, paidProviders } from "./dialog-select-model-search"

type ModelState = ReturnType<typeof useLocal>["model"]
type ModelItem = ReturnType<ModelState["list"]>[number]
/** What the menu reads of a model state: the list, which of them show, the one chosen, and the way to choose. */
type ModelSource = Pick<ModelState, "list" | "visible" | "current" | "set">
type MenuPlacement = "top-start" | "bottom-end"

const modelKey = (model: ModelItem) => `${model.provider.id}:${model.id}`
const manageKey = "action:manage"

type ModelSelectorTriggerProps = Omit<ComponentProps<typeof Kobalte.Trigger>, "as" | "ref">
type ModelSelectorTrigger = (props: ModelSelectorTriggerProps) => JSX.Element

export function ModelSelectorPopoverV2(props: {
  provider?: string
  /** mango-code: the providers whose models are listed, when not one alone (`provider`). */
  providers?: (id: string) => boolean
  model?: ModelSource
  trigger: ModelSelectorTrigger
  onClose?: () => void
  /** mango-code: where the menu opens from its button; under the composer it opens upwards. */
  placement?: MenuPlacement
  /** mango-code: rows between the models and the last item (the downloads on their way). */
  after?: JSX.Element
  /** The last item of the menu: by default it manages the models of the providers. */
  manageLabel?: string
  onManage?: () => void
  /** mango-code: a model chosen here, besides becoming the conversation's (the app uses it now); `before`, the one it replaced. */
  onPick?: (item: ModelItem, before?: { modelID: string; providerID: string }) => void
  /** mango-code: a word after the name: in use, the default. */
  tag?: (item: ModelItem) => string | undefined
}) {
  const dialog = useDialog()
  const language = useLanguage()
  const mango = useMango()
  const controller = createModelSelectorController({
    model: props.model,
    provider: () => props.provider,
    providers: props.providers,
    onSelect: () => props.onClose?.(),
    onPick: (item, before) => props.onPick?.(item, before),
  })
  // What the app says about its models: only those on the disk are listed, each with its context after the name. It is
  // read again at every opening: a download or a choice changes it.
  const refresh = () => void mango.refresh()
  const local = (item: ModelItem) => item.provider.id === MANGO_PROVIDER
  // a model of this PC whose engine is not there: it cannot start, and its row in Models is where the engine comes from
  const withoutEngine = (item: ModelItem) =>
    local(item) && mango.state()?.model.phase !== "remote" && engineMissing(mango.catalog(), item.id)

  return (
    <ModelSelectorPopoverV2View
      trigger={props.trigger}
      detail={(item) =>
        withoutEngine(item)
          ? language.t("mango.menu.engineMissing")
          : local(item) && mango.state()?.model.phase !== "remote"
            ? whereLine(mango.catalog()?.find((m) => m.key === item.id)?.verdict.where ?? null, language)
            : undefined
      }
      models={(search) =>
        controller.models(search).filter((item) => !local(item) || offered(mango.state(), mango.catalog(), item.id))
      }
      onOpen={refresh}
      placement={props.placement ?? "top-start"}
      after={props.after}
      tag={props.tag}
      groups={controller.groups}
      current={controller.current}
      select={(item) => (withoutEngine(item) ? mango.openModelRow(item.id) : controller.select(item))}
      manageLabel={props.manageLabel}
      onManage={
        props.onManage ??
        (() => {
          void import("./dialog-manage-models").then((module) => {
            void dialog.show(() => <module.DialogManageModelsV2 />)
          })
        })
      }
      onClose={() => props.onClose?.()}
    />
  )
}

function createModelSelectorController(input: {
  provider: () => string | undefined
  providers?: (id: string) => boolean
  model?: ModelSource
  onSelect: () => void
  onPick?: (item: ModelItem, before?: { modelID: string; providerID: string }) => void
}) {
  const model = input.model ?? useLocal().model
  const allModels = createMemo(() =>
    model
      .list()
      .filter((item) => model.visible({ modelID: item.id, providerID: item.provider.id }))
      .filter((item) => (input.provider() ? item.provider.id === input.provider() : (input.providers?.(item.provider.id) ?? true))),
  )

  return {
    models: (search: string) => {
      const query = search.trim()
      const filtered = query
        ? allModels().filter((item) => matchesModelSearch(query, [item.name, item.id, item.provider.name]))
        : allModels()
      return [...filtered].sort(compareModels)
    },
    groups: (models: ModelItem[]) => {
      const paid = paidProviders(allModels())
      return groupModels(models, paid).map((group) => ({ ...group, paid: paid.has(group.category) }))
    },
    current: () => {
      const value = model.current()
      return value ? modelKey(value) : undefined
    },
    select: (item: ModelItem) => {
      const before = model.current()
      model.set({ modelID: item.id, providerID: item.provider.id }, { recent: true })
      input.onPick?.(item, before && { modelID: before.id, providerID: before.provider.id })
      input.onSelect()
    },
  }
}

function ModelSelectorPopoverV2View(props: {
  trigger: ModelSelectorTrigger
  detail?: (item: ModelItem) => string | undefined
  models: (search: string) => ModelItem[]
  groups: (models: ModelItem[]) => { category: string; items: ModelItem[]; paid: boolean }[]
  current: () => string | undefined
  select: (item: ModelItem) => void
  manageLabel?: string
  onManage: () => void
  onClose: () => void
  onOpen?: () => void
  placement: MenuPlacement
  after?: JSX.Element
  tag?: (item: ModelItem) => string | undefined
}) {
  const language = useLanguage()
  const [store, setStore] = createStore({ open: false, search: "", active: "" })
  let searchRef: HTMLInputElement | undefined
  let contentRef: HTMLDivElement | undefined
  const dismiss = createMenuDismissController(() => contentRef)

  const models = createMemo(() => props.models(store.search))
  const groups = createMemo(() => props.groups(models()))
  // the arrows walk the rows in the order the groups show them
  const keys = () => [...groups().flatMap((group) => group.items.map(modelKey)), manageKey]
  const initialActive = () => {
    const selected = props.current()
    const options = keys()
    if (selected && options.includes(selected)) return selected
    return options[0] ?? ""
  }
  const activeItem = () =>
    store.active ? contentRef?.querySelector<HTMLElement>(`[data-option-key="${CSS.escape(store.active)}"]`) : undefined
  const setOpen = (open: boolean) => {
    if (open) {
      props.onOpen?.()
      dismiss.allowTriggerRestore()
      setStore({ open: true, active: initialActive() })
      setTimeout(() =>
        requestAnimationFrame(() => {
          searchRef?.focus()
          activeItem()?.scrollIntoView({ block: "nearest" })
        }),
      )
      return
    }
    setStore({ open: false, search: "", active: "" })
  }
  const selectModel = (item: ModelItem) => {
    dismiss.preventTriggerRestore()
    setOpen(false)
    dismiss.afterClose(() => props.select(item))
  }
  const manage = () => {
    dismiss.preventTriggerRestore()
    setOpen(false)
    dismiss.afterClose(props.onManage)
  }
  const selectActive = () => {
    const item = models().find((item) => modelKey(item) === store.active)
    if (item) {
      selectModel(item)
      return
    }
    if (store.active === manageKey) manage()
  }
  const moveActive = (delta: number) => {
    const options = keys()
    if (options.length === 0) return
    const index = options.indexOf(store.active)
    const start = index === -1 ? 0 : index
    setStore("active", options[(start + delta + options.length) % options.length])
    queueMicrotask(() => activeItem()?.scrollIntoView({ block: "nearest" }))
  }
  const setSearch = (value: string) => {
    const first = props.groups(props.models(value))[0]?.items[0]
    setStore({ search: value, active: first ? modelKey(first) : manageKey })
  }

  createEffect(() => {
    if (!store.open) return
    createEventListener(
      document,
      "keydown",
      (event: KeyboardEvent) => handleDocumentSearchKeydown(searchRef, event, store.search, setSearch),
      true,
    )
  })

  return (
    <MenuV2 open={store.open} modal={false} placement={props.placement} gutter={6} onOpenChange={setOpen}>
      <MenuV2.Trigger as={props.trigger} />
      <MenuV2.Portal>
        <MenuV2.Content
          ref={(element: HTMLDivElement) => (contentRef = element)}
          class="w-[284px] overflow-hidden !p-0 focus:outline-none"
          onPointerDownOutside={dismiss.preventTriggerRestore}
          onFocusOutside={dismiss.preventTriggerRestore}
          onCloseAutoFocus={dismiss.onCloseAutoFocus}
        >
          <div class="flex flex-col p-0.5">
            <div class="flex h-7 items-center gap-2 rounded-sm pl-3 pr-2.5 text-v2-icon-icon-muted">
              <Icon name="magnifying-glass" size="small" class="shrink-0" />
              <input
                ref={(el) => (searchRef = el)}
                value={store.search}
                placeholder={language.t("dialog.model.search.placeholder")}
                class="h-7 min-w-0 flex-1 border-0 bg-transparent text-[13px] font-normal leading-5 tracking-[-0.04px] text-v2-text-text-base outline-none placeholder:text-v2-text-text-faint"
                spellcheck={false}
                autocorrect="off"
                autocomplete="off"
                autocapitalize="off"
                onInput={(event) => setSearch(event.currentTarget.value)}
                onKeyDown={(event) => {
                  if (event.key === "Tab") return
                  event.stopPropagation()
                  if (event.key === "Escape") {
                    event.preventDefault()
                    dismiss.preventTriggerRestore()
                    setOpen(false)
                    dismiss.afterClose(props.onClose)
                    return
                  }
                  if (event.altKey || event.metaKey) return
                  if (event.key === "ArrowDown") {
                    event.preventDefault()
                    moveActive(1)
                    return
                  }
                  if (event.key === "ArrowUp") {
                    event.preventDefault()
                    moveActive(-1)
                    return
                  }
                  if (event.key === "Enter" && !event.isComposing) {
                    event.preventDefault()
                    selectActive()
                  }
                }}
              />
              <Show when={store.search.trim()}>
                <button
                  type="button"
                  class="flex size-5 items-center justify-center rounded-sm text-v2-icon-icon-muted hover:bg-v2-overlay-simple-overlay-hover"
                  onPointerDown={(event) => event.preventDefault()}
                  onClick={() => setSearch("")}
                  aria-label={language.t("common.clear")}
                >
                  <Icon name="close" size="small" />
                </button>
              </Show>
            </div>
          </div>
          <div class="h-px bg-v2-border-border-muted" />
          <ScrollView data-slot="model-selector-scroll" class="max-h-[340px] min-h-0">
            <div class="flex flex-col p-0.5 pt-0">
              <Show
                when={models().length > 0}
                fallback={
                  <div class="flex h-12 items-center px-3 text-[13px] font-normal leading-5 tracking-[-0.04px] text-v2-text-text-faint">
                    {language.t("dialog.model.empty")}
                  </div>
                }
              >
                <For each={groups()}>
                  {(group) => (
                    <MenuV2.Group>
                      {/* a paid group always says so, even alone after a search */}
                      <Show when={groups().length > 1 || group.paid}>
                        <MenuV2.GroupLabel class="sticky top-0 z-10 gap-2 bg-v2-background-bg-layer-01 px-3 !uppercase !tracking-[0.08em] ![font-weight:600]">
                          <span class="min-w-0 truncate">
                            {group.category === MANGO_PROVIDER
                              ? language.t("mango.menu.thisPc")
                              : group.paid
                                ? language.t("mango.menu.cloud", { host: group.items[0].provider.name })
                                : group.items[0].provider.name}
                          </span>
                        </MenuV2.GroupLabel>
                      </Show>
                      <MenuV2.RadioGroup value={props.current()}>
                        <For each={group.items}>
                          {(item) => (
                            <TooltipV2
                              class="w-full"
                              placement="right-start"
                              gutter={6}
                              openDelay={0}
                              value={
                                <ModelTooltip model={item} latest={item.latest} v2 />
                              }
                            >
                              <MenuV2.RadioItem
                                value={modelKey(item)}
                                data-option-key={modelKey(item)}
                                data-selected-model={props.current() === modelKey(item) ? true : undefined}
                                class="scroll-mb-6 scroll-mt-8 w-full"
                                classList={{ "!bg-v2-overlay-simple-overlay-hover": store.active === modelKey(item) }}
                                onMouseEnter={() => {
                                  setStore("active", modelKey(item))
                                  setTimeout(() => searchRef?.focus())
                                }}
                                onSelect={() => selectModel(item)}
                              >
                                <span class="flex min-w-0 flex-1 items-baseline gap-1">
                                  <span class="min-w-0 truncate">{item.name}</span>
                                  <Show when={props.detail?.(item)}>
                                    {(line) => (
                                      <>
                                        <span class="shrink-0 text-v2-text-text-faint">·</span>
                                        <span data-slot="model-detail" class="shrink-0 text-v2-text-text-faint">
                                          {line()}
                                        </span>
                                      </>
                                    )}
                                  </Show>
                                </span>
                                <Show when={item.latest}>
                                  <Tag class="shrink-0">{language.t("model.tag.latest")}</Tag>
                                </Show>
                                <Show when={props.tag?.(item)}>
                                  {(tag) => (
                                    <span data-slot="model-tag" class="shrink-0 text-[12px] leading-4 text-v2-text-text-muted">
                                      {tag()}
                                    </span>
                                  )}
                                </Show>
                              </MenuV2.RadioItem>
                            </TooltipV2>
                          )}
                        </For>
                      </MenuV2.RadioGroup>
                    </MenuV2.Group>
                  )}
                </For>
              </Show>
            </div>
          </ScrollView>
          <div class="h-px bg-v2-border-border-muted" />
          <div class="flex flex-col p-0.5">
            {props.after}
            <MenuV2.Item
              data-option-key={manageKey}
              classList={{ "!bg-v2-overlay-simple-overlay-hover": store.active === manageKey }}
              onMouseEnter={() => {
                setStore("active", manageKey)
                setTimeout(() => searchRef?.focus())
              }}
              onSelect={manage}
            >
              <Icon name="outline-sliders" size="small" />
              <span class="min-w-0 flex-1 truncate leading-5">{props.manageLabel ?? language.t("dialog.model.manage")}</span>
            </MenuV2.Item>
          </div>
        </MenuV2.Content>
      </MenuV2.Portal>
    </MenuV2>
  )
}
