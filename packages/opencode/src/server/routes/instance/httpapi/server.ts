import { Config as EffectConfig, Context, Effect, Layer } from "effect"
import { HttpApiBuilder, OpenApi } from "effect/unstable/httpapi"
import { HttpMiddleware, HttpRouter, HttpServer, HttpServerResponse } from "effect/unstable/http"
import * as Socket from "effect/unstable/socket/Socket"
import { FSUtil } from "@opencode-ai/core/fs-util"
import * as Observability from "@opencode-ai/core/observability"
import { Agent } from "@/agent/agent"
import { Auth } from "@/auth"
import { BackgroundJob } from "@/background/job"
import { Command } from "@/command"
import { Config } from "@/config/config"
import { Workspace } from "@/control-plane/workspace"
import { Env } from "@/env"
import { EventV2Bridge } from "@/event-v2-bridge"
import { Format } from "@/format"
import { Git } from "@/git"
import { MCP } from "@/mcp"
import { McpAuth } from "@/mcp/auth"
import { Permission } from "@/permission"
import { Plugin } from "@/plugin"
import { PluginPtyEnvironment } from "@/plugin/pty-environment"
import { InstanceStore } from "@/project/instance-store"
import { Project } from "@/project/project"
import { Vcs } from "@/project/vcs"
import { ProviderAuth } from "@/provider/auth"
import { Provider } from "@/provider/provider"
import { Question } from "@/question"
import { SessionCompaction } from "@/session/compaction"
import { Instruction } from "@/session/instruction"
import { LLM } from "@/session/llm"
import { SessionProcessor } from "@/session/processor"
import { SessionPrompt } from "@/session/prompt"
import { SessionRevert } from "@/session/revert"
import { SessionRunState } from "@/session/run-state"
import { Session } from "@/session/session"
import { SessionStatus } from "@/session/status"
import { SessionSummary } from "@/session/summary"
import { Todo } from "@/session/todo"
import { SessionShare } from "@/share/session"
import { Skill } from "@/skill"
import { Discovery } from "@/skill/discovery"
import { FileBackup } from "@/file-backup"
import { Storage } from "@/storage/storage"
import { ToolRegistry } from "@/tool/registry"
import { Truncate } from "@/tool/truncate"
import { Worktree } from "@/worktree"
import { RuntimeFlags } from "@/effect/runtime-flags"
import { MoveSession } from "@opencode-ai/core/control-plane/move-session"
import { Database } from "@opencode-ai/core/database/database"
import { AppNodeBuilderV1 } from "@/effect/app-node-builder-v1"
import { LayerNode } from "@opencode-ai/core/effect/layer-node"
import { httpClient } from "@opencode-ai/core/effect/app-node-platform"
import { EventV2 } from "@opencode-ai/core/event"
import { ModelsDev } from "@opencode-ai/core/models-dev"
import { Npm } from "@opencode-ai/core/npm"
import { PermissionSaved } from "@opencode-ai/core/permission/saved"
import { ProjectV2 } from "@opencode-ai/core/project"
import { ProjectCopy } from "@opencode-ai/core/project/copy"
import { PtyTicket } from "@opencode-ai/core/pty/ticket"
import { Ripgrep } from "@opencode-ai/core/ripgrep"
import { SessionProjector } from "@opencode-ai/core/session/projector"
import { SessionV2 } from "@opencode-ai/core/session"
import { SessionExecution } from "@opencode-ai/core/session/execution"
import * as SessionExecutionLocal from "@opencode-ai/core/session/execution/local"
import { lazy } from "@/util/lazy"
import { CorsConfig, isAllowedCorsOrigin, type CorsOptions } from "@opencode-ai/server/cors"
import { serveUIEffect } from "@/server/shared/ui"
import {
  VOICE_LIVE_END_PATH,
  VOICE_LIVE_PCM_PATH,
  VOICE_LIVE_START_PATH,
  voiceLiveEffect,
} from "@/server/shared/voice"
import { ENGINE_SPEED_PATH, announceEngineSpeed, engineSpeedEffect } from "@/server/shared/engine-speed"
import { SESSION_WORK_PATH, sessionWorkEffect } from "@/server/shared/session-work"
import { FOLDERS_PATH, foldersEffect } from "@/server/shared/mango-folders"
import { PROJECT_SERVERS_PATH, projectServersEffect } from "@/server/shared/mango-project-servers"
import { SETTINGS_PATH, settingsEffect } from "@/server/shared/mango-settings"
import { HARNESS_PATH, harnessEffect } from "@/server/shared/mango-harness"
import { LANGUAGE_PATH, languageEffect } from "@/server/shared/mango-language"
import { FOLDER_PATH, projectFolderEffect } from "@/server/shared/mango-project-folder"
import { CONTROL_ROUTES, controlEffect } from "@/server/shared/mango-control"
import { startMangoStateFeed } from "@/server/shared/mango-state-feed"
import { REWRITE_PATH, rewriteEffect } from "@/server/shared/mango-image-rewrite"
import { QUIET_PATH, RELOAD_PATH, makeReload } from "@/server/shared/mango-reload"
import { TEAM_STOP_PATH, teamStopEffect } from "@/server/shared/mango-team"
import { PROCESSES_PATH, PROCESSES_STOP_PATH, processesEffect, processesStopEffect } from "@/server/shared/mango-processes"
import { ServerAuth } from "@/server/auth"
import { InstanceHttpApi, RootHttpApi } from "./api"
import { Api } from "@opencode-ai/server/api"
import { PublicApi } from "./public"
import {
  authorizationLayer,
  authorizationRouterMiddleware,
  ptyConnectAuthorizationLayer,
  serverAuthorizationLayer,
} from "./middleware/authorization"
import { EventApi } from "./groups/event"
import { PtyConnectApi } from "./groups/pty"
import { eventHandlers } from "./handlers/event"
import { configHandlers } from "./handlers/config"
import { controlHandlers } from "./handlers/control"
import { controlPlaneHandlers } from "./handlers/control-plane"
import { experimentalHandlers } from "./handlers/experimental"
import { fileHandlers } from "./handlers/file"
import { globalHandlers } from "./handlers/global"
import { instanceHandlers } from "./handlers/instance"
import { mcpHandlers } from "./handlers/mcp"
import { permissionHandlers } from "./handlers/permission"
import { projectHandlers } from "./handlers/project"
import { projectCopyHandlers } from "./handlers/project-copy"
import { providerHandlers } from "./handlers/provider"
import { ptyConnectHandlers, ptyHandlers } from "./handlers/pty"
import { questionHandlers } from "./handlers/question"
import { sessionHandlers } from "./handlers/session"
import { syncHandlers } from "./handlers/sync"
import { handlers } from "@opencode-ai/server/handlers"
import { buildLocationServiceMap, LocationServiceMap } from "@opencode-ai/core/location-services"
import { layer as locationLayer } from "@opencode-ai/server/location"
import { sessionLocationLayer } from "@opencode-ai/server/middleware/session-location"
import { PtyEnvironment } from "@opencode-ai/server/pty-environment"
import { schemaErrorLayer as v2SchemaErrorLayer } from "@opencode-ai/server/middleware/schema-error"
import { workspaceHandlers } from "./handlers/workspace"
import { instanceContextLayer } from "./middleware/instance-context"
import { workspaceRoutingLayer } from "./middleware/workspace-routing"
import { disposeMiddleware } from "./lifecycle"
import { memoMap } from "@opencode-ai/core/effect/memo-map"
import { compressionLayer } from "./middleware/compression"
import { corsVaryFix } from "./middleware/cors-vary"
import { originGuard } from "./middleware/origin-guard"
import { errorLayer } from "./middleware/error"
import { fenceLayer } from "./middleware/fence"
import { schemaErrorLayer } from "./middleware/schema-error"

