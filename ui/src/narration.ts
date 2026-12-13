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
    .split(/\n+/).map(v=>v.trim().replace(/^[,\s]+|[,\s]+$/g,"").replace(/\s+/g," "))
    .filter(v=>/[\p{L}\p{N}]/u.test(v))
    .map((v,i,a)=>i<a.length-1 && !/[.!?:。！？]$/.test(v)?v+".":v).join(" ");
  const result:string[]=[];
  const chars=Array.from(clean);
  for(let i=0;i<chars.length;) {
    const limit=Math.min(chars.length,i+(result.length?220:70));
    let end=limit;
    if (end<chars.length) {
      let word=0;
      for(let j=limit;j>i;j--) {
        if (!/\s/.test(chars[j])) continue;
        word ||= j;
        if (/[.!?。！？]/.test(chars[j-1]) && j-i>13) { word=j; break; }
      }
      end=word || limit;
    }
    const chunk=chars.slice(i,end).join("").trim();
    if (chunk) result.push(chunk);
    i=end;
    while(i<chars.length && /\s/.test(chars[i])) i++;
  }
  return result;
}
