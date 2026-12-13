// Run against the shipped DOM after the pointer leaves the selection. Focus
// outlines, real actions, toggles and borders between panes are independent.
() => {
  const problems = [];
  const visible = el => el.getClientRects().length && getComputedStyle(el).visibility !== "hidden";
  const transparent = color => color === "transparent" || color.endsWith(", 0)");
  const check = (el, group) => {
    const css = getComputedStyle(el);
    const label = (group ? "group " : "item ") + el.className + " in " + el.parentElement.className;
    if (!transparent(css.backgroundColor) || css.backgroundImage !== "none") problems.push(label + " fill");
    if (css.boxShadow !== "none" && (group || !css.boxShadow.includes("inset") ||
      !/0px -[12](?:\.5)?px 0px 0px/.test(css.boxShadow))) problems.push(label + " shadow");
    for (const side of ["Left", "Right", "Top"]) {
      if (parseFloat(css["border"+side+"Width"]) && !transparent(css["border"+side+"Color"]))
        problems.push(label + " border" + side);
    }
  };
  const groups = ".quota-switch,.seg,.vc-segments,.plugin-scopes,.vp-vault-tabs,.sv-providers,.conn-filters,.filter-bar,.ck-tabs";
  for (const group of document.querySelectorAll(groups)) {
    if (!visible(group)) continue;
    check(group,true);
    for (const el of group.querySelectorAll("button")) if (visible(el) && !el.matches(":hover")) check(el,false);
  }
  for (const el of document.querySelectorAll(".ck-entry[aria-pressed=true],.ck-line[aria-pressed=true],.brw-tab.current,.sb-checks .sb-link.on,.chip-toggle.on")) {
    if (visible(el) && !el.matches(":hover")) check(el,false);
  }
  const accent = document.createElement("span");
  accent.style.color = "var(--vc-accent-ink)";
  document.body.append(accent);
  const ink = getComputedStyle(accent).color;
  accent.remove();
  for (const el of document.querySelectorAll(".quota-switch button")) {
    if (!visible(el)) continue;
    const line = getComputedStyle(el,"::after");
    const isLine = line.content !== "none" && parseFloat(line.height) > 0 && parseFloat(line.height) <= 2 &&
      line.backgroundColor === ink;
    if (isLine !== (el.getAttribute("aria-pressed") === "true")) problems.push("usage underline");
  }
  return problems;
}
