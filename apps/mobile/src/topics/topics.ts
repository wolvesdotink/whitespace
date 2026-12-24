import type { components } from "@whitespace/api-client";
import type { MessageId } from "@whitespace/i18n";
import type { Href } from "expo-router";

/** What a post is about: a word of the hub's fixed list, which its author chose. */
export type Topic = components["schemas"]["Topic"];

/** The name of every topic, in the order the app offers them. */
export const TOPIC_NAMES = {
  art: "topic.art",
  photography: "topic.photography",
  music: "topic.music",
  film: "topic.film",
  books: "topic.books",
  games: "topic.games",
  science: "topic.science",
  nature: "topic.nature",
  food: "topic.food",
  sport: "topic.sport",
  travel: "topic.travel",
  society: "topic.society",
} as const satisfies Record<Topic, MessageId>;

/** Whether this app knows `word` as a topic: a newer hub may have more. */
export const isTopic = (word: unknown): word is Topic =>
  typeof word === "string" && Object.hasOwn(TOPIC_NAMES, word);

export const TOPICS: readonly Topic[] = Object.keys(TOPIC_NAMES).filter(isTopic);

/** The posts of a topic. */
export const topicHref = (topic: Topic): Href => ({
  pathname: "/topic/[topic]",
  params: { topic },
});
