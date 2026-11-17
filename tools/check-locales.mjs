#!/usr/bin/env node
// Every Fluent file parses cleanly and says the same things in every language. English
// may leave out a `-note` the code already has in English (the settings' own text).
import { FluentResource } from "@fluent/bundle";
import { readdirSync, readFileSync } from "node:fs";

const root = new URL("../locales/", import.meta.url);
const locales = readdirSync(root);
const files = new Set(locales.flatMap((l) => readdirSync(new URL(`${l}/`, root))));
let bad = 0;
const fail = (m) => (bad++, console.error(m));

function ids(locale, file) {
  let text;
  try {
    text = readFileSync(new URL(`${locale}/${file}`, root), "utf8");
  } catch {
    fail(`${locale}/${file}: missing`);
    return new Set();
  }
  // A message is a line `id = …`; the parser keeps only the ones it understood.
  const written = text.split("\n").filter((l) => /^[a-zA-Z][\w-]* =/.test(l)).map((l) => l.split(" ")[0]);
  const parsed = new Set(new FluentResource(text).body.map((m) => m.id));
  for (const id of written) if (!parsed.has(id)) fail(`${locale}/${file}: ${id} does not parse`);
  if (new Set(written).size !== written.length) fail(`${locale}/${file}: an id is written twice`);
  return parsed;
}

for (const file of files) {
  const en = ids("en", file);
  for (const locale of locales.filter((l) => l !== "en")) {
    const other = ids(locale, file);
    for (const id of en) if (!other.has(id)) fail(`${locale}/${file}: no ${id}`);
    for (const id of other) if (!en.has(id) && !id.endsWith("-note")) fail(`${locale}/${file}: ${id} is not in en`);
  }
}
if (bad) process.exit(1);
console.log(`locales: ${locales.join(", ")}; ${files.size} files agree`);
