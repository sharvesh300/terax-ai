import { useCallback, useEffect, useMemo, useRef } from "react";
import type { Tab } from "./useTabs";

type Result = {
  explorerRoot: string | null;
  inheritedCwdForNewTab: () => string | undefined;
};

export function useWorkspaceCwd(
  activeTab: Tab | undefined,
  tabs: Tab[],
  home: string | null,
): Result {
  // Remember the last terminal *tab*, not its path: its cwd is read live from
  // `tabs`, so a rename that rewrites the tab's cwd (or the shell reporting a
  // new one) moves the explorer too, even while an editor tab is active.
  const lastTerminalTabId = useRef<number | null>(null);

  useEffect(() => {
    if (activeTab?.kind === "terminal" && activeTab.cwd) {
      lastTerminalTabId.current = activeTab.id;
    }
  }, [activeTab]);

  const lastTerminalCwd = (): string | null => {
    const id = lastTerminalTabId.current;
    if (id === null) return null;
    const tab = tabs.find((t) => t.id === id);
    return tab?.kind === "terminal" && tab.cwd ? tab.cwd : null;
  };

  const explorerRoot = useMemo<string | null>(() => {
    if (activeTab?.kind === "terminal" && activeTab.cwd) return activeTab.cwd;
    const last = lastTerminalCwd();
    if (last) return last;
    const anyTerm = tabs.find((t) => t.kind === "terminal" && t.cwd);
    if (anyTerm?.kind === "terminal" && anyTerm.cwd) return anyTerm.cwd;
    return home;
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [activeTab, tabs, home]);

  const inheritedCwdForNewTab = useCallback((): string | undefined => {
    if (activeTab?.kind === "terminal" && activeTab.cwd) return activeTab.cwd;
    // Editor tabs inherit the last terminal's cwd (or workspace home), not
    // the file's folder — opening a new terminal from a file shouldn't
    // hijack the user's working directory context.
    return lastTerminalCwd() ?? home ?? undefined;
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [activeTab, tabs, home]);

  return { explorerRoot, inheritedCwdForNewTab };
}
