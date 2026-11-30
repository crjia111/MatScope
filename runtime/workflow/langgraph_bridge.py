"""MatScope LangGraph workflow scheduler bridge.

LangGraph owns DAG topology validation, StateGraph compilation, dependency
resolution, and SQLite checkpointing per run thread. MatScope's Rust WorkflowHost
owns native OpenCode sessions, model policies, approvals, receipts, and artifacts.
"""
from __future__ import annotations

import argparse
import contextlib
import importlib
import importlib.metadata
import json
import os
from pathlib import Path
import sqlite3
import sys
from typing import Any, TypedDict

PACKAGE_NAME = "langgraph"
UNSUCCESSFUL_STATUSES = {
    "failed",
    "blocked",
    "cancelled",
    "interrupted",
    "timed_out",
    "recovery_required",
}
STATE_DIR: Path | None = None
CHECKPOINT_CONN: sqlite3.Connection | None = None


class BridgeError(Exception):
    pass


class SchedulerState(TypedDict):
    run_id: str
    sequence: int
    capacity: int
    nodes: list[dict[str, Any]]
    statuses: dict[str, str]
    selected_branches: dict[str, str | None]
    ready: list[str]
    blocked: list[str]
    skipped: list[str]


def verify_state_root(state_dir: Path) -> Path:
    """Keep LangGraph's SQLite checkpointer inside the host-owned state root."""
    root = state_dir.absolute()

    def reject_link(path: Path):
        try:
            metadata = path.lstat()
        except FileNotFoundError:
            return
        if path.is_symlink() or getattr(metadata, "st_file_attributes", 0) & 0x400:
            raise BridgeError("LangGraph state cannot contain symbolic links or reparse points")

    for path in (root, *root.parents):
        reject_link(path)
    root.mkdir(parents=True, exist_ok=True)
    for directory, subdirectories, files in os.walk(root, followlinks=False):
        for name in subdirectories + files:
            reject_link(Path(directory) / name)
    return root.resolve(strict=True)


def package_version() -> str:
    return importlib.metadata.version(PACKAGE_NAME)


def boot(state_dir: Path):
    global STATE_DIR, CHECKPOINT_CONN
    STATE_DIR = verify_state_root(state_dir)
    for module_name in (
        "langgraph",
        "langgraph.graph",
        "langgraph.checkpoint.sqlite",
        "langchain_core",
    ):
        importlib.import_module(module_name)
    db_path = STATE_DIR / "langgraph_checkpoints.sqlite"
    CHECKPOINT_CONN = sqlite3.connect(str(db_path), check_same_thread=False)
    CHECKPOINT_CONN.execute("PRAGMA journal_mode=WAL;")
    CHECKPOINT_CONN.execute("PRAGMA busy_timeout=5000;")


def metadata() -> dict[str, Any]:
    version = package_version()
    return {
        "schemaVersion": 1,
        "engine": "langgraph",
        "sourceRevision": version,
        "packageName": PACKAGE_NAME,
        "packageVersion": version,
        "pythonVersion": sys.version.split()[0],
        "wholeSdkImport": True,
    }


def identity() -> dict[str, Any]:
    return {
        "schemaVersion": 1,
        "engine": "langgraph",
        "sourceRevision": package_version(),
    }


