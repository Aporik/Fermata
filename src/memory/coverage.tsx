import { Match, Show, Switch } from "solid-js";
import type { ChannelMemoryOverview, EmbeddingModelState } from "../desktop/bindings";
import { Button } from "../ui/components/button";
import { ErrorText } from "../ui/components/error-text";
import { Icon } from "../ui/components/icon";
import { Popover } from "../ui/components/popover";
import { Progress } from "../ui/components/progress";
import { formatWhole } from "../ui/format";
import type { Memory } from "./memory";
import styles from "./memory-bar.module.css";

/** How many broadcasts can be searched, over what lets them be searched by meaning. */
export function Coverage(props: { memory: Memory; overview: ChannelMemoryOverview }) {
  return (
    <Popover
      title="검색 범위"
      align="end"
      trigger={(trigger) => (
        <Button {...trigger} size="sm" variant="ghost">
          <Show when={props.overview.indexing.running}>
            <Icon name="loading" size={14} />
          </Show>
          <span class={styles.count}>
            {formatWhole(props.overview.totalItems)}개 중 {formatWhole(props.overview.indexed)}개
          </span>
        </Button>
      )}
    >
      <div class={styles.coverage}>
        <div class={styles.facts}>
          <span>인덱싱</span>
          <span>
            {formatWhole(props.overview.indexed)}/{formatWhole(props.overview.totalItems)}
          </span>
          <span>의미 검색</span>
          <span>
            {formatWhole(props.overview.embedded)}/{formatWhole(props.overview.indexed)}
          </span>
        </div>
        <div class={styles.work}>
          <Show
            when={props.overview.indexing.running}
            fallback={<Model memory={props.memory} overview={props.overview} />}
          >
            <Running memory={props.memory} overview={props.overview} />
          </Show>
        </div>
      </div>
    </Popover>
  );
}

function Running(props: { memory: Memory; overview: ChannelMemoryOverview }) {
  const run = () => props.overview.indexing;
  return (
    <>
      <Progress
        label={run().total ? `${run().done} / ${run().total}` : "방송 읽는 중"}
        value={run().total ? (run().done / run().total) * 100 : null}
        labelled
      />
      <Button size="sm" onClick={props.memory.cancelIndexing}>
        취소
      </Button>
    </>
  );
}

function Model(props: { memory: Memory; overview: ChannelMemoryOverview }) {
  /** The model's state where it is `state`. */
  function when<S extends EmbeddingModelState["state"]>(state: S) {
    const model = props.overview.embeddingModel;
    return isIn(model, state) ? model : undefined;
  }
  return (
    <>
      <Show when={props.overview.indexing.error}>
        {(error) => (
          <p>
            <ErrorText error={error()} text="인덱싱을 끝내지 못했어요. 다시 시도하세요." />
          </p>
        )}
      </Show>
      <Switch>
        <Match when={when("notInstalled")}>
          {(model) => (
            <>
              <p>모델을 받으면 단어가 달라도 뜻이 비슷한 말을 찾아요.</p>
              <Button size="sm" icon="download" onClick={() => props.memory.prepareModel()}>
                의미 검색 모델 받기 (약 {Math.round(model().size / 1024 ** 2)} MB)
              </Button>
            </>
          )}
        </Match>
        <Match when={when("downloading")}>
          {(model) => (
            <>
              <Progress label="의미 검색 모델 받는 중" value={model().percent} />
              <Show when={model().retrying}>
                <p>다운로드가 멈췄어요. 잠시 뒤 다시 시도해요.</p>
                <Button size="sm" onClick={props.memory.retryModel}>
                  지금 다시 시도
                </Button>
              </Show>
            </>
          )}
        </Match>
        <Match when={when("preparing")}>
          <p>모델 준비 중</p>
        </Match>
        <Match when={when("ready")}>
          <Button size="sm" onClick={props.memory.index}>
            {props.overview.embedded ? "다시 인덱싱" : "인덱싱 시작"}
          </Button>
        </Match>
        <Match when={when("failed")}>
          <p>의미 검색 모델을 실행하지 못했어요. 지금은 단어로만 찾아요.</p>
          <Button size="sm" onClick={props.memory.retryModel}>
            다시 시도
          </Button>
        </Match>
      </Switch>
    </>
  );
}

function isIn<S extends EmbeddingModelState["state"]>(
  model: EmbeddingModelState,
  state: S,
): model is Extract<EmbeddingModelState, { state: S }> {
  return model.state === state;
}
