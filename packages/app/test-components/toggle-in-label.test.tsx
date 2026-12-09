import { afterEach, describe, expect, test } from "bun:test"
import { createSignal, type Component } from "solid-js"
import { render } from "solid-js/web"
import { Checkbox } from "@opencode-ai/ui/checkbox"
import { Switch } from "@opencode-ai/ui/switch"
import { CheckboxV2 } from "@opencode-ai/ui/v2/checkbox-v2"
import { Switch as SwitchV2 } from "@opencode-ai/ui/v2/switch-v2"

let dispose: (() => void) | undefined
afterEach(() => {
  dispose?.()
  dispose = undefined
  document.body.replaceChildren()
})

type Toggle = Component<{ checked: boolean; onChange: (checked: boolean) => void }>

// A <label> around a toggle makes its text clickable. The browser also hands the label a click on the drawn control,
// which has already toggled: unless the control keeps that click, one press of the user is two changes.
describe.each([
  ["switch v2", (props) => <SwitchV2 {...props} />, "switch-control"],
  ["switch", (props) => <Switch {...props} />, "switch-control"],
  ["checkbox v2", (props) => <CheckboxV2 {...props} label="" />, "checkbox-v2-control"],
  ["checkbox", (props) => <Checkbox {...props} />, "checkbox-checkbox-control"],
] satisfies [string, Toggle, string][])("a %s inside a label", (_, Control, control) => {
  test("changes once for a click on the control and once for a click on the label's text", () => {
    const changes: boolean[] = []
    const host = document.createElement("div")
    document.body.append(host)
    dispose = render(() => {
      const [checked, setChecked] = createSignal(true)
      return (
        <label>
          <Control checked={checked()} onChange={(next) => (changes.push(next), setChecked(next))} />
          <span data-slot="name">Card A</span>
        </label>
      )
    }, host)
    host.querySelector<HTMLElement>(`[data-slot="${control}"]`)!.click()
    expect(changes).toEqual([false])
    expect(host.querySelector("input")!.checked).toBe(false)
    host.querySelector<HTMLElement>('[data-slot="name"]')!.click()
    expect(changes).toEqual([false, true])
    expect(host.querySelector("input")!.checked).toBe(true)
  })
})
