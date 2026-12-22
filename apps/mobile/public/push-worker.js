// The push worker of the web build (app README, "Being told of a sign-in").
// It shows one notification for a push that carries nothing, and leads to
// the list of devices. It has no `fetch` handler and no cache, and it holds
// nothing of the account. The page that registers it puts the words, in the
// person's language, into its address.

const words = new URL(self.location.href).searchParams;
const DEVICES = "/signed-in-devices";

const pages = () => self.clients.matchAll({ type: "window", includeUncontrolled: true });

self.addEventListener("install", () => {
  // It serves no page, so a new version has no old one to wait for.
  self.skipWaiting();
});

self.addEventListener("push", (event) => {
  event.waitUntil(
    self.registration.showNotification(words.get("title") ?? "", {
      body: words.get("body") ?? "",
      // A second one takes the place of the first, and is heard again.
      tag: "account",
      renotify: true,
    }),
  );
});

self.addEventListener("notificationclick", (event) => {
  event.notification.close();
  const open = async () => {
    const [page] = await pages();
    if (page === undefined) return self.clients.openWindow(DEVICES);
    // The page goes there itself: loading it again would lose a draft.
    page.postMessage("open_devices");
    return page.focus();
  };
  event.waitUntil(open());
});

// Only a page holds the key that can tell the hub. Without an open one, the
// app finds the change at its next start.
self.addEventListener("pushsubscriptionchange", (event) => {
  const tell = async () => {
    for (const page of await pages()) page.postMessage("subscription_changed");
  };
  event.waitUntil(tell());
});
