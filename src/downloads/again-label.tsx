import { Errored, Loading } from "solid-js";

/** The name of an action, `again` once it is `done`. It stays `first` while that is read. */
export function AgainLabel(props: { done: boolean | undefined; first: string; again: string }) {
  return (
    <Errored fallback={props.first}>
      <Loading fallback={props.first}>{props.done ? props.again : props.first}</Loading>
    </Errored>
  );
}
