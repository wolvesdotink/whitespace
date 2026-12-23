// The web build's push: the browser's subscription and the worker that
// shows the notification (`public/push-worker.js`).

import { NO_PUSH, type PushPlatform } from "./push";

const WORKER = "/push-worker.js";

/**
 * Only WebKit has `standalone`. A Mac has it too, and no touch screen. A page
 * without HTTPS gets no pushes on the home screen either.
 */
const inTabOfIos = () =>
  window.isSecureContext &&
  "standalone" in navigator &&
  navigator.standalone === false &&
  navigator.maxTouchPoints > 0;

export function webPush(): PushPlatform {
  // Missing on a page without HTTPS, in some private windows, and on an
  // iPhone or iPad outside a web app on the home screen.
  if (!("serviceWorker" in navigator && "PushManager" in window && "Notification" in window)) {
    return { ...NO_PUSH, permission: async () => (inTabOfIos() ? "home_screen" : "unsupported") };
  }
  return {
    kind: "web",
    permission: async () => Notification.permission,
    ask: async () => (await Notification.requestPermission()) === "granted",
    subscribe: async (key, words) => {
      // The worker takes its words from its address, since it has no
      // catalogue. Another language replaces it and keeps the subscription.
      await navigator.serviceWorker.register(`${WORKER}?${new URLSearchParams(words)}`);
      const { pushManager } = await navigator.serviceWorker.ready;
      const subscribe = () =>
        pushManager.subscribe({ userVisibleOnly: true, applicationServerKey: key });
      try {
        // Resolves the subscription the browser has, if it is for this key.
        return (await subscribe()).endpoint;
      } catch (error: unknown) {
        const other = await pushManager.getSubscription();
        if (other === null) throw error;
        await other.unsubscribe();
        return (await subscribe()).endpoint;
      }
    },
    end: async () => {
      const registration = await navigator.serviceWorker.getRegistration(WORKER);
      try {
        await (await registration?.pushManager.getSubscription())?.unsubscribe();
      } finally {
        // A later account in this browser would take them for its own.
        for (const shown of (await registration?.getNotifications()) ?? []) shown.close();
      }
    },
    listen: (onMessage) => {
      const handler = ({ data }: MessageEvent<unknown>) => {
        if (data === "open_devices" || data === "subscription_changed") onMessage(data);
      };
      navigator.serviceWorker.addEventListener("message", handler);
      return () => navigator.serviceWorker.removeEventListener("message", handler);
    },
  };
}
