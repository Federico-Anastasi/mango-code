import { ServerConnection } from "@/context/server"
import type { Platform } from "@/context/platform"

/** `bridge`: the web UI runs in the Mango Code desktop app and has its native picker. */
export function directoryPickerKind(platform: Platform["platform"], server: ServerConnection.Any, bridge = false) {
  if ((platform === "desktop" || bridge) && ServerConnection.local(server)) return "native" as const
  return "server" as const
}

/** The folder a native picker opens in: the one asked for, otherwise where the projects are; left alone it opens where another picker was last (a models folder). */
export async function pickerStart(directory: string | undefined, projects?: () => Promise<string>) {
  return directory ?? (await projects?.().catch(() => undefined))
}
