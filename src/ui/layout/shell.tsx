import type { JSX } from "@solidjs/web";
import {
  createContext,
  createSignal,
  omit,
  onSettled,
  Repeat,
  Show,
  useContext,
  type ComponentProps,
} from "solid-js";
import { Avatar, AvatarPlace } from "../components/avatar";
import { BrandBadge } from "../components/brand";
import { Icon, type IconName } from "../components/icon";
import { Bar } from "../components/skeleton";
import skeleton from "../components/skeleton.module.css";
import { Tooltip } from "../components/tooltip";
import { StatusChip } from "../components/status";
import { formatWhole } from "../format";
import { useTitleBar, WindowButtons } from "./window-frame";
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
      <header class={styles.top} onMouseDown={useTitleBar()}>
        <a class={styles.brand} href={props.homeHref} aria-label="Fermata 홈">
          <BrandBadge />
          <Show when={!compact()}>Fermata</Show>
        </a>
        <div class={styles.search}>{props.search}</div>
        <WindowButtons />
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

/** A titled list. A collapsed sidebar shows it without the title. */
export function NavSection(props: { label: string; href: string; children: JSX.Element }) {
  const compact = useContext(Compact);
  return (
    <div class={styles.section} role="group" aria-label={props.label}>
      <Show when={!compact()}>
        <a class={styles.head} href={props.href}>
          {props.label}
          <Icon name="chevronRight" />
        </a>
      </Show>
      {props.children}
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
    /** Something to solve behind this item. A collapsed sidebar shows a dot. */
    problem?: string;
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
    "problem",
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
        <span class={compact() ? styles.hidden : styles.count}>
          {formatWhole(props.count ?? 0)}
        </span>
      </Show>
      <Show when={props.alerts}>
        <span class={compact() ? styles.hidden : styles.alerts} data-tone="danger">
          <Icon name="error" size={14} />
          {props.alerts}
          <span class={styles.hidden}>개 문제</span>
        </span>
      </Show>
      <Show when={props.problem}>
        <span class={styles.problem} data-tone="warning">
          <Show when={!compact()}>
            <Icon name="warning" size={14} />
          </Show>
          <span class={compact() ? styles.hidden : undefined}>{props.problem}</span>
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
            : props.problem
              ? `${props.label} · ${props.problem}`
              : props.label
      }
      side="right"
      disabled={!compact() && !props.keys}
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

/** Holds the places of `NavItem`s with an avatar while a first load runs. */
export function NavSkeleton(props: { label: string }) {
  const compact = useContext(Compact);
  return (
    <div class={[styles.places, skeleton.place]} role="status" aria-label={props.label}>
      <Repeat count={3}>
        {() => (
          <div class={styles.item} aria-hidden="true">
            <span class={styles.lead}>
              <AvatarPlace size="sm" />
            </span>
            <Show when={!compact()}>
              <Bar width="96px" />
            </Show>
          </div>
        )}
      </Repeat>
    </div>
  );
}
