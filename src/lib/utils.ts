import { clsx, type ClassValue } from "clsx"
import { twMerge } from "tailwind-merge"

export function cn(...inputs: ClassValue[]) {
  return twMerge(clsx(inputs))
}

export function isMarkdownPath(path: string): boolean {
  return /\.(md|markdown|mdx)$/i.test(path)
}

export function isNotebookPath(path: string): boolean {
  return /\.ipynb$/i.test(path)
}

/** Word documents shown in the document view (not the legacy binary .doc). */
export function isDocumentPath(path: string): boolean {
  return /\.(docx|docm|dotx|dotm)$/i.test(path)
}
