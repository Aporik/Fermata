import { Show } from "solid-js";
import type { SpeechModel } from "../desktop/bindings";
import { modelNeeds } from "../downloads/describe";
import { Read } from "../ui/components/read";
import { SettingBox, SettingRow } from "../ui/components/setting-row";
import { Bar } from "../ui/components/skeleton";
import skeleton from "../ui/components/skeleton.module.css";
import { downloadOf, DownloadNote, FileButton } from "./model-file";
import type { SpeechModels } from "./models";

/** The one model that recognizes speech, which the button brings or deletes. */
export function SpeechModelRow(props: { models: SpeechModels }) {
  return (
    <Read
      from={props.models.reading}
      failure="음성 인식 모델을 읽지 못했어요"
      loading={
        <div class={skeleton.place} role="status" aria-label="음성 인식 모델 불러오는 중">
          <SettingBox>
            <SettingRow name={<Bar width="120px" />} note={<Bar width="160px" />} />
          </SettingBox>
        </div>
      }
    >
      {(model) => (
        <SettingBox>
          <SettingRow name={model().name} note={<Note model={model()} />}>
            <FileButton
              id="setting-speech-model"
              model={model()}
              onDownload={props.models.download}
              onCancel={props.models.cancel}
              onRemove={props.models.remove}
            />
          </SettingRow>
        </SettingBox>
      )}
    </Read>
  );
}

function Note(props: { model: SpeechModel }) {
  return (
    <Show when={downloadOf(props.model.state)} fallback={modelNeeds(props.model)}>
      {(download) => <DownloadNote size={props.model.size} download={download()} />}
    </Show>
  );
}
