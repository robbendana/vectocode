// Inspect the actual rendered theme. Composite foreground and surface separately
// at each opacity group, including placeholder styles and inherited SVG strokes.
() => {
  const ctx = document.createElement("canvas").getContext("2d", {willReadFrequently:true});
  const cache = new Map();
  const rgb = color => {
    if (!cache.has(color)) {
      if (color.startsWith("rgb")) {
        const [r,g,b,a=1]=color.match(/[0-9.]+/g).map(Number);
        cache.set(color,[r,g,b,a]);
        return cache.get(color);
      }
      ctx.clearRect(0,0,1,1);
      ctx.fillStyle = color;
      ctx.fillRect(0,0,1,1);
      const [r,g,b,a] = ctx.getImageData(0,0,1,1).data;
      cache.set(color, [r,g,b,a/255]);
    }
    return cache.get(color);
  };
  const over = ([r,g,b,a], [x,y,z,k]) => {
    const m = k*(1-a), n = a+m;
    return n ? [(r*a+x*m)/n,(g*a+y*m)/n,(b*a+z*m)/n,n] : [0,0,0,0];
  };
  const lum = a => a.slice(0,3).reduce((s,n,i) => {
    const c=n/255;
    return s+[.2126,.7152,.0722][i]*(c<=.04045?c/12.92:((c+.055)/1.055)**2.4);
  },.05);
  const failures = new Set(), checked = {};
  const check = (element, type, color, threshold, fade=1) => {
    let fg = [...rgb(color)], bg = [0,0,0,0];
    fg[3] *= fade;
    for (let e=element; e; e=e.parentElement) {
      const css = getComputedStyle(e);
      const fill = rgb(css.backgroundColor);
      fg = over(fg,fill); bg = over(bg,fill);
      fg[3] *= +css.opacity; bg[3] *= +css.opacity;
      if (+css.opacity===0) return;
      if (bg[3]===1) break;
    }
    const canvas=rgb(getComputedStyle(document.documentElement).getPropertyValue("--canvas"));
    const a=lum(over(fg,canvas)), b=lum(over(bg,canvas));
    const ratio=Math.max(a,b)/Math.min(a,b);
    checked[type]=(checked[type]||0)+1;
    if (ratio+.00001<threshold) {
      const path=[];
      for(let e=element; e && path.length<3; e=e.parentElement)
        path.unshift(e.id?"#"+e.id:e.classList[0]?"."+e.classList[0]:e.localName);
      failures.add(type+" "+ratio.toFixed(2)+" < "+threshold+" "+path.join(" ")+" "+color);
    }
  };
  for(const el of document.querySelectorAll("body *")){
    if(el.closest("[hidden], [inert], option, :disabled, [aria-disabled=true]"))continue;
    const r=el.getBoundingClientRect();
    if (!r.width || !r.height || r.top>=innerHeight || r.bottom<=0 || r.left>=innerWidth || r.right<=0) continue;
    const cs=getComputedStyle(el);
    if(cs.visibility!=="visible") continue;
    const size=parseFloat(cs.fontSize);
    if(el.matches("svg.i,.fleet-board > svg g")){
      check(el,"icon",cs.stroke==="none"?cs.color:cs.stroke,3);
    } else if (el.matches(":placeholder-shown")) {
      const ph=getComputedStyle(el,"::placeholder");
      check(el,"placeholder",ph.color,4.5,+ph.opacity);
    } else if (el.matches("select,input:not([type=checkbox],[type=radio],[type=color],[type=range],[type=file]),textarea") ||
      Array.from(el.childNodes).some(n=>n.nodeType===3 && n.textContent.trim())){
      if(el.closest("svg,canvas,video,audio"))continue;
      check(el,"text",cs.color,(size>=24||(+cs.fontWeight>=700&&size>=18.67))?3:4.5);
    }
    if (el.matches("[aria-pressed=true], [aria-selected=true], .on, .current") &&
        parseFloat(cs.borderBottomWidth)>=1.5 && rgb(cs.borderBottomColor)[3]>0)
      check(el,"selection",cs.borderBottomColor,3);
  }
  return {checked,failures:Array.from(failures)};
}
