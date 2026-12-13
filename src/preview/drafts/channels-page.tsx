import { For, Show } from "solid-js";
import { Avatar } from "../../ui/components/avatar";
import { Button } from "../../ui/components/button";
import { PageTitle, SectionHead } from "../../ui/components/heading";
import { StatusChip } from "../../ui/components/status";
import { Page, Panel } from "../../ui/layout/panel";
import { AddChannel } from "./add-channel";
import styles from "./channels-page.module.css";
import { library, registeredChannels } from "./library";
import { href } from "./route";

export function ChannelsPage() {
  return (
    <Panel>
      <Page>
        <PageTitle
          action={
            <AddChannel
              trigger={(trigger) => (
                <Button {...trigger} variant="primary" size="sm" icon="add">
                  채널 추가
                </Button>
              )}
            />
          }
        >
          채널
        </PageTitle>
        <div class={styles.section}>
          <SectionHead count={registeredChannels().length}>등록한 채널</SectionHead>
          <ul class={styles.grid}>
            <For each={registeredChannels()}>
              {(channel) => (
                <li>
                  <a
                    class={styles.card}
                    href={href({ page: "channel", id: channel.id, tab: "videos" })}
                  >
                    <Avatar name={channel.name} image={channel.image} size="lg" />
                    <div class={styles.text}>
                      <h3 class={styles.name}>{channel.name}</h3>
                      <p class={styles.meta}>
                        {channel.automatic ? "자동 보존" : "직접 보존"}
                        {` · 보존 ${
                          library.videos.filter(
                            (video) => video.channelId === channel.id && video.savedOn,
                          ).length
                        }개`}
                      </p>
                    </div>
                    <Show when={channel.status}>
                      {(status) => <StatusChip status={status()} />}
                    </Show>
                  </a>
                </li>
              )}
            </For>
          </ul>
        </div>
      </Page>
    </Panel>
  );
}
