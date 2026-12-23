import { toast } from "@ui-sdk/solid/toast";
import {
  createEffect,
  createSignal,
  createUniqueId,
  onFlush,
  onSettled,
  Show,
  untrack,
} from "solid-js";
import type { ApiProblem, ModelPurpose } from "../desktop/bindings";
import { apiProblems } from "../downloads/api-problems";
import { Alert } from "../ui/components/alert";
import { Button } from "../ui/components/button";
import { Field } from "../ui/components/field";
import { SuggestField } from "../ui/components/suggest-field";
import styles from "./api-page.module.css";
import { PaneHead } from "./pane-head";
import type { ApiConnecting } from "./target";

type Place = "address" | "key" | "model" | "form";

/** The field that has to change. */
const places: Partial<Record<ApiProblem, Place>> = {
  address: "address",
  insecure: "address",
  unreachable: "address",
  key: "key",
  model: "model",
};

/** What leaves this PC for the service. */
const sent: Record<ModelPurpose, string> = {
  summary: "요약할 내용을 입력한 주소로 보내요.",
  translation: "번역할 자막과 채팅을 입력한 주소로 보내요.",
};

/**
 * The one connection to a service, checked for one purpose at a time. Stands in place of its
 * category. Leaving it stops a check and drops what was typed.
 */
export function ApiPage(props: {
  page: ApiConnecting;
  onForget: () => void;
  onBack: () => void;
  onSaved: () => void;
}) {
  // One page serves one opening, and the connection is the one it opened with.
  const { models, saved } = untrack(() => props.page);
  const title = createUniqueId();
  const about = createUniqueId();
  const [address, setAddress] = createSignal(saved?.address ?? "");
  const [key, setKey] = createSignal("");
  const [model, setModel] = createSignal(saved?.model ?? "");
  /** What the service offers. */
  const [names, setNames] = createSignal<string[]>([]);
  const [checking, setChecking] = createSignal(false);
  const [failure, setFailure] = createSignal<{ place: Place; text: string }>();
  let addressInput: HTMLInputElement | undefined;
  let modelInput: HTMLInputElement | undefined;
  let forgetButton: HTMLElement | undefined;
  let keepButton: HTMLElement | undefined;
  let closed = false;
  let waiting = false;
  // Leaving Settings closes the page too.
  onSettled(() => () => {
    closed = true;
    if (waiting)
      void models
        .source()
        .stopApiCheck()
        .catch(() => {});
  });
  // What was pressed goes away with its step, so the next step takes the focus.
  createEffect(
    () => props.page.forgetting,
    (forgetting, before) => {
      if (forgetting) keepButton?.focus();
      else if (before) forgetButton?.focus();
      else addressInput?.focus();
    },
  );

  const errorAt = (place: Place) => (failure()?.place === place ? failure()?.text : undefined);

  async function connect() {
    if (checking() || !address().trim()) return;
    waiting = true;
    setChecking(true);
    setFailure(undefined);
    try {
      const { problem, models: offered } = await models
        .source()
        .connectLanguageApi(models.purpose, address().trim(), key().trim() || null, model().trim());
      if (closed) return;
      if (!problem) return props.onSaved();
      setNames(offered);
      const unnamed = problem === "model" && !model().trim();
      setFailure({
        place: places[problem] ?? "form",
        text: unnamed ? "모델 이름을 넣으세요" : apiProblems[problem],
      });
      // Focus opens the list of names, once the field is enabled again.
      if (problem === "model") onFlush(() => modelInput?.focus());
    } catch {
      if (!closed) setFailure({ place: "form", text: "설정을 저장하지 못했어요" });
    } finally {
      waiting = false;
      if (!closed) setChecking(false);
    }
  }

  async function forget() {
    try {
      await models.source().forgetApi();
      props.onSaved();
    } catch {
      toast.error("API 연결을 지우지 못했어요.");
    }
  }

  return (
    <>
      <div
        role="group"
        aria-labelledby={title}
        aria-describedby={about}
        hidden={props.page.forgetting}
      >
        <PaneHead id={title} title="API 연결" onBack={props.onBack} />
        <p id={about} class={styles.about}>
          {sent[models.purpose]}
        </p>
        <form
          class={styles.form}
          onSubmit={(event) => {
            event.preventDefault();
            void connect();
          }}
        >
          <Field
            label="주소"
            placeholder="https://api.example.com/v1"
            spellcheck={false}
            ref={(input: HTMLInputElement) => (addressInput = input)}
            value={address()}
            error={errorAt("address")}
            disabled={checking()}
            onValueChange={(value) => setAddress(value)}
          />
          <Field
            label="API 키"
            type="password"
            autocomplete="off"
            placeholder={
              saved?.keyed && origin(address()) === origin(saved.address) ? "저장됨" : "필요할 때만"
            }
            value={key()}
            error={errorAt("key")}
            disabled={checking()}
            onValueChange={(value) => setKey(value)}
          />
          <SuggestField
            label="모델"
            value={model()}
            suggestions={names()}
            error={errorAt("model")}
            disabled={checking()}
            ref={(input) => (modelInput = input)}
            onValueChange={setModel}
          />
          <Show when={errorAt("form")}>{(text) => <Alert tone="danger" title={text()} />}</Show>
          <div class={styles.actions}>
            <Show when={saved}>
              {(saved) => (
                <span class={styles.aside}>
                  <Button
                    variant="ghost"
                    icon="unlink"
                    ref={(element: HTMLElement) => (forgetButton = element)}
                    disabled={saved().used || checking()}
                    onClick={() => props.onForget()}
                  >
                    연결 지우기
                  </Button>
                </span>
              )}
            </Show>
            <Button variant="outline" onClick={() => props.onBack()}>
              취소
            </Button>
            <Button
              type="submit"
              variant="primary"
              icon={checking() ? "loading" : undefined}
              disabled={checking() || !address().trim()}
            >
              연결 확인
            </Button>
          </div>
        </form>
      </div>
      <Show when={props.page.forgetting}>
        <Forget
          keepRef={(element) => (keepButton = element)}
          onBack={() => props.onBack()}
          onForget={forget}
        />
      </Show>
    </>
  );
}

/** Asks before the connection goes for good. */
function Forget(props: {
  keepRef: (element: HTMLElement) => void;
  onBack: () => void;
  onForget: () => Promise<void>;
}) {
  const title = createUniqueId();
  const about = createUniqueId();
  return (
    <div role="group" aria-labelledby={title} aria-describedby={about}>
      <PaneHead id={title} title="API 연결을 지울까요?" onBack={props.onBack} />
      <p id={about} class={styles.about}>
        저장된 주소와 API 키를 지워요.
      </p>
      <div class={styles.actions}>
        <Button ref={props.keepRef} variant="outline" onClick={() => props.onBack()}>
          취소
        </Button>
        <Button variant="danger" onClick={() => props.onForget()}>
          연결 지우기
        </Button>
      </div>
    </div>
  );
}

/** The saved key goes only to the server it was entered for. */
function origin(address: string) {
  return URL.parse(address)?.origin;
}
