(function (action) {
  var doc = document;
  var win = window;
  var here = String((win.location && win.location.href) || "");
  var holder = win.__hermesPreviewHolder;
  if (!holder || holder.lastUrl !== here) {
    if (holder && holder.annotations) {
      holder.annotations.forEach(function (entry) {
        if (entry && entry.box && entry.box.parentNode) {
          entry.box.parentNode.removeChild(entry.box);
        }
      });
    }
    holder = {
      lastUrl: here,
      refs: new Map(),
      annotations: new Map(),
      lastSnapshot: new Map(),
      repositionBound: false
    };
    win.__hermesPreviewHolder = holder;
  }

  function repositionAnnotations() {
    holder.annotations.forEach(function (entry, key) {
      if (!entry || !entry.el || !entry.el.isConnected) {
        if (entry && entry.box && entry.box.parentNode) {
          entry.box.parentNode.removeChild(entry.box);
        }
        holder.annotations.delete(key);
        return;
      }
      var r = entry.el.getBoundingClientRect();
      entry.box.style.left = Math.max(0, r.left - 2) + "px";
      entry.box.style.top = Math.max(0, r.top - 2) + "px";
      entry.box.style.width = Math.max(0, r.width + 4) + "px";
      entry.box.style.height = Math.max(0, r.height + 4) + "px";
    });
  }

  if (!holder.repositionBound) {
    holder.repositionBound = true;
    win.addEventListener("scroll", repositionAnnotations, { capture: true, passive: true });
    win.addEventListener("resize", repositionAnnotations, { passive: true });
  }

  function isVisible(el) {
    if (!el || !el.getBoundingClientRect) return false;
    var cs = win.getComputedStyle ? win.getComputedStyle(el) : null;
    if (cs && (cs.display === "none" || cs.visibility === "hidden" || parseFloat(cs.opacity) === 0)) {
      return false;
    }
    var r = el.getBoundingClientRect();
    return r.width > 1 && r.height > 1;
  }

  function roleOf(el) {
    var role = el.getAttribute("role");
    if (role) return role;
    var tag = el.tagName.toLowerCase();
    if (tag === "input") return "input:" + (el.type || "text");
    return tag;
  }

  function labelOf(el) {
    var aria = el.getAttribute("aria-label");
    if (aria && aria.trim()) return aria.trim().slice(0, 80);
    if (el.id) {
      var lbl = doc.querySelector('label[for="' + el.id.replace(/"/g, '\\"') + '"]');
      if (lbl && lbl.textContent && lbl.textContent.trim()) {
        return lbl.textContent.trim().slice(0, 80);
      }
    }
    var txt = (el.innerText || el.textContent || "").replace(/\s+/g, " ").trim();
    if (txt) return txt.slice(0, 80);
    var ph = el.getAttribute("placeholder") || el.getAttribute("title") || el.getAttribute("name");
    if (ph && ph.trim()) return ph.trim().slice(0, 80);
    return "";
  }

  function prefixFor(role) {
    if (role === "button") return "btn";
    if (role === "a" || role === "link") return "lnk";
    if (role === "select") return "sel";
    if (role === "input:checkbox" || role === "checkbox") return "chk";
    if (role === "input:radio" || role === "radio") return "rad";
    if (role.indexOf("input") === 0 || role === "textarea" || role === "textbox" || role === "searchbox") return "inp";
    return "el";
  }

  function slugify(s) {
    return String(s || "")
      .toLowerCase()
      .replace(/[^a-z0-9]+/g, "-")
      .replace(/^-+|-+$/g, "")
      .slice(0, 24);
  }

  function mintRef(el, role, label, used) {
    var base = prefixFor(role) + "-" + (slugify(label) || slugify(el.id) || "item");
    var ref = base;
    var n = 2;
    while (used.has(ref)) {
      ref = base + "-" + n;
      n += 1;
    }
    used.add(ref);
    return ref;
  }

  function collectElements(maxCount, onScreenOnly) {
    var sel =
      'a[href], button, input:not([type="hidden"]), select, textarea, summary, label[for], ' +
      '[role="button"], [role="link"], [role="checkbox"], [role="radio"], [role="tab"], ' +
      '[role="menuitem"], [role="switch"], [role="option"], [role="combobox"], [role="searchbox"], ' +
      '[role="textbox"], [contenteditable=""], [contenteditable="true"], [onclick], ' +
      '[tabindex]:not([tabindex="-1"])';
    var nodes = doc.querySelectorAll(sel);
    var used = new Set();
    var out = [];
    holder.refs = new Map();
    for (var i = 0; i < nodes.length && out.length < maxCount; i++) {
      var el = nodes[i];
      if (!isVisible(el)) continue;
      if (onScreenOnly) {
        var r = el.getBoundingClientRect();
        if (r.bottom < 0 || r.right < 0 || r.top > win.innerHeight || r.left > win.innerWidth) {
          continue;
        }
      }
      var role = roleOf(el);
      var label = labelOf(el);
      var val = "";
      if (el.tagName === "INPUT" || el.tagName === "TEXTAREA" || el.tagName === "SELECT") {
        val = el.type === "password" ? (el.value ? "[redacted]" : "") : String(el.value || "").slice(0, 80);
      }
      if (!label && !val) continue;
      var ref = mintRef(el, role, label, used);
      holder.refs.set(ref, el);
      var item = { ref: ref, role: role, label: label };
      if (val) item.value = val;
      if (el.type === "checkbox" || el.type === "radio") item.checked = !!el.checked;
      if (el.disabled) item.disabled = true;
      out.push(item);
    }
    return out;
  }

  function resolveTarget(act) {
    if (act.ref) {
      var el = holder.refs.get(String(act.ref));
      if (!el || !el.isConnected) {
        return { error: "Stale or unknown ref '" + act.ref + "'. Call action='elements' again." };
      }
      return { el: el, name: String(act.ref) };
    }
    if (act.selector) {
      try {
        var found = doc.querySelector(String(act.selector));
        if (!found) return { error: "No element matched selector '" + act.selector + "'." };
        return { el: found, name: String(act.selector) };
      } catch (e) {
        return { error: "Invalid CSS selector: " + String(e) };
      }
    }
    return { error: "Target requires ref or selector." };
  }

  function flash(el, color) {
    try {
      var prev = el.style.outline;
      el.style.outline = "2px solid " + (color || "#6366f1");
      setTimeout(function () {
        try { el.style.outline = prev; } catch (e) {}
      }, 450);
    } catch (e) {}
  }

  function addAnnotation(key, el, label) {
    var existing = holder.annotations.get(key);
    if (existing && existing.box && existing.box.parentNode) {
      existing.box.parentNode.removeChild(existing.box);
    }
    var r = el.getBoundingClientRect();
    var box = doc.createElement("div");
    box.style.position = "fixed";
    box.style.left = Math.max(0, r.left - 2) + "px";
    box.style.top = Math.max(0, r.top - 2) + "px";
    box.style.width = Math.max(0, r.width + 4) + "px";
    box.style.height = Math.max(0, r.height + 4) + "px";
    box.style.border = "2px solid #6366f1";
    box.style.borderRadius = "4px";
    box.style.pointerEvents = "none";
    box.style.zIndex = "2147483646";
    box.style.boxSizing = "border-box";
    if (label) {
      var pill = doc.createElement("div");
      pill.textContent = String(label);
      pill.style.position = "absolute";
      pill.style.top = "-18px";
      pill.style.left = "0";
      pill.style.background = "#6366f1";
      pill.style.color = "#ffffff";
      pill.style.fontSize = "10px";
      pill.style.fontFamily = "system-ui, sans-serif";
      pill.style.padding = "1px 5px";
      pill.style.borderRadius = "3px";
      pill.style.whiteSpace = "nowrap";
      box.appendChild(pill);
    }
    (doc.body || doc.documentElement).appendChild(box);
    holder.annotations.set(key, { el: el, box: box });
  }

  var verb = String((action && action.action) || "").trim().toLowerCase();

  if (verb === "elements") {
    var maxCount = typeof action.max === "number" && action.max > 0 ? Math.min(action.max, 300) : 120;
    var elements = collectElements(maxCount, false);
    return {
      success: true,
      url: here,
      title: String(doc.title || ""),
      elements: elements
    };
  }

  if (verb === "back") {
    win.history.back();
    return { success: true, acted: "back", url: here };
  }

  if (verb === "forward") {
    win.history.forward();
    return { success: true, acted: "forward", url: here };
  }

  if (verb === "scroll") {
    var scroller = null;
    if (action.ref || action.selector) {
      var tr = resolveTarget(action);
      if (tr.error) return { success: false, error: tr.error };
      scroller = tr.el;
    }
    var to = action.to;
    if (scroller) {
      if (to === "top") scroller.scrollTop = 0;
      else if (to === "bottom") scroller.scrollTop = scroller.scrollHeight;
      else scroller.scrollBy(0, typeof action.amount === "number" ? action.amount : Math.round(scroller.clientHeight * 0.8));
      return {
        success: true,
        acted: "scrolled " + scroller.tagName.toLowerCase(),
        scrollY: Math.round(scroller.scrollTop),
        maxScrollY: Math.max(0, Math.round(scroller.scrollHeight - scroller.clientHeight))
      };
    }
    var se = doc.scrollingElement || doc.documentElement;
    if (to === "top") win.scrollTo(0, 0);
    else if (to === "bottom") win.scrollTo(0, se ? se.scrollHeight : 100000);
    else win.scrollBy(0, typeof action.amount === "number" ? action.amount : Math.round((win.innerHeight || 600) * 0.8));
    var maxY = se ? Math.max(0, se.scrollHeight - (win.innerHeight || 0)) : 0;
    return {
      success: true,
      acted: "scrolled page",
      scrollY: Math.round(win.scrollY || 0),
      maxScrollY: Math.round(maxY)
    };
  }

  if (verb === "strobe") {
    if (action.ref || action.selector) {
      var st = resolveTarget(action);
      if (st.error) return { success: false, error: st.error };
      flash(st.el, "#8585ff");
      return { success: true, acted: "strobed " + st.name };
    }
    flash(doc.body || doc.documentElement, "#8585ff");
    return { success: true, acted: "strobed" };
  }

  if (verb === "hold") {
    var held = collectElements(120, true);
    held.forEach(function (item) {
      var el = holder.refs.get(item.ref);
      if (el) addAnnotation(item.ref, el, item.ref);
    });
    return {
      success: true,
      acted: "held the field",
      url: here,
      title: String(doc.title || ""),
      elements: held
    };
  }

  if (verb === "unpin") {
    if (!action.ref && !action.selector) {
      var count = holder.annotations.size;
      holder.annotations.forEach(function (entry) {
        if (entry && entry.box && entry.box.parentNode) {
          entry.box.parentNode.removeChild(entry.box);
        }
      });
      holder.annotations.clear();
      return { success: true, acted: "cleared " + count + " annotation(s)" };
    }
    var ut = resolveTarget(action);
    if (ut.error) return { success: false, error: ut.error };
    var removed = false;
    holder.annotations.forEach(function (entry, key) {
      if (entry && entry.el === ut.el) {
        if (entry.box && entry.box.parentNode) entry.box.parentNode.removeChild(entry.box);
        holder.annotations.delete(key);
        removed = true;
      }
    });
    return { success: true, acted: removed ? "removed annotation on " + ut.name : "no annotation on " + ut.name };
  }

  var target = resolveTarget(action);
  if (target.error) return { success: false, error: target.error };
  var el = target.el;
  try { el.scrollIntoView({ block: "center", inline: "nearest" }); } catch (e) {}

  if (verb === "pin") {
    addAnnotation(target.name, el, action.text || target.name);
    return { success: true, acted: "pinned " + target.name };
  }

  if (verb === "hover") {
    flash(el, "#6366f1");
    ["pointerover", "pointerenter", "mouseover", "mouseenter", "mousemove"].forEach(function (t) {
      el.dispatchEvent(new MouseEvent(t, { bubbles: true, cancelable: true, view: win }));
    });
    return { success: true, acted: "hovered " + target.name };
  }

  if (verb === "click") {
    flash(el, "#6366f1");
    try { el.focus(); } catch (e) {}
    ["pointerdown", "mousedown", "pointerup", "mouseup"].forEach(function (t) {
      el.dispatchEvent(new MouseEvent(t, { bubbles: true, cancelable: true, view: win }));
    });
    el.click();
    return {
      success: true,
      acted: "clicked " + target.name,
      url: String((win.location && win.location.href) || ""),
      title: String(doc.title || "")
    };
  }

  if (verb === "type") {
    var text = String(action.text == null ? "" : action.text);
    flash(el, "#6366f1");
    try { el.focus(); } catch (e) {}
    if (el.isContentEditable) {
      el.textContent = text;
    } else {
      var proto = el.tagName === "TEXTAREA" ? win.HTMLTextAreaElement.prototype : win.HTMLInputElement.prototype;
      var desc = proto && Object.getOwnPropertyDescriptor(proto, "value");
      if (desc && desc.set) desc.set.call(el, text);
      else el.value = text;
    }
    el.dispatchEvent(new Event("input", { bubbles: true }));
    el.dispatchEvent(new Event("change", { bubbles: true }));
    if (action.submit === true) {
      el.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", code: "Enter", bubbles: true, cancelable: true }));
      el.dispatchEvent(new KeyboardEvent("keyup", { key: "Enter", code: "Enter", bubbles: true }));
      if (el.form) {
        if (typeof el.form.requestSubmit === "function") el.form.requestSubmit();
        else el.form.submit();
      }
    }
    return {
      success: true,
      acted: "typed into " + target.name,
      value: el.type === "password" ? "[redacted]" : text
    };
  }

  if (verb === "press") {
    var key = String(action.key || "");
    if (!key) return { success: false, error: "press requires key." };
    var tag = el.tagName.toUpperCase();
    if ((tag === "BODY" || tag === "HTML") && key.length === 1 && action.allow_shortcut !== true) {
      return { success: false, error: "Printable key press on body/html refused unless allow_shortcut=true." };
    }
    try { el.focus(); } catch (e) {}
    var opts = { key: key, code: key, bubbles: true, cancelable: true };
    el.dispatchEvent(new KeyboardEvent("keydown", opts));
    el.dispatchEvent(new KeyboardEvent("keypress", opts));
    el.dispatchEvent(new KeyboardEvent("keyup", opts));
    if (key === "Enter" && el.form && tag !== "TEXTAREA") {
      if (typeof el.form.requestSubmit === "function") el.form.requestSubmit();
      else el.form.submit();
    } else if ((key === "Enter" || key === " ") && (tag === "BUTTON" || tag === "A")) {
      el.click();
    }
    return { success: true, acted: "pressed " + key + " on " + target.name };
  }

  return { success: false, error: "Unsupported preview action: " + verb };
})
