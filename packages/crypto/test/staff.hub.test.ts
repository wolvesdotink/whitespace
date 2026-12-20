// Staff requests against the real hub: the first owner of the hub's setting
// enrols a moderator, who is staff but not an owner, and the log shows it.

import { ApiProblem } from "@whitespace/api-client";
import { loadCrypto, StaffClient, type WhitespaceCrypto } from "../src/index.ts";
import { startHub, stopAllHubs } from "./hub.ts";

let crypto: WhitespaceCrypto;

beforeAll(async () => {
  crypto = await loadCrypto();
});

afterAll(async () => {
  await stopAllHubs();
});

test("the first owner enrols a moderator, who reads their roles, is refused an owner's route, and shows in the log", async () => {
  const ownerKey = crypto.generateStaffKey();
  const hub = await startHub({ env: { WS_STAFF_FIRST_OWNER_KEY: ownerKey.verifyingKeyText } });
  const owner = hub.firstOwner;
  if (owner === null) throw new Error("the hub enrolled no first owner");
  const client = (key: typeof ownerKey, staffId: string) =>
    new StaffClient({
      baseUrl: hub.url,
      signer: key.staffSigner({ hubRootKey: hub.rootKey, staffId }),
      allowCleartextSigning: true,
    });
  const owners = client(ownerKey, owner);

  const me = await owners.me();
  if (!me.ok) throw new Error(me.error.message);
  expect(me.data).toMatchObject({ staff: owner, roles: ["owner"] });

  // A restored key signs as the key it was exported from.
  const stored = crypto.generateStaffKey();
  const moderatorKey = crypto.restoreStaffKey(stored.exportForDeviceStorage());
  const enrolled = await owners.enrol(stored.verifyingKeyText, ["moderator"]);
  if (!enrolled.ok) throw new Error(enrolled.error.message);
  const moderator = enrolled.data.staff;
  const moderators = client(moderatorKey, moderator);

  const seen = await moderators.me();
  if (!seen.ok) throw new Error(seen.error.message);
  expect(seen.data).toEqual({ staff: moderator, roles: ["moderator"], permissions: ["moderate"] });
  const refused = await moderators.members();
  expect(refused.ok).toBe(false);
  if (refused.ok) return;
  expect(refused.error).toBeInstanceOf(ApiProblem);
  expect(refused.error).toMatchObject({ status: 403 });
  expect(refused.error instanceof ApiProblem && refused.error.is("missing_permission")).toBe(true);

  const log = await owners.log();
  if (!log.ok) throw new Error(log.error.message);
  expect(
    log.data.entries.map(({ action, actor, resource }) => ({ action, actor, resource })),
  ).toEqual([
    { action: "enrol_member", actor: owner, resource: moderator },
    { action: "enrol_first_owner", actor: null, resource: owner },
  ]);
});