export const context = Context.makeUnsafe<unknown>(new Map())

const cors = (corsOptions?: CorsOptions) =>
  HttpRouter.middleware(
    HttpMiddleware.cors({
      allowedOrigins: (origin) => isAllowedCorsOrigin(origin, corsOptions),
      maxAge: 86_400,
    }),
    { global: true },
  )

// Route tree:
// - rootApiRoutes: typed /global/* and control routes; auth is declared by RootHttpApi.
// - eventApiRoutes: typed SSE route with instance routing context and its existing API contract.
// - ptyConnectApiRoutes: typed WebSocket upgrade route with ticket-aware auth.
// - instanceApiRoutes: remaining typed instance routes.
// - uiRoute: raw catch-all fallback; auth is router middleware so public static assets can bypass it.
const authOnlyRouterLayer = authorizationRouterMiddleware.layer.pipe(Layer.provide(ServerAuth.Config.layer))
const httpApiAuthLayer = authorizationLayer.pipe(Layer.provide(ServerAuth.Config.layer))
const ptyConnectHttpApiAuthLayer = ptyConnectAuthorizationLayer.pipe(Layer.provide(ServerAuth.Config.layer))
const serverHttpApiAuthLayer = serverAuthorizationLayer.pipe(Layer.provide(ServerAuth.Config.layer))
const workspaceRoutingLive = workspaceRoutingLayer.pipe(Layer.provide(Socket.layerWebSocketConstructorGlobal))
const rootApiRoutes = HttpApiBuilder.layer(RootHttpApi).pipe(
  Layer.provide([controlHandlers, controlPlaneHandlers, globalHandlers]),
  Layer.provide(schemaErrorLayer),
  Layer.provide(httpApiAuthLayer),
)
const eventApiRoutes = HttpApiBuilder.layer(EventApi).pipe(
  Layer.provide(eventHandlers),
  Layer.provide([httpApiAuthLayer, workspaceRoutingLive, instanceContextLayer]),
)
const ptyConnectApiRoutes = HttpApiBuilder.layer(PtyConnectApi).pipe(
  Layer.provide(ptyConnectHandlers),
  Layer.provide([ptyConnectHttpApiAuthLayer, workspaceRoutingLive, instanceContextLayer]),
)
const instanceApiRoutes = HttpApiBuilder.layer(InstanceHttpApi).pipe(
  Layer.provide([
    configHandlers,
    experimentalHandlers,
    fileHandlers,
    instanceHandlers,
    mcpHandlers,
    projectHandlers,
    projectCopyHandlers,
    ptyHandlers,
    questionHandlers,
    permissionHandlers,
    providerHandlers,
    sessionHandlers,
    syncHandlers,
    workspaceHandlers,
  ]),
)

