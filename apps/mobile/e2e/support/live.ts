// What a screen reader hears from a live region: read from Chromium's
// accessibility tree, not from the DOM, so a region that is hidden from
// assistive technology does not pass.

import { expect, type Page } from "@playwright/test";

export interface LiveRegion {
  /** The region's `aria-live` value as the tree reports it, or `""` when it is no live region. */
  readonly live: string;
  /** The text of the region's nodes that the tree keeps, joined. */
  readonly text: string;
}

function axValue(value: unknown): unknown {
  return typeof value === "object" && value !== null && "value" in value ? value.value : undefined;
}

/**
 * The live region of the element with `testId` as Chromium's accessibility
 * tree has it, or `null` when the tree leaves the element out.
 */
export async function liveRegion(page: Page, testId: string): Promise<LiveRegion | null> {
  const cdp = await page.context().newCDPSession(page);
  try {
    const { root } = await cdp.send("DOM.getDocument", { depth: 0 });
    const { nodeId } = await cdp.send("DOM.querySelector", {
      nodeId: root.nodeId,
      selector: `[data-testid="${testId}"]`,
    });
    if (nodeId === 0) return null;
    const { node } = await cdp.send("DOM.describeNode", { nodeId });
    const { nodes } = await cdp.send("Accessibility.getFullAXTree");
    const byId = new Map(nodes.map((entry) => [entry.nodeId, entry]));
    const region = nodes.find((entry) => entry.backendDOMNodeId === node.backendNodeId);
    if (region === undefined || region.ignored) return null;
    const live = String(
      axValue(region.properties?.find((entry) => entry.name === "live")?.value) ?? "",
    );
    const texts: string[] = [];
    const visit = (id: string) => {
      const entry = byId.get(id);
      if (entry === undefined || entry.ignored) return;
      if (String(axValue(entry.role)) === "StaticText") {
        texts.push(String(axValue(entry.name) ?? ""));
      }
      for (const child of entry.childIds ?? []) visit(child);
    };
    for (const child of region.childIds ?? []) visit(child);
    return { live, text: texts.join(" ") };
  } finally {
    await cdp.detach();
  }
}

/** Waits until the live region `testId` is polite and a screen reader is told `sentence`. */
export async function expectAnnounced(page: Page, testId: string, sentence: string): Promise<void> {
  await expect
    .poll(() => liveRegion(page, testId), {
      message: `what the live region ${testId} tells a screen reader`,
    })
    .toEqual({ live: "polite", text: sentence });
}
