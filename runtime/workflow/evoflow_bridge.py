"""MatScope adapter for the complete, externally installed EvoFlow harness SDK.

EvoFlow owns definition validation, persistence, revisions, dependency resolution,
and claims. MatScope owns native worker admission, approvals, receipts, and artifacts.
The original SDK source is imported without AST extraction or module replacements.
"""
from __future__ import annotations

import argparse
import asyncio
import contextlib
import copy
import hashlib
import importlib
import importlib.metadata
import json
import os
from pathlib import Path
import sys
from typing import Any
import uuid

REVISION = "394cf42e52d1ddb4e5ee2c2b9a57057068e0dd0c"
VERSION = "1.3.56"
SOURCE: Path
ACTIVE: dict[str, Any] | None = None


class BridgeError(Exception):
    pass


def verify_state_root(state_dir: Path) -> Path:
    """Keep EvoFlow's SQLite and backup writers inside the host-owned state root."""
    root = state_dir.absolute()
    def reject_link(path: Path):
        try:
            metadata = path.lstat()
        except FileNotFoundError:
            return
        if path.is_symlink() or getattr(metadata, "st_file_attributes", 0) & 0x400:
            raise BridgeError("EvoFlow state cannot contain symbolic links or reparse points")
    for path in (root, *root.parents):
        reject_link(path)
    root.mkdir(parents=True, exist_ok=True)
    for directory, subdirectories, files in os.walk(root, followlinks=False):
        for name in subdirectories + files:
            reject_link(Path(directory) / name)
    return root.resolve(strict=True)


def verify_source(source_dir: Path):
    manifest = json.loads((Path(__file__).parent / "evoflow-source-manifest.json").read_text(encoding="utf-8"))
    if manifest.get("sourceRevision") != REVISION or manifest.get("wholePackage") is not True:
        raise BridgeError("Invalid complete EvoFlow SDK source manifest")
    root = source_dir.resolve(strict=True)
    expected = set()
    for record in manifest["files"]:
        path = root / record["path"]
        if not path.is_file() or path.is_symlink() or not path.resolve().is_relative_to(root):
            raise BridgeError("The EvoFlow SDK cache contains an invalid source path")
        for part in (path, *path.parents):
            if part == root.parent:
                break
            if getattr(part.stat(follow_symlinks=False), "st_file_attributes", 0) & 0x400:
                raise BridgeError("The EvoFlow SDK cache contains a reparse point")
        data = path.read_bytes()
        if len(data) != record["size"] or hashlib.sha256(data).hexdigest() != record["sha256"]:
            raise BridgeError("The EvoFlow SDK source does not match the pinned revision")
        expected.add(record["path"])
    actual = {
        path.relative_to(root).as_posix()
        for path in (root / "backend/packages/harness").rglob("*")
        if path.is_file() and "__pycache__" not in path.parts and path.suffix != ".pyc"
    }
    if actual != expected - {"LICENSE", "backend/uv.lock"}:
        raise BridgeError("The EvoFlow SDK package contains unverified files")


def boot(source_dir: Path, state_dir: Path):
    global SOURCE
    verify_source(source_dir)
    SOURCE = (source_dir.resolve(strict=True) / "backend/packages/harness/evoflow").resolve(strict=True)
    os.environ["EVOFLOW_HOME"] = str(verify_state_root(state_dir))
    os.environ["EVOFLOW_TASK_MEMORY_ENABLED"] = "0"
    if importlib.metadata.version("evoflow-harness") != VERSION:
        raise BridgeError("The installed EvoFlow SDK does not match the pinned version")
    modules = [
        "evoflow.admin.apps", "evoflow.persistence.app_repositories",
        "evoflow.collab.storage", "evoflow.collab.workflow_runtime",
        "evoflow.collab.workflow_scheduler", "evoflow.collab.execution_kernel",
        "evoflow.collab.step_runner", "evoflow.collab.subtask_outcome",
        "evoflow.tools.builtins.supervisor.execution",
        "evoflow.tools.builtins.collab_bridge",
        "evoflow.collab.dispatch_authorized_execution",
    ]
    for name in modules:
        module = importlib.import_module(name)
        if not Path(module.__file__).resolve().is_relative_to(SOURCE):
            raise BridgeError("An EvoFlow SDK module was loaded outside the pinned source")
    from evoflow.tools.builtins.collab_bridge import register_task_tool_delegate
    from evoflow.collab.dispatch_authorized_execution import gateway_tool_runtime
    gateway_tool_runtime(None)
    register_task_tool_delegate(native_delegate)


