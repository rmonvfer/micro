return await new Promise((resolve) => {
  globalThis.microCancelPick?.();
  let selected = null;
  let previousOutline = "";

  function clearHighlight() {
    if (selected) selected.style.outline = previousOutline;
    selected = null;
  }

  function hover(event) {
    if (!event.isTrusted || !(event.target instanceof HTMLElement) || event.target === selected) return;
    clearHighlight();
    selected = event.target;
    previousOutline = selected.style.outline;
    selected.style.outline = "2px solid #38bdf8";
  }

  function finish(result) {
    clearHighlight();
    window.removeEventListener("pointermove", hover, true);
    window.removeEventListener("click", click, true);
    window.removeEventListener("keydown", cancel, true);
    delete globalThis.microCancelPick;
    resolve(result);
  }

  function click(event) {
    if (!event.isTrusted || !(event.target instanceof Element)) return;
    event.preventDefault();
    event.stopImmediatePropagation();
    const element = event.target;
    const rect = element.getBoundingClientRect();
    const selector =
      element.localName +
      (element.id ? "#" + CSS.escape(element.id) : "") +
      [...element.classList].slice(0, 4).map((name) => "." + CSS.escape(name)).join("");
    clearHighlight();
    finish(JSON.stringify({
      selector,
      text: (element.textContent || "").trim().slice(0, 1500),
      html: element.outerHTML.slice(0, 4000),
      width: Math.round(rect.width),
      height: Math.round(rect.height),
    }));
  }

  function cancel(event) {
    if (event.isTrusted && event.key === "Escape") {
      event.preventDefault();
      event.stopImmediatePropagation();
      finish(null);
    }
  }

  globalThis.microCancelPick = () => finish(null);
  window.addEventListener("pointermove", hover, true);
  window.addEventListener("click", click, true);
  window.addEventListener("keydown", cancel, true);
});
