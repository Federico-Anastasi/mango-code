// mango-code: Settings › Models. The list comes from
// the agent's `/mango/models`, the downloads and the model in use from `/mango/state`; every change goes through the
// bridge, which only the app's window has: elsewhere the controls stay visible, off, with «si fa dal computer».
import { Tag } from "@opencode-ai/ui/v2/badge-v2"
import { ButtonV2 } from "@opencode-ai/ui/v2/button-v2"
import { Icon as IconV2 } from "@opencode-ai/ui/v2/icon"
import { ProgressBarV2 } from "@opencode-ai/ui/v2/progress-bar-v2"
import { SegmentedControlItemV2, SegmentedControlV2 } from "@opencode-ai/ui/v2/segmented-control-v2"
import { formatFileSize } from "@opencode-ai/session-ui/project-file"
import { type Component, createEffect, createMemo, For, on, Show } from "solid-js"
import { createStore } from "solid-js/store"
import { useDialog } from "@opencode-ai/ui/context/dialog"
import { useLanguage } from "@/context/language"
import { useMango } from "@/context/mango"
import { contextLabel, type CatalogEntry, type Download } from "@/utils/mango-state"
import { arrivingRows, diskLabel, downloadLine, removeLines } from "./lines"
import { ContextField, HarnessField, StyleField, WhereField } from "./model-choices"
import { createModelMove, ModelMoveActions, ModelMoveBack, ModelMoveStatus, WithPaths } from "./models-folder"
import { cardsText } from "@/components/mango-text"
import type { MangoModelChoices } from "@/utils/mango-desktop"
import { loadsDefaultNow, useAnswering } from "./answering"
import { createCommands, useControl } from "./control"
import { SettingsImages } from "./images"
import { OtherModel } from "./other-model"
import { RemoveModelDialog } from "./remove-model"
import { reasoningOf } from "@/utils/mango-reasoning"

const REASONING_LABELS = {
  off: "settings.models.reasoning.off",
  on: "settings.models.reasoning.on",
  low: "settings.models.reasoning.low",
  medium: "settings.models.reasoning.medium",
  high: "settings.models.reasoning.high",
} as const

/** The titles of a model's own choices: a search result for one of them opens the first model, where they are. */
const FIELDS = [
  "settings.models.where.title",
  "settings.models.context.title",
  "settings.models.style.title",
  "settings.models.reasoning.title",
  "settings.models.default.action",
  "settings.models.remove.search",
] as const

/** What the user left open: it stays as it was when the page is left and opened again. */
const [ui, setUi] = createStore<{
  open?: string
  /** «Show the values», by model: it stays with its model when the list changes. */
  values: Record<string, boolean>
}>({ values: {} })