def metadata():
    return {
        "schemaVersion": 1, "engine": "evoflow", "sourceRevision": REVISION,
        "packageName": "evoflow-harness", "packageVersion": VERSION,
        "pythonVersion": sys.version.split()[0], "wholeSdkImport": True,
    }


def identity():
    return {"schemaVersion": 1, "engine": "evoflow", "sourceRevision": REVISION}


def worker_code(expert_id: str):
    return "matscope-expert-" + hashlib.sha256(expert_id.encode()).hexdigest()[:16]


def register_native_worker(expert_id: str):
    from evoflow.config.agents_config import save_agent_config
    code = worker_code(expert_id)
    save_agent_config(code, {
        "agent_code": code, "agent_name": code, "agent_type": "subagent",
        "description": "MatScope native expert execution adapter",
        "system_prompt": "The MatScope host executes this expert through its native callback and approval policy.",
        "tools": [], "mcp_servers": [], "skills": [],
    })
    return code


def sdk_definition(definition: dict[str, Any], workspace: str, scope: str):
    from evoflow.collab.app_canvas import canvas_from_steps
    steps = []
    for node in definition["nodes"]:
        goal = node.get("goal") or node.get("userPrompt") or node.get("prompt") or f"Execute {node.get('kind', 'step')} step {node['id']}."
        step = {
            "ref": node["id"], "name": node["id"],
            "goal": goal,
            "depends_on": node.get("dependsOn", []),
        }
        if node["kind"] == "agent":
            step["assigned_agent"] = register_native_worker(node["expertId"])
        else:
            deps = node.get("dependsOn", [])
            tpl = "\n\n".join("{{steps." + dep + ".summary}}" for dep in deps) if deps else goal
            step.update(executor="template", template=tpl)
        steps.append(step)
    dependents = {dep for step in steps for dep in step["depends_on"]}
    leaves = [step["ref"] for step in steps if step["ref"] not in dependents]
    canvas = canvas_from_steps(steps)
    positions = (definition.get("canvas") or {}).get("positions", {})
    for node in canvas["nodes"]:
        position = positions.get(node["nodeId"])
        if position is not None:
            node["position"] = {"x": position["x"], "y": position["y"]}
    return {
        "name": definition["title"], "description": definition["goal"],
        "goal_template": definition["goal"], "steps": steps,
        "parameters": [], "execution_mode": "workflow", "auto_run": False,
        "project_path": workspace if scope == "project" else "", "tags": ["matscope", scope],
        "answer_from_ref": leaves[0] if len(leaves) == 1 else "",
        "canvas": canvas,
    }


def restore_version_backup(path: Path):
    from evoflow.persistence import app_repositories, db
    data = json.loads(path.read_text(encoding="utf-8"))
    if data.get("schemaVersion") != 1 or not isinstance(data.get("appId"), str) or not isinstance(data.get("revisions"), list):
        raise BridgeError("Invalid durable EvoFlow revision backup")
    app_id = data["appId"]
    for record in data["revisions"]:
        version = record["version"]
        existing = app_repositories.load_revision(app_id, version)
        if existing is not None:
            if existing["snapshot"] != record["snapshot"]:
                raise BridgeError("An immutable EvoFlow revision conflicts with its durable backup")
            continue
        app_repositories.save_revision(app_id, version, record["snapshot"], note=record["note"])
        # The official save_revision API stamps the current time. Preserve the
        # original immutable timestamp after recovering its official snapshot.
        conn = db.get_db()
        conn.execute("UPDATE evoflow_app_revisions SET created_at = ? WHERE app_id = ? AND version = ?", (record["created_at"], app_id, version))
        conn.commit()
    path.unlink()


