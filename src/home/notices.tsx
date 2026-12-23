import { For, Show, useContext } from "solid-js";
import { problemWords, type Problem } from "../settings/problems";
import { SettingsContext } from "../settings/target";
import { Alert } from "../ui/components/alert";
import { Button } from "../ui/components/button";
import styles from "./home-screen.module.css";

/** What keeps Fermata from collecting, with where to fix it. */
export function Notices(props: { problems: Problem[] }) {
  const settings = useContext(SettingsContext);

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
                영상 {saves()}개를 다운로드하지 못하고 있어요.
              </Show>
            </Alert>
          );
        }}
      </For>
    </div>
  );
}
