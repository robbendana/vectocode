const ABBREV = /\b(?:mr|mrs|ms|dr|prof|sr|jr|st|vs|etc|fig|no|vol|rev|approx|dept|est|min|max|jan|feb|mar|apr|jun|jul|aug|sep|sept|oct|nov|dec)$/i;
const SENTENCE_END = /[.!?。！？]/;
const CJK_SENTENCE = /[。！？]/;
const CLAUSE_END = /[,;:—–、；：]/;
const FIRST_FAST = 70;
const FIRST_MAX = 110;
const PIECE_MAX = 170;

function isSentenceBoundary(chars: string[], pos: number): boolean {
  const ch = chars[pos - 1];
  if (!ch || !SENTENCE_END.test(ch)) return false;
  if (CJK_SENTENCE.test(ch)) return true;
  if (pos < chars.length && !/\s/.test(chars[pos])) return false;
  if (ch === ".") {
    // Do not break on decimals (3.14), version numbers (v2.1), or common abbreviations (Dr., Mr., vs.).
    const prev = chars[pos - 2] ?? "";
    const after = chars[pos + 1] ?? "";
    if (/\d/.test(prev) && /\d/.test(after)) return false;
    const prefix = chars.slice(Math.max(0, pos - 12), pos - 1).join("");
    if (ABBREV.test(prefix)) return false;
    if (/(?:^|\s)[A-Za-z]$/.test(prefix)) return false;
  }
  return true;
}

function isClauseBoundary(chars: string[], pos: number): boolean {
  const ch = chars[pos - 1];
  if (!ch || !CLAUSE_END.test(ch)) return false;
  if (/[、；：]/.test(ch)) return true;
  return pos >= chars.length || /\s/.test(chars[pos]);
}

function pickCut(chars: string[], start: number, first: boolean): number {
  const remaining = chars.length - start;
  const hardMax = first ? FIRST_MAX : PIECE_MAX;
  const fastCap = first ? FIRST_FAST : PIECE_MAX;
  if (remaining <= fastCap) return chars.length;

  const scan = (from: number, to: number, pred: (p: number) => boolean): number => {
    const hi = Math.min(chars.length, to);
    for (let p = hi; p >= from; p--) {
      if (pred(p)) return p;
    }
    return 0;
  };

  if (first) {
    // 1. Crisp first sentence within fast start budget (<= 70 chars)
    const fastSentence = scan(start + 18, start + FIRST_FAST, (p) => isSentenceBoundary(chars, p));
    if (fastSentence) return fastSentence;
    // 2. Natural clause pause within fast start budget (~36..70 chars)
    const fastClause = scan(start + 36, start + FIRST_FAST, (p) => isClauseBoundary(chars, p));
    if (fastClause) return fastClause;
    // 3. Complete opening sentence up to FIRST_MAX (110 chars) rather than chopping mid-sentence
    const nearSentence = scan(start + FIRST_FAST + 1, start + hardMax, (p) => isSentenceBoundary(chars, p));
    if (nearSentence) return nearSentence;
    // 4. Clause boundary up to FIRST_MAX (110 chars)
    const nearClause = scan(start + FIRST_FAST + 1, start + hardMax, (p) => isClauseBoundary(chars, p));
    if (nearClause) return nearClause;
    // 5. Word boundary within fast cap (never mid-word)
    const word = scan(start + 1, start + FIRST_FAST, (p) => p < chars.length && /\s/.test(chars[p]));
    return word || Math.min(chars.length, start + FIRST_FAST);
  }

  // Subsequent chunks: prefer natural sentence boundaries (<= PIECE_MAX = 170 chars)
  const sentence =
    scan(start + 40, start + hardMax, (p) => isSentenceBoundary(chars, p)) ||
    scan(start + 18, start + hardMax, (p) => isSentenceBoundary(chars, p));
  if (sentence) return sentence;
  // Long single sentence (> 170 chars): break cleanly on clause punctuation
  const clause = scan(start + 60, start + hardMax, (p) => isClauseBoundary(chars, p));
  if (clause) return clause;
  // Fallback: last whitespace boundary (never split mid-word), hard-slice only for unbroken token runs
  const word = scan(start + 1, start + hardMax, (p) => p < chars.length && /\s/.test(chars[p]));
  return word || Math.min(chars.length, start + hardMax);
}

