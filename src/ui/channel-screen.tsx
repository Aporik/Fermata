import { createMemo, Errored, For, Loading } from "solid-js";
import type { ChannelDetails } from "../desktop/bindings";
import { ChannelDetailsDialog } from "./channel-details-dialog";
import type { ChannelSource } from "./channel-source";
import { formatDate, formatDuration } from "./format";
import "./style.css";

export function ChannelScreen(props: { source: ChannelSource }) {
  return (
    <main class="channel">
      <Errored
        fallback={(_, retry) => (
          <div class="status" role="alert">
            <p>채널을 불러오지 못했어요.</p>
            <button class="button" type="button" onClick={retry}>
              다시 시도
            </button>
          </div>
        )}
      >
        <Loading
          fallback={
            <p class="status status-loading" role="status">
              채널을 불러오고 있어요.
            </p>
          }
        >
          <LoadedChannel source={props.source} />
        </Loading>
      </Errored>
    </main>
  );
}

function LoadedChannel(props: { source: ChannelSource }) {
  const channel = createMemo(() => props.source.load());
  return <Channel channel={channel()} />;
}

function Channel(props: { channel: ChannelDetails }) {
  return (
    <>
      <header class="channel-header">
        <svg class="hold" viewBox="0 0 200 104" aria-hidden="true">
          <path d="M0 104a100 100 0 0 1 200 0h-9a91 83 0 0 0-182 0z" />
          <circle cx="100" cy="88" r="13" />
        </svg>
        <h1>{props.channel.name}</h1>
        <p>항목 {props.channel.items.length}개</p>
        <ChannelDetailsDialog channel={props.channel} />
      </header>
      <ul class="items">
        <For each={props.channel.items}>
          {(item) => (
            <li>
              <h2>{item.title}</h2>
              <p>
                <time datetime={item.publishedOn}>{formatDate(item.publishedOn)}</time>
                <span>{formatDuration(item.durationSeconds)}</span>
              </p>
            </li>
          )}
        </For>
      </ul>
      <p class="note">예시 데이터로 채운 화면이에요.</p>
    </>
  );
}
