import { For } from "solid-js";
import { Dialog } from "../ui/components/dialog";
import { Kbd } from "../ui/components/kbd";
import styles from "./keyboard-help.module.css";

interface Row {
  label: string;
  keys: string[];
  /** Leaves the row out where the player is one of a feed, or where it is not. */
  only?: "watch" | "feed";
}

const groups: { name: string; rows: Row[] }[] = [
  {
    name: "재생",
    rows: [
      { label: "재생 · 일시정지", keys: ["Space", "K"] },
      { label: "이전 · 다음 Shorts", keys: ["↑", "↓"], only: "feed" },
      { label: "5초 뒤로 · 앞으로", keys: ["←", "→"] },
      { label: "10초 뒤로 · 앞으로", keys: ["J", "L"] },
      { label: "재생 속도 느리게 · 빠르게", keys: ["<", ">"] },
    ],
  },
  {
    name: "소리",
    rows: [
      { label: "음량 높이기 · 낮추기", keys: ["↑", "↓"], only: "watch" },
      { label: "음소거", keys: ["M"] },
    ],
  },
  {
    name: "화면",
    rows: [
      { label: "자막 켜기 · 끄기", keys: ["C"] },
      { label: "스크린샷", keys: ["S"], only: "watch" },
      { label: "전체 화면", keys: ["F"] },
      { label: "전체 화면 나가기", keys: ["Esc"] },
      { label: "오른쪽 패널 보기 · 숨기기", keys: ["T"], only: "watch" },
    ],
  },
];

const notes: (typeof groups)[number] = {
  name: "메모",
  rows: [{ label: "재생 위치 넣기", keys: ["Ctrl", ";"] }],
};

/** The player's shortcuts. */
export function KeyboardHelp(props: {
  open: boolean;
  /** The page has notes, which take the playback time. */
  notes: boolean;
  /** Up and Down step through a feed. */
  feed: boolean;
  onOpenChange: (open: boolean) => void;
}) {
  const without = () => (props.feed ? "watch" : "feed");
  return (
    <Dialog title="단축키" wide open={props.open} onOpenChange={props.onOpenChange}>
      <div class={styles.groups}>
        <For each={props.notes ? [...groups, notes] : groups}>
          {(group) => (
            <section class={styles.group}>
              <h3>{group.name}</h3>
              <dl>
                <For each={group.rows.filter((row) => row.only !== without())}>
                  {(row) => (
                    <div>
                      <dt>{row.label}</dt>
                      <dd>
                        <For each={row.keys}>{(key) => <Kbd>{key}</Kbd>}</For>
                      </dd>
                    </div>
                  )}
                </For>
              </dl>
            </section>
          )}
        </For>
      </div>
    </Dialog>
  );
}
