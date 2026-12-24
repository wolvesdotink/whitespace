// The notifications in a build without the pages of requests to work together,
// as every build is unless it asks for them.

import { notificationSentence } from "../notifications/notifications";

const request = "9".repeat(32);

test.each([
  { kind: "collaboration_requested", request } as const,
  { kind: "terms_signed", request } as const,
])("a notification of the kind $kind links to no page that is not there", (about) => {
  const words = notificationSentence({ id: 1, made_at: 1_800_000_000, about }, "1".repeat(32));
  expect(words).toEqual({ sentence: "notifications.unknown", links: [] });
});
