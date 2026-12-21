import {
  createEffect,
  createMemo,
  createSignal,
  Errored,
  For,
  Loading,
  onSettled,
  refresh,
  Show,
} from "solid-js";
import type { ChannelDetail } from "../desktop/bindings";
import { Alert } from "../ui/components/alert";
import { Button } from "../ui/components/button";
import { Empty } from "../ui/components/empty";
import { PostCard, PostList, PostsSkeleton } from "./post-card";
import type { PostsSource } from "./source";
import { ErrorText } from "../ui/components/error-text";

/** How many posts the list grows by. */
const PAGE = 30;
/** How far below the view the next page starts to load. */
const AHEAD = "600px";

/** The channel's saved posts, newest first. */
export function PostsTab(props: {
  channel: ChannelDetail;
  source: PostsSource;
  /** Changes when the posts may have changed, such as after the download dialog closes. */
  revision: number;
  /** Opens the download dialog with posts chosen. */
  onCollect: () => void;
}) {
  const [limit, setLimit] = createSignal(PAGE);
  // Reads the list from the top, so a page never repeats or skips a post when new ones come in.
  const page = createMemo(() => props.source.list(props.channel.id, limit()));
  const posts = () => page().posts;
  const linked = () => props.channel.sources.length > 0;
  // The first run only reads the revision the memos already loaded with.
  let loaded = false;
  createEffect(
    () => props.revision,
    () => {
      if (!loaded) {
        loaded = true;
        return;
      }
      void refresh(page);
    },
  );
  return (
    <Errored
      fallback={(error, retry) => (
        <Alert
          tone="danger"
          title="게시글을 불러오지 못했어요"
          action={<Button onClick={retry}>다시 시도</Button>}
        >
          <ErrorText error={error()} />
        </Alert>
      )}
    >
      <Loading fallback={<PostsSkeleton label="게시글 불러오는 중" />}>
        <Show
          when={posts().length}
          fallback={
            <Empty
              icon="fileText"
              title="게시글이 없어요"
              action={
                <Show when={linked()}>
                  <Button icon="download" onClick={() => props.onCollect()}>
                    게시글 저장
                  </Button>
                </Show>
              }
            >
              {linked()
                ? "저장한 게시글이 여기에 나타나요."
                : "YouTube 채널을 연결하면 게시글을 저장할 수 있어요."}
            </Empty>
          }
        >
          <PostList>
            <For each={posts()} keyed={(post) => post.id}>
              {(post) => <PostCard post={post()} author={props.channel} source={props.source} />}
            </For>
          </PostList>
          <Show when={page().more && posts().length} keyed>
            {(count) => <ListEnd onReach={() => setLimit(count + PAGE)} />}
          </Show>
        </Show>
      </Loading>
    </Errored>
  );
}

/** Tells once when the end of the list comes near the view. */
function ListEnd(props: { onReach: () => void }) {
  let end: HTMLDivElement | undefined;
  onSettled(() => {
    if (!end) return;
    const observer = new IntersectionObserver(
      (entries) => {
        if (!entries.some((entry) => entry.isIntersecting)) return;
        observer.disconnect();
        props.onReach();
      },
      { root: end.closest("main"), rootMargin: AHEAD },
    );
    observer.observe(end);
    return () => observer.disconnect();
  });
  return <div ref={(element) => (end = element)} />;
}
