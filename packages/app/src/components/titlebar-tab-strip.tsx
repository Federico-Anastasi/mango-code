import { createEffect, createMemo, createResource, createRoot, For, onCleanup, onMount, Show } from "solid-js"
import { createStore } from "solid-js/store"
import { DragDropProvider, PointerSensor } from "@dnd-kit/solid"
import { isSortable, useSortable } from "@dnd-kit/solid/sortable"
import { Accessibility, AutoScroller, Feedback, PointerActivationConstraints } from "@dnd-kit/dom"
import { RestrictToHorizontalAxis } from "@dnd-kit/abstract/modifiers"
import { RestrictToElement } from "@dnd-kit/dom/modifiers"
import { arrayMove } from "@dnd-kit/helpers"
import { tabHref, tabKey, type SessionTab, type Tab } from "@/context/tabs"
import { ServerConnection } from "@/context/server"
import { DraftTabItem, TabNavItem } from "@/components/titlebar-tab-nav"
import { useGlobal, type ServerCtx } from "@/context/global"
import { useLanguage } from "@/context/language"
import { useTabs } from "@/context/tabs"
import { createTabPromptState } from "@/context/prompt"
import { base64Encode } from "@opencode-ai/core/util/encode"
import { showToast } from "@/utils/toast"
import { canStartTabDrag, isTabCloseTarget } from "./titlebar-tab-gesture"
import { mergeVisibleTabOrder } from "./titlebar-tab-order"
import type { Session } from "@opencode-ai/sdk/v2"
import { sessionTitle } from "@/utils/session-title"
import { Icon as IconV2 } from "@opencode-ai/ui/v2/icon"
import { IconButtonV2 } from "@opencode-ai/ui/v2/icon-button-v2"
import { TooltipV2 } from "@opencode-ai/ui/v2/tooltip-v2"

/** The width of the button that signals tabs out of sight, at each end of the strip. */
const SIGN = 28

function SessionTabSlot(props: {
  tab: SessionTab
  id: string
  index: () => number
  active: () => boolean
  session: () => Session | undefined
  fallbackTitle?: string
  onRename: (title: string) => Promise<void>
  onNavigate: () => void
  onClose: () => void
}) {
  const sortable = useSortable({
    get id() {
      return props.id
    },
    get index() {
      return props.index()
    },
  })

  return (
    <div
      ref={sortable.ref}
      data-titlebar-tab-slot
      data-tab-key={props.id}
      data-active={props.active()}
      class="relative flex w-56 min-w-36 max-w-56 flex-shrink"
    >
      <TabNavItem
        href={tabHref(props.tab)}
        server={props.tab.server}
        session={props.session}
        fallbackTitle={props.fallbackTitle}
        onRename={props.onRename}
        onNavigate={props.onNavigate}
        onClose={props.onClose}
        active={props.active()}
        dragging={sortable.isDragSource()}
      />
    </div>
  )
}

function SessionTabEntry(props: {
  tab: SessionTab
  id: string
  index: () => number
  active: () => boolean
  serverCtx: () => ServerCtx | undefined
  onVisibleChange: (visible: boolean) => void
  onNavigate: () => void
  onClose: () => void
}) {
  const tabs = useTabs()
  const language = useLanguage()
  const sdk = createMemo(() => props.serverCtx()?.sdk ?? null)
  const cachedSession = createMemo(() => props.serverCtx()?.sync.session.peek(props.tab.sessionId))
  const persisted = createMemo(() => tabs.info[props.id])
  const [loadedSession] = createResource(
    () => {
      const ctx = props.serverCtx()
      return ctx ? { id: props.tab.sessionId, ctx } : null
    },
    ({ id, ctx }) => ctx.sync.session.resolve(id).catch(() => undefined),
  )
  const session = createMemo(() => cachedSession() ?? loadedSession())
  const missingSession = createMemo(() => !!props.serverCtx() && !loadedSession.loading && !session())
  const visible = createMemo(() => !!session() || missingSession() || !!persisted()?.title)
  let prefetched = false

  const rename = async (title: string) => {
    const value = session()
    const ctx = props.serverCtx()
    if (!value || !ctx) return

    ctx.sync.session.remember({ ...value, title })
    try {
      await ctx.sdk.api.session.rename({ sessionID: value.id, title })
    } catch (err) {
      const current = session()
      const currentCtx = props.serverCtx()
      if (current && currentCtx) currentCtx.sync.session.remember({ ...current, title: value.title })
      showToast({
        title: language.t("common.requestFailed"),
        description: err instanceof Error ? err.message : undefined,
      })
    }
  }

  createEffect(() => props.onVisibleChange(visible()))

  createEffect(() => {
    const ctx = props.serverCtx()
    const value = session()
    if (!ctx || !value || prefetched) return
    prefetched = true
    createRoot((dispose) => {
      try {
        void ctx.sync
          .ensureDirSyncContext(value.directory)
          .session.sync(value.id)
          .catch(() => {})
          .finally(dispose)
      } catch {
        dispose()
      }
    })
  })

  createEffect(() => {
    const value = session()
    if (!value) return
    tabs.rememberSessionInfo(props.tab, value)
    const current = sdk()
    if (!current) return
    createTabPromptState(tabs, props.tab, current.scope, {
      dir: base64Encode(value.directory),
      id: value.id,
    })
  })

  return (
    <Show when={visible()}>
      <SessionTabSlot
        tab={props.tab}
        id={props.id}
        index={props.index}
        active={props.active}
        session={session}
        fallbackTitle={
          sessionTitle(persisted()?.title, language.t("session.untitled")) ??
          (missingSession() ? language.t("session.tab.unknown") : undefined)
        }
        onRename={rename}
        onNavigate={props.onNavigate}
        onClose={props.onClose}
      />
    </Show>
  )
}

