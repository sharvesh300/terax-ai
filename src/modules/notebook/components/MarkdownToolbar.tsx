import {
  CheckListIcon,
  CodeIcon,
  Heading01Icon,
  Heading02Icon,
  Heading03Icon,
  Image01Icon,
  LeftToRightBlockQuoteIcon,
  LeftToRightListBulletIcon,
  LeftToRightListNumberIcon,
  Link01Icon,
  SolidLine01Icon,
  SourceCodeIcon,
  SquareRootSquareIcon,
  Table01Icon,
  TextBoldIcon,
  TextItalicIcon,
  TextStrikethroughIcon,
} from "@hugeicons/core-free-icons";
import { HugeiconsIcon } from "@hugeicons/react";
import { Fragment, type ReactNode } from "react";
import type { MarkdownFormat } from "../lib/markdownFormat";

type IconData = Parameters<typeof HugeiconsIcon>[0]["icon"];

const GROUPS: readonly (readonly {
  format: MarkdownFormat;
  icon: IconData;
  label: string;
}[])[] = [
  [
    { format: "h1", icon: Heading01Icon, label: "Heading 1" },
    { format: "h2", icon: Heading02Icon, label: "Heading 2" },
    { format: "h3", icon: Heading03Icon, label: "Heading 3" },
  ],
  [
    { format: "bold", icon: TextBoldIcon, label: "Bold" },
    { format: "italic", icon: TextItalicIcon, label: "Italic" },
    { format: "strike", icon: TextStrikethroughIcon, label: "Strikethrough" },
    { format: "code", icon: CodeIcon, label: "Inline code" },
    { format: "math", icon: SquareRootSquareIcon, label: "Math" },
  ],
  [
    {
      format: "bullet",
      icon: LeftToRightListBulletIcon,
      label: "Bulleted list",
    },
    {
      format: "numbered",
      icon: LeftToRightListNumberIcon,
      label: "Numbered list",
    },
    { format: "task", icon: CheckListIcon, label: "Task list" },
    { format: "quote", icon: LeftToRightBlockQuoteIcon, label: "Quote" },
  ],
  [
    { format: "codeBlock", icon: SourceCodeIcon, label: "Code block" },
    { format: "link", icon: Link01Icon, label: "Link" },
    { format: "image", icon: Image01Icon, label: "Image" },
    { format: "table", icon: Table01Icon, label: "Table" },
    { format: "rule", icon: SolidLine01Icon, label: "Divider" },
  ],
];

const Divider = () => (
  <span aria-hidden className="mx-0.5 h-4 w-px shrink-0 bg-border" />
);

/** Formatting buttons over a markdown cell's editor. */
export function MarkdownToolbar({
  onFormat,
  trailing,
}: {
  onFormat: (format: MarkdownFormat) => void;
  /** Controls at the right end (the preview toggle). */
  trailing?: ReactNode;
}) {
  return (
    <div
      role="toolbar"
      aria-label="Markdown formatting"
      className="flex flex-wrap items-center gap-0.5 border-border/70 border-b px-1.5 py-1"
    >
      {GROUPS.map((group, i) => (
        <Fragment key={group[0].format}>
          {i > 0 && <Divider />}
          {group.map((b) => (
            <FormatButton
              key={b.format}
              icon={b.icon}
              label={b.label}
              onClick={() => onFormat(b.format)}
            />
          ))}
        </Fragment>
      ))}
      {trailing && <div className="ml-auto flex items-center">{trailing}</div>}
    </div>
  );
}

function FormatButton({
  icon,
  label,
  onClick,
  pressed,
}: {
  icon: IconData;
  label: string;
  onClick: () => void;
  pressed?: boolean;
}) {
  return (
    <button
      type="button"
      title={label}
      aria-label={label}
      aria-pressed={pressed}
      // Keep the editor's focus and selection until the click lands.
      onMouseDown={(e) => {
        e.preventDefault();
        e.stopPropagation();
      }}
      onClick={onClick}
      className="inline-flex size-6 items-center justify-center rounded text-muted-foreground hover:bg-accent hover:text-foreground aria-pressed:bg-accent aria-pressed:text-foreground"
    >
      <HugeiconsIcon icon={icon} size={14} strokeWidth={1.8} />
    </button>
  );
}
