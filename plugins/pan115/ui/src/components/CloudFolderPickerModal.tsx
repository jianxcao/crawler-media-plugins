import { useCallback, useEffect, useRef, useState } from "react";
import type { PluginHostSDK } from "@crawler-media/plugin-ui-sdk";

import { createCloudDir, listCloud } from "../api";
import {
  ChevronDownIcon,
  ChevronRightIcon,
  FolderIcon,
  FolderPlusIcon,
  RefreshIcon,
} from "../icons";
import { Modal } from "./Modal";
import { Tooltip } from "./Tooltip";

export interface SelectedCloudFolder {
  cid: string;
  path: string;
  name: string;
}

interface TreeNode extends SelectedCloudFolder {
  loaded: boolean;
  loading: boolean;
  expanded: boolean;
  children: TreeNode[];
}

interface CloudFolderPickerModalProps {
  open: boolean;
  host: PluginHostSDK;
  title: string;
  description?: string;
  confirmLabel?: string;
  excludeIds?: string[];
  initialCid?: string;
  onClose: () => void;
  onConfirm: (target: SelectedCloudFolder) => Promise<void> | void;
}

function makeRootNode(): TreeNode {
  return {
    cid: "0",
    path: "/",
    name: "/ (根目录)",
    loaded: false,
    loading: false,
    expanded: true,
    children: [],
  };
}

function updateNode(
  node: TreeNode,
  targetCid: string,
  fn: (n: TreeNode) => TreeNode,
): TreeNode {
  if (node.cid === targetCid) {
    return fn(node);
  }
  if (node.children.length === 0) return node;
  let changed = false;
  const nextChildren = node.children.map((child) => {
    const updated = updateNode(child, targetCid, fn);
    if (updated !== child) changed = true;
    return updated;
  });
  return changed ? { ...node, children: nextChildren } : node;
}

function findNode(node: TreeNode, targetCid: string): TreeNode | null {
  if (node.cid === targetCid) return node;
  for (const child of node.children) {
    const hit = findNode(child, targetCid);
    if (hit) return hit;
  }
  return null;
}

