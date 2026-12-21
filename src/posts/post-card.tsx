import type { JSX } from "@solidjs/web";
import { createMemo, createSignal, For, Match, Show, Switch } from "solid-js";
import { ChannelAvatar } from "../channels/channel-avatar";
import type { AttachmentDto, ChannelId, LinkDto, PostDto, RunDto } from "../desktop/bindings";
import { formatMoment, formatPublished } from "../channels/date";
import { Button, IconButton } from "../ui/components/button";
import { Icon } from "../ui/components/icon";
import { Menu, MenuGroup, MenuItem, MenuRadio } from "../ui/components/menu";
import { Tooltip } from "../ui/components/tooltip";
import type { PostsSource } from "./source";
import styles from "./post-card.module.css";

/** What a post shows of an attachment that Fermata keeps without reading it. */
const renderers: Record<string, string> = {
  quizRenderer: "퀴즈",
  playlistRenderer: "재생목록",
  sharedPostRenderer: "공유한 게시글",
};

type Image = Extract<AttachmentDto, { kind: "image" }>;

/** Reads files of one post. */
interface Files {
  url: (file: string) => string;
  missing: (file: string) => boolean;
  open: (link: LinkDto) => void;
}

/** The channel whose posts these are. */
type Author = { id: ChannelId; name: string };

export function PostCard(props: { post: PostDto; author: Author; source: PostsSource }) {
  const [shown, setShown] = createSignal(0);
  const content = () => props.post.revisions[shown()] ?? props.post.revisions[0];
  const seen = (index: number) => formatMoment(props.post.revisions[index].observed);
  const files: Files = {
    url: (file) => props.source.imageUrl(props.post.id, file),
    missing: (file) => props.post.missing.includes(file),
    open: (link) => void props.source.open(link),
  };
  const date = createMemo(() => formatPublished(content().published));

  return (
    <li class={styles.post} data-earlier={shown() > 0 ? "" : undefined}>
      <ChannelAvatar channel={props.author.id} name={props.author.name} size="md" />
      <div class={styles.body}>
        <div class={styles.head}>
          <span class={styles.name}>{props.author.name}</span>
          <Show when={props.post.members}>
            <span class={styles.members}>
              <Icon name="members" size={14} />
              회원 전용
            </span>
          </Show>
          <time class={styles.date} title={date().tooltip}>
            {date().label}
          </time>
          <Show when={props.post.revisions.length > 1}>
            <Menu
              trigger={(trigger) => (
                <Button {...trigger} size="sm" variant="ghost" icon="history">
                  {shown() === 0 ? "수정됨" : seen(shown())}
                </Button>
              )}
            >
              <MenuGroup label="수정 기록">
                <MenuRadio
                  value={String(shown())}
                  options={props.post.revisions.map((_, index) => ({
                    value: String(index),
                    label: index === 0 ? "최신" : seen(index),
                  }))}
                  onChange={(value) => setShown(Number(value))}
                />
              </MenuGroup>
            </Menu>
          </Show>
        </div>
        <Show when={content().body.length}>
          <Runs runs={content().body} files={files} />
        </Show>
        <Attachments attachments={content().attachments} files={files} />
      </div>
      <Menu
        align="end"
        trigger={(trigger) => (
          <IconButton {...trigger} icon="moreVertical" label="게시글 메뉴" shape="tall" />
        )}
      >
        <MenuItem
          icon="youtube"
          onSelect={() => files.open({ kind: "post", post: props.post.source })}
        >
          YouTube에서 열기
        </MenuItem>
      </Menu>
    </li>
  );
}

function Runs(props: { runs: RunDto[]; files: Files }) {
  return (
    <p class={styles.text}>
      <For each={props.runs} keyed={false}>
        {(run) => (
          <Show
            when={run().link}
            fallback={
              <span class={{ [styles.bold]: run().bold, [styles.italic]: run().italic }}>
                {run().text}
              </span>
            }
          >
            {(link) => (
              <button
                type="button"
                class={[styles.link, { [styles.bold]: run().bold, [styles.italic]: run().italic }]}
                onClick={() => props.files.open(link())}
              >
                {run().text}
              </button>
            )}
          </Show>
        )}
      </For>
    </p>
  );
}

function Attachments(props: { attachments: AttachmentDto[]; files: Files }) {
  const images = () =>
    props.attachments.filter((attachment): attachment is Image => attachment.kind === "image");
  const others = () => props.attachments.filter((attachment) => attachment.kind !== "image");
  return (
    <>
      <Show when={images().length}>
        <div class={styles.images} data-count={Math.min(images().length, 3)}>
          <For each={images()} keyed={false}>
            {(image) => <PostImage file={image().file} files={props.files} />}
          </For>
        </div>
      </Show>
      <For each={others()} keyed={false}>
        {(attachment) => <Attachment attachment={attachment()} files={props.files} />}
      </For>
    </>
  );
}

