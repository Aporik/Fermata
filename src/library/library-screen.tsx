import { createMemo, createSignal, Errored, For, Loading, onSettled, Show } from "solid-js";
import type { ItemId, LibraryFilter, LibraryItem, LibraryResults } from "../desktop/bindings";
import { formatPublished } from "../channels/date";
import { FavoriteMark, OrganizeMenuItems } from "../organize/menu-items";
import { MultiviewMenuItem } from "../player/multiview/menu-item";
import { Alert } from "../ui/components/alert";
import { Avatar } from "../ui/components/avatar";
import { Button } from "../ui/components/button";
import { Empty } from "../ui/components/empty";
import { SearchField } from "../ui/components/field";
import { PageTitle } from "../ui/components/heading";
import { MenuItem } from "../ui/components/menu";
import { Segmented } from "../ui/components/segmented";
import { formatClock } from "../ui/format";
import { Page, Panel } from "../ui/layout/panel";
import { ResultRow, ResultRowsSkeleton } from "../ui/layout/result-row";
import type { LibrarySource } from "./source";
import styles from "./library-screen.module.css";

const filters: { value: LibraryFilter; label: string }[] = [
  { value: "all", label: "전체" },
  { value: "saved", label: "보존됨" },
  { value: "metadataOnly", label: "메타데이터만" },
];
/** Typing waits this long before it searches. Enter searches at once. */
const pause = 150;

export function LibraryScreen(props: { source: LibrarySource }) {
  const [draft, setDraft] = createSignal("");
  const [text, setText] = createSignal("");
  const [filter, setFilter] = createSignal<LibraryFilter>("all");
  const [problem, setProblem] = createSignal<string>();
  const results = createMemo(() => props.source.search({ text: text(), filter: filter() }));
  let timer: number | undefined;
  function search(value: string, delay: number) {
    window.clearTimeout(timer);
    timer = window.setTimeout(() => setText(value.trim()), delay);
  }
  onSettled(() => () => window.clearTimeout(timer));
  function run(task: Promise<void>) {
    setProblem(undefined);
    void task.catch((error) => setProblem(String(error)));
  }
  const open = (id: ItemId) => run(props.source.open(id));
  const reveal = (id: ItemId) => run(props.source.reveal(id));
  return (
    <Panel>
      <Page>
        <PageTitle>검색</PageTitle>
        <div class={styles.bar}>
          <div class={styles.field}>
            <SearchField
              label="제목, 채널 이름, 태그로 찾기"
              value={draft()}
              onInput={(value) => {
                setDraft(value);
                search(value, pause);
              }}
              onSubmit={() => search(draft(), 0)}
            />
          </div>
          <Segmented label="보존 상태" value={filter()} options={filters} onChange={setFilter} />
        </div>
        <Show when={problem()}>
          {(message) => (
            <div class={styles.problem}>
              <Alert
                tone="danger"
                title="요청을 처리하지 못했어요"
                action={<Button onClick={() => setProblem(undefined)}>닫기</Button>}
              >
                {message()}
              </Alert>
            </div>
          )}
        </Show>
        <Errored
          fallback={(error, retry) => (
            <Alert
              tone="danger"
              title="검색하지 못했어요"
              action={<Button onClick={retry}>다시 시도</Button>}
            >
              {String(error())}
            </Alert>
          )}
        >
          <Loading
            fallback={
              <div class={styles.loading}>
                <ResultRowsSkeleton label="항목 불러오는 중" />
              </div>
            }
          >
            <Results
              results={results()}
              filter={filter()}
              searched={text() !== ""}
              source={props.source}
              onShowAll={() => setFilter("all")}
              onOpen={open}
              onReveal={reveal}
            />
          </Loading>
        </Errored>
      </Page>
    </Panel>
  );
}

function Results(props: {
  results: LibraryResults;
  filter: LibraryFilter;
  searched: boolean;
  source: LibrarySource;
  onShowAll: () => void;
  onOpen: (id: ItemId) => void;
  onReveal: (id: ItemId) => void;
}) {
  const total = () => props.results.counts[props.filter];
  const empty = () => !props.searched && props.results.counts.all === 0;
  return (
    <Show
      when={props.results.items.length > 0}
      fallback={
        <Show
          when={!empty()}
          fallback={
            <Empty icon="search" title="아직 찾을 항목이 없어요">
              채널을 등록하거나 파일을 가져오면 여기서 찾을 수 있어요.
            </Empty>
          }
        >
          <Empty
            icon="search"
            title="찾은 결과가 없어요"
            action={
              <Show when={props.filter !== "all" && props.results.counts.all > 0}>
                <Button onClick={() => props.onShowAll()}>전체 보기</Button>
              </Show>
            }
          >
            다른 말로 찾거나 글자를 줄여 보세요.
          </Empty>
        </Show>
      }
    >
      <p class={styles.summary}>
        항목 {total()}개
        <Show when={total() > props.results.items.length}>
          {" "}
          · 앞의 {props.results.items.length}개만 보여요. 검색어를 더 입력해 보세요.
        </Show>
      </p>
      <ul class={styles.rows}>
        <For each={props.results.items} keyed={(item) => item.id}>
          {(item) => (
            <Row
              item={item()}
              source={props.source}
              onOpen={props.onOpen}
              onReveal={props.onReveal}
            />
          )}
        </For>
      </ul>
    </Show>
  );
}

function Row(props: {
  item: LibraryItem;
  source: LibrarySource;
  onOpen: (id: ItemId) => void;
  onReveal: (id: ItemId) => void;
}) {
  const playable = () => props.item.media === "saved";
  const status = () => (props.item.media === "metadataOnly" ? undefined : props.item.media);
  const menu = () => (
    <>
      <Show when={playable()}>
        <MultiviewMenuItem item={props.item.id} title={props.item.title} />
      </Show>
      <OrganizeMenuItems item={props.item.id} />
      <Show when={playable()}>
        <MenuItem icon="play" onSelect={() => props.onOpen(props.item.id)}>
          기본 플레이어로 열기
        </MenuItem>
        <MenuItem icon="play" onSelect={() => (location.hash = `play/${props.item.id}`)}>
          앱에서 재생
        </MenuItem>
      </Show>
      <MenuItem icon="folder" onSelect={() => props.onReveal(props.item.id)}>
        폴더 열기
      </MenuItem>
    </>
  );
  return (
    <ResultRow
      title={props.item.title}
      onOpen={playable() ? () => props.onOpen(props.item.id) : undefined}
      image={props.source.thumbnailUrl(props.item)}
      status={status()}
      badge={
        props.item.durationSeconds === null ? undefined : formatClock(props.item.durationSeconds)
      }
      menu={menu}
    >
      <p class={styles.channel}>
        <Avatar name={props.item.channelName} size="sm" />
        <span>{props.item.channelName}</span>
        <FavoriteMark item={props.item.id} />
      </p>
      <p class={styles.meta}>
        {props.item.source ? "YouTube" : "로컬 파일"} ·{" "}
        {formatPublished(props.item.published).label}
      </p>
    </ResultRow>
  );
}
