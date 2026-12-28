import { useLocalSearchParams } from "expo-router";
import { BOARDS } from "../boards";
import type { BoardName } from "../names";

export default function Picture() {
  const { board } = useLocalSearchParams<{ board: BoardName }>();
  const Board = BOARDS[board];
  return <Board />;
}
