import { type ComponentProps, lazy, Suspense } from "react";
import type PdfViewType from "./PdfView";

const PdfViewInner = lazy(() => import("./PdfView"));

/** The PDF view and pdf.js load with the first PDF opened; until then this
 * shell is all that ships in the editor chunk. */
export function PdfView(props: ComponentProps<typeof PdfViewType>) {
  return (
    <Suspense
      fallback={
        <div className="flex h-full items-center justify-center text-xs text-muted-foreground">
          Loading PDF…
        </div>
      }
    >
      <PdfViewInner {...props} />
    </Suspense>
  );
}
