// The bundle inside an opened account export, and the file the person keeps.
// The client core checks the sealed answer (identity protocol section
// 10.9); this checks the bundle's own frame, as `check_bundle` of ws-core
// does on the hub's side: a header first, record lines, and an end line
// whose count matches (identity module README, "Bundle format, version 1").

/** The media type of the file: JSON Lines, one JSON object per line. */
export const EXPORT_MEDIA_TYPE = "application/jsonl";

/** What the person keeps: the bundle as the hub sealed it, under a name that says what it is. */
export type ExportFile = {
  readonly name: string;
  readonly mediaType: string;
  readonly bytes: Uint8Array;
};

/** What the screen says about a saved export. */
export type ExportSummary = {
  /** The file's name. */
  readonly name: string;
  /** How many records it holds, as its end line counts them. */
  readonly records: number;
  /** When the hub began the export, in seconds since the Unix epoch, by the hub clock. */
  readonly exportedAt: number;
};

/** A line of the bundle: a JSON object, with the members this file reads. */
type Line = Readonly<
  Partial<
    Record<"type" | "format" | "version" | "account" | "hub" | "exported_at" | "records", unknown>
  >
>;

function isLine(value: unknown): value is Line {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

function lineOf(text: string): Line | null {
  try {
    const value: unknown = JSON.parse(text);
    return isLine(value) ? value : null;
  } catch {
    return null;
  }
}

function isTime(value: unknown): value is number {
  return typeof value === "number" && Number.isSafeInteger(value) && value >= 0;
}

/**
 * The count and time of a bundle, if it is a complete bundle of format 1
 * for `account` from the hub whose audience is `hub` (64 hex digits), and
 * `null` otherwise: text that is not UTF-8, a line that is not a JSON
 * object, a header of another format, account or hub, a line after the end
 * line, or an end line whose count does not match the record lines.
 */
export function checkBundle(
  bundle: Uint8Array,
  expected: { readonly account: string; readonly hub: string },
): { readonly records: number; readonly exportedAt: number } | null {
  let text: string;
  try {
    text = new TextDecoder("utf-8", { fatal: true, ignoreBOM: true }).decode(bundle);
  } catch {
    return null;
  }
  if (!text.endsWith("\n")) return null;
  const lines = text.slice(0, -1).split("\n");
  const header = lineOf(lines[0] ?? "");
  const end = lines.length >= 2 ? lineOf(lines[lines.length - 1] ?? "") : null;
  if (
    header === null ||
    header.type !== "header" ||
    header.format !== "whitespace-account-export" ||
    header.version !== 1 ||
    header.account !== expected.account ||
    header.hub !== expected.hub ||
    !isTime(header.exported_at) ||
    end === null ||
    end.type !== "end"
  ) {
    return null;
  }
  const records = lines.slice(1, -1);
  if (end.records !== records.length) return null;
  for (const record of records) {
    if (lineOf(record)?.type !== "record") return null;
  }
  return { records: records.length, exportedAt: header.exported_at };
}

/**
 * The file's name: `whitespace-export-<account id>-<UTC date of the
 * export>.jsonl`. The account id, not the handle, because the handle can
 * change and the id is what the bundle's header names.
 */
export function exportFileName(account: string, exportedAt: number): string {
  const day = new Date(exportedAt * 1000).toISOString().slice(0, 10);
  return `whitespace-export-${account}-${day}.jsonl`;
}
