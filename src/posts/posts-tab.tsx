import { createEffect, createMemo, Errored, For, Loading, refresh, Show } from "solid-js";
import type { ChannelDetail } from "../desktop/bindings";
import { collectsPosts, type PlansSource } from "../downloads/plans";
import { Alert } from "../ui/components/alert";
import { Button } from "../ui/components/button";
import { Empty } from "../ui/components/empty";
import { PostCard, PostList, PostsSkeleton } from "./post-card";
import type { PostsSource } from "./source";

/** The channel's saved posts, newest first. */
export function PostsTab(props: {
  channel: ChannelDetail;
  source: PostsSource;
  plans: PlansSource;
  /** Changes when the posts may have changed, such as after the download dialog closes. */
  revision: number;
  /** Opens the download dialog with posts chosen. */
  onCollect: () => void;
}) {
  const posts = createMemo(() => props.source.list(props.channel.id));
  const linked = () => props.channel.sources.length > 0;
  // A rule that already saves posts leaves nothing to start here.
  const collecting = createMemo(async () => {
    if (!linked()) return false;
    const plan = (await props.plans.list()).find((plan) => plan.id === props.channel.id);
    return !!plan && collectsPosts(plan.rules);
  });
  // The first run only reads the revision the memos already loaded with.
  let loaded = false;
  createEffect(
    () => props.revision,
    () => {
      if (!loaded) {
        loaded = true;
        return;
      }
      void refresh(posts);
      void refresh(collecting);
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
          {String(error())}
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
                <Show when={linked() && !collecting()}>
                  <Button icon="download" onClick={() => props.onCollect()}>
                    게시글 저장
                  </Button>
                </Show>
              }
            >
              {!linked()
                ? "YouTube 채널을 연결하면 게시글을 저장할 수 있어요."
                : collecting()
                  ? "다음 확인 때 저장돼요."
                  : "저장한 게시글이 여기에 나타나요."}
            </Empty>
          }
        >
          <PostList>
            <For each={posts()} keyed={(post) => post.id}>
              {(post) => (
                <PostCard post={post()} author={props.channel.name} source={props.source} />
              )}
            </For>
          </PostList>
        </Show>
      </Loading>
    </Errored>
  );
}
