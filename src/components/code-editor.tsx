// CodeMirror 6 editor for settings files (php.ini, .npmrc, Composer JSON).
// Loaded lazily by ConfigEditor, so its code is only fetched when an editor is opened.
// Styling uses Tailwind classes only: highlight tags map to classes, and CodeMirror's own parts
// are styled with arbitrary variants on the wrapper ([&_.cm-gutters]:...).
import { useEffect, useLayoutEffect, useRef } from "react";
import { defaultKeymap, history, historyKeymap, indentWithTab } from "@codemirror/commands";
import { json } from "@codemirror/lang-json";
import {
  bracketMatching,
  HighlightStyle,
  StreamLanguage,
  syntaxHighlighting,
  type StreamParser,
} from "@codemirror/language";
import { highlightSelectionMatches, search, searchKeymap } from "@codemirror/search";
import { EditorState, type Extension } from "@codemirror/state";
import {
  drawSelection,
  EditorView,
  highlightActiveLine,
  highlightActiveLineGutter,
  keymap,
  lineNumbers,
  placeholder as placeholderExt,
} from "@codemirror/view";
import { tags } from "@lezer/highlight";
import { cn } from "@/lib/utils";

export type CodeLanguage = "ini" | "json" | "conf";

type IniState = { afterEquals: boolean };

/** INI files (php.ini, .npmrc, pip.ini): `;`/`#` comments, `[sections]`, `key = value`. */
const iniParser: StreamParser<IniState> = {
  name: "ini",
  startState: () => ({ afterEquals: false }),
  token(stream, state) {
    if (stream.sol()) state.afterEquals = false;
    if (stream.eatSpace()) return null;
    if (stream.sol() || !state.afterEquals) {
      const ch = stream.peek();
      if (ch === ";" || ch === "#") {
        stream.skipToEnd();
        return "comment";
      }
      if (ch === "[" && stream.match(/^\[[^\]]*\]/)) return "heading";
    }
    if (!state.afterEquals) {
      if (stream.eat("=")) {
        state.afterEquals = true;
        return "operator";
      }
      stream.eatWhile(/[^=\s;]/);
      return "propertyName";
    }
    // Value side
    if (stream.peek() === ";") {
      stream.skipToEnd();
      return "comment"; // inline comment: `extension=exif ; Must be after mbstring`
    }
    if (stream.match(/^"([^"\\]|\\.)*"?/)) return "string";
    if (stream.match(/^(on|off|true|false|yes|no|none|null)\b/i)) return "atom";
    if (stream.match(/^-?\d+(\.\d+)?[kmgKMG]?\b/)) return "number";
    if (stream.match(/^E_[A-Z_]+/)) return "constant";
    stream.next();
    return "string";
  },
  languageData: { commentTokens: { line: ";" } },
};

type ConfState = { directive: boolean };

