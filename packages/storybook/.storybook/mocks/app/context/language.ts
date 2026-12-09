const dict: Record<string, string> = {
  "session.todo.title": "Todos",
  "session.todo.collapse": "Collapse todos",
  "session.todo.expand": "Expand todos",
  "session.revertDock.summary.one": "{{count}} rolled back message",
  "session.revertDock.summary.other": "{{count}} rolled back messages",
  "session.revertDock.collapse": "Collapse rolled back messages",
  "session.revertDock.expand": "Expand rolled back messages",
  "session.revertDock.restore": "Restore message",
  "prompt.loading": "Loading prompt...",
  "prompt.placeholder.normal": "Ask anything...",
  "prompt.placeholder.simple": "Ask anything...",
  "prompt.placeholder.shell": "Enter shell command... {{example}}",
  "prompt.placeholder.summarizeComment": "Summarize this comment",
  "prompt.placeholder.summarizeComments": "Summarize these comments",
  "dialog.model.select.title": "Select model",
  "dialog.provider.custom.label": "Custom OpenAI-compatible provider",
  "dialog.provider.search.placeholder": "Search providers",
  "dialog.provider.empty": "No providers found",
  "dialog.provider.group.popular": "Popular",
  "dialog.provider.group.other": "Other",
  "settings.providers.tag.custom": "Custom",
  "command.provider.connect": "Connect provider",
  "provider.connect.title": "Connect {{provider}}",
  "provider.connect.selectMethod": "Select login method for {{provider}}.",
  "provider.connect.method.apiKey": "API key",
  "provider.connect.apiKey.description":
    "Enter your {{provider}} API key to connect your account and use {{provider}} models in OpenCode.",
  "provider.connect.apiKey.label": "{{provider}} API key",
  "provider.connect.apiKey.placeholder": "API key",
  "provider.connect.apiKey.required": "API key is required",
  "provider.connect.oauth.code.visit.prefix": "Visit ",
  "provider.connect.oauth.code.visit.link": "this link",
  "provider.connect.oauth.code.visit.suffix":
    " to collect your authorization code to connect your account and use {{provider}} models in OpenCode.",
  "provider.connect.oauth.code.label": "{{method}} authorization code",
  "provider.connect.oauth.code.placeholder": "Authorization code",
  "provider.connect.oauth.code.required": "Authorization code is required",
  "provider.connect.oauth.code.invalid": "Invalid authorization code",
  "provider.connect.oauth.auto.visit.prefix": "Visit ",
  "provider.connect.oauth.auto.visit.link": "this link",
  "provider.connect.oauth.auto.visit.suffix":
    " and enter the code below to connect your account and use {{provider}} models in OpenCode.",
  "provider.connect.oauth.auto.confirmationCode": "Confirmation code",
  "provider.connect.status.inProgress": "Authorization in progress...",
  "provider.connect.status.waiting": "Waiting for authorization...",
  "provider.connect.status.failed": "Authorization failed: {{error}}",
  "provider.connect.toast.connected.title": "{{provider}} connected",
  "provider.connect.toast.connected.description": "{{provider}} models are now available to use.",
  "common.continue": "Continue",
  "model.tag.latest": "Latest",
  "model.input.text": "text",
  "model.input.image": "image",
  "model.input.audio": "audio",
  "model.input.video": "video",
  "model.input.pdf": "pdf",
  "model.tooltip.context.label": "Context",
  "model.tooltip.inputs": "Inputs",
  "model.tooltip.model": "Model",
  "model.tooltip.provider": "Provider",
  "model.tooltip.reasoning": "Reasoning",
  "model.tooltip.reasoning.allowed": "Allows reasoning",
  "model.tooltip.reasoning.none": "No reasoning",
  "common.close": "Close",
  "common.goBack": "Go back",
  "common.default": "Default",
  "command.agent.cycle": "Cycle agent",
  "command.model.choose": "Choose model",
}

const plurals = new Intl.PluralRules("en-US")

function render(template: string, params?: Record<string, unknown>) {
  if (!params) return template
  return template.replace(/\{\{([^}]+)\}\}/g, (_, key: string) => {
    const value = params[key.trim()]
    if (value === undefined || value === null) return ""
    // oxlint-disable-next-line no-base-to-string -- value is Record<string, unknown>, always coerced intentionally
    return String(value)
  })
}

export function useLanguage() {
  return {
    locale: () => "en" as const,
    intl: () => "en-US",
    t(key: string, params?: Record<string, unknown>) {
      return render(dict[key] ?? key, params)
    },
    plural(key: string, count: number, params?: Record<string, unknown>) {
      const value = dict[`${key}.${plurals.select(count)}`] ?? dict[`${key}.other`] ?? key
      return render(value, { ...params, count })
    },
  }
}
