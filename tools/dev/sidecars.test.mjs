import assert from "node:assert/strict";
import { existsSync, readdirSync, readFileSync } from "node:fs";
import { join } from "node:path";
import test from "node:test";
import { hasSidecars, toolsFolder } from "./sidecars.mjs";
import { vcRuntimeVersion } from "./vcruntime.mjs";

const vcRuntimeDll = /^(vcruntime|msvcp|concrt|vcomp|vccorlib|vcamp)140/i;

// A PC without the Visual C++ Redistributable resolves these only from the app's own folder.
test(
  "every Visual C++ runtime DLL a sidecar imports is bundled and new enough",
  { skip: !hasSidecars() && "no sidecars are pinned for this host" },
  () => {
    const folder = toolsFolder();
    assert.ok(existsSync(folder), "The pinned sidecars are missing. Run mise run setup.");
    const names = readdirSync(folder);
    const present = new Set(names.map((name) => name.toLowerCase()));
    const [major, minor] = vcRuntimeVersion.split(".").map(Number);
    let importers = 0;
    for (const name of names.filter((name) => /\.(exe|dll)$/i.test(name))) {
      const { imports, linker } = peImports(readFileSync(join(folder, name)));
      const runtime = imports.filter((dll) => vcRuntimeDll.test(dll));
      if (!runtime.length) continue;
      importers++;
      for (const dll of runtime) assert.ok(present.has(dll), `${name} imports ${dll}`);
      assert.ok(
        linker.major < major || (linker.major === major && linker.minor <= minor),
        `${name} was linked by MSVC ${linker.major}.${linker.minor}, newer than ${vcRuntimeVersion}`,
      );
    }
    // llama.cpp imports the runtime, so finding no importer means the reader broke.
    assert.ok(importers > 0);
  },
);

/** The lowercase names of the DLLs a PE32+ image imports, including delay-loaded ones. */
function peImports(image) {
  const pe = image.readUInt32LE(0x3c);
  assert.equal(image.toString("latin1", pe, pe + 4), "PE\0\0");
  const sections = image.readUInt16LE(pe + 6);
  const optional = pe + 24;
  assert.equal(image.readUInt16LE(optional), 0x20b, "not PE32+");
  const linker = { major: image[optional + 2], minor: image[optional + 3] };
  const directories = image.readUInt32LE(optional + 108);
  const table = optional + image.readUInt16LE(pe + 20);
  const offset = (rva) => {
    for (let i = 0; i < sections; i++) {
      const header = table + i * 40;
      const start = image.readUInt32LE(header + 12);
      const size = Math.min(image.readUInt32LE(header + 8), image.readUInt32LE(header + 16));
      if (rva >= start && rva < start + size) return rva - start + image.readUInt32LE(header + 20);
    }
    throw new Error(`RVA ${rva} is outside every section`);
  };
  const name = (rva) => {
    const start = offset(rva);
    const end = image.indexOf(0, start);
    assert.ok(end >= start, "unterminated DLL name");
    return image.toString("latin1", start, end).toLowerCase();
  };
  const imports = [];
  // Data directory 1 holds 20-byte import descriptors and 13 holds 32-byte delay-load ones.
  for (const [index, size, field] of [
    [1, 20, 12],
    [13, 32, 4],
  ]) {
    if (index >= directories) continue;
    const rva = image.readUInt32LE(optional + 112 + index * 8);
    if (!rva) continue;
    for (let entry = offset(rva); image.readUInt32LE(entry + field); entry += size) {
      imports.push(name(image.readUInt32LE(entry + field)));
    }
  }
  return { imports, linker };
}
