import { globSync, readFileSync } from "node:fs";

const read = (file) => readFileSync(file, "utf8");

/** Every file that `pattern` finds, with `/` in its path. */
export const files = (pattern) => globSync(pattern).map((file) => file.replaceAll("\\", "/"));

/**
 * Each `property: value` of a style sheet with its line and the selectors and at-rules around it,
 * comments removed.
 */
export function* declarations(file) {
  const css = read(file).replace(/\/\*[\s\S]*?\*\//g, (comment) => comment.replace(/[^\n]/g, " "));
  const around = [];
  let start = 0;
  for (const { 0: mark, index } of css.matchAll(/[{};]/g)) {
    const raw = css.slice(start, index);
    const text = raw.trim().replace(/\s+/g, " ");
    const at = start + raw.search(/\S|$/);
    start = index + 1;
    if (mark === "{") {
      around.push(text);
      continue;
    }
    const [, property, value] = text.match(/^([\w-]+)\s*:\s*(.+)$/) ?? [];
    if (property)
      yield {
        where: `${file}:${css.slice(0, at).split("\n").length}`,
        selector: around.join(" "),
        property,
        value,
      };
    if (mark === "}") around.pop();
  }
}
