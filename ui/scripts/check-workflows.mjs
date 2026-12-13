// Guard the production UI entry points against accidental workflow drift.
// Run after gen-schema. --scan prints reviewable locations without changing the map.
import { existsSync, readdirSync, readFileSync } from "node:fs";
import { dirname, relative, resolve, sep } from "node:path";
import { fileURLToPath } from "node:url";
import { API } from "typescript/unstable/sync";
import * as ts from "typescript/unstable/ast";

const here = dirname(fileURLToPath(import.meta.url));
const source = resolve(here, "../src");
const inventory = { actions: [], controls: [], events: [], callbacks: [], fields: [], settings: [], commands: [], choices: [], requests: [], endpoints: [] };
const errors = [];

// Inventory Axum's route declarations, including methods sharing a path.
// Keep UI-only distributions usable. Full checkouts and --with-server validate
// the reviewed handler names against the actual source. Verify availability
// with the integration suite too, since this scanner cannot prove a router mounts.
const server = resolve(here, "../../crates/vectocode-server/src");
const withServer = existsSync(resolve(server, "lib.rs"));
if (!withServer && process.argv.includes("--with-server")) errors.push("Missing server source for --with-server");
function inspectServer(folder) {
  for (const item of readdirSync(folder, { withFileTypes: true }).sort((a, b) => a.name.localeCompare(b.name))) {
    const name = resolve(folder, item.name);
    if (item.isDirectory()) { inspectServer(name); continue; }
    if (!item.isFile() || !name.endsWith(".rs")) continue;
    const file = relative(server, name).split(sep).join("/");
    const text = readFileSync(name, "utf8").replace(/^[ \t]*\/\/.*$/gm, "");
    for (const match of text.matchAll(/\.\s*route\s*\(/g)) {
      const line = text.slice(0, match.index).split("\n").length;
      const start = match.index + match[0].length;
      let end = start, depth = 1;
      while (end < text.length && depth) {
        const c = text[end++];
        if (c === "(") depth++;
        if (c === ")") depth--;
      }
      const declaration = text.slice(start, end - 1).replace(/,\s*$/, "");
      const path = declaration.match(/^\s*"(\/[^"]*)"\s*,\s*/);
      let methods = path && declaration.slice(path[0].length).trim();
      if (!depth && methods) {
        // Per-route body limits don't add methods. Fail closed on other wrappers.
        methods = methods.replace(/\.layer\(\s*DefaultBodyLimit::max\([^()]*\)\s*\)$/, "").trim();
        const verb = /(get|post|put|patch|delete|options|head)\s*\(\s*([\w:]+)\s*\)/g;
        if (methods.replace(verb, "@").match(/^@(?:\s*\.\s*@)*$/)) {
          for (const [, method, handler] of methods.matchAll(verb)) {
            inventory.endpoints.push({ file, line, key: method.toUpperCase() + " " + path[1] + " -> " + file + ":" + handler });
          }
          continue;
        }
      }
      errors.push(file + ":" + line + " needs a reviewable route and HTTP method.");
    }
  }
}
if (withServer) inspectServer(server);