// Prepare speech only. Preserve the original Markdown for display and copy.
export function narration(text:string, spanish=false):string[] {
  const date = new Intl.DateTimeFormat(spanish?"es-MX":"en-US",{dateStyle:"long",timeZone:"UTC"});
  const units:Record<string,string>=spanish ?
    {ms:"milisegundos",km:"kilómetros",kg:"kilogramos",MB:"megabytes",GB:"gigabytes",KB:"kilobytes"} :
    {ms:"milliseconds",km:"kilometers",kg:"kilograms",MB:"megabytes",GB:"gigabytes",KB:"kilobytes"};
  const clean=text
    .replace(/^(?: {0,3})(`{3,}|~{3,})[^\n]*\n[\s\S]*?(?:^ {0,3}\1\s*$|(?![\s\S]))/gm," ")
    .replace(/!?\[([^\]\n]*)\]\((?:[^()\n]|\([^()\n]*\))*\)/g,"$1")
    .replace(/(?:(?:https?|vectocode):\/\/|www\.)[^\s<>]+/gi, m=>/[.?!]$/.test(m)?m.slice(-1):" ")
    .replace(/<[^>\n]{1,200}>/g," ")
    .replace(/\b\d{4}-\d{2}-\d{2}\b/g,m=>Number.isFinite(Date.parse(m))?date.format(new Date(m)):m)
    .replace(/\b(?:[a-f\d]{16,}|\d{8,})\b/gi," ")
    .replace(/^\s*(?:[-+*]\s+|\d+[.)]\s+|#{1,6}\s*|>\s*)/gm,"")
    .replace(/[`*~_]/g," ").replace(/[ \t]*\|[ \t]*/g,", ")
    .replace(/(\d)\s*%/g,spanish?"$1 por ciento":"$1 percent")
    .replace(/\$(\d[\d,]*(?:\.\d+)?)/g,spanish?"$1 dólares":"$1 dollars")
    .replace(/(\d)\s*(ms|km|kg|KB|MB|GB)\b/g,(_,n,key)=>n+" "+units[key])
    .replace(/\b(e\.g\.|i\.e\.)\s/gi, m=>m[0].toLowerCase()==="e"?(spanish?"por ejemplo, ":"for example, "):(spanish?"es decir, ":"that is, "))
    // Sanitize dashes and quotes so local neural TTS engines never drop OOV tokens.
    .replace(/(\d)[ \t]*[–—][ \t]*(\d)/g, spanish ? "$1 a $2" : "$1 to $2")
    .replace(/[ \t]*[—–]+[ \t]*/g, ", ")
    .replace(/[“”"«»„‟]/g, " ")
    .replace(/[‘’‚‛]/g, "'")
    .replace(/(?<![\p{L}\p{N}])'+|'+(?![\p{L}\p{N}])/gu, "")
    .replace(/,[ \t]*([,.;:!?])/g, "$1")
    .split(/\n+/).map(v=>v.trim().replace(/^[,\s]+|[,\s]+$/g,"").replace(/\s+/g," "))
    .filter(v=>/[\p{L}\p{N}]/u.test(v))
    .map((v,i,a)=>i<a.length-1 && !/[.!?:。！？]$/.test(v)?v+".":v).join(" ");
  const result:string[]=[];
  const chars=Array.from(clean);
  for(let i=0;i<chars.length;) {
    const end=pickCut(chars, i, result.length === 0);
    const chunk=chars.slice(i,end).join("").trim();
    if (chunk) result.push(chunk);
    i=Math.max(i+1,end);
    while(i<chars.length && /\s/.test(chars[i])) i++;
  }
  return result;
}
