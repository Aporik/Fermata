import { For, Show } from "solid-js";
import type { JSX } from "@solidjs/web";
import { Avatar } from "../../ui/components/avatar";
import { IconButton } from "../../ui/components/button";
import { confirm } from "../../ui/components/dialog";
import { Icon } from "../../ui/components/icon";
import { Menu, MenuItem, MenuSeparator } from "../../ui/components/menu";
import type { Post } from "./fixtures";
import { later } from "./later";
import { findChannel } from "./library";
import styles from "./post-card.module.css";

const count = new Intl.NumberFormat("ko-KR");

export function PostCard(props: {
  post: Post;
  /** Draws the text, such as with a search match marked. */
  text?: (text: string) => JSX.Element;
}) {
  const channel = () => findChannel(props.post.channelId);

  async function remove() {
    const agreed = await confirm({
      title: "이 게시글을 삭제할까요?",
      description: "보존한 글과 그림이 사라지고 되돌릴 수 없어요.",
      confirmLabel: "삭제",
      danger: true,
    });
    if (agreed) later();
  }

  return (
    <li class={styles.post}>
      <Avatar name={channel().name} image={channel().image} size="md" />
      <div class={styles.body}>
        <p class={styles.head}>
          <span class={styles.name}>{channel().name}</span>
          <Show when={props.post.membersOnly}>
            <span class={styles.members}>
              <Icon name="members" size={14} />
              회원 전용
            </span>
          </Show>
        </p>
        <p class={styles.text}>
          <For each={props.post.text.split(/(https?:\/\/\S+)/)}>
            {(part) => (
              <Show when={part.startsWith("http")} fallback={props.text?.(part) ?? part}>
                <button type="button" class={styles.link} onClick={later}>
                  {part}
                </button>
              </Show>
            )}
          </For>
        </p>
        <Show when={props.post.image}>
          {(image) => <img class={styles.image} src={image()} alt="게시글 그림" />}
        </Show>
        <Show when={props.post.poll}>
          {(poll) => (
            <>
              <ul class={styles.poll}>
                <For each={poll().options}>
                  {(option) => (
                    <li style={{ "--part": `${option.percent}%` }}>
                      {option.label}
                      <span>{option.percent}%</span>
                    </li>
                  )}
                </For>
              </ul>
              <p class={styles.total}>투표 {count.format(poll().total)} · 수집 당시 결과</p>
            </>
          )}
        </Show>
      </div>
      <Menu
        align="end"
        trigger={(trigger) => (
          <IconButton {...trigger} icon="moreVertical" label="게시글 메뉴" shape="tall" />
        )}
      >
        <MenuItem icon="translate" onSelect={later}>
          번역 보기
        </MenuItem>
        <MenuItem icon="youtube" onSelect={later}>
          YouTube에서 열기
        </MenuItem>
        <MenuSeparator />
        <MenuItem icon="trash" danger onSelect={() => void remove()}>
          삭제
        </MenuItem>
      </Menu>
    </li>
  );
}