function inspect(sf, file) {
  const pos = (node) => sf.getLineAndCharacterOfPosition(node.getStart(sf)).line + 1;
  const tidy = (value) => value.replace(/\s+/g, " ");
  const add = (kind, key, line) => inventory[kind].push({ key, file, line });

// Keep the calling module on the receipt. Client helpers, query strings and
  // dynamic IDs all reduce to method + route, independent of local variable names.
  const helpers = new Map(Object.entries({
    get: "GET", tryGet: "GET", post: "POST", put: "PUT", del: "DELETE", patch: "PATCH",
    api: "API", capi: "API", fetch: "FETCH", wsUrl: "GET",
  }));
  const values = new Map();
  const queries = new Set();
  let inspectionRoutes;
  function findQueries(node) {
    if (file === "review-board.ts" && ts.isVariableDeclaration(node) && node.name.getText(sf) === "mediaUrl" &&
      node.initializer && ts.isArrowFunction(node.initializer)) {
      add("requests", file + " GET " + route(node.initializer.body), pos(node));
    }
    if (file === "verification.ts" && ts.isVariableDeclaration(node) && node.name.getText(sf) === "url" &&
        node.initializer && ts.isConditionalExpression(node.initializer)) {
      const {whenTrue, whenFalse} = node.initializer;
      inspectionRoutes = [route(whenTrue),route(whenFalse)].join("|");
    }
    if (ts.isVariableDeclaration(node) && node.initializer && ts.isCallExpression(node.initializer)
      && node.initializer.expression.getText(sf) === "q") queries.add(node.name.getText(sf));
    node.forEachChild(findQueries);
  }
  for (const statement of sf.statements) {
    if (ts.isImportDeclaration(statement) && statement.moduleSpecifier.text === "./api") {
      for (const binding of statement.importClause?.namedBindings?.elements ?? []) {
        const method = helpers.get(binding.propertyName?.text);
        if (method) helpers.set(binding.name.text, method);
      }
    }
    if (ts.isVariableStatement(statement)) {
      for (const d of statement.declarationList.declarations) if (d.initializer) values.set(d.name.getText(sf), d.initializer);
    }
  }
  function route(node, depth = 0) {
    if (!node || depth > 4) return null;
    if (ts.isStringLiteral(node) || ts.isNoSubstitutionTemplateLiteral(node)) return node.text;
    if (ts.isTemplateExpression(node)) {
      let path = node.head.text;
      for (const span of node.templateSpans) {
        if (path.includes("?") || queries.has(span.expression.getText(sf)) || /^q\(/.test(span.expression.getText(sf))) break;
        path += "{}" + span.literal.text;
      }
      return path;
    }
    if (ts.isBinaryExpression(node) && node.operatorToken.kind === ts.SyntaxKind.PlusToken) {
      const left = route(node.left, depth + 1);
      if (left === null) return null;
      if (/^q\(/.test(node.right.getText(sf))) return left;
      return left + (route(node.right, depth + 1) ?? "{}");
    }
    if (ts.isIdentifier(node)) return route(values.get(node.text), depth + 1);
    if (ts.isCallExpression(node)) {
      const f = values.get(node.expression.getText(sf));
      if (f && ts.isArrowFunction(f)) return route(f.body, depth + 1);
    }
    return null;
  }
  findQueries(sf);
  function inspectRequest(node, call) {
    if (file === "api.ts" || file === "demo.ts") return;
    let method = helpers.get(call);
    if (!method) return;
    let [target, options] = node.arguments;
    if (method === "API") {
      method = target && ts.isStringLiteral(target) ? target.text : null;
      target = options;
      // The authenticated companion wrapper delegates each call once.
      if (file === "companion.ts" && call === "api" && !method && target?.getText(sf) === "path") return;
    } else if (method === "FETCH") {
      const prop = options?.properties?.find((p) => p.name?.getText(sf) === "method");
      method = prop ? prop.initializer?.text : options && !options.properties ? null : "GET";
    }
    const path = (inspectionRoutes && target?.getText(sf) === "i.url" ? inspectionRoutes : route(target))?.split(/[?#]/)[0] ?? "dynamic " + tidy(target?.getText(sf) ?? "");
    add("requests", file + " " + (method ?? "UNKNOWN") + " " + path, pos(node));
  }

  // Existing editors with a dedicated recording workflow. All other multiline
  // inputs use spokenField so a new text area cannot silently lose dictation.
  const customMics = new Map(Object.entries({
    prompt:"dictate", "cmp-steer-text":"cmp-mic", "reply-note":"reply-mic",
    "pin-text":"pin-mic", "hl-text":"hl-mic", "inline-text":"inline-mic", "rb-body":"board-mic",
  }));
  const spoken = [];
  function visit(node) {
    // A new observer can activate a visible control without a user event.
    if (ts.isNewExpression(node) && /^(Resize|Mutation|Intersection)Observer$/.test(node.expression.getText(sf))) {
      add("callbacks", file + " new " + node.expression.getText(sf), pos(node));
    }
    if (file === "review-board.ts" && ts.isCallExpression(node) && node.expression.getText(sf) === "control") {
      const name = node.arguments[0];
      if (!name || !ts.isStringLiteral(name)) errors.push(file + ":" + pos(node) + " needs a literal comment action.");
      else add("controls", file + " " + name.text, pos(node));
    }
    if (ts.isBinaryExpression(node) && node.operatorToken.kind === ts.SyntaxKind.EqualsToken) {
      const left = node.left.getText(sf);
      if (/^acts(?:\.|\[)/.test(left)) {
        const label = left.match(/^acts(?:\[['"]([^'"]+)['"]\]|\.(\w+))$/);
        if (!label) errors.push(file + ":" + pos(node) + " needs a literal action identifier.");
        else add("actions", label[1] ?? label[2], pos(node));
      }
      let value = node.right;
      while (ts.isBinaryExpression(value) && value.operatorToken.kind === ts.SyntaxKind.EqualsToken) value = value.right;
      if (/\.on[a-z]+$/.test(left) && value.kind !== ts.SyntaxKind.NullKeyword) {
        add("callbacks", file + " " + tidy(left), pos(node));
      }
      if (/\.dataset\.act$/.test(left)) add("controls", file + " sets " + node.right.getText(sf), pos(node));
    }
    if (ts.isCallExpression(node)) {
      const call = node.expression.getText(sf);
      const arg = node.arguments[0];
      if (call === "spokenField" && node.arguments[1]) {
        const field = node.arguments[1];
        spoken.push([field.getStart(sf), field.end]);
      }
      inspectRequest(node, call);
      if ((call.endsWith("addEventListener") || call === "on") && arg) {
        const target = tidy(call.replace(/\??\.addEventListener$/, ""));
        add("events", file + " " + target + " " + arg.getText(sf).replace(/['"]/g, ""), pos(node));
      }
      if (/(^|\.)setInterval$|\.onData$|\.onResize$/.test(call)) add("callbacks", file + " " + call, pos(node));
      if (call.endsWith(".createElement") && /^(button|input|select|textarea|form|dialog|a)$/.test(arg?.text ?? "")) {
        if (arg.text === "textarea") errors.push(file + ":" + pos(node) + " needs spokenField for dictation.");
        add("fields", file + " creates " + arg.text, pos(node));
      }
      if (call.endsWith(".setAttribute") && arg?.text === "data-act") {
        add("controls", file + " sets " + node.arguments[1]?.getText(sf), pos(node));
      }
    }
if (ts.isVariableDeclaration(node)) {
      const group = node.name.getText(sf);
      if ((file === "modes.ts" && group === "MODES") || (file === "composer.ts" && group === "SHIELDS")) {
        const list = node.initializer && ts.isAsExpression(node.initializer) ? node.initializer.expression : node.initializer;
        if (!list || !ts.isArrayLiteralExpression(list)) errors.push(file + ":" + pos(node) + " needs explicit mode choices.");
        else for (const choice of list.elements) {
          const literal = (key) => {
            const value = choice.properties?.find((p) => p.name?.getText(sf) === key)?.initializer;
            return value && ts.isStringLiteral(value) ? value.text : undefined;
          };
          const id = literal("id"), label = literal("label"), alias = literal("alias");
          if (!id || !label || (group === "MODES" && !alias)) {
            errors.push(file + ":" + pos(choice) + " needs an explicit mode ID, label and legacy name.");
          } else {
            add("choices", group + " " + id + " -> " + label + (alias ? " (" + alias + ")" : ""), pos(choice));
          }
        }
      }
    }
    if (file === "generated/parity.ts" && ts.isVariableDeclaration(node)) {
      const name = node.name.getText(sf);
      if (name === "PARITY_SETTINGS" || name === "PARITY_COMMANDS") {
        const values = JSON.parse(node.initializer.getText(sf).replace(/ as SettingDef\[\]$/, ""));
        for (const entry of values) {
          if (name === "PARITY_SETTINGS") add("settings", entry.key, pos(node));
          else add("commands", [entry.name, ...entry.aliases].join(" "), pos(node));
        }
      }
    }
    node.forEachChild(visit);
  }
  visit(sf);

  // Count literal HTML control sites independently of action registrations.
  // Anchoring on whitespace excludes CSS selector strings like [data-act=...].
  if (file === "demo.ts") return;
  const text = sf.text.replace(/^[ \t]*\/\/.*$/gm, comment => " ".repeat(comment.length));
  for (const match of text.matchAll(/\sdata-act\s*=\s*(["'])([\w-]+|\$\{[^}]+\})\1/g)) {
    const line = text.slice(0, match.index + 1).split("\n").length;
    add("controls", file + " " + tidy(match[2]), line);
  }
  // Include forms, selectors and delegated controls that bypass data-act.
  for (const match of text.matchAll(/<(button|input|select|textarea|form|dialog|a)\b([^>]*)>/g)) {
    const [, tag, attrs] = match;
    if (tag === "textarea" && !spoken.some(([start,end]) => match.index >= start && match.index < end)) {
      const action = customMics.get(attrs.match(/\sid="([^"]+)"/)?.[1]);
      if (!action || !text.includes(`data-act="${action}"`)) {
        errors.push(file + ":" + text.slice(0,match.index).split("\n").length + " needs spokenField for dictation.");
      }
    }
    if (/\sdata-act\s*=/.test(attrs)) continue;
    if (tag === "a" && !/\shref\s*=/.test(attrs)) continue;
    const field = attrs.match(/\sid="[^"]*"/)?.[0]
      ?? attrs.match(/\sdata-[\w-]+(?:="[^"]*")?/)?.[0]
      ?? attrs.match(/\stype="[^"]*"/)?.[0] ?? "";
    add("fields", file + " " + tag + tidy(field), text.slice(0, match.index).split("\n").length);
  }
}

const api = new API();
try {
  const snapshot = api.updateSnapshot({ openProject: resolve(here, "../tsconfig.json") });
  const program = snapshot.getProjects()[0].program;
  for (const name of program.getSourceFileNames().sort()) {
    const file = relative(source, name).split(sep).join("/");
    if (file.startsWith("../") || file.endsWith(".d.ts")) continue;
    inspect(program.getSourceFile(name), file);
  }
} finally {
  api.close();
}

const registered = new Set(inventory.actions.map((row) => row.key));
for (const site of inventory.controls) {
  const name = site.key.slice(site.file.length + 1);
  if (/^[\w-]+$/.test(name) && !registered.has(name)) {
    errors.push(site.file + ":" + site.line + " uses an unknown action " + name);
  }
}
// The composer resolves primary names and aliases in one namespace.
const commandNames = new Set();
for (const {key} of inventory.commands) {
  for (const raw of key.split(" ")) {
    const name = raw.toLowerCase();
    if (commandNames.has(name)) errors.push("Duplicate command or alias " + name);
    commandNames.add(name);
  }
}
for (const kind of ["actions", "settings", "commands"]) {
  const seen = new Set();
  for (const row of inventory[kind]) {
    if (seen.has(row.key)) errors.push("Duplicate " + kind + " entry " + row.key);
    seen.add(row.key);
  }
}
if (process.argv.includes("--scan")) {
  console.log(JSON.stringify(inventory, null, 2));
} else {
  const flows = JSON.parse(readFileSync(resolve(here, "workflows.json"), "utf8"));
  // A UI-only distribution checks against the reviewed interface, and a full
  // source tree also requires exactly the recorded routes, verbs and handlers.
  const endpointList = Object.values(flows).flatMap((f) => f.endpoints ?? []);
  const endpoints = new Set();
  for (const key of endpointList) {
    const path = key.split(" -> ")[0].replace(/\{[^{}]+\}/g, "{}");
    if (endpoints.has(path)) errors.push("Duplicate endpoint " + path);
    endpoints.add(path);
  }
  // Dynamic operations map to a reviewed set of alternatives. Require every
  // alternative, even when the current test fixture triggers just one.
  const variants = new Map([
    ["POST /api/projects/{}/github/{}", ["push", "latest"].map((op) => "POST /api/projects/{}/github/" + op)],
    ["POST /api/projects/{}/diff/{}-hunk", ["stage", "unstage", "revert"].map((op) => "POST /api/projects/{}/diff/" + op + "-hunk")],
    ["POST /api/connectors/mcp_builtin/disconnect", ["POST /api/connectors/{}/disconnect"]],
  ]);
  for (const row of inventory.requests) {
    const path = row.key.slice(row.file.length + 1);
    const [method, paths] = path.split(" ");
    for (const candidate of variants.get(path) ?? paths.split("|").map(p => method + " " + p)) {
      if (!endpoints.has(candidate)) errors.push(row.file + ":" + row.line + " has no matching server route for " + candidate);
    }
  }
  const expected = new Map();
  const actual = new Map();
  for (const [id, flow] of Object.entries(flows)) {
    if (!flow.title?.trim() || !flow.check?.trim()) errors.push(id + " needs a title and an acceptance check.");
    for (const name of Object.keys(flow)) {
      if (!["title", "check", ...Object.keys(inventory)].includes(name)) errors.push(id + " has unknown inventory type " + name);
    }
    for (const kind of Object.keys(inventory)) {
      if (kind === "endpoints" && !withServer) continue;
      for (const key of flow[kind] ?? []) {
        const tag = kind + " " + key;
        expected.set(tag, (expected.get(tag) ?? 0) + 1);
      }
    }
  }
  for (const [kind, rows] of Object.entries(inventory)) {
    for (const row of rows) {
      const tag = kind + " " + row.key;
      actual.set(tag, (actual.get(tag) ?? 0) + 1);
      if (actual.get(tag) > (expected.get(tag) ?? 0)) errors.push("Unmapped " + tag + " at " + row.file + ":" + row.line);
    }
  }
  for (const [tag, count] of expected) {
    if ((actual.get(tag) ?? 0) < count) errors.push("Missing or renamed " + tag);
  }
  if (!errors.length) {
    const counts = Object.entries(inventory).map(([k, rows]) => k === "endpoints" && !withServer
      ? endpointList.length + " reviewed endpoints (UI-only)"
      : rows.length + " " + k);
    console.log("Workflow coverage passed for " + Object.keys(flows).length + " paths, " + counts.join(", "));
  }
}
if (errors.length) {
  console.error(errors.join("\n"));
  console.error("Review the affected paths in ui/scripts/workflows.json and update their checks. Use npm run check:workflows -- --scan to list entry points.");
  process.exitCode = 1;
}
