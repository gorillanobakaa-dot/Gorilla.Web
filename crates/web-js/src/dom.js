// The page's DOM and Web APIs, run inside QuickJS before any page script. The only ways out
// are the host functions __parse and __url, and the queues the host reads. An API that is not
// here stays undefined, so a page's feature detection sees the truth.
'use strict';
(function (G) {
  const parseHost = G.__parse, urlHost = G.__url, config = G.__config;
  delete G.__parse; delete G.__url; delete G.__config;

  const unsupported = new Set(), errors = [];
  const miss = (name) => unsupported.add(name);
  const fail = (e) => {
    const text = e && e.message ? `${e.name || 'Error'}: ${e.message}` : String(e);
    if (errors.length < 20 && !errors.includes(text)) errors.push(text);
  };
  const safe = (fn, self, ...args) => { try { return fn.apply(self, args); } catch (e) { fail(e); } };

  // ---- events
  class Event {
    constructor(type, init = {}) {
      this.type = String(type); this.bubbles = !!init.bubbles; this.cancelable = !!init.cancelable;
      this.defaultPrevented = false; this.target = null; this.currentTarget = null;
      this.timeStamp = 0; this._stop = false;
    }
    preventDefault() { if (this.cancelable) this.defaultPrevented = true; }
    stopPropagation() { this._stop = true; }
    stopImmediatePropagation() { this._stop = true; }
    initEvent(type, bubbles, cancelable) { this.type = type; this.bubbles = bubbles; this.cancelable = cancelable; }
  }
  class CustomEvent extends Event {
    constructor(type, init = {}) { super(type, init); this.detail = init.detail ?? null; }
  }
  class EventTarget {
    addEventListener(type, fn, options) {
      if (!fn) return;
      if (!this._on) this._on = {};
      const list = this._on[type] || (this._on[type] = []);
      if (!list.some((l) => l.fn === fn)) list.push({ fn, once: !!(options && options.once) });
    }
    removeEventListener(type, fn) {
      if (this._on && this._on[type]) this._on[type] = this._on[type].filter((l) => l.fn !== fn);
    }
    dispatchEvent(event) {
      if (!event.target) event.target = this;
      for (let node = this; node; node = event.bubbles && !event._stop ? node._eventParent() : null) {
        event.currentTarget = node;
        const handler = node['on' + event.type];
        if (typeof handler === 'function') safe(handler, node, event);
        for (const l of ((node._on && node._on[event.type]) || []).slice()) {
          if (l.once) node.removeEventListener(event.type, l.fn);
          if (typeof l.fn === 'function') safe(l.fn, node, event); else safe(l.fn.handleEvent, l.fn, event);
        }
      }
      return !event.defaultPrevented;
    }
    _eventParent() { return null; }
  }

  // ---- nodes
  const VOID = new Set('area base br col embed hr img input link meta source track wbr'.split(' '));
  const RAW = new Set(['script', 'style']);
  const escText = (s) => s.replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;');
  const escAttr = (s) => s.replace(/&/g, '&amp;').replace(/"/g, '&quot;');
  const scriptQueue = [];

  class Node extends EventTarget {
    constructor(doc) { super(); this.ownerDocument = doc; this.parentNode = null; this.childNodes = []; }
    _eventParent() { return this.parentNode || (this === document ? G : null); }
    get parentElement() { return this.parentNode instanceof Element ? this.parentNode : null; }
    get firstChild() { return this.childNodes[0] || null; }
    get lastChild() { return this.childNodes[this.childNodes.length - 1] || null; }
    _sibling(step) {
      const p = this.parentNode;
      return p ? p.childNodes[p.childNodes.indexOf(this) + step] || null : null;
    }
    get nextSibling() { return this._sibling(1); }
    get previousSibling() { return this._sibling(-1); }
    get nextElementSibling() { let n = this.nextSibling; while (n && n.nodeType !== 1) n = n.nextSibling; return n; }
    get previousElementSibling() { let n = this.previousSibling; while (n && n.nodeType !== 1) n = n.previousSibling; return n; }
    get children() { return this.childNodes.filter((n) => n.nodeType === 1); }
    get childElementCount() { return this.children.length; }
    get firstElementChild() { return this.children[0] || null; }
    get lastElementChild() { const c = this.children; return c[c.length - 1] || null; }
    get isConnected() { let n = this; while (n.parentNode) n = n.parentNode; return n.nodeType === 9; }
    hasChildNodes() { return this.childNodes.length > 0; }
    getRootNode() { let n = this; while (n.parentNode) n = n.parentNode; return n; }
    contains(other) { for (; other; other = other.parentNode) if (other === this) return true; return false; }
    _detach(node) {
      const p = node.parentNode;
      if (p) { p.childNodes.splice(p.childNodes.indexOf(node), 1); node.parentNode = null; }
    }
    insertBefore(node, before) {
      if (node.nodeType === 11) { for (const c of node.childNodes.slice()) this.insertBefore(c, before); return node; }
      if (node.contains && node.contains(this)) throw new Error('HierarchyRequestError');
      this._detach(node);
      const at = before ? this.childNodes.indexOf(before) : -1;
      if (at < 0) this.childNodes.push(node); else this.childNodes.splice(at, 0, node);
      node.parentNode = this;
      if (this.isConnected) connected(node);
      return node;
    }
    appendChild(node) { return this.insertBefore(node, null); }
    removeChild(node) { if (node.parentNode !== this) throw new Error('NotFoundError'); this._detach(node); return node; }
    replaceChild(node, old) { this.insertBefore(node, old); this._detach(old); return old; }
    remove() { this._detach(this); }
    _nodes(list) { return list.map((x) => (x instanceof Node ? x : this.ownerDocument.createTextNode(String(x)))); }
    append(...list) { for (const n of this._nodes(list)) this.appendChild(n); }
    prepend(...list) { const first = this.firstChild; for (const n of this._nodes(list)) this.insertBefore(n, first); }
    replaceChildren(...list) { for (const c of this.childNodes.slice()) this._detach(c); this.append(...list); }
    before(...list) { if (this.parentNode) for (const n of this._nodes(list)) this.parentNode.insertBefore(n, this); }
    after(...list) {
      const p = this.parentNode, next = this.nextSibling;
      if (p) for (const n of this._nodes(list)) p.insertBefore(n, next);
    }
    replaceWith(...list) { this.before(...list); this.remove(); }
    get textContent() {
      return this.childNodes.map((c) => (c.nodeType === 8 ? '' : c.textContent)).join('');
    }
    set textContent(value) {
      for (const c of this.childNodes.slice()) this._detach(c);
      const text = value == null ? '' : String(value);
      if (text) this.appendChild(this.ownerDocument.createTextNode(text));
    }
    get innerHTML() { return this.childNodes.map(serialize).join(''); }
    querySelectorAll(selector) {
      const groups = parseSelector(selector), out = [];
      walk(this, (el) => { if (groups.some((g) => matchGroup(el, g, g.length - 1))) out.push(el); });
      return out;
    }
    querySelector(selector) { return this.querySelectorAll(selector)[0] || null; }
    getElementsByTagName(name) {
      const wanted = name.toLowerCase(), out = [];
      walk(this, (el) => { if (wanted === '*' || el.localName === wanted) out.push(el); });
      return out;
    }
    getElementsByClassName(names) {
      const wanted = String(names).split(/\s+/).filter(Boolean), out = [];
      walk(this, (el) => { if (wanted.every((c) => el.classList.contains(c))) out.push(el); });
      return out;
    }
    cloneNode(deep) {
      let copy;
      if (this.nodeType === 1) { copy = this.ownerDocument.createElement(this.localName); copy._attrs = new Map(this._attrs); }
      else if (this.nodeType === 3) copy = this.ownerDocument.createTextNode(this.data);
      else if (this.nodeType === 8) copy = this.ownerDocument.createComment(this.data);
      else copy = this.ownerDocument.createDocumentFragment();
      if (deep) for (const c of this.childNodes) copy.appendChild(c.cloneNode(true));
      return copy;
    }
    normalize() {}
  }

  class CharacterData extends Node {
    constructor(doc, data) { super(doc); this.data = data; }
    get nodeValue() { return this.data; }
    set nodeValue(v) { this.data = String(v); }
    get textContent() { return this.data; }
    set textContent(v) { this.data = String(v); }
    get length() { return this.data.length; }
  }
  class Text extends CharacterData {}
  Object.defineProperty(Text.prototype, 'nodeType', { value: 3 });
  Object.defineProperty(Text.prototype, 'nodeName', { value: '#text' });
  class Comment extends CharacterData {}
  Object.defineProperty(Comment.prototype, 'nodeType', { value: 8 });
  Object.defineProperty(Comment.prototype, 'nodeName', { value: '#comment' });
  class DocumentFragment extends Node {}
  Object.defineProperty(DocumentFragment.prototype, 'nodeType', { value: 11 });
  Object.defineProperty(DocumentFragment.prototype, 'nodeName', { value: '#document-fragment' });

  const kebab = (s) => s.replace(/[A-Z]/g, (c) => '-' + c.toLowerCase());
  function styleOf(el) {
    const read = () => {
      const map = new Map();
      for (const part of (el.getAttribute('style') || '').split(';')) {
        const i = part.indexOf(':');
        if (i > 0) map.set(part.slice(0, i).trim(), part.slice(i + 1).trim());
      }
      return map;
    };
    const write = (name, value) => {
      const map = read();
      if (value === '' || value == null) map.delete(name); else map.set(name, String(value));
      el.setAttribute('style', [...map].map(([k, v]) => `${k}: ${v}`).join('; '));
    };
    const api = {
      setProperty: (n, v) => write(n, v),
      getPropertyValue: (n) => read().get(n) || '',
      removeProperty: (n) => write(n, ''),
    };
    return new Proxy(api, {
      get: (t, k) => (k in t ? t[k] : k === 'cssText' ? el.getAttribute('style') || '' : typeof k === 'string' ? read().get(kebab(k)) || '' : undefined),
      set: (t, k, v) => { if (k === 'cssText') el.setAttribute('style', v); else write(kebab(String(k)), v); return true; },
    });
  }

  class Element extends Node {
    constructor(doc, name) { super(doc); this.localName = name; this._attrs = new Map(); }
    get tagName() { return this.localName.toUpperCase(); }
    get nodeName() { return this.tagName; }
    get namespaceURI() { return 'http://www.w3.org/1999/xhtml'; }
    getAttribute(n) { const v = this._attrs.get(String(n).toLowerCase()); return v === undefined ? null : v; }
    setAttribute(n, v) {
      this._attrs.set(String(n).toLowerCase(), String(v));
      if (this.localName === 'script' && n === 'src' && this.isConnected) connected(this);
    }
    setAttributeNS(ns, n, v) { this.setAttribute(n, v); }
    hasAttribute(n) { return this._attrs.has(String(n).toLowerCase()); }
    removeAttribute(n) { this._attrs.delete(String(n).toLowerCase()); }
    toggleAttribute(n, force) {
      const on = force === undefined ? !this.hasAttribute(n) : !!force;
      if (on) this.setAttribute(n, ''); else this.removeAttribute(n);
      return on;
    }
    get attributes() { return [...this._attrs].map(([name, value]) => ({ name, value, nodeName: name, nodeValue: value, specified: true })); }
    getAttributeNames() { return [...this._attrs.keys()]; }
    get className() { return this.getAttribute('class') || ''; }
    set className(v) { this.setAttribute('class', v); }
    get classList() {
      const el = this;
      const list = () => el.className.split(/\s+/).filter(Boolean);
      const save = (l) => el.setAttribute('class', l.join(' '));
      return {
        contains: (c) => list().includes(c),
        add: (...c) => save([...new Set([...list(), ...c])]),
        remove: (...c) => save(list().filter((x) => !c.includes(x))),
        toggle(c, force) {
          const on = force === undefined ? !list().includes(c) : !!force;
          if (on) this.add(c); else this.remove(c);
          return on;
        },
        replace(a, b) { if (!list().includes(a)) return false; save(list().map((x) => (x === a ? b : x))); return true; },
        forEach: (fn) => list().forEach(fn),
        get length() { return list().length; },
        item: (i) => list()[i] || null,
        [Symbol.iterator]: () => list()[Symbol.iterator](),
      };
    }
    get style() { return styleOf(this); }
    set style(v) { this.setAttribute('style', v); }
    get dataset() {
      const el = this;
      return new Proxy({}, {
        get: (t, k) => (typeof k === 'string' ? el.getAttribute('data-' + kebab(k)) ?? undefined : undefined),
        set: (t, k, v) => { el.setAttribute('data-' + kebab(String(k)), v); return true; },
        has: (t, k) => el.hasAttribute('data-' + kebab(String(k))),
        ownKeys: () => el.getAttributeNames().filter((n) => n.startsWith('data-')).map((n) => n.slice(5).replace(/-([a-z])/g, (m, c) => c.toUpperCase())),
        getOwnPropertyDescriptor: () => ({ enumerable: true, configurable: true }),
      });
    }
    set innerHTML(html) {
      const target = this.localName === 'template' ? this.content : this;
      for (const c of target.childNodes.slice()) target._detach(c);
      for (const n of fragment(this.ownerDocument, String(html), this.localName)) target.appendChild(n);
    }
    get innerHTML() { return (this.localName === 'template' ? this.content : this).childNodes.map(serialize).join(''); }
    get outerHTML() { return serialize(this); }
    set outerHTML(html) { this.replaceWith(...fragment(this.ownerDocument, String(html), this.parentNode ? this.parentNode.localName : 'div')); }
    insertAdjacentHTML(where, html) { this._adjacent(where, fragment(this.ownerDocument, String(html), 'div')); }
    insertAdjacentElement(where, el) { this._adjacent(where, [el]); return el; }
    insertAdjacentText(where, text) { this._adjacent(where, [this.ownerDocument.createTextNode(text)]); }
    _adjacent(where, nodes) {
      const w = where.toLowerCase();
      if (w === 'beforebegin') this.before(...nodes);
      else if (w === 'afterbegin') this.prepend(...nodes);
      else if (w === 'beforeend') this.append(...nodes);
      else this.after(...nodes);
    }
    get content() {
      if (this.localName !== 'template') return this.getAttribute('content') || '';
      return this._content || (this._content = new DocumentFragment(this.ownerDocument));
    }
    set content(v) { this.setAttribute('content', v); }
    get innerText() { return this.textContent; }
    set innerText(v) { this.textContent = v; }
    matches(selector) { return parseSelector(selector).some((g) => matchGroup(this, g, g.length - 1)); }
    closest(selector) { for (let n = this; n && n.nodeType === 1; n = n.parentNode) if (n.matches(selector)) return n; return null; }
    click() { this.dispatchEvent(new Event('click', { bubbles: true, cancelable: true })); }
    focus() {}
    getContext() { miss('canvas'); return null; }
    blur() {}
    scrollIntoView() {}
    getBoundingClientRect() {
      miss('layout measurement');
      return { x: 0, y: 0, top: 0, left: 0, right: 0, bottom: 0, width: 0, height: 0 };
    }
  }
  Object.defineProperty(Element.prototype, 'nodeType', { value: 1 });

  const text = (name, attr = name) => Object.defineProperty(Element.prototype, name, {
    configurable: true,
    get() { return this.getAttribute(attr) || ''; },
    set(v) { this.setAttribute(attr, v); },
  });
  for (const n of ['id', 'type', 'name', 'title', 'alt', 'rel', 'lang', 'dir', 'role', 'placeholder', 'target', 'media', 'charset', 'nonce']) text(n);
  text('htmlFor', 'for');
  text('crossOrigin', 'crossorigin');
  for (const n of ['hidden', 'disabled', 'checked', 'selected', 'defer', 'async']) {
    Object.defineProperty(Element.prototype, n, {
      get() { return this.hasAttribute(n); },
      set(v) { if (v) this.setAttribute(n, ''); else this.removeAttribute(n); },
    });
  }
  for (const n of ['href', 'src', 'action']) {
    Object.defineProperty(Element.prototype, n, {
      get() {
        const raw = this.getAttribute(n);
        if (raw === null) return '';
        const u = urlHost(location.href, raw);
        return u ? JSON.parse(u).href : raw;
      },
      set(v) { this.setAttribute(n, v); },
    });
  }
  for (const part of ['protocol', 'host', 'hostname', 'port', 'pathname', 'search', 'hash', 'origin']) {
    Object.defineProperty(Element.prototype, part, {
      get() { const u = urlHost(location.href, this.getAttribute('href') || ''); return u ? JSON.parse(u)[part] : ''; },
    });
  }
  Object.defineProperty(Element.prototype, 'value', {
    get() { return this._value ?? this.getAttribute('value') ?? ''; },
    set(v) { this._value = String(v); },
  });

  class Document extends Node {
    constructor() { super(null); this.ownerDocument = this; this.readyState = 'loading'; this.currentScript = null; this._cookie = new Map(); }
    createElement(name) {
      const el = new Element(this, String(name).toLowerCase());
      return el;
    }
    createElementNS(ns, name) { return this.createElement(name); }
    createTextNode(data) { return new Text(this, String(data)); }
    createComment(data) { return new Comment(this, String(data)); }
    createDocumentFragment() { return new DocumentFragment(this); }
    createEvent() { return new CustomEvent(''); }
    importNode(node, deep) { return node.cloneNode(deep); }
    getElementById(id) { let found = null; walk(this, (el) => { if (!found && el.getAttribute('id') === String(id)) found = el; }); return found; }
    getElementsByName(n) { return this.querySelectorAll(`[name="${n}"]`); }
    get documentElement() { return this.children[0] || null; }
    get head() { return this.documentElement ? this.documentElement.children.find((e) => e.localName === 'head') || null : null; }
    get body() { return this.documentElement ? this.documentElement.children.find((e) => e.localName === 'body') || null : null; }
    get title() { const t = this.getElementsByTagName('title')[0]; return t ? t.textContent : ''; }
    set title(v) {
      let t = this.getElementsByTagName('title')[0];
      if (!t) { t = this.createElement('title'); (this.head || this.documentElement).appendChild(t); }
      t.textContent = v;
    }
    get scripts() { return this.getElementsByTagName('script'); }
    get links() { return this.querySelectorAll('a[href]'); }
    get forms() { return this.getElementsByTagName('form'); }
    get images() { return this.getElementsByTagName('img'); }
    get activeElement() { return this.body; }
    get defaultView() { return G; }
    get location() { return location; }
    set location(v) { location.assign(v); }
    get URL() { return location.href; }
    get documentURI() { return location.href; }
    get baseURI() { return location.href; }
    get referrer() { return ''; }
    get domain() { return location.hostname; }
    get visibilityState() { return 'visible'; }
    get hidden() { return false; }
    get characterSet() { return 'UTF-8'; }
    get compatMode() { return 'CSS1Compat'; }
    // Cookies live only in this page's memory and are never sent.
    get cookie() { return [...this._cookie].map(([k, v]) => `${k}=${v}`).join('; '); }
    set cookie(line) {
      miss('cookies are not sent');
      const pair = String(line).split(';')[0], i = pair.indexOf('=');
      if (i > 0) this._cookie.set(pair.slice(0, i).trim(), pair.slice(i + 1));
    }
    write(...parts) { miss('document.write after parsing'); if (this.body) for (const n of fragment(this, parts.join(''), 'body')) this.body.appendChild(n); }
    get implementation() {
      return {
        createHTMLDocument: (title) => {
          const d = new Document();
          build(d, d, [['html', {}, [['head', {}, []], ['body', {}, []]]]]);
          if (title) d.title = title;
          return d;
        },
      };
    }
  }
  Object.defineProperty(Document.prototype, 'nodeType', { value: 9 });
  Object.defineProperty(Document.prototype, 'nodeName', { value: '#document' });

  function walk(node, visit) {
    for (const c of node.childNodes) if (c.nodeType === 1) { visit(c); walk(c, visit); }
  }
  function serialize(node) {
    if (node.nodeType === 3) {
      const parent = node.parentNode;
      return parent && RAW.has(parent.localName) ? node.data : escText(node.data);
    }
    if (node.nodeType === 8) return `<!--${node.data.replace(/-->/g, '')}-->`;
    if (node.nodeType !== 1) return node.childNodes.map(serialize).join('');
    let out = '<' + node.localName;
    for (const [k, v] of node._attrs) if (/^[^\s"'<>\/=]+$/.test(k)) out += ` ${k}="${escAttr(v)}"`;
    out += '>';
    if (VOID.has(node.localName)) return out;
    const inner = node.localName === 'template' ? node.content : node;
    return out + inner.childNodes.map(serialize).join('') + `</${node.localName}>`;
  }
  // Tree format from the host: a string is text, {c} a comment, [tag, attributes, children] an element.
  function build(doc, parent, list) {
    for (const item of list) {
      let node;
      if (typeof item === 'string') node = new Text(doc, item);
      else if (!Array.isArray(item)) node = new Comment(doc, item.c);
      else {
        node = new Element(doc, item[0]);
        for (const k in item[1]) node._attrs.set(k, item[1][k]);
        build(doc, item[0] === 'template' ? node.content : node, item[2]);
      }
      node.parentNode = parent;
      parent.childNodes.push(node);
    }
  }
  function fragment(doc, html, context) {
    const holder = new DocumentFragment(doc);
    build(doc, holder, JSON.parse(parseHost(html, context || 'div')));
    const nodes = holder.childNodes.slice();
    for (const n of nodes) n.parentNode = null;
    return nodes;
  }
  // A script element added by a script is loaded by the host, once.
  function connected(node) {
    if (node.nodeType !== 1) return;
    const check = (el) => {
      // Styles and preloads are not downloaded; bundlers wait for their load event.
      if (el.localName === 'link' && !el._ran && /stylesheet|preload/.test(el.getAttribute('rel') || '')) {
        el._ran = true;
        addTimer(() => el.dispatchEvent(new Event('load')), 0, [], false);
      }
      if (el.localName !== 'script' || el._ran) return;
      const type = (el.getAttribute('type') || '').toLowerCase();
      if (type && type !== 'module' && !type.includes('javascript')) return;
      if (!el.hasAttribute('src') && !el.textContent) return;
      el._ran = true;
      scriptQueue.push(el);
    };
    check(node);
    walk(node, check);
  }

  // ---- selectors: tags, #id, .class, [attr op value], :not, :first/last-child, > + ~
  const selectorCache = new Map();
  function parseSelector(source) {
    source = String(source);
    if (selectorCache.has(source)) return selectorCache.get(source);
    const groups = [];
    let parts = [], current = null, rest = source.trim(), combinator = null;
    const start = () => { if (!current) { current = { tests: [], combinator }; combinator = null; } };
    const end = () => { if (current) { parts.push(current); current = null; } };
    while (rest) {
      let m;
      if ((m = /^\s*,\s*/.exec(rest))) { end(); groups.push(parts); parts = []; combinator = null; }
      else if ((m = /^\s*([>+~])\s*/.exec(rest))) { end(); combinator = m[1]; }
      else if ((m = /^\s+/.exec(rest))) { end(); combinator = combinator || ' '; }
      else if ((m = /^\*/.exec(rest))) start();
      else if ((m = /^#((?:\\.|[\w-])+)/.exec(rest))) { start(); const id = m[1].replace(/\\/g, ''); current.tests.push((e) => e.getAttribute('id') === id); }
      else if ((m = /^\.((?:\\.|[\w-])+)/.exec(rest))) { start(); const c = m[1].replace(/\\/g, ''); current.tests.push((e) => e.classList.contains(c)); }
      else if ((m = /^\[\s*([\w:-]+)\s*(?:([~|^$*]?=)\s*(?:"([^"]*)"|'([^']*)'|([^\]\s]+))\s*(?:[is]\s*)?)?\]/.exec(rest))) {
        start();
        const [, name, op, a, b, c] = m, want = a ?? b ?? c;
        current.tests.push((e) => {
          const v = e.getAttribute(name);
          if (v === null) return false;
          if (!op) return true;
          if (op === '=') return v === want;
          if (op === '^=') return v.startsWith(want);
          if (op === '$=') return v.endsWith(want);
          if (op === '*=') return v.includes(want);
          if (op === '~=') return v.split(/\s+/).includes(want);
          return v === want || v.startsWith(want + '-');
        });
      } else if ((m = /^:not\(([^()]*)\)/.exec(rest))) { start(); const inner = parseSelector(m[1]); current.tests.push((e) => !inner.some((g) => matchGroup(e, g, g.length - 1))); }
      else if ((m = /^:first-child/.exec(rest))) { start(); current.tests.push((e) => !e.previousElementSibling); }
      else if ((m = /^:last-child/.exec(rest))) { start(); current.tests.push((e) => !e.nextElementSibling); }
      // States that only an interactive user can cause: nothing matches them.
      else if ((m = /^::?(?:hover|focus|focus-visible|focus-within|active|popover-open|checked|target|visited)(?![\w-])/.exec(rest))) { start(); current.tests.push(() => false); }
      else if ((m = /^[a-zA-Z][\w-]*/.exec(rest))) { start(); const tag = m[0].toLowerCase(); current.tests.push((e) => e.localName === tag); }
      else { miss('selector ' + source); throw new SyntaxError('unsupported selector: ' + source); }
      rest = rest.slice(m[0].length);
    }
    end();
    groups.push(parts);
    selectorCache.set(source, groups);
    return groups;
  }
  function matchGroup(el, parts, i) {
    if (i < 0 || !parts[i].tests.every((t) => t(el))) return false;
    if (i === 0) return true;
    const how = parts[i].combinator;
    if (how === '>') return !!el.parentElement && matchGroup(el.parentElement, parts, i - 1);
    if (how === '+') return !!el.previousElementSibling && matchGroup(el.previousElementSibling, parts, i - 1);
    const next = how === '~' ? (e) => e.previousElementSibling : (e) => e.parentElement;
    for (let n = next(el); n; n = next(n)) if (matchGroup(n, parts, i - 1)) return true;
    return false;
  }

  // ---- URL
  class URLSearchParams {
    constructor(init = '') {
      this._list = [];
      if (typeof init === 'string') {
        const decode = (s) => { try { return decodeURIComponent(s.replace(/\+/g, ' ')); } catch { return s; } };
        for (const part of init.replace(/^\?/, '').split('&')) {
          if (!part) continue;
          const i = part.indexOf('=');
          this._list.push(i < 0 ? [decode(part), ''] : [decode(part.slice(0, i)), decode(part.slice(i + 1))]);
        }
      } else if (Array.isArray(init)) this._list = init.map(([k, v]) => [String(k), String(v)]);
      else for (const k of Object.keys(init)) this._list.push([k, String(init[k])]);
    }
    get(k) { const p = this._list.find((e) => e[0] === k); return p ? p[1] : null; }
    getAll(k) { return this._list.filter((e) => e[0] === k).map((e) => e[1]); }
    has(k) { return this._list.some((e) => e[0] === k); }
    append(k, v) { this._list.push([String(k), String(v)]); this._changed(); }
    set(k, v) { this._list = this._list.filter((e) => e[0] !== k); this.append(k, v); }
    delete(k) { this._list = this._list.filter((e) => e[0] !== k); this._changed(); }
    forEach(fn) { this._list.forEach(([k, v]) => fn(v, k, this)); }
    entries() { return this._list.map((e) => e.slice())[Symbol.iterator](); }
    keys() { return this._list.map((e) => e[0])[Symbol.iterator](); }
    values() { return this._list.map((e) => e[1])[Symbol.iterator](); }
    [Symbol.iterator]() { return this.entries(); }
    toString() { return this._list.map(([k, v]) => `${encodeURIComponent(k)}=${encodeURIComponent(v)}`).join('&'); }
    _changed() { if (this._url) this._url._search(this.toString()); }
  }
  class URL {
    constructor(address, base) {
      const parsed = urlHost(base === undefined ? '' : String(base), String(address));
      if (!parsed) throw new TypeError('Invalid URL: ' + address);
      Object.assign(this, JSON.parse(parsed));
      this.searchParams = new URLSearchParams(this.search);
      this.searchParams._url = this;
    }
    _search(query) {
      this.search = query ? '?' + query : '';
      this.href = this.href.split('#')[0].split('?')[0] + this.search + this.hash;
    }
    toString() { return this.href; }
    toJSON() { return this.href; }
  }

  // ---- location and history. A navigation is only recorded; the host decides.
  let current = new URL(config.url), navigate = null;
  const go = (v) => { const u = new URL(v, current.href); if (u.href.split('#')[0] !== current.href.split('#')[0]) navigate = u.href; else current = u; };
  const location = {
    assign: go,
    replace: go,
    reload() { miss('location.reload'); },
    toString() { return current.href; },
  };
  for (const part of ['href', 'protocol', 'host', 'hostname', 'port', 'pathname', 'search', 'hash', 'origin']) {
    Object.defineProperty(location, part, {
      enumerable: true,
      get: () => current[part],
      set: part === 'href' ? go : part === 'hash' ? (v) => { current = new URL('#' + String(v).replace(/^#/, ''), current.href); } : () => miss('setting location.' + part),
    });
  }
  const history = {
    state: null,
    length: 1,
    pushState(state, title, url) { this.state = state; if (url != null) current = new URL(url, current.href); },
    replaceState(state, title, url) { this.pushState(state, title, url); },
    back() {},
    forward() {},
    go() {},
  };

  // ---- timers on a virtual clock: waiting is skipped, order is kept
  let clock = 0, nextTimer = 1;
  const timers = new Map();
  const addTimer = (fn, delay, args, repeat) => {
    const id = nextTimer++;
    if (typeof fn === 'function') timers.set(id, { at: clock + Math.max(0, +delay || 0), fn, args, every: repeat ? Math.max(10, +delay || 0) : 0, runs: 0 });
    return id;
  };

  // ---- fetch and XMLHttpRequest: queued for the host, which applies the network policy
  let nextRequest = 1;
  const queued = [], waiting = new Map();
  class Headers {
    constructor(init) {
      this._m = new Map();
      if (init) for (const [k, v] of init instanceof Headers ? init._m : Array.isArray(init) ? init : Object.entries(init)) this.set(k, v);
    }
    get(k) { return this._m.get(String(k).toLowerCase()) ?? null; }
    set(k, v) { this._m.set(String(k).toLowerCase(), String(v)); }
    append(k, v) { const old = this.get(k); this.set(k, old === null ? v : old + ', ' + v); }
    has(k) { return this._m.has(String(k).toLowerCase()); }
    delete(k) { this._m.delete(String(k).toLowerCase()); }
    forEach(fn) { this._m.forEach((v, k) => fn(v, k, this)); }
    entries() { return this._m.entries(); }
    [Symbol.iterator]() { return this._m.entries(); }
  }
  class Response {
    constructor(body = '', init = {}) {
      this._body = body == null ? '' : String(body);
      this.status = init.status ?? 200;
      this.statusText = init.statusText ?? '';
      this.ok = this.status >= 200 && this.status < 300;
      this.headers = new Headers(init.headers);
      this.url = init.url ?? '';
      this.redirected = false;
      this.type = 'basic';
      this.bodyUsed = false;
    }
    text() { this.bodyUsed = true; return Promise.resolve(this._body); }
    json() { return this.text().then(JSON.parse); }
    clone() { return new Response(this._body, this); }
  }
  class Request {
    constructor(input, init = {}) {
      this.url = new URL(input instanceof Request ? input.url : String(input), current.href).href;
      this.method = String(init.method || (input instanceof Request ? input.method : 'GET')).toUpperCase();
      this.headers = new Headers(init.headers);
      this.signal = init.signal || null;
    }
  }
  const send = (url, method, done) => {
    if (method !== 'GET' && method !== 'HEAD') { miss(method + ' requests'); done(null, 'only GET requests are made'); return; }
    const id = nextRequest++;
    waiting.set(id, done);
    queued.push({ id, url });
  };
  const fetch = (input, init) => new Promise((resolve, reject) => {
    const request = new Request(input, init);
    send(request.url, request.method, (reply, error) => {
      if (error) reject(new TypeError('fetch failed: ' + error));
      else resolve(new Response(reply.body, reply));
    });
  });
  class XMLHttpRequest extends EventTarget {
    constructor() { super(); this.readyState = 0; this.status = 0; this.responseText = ''; this.response = ''; this.responseType = ''; this.timeout = 0; this.withCredentials = false; this._headers = new Headers(); }
    open(method, url, async) {
      if (async === false) miss('synchronous XMLHttpRequest');
      this._method = String(method).toUpperCase();
      this._url = new URL(url, current.href).href;
      this.readyState = 1;
    }
    setRequestHeader() {}
    overrideMimeType() {}
    getResponseHeader(k) { return this._headers.get(k); }
    getAllResponseHeaders() { return [...this._headers].map(([k, v]) => `${k}: ${v}\r\n`).join(''); }
    abort() { this._aborted = true; }
    send() {
      send(this._url, this._method, (reply, error) => {
        if (this._aborted) return;
        this.readyState = 4;
        if (!error) {
          this.status = reply.status;
          this.statusText = '';
          this.responseURL = reply.url;
          this._headers = new Headers(reply.headers);
          this.responseText = reply.body;
          this.response = reply.body;
          if (this.responseType === 'json') { try { this.response = JSON.parse(reply.body); } catch { this.response = null; } }
        }
        this.dispatchEvent(new Event('readystatechange'));
        this.dispatchEvent(new Event(error ? 'error' : 'load'));
        this.dispatchEvent(new Event('loadend'));
      });
    }
  }
  Object.assign(XMLHttpRequest, { UNSENT: 0, OPENED: 1, HEADERS_RECEIVED: 2, LOADING: 3, DONE: 4 });

  class AbortController {
    constructor() { const signal = new EventTarget(); signal.aborted = false; signal.throwIfAborted = () => {}; this.signal = signal; }
    abort() { this.signal.aborted = true; this.signal.dispatchEvent(new Event('abort')); }
  }
  class Storage {
    constructor() { Object.defineProperty(this, '_m', { value: new Map() }); }
    getItem(k) { return this._m.has(String(k)) ? this._m.get(String(k)) : null; }
    setItem(k, v) { this._m.set(String(k), String(v)); }
    removeItem(k) { this._m.delete(String(k)); }
    clear() { this._m.clear(); }
    key(i) { return [...this._m.keys()][i] ?? null; }
    get length() { return this._m.size; }
  }
  class SilentObserver {
    constructor() { miss(this.constructor.name); }
    observe() {}
    unobserve() {}
    disconnect() {}
    takeRecords() { return []; }
  }
  class MutationObserver extends SilentObserver {}
  class IntersectionObserver extends SilentObserver {}
  class ResizeObserver extends SilentObserver {}

  const ALPHABET = 'ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/';
  const btoa = (s) => {
    s = String(s);
    let out = '';
    for (let i = 0; i < s.length; i += 3) {
      const n = (s.charCodeAt(i) << 16) | ((s.charCodeAt(i + 1) || 0) << 8) | (s.charCodeAt(i + 2) || 0);
      const take = Math.min(4, s.length - i + 1);
      for (let j = 0; j < 4; j++) out += j < take ? ALPHABET[(n >> (18 - 6 * j)) & 63] : '=';
    }
    return out;
  };
  const atob = (s) => {
    let bits = 0, count = 0, out = '';
    for (const c of String(s).replace(/[\s=]/g, '')) {
      const v = ALPHABET.indexOf(c);
      if (v < 0) throw new Error('InvalidCharacterError');
      bits = ((bits << 6) | v) & 0xffffff;
      count += 6;
      if (count >= 8) { count -= 8; out += String.fromCharCode((bits >> count) & 255); }
    }
    return out;
  };
  class TextEncoder {
    encode(s = '') { const e = unescape(encodeURIComponent(String(s))); return Uint8Array.from(e, (c) => c.charCodeAt(0)); }
  }
  class TextDecoder {
    decode(bytes = new Uint8Array()) {
      let s = '';
      for (const b of new Uint8Array(bytes.buffer || bytes)) s += String.fromCharCode(b);
      try { return decodeURIComponent(escape(s)); } catch { return s; }
    }
  }

  // QuickJS has no Intl. A plain English stand-in, reported as simplified.
  const format = (make) => class {
    constructor(locale, options) { miss('Intl (simplified)'); this._o = options || {}; }
    resolvedOptions() { return { locale: 'en-US', timeZone: 'UTC', ...this._o }; }
    format(...a) { return make(this._o, ...a); }
    formatToParts(...a) { return [{ type: 'literal', value: this.format(...a) }]; }
    static supportedLocalesOf() { return ['en-US']; }
  };
  const Intl = {
    NumberFormat: format((o, n) => String(n)),
    DateTimeFormat: format((o, d) => new Date(d ?? Date.now()).toISOString().slice(0, 10)),
    RelativeTimeFormat: format((o, n, unit) => (n < 0 ? `${-n} ${unit} ago` : `in ${n} ${unit}`)),
    ListFormat: format((o, list) => [...list].join(', ')),
    PluralRules: class { select(n) { return n === 1 ? 'one' : 'other'; } resolvedOptions() { return { locale: 'en-US' }; } },
    Collator: class { compare(a, b) { return String(a).localeCompare(String(b)); } resolvedOptions() { return { locale: 'en-US' }; } },
  };

  // Definitions are kept; elements are not upgraded, so their own content is not rendered.
  const defined = new Map();
  const customElements = {
    define(name, type) { miss('custom elements are not upgraded'); defined.set(name, type); },
    get: (name) => defined.get(name),
    whenDefined: (name) => Promise.resolve(defined.get(name)),
    upgrade() {},
  };

  // Text-only blobs and form data: enough for libraries that build on these classes.
  class Blob {
    constructor(parts = [], options = {}) { this._text = parts.map(String).join(''); this.type = options.type || ''; this.size = this._text.length; }
    text() { return Promise.resolve(this._text); }
    slice(from, to) { return new Blob([this._text.slice(from, to)], { type: this.type }); }
  }
  class File extends Blob {
    constructor(parts, name, options = {}) { super(parts, options); this.name = name; this.lastModified = 0; }
  }
  class FormData extends URLSearchParams {}

  const document = new Document();
  const log = () => {};
  const globals = {
    window: G, self: G, top: G, parent: G, frames: G, document, location, history,
    navigator: {
      userAgent: config.userAgent, platform: config.platform, language: 'en-US', languages: ['en-US', 'en'],
      onLine: true, cookieEnabled: false, appName: 'Netscape', vendor: '',
      sendBeacon() { miss('sendBeacon (not sent)'); return false; },
    },
    console: { log, info: log, warn: log, debug: log, trace: log, group: log, groupEnd: log, table: log, time: log, timeEnd: log, error: (...a) => { if (a[0] instanceof Error) fail(a[0]); } },
    localStorage: new Storage(), sessionStorage: new Storage(),
    setTimeout: (fn, d, ...a) => addTimer(fn, d, a, false),
    setInterval: (fn, d, ...a) => addTimer(fn, d, a, true),
    clearTimeout: (id) => timers.delete(id),
    clearInterval: (id) => timers.delete(id),
    setImmediate: (fn, ...a) => addTimer(fn, 0, a, false),
    requestAnimationFrame: (fn) => addTimer(() => fn(clock), 16, [], false),
    cancelAnimationFrame: (id) => timers.delete(id),
    requestIdleCallback: (fn) => addTimer(() => fn({ didTimeout: false, timeRemaining: () => 5 }), 1, [], false),
    cancelIdleCallback: (id) => timers.delete(id),
    queueMicrotask: (fn) => { Promise.resolve().then(fn).catch(fail); },
    performance: { now: () => clock, timeOrigin: 0, mark() {}, measure() {}, getEntriesByType: () => [], getEntriesByName: () => [] },
    matchMedia: (query) => ({ media: query, matches: false, addListener() {}, removeListener() {}, addEventListener() {}, removeEventListener() {} }),
    getComputedStyle: (el) => { miss('computed styles'); return el.style; },
    innerWidth: 1280, innerHeight: 720, outerWidth: 1280, outerHeight: 720, devicePixelRatio: 1,
    scrollX: 0, scrollY: 0, pageXOffset: 0, pageYOffset: 0,
    screen: { width: 1280, height: 720 },
    getSelection: () => ({ rangeCount: 0, isCollapsed: true, removeAllRanges() {}, addRange() {}, toString: () => '' }),
    scrollTo() {}, scrollBy() {}, scroll() {}, alert() {}, confirm: () => false, prompt: () => null, open: () => { miss('window.open'); return null; },
    fetch, XMLHttpRequest, Headers, Request, Response, AbortController, URL, URLSearchParams,
    Event, CustomEvent, EventTarget, Node, Element, Text, Comment, Document, DocumentFragment, Storage,
    MutationObserver, IntersectionObserver, ResizeObserver, atob, btoa, TextEncoder, TextDecoder,
    HTMLDocument: Document, Intl, customElements, Blob, File, FormData,
  };
  globals.HTMLElement = Element;
  globals.SVGElement = class SVGElement extends Element { static [Symbol.hasInstance]() { return false; } };
  // Names that code only tests against; nothing here is ever one of them.
  for (const name of ['SVGAElement', 'SVGSVGElement', 'SVGGraphicsElement', 'MathMLElement', 'ShadowRoot', 'Window', 'HTMLCollection', 'NodeList', 'Range']) {
    globals[name] = class { static [Symbol.hasInstance]() { return false; } };
  }
  for (const name of ['UIEvent', 'MouseEvent', 'PointerEvent', 'KeyboardEvent', 'FocusEvent', 'InputEvent', 'SubmitEvent', 'ErrorEvent', 'PopStateEvent', 'HashChangeEvent', 'MessageEvent', 'ProgressEvent', 'TransitionEvent', 'AnimationEvent', 'TouchEvent', 'WheelEvent']) {
    globals[name] = class extends Event {
      constructor(type, init = {}) { super(type, init); Object.assign(this, { ...init, ...this }); }
    };
  }
  // `new Image()`: an element that never downloads its picture.
  globals.Image = function Image() { return document.createElement('img'); };
  // `x instanceof HTMLInputElement` is answered from the tag name.
  const kinds = {
    Anchor: 'a', Area: 'area', Audio: 'audio', BR: 'br', Body: 'body', Button: 'button', Canvas: 'canvas', Dialog: 'dialog',
    Div: 'div', Form: 'form', Head: 'head', Heading: 'h1 h2 h3 h4 h5 h6', Html: 'html', IFrame: 'iframe', Image: 'img',
    Input: 'input', LI: 'li', Label: 'label', Link: 'link', Media: 'audio video', Meta: 'meta', OList: 'ol', Option: 'option',
    Paragraph: 'p', Pre: 'pre', Script: 'script', Select: 'select', Slot: 'slot', Source: 'source', Span: 'span', Style: 'style',
    Table: 'table', Template: 'template', TextArea: 'textarea', UList: 'ul', Video: 'video',
  };
  for (const [kind, tags] of Object.entries(kinds)) {
    const wanted = new Set(tags.split(' '));
    globals[`HTML${kind}Element`] = class extends Element {
      static [Symbol.hasInstance](x) { return x instanceof Element && wanted.has(x.localName); }
    };
  }
  for (const [name, value] of Object.entries(globals)) Object.defineProperty(G, name, { value, writable: true, configurable: true, enumerable: false });
  const own = new EventTarget();
  G.addEventListener = (t, f, o) => own.addEventListener.call(own, t, f, o);
  G.removeEventListener = (t, f) => own.removeEventListener.call(own, t, f);
  G.dispatchEvent = (e) => { const h = G['on' + e.type]; if (typeof h === 'function') safe(h, G, e); return own.dispatchEvent(e); };
  G._eventParent = () => null;
  Object.defineProperty(G, '_on', { get: () => own._on, set: (v) => { own._on = v; } });

  build(document, document, config.tree);

  // ---- what the host calls
  const running = [];
  Object.defineProperty(G, '__host', {
    value: {
      // Scripts present in the HTML, in document order.
      initial() {
        for (const el of document.getElementsByTagName('script')) connected(el);
        return this.scripts();
      },
      scripts() {
        return JSON.stringify(scriptQueue.splice(0).map((el) => {
          const id = running.push(el) - 1;
          const type = (el.getAttribute('type') || '').toLowerCase();
          return {
            id,
            src: el.hasAttribute('src') ? el.src : null,
            code: el.hasAttribute('src') ? '' : el.textContent,
            module: type === 'module',
            later: type === 'module' || el.hasAttribute('defer') || el.hasAttribute('async'),
            nomodule: el.hasAttribute('nomodule'),
          };
        }));
      },
      begin(id) { document.currentScript = running[id] || null; },
      end(id, ok) {
        document.currentScript = null;
        const el = running[id];
        if (el && el.hasAttribute('src')) el.dispatchEvent(new Event(ok ? 'load' : 'error'));
      },
      ready() {
        document.readyState = 'interactive';
        document.dispatchEvent(new Event('readystatechange'));
        document.dispatchEvent(new Event('DOMContentLoaded', { bubbles: true }));
      },
      loaded() {
        document.readyState = 'complete';
        document.dispatchEvent(new Event('readystatechange'));
        G.dispatchEvent(new Event('load'));
      },
      requests() { return JSON.stringify(queued.splice(0)); },
      reply(id, status, type, url, body, error) {
        const done = waiting.get(id);
        waiting.delete(id);
        if (done) safe(done, null, error ? null : { status, url, body, headers: { 'content-type': type } }, error || null);
      },
      // Runs the earliest timer due within the first 15 virtual seconds. False: none left.
      timer() {
        let id = 0, best = null;
        for (const [k, t] of timers) if (t.at <= 15000 && (!best || t.at < best.at)) { id = k; best = t; }
        if (!best) return false;
        clock = Math.max(clock, best.at);
        if (best.every && ++best.runs < 5) best.at = clock + best.every; else timers.delete(id);
        safe(best.fn, G, ...best.args);
        return true;
      },
      navigation() { const n = navigate; navigate = null; return n; },
      html() { return '<!doctype html>' + document.childNodes.map(serialize).join(''); },
      note(message) { fail(message); },
      report() { return JSON.stringify({ unsupported: [...unsupported], errors }); },
    },
  });
})(globalThis);
