import {
  createContext,
  createMemo,
  createSignal,
  Errored,
  For,
  Loading,
  Show,
  useContext,
} from "solid-js";
import { toast } from "@ui-sdk/solid/toast";
import type { ItemId, SingingInput, VersionId } from "../desktop/bindings";
import { Alert } from "../ui/components/alert";
import { Button, ButtonPlace } from "../ui/components/button";
import { Dialog } from "../ui/components/dialog";
import { MenuItem } from "../ui/components/menu";
import { Select, SelectPlace } from "../ui/components/select";
import skeleton from "../ui/components/skeleton.module.css";
import { formatClock } from "../ui/format";
import { AgainLabel } from "./again-label";
import type { DownloadsSource } from "./source";
import styles from "./singing.module.css";

export interface Request {
  item: ItemId;
  title: string;
  version?: VersionId | null;
}
export const Singing = createContext<(request: Request) => void>();

/** What a request for `version` analyzes, else the representative. */
export function singingInput(inputs: SingingInput[], version: Request["version"]) {
  return (
    inputs.find((input) => input.version === version) ??
    inputs.find((input) => input.primary) ??
    inputs.at(0)
  );
}

/** `analyzed` once what it opens on has a result. */
export function SingingMenuItem(props: Request & { analyzed: boolean | undefined }) {
  const open = useContext(Singing);
  return (
    <Show when={open}>
      <MenuItem
        icon="music"
        onSelect={() => open?.({ item: props.item, title: props.title, version: props.version })}
      >
        <AgainLabel done={props.analyzed} first="노래 구간 분석" again="노래 구간 다시 분석" />
      </MenuItem>
    </Show>
  );
}

export function SingingDialog(props: {
  request: Request;
  source: DownloadsSource;
  close: () => void;
}) {
  const inputs = createMemo(() => props.source.singingInputs(props.request.item));
  const [choice, setChoice] = createSignal<VersionId | null>();
  const chosen = createMemo(() =>
    singingInput(inputs(), choice() === undefined ? props.request.version : choice()),
  );
  const options = createMemo(() =>
    inputs().map((t, i) => ({
      value: t.version ?? "remote",
      label:
        t.version === null ? "YouTube 오디오" : t.primary ? "대표 파일" : "저장 파일 " + (i + 1),
    })),
  );
  async function start() {
    const target = chosen();
    if (!target?.available) return;
    try {
      await props.source.analyzeSinging(props.request.item, target.version);
      props.close();
      toast.success("다운로드에서 분석 진행 상황을 확인하세요.");
    } catch {
      toast.error("분석을 시작하지 못했어요.");
    }
  }
  return (
    <Dialog
      open
      onOpenChange={(open) => {
        if (!open) props.close();
      }}
      title="노래 구간 분석"
      description={props.request.title}
    >
      <Errored fallback={<Alert tone="danger" title="분석 결과를 읽지 못했어요." />}>
        <Loading
          fallback={
            <div
              class={[styles.content, skeleton.place]}
              role="status"
              aria-label="분석 대상 불러오는 중"
            >
              <SelectPlace label="분석 대상" />
              <ButtonPlace icon="music">분석 시작</ButtonPlace>
            </div>
          }
        >
          <div class={styles.content}>
            <Show when={chosen()}>
              {(input) => (
                <>
                  <Select
                    label="분석 대상"
                    options={options()}
                    value={input().version ?? "remote"}
                    onChange={(value) => setChoice(value === "remote" ? null : value)}
                  />
                  <Show when={input().result}>
                    {(result) => (
                      <div class={styles.ranges}>
                        <span>노래 구간 {result().audio.spans.length}개</span>
                        <For each={result().audio.spans}>
                          {(span) => (
                            <div>
                              {formatClock(span.start ?? 0)} – {formatClock(span.end ?? 0)}
                            </div>
                          )}
                        </For>
                      </div>
                    )}
                  </Show>
                  <Button
                    icon="music"
                    variant="primary"
                    disabled={!input().available}
                    onClick={start}
                  >
                    {input().result ? "다시 분석" : "분석 시작"}
                  </Button>
                </>
              )}
            </Show>
          </div>
        </Loading>
      </Errored>
    </Dialog>
  );
}