function Attachment(props: { attachment: AttachmentDto; files: Files }) {
  return (
    <Switch>
      <Match when={props.attachment.kind === "poll" && props.attachment}>
        {(poll) => (
          <div class={styles.attachment}>
            <ul class={styles.poll}>
              <For each={poll().choices} keyed={false}>
                {(choice) => (
                  <li style={{ "--part": share(choice().percentage) }}>
                    <Show when={poll().images}>
                      <span class={styles.choiceImage}>
                        <PostImage file={choice().image} files={props.files} />
                      </span>
                    </Show>
                    <span class={styles.choice}>{choice().text}</span>
                    <Show when={choice().percentage}>
                      {(percentage) => <span class={styles.share}>{percentage()}</span>}
                    </Show>
                  </li>
                )}
              </For>
            </ul>
            <Show when={poll().total}>{(total) => <p class={styles.total}>{total()}</p>}</Show>
          </div>
        )}
      </Match>
      <Match when={props.attachment.kind === "video" && props.attachment}>
        {(video) => (
          <button
            type="button"
            class={[styles.attachment, styles.video]}
            disabled={!video().video}
            onClick={() => {
              const id = video().video;
              if (id) props.files.open({ kind: "video", video: id });
            }}
          >
            <Icon name={video().video ? "play" : "hide"} />
            <span class={styles.videoTitle}>{video().title ?? video().video}</span>
          </button>
        )}
      </Match>
      <Match when={props.attachment.kind === "repost" && props.attachment}>
        {(repost) => {
          const date = () => formatPublished(repost().published);
          return (
            <div class={[styles.attachment, styles.repost]}>
              <div class={styles.head}>
                <Icon name="repeat" size={14} />
                <span class={styles.name}>{repost().name ?? "알 수 없는 채널"}</span>
                <time class={styles.date} title={date().tooltip}>
                  {date().label}
                </time>
              </div>
              <Show when={repost().body.length}>
                <Runs runs={repost().body} files={props.files} />
              </Show>
              <Attachments attachments={repost().attachments} files={props.files} />
            </div>
          );
        }}
      </Match>
      <Match when={props.attachment.kind === "unknown" && props.attachment}>
        {(unknown) => (
          <span class={[styles.attachment, styles.unknown]} title={unknown().renderer}>
            <Icon name="info" size={14} />
            {renderers[unknown().renderer] ?? "첨부"}
          </span>
        )}
      </Match>
    </Switch>
  );
}

/** A share as served, such as `22%`, for the bar behind a poll choice. */
function share(percentage: string | null) {
  const value = Number.parseFloat(percentage ?? "");
  return Number.isFinite(value) ? `${Math.min(Math.max(value, 0), 100)}%` : "0%";
}

function PostImage(props: { file: string | null; files: Files }) {
  const [failed, setFailed] = createSignal(false);
  const state = () => {
    if (!props.file) return "pending";
    return failed() || props.files.missing(props.file) ? "missing" : "saved";
  };
  return (
    <Show
      when={state() === "saved" && props.file}
      fallback={
        <Tooltip
          label={state() === "pending" ? "저장 전" : "파일 없음"}
          render={(trigger) => (
            <span
              {...trigger}
              class={styles.placeholder}
              role="img"
              aria-label={state() === "pending" ? "저장 전" : "파일 없음"}
            >
              <Icon name={state() === "pending" ? "waiting" : "fileMissing"} />
            </span>
          )}
        />
      }
    >
      {(file) => (
        <img
          class={styles.image}
          src={props.files.url(file())}
          alt=""
          loading="lazy"
          onError={() => setFailed(true)}
        />
      )}
    </Show>
  );
}

/** Holds the places of posts while a first load runs. */
export function PostsSkeleton(props: { label: string }) {
  return (
    <ul class={styles.posts} role="status" aria-label={props.label}>
      <For each={Array.from({ length: 3 })}>
        {() => (
          <li class={[styles.post, styles.skeleton]}>
            <span class={styles.skeletonAvatar} />
            <div class={styles.skeletonLines}>
              <span />
              <span />
              <span />
            </div>
          </li>
        )}
      </For>
    </ul>
  );
}

/** Holds one `PostCard` per post. */
export function PostList(props: { children: JSX.Element }) {
  return <ul class={styles.posts}>{props.children}</ul>;
}
