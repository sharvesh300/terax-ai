// Markdown formatting for the cell editor's toolbar, as pure functions from
// a document and a selection to the edit that applies the format. The
// editor dispatches the result; nothing here knows about CodeMirror.

export type MarkdownFormat =
  | "bold"
  | "italic"
  | "strike"
  | "code"
  | "math"
  | "link"
  | "image"
  | "h1"
  | "h2"
  | "h3"
  | "bullet"
  | "numbered"
  | "task"
  | "quote"
  | "codeBlock"
  | "table"
  | "rule";

export type Range = { readonly from: number; readonly to: number };

export type FormatEdit = {
  /** Replaces doc[from, to) with insert; offsets are in the old document. */
  readonly change: {
    readonly from: number;
    readonly to: number;
    readonly insert: string;
  };
  /** The selection afterwards, in the new document. */
  readonly selection: { readonly anchor: number; readonly head: number };
};

const INLINE: Partial<
  Record<MarkdownFormat, { mark: string; placeholder: string }>
> = {
  bold: { mark: "**", placeholder: "bold text" },
  italic: { mark: "_", placeholder: "italic text" },
  strike: { mark: "~~", placeholder: "struck text" },
  code: { mark: "`", placeholder: "code" },
  math: { mark: "$", placeholder: "x^2" },
};

const HEADING = /^#{1,6}[ \t]+/;
const LIST = /^([-*+][ \t]+\[[ xX]\][ \t]+|[-*+][ \t]+|\d+[.)][ \t]+)/;
const QUOTE = /^>[ \t]?/;

/** The edit that applies `format` at `sel`, toggling it off where it applies. */
export function formatMarkdown(
  doc: string,
  sel: Range,
  format: MarkdownFormat,
): FormatEdit {
  const from = Math.min(sel.from, sel.to);
  const to = Math.max(sel.from, sel.to);
  const inline = INLINE[format];
  if (inline)
    return toggleInline(doc, from, to, inline.mark, inline.placeholder);

  switch (format) {
    case "link":
      return link(doc, from, to, "");
    case "image":
      return link(doc, from, to, "!");
    case "h1":
    case "h2":
    case "h3":
      return heading(doc, from, to, Number(format[1]));
    case "bullet":
      return listPrefix(doc, from, to, () => "- ", /^[-*+][ \t]+(?!\[[ xX]\])/);
    case "task":
      return listPrefix(
        doc,
        from,
        to,
        () => "- [ ] ",
        /^[-*+][ \t]+\[[ xX]\][ \t]+/,
      );
    case "numbered":
      return listPrefix(doc, from, to, (i) => `${i + 1}. `, /^\d+[.)][ \t]+/);
    case "quote":
      return quote(doc, from, to);
    case "codeBlock":
      return codeBlock(doc, from, to);
    case "table":
      return block(
        doc,
        from,
        to,
        "| Column 1 | Column 2 |\n| -------- | -------- |\n| Cell     | Cell     |",
        2,
        10,
      );
    case "rule": {
      // The caret goes past the rule, so typing does not extend it.
      const atEnd = to === doc.length;
      const edit = block(doc, from, to, atEnd ? "---\n\n" : "---", 0, 0);
      const head =
        edit.change.from +
        edit.change.insert.length +
        (doc[to] === "\n" ? 1 : 0);
      return { change: edit.change, selection: { anchor: head, head } };
    }
    default:
      return {
        change: { from, to, insert: doc.slice(from, to) },
        selection: { anchor: from, head: to },
      };
  }
}

