use dioxus::prelude::*;
use dioxus::document::eval;
use crate::{
    Route, db, i18n::{t, Lang}, settings::Settings,
    types::SPEAKER_ORDER,
    components::{navbar::Navbar, timer::Timer},
};



// JS injected once to handle all textarea keyboard shortcuts:
//   Ctrl+B  → wrap selection in '*'
//   Ctrl+D  → wrap selection in '$'
//   Tab     → indent list item (numbers→letters) / Shift+Tab dedent (letters→numbers)
//             also blocks default tab-focus-navigation
//   Enter   → continue list / sub-list, or exit on blank line
//   Ctrl+↑  → focus previous textarea
//   Ctrl+↓  → focus next textarea
const KEYBOARD_JS: &str = r#"
(function() {
  if (window.__speechKeysInstalled) return;
  window.__speechKeysInstalled = true;

  // Use native setter so React/framework input handlers fire correctly
  const nativeSetter = Object.getOwnPropertyDescriptor(window.HTMLTextAreaElement.prototype, 'value').set;

  function triggerInput(el) {
    el.dispatchEvent(new Event('input', { bubbles: true }));
  }

  function wrap(el, marker) {
    const s = el.selectionStart, e = el.selectionEnd;
    const newVal = el.value.slice(0, s) + marker + el.value.slice(s, e) + marker + el.value.slice(e);
    nativeSetter.call(el, newVal);
    el.selectionStart = s + 1; el.selectionEnd = e + 1;
    triggerInput(el);
  }

  function insertAt(el, text, pos) {
    nativeSetter.call(el, el.value.slice(0, pos) + text + el.value.slice(pos));
    el.selectionStart = el.selectionEnd = pos + text.length;
    triggerInput(el);
  }

  function replaceRange(el, text, s, e) {
    nativeSetter.call(el, el.value.slice(0, s) + text + el.value.slice(e));
    el.selectionStart = el.selectionEnd = s + text.length;
    triggerInput(el);
  }

  // 1 → a … 26 → z, 27 → aa …
  function toLetter(n) {
    let s = '';
    for (; n > 0; n = Math.floor((n - 1) / 26)) s = String.fromCharCode(97 + (n - 1) % 26) + s;
    return s;
  }
  function fromLetter(s) {
    return [...s].reduce((n, c) => n * 26 + c.charCodeAt(0) - 96, 0);
  }

  // Build prefix for a given depth and counter
  function makePrefix(depth, counter) {
    const indent = '    '.repeat(depth);
    return depth % 2 === 0
      ? indent + counter + '. '           // even depth → numbers
      : indent + toLetter(counter) + '. '; // odd depth  → letters
  }

  // Parse current line: returns { depth, counter, text, prefixLen } or null.
  // Needs a space after the period and the marker type makePrefix uses at that depth,
  // so prose like "3.5 million" or "e.g. Norway" is not taken for a list item.
  function parseLine(line) {
    const m = line.match(/^( *)(\d+|[a-z]{1,2})\. (.*)$/);
    if (!m) return null;
    const depth = Math.floor(m[1].length / 4);
    const isNumber = /^\d+$/.test(m[2]);
    if (isNumber !== (depth % 2 === 0)) return null;
    const counter = isNumber ? parseInt(m[2]) : fromLetter(m[2]);
    return { depth, counter, text: m[3], prefixLen: m[1].length + m[2].length + 2 };
  }

  // Counter for a new item at `depth` on the line starting at lineStart
  function nextCounter(el, lineStart, depth) {
    const prevLines = el.value.slice(0, lineStart).split('\n');
    for (let i = prevLines.length - 1; i >= 0; i--) {
      const p = parseLine(prevLines[i]);
      if (p && p.depth === depth) return p.counter + 1;
      if (p && p.depth < depth) break;
    }
    return 1;
  }

  document.addEventListener('keydown', function(ev) {
    const el = document.activeElement;
    if (!el || el.tagName !== 'TEXTAREA') return;
    const ctrl = ev.ctrlKey || ev.metaKey;

    // ── Ctrl+B / Ctrl+D ─────────────────────────────────────────────────────
    if (ctrl && ev.code === 'KeyB') { ev.preventDefault(); wrap(el, '*'); return; }
    if (ctrl && ev.code === 'KeyD') { ev.preventDefault(); wrap(el, '$'); return; }

    // ── Tab : always prevent focus-change; indent/dedent if on a list line ──
    if (ev.key === 'Tab') {
      ev.preventDefault();
      const pos = el.selectionStart;
      const lineStart = el.value.lastIndexOf('\n', pos - 1) + 1;
      const lineEnd = el.value.indexOf('\n', pos);
      const line = el.value.slice(lineStart, lineEnd === -1 ? el.value.length : lineEnd);
      const parsed = parseLine(line);
      if (!parsed) { insertAt(el, '\t', pos); return; }

      if (!ev.shiftKey) {
        // indent: increase depth by 1, reset counter to 1
        const newDepth = parsed.depth + 1;
        replaceRange(el, makePrefix(newDepth, 1), lineStart, lineStart + parsed.prefixLen);
      } else if (parsed.depth > 0) {
        // dedent: decrease depth by 1, continuing the parent list's numbering
        const newDepth = parsed.depth - 1;
        const parentCounter = nextCounter(el, lineStart, newDepth);
        replaceRange(el, makePrefix(newDepth, parentCounter), lineStart, lineStart + parsed.prefixLen);
      }
      return;
    }

    // ── Enter : continue / exit list ────────────────────────────────────────
    if (ev.key === 'Enter') {
      if (ev.shiftKey) return;
      const pos = el.selectionStart;
      const lineStart = el.value.lastIndexOf('\n', pos - 1) + 1;
      const line = el.value.slice(lineStart, pos);
      const parsed = parseLine(line);
      if (!parsed) return;

      ev.preventDefault();
      if (parsed.text.trim() === '') {
        // blank list line: dedent or exit
        if (parsed.depth > 0) {
          const newDepth = parsed.depth - 1;
          replaceRange(el, makePrefix(newDepth, nextCounter(el, lineStart, newDepth)), lineStart, pos);
        } else {
          replaceRange(el, '\n', lineStart, pos);
        }
      } else {
        insertAt(el, '\n' + makePrefix(parsed.depth, parsed.counter + 1), pos);
      }
      return;
    }

    // ── Ctrl+↑ / Ctrl+↓ : navigate between textareas ───────────────────────
    if (ctrl && (ev.key === 'ArrowUp' || ev.key === 'ArrowDown')) {
      ev.preventDefault();
      const all = Array.from(document.querySelectorAll('textarea'));
      const idx = all.indexOf(el);
      if (ev.key === 'ArrowUp'   && idx > 0)              all[idx - 1].focus();
      if (ev.key === 'ArrowDown' && idx < all.length - 1) all[idx + 1].focus();
    }
  });
})();
"#;