export function CloudFolderPickerModal({
  open,
  host,
  title,
  description,
  confirmLabel = "确定",
  excludeIds = [],
  initialCid = "0",
  onClose,
  onConfirm,
}: CloudFolderPickerModalProps) {
  const [root, setRoot] = useState<TreeNode>(() => makeRootNode());
  const [selected, setSelected] = useState<SelectedCloudFolder>({
    cid: "0",
    path: "/",
    name: "/ (根目录)",
  });
  const [error, setError] = useState<string | null>(null);
  const [submitting, setSubmitting] = useState(false);

  const [newFolderName, setNewFolderName] = useState("");
  const [creating, setCreating] = useState(false);
  const seqRef = useRef(0);
  const excludeSet = new Set(excludeIds);

  const fetchChildren = useCallback(
    async (cid: string, path: string, force = false) => {
      const seq = seqRef.current;
      setRoot((prev) => updateNode(prev, cid, (n) => ({ ...n, loading: true })));
      setError(null);
      try {
        const res = await listCloud(host, cid, path, { force });
        if (seq !== seqRef.current) return;
        const dirs = res.items.filter((it) => it.is_dir);
        const children: TreeNode[] = dirs.map((d) => ({
          cid: d.file_id,
          path: d.path || (path === "/" ? `/${d.name}` : `${path}/${d.name}`),
          name: d.name,
          loaded: false,
          loading: false,
          expanded: false,
          children: [],
        }));
        setRoot((prev) =>
          updateNode(prev, cid, (n) => ({
            ...n,
            loaded: true,
            loading: false,
            expanded: true,
            children,
          })),
        );
      } catch (err) {
        if (seq !== seqRef.current) return;
        setRoot((prev) => updateNode(prev, cid, (n) => ({ ...n, loading: false })));
        setError((err as Error).message || "读取云盘目录失败");
      }
    },
    [host],
  );

  useEffect(() => {
    if (!open) return;
    seqRef.current += 1;
    const fresh = makeRootNode();
    setRoot(fresh);
    setSelected({ cid: "0", path: "/", name: "/ (根目录)" });
    setNewFolderName("");
    setError(null);
    void fetchChildren("0", "/", false);
    if (initialCid && initialCid !== "0") {
      // keep root expanded; user can browse down
    }
  }, [open, initialCid, fetchChildren]);

  const toggleExpand = (node: TreeNode) => {
    if (node.expanded) {
      setRoot((prev) => updateNode(prev, node.cid, (n) => ({ ...n, expanded: false })));
      return;
    }
    if (!node.loaded) {
      void fetchChildren(node.cid, node.path, false);
    } else {
      setRoot((prev) => updateNode(prev, node.cid, (n) => ({ ...n, expanded: true })));
    }
  };

  const handleRefreshSelected = () => {
    void fetchChildren(selected.cid, selected.path, true);
  };

  const handleCreateSubfolder = async () => {
    const trimmed = newFolderName.trim();
    if (!trimmed) return;
    setCreating(true);
    setError(null);
    try {
      const fullPath = selected.path === "/" ? `/${trimmed}` : `${selected.path}/${trimmed}`;
      const res = await createCloudDir(host, fullPath, selected.cid);
      setNewFolderName("");
      await fetchChildren(selected.cid, selected.path, true);
      if (res.cid) {
        setSelected({ cid: res.cid, path: fullPath, name: trimmed });
      }
    } catch (err) {
      setError((err as Error).message || "新建文件夹失败");
    } finally {
      setCreating(false);
    }
  };

  const handleConfirm = async () => {
    if (excludeSet.has(selected.cid)) {
      setError("不能移动到自身或被排除的目录中");
      return;
    }
    setSubmitting(true);
    setError(null);
    try {
      await onConfirm(selected);
    } catch (err) {
      setError((err as Error).message || "操作失败");
    } finally {
      setSubmitting(false);
    }
  };

  const renderNode = (node: TreeNode, depth: number, ancestorExcluded: boolean) => {
    const isExcluded = ancestorExcluded || excludeSet.has(node.cid);
    const isSelected = selected.cid === node.cid;
    const hasKnownEmpty = node.loaded && node.children.length === 0;
    return (
      <div key={node.cid}>
        <div
          className="cm-p115-tree__row"
          data-selected={isSelected ? "true" : "false"}
          data-disabled={isExcluded ? "true" : "false"}
          style={{ paddingLeft: 10 + depth * 18 }}
          onClick={() => {
            if (!isExcluded) {
              setSelected({ cid: node.cid, path: node.path, name: node.name });
            }
          }}
          onDoubleClick={() => {
            if (!isExcluded) toggleExpand(node);
          }}
        >
          <button
            type="button"
            className="cm-p115-tree__toggle"
            aria-label={node.expanded ? "收起子目录" : "展开子目录"}
            disabled={hasKnownEmpty}
            onClick={(e) => {
              e.stopPropagation();
              if (!hasKnownEmpty) toggleExpand(node);
            }}
          >
            {hasKnownEmpty ? (
              <span style={{ width: 14, display: "inline-block" }} />
            ) : node.expanded ? (
              <ChevronDownIcon width={14} height={14} />
            ) : (
              <ChevronRightIcon width={14} height={14} />
            )}
          </button>
          <FolderIcon width={15} height={15} className="cm-p115-file-icon--dir" />
          <span className="cm-p115-tree__label">{node.name}</span>
          {node.loading ? <span className="cm-p115-faint">加载中...</span> : null}
          {isExcluded ? <span className="cm-p115-faint">不可选</span> : null}
        </div>
        {node.expanded && node.children.length > 0 ? (
          <div>{node.children.map((ch) => renderNode(ch, depth + 1, isExcluded))}</div>
        ) : null}
      </div>
    );
  };

  const selectedNode = findNode(root, selected.cid);

  return (
    <Modal
      open={open}
      wide
      title={title}
      description={description ?? "点选目标文件夹，点击箭头或双击展开子目录。"}
      onClose={onClose}
      footer={
        <div className="cm-p115-between" style={{ width: "100%" }}>
          <div className="cm-p115-row" style={{ minWidth: 0, flex: 1 }}>
            <span className="cm-p115-faint">已选：</span>
            <span className="cm-p115-path-chip" style={{ maxWidth: "100%", overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap" }}>
              {selected.path}
            </span>
          </div>
          <div className="cm-p115-row">
            <button type="button" className="cm-p115-btn" onClick={onClose}>
              取消
            </button>
            <button
              type="button"
              className="cm-p115-btn cm-p115-btn--primary"
              disabled={submitting || excludeSet.has(selected.cid)}
              onClick={() => void handleConfirm()}
            >
              {submitting ? "处理中..." : confirmLabel}
            </button>
          </div>
        </div>
      }
    >
      {error ? (
        <div className="cm-p115-banner" data-tone="danger">
          <span>{error}</span>
        </div>
      ) : null}

      <div className="cm-p115-between">
        <span className="cm-p115-faint">
          当前目录：{selected.path}
          {selectedNode?.loading ? "（刷新中）" : ""}
        </span>
        <Tooltip content="强制刷新当前选中目录的子文件夹">
          <button
            type="button"
            className="cm-p115-btn cm-p115-btn--sm cm-p115-btn--ghost"
            onClick={handleRefreshSelected}
          >
            <RefreshIcon width={13} height={13} />
            刷新目录
          </button>
        </Tooltip>
      </div>

      <div className="cm-p115-tree" role="tree" aria-label="云盘目录树">
        {renderNode(root, 0, false)}
      </div>

      <form
        className="cm-p115-row"
        style={{ flexWrap: "nowrap" }}
        onSubmit={(e) => {
          e.preventDefault();
          void handleCreateSubfolder();
        }}
      >
        <input
          className="cm-p115-input"
          value={newFolderName}
          onChange={(e) => setNewFolderName(e.target.value)}
          placeholder={`在 ${selected.path} 下新建文件夹...`}
        />
        <button
          type="submit"
          className="cm-p115-btn cm-p115-btn--sm"
          disabled={creating || !newFolderName.trim()}
        >
          <FolderPlusIcon width={14} height={14} />
          {creating ? "创建中..." : "新建"}
        </button>
      </form>
    </Modal>
  );
}
