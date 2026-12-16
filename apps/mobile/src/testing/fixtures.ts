// Worst-case content for screen tests. Every name is made up.

export const LONG_NAME = "Aurelia Konstanze Quellenberg-Wintersonne von Hagedorn-Linde";
export const LONG_HANDLE = "aurelia.quellenberg.wintersonn";
export const RTL_NAME = "נועה ברקת";
export const RTL_TEXT = "שלום מהחוף. הים שקט היום.";
/** The longest text the hub takes: 5000 grapheme clusters. */
export const LONGEST_POST = Array.from({ length: 50 }, (_, i) => `${i}`.padEnd(99, "ä"))
  .join("\n")
  .padEnd(5000, "ö");
