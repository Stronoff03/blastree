// Turns the JSON report into DOM nodes. Text from the API or the report only
// ever reaches the page through `textContent` and attributes, never as HTML.

import { encodePath } from "./github.js";

export const CATEGORIES = [
  { id: "breaking_api", label: "Breaking API" },
  { id: "behavioral", label: "Behavioral" },
  { id: "structural", label: "Structural" },
  { id: "cosmetic", label: "Cosmetic" },
];

const REASONS = {
  unsupported_language: "not a supported language",
  excluded: "excluded or over the file limit",
  too_large: "too large",
  binary: "binary",
  non_utf8: "not UTF-8",
  node_limit: "too many syntax nodes",
  parse_errors: "too many syntax errors",
};

export function plural(n, noun) {
  return `${n} ${noun}${n === 1 ? "" : "s"}`;
}

/** Non-empty categories in severity order, with their changes. */
export function groupChanges(report) {
  return CATEGORIES.map((category) => ({
    ...category,
    changes: report.changes.filter((change) => change.category === category.id),
  })).filter((group) => group.changes.length > 0);
}

export function statsLine(report) {
  const s = report.stats;
  return (
    `${plural(s.files_changed, "file")} changed, ${s.files_analyzed} analyzed · ` +
    `+${s.lines_added} −${s.lines_deleted} lines`
  );
}

export function noiseLine(report) {
  const s = report.stats;
  const total = s.lines_cosmetic + s.lines_structural + s.lines_semantic;
  if (total === 0) return "";
  return `${s.noise_ratio_percent}% of the changed lines are cosmetic or structural`;
}

/**
 * Where a change is: the head side, or the base side for removals.
 * @returns {{ side: "head" | "base", path: string, start: number, end: number } | null}
 */
export function changeLocation(change) {
  if (change.new_span) {
    return { side: "head", path: change.file_path, ...change.new_span };
  }
  if (change.old_span) {
    return { side: "base", path: change.old_file_path ?? change.file_path, ...change.old_span };
  }
  return null;
}

/** `path:3-5`, or `path:3` for a single line. */
export function locationLabel(path, start, end) {
  return end > start ? `${path}:${start}-${end}` : `${path}:${start}`;
}

/** github.com link to lines of a file at a commit. */
export function blobUrl(pr, sha, path, start, end) {
  const lines = end > start ? `#L${start}-L${end}` : `#L${start}`;
  return (
    `https://github.com/${encodeURIComponent(pr.owner)}/${encodeURIComponent(pr.repo)}` +
    `/blob/${sha}/${encodePath(path)}${lines}`
  );
}

export function evidenceLine(evidence) {
  const line = evidence.new_line ?? evidence.old_line;
  const where = line ? `L${line} ` : "";
  return `${where}${evidence.kind.replaceAll("_", " ")}${evidence.detail ? `: ${evidence.detail}` : ""}`;
}

function element(doc, tag, className, text) {
  const node = doc.createElement(tag);
  if (className) node.className = className;
  if (text !== undefined) node.textContent = text;
  return node;
}

/**
 * Renders a report into `container`, replacing what was there.
 * @param {{ pr: object, headSha: string, mergeBase: string }} context
 */
export function renderReport(container, report, context, doc = container.ownerDocument) {
  container.replaceChildren();
  container.append(element(doc, "p", "stats", statsLine(report)));
  const noise = noiseLine(report);
  if (noise) container.append(element(doc, "p", "stats", noise));

  const groups = groupChanges(report);
  if (groups.length === 0) {
    container.append(element(doc, "p", "empty", "No changes to definitions in the analyzed files."));
  }
  for (const group of groups) {
    const section = element(doc, "details", `group ${group.id}`);
    section.open = group.id !== "cosmetic";
    section.append(element(doc, "summary", "", `${group.label} (${group.changes.length})`));
    const list = element(doc, "ul", "changes");
    for (const change of group.changes) {
      const item = element(doc, "li", "change");
      item.append(element(doc, "div", "summary", change.summary));
      const where = changeLocation(change);
      if (where) {
        const sha = where.side === "head" ? context.headSha : context.mergeBase;
        const link = element(doc, "a", "location", locationLabel(where.path, where.start, where.end));
        link.href = blobUrl(context.pr, sha, where.path, where.start, where.end);
        link.target = "_blank";
        link.rel = "noopener noreferrer";
        item.append(link);
      }
      if (change.old_file_path && change.old_file_path !== change.file_path) {
        item.append(element(doc, "div", "moved", `moved from ${change.old_file_path}`));
      }
      if (change.evidence.length > 0) {
        const evidence = element(doc, "ul", "evidence");
        for (const e of change.evidence) evidence.append(element(doc, "li", "", evidenceLine(e)));
        if (change.evidence_truncated > 0) {
          evidence.append(element(doc, "li", "", `… and ${change.evidence_truncated} more`));
        }
        item.append(evidence);
      }
      list.append(item);
    }
    section.append(list);
    container.append(section);
  }

  if (report.non_ast_files.length > 0) {
    const section = element(doc, "details", "group non-ast");
    section.append(
      element(doc, "summary", "", `Not analyzed on the AST (${report.non_ast_files.length})`),
    );
    const list = element(doc, "ul", "files");
    for (const file of report.non_ast_files) {
      const reason = REASONS[file.reason] ?? file.reason;
      list.append(element(doc, "li", "", `${file.path} — ${reason}`));
    }
    section.append(list);
    container.append(section);
  }

  if (report.warnings.length > 0) {
    const section = element(doc, "details", "group warnings");
    section.append(element(doc, "summary", "", `Warnings (${report.warnings.length})`));
    const list = element(doc, "ul", "files");
    for (const warning of report.warnings) {
      const where = warning.file_path ? `${warning.file_path}: ` : "";
      list.append(element(doc, "li", "", `${where}${warning.message}`));
    }
    section.append(list);
    container.append(section);
  }
}
