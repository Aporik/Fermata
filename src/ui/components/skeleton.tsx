import styles from "./skeleton.module.css";

/** Stands for one line of text. It takes the size of the text from the element around it. */
export function Bar(props: { width: string }) {
  return <span class={styles.bar} style={{ width: props.width }} aria-hidden="true" />;
}
