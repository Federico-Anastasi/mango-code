// A permission or a question the agent waits on: the sound and the system notification the settings ask for. A
// conversation that asks again within a few seconds is announced once.
export type RequestType = "permission.asked" | "question.asked"

const COOLDOWN_MS = 5000

export function createRequestAlerts(input: {
  settings: {
    notifications: { permissions: () => boolean; agent: () => boolean }
    sounds: { permissionsEnabled: () => boolean; permissions: () => string }
  }
  play: (sound: string) => void
  notify: (type: RequestType, directory: string, sessionID: string) => void
  now?: () => number
}) {
  const announced = new Map<string, number>()

  return (type: RequestType, directory: string, sessionID: string) => {
    const key = `${directory}:${sessionID}`
    const now = (input.now ?? Date.now)()
    if (now - (announced.get(key) ?? -COOLDOWN_MS) < COOLDOWN_MS) return
    announced.set(key, now)

    if (type === "question.asked") {
      if (input.settings.notifications.agent()) input.notify(type, directory, sessionID)
      return
    }
    if (input.settings.sounds.permissionsEnabled()) input.play(input.settings.sounds.permissions())
    if (input.settings.notifications.permissions()) input.notify(type, directory, sessionID)
  }
}
