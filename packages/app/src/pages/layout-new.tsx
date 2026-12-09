import { createEffect, onCleanup, onMount, Show, Suspense, type ParentProps } from "solid-js"
import { createStore } from "solid-js/store"
import { DebugBar } from "@/components/debug-bar"
import { PreviewPanel } from "@/components/preview-panel"
import { PhonePreview } from "@/components/phone-preview"
import { openLocalLinks, phonePreview, previewFailed } from "@/utils/phone-preview"
import { Titlebar, type TitlebarUpdate } from "@/components/titlebar"
import { useGlobal } from "@/context/global"
import { useLanguage } from "@/context/language"
import { useLayout } from "@/context/layout"
import { usePlatform } from "@/context/platform"
import { usePreview } from "@/context/preview"
import { ServerConnection } from "@/context/server"
import { displayName, projectForSession } from "@/pages/layout/helpers"
import { onMissingDirectory } from "@/utils/missing-directory"
import { folderKey } from "@/utils/path-key"
import { Worktree } from "@/utils/worktree"
import { UiStateNotice } from "@/components/ui-state-notice"
import { showToast, ToastRegion } from "@/utils/toast"
import { missingParent } from "@/utils/mango-state"
import { useMangoPendingSender } from "@/context/mango"
import { useSettingsFromApp } from "@/components/settings-page/open"
import { formatServerError } from "@/utils/server-errors"

// A project folder gone from the disk: the project is removed from the list and the user is warned once.
function useMissingProjectCleanup() {
  const global = useGlobal()
  const layout = useLayout()
  const language = useLanguage()
  const recent = new Map<string, number>()

  onCleanup(
    onMissingDirectory((directory) => {
      const key = folderKey(directory)
      if (Date.now() - (recent.get(key) ?? 0) < 30_000) return
      recent.set(key, Date.now())

      let name: string | undefined
      for (const conn of global.servers.list()) {
        const projects = global.ensureServerCtx(conn).projects
        for (const project of projects.list()) {
          if (folderKey(project.worktree) !== key) continue
          name = displayName(project)
          projects.remove(project.worktree)
          const selected = layout.home.selection()
          if (selected.directory && folderKey(selected.directory) === key) {
            layout.home.setSelection({ server: ServerConnection.key(conn) })
          }
        }
      }
      showToast({
        variant: "error",
        title: language.t("toast.project.directoryMissing.title"),
        // The name and the folder that held it, «sito (in Progetti\sito)».
        description: name
          ? language.t("mango.project.missing", { project: name, parent: missingParent(directory) })
          : language.t("toast.directory.missing.description"),
      })
    }),
  )
}

// The agent says when a new worktree is ready or could not be made: the message waiting to start in it goes on.
function useWorktreeEvents() {
  const global = useGlobal()
  const language = useLanguage()
  createEffect(() => {
    for (const conn of global.servers.list()) {
      const sdk = global.ensureServerCtx(conn).sdk
      onCleanup(
        sdk.event.listen((e) => {
          if (e.details?.type === "worktree.ready") Worktree.ready(sdk.scope, e.name)
          if (e.details?.type === "worktree.failed")
            Worktree.failed(sdk.scope, e.name, e.details.properties?.message ?? language.t("common.requestFailed"))
        }),
      )
    }
  })
}

// A conversation that another program opens through the agent (Claude Code's companions, the client) is followed from the
// Home: its folder joins the open projects, the root of the project when the conversation is in one of its worktrees.
function useAgentSessionProjects() {
  const global = useGlobal()
  createEffect(() => {
    for (const conn of global.servers.list()) {
      const ctx = global.ensureServerCtx(conn)
      onCleanup(
        ctx.sdk.event.listen((e) => {
          if (e.details?.type !== "session.created" || e.details.properties.info.parentID) return
          const info = e.details.properties.info
          ctx.projects.open(projectForSession(info, ctx.sync.data.project)?.worktree ?? info.directory)
        }),
      )
    }
  })
}

// mango-code: the messages waiting for the model leave when it is ready, whatever screen is open.
// Those that did not leave after their tries say so once here, and in their bubble with «Retry».
function useMangoPending() {
  const language = useLanguage()
  const send = useMangoPendingSender((error) =>
    showToast({
      variant: "error",
      title: language.t("mango.pending.sendFailed"),
      description: formatServerError(error, language.t, language.t("mango.error.noAnswer")),
    }),
  )
  createEffect(send)
}

export default function NewLayout(props: ParentProps) {
  const platform = usePlatform()
  const preview = usePreview()
  preview.follow(useLayout().route)
  const [state, setState] = createStore({ debugTools: true })

  useMissingProjectCleanup()
  useMangoPending()
  useAgentSessionProjects()
  useWorktreeEvents()
  useSettingsFromApp()

  const update: TitlebarUpdate = {
    version: () => {
      const state = platform.updater?.state()
      if (state?.status !== "ready") return
      return state.version
    },
    installing: () => platform.updater?.state().status === "installing",
    install: () => void platform.updater?.install(),
  }

  // mango-code: when a new version is ready, a notice too (once per version), not only the button in the title bar
  const language = useLanguage()

  // From a phone the browser panel of the computer can be seen (see `utils/phone-preview.ts`); a link to a page of the computer opens there.
  onMount(() => {
    onCleanup(phonePreview.watch())
    onCleanup(
      openLocalLinks((url) => void phonePreview.openPage({ url }).catch(previewFailed(language.t("preview.phone.failed")))),
    )
  })

  let announced: string | undefined
  createEffect(() => {
    const version = update.version()
    if (!version || version === announced) return
    announced = version
    showToast({
      persistent: true,
      icon: "download",
      title: language.t("toast.update.title"),
      description: language.t("toast.update.description", { version }),
      actions: [
        { label: language.t("toast.update.action.installRestart"), onClick: update.install },
        { label: language.t("toast.update.action.notYet"), onClick: "dismiss" },
      ],
    })
  })

  return (
    <div
      class="relative bg-v2-background-bg-deep flex-1 min-h-0 min-w-0 flex flex-col select-none pt-[var(--safe-top)] pb-[var(--safe-bottom)] [#root[data-keyboard]_&]:pb-0 [&_input]:select-text [&_textarea]:select-text [&_[contenteditable]]:select-text"
    >
      <Titlebar
        update={update}
        preview={{ opened: preview.opened, toggle: preview.toggle }}
        debugTools={
          import.meta.env.DEV
            ? { visible: state.debugTools, toggle: () => setState("debugTools", (value) => !value) }
            : undefined
        }
      />
      <div class="relative flex-1 min-h-0 min-w-0 flex">
        {/* On a phone the page fills the main area by position: WebKit does not resolve the percentage heights of what sits in a flexed box. */}
        <main class="flex-1 min-h-0 min-w-0 overflow-x-hidden flex flex-col items-start contain-strict max-md:relative max-md:[&>*]:!absolute max-md:[&>*]:inset-0">
          <Suspense>{props.children}</Suspense>
        </main>
        <Show when={preview.opened()}>
          <PreviewPanel
            width={preview.width()}
            device={preview.device()}
            onResize={preview.resize}
            onDevice={preview.setDevice}
            onClose={preview.close}
          />
        </Show>
      </div>
      {import.meta.env.DEV && state.debugTools && <DebugBar inline />}
      <PhonePreview />
      <ToastRegion />
      <UiStateNotice />
    </div>
  )
}
