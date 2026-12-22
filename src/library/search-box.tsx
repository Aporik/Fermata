import { createSignal, onSettled } from "solid-js";
import { SearchField } from "../ui/components/field";
import { POPUP } from "../ui/components/popups";
import { searchFromHash, searchHref } from "./search";

/** Typing waits this long before it searches. Enter searches at once. */
const PAUSE_MS = 150;

const shownQuery = () => searchFromHash(location.hash)?.query ?? "";

/**
 * The search box of the window. It opens the search page on Enter, and searches while typing once
 * that page is open. Ctrl+K moves to it and Esc leaves it.
 */
export function SearchBox(props: {
  /** Changes what the open search page looks for. */
  onQuery: (query: string) => void;
}) {
  // Results can arrive after more typing, so only a move to another address changes the text.
  const [draft, setDraft] = createSignal(shownQuery());
  let input: HTMLInputElement | undefined;
  let timer: number | undefined;

  function type(value: string) {
    setDraft(value);
    window.clearTimeout(timer);
    if (!searchFromHash(location.hash)) return;
    timer = window.setTimeout(() => props.onQuery(value.trim()), PAUSE_MS);
  }
  function submit() {
    window.clearTimeout(timer);
    const query = draft().trim();
    if (searchFromHash(location.hash)) props.onQuery(query);
    else location.hash = searchHref({ query });
  }
  onSettled(() => {
    const focus = (event: KeyboardEvent) => {
      if (event.code !== "KeyK" || !event.ctrlKey || event.altKey || event.shiftKey) return;
      // An open popup keeps the focus.
      if (event.target instanceof Element && event.target.closest(POPUP)) return;
      event.preventDefault();
      input?.focus();
      input?.select();
    };
    const move = () => {
      window.clearTimeout(timer);
      setDraft(shownQuery());
    };
    window.addEventListener("keydown", focus);
    window.addEventListener("hashchange", move);
    return () => {
      window.clearTimeout(timer);
      window.removeEventListener("keydown", focus);
      window.removeEventListener("hashchange", move);
    };
  });
  return (
    <SearchField
      ref={(element) => (input = element)}
      label="제목·채널·노래·스크립트 검색"
      keys="Ctrl K"
      value={draft()}
      onInput={type}
      onSubmit={submit}
      onEscape={() => input?.blur()}
    />
  );
}
