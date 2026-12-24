// Éditeur de la fenêtre de rédaction. Tourne dans un monde JavaScript à part,
// que le contenu du message ne peut ni voir ni appeler.
(() => {
  const ed = document.getElementById('ed');
  const post = m => webkit.messageHandlers.editor.postMessage(JSON.stringify(m));
  const run = (name, value = null) => document.execCommand(name, false, value);
  let range = null, image = null, last = '';

  const inside = n => n && ed.contains(n);
  const keep = () => {
    const s = getSelection();
    if (s.rangeCount && inside(s.anchorNode)) range = s.getRangeAt(0).cloneRange();
  };
  const back = () => {
    const s = getSelection();
    if (s.rangeCount && inside(s.anchorNode)) return ed.focus({ preventScroll: true });
    ed.focus({ preventScroll: true });
    if (range) { s.removeAllRanges(); s.addRange(range); }
  };
  const on = name => { try { return document.queryCommandState(name); } catch { return false; } };
  const state = () => {
    keep();
    const at = getSelection().anchorNode;
    const el = at && (at.nodeType === 1 ? at : at.parentElement);
    const now = JSON.stringify({
      bold: on('bold'), italic: on('italic'), underline: on('underline'), strike: on('strikeThrough'),
      bullets: on('insertUnorderedList'), numbers: on('insertOrderedList'),
      center: on('justifyCenter'), right: on('justifyRight'),
      quote: !!(el && inside(el) && el.closest('blockquote')),
      font: (document.queryCommandValue('fontName') || '').split(',')[0].replace(/["']/g, ''),
      size: el && inside(el) ? Math.round(parseFloat(getComputedStyle(el).fontSize)) : 0,
      image: !!image,
    });
    if (now !== last) { last = now; post({ state: JSON.parse(now) }); }
  };
  const changed = () => post({ dirty: true });

  run('styleWithCSS', true);
  run('defaultParagraphSeparator', 'div');
  document.addEventListener('selectionchange', state);
  ed.addEventListener('input', () => { changed(); state(); });
  ed.addEventListener('click', e => {
    if (image) image.classList.remove('picked');
    image = e.target.tagName === 'IMG' ? e.target : null;
    if (image) {
      image.classList.add('picked');
      const r = document.createRange();
      r.selectNode(image);
      getSelection().removeAllRanges();
      getSelection().addRange(r);
    }
    if (e.target.closest('a')) e.preventDefault();
    state();
  });

  const signature = () => [...ed.querySelectorAll('.ep-signature')].filter(s => !s.closest('blockquote')).pop();
  let original = signature()?.innerText ?? null;

  globalThis.epistola = {
    run(name, value) { back(); run(name, value); changed(); state(); },
    // Taille en pixels : les sept tailles de `fontSize` ne suffisent pas.
    size(px) {
      back();
      run('styleWithCSS', false);
      run('fontSize', '7');
      run('styleWithCSS', true);
      for (const f of ed.querySelectorAll('font[size="7"]')) {
        f.removeAttribute('size');
        f.querySelectorAll('[style]').forEach(x => { x.style.fontSize = ''; });
        f.style.fontSize = px + 'px';
      }
      changed(); state();
    },
    quote() {
      back();
      const n = getSelection().anchorNode;
      const q = n && (n.nodeType === 1 ? n : n.parentElement).closest('blockquote');
      if (q && inside(q)) run('outdent');
      else {
        run('formatBlock', 'blockquote');
        ed.querySelectorAll('blockquote:not([style])').forEach(b => { b.style.cssText = 'margin:0 0 0 .6ex;border-left:2px solid #c9b48a;padding-left:1.2ex'; });
      }
      changed(); state();
    },
    link(url) {
      back();
      const s = getSelection();
      if (s.isCollapsed) {
        const a = document.createElement('a');
        a.href = url; a.textContent = url.replace(/^mailto:/, '');
        run('insertHTML', a.outerHTML + '&nbsp;');
      } else run('createLink', url);
      changed();
    },
    selected() { const s = getSelection(); return s.isCollapsed ? '' : s.toString(); },
    insertImage(src) {
      back();
      const i = document.createElement('img');
      i.src = src; i.style.maxWidth = '100%';
      run('insertHTML', i.outerHTML);
      changed();
    },
    imageWidth(px) {
      if (!image) return;
      if (px < 0) { image.remove(); image = null; }
      else if (px) { image.setAttribute('width', px); image.style.width = px + 'px'; image.style.height = 'auto'; }
      else { image.removeAttribute('width'); image.style.width = image.style.height = ''; }
      changed(); state();
    },
    // `auto` : changement de compte ; une signature retouchée à la main reste.
    sign(cls, html, auto) {
      const now = signature();
      if (auto && (now?.innerText ?? null) !== original) return false;
      if (now) {
        // Ce qui a été écrit à la suite dans le bloc n'appartient pas à la signature.
        if (original !== null && now.innerText !== original && now.innerText.startsWith(original)) {
          const n = Number(now.dataset.nodes ?? 0);
          if (n) [...now.childNodes].slice(n).forEach(c => now.before(c));
        }
        if (!html) now.remove();
      }
      if (html) {
        const d = document.createElement('div');
        d.className = cls; d.innerHTML = html; d.dataset.nodes = d.childNodes.length;
        if (now) now.replaceWith(d);
        else {
          const quote = [...ed.children].find(c => c.tagName === 'BLOCKQUOTE');
          let before = quote ?? null;
          // « Claire a écrit : » va avec la citation.
          if (quote?.previousElementSibling?.textContent.trim().endsWith(':')) before = quote.previousElementSibling;
          for (const c of ed.children) if (c.textContent.startsWith('---------- Message transféré')) { before = c; break; }
          ed.insertBefore(d, before);
          const gap = document.createElement('div'); gap.innerHTML = '<br>';
          d.after(gap);
        }
      }
      original = signature()?.innerText ?? null;
      changed();
      return true;
    },
    html() {
      const c = ed.cloneNode(true);
      c.querySelectorAll('.picked').forEach(i => i.classList.remove('picked'));
      return c.innerHTML;
    },
    focus() {
      ed.focus({ preventScroll: true });
      if (!range) { const s = getSelection(); s.collapse(ed.firstChild ?? ed, 0); }
    },
  };
  const s0 = signature();
  if (s0) s0.dataset.nodes = s0.childNodes.length;
  state();
})();
