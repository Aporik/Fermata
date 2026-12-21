import type { JSX } from "@solidjs/web";
import {
  createContext,
  createSignal,
  omit,
  onSettled,
  Show,
  useContext,
  type ComponentProps,
} from "solid-js";
import { Avatar } from "../components/avatar";
import { BrandBadge } from "../components/brand";
import { Icon, type IconName } from "../components/icon";
import { Tooltip } from "../components/tooltip";
import { StatusChip } from "../components/status";
import styles from "./shell.module.css";

const Compact = createContext<() => boolean>(() => false);

/** The window frame. Its panel slot takes a `Panel`. */
export function Shell(props: {
  homeHref: string;
  search: JSX.Element;
  /** The pages at the top of the sidebar. */
  pages: JSX.Element;
  /** Scrolls between the pages and the footer. */
  lists: JSX.Element;
  sidebarFooter: JSX.Element;
  /** Collapses the sidebar at any window width. */
  compact: boolean;
  onMinimize?: () => void;
  onMaximize?: () => void;
  onClose?: () => void;
  children: JSX.Element;
}) {
  const narrow = matchMedia("(width < 1000px)");
  const [isNarrow, setNarrow] = createSignal(narrow.matches);
  onSettled(() => {
    const update = () => setNarrow(narrow.matches);
    narrow.addEventListener("change", update);
    return () => narrow.removeEventListener("change", update);
  });
  const compact = () => props.compact || isNarrow();

  return (
    <div class={styles.shell} data-compact={compact() ? "" : undefined}>
      <header class={styles.top} data-tauri-drag-region>
        <a class={styles.brand} href={props.homeHref} aria-label="Fermata 홈">
          <BrandBadge />
          <Show when={!compact()}>Fermata</Show>
        </a>
        <div class={styles.search}>{props.search}</div>
        <Show when={props.onMinimize && props.onMaximize && props.onClose}>
          <div class={styles.window}>
            <button type="button" aria-label="최소화" onClick={() => props.onMinimize?.()}>
              <Icon name="minimize" />
            </button>
            <button type="button" aria-label="최대화" onClick={() => props.onMaximize?.()}>
              <Icon name="maximize" size={14} />
            </button>
            <button
              type="button"
              aria-label="닫기"
              data-tone="live"
              onClick={() => props.onClose?.()}
            >
              <Icon name="close" size={18} />
            </button>
          </div>
        </Show>
      </header>
      <Compact value={compact}>
        <nav class={styles.sidebar} aria-label="주 메뉴">
          {props.pages}
          <div class={styles.lists}>{props.lists}</div>
          <div class={styles.footer}>{props.sidebarFooter}</div>
        </nav>
      </Compact>
      <div class={styles.panel}>{props.children}</div>
    </div>
  );
}

/** A collapsed sidebar shows only `compactIcon` when it is set, and the children otherwise. */
export function NavSection(props: {
  label: string;
  href: string;
  compactIcon?: IconName;
  current?: boolean;
  children: JSX.Element;
}) {
  const compact = useContext(Compact);
  return (
    <div class={styles.section} role="group" aria-label={props.label}>
      <Show when={!compact()}>
        <a class={styles.head} href={props.href}>
          {props.label}
          <Icon name="chevronRight" />
        </a>
      </Show>
      <Show when={compact() && props.compactIcon} fallback={props.children}>
        {(icon) => (
          <NavItem label={props.label} href={props.href} icon={icon()} current={props.current} />
        )}
      </Show>
    </div>
  );
}

/** Something to act on, in full while there is room. A collapsed sidebar keeps its action. */
export function NavNotice(props: { label: string; onAct: () => void; children: JSX.Element }) {
  const compact = useContext(Compact);
  return (
    <Show when={compact()} fallback={props.children}>
      <NavItem label={props.label} icon="warning" onClick={() => props.onAct()} />
    </Show>
  );
}

/** A link with `href`, otherwise a button that also takes the props of a dialog trigger. */
export function NavItem(
  props: Omit<
    ComponentProps<typeof Tooltip>,
    "class" | "style" | "children" | "render" | "side" | "disabled"
  > & {
    href?: string;
    icon?: IconName;
    /** Shows the avatar of `label` instead of an icon. */
    avatar?: { image?: string };
    current?: boolean;
    status?: "recording" | "collecting";
    /** How many things the page holds. */
    count?: number;
    /** Number of problems to look at. */
    alerts?: number;
  },
) {
  const compact = useContext(Compact);
  const rest = omit(
    props,
    "label",
    "href",
    "icon",
    "avatar",
    "current",
    "status",
    "count",
    "alerts",
  );
  const content = () => (
    <>
      <span class={styles.lead}>
        <Show when={props.avatar} fallback={<Icon name={props.icon!} size={18} />}>
          {(avatar) => <Avatar name={props.label} image={avatar().image} size="sm" />}
        </Show>
      </span>
      <span class={compact() ? styles.hidden : styles.label}>{props.label}</span>
      <Show when={props.count}>
        <span class={compact() ? styles.hidden : styles.count}>{props.count}</span>
      </Show>
      <Show when={props.alerts}>
        <span class={compact() ? styles.hidden : styles.alerts} data-tone="danger">
          <Icon name="error" size={14} />
          {props.alerts}
          <span class={styles.hidden}>개 문제</span>
        </span>
      </Show>
      <Show when={props.status === "collecting" && !compact()}>
        <StatusChip status="collecting" />
      </Show>
      <Show when={props.status === "recording"}>
        <span class={styles.live} data-tone="live" />
        <span class={styles.hidden}>녹화 중</span>
      </Show>
    </>
  );
  return (
    <Tooltip
      {...rest}
      label={
        props.status === "collecting"
          ? `${props.label} · 수집 중`
          : props.status === "recording"
            ? `${props.label} · 녹화 중`
            : props.label
      }
      side="right"
      disabled={!compact()}
      render={(trigger) => (
        <Show
          when={props.href}
          fallback={
            <button {...trigger} type="button" class={styles.item}>
              {content()}
            </button>
          }
        >
          {(href) => (
            <a
              {...trigger}
              class={styles.item}
              href={href()}
              aria-current={props.current ? "page" : undefined}
            >
              {content()}
            </a>
          )}
        </Show>
      )}
    />
  );
}
