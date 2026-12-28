import { PillButton } from "@whitespace/ui";
import { type ReactNode, useState } from "react";

/** A button that shows and hides `children` in place, which read what they need once they show. */
export function Opener({ label, children }: { label: string; children: ReactNode }) {
  const [open, setOpen] = useState(false);
  return (
    <>
      <PillButton label={label} expanded={open} onPress={() => setOpen(!open)} />
      {open && children}
    </>
  );
}