function toggleInline(
  doc: string,
  from: number,
  to: number,
  mark: string,
  placeholder: string,
): FormatEdit {
  const n = mark.length;
  const text = doc.slice(from, to);
  // The marks sit just outside the selection: **|bold|**.
  if (
    doc.slice(from - n, from) === mark &&
    doc.slice(to, to + n) === mark &&
    !isDoubled(doc, from - n, to + n, mark)
  ) {
    return {
      change: { from: from - n, to: to + n, insert: text },
      selection: { anchor: from - n, head: to - n },
    };
  }
  // The selection includes the marks: |**bold**|.
  if (
    text.length >= 2 * n &&
    text.startsWith(mark) &&
    text.endsWith(mark) &&
    !isDoubled(text, 0, text.length, mark)
  ) {
    const inner = text.slice(n, text.length - n);
    return {
      change: { from, to, insert: inner },
      selection: { anchor: from, head: from + inner.length },
    };
  }
  // Markdown does not close an emphasis that ends in a space, so the marks
  // go around the selected text and its surrounding spaces stay outside.
  const lead = text.length - text.trimStart().length;
  const core = text.trim();
  const body = core === "" ? placeholder : core;
  const insert =
    text.slice(0, lead) +
    mark +
    body +
    mark +
    (core === "" ? "" : text.slice(lead + core.length));
  const start = from + lead + n;
  return {
    change: { from, to, insert },
    selection: { anchor: start, head: start + body.length },
  };
}

/**
 * Whether the single-character mark at s[start] and s[end - 1] is half of a
 * doubled one (`$` of `$$`, `_` of `__`), so it is not taken for its own.
 */
function isDoubled(s: string, start: number, end: number, mark: string) {
  if (mark.length !== 1) return false;
  return (
    s[start - 1] === mark ||
    s[end] === mark ||
    (end - start > 2 && (s[start + 1] === mark || s[end - 2] === mark))
  );
}

function link(doc: string, from: number, to: number, bang: string): FormatEdit {
  const text = doc.slice(from, to);
  const looksLikeUrl = /^(https?:\/\/|www\.)\S+$/.test(text.trim());
  if (looksLikeUrl) {
    const label = bang ? "alt text" : "link text";
    const insert = `${bang}[${label}](${text.trim()})`;
    const start = from + bang.length + 1;
    return {
      change: { from, to, insert },
      selection: { anchor: start, head: start + label.length },
    };
  }
  const label = text === "" ? (bang ? "alt text" : "link text") : text;
  const url = "https://";
  const insert = `${bang}[${label}](${url})`;
  if (text === "") {
    const start = from + bang.length + 1;
    return {
      change: { from, to, insert },
      selection: { anchor: start, head: start + label.length },
    };
  }
  // Text given: the caret goes to the URL, the part still to write.
  const urlStart = from + bang.length + label.length + 3;
  return {
    change: { from, to, insert },
    selection: { anchor: urlStart, head: urlStart + url.length },
  };
}

/** The whole lines the selection touches. */
function lineSpan(doc: string, from: number, to: number) {
  const start = doc.lastIndexOf("\n", from - 1) + 1;
  // A selection that ends at the start of a line does not take that line.
  const endAt = to > from && doc[to - 1] === "\n" ? to - 1 : to;
  const nl = doc.indexOf("\n", endAt);
  const end = nl === -1 ? doc.length : nl;
  return { start, end, lines: doc.slice(start, end).split("\n") };
}

/**
 * Rewrites every line the selection touches. A caret keeps its place in its
 * line's text; a selection covers the rewritten lines.
 */
function rewriteLines(
  doc: string,
  from: number,
  to: number,
  rewrite: (lines: string[]) => {
    lines: string[];
    caretShift: (oldPrefix: number, newPrefix: number, col: number) => number;
  },
  prefixOf: (line: string) => number,
): FormatEdit {
  const { start, end, lines } = lineSpan(doc, from, to);
  const { lines: next, caretShift } = rewrite(lines);
  const insert = next.join("\n");
  if (from === to && lines.length === 1) {
    const col = from - start;
    const head = start + caretShift(prefixOf(lines[0]), prefixOf(next[0]), col);
    return {
      change: { from: start, to: end, insert },
      selection: { anchor: head, head },
    };
  }
  return {
    change: { from: start, to: end, insert },
    selection: { anchor: start, head: start + insert.length },
  };
}

const shift = (oldPrefix: number, newPrefix: number, col: number) =>
  Math.max(newPrefix, col - oldPrefix + newPrefix);

