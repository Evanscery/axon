#!/usr/bin/env node
// Every Fluent file parses cleanly and says the same things in every language, and the
// text people see stays display text: no developer notes, internal ids, model-facing
// third person or chatty first person. `prompts/` holds text for the model only (the UI
// never loads it), so the copy rules skip it.
import { FluentResource } from "@fluent/bundle";
import { readdirSync, readFileSync, statSync } from "node:fs";

const root = new URL("../locales/", import.meta.url);
const locales = readdirSync(root);
const walk = (dir, at = "") =>
  readdirSync(new URL(at, dir)).flatMap((n) =>
    statSync(new URL(at + n, dir)).isDirectory() ? walk(dir, `${at}${n}/`) : [at + n],
  );
const files = new Set(locales.flatMap((l) => walk(new URL(`${l}/`, root))));
let bad = 0;
const fail = (m) => (bad++, console.error(m));

/** id → value text, of the messages the parser understood. */
function messages(locale, file) {
  let text;
  try {
    text = readFileSync(new URL(`${locale}/${file}`, root), "utf8");
  } catch {
    fail(`${locale}/${file}: missing`);
    return new Map();
  }
  // A message is a line `id = …`; the parser keeps only the ones it understood.
  const written = text.split("\n").filter((l) => /^[a-zA-Z][\w-]* =/.test(l)).map((l) => l.split(" ")[0]);
  const values = new Map();
  let id = null;
  for (const line of text.split("\n")) {
    const m = /^([a-zA-Z][\w-]*) =(.*)$/.exec(line);
    if (m) values.set((id = m[1]), m[2].trim());
    else if (id && (/^\s/.test(line) || line === "}") && line.trim()) values.set(id, `${values.get(id)}\n${line.trim()}`);
    else id = null;
  }
  // The parser skips what it cannot read; a variant or closing brace outside a select
  // (left by an edit to a plural's first line) would vanish without a word.
  for (const [id, value] of values)
    if (/\n\s*(\*?\[|\})/.test(value) && !value.includes("->")) fail(`${locale}/${file}: ${id} has variants but no selector`);
  const parsed = new Set(new FluentResource(text).body.map((m) => m.id));
  for (const id of written) if (!parsed.has(id)) fail(`${locale}/${file}: ${id} does not parse`);
  if (new Set(written).size !== written.length) fail(`${locale}/${file}: an id is written twice`);
  return new Map([...values].filter(([id]) => parsed.has(id)));
}

// Copy rules for text people see (skill ui-copy-craft, references/lint-patterns.md).
const rules = [
  ["developer note", /开发时|开发模式|手动启动|调试用|临时测试|in development|for debugging|\bTODO\b|FIXME|workaround|開発で手動|デバッグ用/i],
  ["internal notation", /P\((now|现在|いま)\)|句柄|ハンドル|→\s*[a-z_]+\b|payload|stdout|stderr|loopback|\bcaller\b|\bschema\b|插件|this plugin|プラグイン/i],
  ["internal id or path", /(?<![\w/@-])(?!(?:sip\.example|ntfy\.sh|example\.(?:net|com))\b)[a-z]+\.[a-z_]+(?![\w.-]*\.[a-z]{2,}|[\w-]*@)|\b(external|mcp|script)\.<|`/],
  ["model-facing text", /需要用户先|用户看到的就是|问过用户|替用户|用户本人|the person you work for|the user (must|adds|has to|reads)|ユーザーに確認|あなたのユーザー|ユーザー本人/i],
  ["chat voice", /会先读完|再在这里告诉你|不是你的操作造成的|没办成|记下了：|别再告诉我|它的名字|对你的了解|替你办事|对自己做法|跳过了什么/],
  ["first person control", /^(我忘了|我记得|我已|这是我|不要$|不打了$|不用关注了$)|先问我|查找我的|\bI forgot\b|\bI remember\b|^This is my own|Ask me (first|before)/],
  ["translationese", /可能过去的失败|交出|异议|已照做|部件|梳理你的/],
  ["term", /简报|专注|忘掉|集中モード|警戒(?!心)|cron パターン/],
  ["product name as subject", /^(Axon|助手|アシスタント) ?(会|正在|将|is |will |can |が|は)/],
];
// Ids whose text is an example for script authors, where a capability name is the point.
const allowed = new Set(["scripts-allow-note"]);

for (const file of files) {
  const en = messages("en", file);
  const all = { en };
  for (const locale of locales.filter((l) => l !== "en")) {
    const other = (all[locale] = messages(locale, file));
    for (const id of en.keys()) if (!other.has(id)) fail(`${locale}/${file}: no ${id}`);
    for (const id of other.keys()) if (!en.has(id)) fail(`${locale}/${file}: ${id} is not in en`);
  }
  if (file.startsWith("prompts/")) continue;
  for (const [locale, values] of Object.entries(all))
    for (const [id, value] of values) {
      if (allowed.has(id)) continue;
      // Placeholders are code, not copy.
      const text = value.replace(/\{[^{}]*\}/g, "");
      for (const [what, re] of rules)
        if (text.split("\n").some((line) => re.test(line))) fail(`${locale}/${file}: ${id}: ${what}: ${value}`);
    }
}

// The screens: an error reaches people only through ProblemNote, and a generated form
// never shows a schema's developer description.
const views = new URL("../ui/src/", import.meta.url);
// `{x.error}` or `${x.error}` drawn as text (not a test, not a prop handed to ProblemNote).
const rawError = /(?<![=!&|(?]\s*)(?:\{|\$\{|\? )[\w?.[\]]+\.(error|voice_error|detail)(?:\s*\?\?\s*[^}]+)?\}/;
for (const file of walk(views).filter((f) => /\.(svelte|ts)$/.test(f))) {
  const text = readFileSync(new URL(file, views), "utf8");
  if (file.endsWith("ProblemNote.svelte")) continue;
  text.split("\n").forEach((line, i) => {
    if (rawError.test(line) && !/explain\(|<details>/.test(line)) fail(`ui/src/${file}:${i + 1}: a raw error is shown; use ProblemNote`);
    if (/SchemaForm/.test(file) && /\.description\b/.test(line)) fail(`ui/src/${file}:${i + 1}: a schema description is shown`);
  });
}

if (bad) process.exit(1);
console.log(`locales: ${locales.join(", ")}; ${files.size} files agree; copy rules pass`);
