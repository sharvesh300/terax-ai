import { lazy, Suspense } from "react";
import type { ComponentProps } from "react";
import type { DocumentStack as DocumentStackType } from "@/modules/document/DocumentStack";

const DocumentStackInner = lazy(() =>
  import("@/modules/document/DocumentStack").then((m) => ({
    default: m.DocumentStack,
  })),
);

type Props = ComponentProps<typeof DocumentStackType>;

/** The document view loads on the first live Word tab; until then it costs
 * nothing beyond this shell. */
export function DocumentStack(props: Props) {
  if (!props.tabs.some((tab) => tab.kind === "document" && !tab.cold))
    return null;
  return (
    <Suspense fallback={null}>
      <DocumentStackInner {...props} />
    </Suspense>
  );
}
