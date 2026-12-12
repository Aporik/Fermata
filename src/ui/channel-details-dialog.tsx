import { Show } from "solid-js";
import type { ChannelDetails } from "../desktop/bindings";
import styles from "./channel-details-dialog.module.css";
import { Button } from "./components/button";
import { Dialog } from "./components/dialog";
import { formatDate, formatDuration } from "./format";

export function ChannelDetailsDialog(props: { channel: ChannelDetails }) {
  const dates = () => props.channel.items.map((item) => item.publishedOn).sort();
  const totalSeconds = () =>
    props.channel.items.reduce((total, item) => total + item.durationSeconds, 0);

  return (
    <Dialog
      title={props.channel.name}
      description="채널 정보"
      trigger={(trigger) => (
        <Button {...trigger} icon="info">
          채널 정보
        </Button>
      )}
    >
      <dl class={styles.facts}>
        <div>
          <dt>항목</dt>
          <dd>{props.channel.items.length}개</dd>
        </div>
        <Show when={props.channel.items.length > 0}>
          <div>
            <dt>전체 길이</dt>
            <dd>{formatDuration(totalSeconds())}</dd>
          </div>
          <div>
            <dt>최근 공개일</dt>
            <dd>{formatDate(dates().at(-1)!)}</dd>
          </div>
          <div>
            <dt>첫 공개일</dt>
            <dd>{formatDate(dates()[0])}</dd>
          </div>
        </Show>
      </dl>
    </Dialog>
  );
}