/** Server configs (nginx.conf, httpd.conf, Caddyfile): `#` comments, a directive word, then values. */
const confParser: StreamParser<ConfState> = {
  name: "conf",
  startState: () => ({ directive: true }),
  token(stream, state) {
    if (stream.sol()) state.directive = true;
    if (stream.eatSpace()) return null;
    const ch = stream.peek();
    if (ch === "#") {
      stream.skipToEnd();
      return "comment";
    }
    if (ch === ";" || ch === "{" || ch === "}") {
      stream.next();
      state.directive = true;
      return "operator";
    }
    if (ch === "<" && stream.match(/^<\/?[\w.]+/)) {
      state.directive = false;
      return "heading"; // Apache <VirtualHost ...>
    }
    if (ch === ">") {
      stream.next();
      return "heading";
    }
    if (stream.match(/^"([^"\\]|\\.)*"?/) || stream.match(/^'[^']*'?/)) {
      state.directive = false;
      return "string";
    }
    if (stream.match(/^[$%]\{?[\w.]+\}?/)) {
      state.directive = false;
      return "constant";
    }
    if (state.directive) {
      stream.eatWhile(/[^\s;{}#]/);
      state.directive = false;
      return "propertyName";
    }
    if (stream.match(/^(on|off)\b/i)) return "atom";
    if (stream.match(/^\d+(\.\d+)?[kmgsdhKMG]?(?=[\s;]|$)/)) return "number";
    stream.eatWhile(/[^\s;{}#"'$]/);
    if (stream.current() === "") stream.next();
    return "string";
  },
  languageData: { commentTokens: { line: "#" } },
};

const LANGUAGES: Record<CodeLanguage, () => Extension> = {
  ini: () => StreamLanguage.define(iniParser),
  conf: () => StreamLanguage.define(confParser),
  json: () => json(),
};

/** Syntax colors as Tailwind classes (light and dark). */
const highlight = HighlightStyle.define([
  { tag: tags.comment, class: "text-syntax-comment italic" },
  { tag: tags.heading, class: "font-semibold text-syntax-keyword" },
  { tag: tags.propertyName, class: "text-syntax-function" },
  { tag: tags.string, class: "text-syntax-string" },
  { tag: tags.number, class: "text-syntax-number" },
  { tag: [tags.atom, tags.bool, tags.null], class: "text-syntax-keyword" },
  { tag: tags.constant(tags.name), class: "text-syntax-variable" },
  { tag: tags.operator, class: "text-syntax-comment" },
]);

const CHROME = cn(
  "min-h-64 flex-1 overflow-hidden rounded-md border bg-card font-mono text-sm text-syntax-plain",
  "[&_.cm-editor]:h-full [&_.cm-editor.cm-focused]:outline-none",
  "has-[.cm-focused]:border-ring has-[.cm-focused]:ring-3 has-[.cm-focused]:ring-ring/50",
  "[&_.cm-scroller]:font-mono [&_.cm-scroller]:leading-relaxed",
  "[&_.cm-scroller]:[scrollbar-color:var(--border)_transparent] [&_.cm-scroller]:[scrollbar-width:thin]",
  // `!`: CodeMirror injects its own (light) base theme after Tailwind's styles.
  "[&_.cm-gutters]:!border-r [&_.cm-gutters]:!border-border [&_.cm-gutters]:!bg-muted/30 [&_.cm-gutters]:!text-muted-foreground",
  "[&_.cm-activeLine]:!bg-muted/40 [&_.cm-activeLineGutter]:!bg-muted/60 [&_.cm-activeLineGutter]:!text-foreground",
  "[&_.cm-cursor]:!border-l-foreground [&_.cm-content]:caret-foreground",
  "[&_.cm-selectionBackground]:!bg-primary/20 [&_.cm-selectionMatch]:bg-primary/15",
  "[&_.cm-searchMatch]:bg-warning/30 [&_.cm-searchMatch-selected]:bg-warning/60",
  "[&_.cm-placeholder]:text-muted-foreground",
  // Search panel (Ctrl+F)
  "[&_.cm-panels]:!border-t [&_.cm-panels]:!border-border [&_.cm-panels]:!bg-popover [&_.cm-panels]:!text-popover-foreground",
  "[&_.cm-panel_input]:rounded [&_.cm-panel_input]:border [&_.cm-panel_input]:border-input [&_.cm-panel_input]:bg-transparent [&_.cm-panel_input]:px-1",
  "[&_.cm-panel_button]:rounded [&_.cm-panel_button]:border [&_.cm-panel_button]:border-input [&_.cm-panel_button]:bg-secondary [&_.cm-panel_button]:px-2",
);

export default function CodeEditor({
  value,
  onChange,
  language,
  placeholder,
  onSave,
}: {
  value: string;
  onChange: (value: string) => void;
  language: CodeLanguage;
  placeholder?: string;
  /** Ctrl+S */
  onSave?: () => void;
}) {
  const host = useRef<HTMLDivElement>(null);
  const view = useRef<EditorView | null>(null);
  // Latest callbacks, without recreating the editor.
  const latest = useRef({ onChange, onSave });
  latest.current = { onChange, onSave };
  // CodeMirror works with "\n"; remember whether the file uses Windows line endings and keep them.
  const crlf = useRef(false);
  if (value.includes("\r\n")) crlf.current = true;

  useEffect(() => {
    const state = EditorState.create({
      doc: value,
      extensions: [
        lineNumbers(),
        highlightActiveLineGutter(),
        highlightActiveLine(),
        history(),
        drawSelection(),
        bracketMatching(),
        search({ top: false }),
        highlightSelectionMatches(),
        keymap.of([
          { key: "Mod-s", preventDefault: true, run: () => (latest.current.onSave?.(), true) },
          indentWithTab,
          ...defaultKeymap,
          ...historyKeymap,
          ...searchKeymap,
        ]),
        LANGUAGES[language](),
        syntaxHighlighting(highlight),
        placeholder ? placeholderExt(placeholder) : [],
        EditorView.contentAttributes.of({ spellcheck: "false" }),
        EditorView.updateListener.of((u) => {
          if (!u.docChanged) return;
          const text = u.state.doc.toString();
          latest.current.onChange(crlf.current ? text.replace(/\n/g, "\r\n") : text);
        }),
      ],
    });
    view.current = new EditorView({ state, parent: host.current! });
    return () => view.current?.destroy();
    // The editor is created once per language; `value` changes are synced below.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [language]);

  // Outside changes (Reload, quick settings saved) replace the document. In the same step as the
  // render: a key pressed in between would be undone.
  useLayoutEffect(() => {
    const v = view.current;
    const normalized = value.replace(/\r\n/g, "\n");
    if (v && v.state.doc.toString() !== normalized) {
      v.dispatch({ changes: { from: 0, to: v.state.doc.length, insert: normalized } });
    }
  }, [value]);

  return <div ref={host} className={CHROME} />;
}
