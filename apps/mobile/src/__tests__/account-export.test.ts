// The checks of the bundle inside an opened export, and the file's name.

import { checkBundle, exportFileName } from "../session/accountExport";

const ACCOUNT = "0123456789abcdef0123456789abcdef";
const HUB = "ab".repeat(32);

function header(changes: Record<string, unknown> = {}) {
  return {
    type: "header",
    format: "whitespace-account-export",
    version: 1,
    account: ACCOUNT,
    hub: HUB,
    exported_at: 1_800_000_000,
    sections: ["identity", "profiles"],
    ...changes,
  };
}

const RECORD = { type: "record", section: "profiles", kind: "profile", data: {} };

function bundle(lines: unknown[], end = "\n"): Uint8Array {
  return new TextEncoder().encode(lines.map((line) => JSON.stringify(line)).join("\n") + end);
}

const expected = { account: ACCOUNT, hub: HUB };

describe("the bundle", () => {
  it("counts the records of a complete bundle", () => {
    const lines = [header(), RECORD, RECORD, { type: "end", records: 2 }];
    expect(checkBundle(bundle(lines), expected)).toEqual({
      records: 2,
      exportedAt: 1_800_000_000,
    });
    expect(checkBundle(bundle([header(), { type: "end", records: 0 }]), expected)).toEqual({
      records: 0,
      exportedAt: 1_800_000_000,
    });
  });

  it.each([
    ["has no end line", [header(), RECORD]],
    ["counts another number of records", [header(), RECORD, { type: "end", records: 2 }]],
    ["has a line after the end line", [header(), { type: "end", records: 0 }, RECORD]],
    ["names another account", [header({ account: "f".repeat(32) }), { type: "end", records: 0 }]],
    ["comes from another hub", [header({ hub: "cd".repeat(32) }), { type: "end", records: 0 }]],
    ["has another format", [header({ format: "other" }), { type: "end", records: 0 }]],
    ["has another version", [header({ version: 2 }), { type: "end", records: 0 }]],
    ["has no time", [header({ exported_at: -1 }), { type: "end", records: 0 }]],
    ["starts with a record", [RECORD, { type: "end", records: 0 }]],
    ["holds a line of another type", [header(), { type: "note" }, { type: "end", records: 1 }]],
    ["holds a line that is no object", [header(), [1], { type: "end", records: 1 }]],
  ])("refuses a bundle that %s", (_, lines) => {
    expect(checkBundle(bundle(lines), expected)).toBeNull();
  });

  it("refuses a bundle without its last newline, and bytes that are not UTF-8", () => {
    expect(checkBundle(bundle([header(), { type: "end", records: 0 }], ""), expected)).toBeNull();
    const broken = bundle([header(), { type: "end", records: 0 }]);
    broken[20] = 0xff;
    expect(checkBundle(broken, expected)).toBeNull();
    expect(checkBundle(new Uint8Array(0), expected)).toBeNull();
  });
});

describe("the file name", () => {
  it("names the account and the day of the export, in UTC", () => {
    expect(exportFileName(ACCOUNT, 1_800_000_000)).toBe(
      `whitespace-export-${ACCOUNT}-2027-01-15.jsonl`,
    );
    expect(exportFileName(ACCOUNT, 1_799_971_199)).toBe(
      `whitespace-export-${ACCOUNT}-2027-01-14.jsonl`,
    );
  });
});
