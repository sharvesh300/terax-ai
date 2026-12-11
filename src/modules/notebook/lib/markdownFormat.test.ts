import { describe, expect, it } from "vitest";
import { formatMarkdown, type MarkdownFormat } from "./markdownFormat";

/**
 * Applies a format to a document written with the selection marked: `[` and
 * `]` for a range, `|` for a caret. Returns the result marked the same way.
 */
function run(marked: string, format: MarkdownFormat): string {
  const caret = marked.indexOf("|");
  let doc: string;
  let from: number;
  let to: number;
  if (caret !== -1) {
    doc = marked.replace("|", "");
    from = to = caret;
  } else {
    from = marked.indexOf("[");
    to = marked.indexOf("]") - 1;
    doc = marked.replace("[", "").replace("]", "");
  }
  const { change, selection } = formatMarkdown(doc, { from, to }, format);
  const next = doc.slice(0, change.from) + change.insert + doc.slice(change.to);
  const a = Math.min(selection.anchor, selection.head);
  const b = Math.max(selection.anchor, selection.head);
  if (a === b) return `${next.slice(0, a)}|${next.slice(a)}`;
  return `${next.slice(0, a)}[${next.slice(a, b)}]${next.slice(b)}`;
}

describe("inline formats", () => {
  it("wraps the selection", () => {
    expect(run("say [hello] there", "bold")).toBe("say **[hello]** there");
    expect(run("say [hello] there", "italic")).toBe("say _[hello]_ there");
    expect(run("say [hello] there", "strike")).toBe("say ~~[hello]~~ there");
    expect(run("say [hello] there", "code")).toBe("say `[hello]` there");
    expect(run("say [x^2] there", "math")).toBe("say $[x^2]$ there");
  });

  it("inserts a selected placeholder at a caret", () => {
    expect(run("a | b", "bold")).toBe("a **[bold text]** b");
  });

  it("keeps surrounding spaces outside the marks", () => {
    expect(run("a[ word ]b", "bold")).toBe("a **[word]** b");
  });

  it("toggles off when the marks sit around the selection", () => {
    expect(run("say **[hello]** there", "bold")).toBe("say [hello] there");
  });

  it("toggles off when the selection includes the marks", () => {
    expect(run("say [**hello**] there", "bold")).toBe("say [hello] there");
  });

  it("does not take half of a doubled mark", () => {
    expect(run("$$[x]$$", "math")).toBe("$$$[x]$$$");
  });
});

describe("links", () => {
  it("links selected text and selects the URL", () => {
    expect(run("see [docs] now", "link")).toBe("see [docs]([https://]) now");
  });

  it("turns a selected URL into a link with a label to write", () => {
    expect(run("[https://a.dev]", "link")).toBe("[[link text]](https://a.dev)");
  });

  it("inserts an image", () => {
    expect(run("|", "image")).toBe("![[alt text]](https://)");
  });
});

describe("line formats", () => {
  it("adds and switches heading levels", () => {
    expect(run("Ti|tle", "h1")).toBe("# Ti|tle");
    expect(run("# Ti|tle", "h2")).toBe("## Ti|tle");
    expect(run("## Ti|tle", "h2")).toBe("Ti|tle");
  });

  it("makes each selected line a list item", () => {
    expect(run("[a\nb\n\nc]", "bullet")).toBe("[- a\n- b\n\n- c]");
    expect(run("[a\nb]", "numbered")).toBe("[1. a\n2. b]");
    expect(run("[a\nb]", "task")).toBe("[- [ ] a\n- [ ] b]");
  });

  it("toggles a list off, and switches list kinds", () => {
    expect(run("[- a\n- b]", "bullet")).toBe("[a\nb]");
    expect(run("[- a\n- b]", "numbered")).toBe("[1. a\n2. b]");
    expect(run("- [ ] a|", "bullet")).toBe("- a|");
    expect(run("- [ ] a|", "task")).toBe("a|");
  });

  it("keeps a list item's indent", () => {
    expect(run("  it|em", "bullet")).toBe("  - it|em");
  });

  it("quotes and unquotes lines", () => {
    expect(run("[a\nb]", "quote")).toBe("[> a\n> b]");
    expect(run("[> a\n> b]", "quote")).toBe("[a\nb]");
  });

  it("does not take the line a selection ends at the start of", () => {
    expect(run("[a\n]b", "bullet")).toBe("[- a]\nb");
  });
});

describe("blocks", () => {
  it("inserts a fenced block with the caret inside", () => {
    expect(run("|", "codeBlock")).toBe("```\n|\n```");
    expect(run("text|", "codeBlock")).toBe("text\n\n```\n|\n```");
  });

  it("fences selected lines, and unfences them", () => {
    expect(run("[x = 1\ny = 2]", "codeBlock")).toBe("```\n[x = 1\ny = 2]\n```");
    expect(run("[```\nx = 1\n```]", "codeBlock")).toBe("[x = 1]");
  });

  it("makes a selection within a line inline code", () => {
    expect(run("call [f()] here", "codeBlock")).toBe("call `[f()]` here");
  });

  it("separates a block from its neighbours by blank lines", () => {
    expect(run("above\n|\nbelow", "rule")).toBe("above\n\n---\n\n|below");
    expect(run("above|", "rule")).toBe("above\n\n---\n\n|");
  });

  it("inserts a table with its first header selected", () => {
    const out = run("|", "table");
    expect(out.startsWith("| [Column 1] | Column 2 |\n| ---")).toBe(true);
  });
});
