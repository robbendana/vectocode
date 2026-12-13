import { esc } from "./dom";

// Work on escaped prose. Insert generated markup only after the emphasis
// pass, so punctuation in URLs never becomes markup inside an attribute.
function renderInline(escaped: string, literal=false): string {
  const tokens: string[] = [];
  const token = (html:string) => `\0${tokens.push(html)-1}\0`;
  const link = (url:string, label?:string, image=false) => {
    const raw=url.replace(/&amp;/g,"&");
    const title=label ? formatEmphasis(label) : url;
    if (/[\\\s"'<>\0]|&(?:quot|#39|lt|gt);/i.test(raw)) return title;
    if (/^vectocode:\/\//i.test(raw)) {
      return `<span data-workbench-link="${esc(raw.slice(12))}">${title}</span>`;
    }
    if (/^https?:\/\//i.test(raw)) {
      try {
        const u=new URL(raw);
        if (!u.hostname || u.username || u.password) return label || "Invalid link";
        const display = label ? title : !literal && url.length>75 ? esc(u.host + "/…" + u.pathname.split("/").pop()!.slice(-30)) : url;
        return `<a class="md-link" href="${esc(u.href)}" title="${esc(u.href)}" target="_blank" rel="noopener noreferrer">${image?"↗ ":""}${display}</a>`;
      } catch { return title; }
    }
    if (label && !/^[/.]|[?:]/.test(raw.replace(/^\.\//,""))) {
      return `<span data-project-path="${esc(raw)}">${title}</span>`;
    }
    return title;
  };
  let s=literal ? escaped : escaped.replace(/`([^`\n]+)`/g,(_,code)=>token(`<code class="md-inline-code">${code}</code>`));
  if(!literal) s=s.replace(/(!?)\[([^\]\n]{0,2048})\]\(((?:[^()\s]|\([^()\s]*\))+)\)/g,
    (_,mark,label,url)=>token(link(url,label || (mark?"Image":"File"),!!mark)));
  if (literal) s=s.replace(/\[([^\]\n]{1,2048})\]\((vectocode:\/\/[^\s()]+)\)/gi,
    (_,label,url)=>token(link(url,label)));
  s=s.replace(/(?:https?|vectocode):\/\/[^\s<>\0]+/gi,match=>{
    let url=match.split(/&(?:quot|gt|lt|#39);/i)[0].replace(/[.,;:!?\]}]+$/,"");
    if(url.endsWith(")") && !url.includes("(")) url=url.slice(0,-1);
    return token(link(url))+match.slice(url.length);
  });
  const restore=(_:string,index:string)=>tokens[Number(index)] ?? "";
  return (literal?s:formatEmphasis(s)).replace(/\0(\d+)\0/g,restore).replace(/\0(\d+)\0/g,restore);
}

export function plainWithLinks(text: string) {
  return renderInline(esc(text.replace(/\0/g,"�")),true);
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
    if (trimmed[i] === "`") {
      const end = trimmed.indexOf("`", i + 1);
      if (end >= 0) {
        cur += trimmed.slice(i, end + 1).replace(/\\\|/g, "|");
        i = end;
        continue;
      }
    }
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

function renderEscapedBlocks(lines: string[], depth=0): string {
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
    const fenceMatch = /^(`{3,}|~{3,})\s*([A-Za-z0-9_+#.-]*)/.exec(trimmed);
    if (fenceMatch) {
      const fence = fenceMatch[1];
      const lang = fenceMatch[2];
      i++;
      const codeLines: string[] = [];
      const close = (line:string) => line.length>=fence.length && line.startsWith(fence)
        && (fence[0]==="`" ? /^`+$/.test(line) : /^~+$/.test(line));
      while (i < lines.length && !close(lines[i].trim())) {
        codeLines.push(lines[i]);
        i++;
      }
      if (i < lines.length) i++;
      out.push(
        `<div class="md-code-wrap" data-language="${lang}" style="margin:8px 0 12px">${lang ? `<div class="mono" style="font-size:10px;color:var(--text-3);text-transform:uppercase;letter-spacing:0.04em;margin-bottom:4px">${lang}</div>` : ""}<pre class="md-code" style="margin:0;max-height:none;color:var(--text)"><code>${codeLines.join("\n")}</code></pre></div>`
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
      out.push(`<blockquote class="md-quote">${depth < 10 ? renderEscapedBlocks(qLines,depth+1) : qLines.join("<br>")}</blockquote>`);
      continue;
    }

    // Table
    if (line.includes("|") && i + 1 < lines.length && isTableSep(lines[i + 1])) {
      const headers = splitTableRow(line);
      const aligns = tableAligns(lines[i + 1]);
      i += 2;
      const rows: string[][] = [];
      while (i < lines.length && lines[i].trim() && lines[i].includes("|") && !/^(?:```|~~~)/.test(lines[i].trim())) {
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

    // Keep nested blocks inside their own step. Remove only the marker's
    // indentation so copied text and code retain their internal spacing.
    const marker = /^(\s*)([-*+]|\d+[.)])\s+/;
    const first = marker.exec(line);
    if (first) {
      const ordered = /^\d/.test(first[2]);
      const items: string[] = [];
      let hasTask = false;
      while (i < lines.length) {
        const match = marker.exec(lines[i]);
        if (!match || match[1].length !== first[1].length || /^\d/.test(match[2]) !== ordered) break;
        let title = lines[i++].slice(match[0].length);
        const task = !ordered && /^\[([ xX])\]\s+/.exec(title);
        if (task) title = title.slice(task[0].length);
        const continuation: string[] = [];
        while (i < lines.length) {
          const next = lines[i];
          if (next.trim() && next.search(/\S/) < match[0].length) break;
          continuation.push(next.slice(match[0].length));
          i++;
        }
        let content = renderInline(title);
        if (continuation.length) {
          content += depth < 10 ? renderEscapedBlocks(continuation, depth + 1) : continuation.join("<br>");
        }
        if (task) {
          hasTask = true;
          const checked = task[1].toLowerCase() === "x" ? " checked" : "";
          items.push(`<li class="md-task"><input type="checkbox" disabled${checked} aria-label="Task item"><div style="min-width:0">${content}</div></li>`);
        } else items.push(`<li>${content}</li>`);
      }
      const tag = ordered ? "ol" : "ul";
      const start = ordered ? ` start="${parseInt(first[2], 10)}"` : "";
      out.push(`<${tag}${start} class="md-list${hasTask ? " md-tasks" : ""}">${items.join("")}</${tag}>`);
      continue;
    }

    // Paragraph
    const pLines: string[] = [];
    while (i < lines.length && !isBlockStarter(lines, i)) {
      pLines.push(lines[i]);
      i++;
    }
    if (!pLines.length) pLines.push(lines[i++]);
    const para = pLines
      .map((l, idx) => {
        const hasHardBreak = / {2}$/.test(l) && idx < pLines.length - 1;
        const clean = l.trim();
        return renderInline(clean) + (hasHardBreak ? "<br>" : idx < pLines.length - 1 ? "\n" : "");
      })
      .join("");
    if (para.trim()) out.push(`<p class="md-p">${para}</p>`);
  }

  return out.join("");
}

export function renderMarkdownHtml(src: string): string {
  const escaped = esc(String(src ?? "").replace(/\0/g,"�").replace(/\r\n?/g, "\n"));
  if (!escaped.trim()) return "";
  return `<div class="md-prose">${renderEscapedBlocks(escaped.split("\n"))}</div>`;
}