def recover_version_backups():
    directory = Path(os.environ["EVOFLOW_HOME"]) / "bridge-version-backup"
    if directory.exists():
        for path in sorted(directory.glob("*.json")):
            restore_version_backup(path)


def preserve_revisions(app_id: str, mutation):
    from evoflow.persistence import app_repositories
    records = [app_repositories.load_revision(app_id, row["version"]) for row in app_repositories.list_revisions(app_id, limit=-1)]
    directory = Path(os.environ["EVOFLOW_HOME"]) / "bridge-version-backup"
    directory.mkdir(parents=True, exist_ok=True)
    path = directory / (hashlib.sha256(app_id.encode()).hexdigest() + ".json")
    temporary = path.with_suffix(".tmp-" + str(os.getpid()))
    with temporary.open("w", encoding="utf-8", newline="\n") as stream:
        json.dump({"schemaVersion": 1, "appId": app_id, "revisions": records}, stream)
        stream.flush()
        os.fsync(stream.fileno())
    os.replace(temporary, path)
    try:
        return mutation()
    finally:
        restore_version_backup(path)


def save_definition(value: dict[str, Any]):
    from evoflow.admin.apps import create_app, update_app, publish_app
    recover_version_backups()
    document = sdk_definition(value["definition"], value["workspacePath"], value["libraryScope"])
    app_id = value.get("appId")
    if app_id:
        preserve_revisions(app_id, lambda: update_app(app_id, document))
    else:
        created = create_app(
            name=document["name"], description=document["description"],
            goal_template=document["goal_template"], steps=document["steps"],
            parameters=[], execution_mode="workflow", auto_run=False,
            source="matscope", tags=document["tags"], project_path=document["project_path"], canvas=document["canvas"],
            plan={"steps": document["steps"], "answer_from_ref": document["answer_from_ref"]},
        )
        app_id = created["appId"]
    preserve_revisions(app_id, lambda: publish_app(app_id))
    return {**identity(), "appId": app_id}


def validate_definition(value: dict[str, Any]):
    from evoflow.collab.app_generator import generate_app_from_plan
    from evoflow.collab.workflow_validator import validate_app_definition
    document = sdk_definition(value["definition"], value["workspacePath"], "project")
    generated = generate_app_from_plan(
        name=document["name"], goal=document["goal_template"],
        steps=document["steps"], auto_extract=False,
    )
    generated["canvas"] = document["canvas"]
    result = validate_app_definition(generated)
    return {**metadata(), "valid": bool(result["valid"]),
            "errors": result.get("errors", []), "warnings": result.get("warnings", [])}


