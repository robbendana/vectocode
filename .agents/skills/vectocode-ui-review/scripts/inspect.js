// Evaluate this expression in a local test page. No text or attribute values leave the page.
(() => {
  const controls = [
    'button', 'a[href]', 'input:not([type="hidden"])', 'textarea', 'select', 'summary',
    '[role="button"]', '[role="link"]', '[role="menuitem"]', '[role="tab"]',
    '[role="checkbox"]', '[role="switch"]', '[role="radio"]',
    '[contenteditable="true"]'
  ].join(',');
  const issues = [];
  const px = value => parseFloat(value) || 0;
  const rect = el => {
    if (!el.getClientRects().length || el.closest('[hidden], [inert]')) return null;
    const style = getComputedStyle(el);
    if (style.visibility !== 'visible') return null;
    if (el.checkVisibility && !el.checkVisibility({opacityProperty: true, visibilityProperty: true})) return null;
    const box = el.getBoundingClientRect();
    return box.width && box.height ? box : null;
  };
  const framed = s => ['Top','Right','Bottom','Left'].every(side =>
    px(s['border' + side + 'Width']) > 0 && !['transparent','rgba(0, 0, 0, 0)'].includes(s['border' + side + 'Color']));
  const radius = s => Math.max(...['TopLeft','TopRight','BottomLeft','BottomRight'].map(c =>
    px(s['border' + c + 'Radius'])));
  for (const el of document.body.querySelectorAll('*')) {
    const r = rect(el);
    if (!r) continue;
    const s = getComputedStyle(el);
    const note = kind => issues.push({
      kind, tag: el.localName, x: Math.round(r.x), y: Math.round(r.y),
      w: Math.round(r.width), h: Math.round(r.height)
    });
    if (el.matches(controls)) {
      if (el.parentElement?.closest(controls)) note('nested-interaction');
      if (Math.min(r.width,r.height) < 24) note('small-target');
      if (r.width > 1.4 * r.height && radius(s) >= 0.45 * r.height) note('pill');
    }
    if (radius(s) && px(s.borderLeftWidth) >= 2 && px(s.borderLeftWidth) > px(s.borderRightWidth)
        && !['transparent','rgba(0, 0, 0, 0)'].includes(s.borderLeftColor)) note('side-accent');
    if (r.width >= 96 && r.height >= 48 && radius(s) && framed(s) && el.parentElement) {
      const p = getComputedStyle(el.parentElement);
      if (framed(p) && radius(p)) note('nested-frame');
    }
  }
  return issues;
})()
