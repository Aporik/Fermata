import { Button } from "../../ui/components/button";
import { playList, type Context } from "./playlist";
import styles from "./playlist.module.css";

/** Opens Watch on a list, in its order or shuffled. */
export function PlayButtons(props: {
  /** Absent until the list is read. */
  list?: Context;
}) {
  const none = () => !props.list?.entries.some((entry) => entry.play);
  const play = (shuffle: boolean) => props.list && playList(props.list, shuffle);
  return (
    <div class={styles.play}>
      <Button variant="primary" icon="play" disabled={none()} onClick={() => play(false)}>
        모두 재생
      </Button>
      <Button icon="shuffle" disabled={none()} onClick={() => play(true)}>
        셔플
      </Button>
    </div>
  );
}
