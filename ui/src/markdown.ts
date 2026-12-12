import { esc } from "./dom";

function sanitizeHref(rawEscaped: string): string | null {
  const trimmed = rawEscaped.trim();
  if (!trimmed) return null;
  if (/&quot;|&#39;|&lt;|&gt;/i.test(trimmed)) return null;
  const decoded = trimmed.replace(/&amp;/g, "&");
  if (!/^https?:\/\/[^\s"'<>]+$/i.test(decoded)) return null;
  return trimmed;
}

function renderInline(escaped: string): string {
  const codes: string[] = [];
  let s = escaped.replace(/`([^`\n]+?)`/g, (_, code: string) => {
    const id = codes.length;
    codes.push(`<code class="md-inline-code">${code}</code>`);
    return `\u0000C${id}\u0000`;
  });

  const links: string[] = [];
  s = s.replace(/\[([^\]]+)\]\(([^)\s]+)\)/g, (_, label: string, url: string) => {
    const safe = sanitizeHref(url);
    const id = links.length;
    if (safe) {
      links.push(`<a class="md-link" href="${safe}" target="_blank" rel="noopener noreferrer">${formatEmphasis(label)}</a>`);
    } else {
      links.push(formatEmphasis(label));
    }
    return `\u0000L${id}\u0000`;
  });

  s = formatEmphasis(s);
  s = s.replace(/\u0000L(\d+)\u0000/g, (_, idx) => links[Number(idx)] ?? "");
  s = s.replace(/\u0000C(\d+)\u0000/g, (_, idx) => codes[Number(idx)] ?? "");
  return s;
}

function formatEmphasis(s: string): string {
  s = s.replace(/\*\*\*([^*\n]+?)\*\*\*/g, "<strong><em>$1</em></strong>");
  s = s.replace(/___([^_\n]+?)___/g, "<strong><em>$1</em></strong>");
  s = s.replace(/\*\*([^*\n]+?)\*\*/g, "<strong>$1</strong>");
  s = s.replace(/(^|[\s(])__([^_\n]+?)__(?=[\s).,!?:;]|$)/g, "$1<strong>$2</strong>");
  s = s.replace(/\*([^*\n]+?)\*/g, "<em>$1</em>");
  s = s.replace(/(^|[\s(])_([^_\n]+?)_(?=[\s).,!?:;]|$)/g, "$1<em>$2</em>");
  s = s.replace(/~~([^~\n]+?)~~/g, "<del>$1</del>");
  return s;
}

function splitTableRow(line: string): string[] {
  const trimmed = line.trim().replace(/^\|/, "").replace(/\|$/, "");
  const cells: string[] = [];
  let cur = "";
  for (let i = 0; i < trimmed.length; i++) {
    if (trimmed[i] === "\\" && trimmed[i + 1] === "|") {
      cur += "|";
      i++;
    } else if (trimmed[i] === "|") {
      cells.push(cur.trim());
      cur = "";
    } else {
      cur += trimmed[i];
    }
  }
  cells.push(cur.trim());
  return cells;
}

function isTableSep(line: string): boolean {
  const t = line.trim();
  if (!t.includes("|") && !t.includes("-")) return false;
  const cells = splitTableRow(t);
  return cells.length > 0 && cells.every((c) => /^:?-{3,}:?$/.test(c));
}

function tableAligns(line: string): string[] {
  return splitTableRow(line).map((c) => {
    const left = c.startsWith(":");
    const right = c.endsWith(":");
    if (left && right) return "center";
    if (right) return "right";
    return "left";
  });
}

function isBlockStarter(lines: string[], idx: number): boolean {
  const line = lines[idx] ?? "";
  const t = line.trim();
  if (!t) return true;
  if (/^```/.test(t) || /^~~~/.test(t)) return true;
  if (/^#{1,6}\s+/.test(t)) return true;
  if (/^(?:-{3,}|\*{3,}|_{3,})\s*$/.test(t)) return true;
  if (/^&gt;/.test(t)) return true;
  if (/^\s*[-*+]\s+/.test(line)) return true;
  if (/^\s*\d+[.)]\s+/.test(line)) return true;
  if (line.includes("|") && idx + 1 < lines.length && isTableSep(lines[idx + 1])) return true;
  return false;
}

function renderEscapedBlocks(lines: string[]): string {
  const out: string[] = [];
  let i = 0;

  while (i < lines.length) {
    const line = lines[i];
    const trimmed = line.trim();

    if (!trimmed) {
      i++;
      continue;
    }

    // Fenced code block
    const fenceMatch = /^(```|~~~)([A-Za-z0-9_+#.-]*)\s*$/.exec(trimmed);
    if (fenceMatch) {
      const fence = fenceMatch[1];
      const lang = fenceMatch[2];
      i++;
      const codeLines: string[] = [];
      while (i < lines.length && lines[i].trim() !== fence) {
        codeLines.push(lines[i]);
        i++;
      }
      if (i < lines.length) i++;
      out.push(
        `<div class="md-code-wrap" style="margin:8px 0 12px">${lang ? `<div class="mono" style="font-size:10px;color:var(--text-3);text-transform:uppercase;letter-spacing:0.04em;margin-bottom:4px">${lang}</div>` : ""}<pre class="md-code" style="margin:0;max-height:none;color:var(--text)"><code>${codeLines.join("\n")}</code></pre></div>`
      );
      continue;
    }

    // Horizontal rule
    if (/^(?:-{3,}|\*{3,}|_{3,})\s*$/.test(trimmed)) {
      out.push('<hr class="md-hr">');
      i++;
      continue;
    }

    // Headings (# .. ######)
    const headMatch = /^(#{1,6})\s+(.+?)(?:\s+#+)?\s*$/.exec(trimmed);
    if (headMatch) {
      const lvl = headMatch[1].length;
      out.push(`<h${lvl} class="md-h md-h${lvl}">${renderInline(headMatch[2])}</h${lvl}>`);
      i++;
      continue;
    }

    // Blockquote
    if (/^&gt;/.test(trimmed)) {
      const qLines: string[] = [];
      while (i < lines.length && /^&gt;\s?/.test(lines[i].trim())) {
        qLines.push(lines[i].trim().replace(/^&gt;\s?/, ""));
        i++;
      }
      out.push(`<blockquote class="md-quote">${renderEscapedBlocks(qLines)}</blockquote>`);
      continue;
    }

    // Table
    if (line.includes("|") && i + 1 < lines.length && isTableSep(lines[i + 1])) {
      const headers = splitTableRow(line);
      const aligns = tableAligns(lines[i + 1]);
      i += 2;
      const rows: string[][] = [];
      while (i < lines.length && lines[i].trim() && lines[i].includes("|") && !/^```/.test(lines[i].trim())) {
        rows.push(splitTableRow(lines[i]));
        i++;
      }
      const ths = headers
        .map((h, ci) => `<th style="text-align:${aligns[ci] ?? "left"}">${renderInline(h)}</th>`)
        .join("");
      const trs = rows
        .map(
          (r) =>
            `<tr>${headers
              .map((_, ci) => `<td style="text-align:${aligns[ci] ?? "left"}">${renderInline(r[ci] ?? "")}</td>`)
              .join("")}</tr>`
        )
        .join("");
      out.push(
        `<div class="md-table-wrap"><table class="md-table"><thead><tr>${ths}</tr></thead>${trs ? `<tbody>${trs}</tbody>` : ""}</table></div>`
      );
      continue;
    }

    // Lists (task checklists, bullets, numbered lists)
    const ulMatch = /^\s*[-*+]\s+/.exec(line);
    const olMatch = /^\s*\d+[.)]\s+/.exec(line);
    if (ulMatch || olMatch) {
      const ordered = !!olMatch;
      const items: { task: boolean; checked: boolean; text: string }[] = [];
      while (i < lines.length) {
        const cur = lines[i];
        if (!cur.trim()) break;
        const mTask = /^\s*[-*+]\s+\[([ xX])\]\s+(.*)$/.exec(cur);
        const mUl = /^\s*[-*+]\s+(.*)$/.exec(cur);
        const mOl = /^\s*\d+[.)]\s+(.*)$/.exec(cur);
        if (!ordered && mTask) {
          items.push({ task: true, checked: mTask[1].toLowerCase() === "x", text: mTask[2] });
          i++;
        } else if (!ordered && mUl) {
          items.push({ task: false, checked: false, text: mUl[1] });
          i++;
        } else if (ordered && mOl) {
          items.push({ task: false, checked: false, text: mOl[1] });
          i++;
        } else if (/^\s{2,}\S/.test(cur) && items.length > 0 && !/^\s*\d+[.)]\s+/.test(cur) && !/^\s*[-*+]\s+/.test(cur)) {
          items[items.length - 1].text += " " + cur.trim();
          i++;
        } else {
          break;
        }
      }
      const hasTask = items.some((x) => x.task);
      const tag = ordered ? "ol" : "ul";
      const cls = `md-list${hasTask ? " md-tasks" : ""}`;
      const lis = items
        .map((it) =>
          it.task
            ? `<li class="md-task" style="list-style:none;display:flex;align-items:flex-start;gap:7px;margin-left:-16px"><input type="checkbox" disabled ${it.checked ? "checked" : ""} aria-label="Task item" style="margin-top:3px;accent-color:var(--green)"><span>${renderInline(it.text)}</span></li>`
            : `<li>${renderInline(it.text)}</li>`
        )
        .join("");
      out.push(`<${tag} class="${cls}">${lis}</${tag}>`);
      continue;
    }

    // Paragraph
    const pLines: string[] = [];
    while (i < lines.length && !isBlockStarter(lines, i)) {
      pLines.push(lines[i]);
      i++;
    }
    const para = pLines
      .map((l, idx) => {
        const hasHardBreak = / {2}$/.test(l) && idx < pLines.length - 1;
        const clean = l.trim();
        return renderInline(clean) + (hasHardBreak ? "<br>" : idx < pLines.length - 1 ? " " : "");
      })
      .join("");
    if (para.trim()) out.push(`<p class="md-p">${para}</p>`);
  }

  return out.join("");
}

export function renderMarkdownHtml(src: string): string {
  const escaped = esc(String(src ?? "").replace(/\r\n?/g, "\n"));
  if (!escaped.trim()) return "";
  return `<div class="md-prose">${renderEscapedBlocks(escaped.split("\n"))}</div>`;
}