const instanceRoutes = instanceApiRoutes.pipe(
  Layer.provide([httpApiAuthLayer, workspaceRoutingLive, instanceContextLayer, schemaErrorLayer]),
)
const serverRoutes = HttpApiBuilder.layer(Api).pipe(
  Layer.provide(handlers),
  Layer.provide(PluginPtyEnvironment.layer),
  Layer.provide([serverHttpApiAuthLayer, v2SchemaErrorLayer]),
)

// `OpenApi.fromApi` is non-trivial; defer until /doc is actually hit so
// processes that never serve it (CLI, scripts) don't pay at module load.
// `HttpServerResponse.jsonUnsafe` runs JSON.stringify eagerly, so caching
// the response also caches the serialized body — every /doc request reuses
// the same Uint8Array instead of re-stringifying the spec.
const docResponse = lazy(() => HttpServerResponse.jsonUnsafe(OpenApi.fromApi(PublicApi)))

const docRoute = HttpRouter.use((router) => router.add("GET", "/doc", () => Effect.succeed(docResponse()))).pipe(
  Layer.provide(authOnlyRouterLayer),
)

// mango-code: dictation of the web UI (see shared/voice.ts). Outside the API declared as /doc:
// it is not an opencode endpoint, it is the forwarding to a local Mango Code service.
const voiceRoute = HttpRouter.use((router) =>
  Effect.gen(function* () {
    yield* router.add("POST", VOICE_LIVE_START_PATH, (request) => voiceLiveEffect("start", request))
    yield* router.add("POST", VOICE_LIVE_PCM_PATH, (request) => voiceLiveEffect("pcm", request))
    yield* router.add("POST", VOICE_LIVE_END_PATH, (request) => voiceLiveEffect("end", request))
  }),
).pipe(Layer.provide(authOnlyRouterLayer))

// mango-code: live engine speed (see shared/engine-speed.ts).
const engineSpeedRoute = HttpRouter.use((router) =>
  Effect.gen(function* () {
    const database = yield* Database.Service
    yield* router.add("GET", ENGINE_SPEED_PATH, () => engineSpeedEffect(database))
    yield* Effect.acquireRelease(
      Effect.sync(() => announceEngineSpeed(database)),
      (stop) => Effect.sync(stop),
    )
  }),
).pipe(Layer.provide(authOnlyRouterLayer))

// mango-code: the app's announcements of the model state, on the event stream (see shared/mango-state-feed.ts).
const stateFeedLayer = Layer.effectDiscard(
  Effect.acquireRelease(
    Effect.sync(() => startMangoStateFeed()),
    (stop) => Effect.sync(stop),
  ),
)

// mango-code: model working time per step (see shared/session-work.ts).
const sessionWorkRoute = HttpRouter.use((router) =>
  Effect.gen(function* () {
    // The service is taken here, when the route is built: inside the handler it is not available.
    const database = yield* Database.Service
    yield* router.add("GET", SESSION_WORK_PATH, (request) => sessionWorkEffect(request, database))
  }),
).pipe(Layer.provide(authOnlyRouterLayer))