def build_compiled_definition_graph(definition: dict[str, Any]):
    """Compile a LangGraph StateGraph from a MatScope WorkflowDefinition."""
    from langgraph.graph import END, START, StateGraph

    nodes = definition.get("nodes")
    if not isinstance(nodes, list) or not nodes:
        raise BridgeError("Workflow definition must contain at least one node")

    seen: dict[str, dict[str, Any]] = {}
    for node in nodes:
        if not isinstance(node, dict):
            raise BridgeError("Invalid workflow node")
        node_id = node.get("id")
        if not isinstance(node_id, str) or not node_id:
            raise BridgeError("Workflow node id must be nonempty")
        if node_id in seen:
            raise BridgeError(f"Duplicate workflow node id: {node_id}")
        kind = node.get("kind")
        if kind == "agent":
            if not isinstance(node.get("expertId"), str) or not node["expertId"].strip():
                raise BridgeError(f"Agent node {node_id} is missing expertId")
            if not isinstance(node.get("goal"), str) or not node["goal"].strip():
                raise BridgeError(f"Agent node {node_id} is missing goal")
        elif kind == "llm":
            if not isinstance(node.get("userPrompt"), str) or not node["userPrompt"].strip():
                raise BridgeError(f"LLM node {node_id} is missing userPrompt")
        elif kind == "code":
            if not node.get("language"):
                raise BridgeError(f"Code node {node_id} is missing language")
            if not (isinstance(node.get("script"), str) and node["script"].strip()) and not (
                isinstance(node.get("scriptPath"), str) and node["scriptPath"].strip()
            ):
                raise BridgeError(f"Code node {node_id} requires script or scriptPath")
        elif kind == "tool":
            if not isinstance(node.get("serverId"), str) or not node["serverId"].strip():
                raise BridgeError(f"Tool node {node_id} is missing serverId")
            if not isinstance(node.get("toolName"), str) or not node["toolName"].strip():
                raise BridgeError(f"Tool node {node_id} is missing toolName")
        elif kind == "http":
            if not isinstance(node.get("url"), str) or not node["url"].strip():
                raise BridgeError(f"HTTP node {node_id} is missing url")
        elif kind == "template":
            tpl = node.get("template")
            if tpl == "join":
                if not isinstance(node.get("dependsOn"), list) or not node["dependsOn"]:
                    raise BridgeError(f"Join node {node_id} requires dependencies")
            elif tpl in {"jinja", "json_extract"}:
                if not isinstance(node.get("source"), str) or not node["source"].strip():
                    raise BridgeError(f"Template node {node_id} requires source")
            else:
                raise BridgeError(f"Unsupported template kind on node {node_id}")
        elif kind == "if_else":
            if not isinstance(node.get("branches"), list) or not node["branches"]:
                raise BridgeError(f"If/Else node {node_id} requires branches")
            if not isinstance(node.get("defaultBranchId"), str) or not node["defaultBranchId"].strip():
                raise BridgeError(f"If/Else node {node_id} requires defaultBranchId")
        elif kind == "loop":
            if node.get("mode") not in {"for_each", "while"}:
                raise BridgeError(f"Loop node {node_id} has invalid mode")
            if not isinstance(node.get("bodyNodes"), list) or not node["bodyNodes"]:
                raise BridgeError(f"Loop node {node_id} requires bodyNodes")
        elif kind == "human_gate":
            if not isinstance(node.get("prompt"), str) or not node["prompt"].strip():
                raise BridgeError(f"Human gate node {node_id} requires prompt")
        elif kind == "subworkflow":
            if not isinstance(node.get("workflowId"), str) or not node["workflowId"].strip():
                raise BridgeError(f"Subworkflow node {node_id} requires workflowId")
        else:
            raise BridgeError(f"Unsupported node kind on {node_id}")
        seen[node_id] = node

    # Validate dependency existence, no self-loops, and acyclic DAG order.
    indegree: dict[str, int] = {nid: 0 for nid in seen}
    children: dict[str, list[str]] = {nid: [] for nid in seen}
    for nid, node in seen.items():
        deps = node.get("dependsOn", [])
        if not isinstance(deps, list):
            raise BridgeError(f"Invalid dependsOn list on node {nid}")
        dep_seen: set[str] = set()
        for dep in deps:
            if not isinstance(dep, str) or dep not in seen or dep == nid or dep in dep_seen:
                raise BridgeError(f"Invalid dependency {dep!r} on node {nid}")
            dep_seen.add(dep)
            indegree[nid] += 1
            children[dep].append(nid)

    queue = [nid for nid, deg in indegree.items() if deg == 0]
    visited = 0
    while queue:
        current = queue.pop(0)
        visited += 1
        for child in children[current]:
            indegree[child] -= 1
            if indegree[child] == 0:
                queue.append(child)
    if visited != len(seen):
        raise BridgeError("Workflow dependencies contain a cycle")

    builder = StateGraph(dict)

    def make_noop(nid: str):
        def _step(state: dict[str, Any]) -> dict[str, Any]:
            return state
        _step.__name__ = f"node_{nid}"
        return _step

    for nid in seen:
        builder.add_node(nid, make_noop(nid))
    for nid, node in seen.items():
        deps = node.get("dependsOn", [])
        if not deps:
            builder.add_edge(START, nid)
        else:
            for dep in deps:
                builder.add_edge(dep, nid)
        if not children[nid]:
            builder.add_edge(nid, END)

    return builder.compile()


def validate_definition(value: dict[str, Any]) -> dict[str, Any]:
    definition = value["definition"]
    try:
        build_compiled_definition_graph(definition)
        return {**metadata(), "valid": True, "errors": [], "warnings": []}
    except BridgeError as error:
        return {**metadata(), "valid": False, "errors": [str(error)], "warnings": []}


def evaluate_scheduler_step(state: SchedulerState) -> dict[str, Any]:
    statuses = state["statuses"]
    selected_branches = state.get("selected_branches", {})
    capacity = state["capacity"]
    blocked: list[str] = []
    skipped: list[str] = []
    ready: list[str] = []

    for entry in state["nodes"]:
        node = entry["node"]
        node_id = node["id"]
        if entry["status"] != "queued":
            continue
        when = node.get("when")
        if isinstance(when, dict):
            src = when.get("sourceNode")
            branch_id = when.get("branchId")
            src_status = statuses.get(src)
            if src_status == "skipped":
                skipped.append(node_id)
                continue
            if src_status == "complete" and selected_branches.get(src) != branch_id:
                skipped.append(node_id)
                continue

        deps = node.get("dependsOn", [])
        if any(statuses.get(dep) in UNSUCCESSFUL_STATUSES for dep in deps):
            blocked.append(node_id)
            continue

        any_settled = (
            node.get("kind") == "template"
            and node.get("template") == "join"
            and node.get("joinMode") == "any_settled"
        )
        if any(statuses.get(dep) == "skipped" for dep in deps):
            if not any_settled:
                skipped.append(node_id)
                continue
            if all(statuses.get(dep) in {"complete", "skipped"} for dep in deps):
                if not any(statuses.get(dep) == "complete" for dep in deps):
                    skipped.append(node_id)
                elif len(ready) < capacity:
                    ready.append(node_id)
            continue

        if all(statuses.get(dep) == "complete" for dep in deps):
            if len(ready) < capacity:
                ready.append(node_id)

    return {"ready": ready, "blocked": blocked, "skipped": skipped}


