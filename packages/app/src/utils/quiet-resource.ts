import type { Resource } from "solid-js"

/**
 * A resource read this way never suspends the page it is on, which would show nothing until the read is done: it is
 * undefined until it has first arrived, then what was read last. A read that gives nothing (it failed) leaves what
 * was shown as it was. The resource must be made with an `initialValue`.
 */
export function quiet<T>(resource: Resource<T>) {
  let kept: T | undefined
  return Object.defineProperties(() => (kept = resource.latest ?? kept), {
    loading: { get: () => resource.loading },
    error: { get: () => resource.error },
  }) as (() => T | undefined) & { readonly loading: boolean; readonly error: unknown }
}