def project_snapshot(snapshot: dict[str, Any]):
    from evoflow.collab.storage import create_empty_project, create_empty_task
    task_id = "matscope-" + uuid.uuid4().hex
    project = create_empty_project("MatScope native run", main_task_id=task_id)
    task = create_empty_task("MatScope native run")
    task.update(id=task_id, source_app_id="matscope-native", execution_authorized=True,
                status="executing", project_path=snapshot.get("workspacePath", ""),
                run_mode="unattended", subtasks=[])
    statuses = {
        "queued": "pending", "preparing": "executing", "dispatching": "executing",
        "running": "executing", "awaiting_approval": "executing", "complete": "completed",
        "skipped": "cancelled", "failed": "failed", "cancelled": "cancelled", "blocked": "blocked",
        "recovery_required": "executing", "cancelling": "executing", "interrupted": "blocked",
    }
    raw_statuses = {n["node"]["id"]: n["status"] for n in snapshot["nodes"]}
    for node in snapshot["nodes"]:
        definition = node["node"]
        status = statuses.get(node["status"], node["status"])
        if node.get("nativeLeaseActive"):
            status = "executing"
        expert = definition.get("expertId", "matscope-native-join")
        deps = list(definition.get("dependsOn", []))
        if definition.get("kind") == "template" and definition.get("template") == "join" and definition.get("joinMode") == "any_settled":
            kept = [d for d in deps if raw_statuses.get(d) != "skipped"]
            if kept:
                deps = kept
        row = {
            "id": definition["id"], "ref": definition["id"], "name": definition["id"],
            "description": definition.get("goal") or definition.get("userPrompt") or definition.get("prompt") or "Deterministic workflow step.",
            "status": status, "assigned_to": register_native_worker(expert),
            "worker_profile": {"depends_on": deps},
            "project_path": snapshot.get("workspacePath", ""),
        }
        attempts = node.get("attempts", [])
        attempt = attempts[-1] if attempts else None
        if status == "completed" and isinstance(attempt, dict) and attempt.get("status") == "complete":
            handoff = attempt.get("handoff")
            if definition["kind"] != "agent" or isinstance(handoff, dict) and handoff.get("status") == "complete":
                stamp = attempt.get("updatedAt")
                if isinstance(stamp, int) and stamp > 0:
                    row.update(outcome_reported_at=str(stamp), task_report="Verified MatScope native outcome.")
        task["subtasks"].append(row)
    project["tasks"] = [task]
    return project, task


async def native_delegate(**kwargs):
    if ACTIVE is None:
        return "Error: MatScope native execution admission is unavailable."
    if kwargs.get("collab_task_id") != ACTIVE.get("task_id"):
        return "Error: MatScope native execution task identity does not match this request."
    if len(ACTIVE["ready"]) >= ACTIVE["capacity"]:
        return "Error: MatScope native execution capacity is exhausted."
    ACTIVE["ready"].append(kwargs["collab_subtask_id"])
    return "Task Detached. MatScope owns the durable native execution lease."


def compute_skipped(snapshot: dict[str, Any]) -> list[str]:
    statuses = {n["node"]["id"]: n["status"] for n in snapshot["nodes"]}
    selected_branches = {
        n["node"]["id"]: (n.get("attempts") or [{}])[-1].get("selectedBranch")
        for n in snapshot["nodes"]
    }
    skipped = []
    for entry in snapshot["nodes"]:
        if entry["status"] != "queued":
            continue
        node = entry["node"]
        nid = node["id"]
        when = node.get("when")
        if isinstance(when, dict):
            src = when.get("sourceNode")
            branch_id = when.get("branchId")
            src_status = statuses.get(src)
            if src_status == "skipped" or (src_status == "complete" and selected_branches.get(src) != branch_id):
                skipped.append(nid)
                continue
        deps = node.get("dependsOn", [])
        any_settled = node.get("kind") == "template" and node.get("template") == "join" and node.get("joinMode") == "any_settled"
        if any(statuses.get(dep) == "skipped" for dep in deps):
            if not any_settled:
                skipped.append(nid)
            elif all(statuses.get(dep) in {"complete", "skipped"} for dep in deps) and not any(statuses.get(dep) == "complete" for dep in deps):
                skipped.append(nid)
    return skipped