// mango-code: extra folders for the context of a working folder (see shared/mango-folders.ts).
const foldersRoute = HttpRouter.use((router) =>
  Effect.gen(function* () {
    yield* router.add("GET", FOLDERS_PATH, (request) => foldersEffect(request))
    yield* router.add("PUT", FOLDERS_PATH, (request) => foldersEffect(request))
  }),
).pipe(Layer.provide(authOnlyRouterLayer))

// mango-code: what goes into the prompt, read and changed by the settings page (see shared/mango-settings.ts).
const settingsRoute = HttpRouter.use((router) =>
  Effect.gen(function* () {
    const store = yield* InstanceStore.Service
    const prompt = yield* SessionPrompt.Service
    yield* router.add("GET", SETTINGS_PATH, (request) => settingsEffect(request, store, prompt))
    yield* router.add("PUT", SETTINGS_PATH, (request) => settingsEffect(request, store, prompt))
  }),
).pipe(Layer.provide(authOnlyRouterLayer))

// mango-code: the MCP servers of a project, which start once the user allowed them (see shared/mango-project-servers.ts).
const projectServersRoute = HttpRouter.use((router) =>
  Effect.gen(function* () {
    const store = yield* InstanceStore.Service
    const { afterTheAnswers } = yield* makeReload
    yield* router.add("GET", PROJECT_SERVERS_PATH, (request) => projectServersEffect(request, store, afterTheAnswers))
    yield* router.add("POST", PROJECT_SERVERS_PATH, (request) => projectServersEffect(request, store, afterTheAnswers))
  }),
).pipe(Layer.provide(authOnlyRouterLayer))

// mango-code: the harnesses of the settings page (see shared/mango-harness.ts).
const harnessRoute = HttpRouter.use((router) =>
  Effect.gen(function* () {
    for (const method of ["GET", "POST", "PUT", "DELETE"] as const)
      yield* router.add(method, HARNESS_PATH, (request) => harnessEffect(request))
  }),
).pipe(Layer.provide(authOnlyRouterLayer))

// mango-code: the language shared with the app and the terminal (see shared/mango-language.ts).
const languageRoute = HttpRouter.use((router) =>
  Effect.gen(function* () {
    yield* router.add("GET", LANGUAGE_PATH, (request) => languageEffect(request))
    yield* router.add("PUT", LANGUAGE_PATH, (request) => languageEffect(request))
  }),
).pipe(Layer.provide(authOnlyRouterLayer))

// mango-code: what the web UI asks before it makes a project of a folder (see shared/mango-project-folder.ts).
const projectFolderRoute = HttpRouter.use((router) =>
  Effect.gen(function* () {
    yield* router.add("GET", FOLDER_PATH, (request) => projectFolderEffect(request))
    yield* router.add("POST", FOLDER_PATH, (request) => projectFolderEffect(request))
  }),
).pipe(Layer.provide(authOnlyRouterLayer))

// mango-code: the model, the models, the computer and the pictures, from the app's control server (see
// shared/mango-control.ts).
const controlRoute = HttpRouter.use((router) =>
  Effect.forEach(CONTROL_ROUTES, (route) => router.add(route.method, route.path, controlEffect)),
).pipe(Layer.provide(authOnlyRouterLayer))

// mango-code: a request for a picture turned into the description for the image model (see
// shared/mango-image-rewrite.ts).
const imageRewriteRoute = HttpRouter.use((router) =>
  Effect.gen(function* () {
    const store = yield* InstanceStore.Service
    const provider = yield* Provider.Service
    const llm = yield* LLM.Service
    yield* router.add("POST", REWRITE_PATH, (request) => rewriteEffect(request, store, provider, llm))
  }),
).pipe(Layer.provide(authOnlyRouterLayer))

// mango-code: the configuration read again when the app rewrote it, and the wait before a restart (see
// shared/mango-reload.ts).
const reloadRoute = HttpRouter.use((router) =>
  Effect.gen(function* () {
    const { reload, quiet } = yield* makeReload
    yield* router.add("POST", RELOAD_PATH, () => reload)
    yield* router.add("POST", QUIET_PATH, () => quiet)
  }),
).pipe(Layer.provide(authOnlyRouterLayer))

// mango-code: the Team's stop (see shared/mango-team.ts).
const teamRoute = HttpRouter.use((router) =>
  Effect.gen(function* () {
    yield* router.add("POST", TEAM_STOP_PATH, (request) => teamStopEffect(request))
  }),
).pipe(Layer.provide(authOnlyRouterLayer))

