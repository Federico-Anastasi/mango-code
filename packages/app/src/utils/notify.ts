import type { Platform } from "@/context/platform"

/**
 * The notification for an answer or a question the user is not looking at. Inside the desktop app it is a notification of
 * Windows made by the app, with the app's name and icon; in a browser, the page's own `Notification`.
 */
export const notify: Platform["notify"] = async (title, description, onClick) => {
  const inView = () => document.visibilityState === "visible" && document.hasFocus()
  const desktop = window.__MANGO_DESKTOP__

  if (desktop?.notify) {
    if (inView()) return
    await desktop.notify(title, description ?? "", onClick).catch((cause: unknown) => console.error("notification not shown", cause))
    return
  }

  if (!("Notification" in window)) return

  const permission =
    Notification.permission === "default"
      ? await Notification.requestPermission().catch(() => "denied")
      : Notification.permission

  if (permission !== "granted") return
  if (inView()) return

  const notification = new Notification(title, {
    body: description ?? "",
    icon: "/favicon-96x96-v3.png",
  })

  notification.onclick = () => {
    window.focus()
    onClick?.()
    notification.close()
  }
}