/** `focus`: a model's key, whose row opens and comes into view, or the title of one of a model's choices. `onChangeFolder` goes to the row that changes the models folder. */
export const SettingsModels: Component<{ focus?: string; onChangeFolder: () => void }> = (props) => {
  const language = useLanguage()
  const bridge = () => window.__MANGO_DESKTOP__
  const control = useControl()
  const view = control.view
  const commands = createCommands(control.now)
  const mango = useMango()
  const answering = useAnswering()
  // The model made the default is saved, then loaded at once when no conversation is answering: the
  // next conversation finds it ready. A refusal of the load is said under its row, like one of the command.
  const makeDefault = async (model: CatalogEntry) => {
    await bridge()?.models?.setDefault(model.key)
    if (model.present && loadsDefaultNow(mango.state(), model.key, !!answering())) await mango.use(model.key)
  }
  createEffect(on(() => view.state?.revision, commands.clearErrors, { defer: true }))

  const models = () => view.catalog ?? []
  const downloads = () => view.state?.downloads ?? []
  const images = () => view.images?.models ?? []
  // a model whose files are on the computer is on it, whatever its engine is doing: it is used, or it waits for its engine
  const present = createMemo(() => models().filter((model) => model.present || model.weightsOnDisk))
  // a model that is coming keeps its row, where the user clicked it: the list does not move under the pointer
  const toDownload = createMemo(() => models().filter((model) => !model.present && !model.weightsOnDisk))
  const downloadOf = (key: string) => downloads().find((download) => download.model === key)
  // The engine of a model on the computer that has none (never installed) comes in its row; «Arriving» holds the
  // downloads that have no row of their own: the new engine of models that have one
  const lacksEngine = (model: CatalogEntry) => !model.present && !model.waitsEngine
  const inItsRow = (key: string) =>
    toDownload().some((model) => model.key === key) || present().some((model) => model.key === key && lacksEngine(model))
  const arriving = createMemo(() => arrivingRows(downloads().filter((download) => !inItsRow(download.model))))
  const tried = () => toDownload().filter((model) => !model.user)
  const added = () => toDownload().filter((model) => model.user)
  const inUse = (key: string) => {
    const model = view.state?.model
    return (model?.phase === "ready" || model?.phase === "switching") && model.model === key
  }
  const loading = (key: string) => {
    const model = view.state?.model
    return (model?.phase === "loading" && model.model === key) || (model?.phase === "switching" && model.next === key)
  }

  /** A model's row: in «Arriving» while it comes, otherwise its own; none when the list does not have it. */
  const rowOf = (key: string) => {
    if (downloadOf(key) && (arriving().some((download) => download.model === key) || inItsRow(key)))
      return `[data-download-row="${CSS.escape(key)}"]`
    if ([...present(), ...toDownload(), ...images()].some((model) => model.key === key))
      return `[data-model-row="${CSS.escape(key)}"]`
  }
  /** Opens a model's row, if it is on the computer, and brings it into view. False when the list does not have it. */
  const reveal = (key: string) => {
    const row = rowOf(key)
    if (!row) return false
    if (present().some((model) => model.key === key) || images().some((model) => model.key === key && model.present))
      setUi("open", key)
    requestAnimationFrame(() => document.querySelector(row)?.scrollIntoView({ block: "center" }))
    return true
  }

  // The row asked for (from the search, the model menu, an error in the chat, the label of a download): opened, and in
  // view as soon as the list has it; for one of a model's choices, the first model on the computer opens, where they are.
  // Once: a list that changes later (a download that ends) does not open it or bring it into view again; once the
  // request is gone, the same row can be asked again.
  let used: string | undefined
  createEffect(
    on(
      [
        () => props.focus,
        () => [...present(), ...images(), ...downloads()].map((row) => ("key" in row ? row.key : row.model)).join(),
      ],
      ([focus]) => {
        if (!focus) return void (used = undefined)
        if (focus === used) return
        const field = FIELDS.find((title) => language.t(title) === focus)
        if (!field) {
          if (reveal(focus)) used = focus
          return
        }
        // «Use as default» is only on a model that is not the default one, «Remove from the computer» on one whose
        // files Mango Code downloaded (a file of the user's is taken off the list)
        const host =
          field === "settings.models.default.action"
            ? present().find((model) => model.key !== view.state?.default_model)
            : field === "settings.models.remove.search"
              ? (present().find((model) => !model.ownFiles.length) ?? present()[0])
              : present()[0]
        if (!host) return
        used = focus
        setUi("open", host.key)
        requestAnimationFrame(() =>
          document.querySelector(`[data-model-row="${CSS.escape(host.key)}"]`)?.scrollIntoView({ block: "center" }),
        )
      },
    ),
  )

  const folder = () => control.dir.state()?.path ?? view.computer?.disk.path

  const addModel = () => {
    const input = document.querySelector<HTMLInputElement>('[data-action="settings-other-model-search"] input')
    input?.scrollIntoView({ block: "center" })
    input?.focus()
  }

  return (
    <div class="settings-page-models" data-component="settings-models">
      <div class="settings-page-pane-header">
        <div class="settings-page-pane-heading">
          <h2 class="settings-page-pane-title">{language.t("settings.section.models")}</h2>
          <p class="settings-page-pane-description">{language.t("settings.models.lead")}</p>
        </div>
        <ButtonV2
          variant="primary"
          disabled={!bridge()?.otherModels}
          onClick={addModel}
          data-action="settings-models-add"
        >
          {language.t("settings.models.add")}
        </ButtonV2>
      </div>

      <Show when={folder()}>
        {(path) => (
          <p class="settings-page-pane-description" data-slot="settings-models-folder-line">
            <WithPaths text={language.t("settings.models.folder.line", { folder: path() })} paths={[path()]} />{" "}
            <Show when={control.dir.changeable()}>
              <button
                type="button"
                class="settings-page-link"
                data-action="settings-models-folder-change"
                onClick={props.onChangeFolder}
              >
                {language.t("settings.models.folder.changeIn")}
              </button>
            </Show>
          </p>
        )}
      </Show>

      <Show when={!bridge()?.models}>
        <p class="settings-page-note" data-slot="settings-pc-only">
          {language.t("settings.pcOnly")}
        </p>
      </Show>
      <Show when={view.failed}>
        <p class="settings-page-error">{language.t("settings.models.unreachable")}</p>
      </Show>
      <Show when={!view.catalog && !view.failed}>
        <Show
          when={view.catalogFailed}
          fallback={<p class="settings-page-note">{language.t("settings.models.reading")}</p>}
        >
          <p class="settings-page-error" role="alert" data-slot="settings-models-unreadable">
            {language.t("mango.models.unreadable")}
          </p>
        </Show>
      </Show>

      <Show when={present().length}>
        <h3 class="settings-v2-section-title">{language.t("settings.models.section.present")}</h3>
        <div class="settings-page-box">
          <For each={present()}>
            {(model) => (
              <PresentModel
                model={model}
                download={lacksEngine(model) ? downloadOf(model.key) : undefined}
                open={ui.open === model.key}
                onToggle={() => setUi("open", ui.open === model.key ? undefined : model.key)}
                // a server's model made the default (Settings › Links) is the one the app starts on
                isDefault={!view.state?.server_model && view.state?.default_model === model.key}
                remote={mango.state()?.model?.phase === "remote"}
                inUse={inUse(model.key)}
                loading={loading(model.key)}
                gpus={view.computer?.gpus.filter((gpu) => gpu.used).map((gpu) => gpu.name) ?? []}
                busy={commands.busy(model.key)}
                error={commands.error(model.key)}
                run={(command) => commands.run(model.key, command)}
                onDefault={() => void commands.run(model.key, () => makeDefault(model))}
                showValues={!!ui.values[model.key]}
                onShowValues={(shown) => setUi("values", model.key, shown)}
              />
            )}
          </For>
        </div>
      </Show>

      <Show when={arriving().length}>
        <h3 class="settings-v2-section-title">{language.t("settings.models.section.arriving")}</h3>
        <div class="settings-page-box">
          <For each={arriving()}>
            {(download) => (
              <ArrivingModel
                download={download}
                busy={commands.busy(download.model)}
                error={commands.error(download.model)}
                run={(command) => commands.run(download.model, command)}
              />
            )}
          </For>
        </div>
      </Show>

      <For
        each={
          [
            { title: "settings.models.section.catalog", list: tried },
            { title: "settings.models.section.user", list: added },
          ] as const
        }
      >
        {(group) => (
          <Show when={group.list().length}>
            <h3 class="settings-v2-section-title">{language.t(group.title)}</h3>
            <div class="settings-page-box">
              <For each={group.list()}>
                {(model) => (
                  <CatalogModel
                    model={model}
                    download={downloadOf(model.key)}
                    busy={commands.busy(model.key)}
                    error={commands.error(model.key)}
                    run={(command) => commands.run(model.key, command)}
                  />
                )}
              </For>
            </div>
          </Show>
        )}
      </For>

      <SettingsImages
        open={ui.open}
        onToggle={(key) => setUi("open", ui.open === key ? undefined : key)}
        commands={commands}
      />

      <h3 class="settings-v2-section-title">{language.t("settings.models.other.title")}</h3>
      <OtherModel onAdded={() => void control.now()} hasRow={(key) => !!rowOf(key)} reveal={reveal} />

      <Show when={view.computer}>
        {(computer) => (
          <div class="settings-page-footer" data-slot="settings-models-disk">
            <span>{diskLabel(computer().disk, language.t, language.locale())}</span>
            <ButtonV2
              variant="ghost"
              size="small"
              disabled={!bridge()?.models}
              onClick={() => void commands.run("folder", () => bridge()?.models?.openFolder())}
              data-action="settings-models-folder"
              data-found-title={language.t("settings.models.folder.open")}
            >
              {language.t("settings.models.folder.open")}
            </ButtonV2>
            <Show when={commands.error("folder")}>
              {(message) => (
                <p class="settings-page-error" role="alert">
                  {message()}
                </p>
              )}
            </Show>
          </div>
        )}
      </Show>
    </div>
  )
}