function heading(
  doc: string,
  from: number,
  to: number,
  level: number,
): FormatEdit {
  const marks = `${"#".repeat(level)} `;
  const prefixOf = (l: string) => l.match(HEADING)?.[0].length ?? 0;
  return rewriteLines(
    doc,
    from,
    to,
    (lines) => {
      const all = lines.every(
        (l) =>
          l.trim() === "" ||
          l.match(HEADING)?.[0].trimEnd() === marks.trimEnd(),
      );
      return {
        lines: lines.map((l) => {
          const bare = l.replace(HEADING, "");
          if (all) return bare;
          return l.trim() === "" && lines.length > 1 ? l : marks + bare;
        }),
        caretShift: shift,
      };
    },
    prefixOf,
  );
}

function listPrefix(
  doc: string,
  from: number,
  to: number,
  marker: (index: number) => string,
  own: RegExp,
): FormatEdit {
  const prefixOf = (l: string) => {
    const indent = l.length - l.trimStart().length;
    return indent + (l.trimStart().match(LIST)?.[0].length ?? 0);
  };
  return rewriteLines(
    doc,
    from,
    to,
    (lines) => {
      const filled = lines.filter((l) => l.trim() !== "");
      const all =
        filled.length > 0 && filled.every((l) => own.test(l.trimStart()));
      let i = 0;
      return {
        lines: lines.map((l) => {
          if (l.trim() === "" && lines.length > 1) return l;
          const indent = l.slice(0, l.length - l.trimStart().length);
          const bare = l.trimStart().replace(LIST, "");
          return all ? indent + bare : indent + marker(i++) + bare;
        }),
        caretShift: shift,
      };
    },
    prefixOf,
  );
}

function quote(doc: string, from: number, to: number): FormatEdit {
  const prefixOf = (l: string) => l.match(QUOTE)?.[0].length ?? 0;
  return rewriteLines(
    doc,
    from,
    to,
    (lines) => {
      const filled = lines.filter((l) => l.trim() !== "");
      const all = filled.length > 0 && filled.every((l) => QUOTE.test(l));
      return {
        lines: lines.map((l) =>
          all ? l.replace(QUOTE, "") : `> ${l}`.replace(/^> $/, ">"),
        ),
        caretShift: shift,
      };
    },
    prefixOf,
  );
}

function codeBlock(doc: string, from: number, to: number): FormatEdit {
  if (from === to) {
    // Caret on an empty line: a fenced block with the caret inside.
    return block(doc, from, to, "```\n\n```", 4, 4);
  }
  const { start, end, lines } = lineSpan(doc, from, to);
  const fence = /^\s*(```|~~~)/;
  if (
    lines.length >= 2 &&
    fence.test(lines[0]) &&
    fence.test(lines[lines.length - 1])
  ) {
    const insert = lines.slice(1, -1).join("\n");
    return {
      change: { from: start, to: end, insert },
      selection: { anchor: start, head: start + insert.length },
    };
  }
  const body = lines.join("\n");
  // A selection inside a single line is code within the line.
  if (lines.length === 1 && (from > start || to < end)) {
    return toggleInline(doc, from, to, "`", "code");
  }
  return block(doc, start, end, `\`\`\`\n${body}\n\`\`\``, 4, 4 + body.length);
}

/**
 * Puts `text` in place of [from, to) as a block of its own, separated from
 * its neighbours by blank lines; selects [selFrom, selTo) within `text`.
 */
function block(
  doc: string,
  from: number,
  to: number,
  text: string,
  selFrom: number,
  selTo: number,
): FormatEdit {
  const before = doc.slice(0, from);
  const after = doc.slice(to);
  const lead =
    before === "" || before.endsWith("\n\n")
      ? ""
      : before.endsWith("\n")
        ? "\n"
        : "\n\n";
  const trail =
    after === "" || after.startsWith("\n\n")
      ? ""
      : after.startsWith("\n")
        ? "\n"
        : "\n\n";
  const base = from + lead.length;
  return {
    change: { from, to, insert: lead + text + trail },
    selection: { anchor: base + selFrom, head: base + selTo },
  };
}
