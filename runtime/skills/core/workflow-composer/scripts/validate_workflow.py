#!/usr/bin/env python3
"""Offline structural validator for MatScope v1/v2 workflow JSON definitions."""
import json
import re
import sys
from pathlib import Path

VALID_KINDS = {
    "agent", "llm", "code", "tool", "http", "template",
    "if_else", "loop", "human_gate", "subworkflow",
}
REF_RE = re.compile(r"\{\{#\s*nodes\.([A-Za-z0-9._:-]+)")


def validate(defn: dict) -> list[str]:
    errors: list[str] = []
    if defn.get("schemaVersion") not in (1, 2):
        errors.append("schemaVersion must be 1 or 2")
    nodes = defn.get("nodes")
    if not isinstance(nodes, list) or not nodes:
        errors.append("nodes must be a non-empty list")
        return errors

    by_id: dict[str, dict] = {}
    for node in nodes:
        nid = node.get("id")
        kind = node.get("kind")
        if not isinstance(nid, str) or not nid:
            errors.append("Every node requires a non-empty string id")
            continue
        if nid in by_id:
            errors.append(f"Duplicate node id: {nid}")
        if kind not in VALID_KINDS:
            errors.append(f"Node {nid} has unsupported kind: {kind}")
        by_id[nid] = node

    # Cycle and dependency check
    indeg = {nid: 0 for nid in by_id}
    children = {nid: [] for nid in by_id}
    for nid, node in by_id.items():
        deps = node.get("dependsOn", [])
        if not isinstance(deps, list):
            errors.append(f"Node {nid} dependsOn must be a list")
            continue
        for dep in deps:
            if dep not in by_id or dep == nid:
                errors.append(f"Node {nid} has invalid dependency: {dep}")
            else:
                indeg[nid] += 1
                children[dep].append(nid)
        when = node.get("when")
        if isinstance(when, dict):
            src = when.get("sourceNode")
            if src not in deps:
                errors.append(f"Node {nid} when.sourceNode '{src}' must be in dependsOn")

    queue = [nid for nid, deg in indeg.items() if deg == 0]
    visited = 0
    while queue:
        cur = queue.pop(0)
        visited += 1
        for nxt in children[cur]:
            indeg[nxt] -= 1
            if indeg[nxt] == 0:
                queue.append(nxt)
    if visited != len(by_id):
        errors.append("Workflow graph contains a dependency cycle")

    # Variable reference check
    for nid, node in by_id.items():
        raw = json.dumps(node)
        for full_ref in REF_RE.findall(raw):
            ref_id = re.split(r"\.(?:outputs|handoff|artifacts|status|selectedBranch)\b", full_ref, maxsplit=1)[0]
            if ref_id not in by_id or ref_id == nid:
                errors.append(f"Node {nid} references unknown or self node '{ref_id}'")
    return errors


def main() -> int:
    if len(sys.argv) != 2:
        print("Usage: validate_workflow.py <workflow.json>", file=sys.stderr)
        return 2
    data = json.loads(Path(sys.argv[1]).read_text(encoding="utf-8"))
    errs = validate(data)
    print(json.dumps({"valid": not errs, "errors": errs}, indent=2))
    return 0 if not errs else 1


if __name__ == "__main__":
    raise SystemExit(main())