// mango-code: the programs the shell left running in a conversation (see shared/mango-processes.ts).
const processesRoute = HttpRouter.use((router) =>
  Effect.gen(function* () {
    yield* router.add("GET", PROCESSES_PATH, (request) => processesEffect(request))
    yield* router.add("POST", PROCESSES_STOP_PATH, (request) => processesStopEffect(request))
  }),
).pipe(Layer.provide(authOnlyRouterLayer))

const uiRoute = HttpRouter.use((router) =>
  Effect.gen(function* () {
    const fs = yield* FSUtil.Service
    const flags = yield* RuntimeFlags.Service
    yield* router.add("*", "/*", (request) =>
      serveUIEffect(request, { fs, disableEmbeddedWebUi: flags.disableEmbeddedWebUi }),
    )
  }),
).pipe(Layer.provide(authOnlyRouterLayer))

type RouteRequirements =
  | HttpRouter.HttpRouter
  | HttpRouter.Request<"Error", unknown>
  | HttpRouter.Request<"GlobalError", unknown>
  | HttpRouter.Request<"Requires", unknown>
  | HttpRouter.Request<"GlobalRequires", never>

const app = LayerNode.group([
  Npm.node,
  FSUtil.node,
  Database.node,
  Auth.node,
  Config.node,
  Env.node,
  Git.node,
  Ripgrep.node,
  Storage.node,
  FileBackup.node,
  Plugin.node,
  ModelsDev.node,
  Provider.node,
  ProviderAuth.node,
  Agent.node,
  Skill.node,
  Discovery.node,
  Question.node,
  Permission.node,
  PermissionSaved.node,
  Todo.node,
  Session.node,
  SessionProjector.node,
  SessionStatus.node,
  BackgroundJob.node,
  RuntimeFlags.node,
  EventV2Bridge.node,
  SessionRunState.node,
  SessionProcessor.node,
  SessionCompaction.node,
  SessionRevert.node,
  SessionSummary.node,
  SessionPrompt.node,
  Instruction.node,
  LLM.node,
  MCP.node,
  McpAuth.node,
  Command.node,
  Truncate.node,
  ToolRegistry.node,
  Format.node,
  Project.node,
  Vcs.node,
  Workspace.node,
  Worktree.node,
  SessionShare.node,
  InstanceStore.node,
  httpClient,
  EventV2.node,
  ProjectV2.node,
  ProjectCopy.node,
  PtyTicket.node,
])

export function createRoutes(
  corsOptions?: CorsOptions,
): Layer.Layer<never, EffectConfig.ConfigError, RouteRequirements> {
  const locationServiceMapV2 = buildLocationServiceMap()

  return Layer.mergeAll(
    rootApiRoutes,
    eventApiRoutes,
    ptyConnectApiRoutes,
    instanceRoutes,
    serverRoutes,
    docRoute,
    voiceRoute,
    engineSpeedRoute,
    stateFeedLayer,
    sessionWorkRoute,
    foldersRoute,
    settingsRoute,
    projectServersRoute,
    harnessRoute,
    languageRoute,
    projectFolderRoute,
    imageRewriteRoute,
    controlRoute,
    reloadRoute,
    teamRoute,
    processesRoute,
    uiRoute,
  ).pipe(
    Layer.provide([
      errorLayer,
      compressionLayer,
      corsVaryFix,
      fenceLayer,
      cors(corsOptions),
      originGuard.pipe(Layer.provide(ServerAuth.Config.layer)),
      AppNodeBuilderV1.build(MoveSession.node, [[LocationServiceMap.node, locationServiceMapV2]]),
      HttpServer.layerServices,
    ]),
    Layer.provide(Layer.succeed(CorsConfig)(corsOptions)),
    Layer.provide(sessionLocationLayer),
    Layer.provide(locationLayer),
    Layer.provide(PtyEnvironment.layer),
    Layer.provide(
      AppNodeBuilderV1.build(SessionV2.node, [
        [LocationServiceMap.node, locationServiceMapV2],
        [SessionExecution.node, SessionExecutionLocal.node],
      ]),
    ),
    Layer.provide(locationServiceMapV2),

    Layer.provide(AppNodeBuilderV1.build(app)),
    // Must stay last: layers provided later in this pipe build beneath earlier ones,
    // so Observability must come after every service graph. Otherwise eagerly forked
    // fibers (e.g. the ModelsDev background refresh) capture Effect's default stdout
    // logger and write over the terminal output.
    Layer.provideMerge(Observability.layer),
  )
}

export const routes = createRoutes()

export const webHandler = lazy(() =>
  HttpRouter.toWebHandler(routes, {
    disableLogger: true,
    memoMap,
    middleware: disposeMiddleware,
  }),
)

export * as HttpApiApp from "./server"
