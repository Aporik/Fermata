import styles from "./brand.module.css";

/** The paths match src-tauri/icons/icon.svg. */
export function BrandMark(props: { size: number }) {
  return (
    <svg viewBox="1.585 5.5 20.83 12.8" width={props.size} fill="currentColor" aria-hidden="true">
      <path d="M2 16.5A10 11 0 0 1 22 16.5A0.9 0.9 0 0 1 20.2 16.5A8.2 6.2 0 0 0 3.8 16.5A0.9 0.9 0 0 1 2 16.5Z" />
      <circle cx="12" cy="15.4" r="2.9" />
    </svg>
  );
}

export function BrandBadge() {
  return (
    <span class={styles.badge}>
      <BrandMark size={16} />
    </span>
  );
}
