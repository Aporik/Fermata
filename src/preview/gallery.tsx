import { For } from "solid-js";
import { BrandBadge, BrandMark } from "../ui/components/brand";
import { Icon, icons, type IconName } from "../ui/components/icon";
import { StatusChip, statuses, type Status } from "../ui/components/status";
import styles from "./gallery.module.css";

const surfaces = ["--surface", "--raised", "--hover", "--active", "--press", "--primary"];
const textSizes = ["--text-badge", "--text-xs", "--text-sm", "--text-base", "--text-xl"];

export function Gallery() {
  return (
    <main class={styles.gallery}>
      <section class={styles.group}>
        <h2>브랜드</h2>
        <div class={styles.row}>
          <BrandBadge />
          <BrandMark size={48} />
        </div>
      </section>
      <section class={styles.group}>
        <h2>면과 글자</h2>
        <div class={styles.row}>
          <For each={surfaces}>
            {(token) => (
              <div class={styles.swatch}>
                <div style={{ background: `var(${token})` }} />
                {token}
              </div>
            )}
          </For>
        </div>
        <For each={textSizes}>
          {(token) => (
            <p style={{ "font-size": `var(${token})` }}>느린 오후 Fermata ひととき 0123</p>
          )}
        </For>
      </section>
      <section class={styles.group}>
        <h2>아이콘</h2>
        <div class={styles.row}>
          <For each={Object.keys(icons) as IconName[]}>
            {(name) => <Icon name={name} size={20} />}
          </For>
        </div>
      </section>
      <section class={styles.group}>
        <h2>상태</h2>
        <div class={styles.row}>
          <For each={Object.keys(statuses) as Status[]}>
            {(status) => <StatusChip status={status} />}
          </For>
        </div>
      </section>
    </main>
  );
}
