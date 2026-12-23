import { useState } from "react";
import { Pressable, ScrollView, Text, useColorScheme } from "react-native";
import { palettes } from "../tokens/colors";
import { borderWidth, layout, radius, space, touch } from "../tokens/scale";
import { typeScale } from "../tokens/typography";

type Run = { readonly text: string; readonly href?: string | null };
/** A part of the hub's contact text, as `GET /legal/contact/{language}` answers it. */
type Block =
  | { readonly kind: "heading" | "subheading"; readonly text: string }
  | { readonly kind: "paragraph"; readonly runs: readonly Run[] }
  | { readonly kind: "list"; readonly items: readonly (readonly Run[])[] };

export type ErrorScreenProps = {
  /** Already translated. */
  words: Record<"sentence" | "again" | "contact" | "loading" | "noContact", string>;
  onAgain: () => void;
  /** The hub's contact text, or `null` if there is none to show. */
  readContact: () => Promise<readonly Block[] | null>;
};

// A plain address beside its words, since nothing here may open a link.
const spoken = ({ text, href }: Run) => {
  const address = href?.replace(/^(mailto|tel):/, "");
  return address === undefined || address === text ? text : `${text} (${address})`;
};
const line = (runs: readonly Run[]) => runs.map(spoken).join("");

function textOf(block: Block): string {
  switch (block.kind) {
    case "heading":
    case "subheading":
      return block.text;
    case "paragraph":
      return line(block.runs);
    case "list":
      return block.items.map((runs) => `• ${line(runs)}`).join("\n");
  }
}

/**
 * What an app shows in place of everything after a drawing error. It uses
 * React Native and the tokens alone: no provider, no font, no icon and no
 * router, since any of them may be what failed.
 */
export function ErrorScreen({ words, onAgain, readContact }: ErrorScreenProps) {
  const { frame, onFrame } = palettes[useColorScheme() === "dark" ? "dark" : "light"];
  const [contact, setContact] = useState<string | null>(null);
  const showContact = () => {
    setContact(words.loading);
    readContact()
      .then((blocks) => blocks?.map(textOf).join("\n\n") ?? words.noContact)
      .then(setContact, () => setContact(words.noContact));
  };
  const button = (label: string, onPress: () => void) => (
    <Pressable
      role="button"
      onPress={onPress}
      style={{
        minHeight: touch.min,
        justifyContent: "center",
        paddingHorizontal: space.lg,
        borderWidth: borderWidth.thin,
        borderColor: onFrame,
        borderRadius: radius.pill,
      }}
    >
      <Text style={{ ...typeScale.label, color: onFrame }}>{label}</Text>
    </Pressable>
  );
  return (
    <ScrollView
      testID="error-screen"
      style={{ flex: 1, backgroundColor: frame }}
      contentContainerStyle={{
        width: "100%",
        maxWidth: layout.maxContentWidth,
        alignSelf: "center",
        alignItems: "flex-start",
        gap: space.lg,
        paddingHorizontal: space.xl,
        paddingVertical: 2 * space.xxxl,
      }}
    >
      <Text role="alert" style={{ ...typeScale.body, color: onFrame }}>
        {words.sentence}
      </Text>
      {button(words.again, onAgain)}
      {button(words.contact, showContact)}
      {contact !== null && (
        <Text aria-live="polite" selectable style={{ ...typeScale.body, color: onFrame }}>
          {contact}
        </Text>
      )}
    </ScrollView>
  );
}