type RowProps = {
  busy: boolean
  error?: string
  run: <T>(command: () => Promise<T> | undefined) => Promise<T | undefined>
}

/**
 * «2 cards · 128K · 18.2 GB»: where it runs with these choices, its context, its weight, and «estimated memory» for a
 * model of the user that the count does not know.
 */
function facts(model: CatalogEntry, language: ReturnType<typeof useLanguage>) {
  const where = model.verdict.where
  return [
    where && cardsText(where, language),
    where && contextLabel(where.context),
    formatFileSize(model.fileBytes, language.locale()),
    model.verdict.estimated && language.t("settings.models.estimated"),
  ].filter((value): value is string => !!value)
}

const PresentModel: Component<
  RowProps & {
    model: CatalogEntry
    open: boolean
    onToggle: () => void
    isDefault: boolean
    inUse: boolean
    loading: boolean
    gpus: string[]
    onDefault: () => void
    showValues: boolean
    onShowValues: (shown: boolean) => void
    /** The engine of another PC answers: where the model runs, its context, style and reasoning are chosen there. */
    remote: boolean
    /** The download of its engine, which it has not: it goes on in the model's own row. */
    download?: Download
  }
> = (props) => {
  const language = useLanguage()
  const dialog = useDialog()
  const models = () => window.__MANGO_DESKTOP__?.models
  const engineMissing = () => !props.model.present && !props.model.waitsEngine
  // a patch given as a function reads the choices when its command starts: a choice made while another is still being
  // saved starts from what that one left
  const choose = (patch: Partial<MangoModelChoices> | ((current: MangoModelChoices) => Partial<MangoModelChoices>)) =>
    props.run(() =>
      models()?.setChoices(props.model.key, {
        ...props.model.choices,
        ...(typeof patch === "function" ? patch(props.model.choices) : patch),
      }),
    )
  const size = () => formatFileSize(props.model.fileBytes, language.locale())
  const engineSize = () => formatFileSize(props.model.bytes, language.locale())
  const move = createModelMove(() => props.model, props.run)
  // The dialog asks about this model, by its key: what it names is what goes, whatever the list does meanwhile.
  const remove = () => {
    const { key, label, ownFiles } = props.model
    const run = props.run
    dialog.show(() => (
      <RemoveModelDialog
        label={label}
        size={size()}
        inUse={props.inUse || props.loading}
        ownFiles={ownFiles}
        onRemove={() => run(() => models()?.remove(key))}
      />
    ))
  }

  return (
    <Show
      when={props.download}
      fallback={
    <div class="settings-page-model" data-model-row={props.model.key} data-open={props.open ? "" : undefined}>
      <button
        type="button"
        class="settings-page-row settings-page-row--click"
        aria-expanded={props.open}
        onClick={props.onToggle}
      >
        <span class="settings-page-row-copy">
          <span class="settings-page-row-heading">
            <span data-slot="settings-v2-row-title">{props.model.label}</span>
            <Show when={props.model.recommended}>
              <Tag variant="accent" data-slot="settings-model-recommended">
                {language.t("settings.models.recommended")}
              </Tag>
            </Show>
            <Show when={props.isDefault}>
              <Tag variant="neutral">{language.t("settings.models.default.pill")}</Tag>
            </Show>
            <Show when={props.inUse}>
              <Tag variant="ready">{language.t("settings.models.inUse")}</Tag>
            </Show>
            <Show when={props.loading}>
              <Tag>{language.t("settings.models.loading")}</Tag>
            </Show>
            <Show when={move.moving()}>
              <Tag variant="accent">{language.t("settings.move.label")}</Tag>
            </Show>
            {/* while a new choice is checked the verdict is the old one's: no badge until the app answers */}
            <Show when={!props.model.verdict.fits && !props.inUse && !props.busy}>
              <Tag variant="error" data-slot="settings-model-no-fit">
                {language.t("settings.models.other.noFit")}
              </Tag>
            </Show>
          </span>
          <Show when={props.model.about}>
            <span class="settings-page-row-line">{props.model.about}</span>
          </Show>
          <Show when={props.model.placedIn}>
            {(folder) => (
              <span class="settings-page-row-line" data-slot="settings-model-placed">
                <WithPaths text={language.t("settings.models.placedIn", { folder: folder() })} paths={[folder()]} />
              </span>
            )}
          </Show>
          <Show when={props.model.waitsEngine}>
            <span class="settings-page-row-line" data-slot="settings-model-waits-engine">
              {language.t("settings.models.waitsEngine")}
            </span>
          </Show>
        </span>
        <span class="settings-page-row-meta">
          <span class="settings-page-row-facts">{facts(props.model, language).join(" · ")}</span>
          <IconV2 name="chevron-down" class={props.open ? "rotate-180" : ""} />
        </span>
      </button>

      <Show when={engineMissing()}>
        <div class="settings-page-row" data-slot="settings-model-engine-missing">
          <div class="settings-page-row-copy">
            <span class="settings-page-row-line">{language.t("settings.models.engineMissing")}</span>
            <Show when={!props.model.verdict.fits}>
              <span class="settings-page-row-line" data-slot="settings-model-reason">
                {props.model.verdict.reason}
              </span>
            </Show>
          </div>
          <Show when={props.model.verdict.fits}>
            <div class="settings-page-row-meta">
              <ButtonV2
                variant="neutral"
                disabled={!models() || props.busy}
                onClick={() => void props.run(() => models()?.download([props.model.key]))}
                data-action="settings-model-download"
              >
                {language.t("settings.models.download.engine", { size: engineSize() })}
              </ButtonV2>
            </div>
          </Show>
        </div>
      </Show>

      <ModelMoveStatus move={move} busy={props.busy} />

      <Show when={props.open}>
        <div class="settings-page-detail" data-slot="settings-model-detail">
          <Show when={props.remote}>
            <p class="settings-page-note" data-slot="settings-model-remote">
              {language.t("settings.models.remote")}
            </p>
          </Show>
          <Show when={!props.remote}>
            <WhereField
              model={props.model}
              gpus={props.gpus}
              disabled={!models()}
              busy={props.busy}
              choose={choose}
            />

            <ContextField model={props.model} disabled={!models() || props.busy} checking={props.busy} choose={choose} />

            <StyleField
              model={props.model}
              disabled={!models() || props.busy}
              choose={choose}
              showValues={props.showValues}
              onShowValues={props.onShowValues}
            />

            <Show when={props.model.limits.reasoning.length}>
              <div class="settings-page-field">
                <b data-slot="settings-field-title">{language.t("settings.models.reasoning.title")}</b>
                <SegmentedControlV2
                  value={reasoningOf(props.model).shown}
                  disabled={!models() || props.busy}
                  onChange={(value) => {
                    if (value) void choose({ reasoning: value })
                  }}
                  data-action="settings-model-reasoning"
                  aria-label={language.t("settings.models.reasoning.title")}
                >
                  <For each={props.model.limits.reasoning}>
                    {(level) => (
                      <SegmentedControlItemV2 value={level}>
                        {language.t(REASONING_LABELS[level as keyof typeof REASONING_LABELS])}
                      </SegmentedControlItemV2>
                    )}
                  </For>
                </SegmentedControlV2>
                <small>{language.t("settings.models.reasoning.description")}</small>
              </div>
            </Show>
          </Show>

          <HarnessField model={props.model} disabled={!models() || props.busy} choose={choose} />

          <div class="settings-page-actions">
            <Show when={!props.isDefault}>
              <ButtonV2
                variant="neutral"
                disabled={!models() || props.busy}
                onClick={props.onDefault}
                data-action="settings-model-default"
                data-found-title={language.t("settings.models.default.action")}
              >
                {language.t("settings.models.default.action")}
              </ButtonV2>
            </Show>
            <ModelMoveActions move={move} busy={props.busy} />
            <ModelMoveBack move={move} busy={props.busy} placed={!!props.model.placedIn} />
            <ButtonV2
              variant="danger"
              disabled={!models() || props.busy}
              onClick={remove}
              data-action="settings-model-remove"
              data-found-title={props.model.ownFiles.length ? undefined : language.t("settings.models.remove.search")}
            >
              {removeLines({ ...props.model, size: size() }, language.t).action}
            </ButtonV2>
          </div>
          <Show when={props.error}>
            {(message) => (
              <p class="settings-page-error" role="alert">
                {message()}
              </p>
            )}
          </Show>
        </div>
      </Show>
    </div>
      }
    >
      {(download) => (
        <ArrivingModel
          download={download()}
          title={props.model.label}
          installing
          busy={props.busy}
          error={props.error}
          run={props.run}
        />
      )}
    </Show>
  )
}