async def decide(snapshot: dict[str, Any], capacity: int):
    global ACTIVE
    from evoflow.collab.storage import get_project_storage, find_main_task
    from evoflow.collab.workflow_runtime import continue_after_step
    from evoflow.tools.builtins.supervisor.dependency import _resolve_subtasks_for_start_execution
    skipped = compute_skipped(snapshot)
    skipped_set = set(skipped)
    storage = get_project_storage()
    project, task = project_snapshot(snapshot)
    if not storage.save_project(project):
        raise BridgeError("The EvoFlow SDK could not persist the native run projection")
    ACTIVE = {"ready": [], "capacity": capacity, "task_id": task["id"]}
    try:
        await continue_after_step(task["id"])
        _, diagnostics = _resolve_subtasks_for_start_execution(storage, task["id"], None)
        failed = {node["node"]["id"] for node in snapshot["nodes"] if node["status"] in {"failed", "blocked", "cancelled", "interrupted", "timed_out"}}
        blocked = [row["subtaskId"] for row in diagnostics if row.get("reason") == "waiting_on_dependencies" and row["subtaskId"] not in skipped_set and any(dep in failed for dep in row.get("unmetDependencies", []))]
        ready = [nid for nid in ACTIVE["ready"] if nid not in skipped_set]
        return {**identity(), "ready": ready, "blocked": blocked, "skipped": skipped}
    finally:
        ACTIVE = None
        storage.delete_project(task["id"])
        from evoflow.collab.execution_kernel import drop_lead_runtime
        drop_lead_runtime(task["id"])


async def request(value: Any):
    if not isinstance(value, dict) or value.get("schemaVersion") != 1:
        raise BridgeError("Invalid EvoFlow bridge request")
    operation = value.get("operation")
    if operation == "health":
        return {**metadata(), "ready": [], "blocked": [], "skipped": []}
    if operation in {"saveDefinition", "validateDefinition"}:
        value = value.get("input")
        if not isinstance(value, dict):
            raise BridgeError("Invalid EvoFlow save input")
        definition = value.get("definition")
        if not isinstance(definition, dict) or definition.get("schemaVersion") not in {1, 2} or not isinstance(definition.get("nodes"), list):
            raise BridgeError("Invalid MatScope workflow definition")
        if not isinstance(value.get("workspacePath"), str):
            raise BridgeError("Invalid MatScope workspace")
        if operation == "validateDefinition":
            return validate_definition(value)
        if value.get("libraryScope") not in {"project", "builtin"}:
            raise BridgeError("Invalid MatScope library scope or workspace")
        return save_definition(value)
    if operation != "ready":
        raise BridgeError("Unsupported EvoFlow bridge operation")
    capacity = value.get("capacity")
    snapshot = value.get("snapshot")
    if type(capacity) is not int or not 0 <= capacity <= 64:
        raise BridgeError("Invalid EvoFlow dispatch capacity")
    if not isinstance(snapshot, dict) or snapshot.get("schemaVersion") != 1 or not isinstance(snapshot.get("nodes"), list) or len(snapshot["nodes"]) > 64:
        raise BridgeError("Invalid EvoFlow workflow snapshot")
    if snapshot.get("control") != "running" or snapshot.get("status") in {"recovery_required", "cancelled", "complete", "failed"} or capacity == 0:
        return {**identity(), "ready": [], "blocked": [], "skipped": []}
    return await decide(snapshot, capacity)


async def serve():
    for line in sys.stdin:
        if not line.strip():
            continue
        try:
            if len(line) > 4_000_000:
                raise BridgeError("EvoFlow request is too large")
            with contextlib.redirect_stdout(sys.stderr):
                result = await request(json.loads(line))
        except (BridgeError, json.JSONDecodeError) as error:
            result = {**identity(), "error": str(error)}
        except Exception:
            result = {**identity(), "error": "The EvoFlow SDK could not process this workflow request."}
        print(json.dumps(result, ensure_ascii=False), flush=True)


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("--source-dir", type=Path, required=True)
    parser.add_argument("--state-dir", type=Path, required=True)
    args = parser.parse_args()
    try:
        with contextlib.redirect_stdout(sys.stderr):
            boot(args.source_dir, args.state_dir)
        asyncio.run(serve())
    except Exception:
        import traceback
        traceback.print_exc(file=sys.stderr)
        raise SystemExit(1)
