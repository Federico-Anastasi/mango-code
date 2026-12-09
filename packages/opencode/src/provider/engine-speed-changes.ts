// mango-code: whoever changes what the engine speed route tells (a chunk with timings, a request queued or ended) says so
// here, and the one that announces the speed to the interfaces (server/shared/engine-speed.ts) is told.
const listeners = new Set<() => void>()

export function speedChanged() {
  listeners.forEach((listener) => listener())
}

const EVERY_MS = 250

/**
 * Tells `emit` what `compute` says after each change: at once when it changes after a quiet time, and at the end of each 250 ms
 * in which it changed again. Returns what stops it.
 */
export function announceSpeed(compute: () => Promise<unknown>, emit: (snapshot: unknown) => void) {
  let pending = false
  let timer: ReturnType<typeof setTimeout> | undefined
  // looks overlap when one waits for the manager: only the newest that answered is told, and one that fails tells nothing
  let asked = 0
  let toldUpTo = 0
  const send = () => {
    pending = false
    timer = setTimeout(() => {
      timer = undefined
      if (pending) send()
    }, EVERY_MS)
    const look = ++asked
    // the executor runs now: the look starts at once, and one that throws is a refusal like one that fails later
    new Promise((resolve) => resolve(compute())).then(
      (snapshot) => {
        if (look < toldUpTo) return
        toldUpTo = look
        emit(snapshot)
      },
      (cause: unknown) => console.error("the speed of the engine could not be looked at", cause),
    )
  }
  const changed = () => {
    pending = true
    if (!timer) send()
  }
  listeners.add(changed)
  return () => {
    listeners.delete(changed)
    clearTimeout(timer)
  }
}
