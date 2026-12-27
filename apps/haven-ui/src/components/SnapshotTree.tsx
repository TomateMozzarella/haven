import React, { useMemo, useState } from "react";
import { ChevronDown, ChevronRight, FileText, Folder, FolderOpen, History } from "lucide-react";
import type { FileEntry } from "../types";
import { formatBytes, formatDateTime } from "../lib/format";
import type { Dict } from "../lib/i18n";

interface TreeNode {
  name: string;
  fullPath: string;
  isDir: boolean;
  entry?: FileEntry;
  children: Map<string, TreeNode>;
}

function buildTree(files: FileEntry[]): TreeNode {
  const root: TreeNode = { name: "", fullPath: "", isDir: true, children: new Map() };
  for (const f of files) {
    if (f.is_dir) continue;
    const parts = f.path.split("/").filter(Boolean);
    let cur = root;
    for (let i = 0; i < parts.length; i++) {
      const part = parts[i];
      const isLast = i === parts.length - 1;
      const fullPath = cur.fullPath ? `${cur.fullPath}/${part}` : part;
      let next = cur.children.get(part);
      if (!next) {
        next = {
          name: part,
          fullPath,
          isDir: !isLast,
          entry: isLast ? f : undefined,
          children: new Map(),
        };
        cur.children.set(part, next);
      }
      cur = next;
    }
  }
  return root;
}

function collectLeafPaths(node: TreeNode): string[] {
  if (!node.isDir) return [node.fullPath];
  const out: string[] = [];
  for (const child of node.children.values()) {
    out.push(...collectLeafPaths(child));
  }
  return out;
}

export function SnapshotTree({
  files,
  query,
  selectedPaths,
  t,
  onChangeSelected,
  onOpenVersions,
}: {
  files: FileEntry[];
  query: string;
  selectedPaths: string[];
  t: Dict;
  onChangeSelected: (paths: string[]) => void;
  onOpenVersions: (relPath: string) => void;
}) {
  const [expanded, setExpanded] = useState<Set<string>>(() => {
    const init = new Set<string>();
    for (const f of files) {
      const first = f.path.split("/")[0];
      if (first) init.add(first);
    }
    return init;
  });

  const filteredFiles = useMemo(() => {
    const q = query.trim().toLowerCase();
    return files.filter((f) => !f.is_dir && (!q || f.path.toLowerCase().includes(q)));
  }, [files, query]);

  const tree = useMemo(() => buildTree(filteredFiles), [filteredFiles]);
  const selectedSet = useMemo(() => new Set(selectedPaths), [selectedPaths]);

  const toggleExpand = (path: string) => {
    setExpanded((prev) => {
      const next = new Set(prev);
      if (next.has(path)) next.delete(path);
      else next.add(path);
      return next;
    });
  };

  const toggleNodeSelection = (node: TreeNode) => {
    const leaves = collectLeafPaths(node);
    const allSelected = leaves.every((p) => selectedSet.has(p));
    const next = new Set(selectedSet);
    if (allSelected) {
      leaves.forEach((p) => next.delete(p));
    } else {
      leaves.forEach((p) => next.add(p));
    }
    onChangeSelected(Array.from(next));
  };

  const renderNode = (node: TreeNode, depth: number): React.ReactNode => {
    const sortedChildren = Array.from(node.children.values()).sort((a, b) => {
      if (a.isDir !== b.isDir) return a.isDir ? -1 : 1;
      return a.name.localeCompare(b.name);
    });

    const isExpanded = Boolean(query.trim()) || depth === 0 || expanded.has(node.fullPath);
    const leaves = node.isDir ? collectLeafPaths(node) : [node.fullPath];
    const checkedCount = leaves.filter((p) => selectedSet.has(p)).length;
    const isChecked = leaves.length > 0 && checkedCount === leaves.length;

    if (node.fullPath === "") {
      return sortedChildren.map((child) => renderNode(child, 0));
    }

    return (
      <div key={node.fullPath}>
        <div
          style={{ paddingLeft: `${depth * 16 + 8}px` }}
          className="group flex items-center justify-between gap-2 rounded-lg py-1.5 pr-2 text-xs hover:bg-white/5"
        >
          <div className="flex min-w-0 items-center gap-1.5">
            {node.isDir ? (
              <button
                type="button"
                onClick={() => toggleExpand(node.fullPath)}
                aria-label="Toggle folder"
                className="shrink-0 rounded p-0.5 text-[var(--haven-muted)] hover:text-[var(--haven-text)] cursor-pointer"
              >
                {isExpanded ? (
                  <ChevronDown className="h-3.5 w-3.5" />
                ) : (
                  <ChevronRight className="h-3.5 w-3.5" />
                )}
              </button>
            ) : (
              <span className="w-4 shrink-0" />
            )}

            <input
              type="checkbox"
              checked={isChecked}
              onChange={() => toggleNodeSelection(node)}
              className="shrink-0 cursor-pointer accent-[var(--haven-accent)]"
            />

            {node.isDir ? (
              <button
                type="button"
                onClick={() => toggleExpand(node.fullPath)}
                className="flex min-w-0 items-center gap-1.5 font-medium text-[var(--haven-text)] cursor-pointer"
              >
                {isExpanded ? (
                  <FolderOpen className="h-3.5 w-3.5 shrink-0 text-[var(--haven-accent)]" />
                ) : (
                  <Folder className="h-3.5 w-3.5 shrink-0 text-[var(--haven-accent)]" />
                )}
                <span className="truncate">{node.name}</span>
              </button>
            ) : (
              <div className="flex min-w-0 items-center gap-1.5">
                <FileText className="h-3.5 w-3.5 shrink-0 text-[var(--haven-muted)]" />
                <span className="truncate font-mono">{node.name}</span>
              </div>
            )}
          </div>

          {!node.isDir && node.entry && (
            <div className="flex shrink-0 items-center gap-3 text-[11px] text-[var(--haven-muted)]">
              <span className="hidden xl:inline">
                {node.entry.modified_unix > 0
                  ? formatDateTime(new Date(node.entry.modified_unix * 1000).toISOString())
                  : "—"}
              </span>
              <span className="w-16 text-right">{formatBytes(node.entry.size)}</span>
              <button
                type="button"
                onClick={() => onOpenVersions(node.fullPath)}
                title={t.versions}
                className="inline-flex items-center gap-1 rounded-md border border-[var(--haven-border)] px-1.5 py-0.5 text-[10px] font-medium text-[var(--haven-accent)] hover:bg-[var(--haven-accent-soft)] cursor-pointer"
              >
                <History className="h-3 w-3" />
                {t.versions}
              </button>
            </div>
          )}
        </div>
        {node.isDir && isExpanded && sortedChildren.map((child) => renderNode(child, depth + 1))}
      </div>
    );
  };

  if (filteredFiles.length === 0) {
    return <p className="py-10 text-center text-xs text-[var(--haven-muted)]">{t.emptyFolder}</p>;
  }

  return (
    <div className="thin-scroll max-h-[420px] overflow-y-auto space-y-0.5">
      {renderNode(tree, 0)}
    </div>
  );
}