/**
 * A download with its progress and its buttons. In «Arriving», under the name of what it brings; in the row of the model
 * it is for (`title`), in the place the row had, with the progress along its lower edge: the row keeps its height.
 */
const ArrivingModel: Component<RowProps & { download: Download; title?: string; installing?: boolean }> = (props) => {
  const language = useLanguage()
  const models = () => window.__MANGO_DESKTOP__?.models
  const share = () => (props.download.total ? Math.min(100, (props.download.done / props.download.total) * 100) : 0)
  const key = () => props.download.model
  return (
    <div
      class="settings-page-row"
      data-download-row={key()}
      data-model-row={props.title ? key() : undefined}
      data-in-list={props.title ? "" : undefined}
      data-state={props.download.state}
    >
      <div class="settings-page-row-copy">
        <span data-slot="settings-v2-row-title">{props.title ?? props.download.label}</span>
        <span class="settings-page-row-line" data-tone={props.download.state === "failed" ? "danger" : undefined}>
          {downloadLine(props.download, language, props.installing)}
        </span>
        <ProgressBarV2 class="settings-page-progress" value={share()} label={props.download.label} />
        <Show when={props.error}>
          {(message) => (
            <p class="settings-page-error" role="alert">
              {message()}
            </p>
          )}
        </Show>
      </div>
      <div class="settings-page-row-meta">
        <Show
          when={props.download.state === "active" || props.download.state === "waiting"}
          fallback={
            <ButtonV2
              variant="neutral"
              disabled={!models() || props.busy}
              onClick={() => void props.run(() => models()?.resume(key()))}
              data-action="settings-download-resume"
            >
              {language.t(
                props.download.state === "failed"
                  ? "settings.models.download.retry"
                  : "settings.models.download.resume",
              )}
            </ButtonV2>
          }
        >
          <ButtonV2
            variant="neutral"
            disabled={!models() || props.busy}
            onClick={() => void props.run(() => models()?.pause(key()))}
            data-action="settings-download-pause"
          >
            {language.t("settings.models.download.pause")}
          </ButtonV2>
        </Show>
        <ButtonV2
          variant="ghost"
          disabled={!models() || props.busy}
          onClick={() => void props.run(() => models()?.cancel(key()))}
          data-action="settings-download-cancel"
          title={language.t("settings.models.download.cancelHint")}
        >
          {language.t("settings.models.download.cancel")}
        </ButtonV2>
      </div>
    </div>
  )
}

