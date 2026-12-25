const { action: command, url } = JSON.parse(request);
const result = (fields) => JSON.stringify(fields);
const page = document.defaultView;
if (!page || page.location.href !== url) {
  return result({ error: "The browser navigated before this action started." });
}

if (command.action === "scroll") {
  page.scrollBy(0, command.pixels);
  return result({ scrolled: command.pixels });
}

let element;
try {
  element = command.selector ? document.querySelector(command.selector) : document.body;
} catch {
  return result({ error: "The CSS selector is invalid." });
}
if (!element || !(element instanceof HTMLElement) ||
    !(element.checkVisibility?.() ?? element.getClientRects().length > 0)) {
  return result({ error: "No visible element matches that selector." });
}
if (element instanceof HTMLInputElement && ["password", "hidden", "file"].includes(element.type)) {
  return result({ error: "This control is unavailable to the agent." });
}

const pageText = () => element.innerText.slice(0, 6000);
switch (command.action) {
  case "read":
    return result({ url: page.location.href, title: document.title.slice(0, 200), text: pageText() });
  case "select": {
    const selection = page.getSelection();
    if (!selection) return result({ error: "Text selection is unavailable." });
    const range = document.createRange();
    range.selectNodeContents(element);
    selection.removeAllRanges();
    selection.addRange(range);
    element.scrollIntoView({ block: "nearest" });
    return result({ text: pageText() });
  }
  case "click":
    if (element.matches(":disabled") || element.closest("[inert]")) {
      return result({ error: "The control is disabled." });
    }
    element.click();
    return result({ clicked: true });
  case "type": {
    const input = element instanceof HTMLInputElement;
    if (!(element instanceof HTMLTextAreaElement) &&
        !(input && ["text", "search", "url", "tel", "email", "number"].includes(element.type))) {
      return result({ error: "This action requires an editable text field." });
    }
    if (element.disabled || element.readOnly || element.closest("[inert]")) {
      return result({ error: "The field is read-only or disabled." });
    }
    const prototype = input ? HTMLInputElement.prototype : HTMLTextAreaElement.prototype;
    element.focus();
    Object.getOwnPropertyDescriptor(prototype, "value").set.call(element, command.text);
    element.dispatchEvent(new Event("input", { bubbles: true }));
    element.dispatchEvent(new Event("change", { bubbles: true }));
    return result({ typed: true });
  }
  default:
    return result({ error: "Unsupported page action." });
}
