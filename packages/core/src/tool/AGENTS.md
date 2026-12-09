# Core tools

This folder holds the core's one tool representation, how tools are registered, and how a call is settled. The agent's
own tools (the ones a model is offered today) are in `packages/opencode/src/tool`.

- `tool.ts` defines the opaque `Tool.make({ description, input, output, execute, toModelOutput })` value. Application
  tools and the built-ins use the same type; do not add a second executable entry type.
- `application-tools.ts` stores process-scoped registrations; `tools.ts` is the registration-only `Tools.Service` view
  that built-in layers use; `registry.ts` is Location-scoped: it overlays Location registrations over application ones,
  derives definitions, invokes tools and bounds the output.
- Built-in layers acquire every service they need (`PermissionV2.Service` included) when the layer is built, and the
  executor captures them. Translate only expected typed errors into `ToolFailure`; do not use `catchCause`, because
  interruption and defects must survive.
- Registrations are scoped: the latest active one with the same placement wins, closing one reveals the next, Location
  registrations win over application ones, and a call captures the effective tool once it starts settling.
- The registry does not authorize execution: definition filtering is catalog visibility, and the leaf tool owns
  resolution, permission and side-effect order.
- Built-ins return complete, validated output; `ToolRegistry.Materialization.settle` is the only place that bounds
  model output and owns managed retention paths. Producer capture limits (for example the shell's) are separate.