/// (speech, rebuttal, poi)
type Texts = (String, String, String);

/// Textareas are uncontrolled, so their content has to be pushed from Rust
fn push_to_textareas((sp, rb, po): &Texts) {
    eval(&format!(
        r#"(function(){{
          var s=document.getElementById('ta-speech');
          var r=document.getElementById('ta-rebuttal');
          var p=document.getElementById('ta-poi');
          if(s)s.value={sp:?};
          if(r)r.value={rb:?};
          if(p)p.value={po:?};
        }})();"#
    ));
}

#[component]
pub fn Speech(speaker: String, id: String) -> Element {
    let lang_ctx = use_context::<Lang>();
    let lang = lang_ctx.0.read().clone();
    let settings = use_context::<Signal<Settings>>();
    let nav = navigator();

    let mut speech_val   = use_signal(String::new);
    let mut rebuttal_val = use_signal(String::new);
    let mut poi_val      = use_signal(String::new);

    let sync_version = use_context::<Signal<u32>>();
    // What the DB holds for the speaker on screen: (speaker, debate id, texts)
    let mut saved = use_signal(|| None::<(String, String, Texts)>);
    let current_texts = move || -> Texts {
        (speech_val.peek().clone(), rebuttal_val.peek().clone(), poi_val.peek().clone())
    };

    // Store props in signals so use_memo can track changes across re-renders
    let mut speaker_sig = use_signal(|| speaker.clone());
    let mut id_sig      = use_signal(|| id.clone());
    if *speaker_sig.read() != speaker || *id_sig.read() != id {
        *speaker_sig.write() = speaker.clone();
        *id_sig.write()      = id.clone();
    }

    // Memo returns DB data keyed by (speaker, id) — does NOT track editable signals
    let loaded = use_memo(move || {
        let sp = speaker_sig.read().clone();
        let id = id_sig.read().clone();
        let texts = db::get_debate(&id).map(|d| {
            let s = d.get_speech(&sp);
            (s.speech.clone(), s.rebuttal.clone(), s.poi.clone())
        }).unwrap_or_default();
        // Include the key: memos only notify when their value changes, so two speakers
        // with identical (e.g. empty) texts would otherwise leave the old text on screen
        (sp, id, texts, sync_version())
    });

    // When loaded data changes (new speaker, or a sync), update signals AND push to textareas via JS
    use_effect(move || {
        let (sp, id, texts, _) = loaded();
        // A sync finished while typing: keep the unsaved text rather than replacing it
        let unsaved = saved.peek().as_ref()
            .is_some_and(|(s, d, t)| *s == sp && *d == id && *t != current_texts());
        if unsaved { return; }
        speech_val.set(texts.0.clone());
        rebuttal_val.set(texts.1.clone());
        poi_val.set(texts.2.clone());
        push_to_textareas(&texts);
        saved.set(Some((sp, id, texts)));
    });

    // Toggling rebuttal/POI in settings mounts an empty textarea: refill it
    let sections = use_memo(move || (settings.read().include_rebuttal, settings.read().include_poi));
    use_effect(move || {
        sections();
        push_to_textareas(&current_texts());
    });

    // Install keyboard handler once
    use_effect(move || { eval(KEYBOARD_JS); });

    let initial     = db::get_debate(&id);
    let init_name   = initial.as_ref().map(|d| d.get_speech(&speaker).speaker.clone()).unwrap_or_default();
    let init_motion = initial.as_ref().map(|d| d.motion.clone()).unwrap_or_default();

    let sp2   = speaker.clone();
    let did2  = id.clone();

    // Save only real edits, so an untouched screen never overwrites newer synced data
    let save = use_callback(move |_: ()| {
        let texts = current_texts();
        let mut saved_now = saved.write();
        if let Some((sp, id, old)) = saved_now.as_mut() {
            if *old != texts {
                db::save_speech(id, sp, &texts.0, &texts.1, &texts.2);
                *old = texts;
            }
        }
    });

    let handle_submit = move |e: FormEvent| {
        e.prevent_default();
        save(());

        let idx = SPEAKER_ORDER.iter().position(|&r| r == sp2.as_str()).unwrap_or(0);
        if idx + 1 < SPEAKER_ORDER.len() {
            nav.push(Route::SpeechRoute { speaker: SPEAKER_ORDER[idx + 1].to_string(), id: did2.clone() });
        } else {
            nav.push(Route::HomeWithId { id: did2.clone() });
        }
    };

    let role_label   = t(&lang, &format!("home.{}", speaker.to_lowercase())).to_string();
    let title        = format!("{role_label} - {init_name}");
    let is_pm        = speaker == "PM";
    let inc_rebuttal = settings.read().include_rebuttal;
    let inc_poi      = settings.read().include_poi;

    rsx! {
        Navbar { in_speech: true, debate_id: Some(id.clone()) }
        div { class: "page",
            h1 { "{init_motion}" }
            div { class: "speech-header",
                h2 { "{title}" }
                Timer {}
            }
            // Auto-save when focus leaves a field, e.g. on clicking another speaker in the navbar
            form { onsubmit: handle_submit, onfocusout: move |_| save(()),
                div {
                    label { {t(&lang, "speech.arguments")} }
                    textarea { id: "ta-speech", name: "speech",
                        oninput: move |e| *speech_val.write() = e.value()
                    }
                }
                if !is_pm && inc_rebuttal {
                    div {
                        label { {t(&lang, "speech.rebuttal")} }
                        textarea { id: "ta-rebuttal", name: "rebuttal",
                            oninput: move |e| *rebuttal_val.write() = e.value()
                        }
                    }
                }
                if inc_poi {
                    div {
                        label { {t(&lang, "speech.poi")} }
                        textarea { id: "ta-poi", name: "poi",
                            oninput: move |e| *poi_val.write() = e.value()
                        }
                    }
                }
                button { r#type: "submit", {t(&lang, "speech.submit")} }
            }
        }
    }
}
