import { createSignal, For, Show } from "solid-js";
import type { CheckDto, PromotionDto } from "../desktop/bindings";
import { Alert } from "../ui/components/alert";
import { Button } from "../ui/components/button";
import { SectionHead } from "../ui/components/heading";
import { origins, uncertainReason, version } from "./describe";
import type { Live } from "./live";
import styles from "./review.module.css";

/**
 * Live items whose comparison could not tell, with both versions kept whole. Reviewing them is
 * optional, and nothing waits on it.
 */
export function LiveReview(props: { live: Live }) {
  const [problem, setProblem] = createSignal<string>();
  function open(item: string, id: string) {
    setProblem(undefined);
    props.live.play(item, id).catch((error: unknown) => setProblem(String(error)));
  }
  return (
    <Show when={props.live.review().length}>
      <section class={styles.review}>
        <SectionHead note="선택" count={props.live.review().length}>
          비교하지 못한 라이브
        </SectionHead>
        <p class={styles.note}>
          두 버전을 모두 그대로 보존했어요. 원할 때 열어서 비교해 보세요. 기다리는 작업은 없어요.
        </p>
        <Show when={problem()}>
          {(message) => (
            <Alert
              tone="danger"
              title="파일을 열지 못했어요"
              action={<Button onClick={() => setProblem(undefined)}>닫기</Button>}
            >
              {message()}
            </Alert>
          )}
        </Show>
        <ul class={styles.rows}>
          <For each={props.live.review()}>
            {(entry) => (
              <ReviewRow
                promotion={entry.promotion}
                check={entry.check}
                onShow={() => props.live.show(entry.promotion.item)}
                onOpen={(id) => open(entry.promotion.item, id)}
              />
            )}
          </For>
        </ul>
      </section>
    </Show>
  );
}

function ReviewRow(props: {
  promotion: PromotionDto;
  check: CheckDto;
  onShow: () => void;
  onOpen: (version: string) => void;
}) {
  const sides = () =>
    [props.check.against, props.check.candidate].flatMap((id) => {
      const found = version(props.promotion, id);
      return found ? [found] : [];
    });
  return (
    <li class={styles.row}>
      <div class={styles.text}>
        <button type="button" class={styles.title} onClick={() => props.onShow()}>
          {props.promotion.title}
        </button>
        <span class={styles.reason}>{uncertainReason(props.check)}</span>
      </div>
      <div class={styles.actions}>
        <For each={sides()}>
          {(side) => (
            <Button size="sm" icon="play" onClick={() => props.onOpen(side.id)}>
              {origins[side.origin]} 열기
            </Button>
          )}
        </For>
      </div>
    </li>
  );
}
