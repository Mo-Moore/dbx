/**
 * Dense searchable combobox for plugin forms (vanilla).
 * API mirrors a native <select>: .value, change events, setOptions().
 */

function normalize(text) {
  return String(text || "")
    .toLowerCase()
    .normalize("NFKD")
    .replace(/[\u0300-\u036f]/g, "");
}

export function createSearchableSelect(mount, options = {}) {
  const {
    id = "",
    placeholder = "",
    emptyLabel = "",
  } = options;

  const root = document.createElement("div");
  root.className = "ss-combobox";
  root.dataset.open = "0";

  const input = document.createElement("input");
  input.type = "text";
  input.className = "ss-input";
  input.setAttribute("role", "combobox");
  input.setAttribute("aria-expanded", "false");
  input.setAttribute("aria-autocomplete", "list");
  input.setAttribute("autocomplete", "off");
  input.setAttribute("spellcheck", "false");
  if (id) input.id = id;
  input.placeholder = placeholder;

  const listId = `${id || `ss-${Math.random().toString(36).slice(2, 8)}`}-listbox`;
  input.setAttribute("aria-controls", listId);

  const list = document.createElement("ul");
  list.className = "ss-list";
  list.id = listId;
  list.setAttribute("role", "listbox");
  list.hidden = true;

  root.append(input, list);
  mount.replaceWith(root);

  let items = [];
  let selectedValue = "";
  let activeIndex = -1;
  let suppressBlur = false;

  function selectedLabel() {
    const hit = items.find((item) => item.value === selectedValue);
    return hit ? hit.label : "";
  }

  function syncInputDisplay() {
    input.value = selectedLabel();
  }

  function setOpen(open) {
    root.dataset.open = open ? "1" : "0";
    input.setAttribute("aria-expanded", open ? "true" : "false");
    list.hidden = !open;
    if (!open) {
      activeIndex = -1;
      syncInputDisplay();
    }
  }

  function filteredItems(query) {
    const q = normalize(query);
    if (!q) return items.slice();
    return items.filter((item) => normalize(item.label).includes(q) || normalize(item.value).includes(q));
  }

  function renderList(query) {
    const rows = filteredItems(query);
    list.innerHTML = "";
    if (!rows.length) {
      const empty = document.createElement("li");
      empty.className = "ss-empty";
      empty.textContent = emptyLabel || placeholder || "—";
      list.appendChild(empty);
      activeIndex = -1;
      return rows;
    }
    rows.forEach((item, index) => {
      const li = document.createElement("li");
      li.className = "ss-option";
      li.setAttribute("role", "option");
      li.dataset.value = item.value;
      li.dataset.index = String(index);
      li.setAttribute("aria-selected", item.value === selectedValue ? "true" : "false");
      li.textContent = item.label;
      if (item.value === selectedValue) li.classList.add("is-selected");
      list.appendChild(li);
    });
    return rows;
  }

  function highlight(index) {
    const options = [...list.querySelectorAll(".ss-option")];
    options.forEach((el) => el.classList.remove("is-active"));
    activeIndex = index;
    if (activeIndex < 0 || activeIndex >= options.length) return;
    const el = options[activeIndex];
    el.classList.add("is-active");
    el.scrollIntoView({ block: "nearest" });
  }

  function commit(value, { silent = false } = {}) {
    const next = String(value ?? "");
    const changed = next !== selectedValue;
    selectedValue = next;
    syncInputDisplay();
    setOpen(false);
    if (!silent && changed) {
      root.dispatchEvent(new Event("change", { bubbles: true }));
    }
  }

  function pickIndex(index) {
    const options = [...list.querySelectorAll(".ss-option")];
    const el = options[index];
    if (!el) return;
    commit(el.dataset.value);
  }

  input.addEventListener("focus", () => {
    input.value = "";
    renderList("");
    setOpen(true);
    highlight(items.findIndex((item) => item.value === selectedValue));
  });

  input.addEventListener("input", () => {
    renderList(input.value);
    setOpen(true);
    highlight(0);
  });

  input.addEventListener("keydown", (event) => {
    const open = root.dataset.open === "1";
    if (event.key === "ArrowDown") {
      event.preventDefault();
      if (!open) {
        renderList(input.value);
        setOpen(true);
        highlight(0);
        return;
      }
      const count = list.querySelectorAll(".ss-option").length;
      if (!count) return;
      highlight((activeIndex + 1) % count);
    } else if (event.key === "ArrowUp") {
      event.preventDefault();
      if (!open) return;
      const count = list.querySelectorAll(".ss-option").length;
      if (!count) return;
      highlight((activeIndex - 1 + count) % count);
    } else if (event.key === "Enter") {
      if (!open) return;
      event.preventDefault();
      if (activeIndex >= 0) pickIndex(activeIndex);
    } else if (event.key === "Escape") {
      if (!open) return;
      event.preventDefault();
      setOpen(false);
      input.blur();
    } else if (event.key === "Tab") {
      setOpen(false);
    }
  });

  list.addEventListener("mousedown", (event) => {
    const option = event.target.closest(".ss-option");
    if (!option) return;
    event.preventDefault();
    suppressBlur = true;
    commit(option.dataset.value);
  });

  input.addEventListener("blur", () => {
    window.setTimeout(() => {
      if (suppressBlur) {
        suppressBlur = false;
        return;
      }
      setOpen(false);
    }, 0);
  });

  document.addEventListener("pointerdown", (event) => {
    if (!root.contains(event.target)) setOpen(false);
  });

  const api = {
    get el() {
      return root;
    },
    get value() {
      return selectedValue;
    },
    set value(next) {
      commit(next, { silent: true });
    },
    get options() {
      return items.slice();
    },
    setOptions(nextItems, nextPlaceholder) {
      items = (nextItems || []).map((item) => ({
        value: String(item.value ?? ""),
        label: String(item.label ?? item.value ?? ""),
      }));
      if (typeof nextPlaceholder === "string") {
        input.placeholder = nextPlaceholder;
      }
      if (selectedValue && !items.some((item) => item.value === selectedValue)) {
        selectedValue = "";
      }
      syncInputDisplay();
      if (root.dataset.open === "1") renderList(input.value);
    },
    addEventListener(type, listener, opts) {
      root.addEventListener(type, listener, opts);
    },
    removeEventListener(type, listener, opts) {
      root.removeEventListener(type, listener, opts);
    },
  };

  syncInputDisplay();
  return api;
}

export function fillSearchableSelect(control, items, getValue, getLabel, placeholder) {
  const previous = control.value;
  const mapped = items.map((item) => ({
    value: getValue(item),
    label: getLabel(item),
  }));
  control.setOptions(mapped, placeholder);
  if (previous && mapped.some((item) => item.value === previous)) {
    control.value = previous;
  }
}