const CatalogModel: Component<RowProps & { model: CatalogEntry; download?: Download }> = (props) => {
  const language = useLanguage()
  const bridge = () => window.__MANGO_DESKTOP__
  const fits = () => props.model.verdict.fits
  // the pill says the state; where it runs is a line beside it that wraps, as in the rows of the models on the computer
  const where = () => {
    const at = props.model.verdict.where
    if (!at) return props.model.verdict.reason
    return [cardsText(at, language), contextLabel(at.context), props.model.verdict.estimated && language.t("settings.models.estimated")]
      .filter(Boolean)
      .join(" · ")
  }
  return (
    <Show
      when={props.download}
      fallback={
        <div class="settings-page-row" data-model-row={props.model.key}>
          <div class="settings-page-row-copy">
            <span data-slot="settings-v2-row-title">{props.model.label}</span>
            <Show when={props.model.about}>
              <span class="settings-page-row-line">{props.model.about}</span>
            </Show>
            <Show when={!fits()}>
              <span class="settings-page-row-line" data-slot="settings-model-reason">
                {props.model.verdict.reason}
              </span>
            </Show>
            <Show when={props.error}>
              {(message) => (
                <p class="settings-page-error" role="alert">
                  {message()}
                </p>
              )}
            </Show>
          </div>
          <div class="settings-page-row-meta">
            <Show when={props.model.recommended}>
              <Tag variant="accent" data-slot="settings-model-recommended">
                {language.t("settings.models.recommended")}
              </Tag>
            </Show>
            <Show
              when={fits()}
              fallback={
                <Tag variant="error" data-slot="settings-model-no-fit">
                  {language.t("settings.models.other.noFit")}
                </Tag>
              }
            >
              <Tag variant="ready">{language.t("settings.models.fits")}</Tag>
              <span class="settings-page-row-facts" data-slot="settings-model-where">
                {where()}
              </span>
            </Show>
            <Show when={props.model.user}>
              <ButtonV2
                variant="danger"
                disabled={!bridge()?.otherModels || props.busy}
                onClick={() => void props.run(() => bridge()?.otherModels?.remove(props.model.key))}
                data-action="settings-model-forget"
              >
                {language.t("settings.models.forget")}
              </ButtonV2>
            </Show>
            <Show when={fits()}>
              <ButtonV2
                variant="neutral"
                disabled={!bridge()?.models || props.busy}
                onClick={() => void props.run(() => bridge()?.models?.download([props.model.key]))}
                data-action="settings-model-download"
              >
                {language.t("settings.models.download.action", { size: formatFileSize(props.model.bytes, language.locale()) })}
              </ButtonV2>
            </Show>
          </div>
        </div>
      }
    >
      {(download) => (
        <ArrivingModel
          download={download()}
          title={props.model.label}
          busy={props.busy}
          error={props.error}
          run={props.run}
        />
      )}
    </Show>
  )
}
