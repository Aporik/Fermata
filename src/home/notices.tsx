import { createMemo, For, Show, useContext } from "solid-js";
import type { Downloads } from "../downloads/downloads";
import { problemWords, type Problem } from "../settings/problems";
import { SettingsContext } from "../settings/target";
import { Alert } from "../ui/components/alert";
import { Button } from "../ui/components/button";
import styles from "./home-screen.module.css";

const time = new Intl.DateTimeFormat("ko-KR", { timeStyle: "short" });

/** What keeps Fermata from collecting, with where to fix it. */
export function Notices(props: { problems: Problem[]; downloads: Downloads }) {
  const settings = useContext(SettingsContext);
  /** When the last save that YouTube turned away for its rate tries again. */
  const limited = createMemo(() =>
    props.downloads
      .items()
      .flatMap((item) => {
        const save = props.downloads.status(item);
        return save?.state === "retrying" &&
          save.at &&
          (save.reason === "limited" || save.reason === "botCheck")
          ? [save.at]
          : [];
      })
      .sort((a, b) => Date.parse(a) - Date.parse(b))
      .at(-1),
  );
  return (
    <div class={styles.notices}>
      <For each={props.problems} keyed={(problem) => problem.kind}>
        {(problem) => {
          const words = () => problemWords[problem().kind];
          const saves = () => {
            const found = problem();
            return "saves" in found ? found.saves : 0;
          };
          return (
            <Alert
              tone="warning"
              icon={words().icon}
              title={words().title}
              action={
                <Button variant="outline" onClick={() => settings.open(words().target)}>
                  {words().fix}
                </Button>
              }
            >
              <Show when={saves()} fallback={words().note}>
                영상 {saves()}개를 받지 못하고 있어요.
              </Show>
            </Alert>
          );
        }}
      </For>
      <Show when={limited()}>
        {(at) => (
          <Alert tone="warning" title="YouTube가 요청을 제한하고 있어요">
            {time.format(new Date(at()))} 이후 다시 받아요.
          </Alert>
        )}
      </Show>
    </div>
  );
}
