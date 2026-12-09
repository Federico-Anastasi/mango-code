import { describe, expect, test } from "bun:test"
import { createRequestAlerts } from "./notification-request"

const alerts = (switches: { permissions?: boolean; sound?: boolean; agent?: boolean } = {}) => {
  const told: string[] = []
  const clock = { now: 1000 }
  const ask = createRequestAlerts({
    settings: {
      notifications: { permissions: () => switches.permissions ?? true, agent: () => switches.agent ?? true },
      sounds: { permissionsEnabled: () => switches.sound ?? true, permissions: () => "bell" },
    },
    play: (id) => told.push(`sound ${id}`),
    notify: (type, directory, sessionID) => told.push(`${type} ${directory} ${sessionID}`),
    now: () => clock.now,
  })
  return { told, clock, ask }
}

describe("a request the agent waits on", () => {
  test("a permission rings and notifies, as the settings say", () => {
    const { told, ask } = alerts()
    ask("permission.asked", "C:/work", "ses_1")
    expect(told).toEqual(["sound bell", "permission.asked C:/work ses_1"])
  })

  test("a question notifies with the switch of the agent", () => {
    const { told, ask } = alerts()
    ask("question.asked", "C:/work", "ses_1")
    expect(told).toEqual(["question.asked C:/work ses_1"])
  })

  test("what is switched off stays quiet", () => {
    const { told, ask } = alerts({ permissions: false, sound: false, agent: false })
    ask("permission.asked", "C:/work", "ses_1")
    ask("question.asked", "C:/work", "ses_2")
    expect(told).toEqual([])
  })

  test("a conversation that asks again within five seconds is not announced twice", () => {
    const { told, clock, ask } = alerts({ sound: false })
    ask("question.asked", "C:/work", "ses_1")
    clock.now += 4000
    ask("question.asked", "C:/work", "ses_1")
    ask("question.asked", "C:/work", "ses_2")
    clock.now += 2000
    ask("question.asked", "C:/work", "ses_1")
    expect(told).toEqual([
      "question.asked C:/work ses_1",
      "question.asked C:/work ses_2",
      "question.asked C:/work ses_1",
    ])
  })
})