function DraftTabSlot(props: {
  tab: Extract<Tab, { type: "draft" | "settings" }>
  id: string
  index: () => number
  active: () => boolean
  title: string
  onNavigate: () => void
  onClose: () => void
}) {
  const sortable = useSortable({
    get id() {
      return props.id
    },
    get index() {
      return props.index()
    },
  })

  return (
    <div
      ref={sortable.ref}
      data-titlebar-tab-slot
      data-tab-key={props.id}
      data-active={props.active()}
      class="relative flex w-56 min-w-36 max-w-56 flex-shrink"
    >
      <DraftTabItem
        href={tabHref(props.tab)}
        title={props.title}
        icon={props.tab.type === "settings" ? "settings-gear" : "edit"}
        onNavigate={props.onNavigate}
        onClose={props.onClose}
        active={props.active()}
        dragging={sortable.isDragSource()}
      />
    </div>
  )
}

export function TitlebarTabStrip(props: {
  tabs: Tab[]
  currentTab: () => Tab | undefined
  onNavigate: (tab: Tab) => void
  onClose: (tab: Tab) => void
  onReorder: (keys: string[]) => void
}) {
  const global = useGlobal()
  const language = useLanguage()
  let rootRef!: HTMLDivElement
  let scrollRef!: HTMLDivElement
  let listRef!: HTMLDivElement
  const [visibility, setVisibility] = createStore<Record<string, boolean>>({})
  const visibleTabs = createMemo(() => props.tabs.filter((tab) => tab.type !== "session" || visibility[tabKey(tab)]))
  const visibleTabIds = () => visibleTabs().map(tabKey)

  // Tabs out of sight at either end are signalled by a button beside the strip, from where the strip is scrolled to.
  const [hidden, setHidden] = createStore({ before: false, after: false })
  const measure = () =>
    setHidden({
      before: scrollRef.scrollLeft > 1,
      after: scrollRef.scrollWidth - scrollRef.clientWidth - scrollRef.scrollLeft > 1,
    })
  // The tabs keep a width that reads; when they do not fit the strip scrolls and the tab in use stays whole in it. The
  // strip is moved by hand, not with `scrollIntoView`, which scrolls the bar around it too. The strip is shorter by a
  // button on each side that has tabs out of sight: the tab is placed for the strip with both.
  const reveal = () => {
    const tab = scrollRef.querySelector<HTMLElement>('[data-titlebar-tab-slot][data-active="true"]')
    if (!tab) return
    const left = tab.getBoundingClientRect().left - scrollRef.getBoundingClientRect().left + scrollRef.scrollLeft
    const room = rootRef.clientWidth - 2 * SIGN
    const target = left < scrollRef.scrollLeft ? left : Math.max(scrollRef.scrollLeft, left + tab.offsetWidth - room)
    if (target !== scrollRef.scrollLeft) scrollRef.scrollTo({ left: target, behavior: "instant" })
  }
  createEffect(() => {
    const current = props.currentTab()
    // a conversation's tab shows a moment after it is chosen, once the conversation is read
    if (current) visibility[tabKey(current)]
    queueMicrotask(reveal)
  })

  // the wheel, which turns vertically, moves the strip sideways; a gesture that is mostly sideways (a touchpad) is left
  // alone. A wheel that counts in lines or pages is turned into pixels.
  const wheel = (event: WheelEvent) => {
    if (Math.abs(event.deltaY) <= Math.abs(event.deltaX) || scrollRef.scrollWidth <= scrollRef.clientWidth) return
    event.preventDefault()
    const unit = event.deltaMode === WheelEvent.DOM_DELTA_LINE ? 40 : event.deltaMode === WheelEvent.DOM_DELTA_PAGE ? scrollRef.clientWidth : 1
    scrollRef.scrollBy({ left: event.deltaY * unit, behavior: "instant" })
  }
  onMount(() => {
    measure()
    scrollRef.addEventListener("wheel", wheel, { passive: false })
    // a tab that grows or shrinks (its title, its close button) changes what is out of sight
    const resized = new ResizeObserver(measure)
    resized.observe(scrollRef)
    resized.observe(listRef)
    // the window or the bar changes size: the tab in use stays in view
    let width = rootRef.clientWidth
    const barResized = new ResizeObserver(() => {
      if (rootRef.clientWidth === width) return
      width = rootRef.clientWidth
      reveal()
    })
    barResized.observe(rootRef)
    const changed = new MutationObserver(measure)
    changed.observe(listRef, { childList: true })
    onCleanup(() => {
      scrollRef.removeEventListener("wheel", wheel)
      resized.disconnect()
      barResized.disconnect()
      changed.disconnect()
    })
  })
  const slide = (direction: -1 | 1) => scrollRef.scrollBy({ left: direction * scrollRef.clientWidth * 0.6, behavior: "smooth" })

  return (
    // mango-code: the tabs scroll, so they give way first: with many open the model's name in the bar stays readable
    // instead of shrinking to its first letter along with them, down to one whole tab between its two buttons.
    <div
      ref={rootRef}
      data-slot="titlebar-tabs"
      class="flex min-w-0 shrink-[1000] flex-row items-center has-[[data-titlebar-tab-slot]]:min-w-[200px]"
    >
      <Show when={hidden.before}>
        <div data-slot="titlebar-tabs-more-before" class="flex shrink-0 items-center [app-region:no-drag]" style={{ width: `${SIGN}px` }}>
          <TooltipV2 placement="bottom" value={language.t("titlebar.tabs.before")}>
            <IconButtonV2
              type="button"
              variant="ghost-muted"
              icon={<IconV2 name="chevron-left" />}
              aria-label={language.t("titlebar.tabs.before")}
              onClick={() => slide(-1)}
            />
          </TooltipV2>
        </div>
      </Show>
      <div
        data-slot="titlebar-tabs-scroll"
        class="flex min-w-0 flex-row items-center gap-1.5 overflow-x-auto no-scrollbar [app-region:no-drag]"
        ref={scrollRef}
        onScroll={measure}
      >
        <DragDropProvider
          sensors={[
            PointerSensor.configure({
              activationConstraints: [new PointerActivationConstraints.Distance({ value: 4 })],
              preventActivation: (event) =>
                !canStartTabDrag(event.pointerType) ||
                isTabCloseTarget(event.target) ||
                (event.target instanceof Element && !!event.target.closest('[contenteditable="true"]')),
            }),
          ]}
          modifiers={[RestrictToHorizontalAxis, RestrictToElement.configure({ element: () => listRef })]}
          plugins={(defaults) => [
            ...defaults.filter((plugin) => plugin !== Accessibility),
            AutoScroller.configure({ acceleration: 8, threshold: { x: 0.05, y: 0 } }),
            Feedback.configure({ dropAnimation: null }),
          ]}
          onDragStart={(event) => {
            const source = event.operation.source
            if (!source) return
            const tab = props.tabs.find((item) => tabKey(item) === source.id.toString())
            if (!tab) return
            props.onNavigate(tab)
          }}
          onDragEnd={(event) => {
            const current = visibleTabIds()
            const source = event.operation.source
            if (event.canceled || !isSortable(source)) return

            const { initialIndex, index } = source
            if (initialIndex !== index) {
              props.onReorder(
                mergeVisibleTabOrder(
                  props.tabs.map(tabKey),
                  current,
                  arrayMove(current, source.initialIndex, source.index),
                ),
              )
            }
          }}
        >
          <div data-titlebar-tab-list class="flex w-full min-w-0 flex-row items-center" ref={listRef}>
            <For each={props.tabs}>
              {(tab) => {
                const id = tabKey(tab)
                const visibleIndex = () => visibleTabs().findIndex((item) => tabKey(item) === id)
                const serverCtx = createMemo(() => {
                  if (tab.type !== "session") return
                  const conn = global.servers.list().find((item) => ServerConnection.key(item) === tab.server)
                  if (conn) return global.ensureServerCtx(conn)
                })

                if (tab.type === "session") {
                  return (
                    <SessionTabEntry
                      tab={tab}
                      id={id}
                      index={visibleIndex}
                      active={() => props.currentTab() === tab}
                      serverCtx={serverCtx}
                      onVisibleChange={(visible) => setVisibility(id, visible)}
                      onNavigate={() => props.onNavigate(tab)}
                      onClose={() => props.onClose(tab)}
                    />
                  )
                }

                return (
                  <DraftTabSlot
                    tab={tab}
                    id={id}
                    index={visibleIndex}
                    active={() => props.currentTab() === tab}
                    title={language.t(tab.type === "settings" ? "sidebar.settings" : "command.session.new")}
                    onNavigate={() => props.onNavigate(tab)}
                    onClose={() => props.onClose(tab)}
                  />
                )
              }}
            </For>
          </div>
        </DragDropProvider>
      </div>
      <Show when={hidden.after}>
        <div data-slot="titlebar-tabs-more-after" class="flex shrink-0 items-center justify-end [app-region:no-drag]" style={{ width: `${SIGN}px` }}>
          <TooltipV2 placement="bottom" value={language.t("titlebar.tabs.after")}>
            <IconButtonV2
              type="button"
              variant="ghost-muted"
              icon={<IconV2 name="chevron-right" />}
              aria-label={language.t("titlebar.tabs.after")}
              onClick={() => slide(1)}
            />
          </TooltipV2>
        </div>
      </Show>
    </div>
  )
}
