import { render } from "@solidjs/web";
import { For } from "solid-js";
import channel from "./fixtures/channel.json";
import "./style.css";

const dateFormat = new Intl.DateTimeFormat("ko-KR", { dateStyle: "long", timeZone: "UTC" });

function formatDuration(totalSeconds: number) {
  const hours = Math.floor(totalSeconds / 3600);
  const minutes = Math.floor((totalSeconds % 3600) / 60);
  return hours > 0 ? `${hours}시간 ${minutes}분` : `${minutes}분`;
}

function ChannelPreview() {
  return (
    <main class="channel">
      <header class="channel-header">
        <svg class="hold" viewBox="0 0 200 104" aria-hidden="true">
          <path d="M0 104a100 100 0 0 1 200 0h-9a91 83 0 0 0-182 0z" />
          <circle cx="100" cy="88" r="13" />
        </svg>
        <h1>{channel.name}</h1>
        <p>항목 {channel.items.length}개</p>
      </header>
      <ul class="items">
        <For each={channel.items}>
          {(item) => (
            <li>
              <h2>{item.title}</h2>
              <p>
                <time datetime={item.publishedOn}>
                  {dateFormat.format(new Date(item.publishedOn))}
                </time>
                <span>{formatDuration(item.durationSeconds)}</span>
              </p>
            </li>
          )}
        </For>
      </ul>
      <p class="note">예시 데이터로 만든 미리보기예요.</p>
    </main>
  );
}

render(() => <ChannelPreview />, document.getElementById("root")!);
