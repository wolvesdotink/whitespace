// Files that the person saves from the web build.

/** A file as the person gets it. */
export type SavedFile = {
  readonly name: string;
  readonly mediaType: string;
  readonly bytes: Uint8Array;
};

/**
 * How long the address of a downloaded file stays valid: one minute. No
 * browser says when it has read the address, and one that asks where to
 * save the file can read it only after the person answered, so the address
 * stays for a time a person takes to answer. A minute is a margin, not a
 * measured number: an answer after it gets a failed download, and the
 * person saves it again. The page keeps the file in memory until then, or
 * until it closes. The browser suite checks that it is gone after it.
 */
const DOWNLOAD_URL_LIFETIME_MS = 60_000;

/**
 * Downloads `file` from memory through a link with `download`. The browser
 * writes it where the person keeps downloads; nothing goes into the site's
 * storage. The bytes are copied into a `Blob`, so the caller can wipe its
 * array once this resolves.
 */
export async function download(file: SavedFile): Promise<void> {
  // A `Blob` takes only arrays over an `ArrayBuffer`, so the bytes go
  // through a copy of their own, which is wiped once the Blob holds them.
  const copy = new Uint8Array(file.bytes);
  let blob: Blob;
  try {
    blob = new Blob([copy], { type: file.mediaType });
  } finally {
    copy.fill(0);
  }
  const url = URL.createObjectURL(blob);
  const link = document.createElement("a");
  link.href = url;
  link.download = file.name;
  link.rel = "noopener";
  document.body.append(link);
  try {
    link.click();
  } finally {
    link.remove();
    setTimeout(() => URL.revokeObjectURL(url), DOWNLOAD_URL_LIFETIME_MS);
  }
}

/**
 * The bytes of a table that spreadsheet programs open in `locale`: they take
 * the decimal comma of German with semicolons, and need the mark at the start
 * to read the letters as UTF-8. A number is an amount in cents.
 */
export function csvOf(locale: string, rows: readonly (readonly (string | number)[])[]): Uint8Array {
  const comma = locale.startsWith("de");
  const cell = (value: string | number) => {
    const text = typeof value === "string" ? value : (value / 100).toFixed(2);
    const shown = typeof value === "number" && comma ? text.replace(".", ",") : text;
    return `"${shown.replaceAll('"', '""')}"`;
  };
  const lines = rows.map((row) => row.map(cell).join(comma ? ";" : ","));
  return new TextEncoder().encode(`\uFEFF${lines.join("\r\n")}\r\n`);
}
