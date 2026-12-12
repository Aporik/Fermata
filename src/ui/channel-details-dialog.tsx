import {
  Dialog,
  DialogBackdrop,
  DialogClose,
  DialogContent,
  DialogDescription,
  DialogTitle,
  DialogTrigger,
} from "@ui-sdk/solid/dialog";
import { Show } from "solid-js";
import type { ChannelDetails } from "../desktop/bindings";
import { formatDate, formatDuration } from "./format";

export function ChannelDetailsDialog(props: { channel: ChannelDetails }) {
  const dates = () => props.channel.items.map((item) => item.publishedOn).sort();
  const totalSeconds = () =>
    props.channel.items.reduce((total, item) => total + item.durationSeconds, 0);

  return (
    <Dialog>
      <DialogTrigger class="button">채널 정보</DialogTrigger>
      <DialogBackdrop class="dialog-backdrop" />
      <DialogContent class="dialog">
        <div class="dialog-body">
          <DialogDescription class="dialog-kind">채널 정보</DialogDescription>
          <DialogTitle class="dialog-title">{props.channel.name}</DialogTitle>
          <dl class="facts">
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
        </div>
        <div class="dialog-actions">
          <DialogClose class="button">닫기</DialogClose>
        </div>
      </DialogContent>
    </Dialog>
  );
}
