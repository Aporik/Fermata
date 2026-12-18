import { createMemo, Errored, For, Loading, Show } from "solid-js";
import type { LibrarySource } from "../library/source";
import { Alert } from "../ui/components/alert";
import { Button } from "../ui/components/button";
import { Empty } from "../ui/components/empty";
import { PageTitle } from "../ui/components/heading";
import { Page, Panel } from "../ui/layout/panel";
import { ResultRowsSkeleton } from "../ui/layout/result-row";
import { ItemRow } from "./item-row";
import { fail, type Organizer } from "./organizer";
import styles from "./organize.module.css";

export function FavoritesScreen(props: { organizer: Organizer; library: LibrarySource }) {
  const listed = createMemo(() =>
    props.organizer.enqueue(() => props.organizer.source().favorites()),
  );
  // An item taken out leaves at once and comes back with its toast, until the screen reopens.
  const shown = () => listed().filter((item) => props.organizer.isFavorite(item.id));
  return (
    <Panel>
      <Page>
        <Errored
          fallback={(error, retry) => (
            <Alert
              tone="danger"
              title="즐겨찾기를 불러오지 못했어요"
              action={<Button onClick={retry}>다시 시도</Button>}
            >
              {String(error())}
            </Alert>
          )}
        >
          <Loading
            fallback={
              <>
                <PageTitle>즐겨찾기</PageTitle>
                <div class={styles.list}>
                  <ResultRowsSkeleton label="즐겨찾기 불러오는 중" />
                </div>
              </>
            }
          >
            <PageTitle count={shown().length}>즐겨찾기</PageTitle>
            <Show
              when={shown().length > 0}
              fallback={
                <Empty icon="favorite" title="즐겨찾기가 없어요">
                  항목 메뉴에서 즐겨찾기에 추가하면 여기에 모여요.
                </Empty>
              }
            >
              <ol class={styles.list}>
                <For each={shown()} keyed={(item) => item.id}>
                  {(item) => (
                    <ItemRow
                      item={item()}
                      library={props.library}
                      onProblem={(error) => fail(error, "열지 못했어요.")}
                    />
                  )}
                </For>
              </ol>
            </Show>
          </Loading>
        </Errored>
      </Page>
    </Panel>
  );
}
