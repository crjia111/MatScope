"""Versioned workspace checkpoints for the primary research coordinator."""
import argparse
from contextlib import contextmanager
import hashlib
import json
import os
from pathlib import Path

from common import execute, file_identity, read_json, workspace_path, write_json
from screening import target_spec

ROLES = {"literature-researcher", "materials-data", "materials-simulation", "experiment-planner", "research-synthesizer", "primary"}
STATES = {"pending", "running", "complete", "partial", "blocked", "failed", "skipped"}


@contextmanager
def lock(path):
    marker = workspace_path(str(path) + ".lock", output=True)
    marker.parent.mkdir(parents=True, exist_ok=True)
    try:
        descriptor = os.open(marker, os.O_CREAT | os.O_EXCL | os.O_WRONLY)
    except FileExistsError:
        raise ValueError("Another checkpoint writer holds the workflow lock; inspect it before retrying") from None
    try:
        os.close(descriptor)
        yield
    finally:
        marker.unlink()


def dependency_signature(task):
    payload = {key: task.get(key) for key in ("status", "inputs", "artifacts")}
    return hashlib.sha256(json.dumps(payload, sort_keys=True).encode()).hexdigest()


def settled_states(agent):
    states = {"complete", "partial", "skipped"}
    return states | {"failed", "blocked"} if agent == "research-synthesizer" else states


def inspect(document):
    if document.get("schema_version") != 1:
        raise ValueError("Unsupported workflow version")
    tasks = {}
    for task_id, task in document.get("tasks", {}).items():
        problems = []
        for artifact in [*task.get("inputs", []), *task.get("artifacts", [])]:
            try:
                if file_identity(artifact["path"]) != artifact:
                    problems.append({"path": artifact["path"], "reason": "hash_changed"})
            except (OSError, ValueError, KeyError):
                problems.append({"path": artifact.get("path"), "reason": "missing_or_unsafe"})
        jobs = []
        for path in task.get("jobs", []):
            try:
                jobs.append(read_json(path))
            except (OSError, ValueError):
                jobs.append({"status": "unknown", "path": path})
        tasks[task_id] = {"task_id": task_id, **task, "artifact_problems": problems, "jobs": jobs}
    visiting, checked = set(), set()

    def check_dependencies(task_id):
        if task_id in visiting:
            raise ValueError("Workflow dependencies contain a cycle")
        if task_id in checked:
            return
        visiting.add(task_id)
        task = tasks[task_id]
        problems = []
        for dependency in task.get("depends_on", []):
            parent = tasks.get(dependency)
            if parent is None:
                problems.append({"task_id": dependency, "reason": "missing_dependency"})
                continue
            check_dependencies(dependency)
            if parent["status"] not in settled_states(task.get("agent")):
                problems.append({"task_id": dependency, "reason": "dependency_not_settled"})
            elif parent["artifact_problems"] or parent["dependency_problems"]:
                problems.append({"task_id": dependency, "reason": "dependency_evidence_stale"})
            elif task.get("dependency_signatures", {}).get(dependency) != dependency_signature(document["tasks"][dependency]):
                problems.append({"task_id": dependency, "reason": "dependency_changed_or_unrecorded"})
        task["dependency_problems"] = problems
        task["reusable"] = task["status"] == "complete" and not task["artifact_problems"] and not problems
        visiting.remove(task_id)
        checked.add(task_id)

    for task_id in tasks:
        check_dependencies(task_id)
    return {"schema_version": 1, "status": "completed", "workflow_id": document["workflow_id"], "tasks": list(tasks.values()),
            "instruction": "Check every running job through run_science_skill status. Do not resubmit a live job or reuse changed artifacts."}


def run():
    parser = argparse.ArgumentParser(description=__doc__, allow_abbrev=False)
    parser.add_argument("--action", choices=["init-workflow", "update-task", "inspect-workflow"], default=os.getenv("SCIMESH_OPERATION", "inspect-workflow"))
    parser.add_argument("--workflow", type=Path, required=True)
    parser.add_argument("--brief", type=Path)
    parser.add_argument("--input", type=Path, help="Task update JSON")
    args = parser.parse_args()
    path = workspace_path(args.workflow, output=True)
    if args.action == "init-workflow":
        if not args.brief:
            raise ValueError("Supply the research brief")
        brief = read_json(args.brief)
        target_spec(brief)
        if not brief.get("required_elements") or not brief.get("workflow_id"):
            raise ValueError("The brief needs normalized required_elements and a workflow_id")
        document = {"schema_version": 1, "workflow_id": brief["workflow_id"], "brief": brief, "tasks": {},
                    "defaults": {"known_candidate_limit": 10, "generated_candidate_limit": 10, "calculation_limit": 20,
                                 "recommendation_limit": 3, "temperature_K": 300, "allow_additional_elements": True}}
        with lock(path):
            if path.exists():
                existing = read_json(path)
                if existing.get("brief") != brief:
                    raise ValueError("An existing workflow has a different brief; use a new workflow_id")
                return inspect(existing)
            write_json(path, document)
        return {"status": "completed", "workflow": file_identity(path)}
    if args.action == "inspect-workflow":
        return inspect(read_json(path))
    if not args.input:
        raise ValueError("Supply a task update JSON")
    task = read_json(args.input)
    if task.get("agent") not in ROLES or task.get("status") not in STATES or not task.get("task_id"):
        raise ValueError("Invalid task role, state or identifier")
    dependencies = task.get("depends_on", [])
    if (not isinstance(dependencies, list) or any(not isinstance(item, str) or not item for item in dependencies)
            or len(set(dependencies)) != len(dependencies) or task["task_id"] in dependencies):
        raise ValueError("Task dependencies must be unique other task IDs")
    for field in ("inputs", "artifacts"):
        task[field] = [file_identity(item["path"] if isinstance(item, dict) else item) for item in task.get(field, [])]
    if task["status"] == "complete" and not task["artifacts"]:
        raise ValueError("A completed task must reference real artifacts")
    with lock(path):
        document = read_json(path)
        if document.get("schema_version") != 1:
            raise ValueError("Unsupported workflow version")
        previous = document["tasks"].get(task["task_id"])
        checked_tasks = {row["task_id"]: row for row in inspect(document)["tasks"]}
        task["dependency_signatures"] = {}
        if task["status"] in {"running", "complete", "partial"}:
            for dependency in dependencies:
                parent = document["tasks"].get(dependency)
                if parent is None or parent["status"] not in settled_states(task["agent"]):
                    raise ValueError("A dependency has not settled: " + dependency)
                checked = checked_tasks[dependency]
                if checked["artifact_problems"] or checked["dependency_problems"]:
                    raise ValueError("A dependency has stale evidence: " + dependency)
                task["dependency_signatures"][dependency] = dependency_signature(parent)
        if previous and previous["status"] == "running" and task["status"] == "pending":
            raise ValueError("Resolve the running task before scheduling a retry")
        document["tasks"][task["task_id"]] = task
        inspect(document)  # Reject cycles before persisting even a pending task.
        write_json(path, document)
    return {"status": "completed", "workflow": file_identity(path), "task": task}


if __name__ == "__main__":
    raise SystemExit(execute(run))
