import assert from "node:assert/strict";
import { registerHooks } from "node:module";
import test from "node:test";

// The app's modules name their imports without extensions, as the bundler resolves them.
registerHooks({
  resolve(specifier, context, next) {
    try {
      return next(specifier, context);
    } catch (error) {
      if (!specifier.startsWith(".")) throw error;
      return next(`${specifier}.ts`, context);
    }
  },
});

const { pressesDelete } = await import("./delete-key.ts");

/** Stands in for a DOM element inside `popup`, and inside a field when it is `typed` in. */
class Element {
  constructor(popup, typed = false) {
    this.popup = popup;
    this.typed = typed;
  }
  closest(selector) {
    if (selector === "[popover]") return this.popup;
    return this.typed ? this : null;
  }
}
globalThis.Element = Element;

const viewer = new Element();
let open = [viewer];
globalThis.document = { body: new Element(null), querySelectorAll: () => open };
const press = (over = {}) =>
  pressesDelete({ key: "Delete", target: new Element(viewer), ...over }, viewer);

test("Delete asks to delete what the viewer shows, and Backspace does not", () => {
  assert.equal(press(), true);
  assert.equal(press({ key: "Backspace" }), false);
});

test("a field that is typed in keeps Delete", () => {
  assert.equal(press({ target: new Element(viewer, true) }), false);
});

test("a menu or a question over the viewer keeps Delete", () => {
  assert.equal(press({ target: new Element(new Element()) }), false);
});

test("without a focus, Delete works while nothing is open over the viewer", () => {
  assert.equal(press({ target: document.body }), true);
  open = [viewer, new Element()];
  assert.equal(press({ target: document.body }), false);
});

test("a held key asks once, and one with a modifier never", () => {
  assert.equal(press({ repeat: true }), false);
  for (const modifier of ["ctrlKey", "shiftKey", "altKey", "metaKey"])
    assert.equal(press({ [modifier]: true }), false);
});
