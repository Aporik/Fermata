import { DialogClose } from "@ui-sdk/solid/dialog";
import type { ComponentProps } from "solid-js";
import { Button } from "../../ui/components/button";
import { Dialog } from "../../ui/components/dialog";
import { Field } from "../../ui/components/field";
import { later } from "./later";
import styles from "./drafts.module.css";

export function AddChannel(props: { trigger: ComponentProps<typeof Dialog>["trigger"] }) {
  return (
    <Dialog
      title="채널 추가"
      description="채널 주소를 붙여 넣으면 이름과 최근 영상을 먼저 가져와요."
      trigger={props.trigger}
      actions={
        <>
          <DialogClose
            render={(close) => (
              <Button {...close} variant="outline">
                취소
              </Button>
            )}
          />
          <DialogClose
            action={later}
            render={(close) => (
              <Button {...close} variant="primary">
                추가
              </Button>
            )}
          />
        </>
      }
    >
      <div class={styles.form}>
        <Field label="채널 주소" placeholder="https://www.youtube.com/@channel" />
      </div>
    </Dialog>
  );
}