def decide(snapshot: dict[str, Any], capacity: int) -> dict[str, Any]:
    from langgraph.checkpoint.sqlite import SqliteSaver
    from langgraph.graph import END, START, StateGraph

    if CHECKPOINT_CONN is None:
        raise BridgeError("LangGraph checkpoint database is not initialized")

    checkpointer = SqliteSaver(CHECKPOINT_CONN)
    builder = StateGraph(SchedulerState)
    builder.add_node("evaluate_frontier", evaluate_scheduler_step)
    builder.add_edge(START, "evaluate_frontier")
    builder.add_edge("evaluate_frontier", END)
    graph = builder.compile(checkpointer=checkpointer)

    statuses = {
        entry["node"]["id"]: entry["status"]
        for entry in snapshot["nodes"]
    }
    selected_branches = {
        entry["node"]["id"]: (entry.get("attempts") or [{}])[-1].get("selectedBranch")
        for entry in snapshot["nodes"]
    }
    initial: SchedulerState = {
        "run_id": snapshot["runId"],
        "sequence": int(snapshot.get("sequence", 0)),
        "capacity": capacity,
        "nodes": snapshot["nodes"],
        "statuses": statuses,
        "selected_branches": selected_branches,
        "ready": [],
        "blocked": [],
        "skipped": [],
    }
    result = graph.invoke(
        initial,
        config={"configurable": {"thread_id": snapshot["runId"]}},
    )
    return {
        **identity(),
        "ready": list(result["ready"]),
        "blocked": list(result["blocked"]),
        "skipped": list(result.get("skipped", [])),
    }


def request(value: Any) -> dict[str, Any]:
    if not isinstance(value, dict) or value.get("schemaVersion") != 1:
        raise BridgeError("Invalid LangGraph bridge request")
    operation = value.get("operation")
    if operation == "health":
        return {**metadata(), "ready": [], "blocked": [], "skipped": []}
    if operation == "validateDefinition":
        payload = value.get("input")
        if not isinstance(payload, dict):
            raise BridgeError("Invalid LangGraph validation input")
        definition = payload.get("definition")
        if not isinstance(definition, dict) or definition.get("schemaVersion") not in {1, 2} or not isinstance(definition.get("nodes"), list):
            raise BridgeError("Invalid MatScope workflow definition")
        if not isinstance(payload.get("workspacePath"), str):
            raise BridgeError("Invalid MatScope workspace")
        return validate_definition(payload)
    if operation != "ready":
        raise BridgeError("Unsupported LangGraph bridge operation")
    capacity = value.get("capacity")
    snapshot = value.get("snapshot")
    if type(capacity) is not int or not 0 <= capacity <= 64:
        raise BridgeError("Invalid LangGraph dispatch capacity")
    if not isinstance(snapshot, dict) or snapshot.get("schemaVersion") != 1 or not isinstance(snapshot.get("nodes"), list) or len(snapshot["nodes"]) > 64:
        raise BridgeError("Invalid LangGraph workflow snapshot")
    if not isinstance(snapshot.get("runId"), str) or not snapshot["runId"]:
        raise BridgeError("Missing workflow run identity")
    if snapshot.get("control") != "running" or snapshot.get("status") in {"recovery_required", "cancelled", "complete", "failed"} or capacity == 0:
        return {**identity(), "ready": [], "blocked": [], "skipped": []}
    return decide(snapshot, capacity)


def serve():
    for line in sys.stdin:
        if not line.strip():
            continue
        try:
            if len(line) > 4_000_000:
                raise BridgeError("LangGraph request is too large")
            with contextlib.redirect_stdout(sys.stderr):
                result = request(json.loads(line))
        except (BridgeError, json.JSONDecodeError) as error:
            result = {**identity(), "error": str(error)}
        except Exception as error:
            result = {**identity(), "error": f"LangGraph scheduler error: {error}"}
        print(json.dumps(result, ensure_ascii=False), flush=True)


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("--state-dir", type=Path, required=True)
    args = parser.parse_args()
    try:
        with contextlib.redirect_stdout(sys.stderr):
            boot(args.state_dir)
        serve()
    except Exception:
        import traceback
        traceback.print_exc(file=sys.stderr)
        raise SystemExit(1)
