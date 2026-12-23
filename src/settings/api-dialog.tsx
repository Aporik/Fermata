import { toast } from "@ui-sdk/solid/toast";
import { createSignal, flush, onFlush, onSettled, Show, untrack } from "solid-js";
import type { ApiConnection, ApiProblem, ModelPurpose } from "../desktop/bindings";
import { apiProblems } from "../downloads/api-problems";
import type { DownloadsSource } from "../downloads/source";
import { Alert } from "../ui/components/alert";
import { Button } from "../ui/components/button";
import { CancelButton, Dialog } from "../ui/components/dialog";
import { Field } from "../ui/components/field";
import { SuggestField } from "../ui/components/suggest-field";
import styles from "./api-dialog.module.css";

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
 * The one connection to a service, checked for one purpose at a time. Closing it stops a check.
 */
export function ApiDialog(props: {
  purpose: ModelPurpose;
  source: DownloadsSource;
  saved: ApiConnection | null;
  onClose: () => void;
  onSaved: () => void;
}) {
  // The connection as it was when the dialog opened, as the section reads it again every second.
  const saved = untrack(() => props.saved);
  const [address, setAddress] = createSignal(saved?.address ?? "");
  const [key, setKey] = createSignal("");
  const [model, setModel] = createSignal(saved?.model ?? "");
  const [models, setModels] = createSignal<string[]>([]);
  const [checking, setChecking] = createSignal(false);
  const [failure, setFailure] = createSignal<{ place: Place; text: string }>();
  const [forgetting, setForgetting] = createSignal(false);
  let forgetButton: HTMLElement | undefined;
  let keepButton: HTMLElement | undefined;
  let modelInput: HTMLInputElement | undefined;
  let closed = false;
  let waiting = false;
  // Leaving Settings closes the dialog too.
  onSettled(() => () => {
    closed = true;
    if (waiting) void props.source.stopApiCheck().catch(() => {});
  });

  const errorAt = (place: Place) => (failure()?.place === place ? failure()?.text : undefined);

  async function connect() {
    if (checking() || !address().trim()) return;
    waiting = true;
    setChecking(true);
    setFailure(undefined);
    try {
      const { problem, models } = await props.source.connectLanguageApi(
        props.purpose,
        address().trim(),
        key().trim() || null,
        model().trim(),
      );
      if (closed) return;
      if (!problem) return props.onSaved();
      setModels(models);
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

  /** Swaps the page. The pressed button goes away, so its counterpart takes the focus. */
  function askToForget(asking: boolean) {
    setForgetting(asking);
    flush();
    (asking ? keepButton : forgetButton)?.focus();
  }

  async function forget() {
    try {
      await props.source.forgetApi();
      props.onSaved();
    } catch {
      toast.error("API 연결을 지우지 못했어요.");
    }
  }

  return (
    <Dialog
      open
      title={forgetting() ? "API 연결을 지울까요?" : "API 연결"}
      description={forgetting() ? "저장된 주소와 API 키를 지워요." : sent[props.purpose]}
      onOpenChange={(open, reason) => {
        if (open) return;
        if (!forgetting()) props.onClose();
        // The second press of a double click lands beside the question, which is smaller.
        else if (reason !== "outside-press") askToForget(false);
      }}
      actions={
        <Show
          when={!forgetting()}
          fallback={
            <>
              <Button
                ref={(element: HTMLElement) => (keepButton = element)}
                variant="outline"
                onClick={() => askToForget(false)}
              >
                취소
              </Button>
              <Button variant="danger" onClick={forget}>
                연결 지우기
              </Button>
            </>
          }
        >
          <Show when={saved}>
            {(saved) => (
              <span class={styles.aside}>
                <Button
                  variant="ghost"
                  icon="unlink"
                  ref={(element: HTMLElement) => (forgetButton = element)}
                  disabled={saved().used || checking()}
                  onClick={() => askToForget(true)}
                >
                  연결 지우기
                </Button>
              </span>
            )}
          </Show>
          <CancelButton />
          <Button
            type="submit"
            form="api-connection"
            variant="primary"
            icon={checking() ? "loading" : undefined}
            disabled={checking() || !address().trim()}
          >
            연결 확인
          </Button>
        </Show>
      }
    >
      <form
        id="api-connection"
        class={styles.form}
        hidden={forgetting()}
        onSubmit={(event) => {
          event.preventDefault();
          void connect();
        }}
      >
        <Field
          label="주소"
          placeholder="https://api.example.com/v1"
          spellcheck={false}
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
          placeholder="모델 이름"
          value={model()}
          suggestions={models()}
          error={errorAt("model")}
          disabled={checking()}
          ref={(input) => (modelInput = input)}
          onValueChange={setModel}
        />
        <Show when={errorAt("form")}>{(text) => <Alert tone="danger" title={text()} />}</Show>
      </form>
    </Dialog>
  );
}

/** The saved key goes only to the server it was entered for. */
function origin(address: string) {
  return URL.parse(address)?.origin;
}
