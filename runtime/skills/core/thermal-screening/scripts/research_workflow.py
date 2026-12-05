"""Run approved, fixed skill operations for a thermal research workflow stage."""
import argparse
from collections import deque
from concurrent.futures import FIRST_COMPLETED, ThreadPoolExecutor, wait
from contextlib import contextmanager
from datetime import datetime, timezone
from fractions import Fraction
import hashlib
from html import unescape
from importlib.metadata import distributions
import json
import os
from pathlib import Path
import re
import signal
import subprocess
import sys
from time import monotonic

from common import PROJECT_ROOT, file_identity, read_json, redact, workspace_path, write_json
from phase_references import assess_references, chemical_system, select_references

CORE = Path(__file__).resolve().parents[2]
SOURCES = ("mp", "mc3d", "cod", "oqmd", "aflow", "jarvis")
SOURCE_BUDGETS = {"cod": 60, "mp": 90, "oqmd": 60, "aflow": 90, "mc3d": 60, "jarvis": 60}
DATA_BUDGET = 180
EXACT_QUERY_BUDGET = 90
QUERY_CLEANUP_RESERVE = 5
QUERY_TIMEOUT = 30
PHASE_QUERY_TIMEOUT = QUERY_TIMEOUT
TRANSPORT_TIMEOUT_SECONDS = 7200
TRANSPORT_LAUNCH_GRACE_SECONDS = 180
LITERATURE_SOURCES = ("crossref", "datacite")
LITERATURE_SEARCH_BUDGET = 90
FORMULA_SEARCH_BUDGET = 180
LITERATURE_QUERY_TIMEOUT = 15
LITERATURE_FULLTEXT_LIMIT = 5
SUBSCRIPTS = str.maketrans("₀₁₂₃₄₅₆₇₈₉", "0123456789")
FORMULA_TOKEN = re.compile(r"\b(?:[A-Z][a-z]?(?:\d+(?:\.\d+)?)?){2,}\b")
VARIANT_TITLE = re.compile(r"\b(?:dop(?:ed|ing|ant)|alloy(?:ed|ing)|substitut\w*|high[- ]entropy|solid solutions?|author correction)\b", re.I)
ENDMEMBER_TITLE = re.compile(r"\((?:[A-Z][a-z]?\d*){2,}\)\s*(?:1\s*[-−–]\s*)?[xyzδ]\b")
LITERATURE_TERMS = {
    "Ag8SnSe6": (("chemical_name", "silver tin selenide thermal transport", "composition"),
                 ("structure_family", "Ag Sn Se argyrodite thermal conductivity", "https://doi.org/10.1038/s41563-023-01560-x")),
    "AgSbTe2": (("chemical_name", "silver antimony telluride thermal transport", "composition"),
                ("formula_variant", "AgSbTe2 crystal structure", "composition")),
    "AgBiSe2": (("chemical_name", "silver bismuth selenide thermal transport", "composition"),
                ("formula_variant", "AgBiSe2 polymorph", "composition")),
    "Ag2S": (("mineral", "acanthite thermal conductivity", "https://www.handbookofmineralogy.org/pdfs/acanthite.pdf"),),
}
TRANSIENT_FAILURES = {"timeout", "network", "rate_limit", "server_error"}
OPERATIONS = {
    "literature": {"literature-search": {"search-papers"}, "paper-analysis": {"download-paper", "extract-text"}},
    "data": {"materials-search": {"search-materials", "discover-materials"}},
    "generate": {"crystal-generation": {"generate-crystals", "validate-cif"},
                 "materials-search": {"search-materials"}, "materials-novelty": {"check-novelty"}},
    "relax": {"structure-optimization": {"relax-structure"}, "materials-novelty": {"check-novelty"}},
    "stability": {"phonon-analysis": {"calculate-phonon"}, "phase-stability": {"calculate-hull", "calculate-free-energy-hull"}},
    "conductivity": {"thermal-conductivity": {"predict-conductivity", "calculate-transport"}},
    "compare": {"thermal-screening": {"check-results", "rank-candidates"}},
    "experiment": {"synthesis-planning": {"check-plan"}},
    "report": {"research-report": {"compose-research-report"}},
}
OPERATIONS["literature-formulas"] = OPERATIONS["literature"]
BUSY_EXIT = 75


class OperationBusy(OSError):
    pass


def run_bounded(command, cwd, env, timeout):
    """Stop the whole skill operation, including its adapter and curl fallback."""
    if timeout <= 0:
        raise subprocess.TimeoutExpired(command, timeout)
    deadline = monotonic() + timeout
    env["SCIMESH_QUERY_DEADLINE"] = str(deadline)
    windows = os.name == "nt"
    with subprocess.Popen(command, cwd=cwd, env=env, stdout=subprocess.PIPE,
                          stderr=subprocess.PIPE, text=True, encoding="utf-8", errors="replace",
                          start_new_session=not windows,
                          creationflags=subprocess.CREATE_NO_WINDOW if windows else 0) as process:
        try:
            stdout, stderr = process.communicate(timeout=max(0, deadline - monotonic()))
        except subprocess.TimeoutExpired:
            if windows:
                try:
                    subprocess.run(["taskkill.exe", "/PID", str(process.pid), "/T", "/F"],
                                   stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
                                   env={key: value for key, value in env.items() if key != "MP_API_KEY"},
                                   creationflags=subprocess.CREATE_NO_WINDOW, timeout=3, check=False)
                except (OSError, subprocess.SubprocessError):
                    pass
                process.kill()
            else:
                try:
                    os.killpg(process.pid, signal.SIGKILL)
                except ProcessLookupError:
                    pass
            raise
        return subprocess.CompletedProcess(command, process.returncode, stdout, stderr)


def source_failure(message):
    """Use stable reason codes in workflow outputs and keep provider text in receipts."""
    text = message.lower()
    http = re.search(r"\b(?:http(?: error)?|returned error)[ :]+(\d{3})\b", text)
    status = int(http[1]) if http else None
    if status in {401, 403}:
        return "access_denied", status
    if status == 429:
        return "rate_limit", status
    if status is not None and 500 <= status <= 599:
        return "server_error", status
    if "timed out" in text or "timeout" in text or "deadline exceeded" in text:
        return "timeout", status
    if "request to " in text or "network" in text or "connection" in text:
        return "network", status
    return "query_failed", status


def formula_key(formula):
    formula = formula.translate(SUBSCRIPTS)
    if not FORMULA_TOKEN.fullmatch(formula):
        return formula
    amounts = {}
    for element, amount in re.findall(r"([A-Z][a-z]?)(\d+(?:\.\d+)?)?", formula):
        amounts[element] = amounts.get(element, 0) + Fraction(amount or 1)
    first = next(iter(sorted(amounts.items())))[1]
    return tuple((element, amount / first) for element, amount in sorted(amounts.items())) if first else formula


def paper_mentions(paper, target_keys):
    text = unescape(" ".join(paper.get(field) or "" for field in ("title", "abstract"))).translate(SUBSCRIPTS)
    text = re.sub(r"</?sub\b[^>]*>", "", text, flags=re.I)
    text = re.sub(r"<[^>]*>", " ", text)
    matches = {formula_key(token) for token in FORMULA_TOKEN.findall(text)}.intersection(target_keys)
    for formula, terms in LITERATURE_TERMS.items():
        key = formula_key(formula)
        if key in target_keys and any(kind == "mineral" and re.search(r"\b" + re.escape(query.removesuffix(" thermal conductivity"))
                                                                       + r"\b", text, re.I) for kind, query, _ in terms):
            matches.add(key)
    title = re.sub(r"<[^>]*>", "", unescape(paper.get("title") or "")).translate(SUBSCRIPTS)
    if VARIANT_TITLE.search(title) or ENDMEMBER_TITLE.search(title):
        return set(), matches
    return matches, set()


def canonical_hash(value):
    return hashlib.sha256(json.dumps(value, sort_keys=True, ensure_ascii=True).encode()).hexdigest()


def relative(path):
    return workspace_path(path).relative_to(PROJECT_ROOT).as_posix()


@contextmanager
def operation_lock(path):
    path.parent.mkdir(parents=True, exist_ok=True)
    with path.open("a+b") as stream:
        stream.seek(0)
        try:
            if os.name == "nt":
                import msvcrt
                msvcrt.locking(stream.fileno(), msvcrt.LK_NBLCK, 1)
            else:
                import fcntl
                fcntl.flock(stream, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except OSError as error:
            raise OperationBusy("The previous thermal stage process is still running") from error
        yield


def code_hash(root):
    digest = hashlib.sha256()
    for path in [root / "references/runtime.json", *sorted((root / "scripts").rglob("*.py"))]:
        digest.update(path.relative_to(root).as_posix().encode())
        digest.update(path.read_bytes())
    return digest.hexdigest()


def report_evidence_hashes(paths):
    """Include nested scientific artifacts in the report's cache key."""
    found = {}

    def scan(path):
        resolved = workspace_path(path)
        name = relative(resolved)
        if name in found or resolved.suffix not in {".json", ".cif", ".csv", ".png", ".txt", ".md", ".pdf"}:
            return
        found[name] = file_identity(resolved)["sha256"] if resolved.is_file() else None
        if found[name] is not None and resolved.suffix == ".json":
            try:
                document = read_json(resolved)
            except (OSError, ValueError):
                return
            walk(document)

    def walk(value):
        if isinstance(value, dict):
            if {"path", "sha256"}.issubset(value) and isinstance(value["path"], str):
                scan(value["path"])
            else:
                for item in value.values():
                    walk(item)
        elif isinstance(value, list):
            for item in value:
                walk(item)

    for path in paths:
        scan(path)
    return found


class Stage:
    def __init__(self, stage, context, root):
        self.stage = stage
        self.root = root
        self.context = context
        self.brief = context["inputs"]["brief"]
        self.output = root / stage
        self.receipts = []
        self.environment = sorted((row.metadata.get("Name", ""), row.version) for row in distributions())

    def dependency(self, name):
        for ref in self.context["nodes"][name]["artifacts"]:
            if ref["path"] == relative(self.root / name / "summary.json"):
                if file_identity(ref["path"])["sha256"] != ref["sha256"]:
                    raise ValueError(f"Stage {name} output changed")
                stage = read_json(ref["path"])
                for receipt in stage["skill_receipts"]:
                    if file_identity(receipt["path"]) != receipt:
                        raise ValueError(f"Stage {name} has a stale operation receipt")
                    operation = read_json(receipt["path"])
                    if any(file_identity(artifact["path"]) != artifact for artifact in operation["artifacts"]):
                        raise ValueError(f"Stage {name} has stale operation artifacts")
                return stage
        raise ValueError(f"No validated {name} stage output")

    def record(self, name, data):
        return relative(write_json(self.output / name, data))

    def expert_review(self, node, name):
        path = relative(self.root / name)
        for ref in self.context["nodes"][node]["artifacts"]:
            if ref["path"] == path and file_identity(path)["sha256"] == ref["sha256"]:
                return read_json(path)
        raise ValueError(f"No validated {node} expert review")

    def call(self, skill, operation, args, *, name="", inputs=(), expected=None, timeout=None, receipts=None):
        deadline = monotonic() + timeout if timeout is not None else None
        receipts = self.receipts if receipts is None else receipts
        if (self.root / "cancelled").is_file():
            raise RuntimeError("Thermal research was cancelled")
        if operation not in OPERATIONS[self.stage].get(skill, ()):
            raise ValueError("Operation is outside the approved stage")
        skill_root = CORE / skill
        version = canonical_hash([code_hash(skill_root), code_hash(CORE / "thermal-screening"),
                                  code_hash(CORE / "structure-optimization"),
                                  code_hash(CORE / "phonon-analysis")])
        identities = [file_identity(path) for path in inputs]
        model_roots = [skill_root / "models"]
        if operation in {"calculate-transport", "calculate-free-energy-hull"}:
            model_roots.append(CORE / "structure-optimization" / "models")
        asset_state = [(model.name, model.stat().st_size, model.stat().st_mtime_ns)
                       for root in model_roots for model in sorted(root.glob("*")) if model.is_file()]
        evidence = report_evidence_hashes(inputs) if self.stage == "report" else None
        fingerprint = canonical_hash([skill, operation, args, identities, version, self.environment, asset_state,
                                      *([evidence] if evidence is not None else [])])
        base = self.output / "operations" / (name or operation)
        directory = workspace_path(base / fingerprint[:24], output=True)
        with operation_lock(workspace_path(base / "operation.lock", output=True)):
            receipt_path = directory / "receipt.json"
            if receipt_path.is_file():
                try:
                    record = read_json(receipt_path)
                    if record["fingerprint"] == fingerprint and record["usable"] and all(
                        file_identity(ref["path"]) == ref for ref in record["artifacts"]
                    ):
                        receipts.append(file_identity(receipt_path))
                        saved = read_json(directory / "result.json")
                        if operation != "download-paper" or saved.get("file"):
                            return saved
                        receipts.pop()
                except (OSError, ValueError, TypeError, KeyError):
                    pass
            env = dict(os.environ, SCIMESH_OUTPUT_DIR=str(directory), SCIMESH_WORKFLOW_ID=self.root.name,
                       SCIMESH_TASK_ID=f"{self.stage}-{name or operation}", SCIMESH_RUN_ID=fingerprint[:24],
                       PYTHONUTF8="1", PYTHONDONTWRITEBYTECODE="1")
            env.pop("MP_API", None)
            env.pop("SCIMESH_MP_UNAVAILABLE", None)
            if not (self.stage in {"data", "generate"} and skill == "materials-search" and
                    "--sources" in args and args[args.index("--sources") + 1] == "mp"):
                env.pop("MP_API_KEY", None)
            runner = skill_root / "scripts/runtime.py"
            result_path, execution_path = directory / "result.json", directory / "execution.json"
            # An earlier process may have terminated without a validated receipt.
            for path in (result_path, execution_path):
                path.unlink(missing_ok=True)
            directory.mkdir(parents=True, exist_ok=True)
            dispatch = directory / "dispatch.json"
            write_json(dispatch, {"status": "running", "skill": skill, "operation": operation,
                                  "run_id": env["SCIMESH_RUN_ID"], "inputs": identities})
            execution_status = "failed"
            try:
                command = [sys.executable, "-B", str(runner), "run", operation, *args]
                completed = (run_bounded(command, PROJECT_ROOT, env, deadline - monotonic()) if deadline is not None else
                             subprocess.run(command, cwd=PROJECT_ROOT, env=env, capture_output=True,
                                            text=True, encoding="utf-8", errors="replace", timeout=1900))
                execution = read_json(execution_path) if execution_path.is_file() else {}
                if execution.get("run_id") == env["SCIMESH_RUN_ID"]:
                    execution_status = execution.get("status", "failed")
                result = read_json(result_path) if result_path.is_file() else {}
                context = result.get("execution_context", {})
                terminal = {"succeeded"} if completed.returncode == 0 else {"failed"}
                if completed.returncode == 3 and result.get("status") == "partial":
                    terminal.add("partial")
                usable = (completed.returncode in {0, 3} and bool(result) and execution.get("run_id") == env["SCIMESH_RUN_ID"]
                          and execution.get("status") in terminal
                          and context == {"run_id": env["SCIMESH_RUN_ID"], "workflow_id": env["SCIMESH_WORKFLOW_ID"],
                                          "task_id": env["SCIMESH_TASK_ID"]} and
                          result.get("status") in {"completed", "partial", "no_results", "no_usable_results"})
                if expected and not (directory / expected).is_file():
                    usable = False
                provider_failure = ""
                if not usable and skill in {"materials-search", "literature-search", "paper-analysis"}:
                    provider_failure = next((item.get("message") or item.get("reason")
                                             for item in result.get("failures", [])
                                             if item.get("message") or item.get("reason")), "")
                failure = "" if usable else redact((execution.get("reason") or result.get("error") or
                                                     provider_failure or completed.stderr)[-1800:])
            except subprocess.TimeoutExpired:
                execution_status = "timed_out"
                failure = ("Phono3py transport timed out before its terminal receipt was recorded"
                           if operation == "calculate-transport" else "Query timed out")
                result, usable = {}, False
            except (OSError, ValueError, subprocess.SubprocessError) as exc:
                result, usable, failure = {}, False, redact(str(exc))
            if identities != [file_identity(path) for path in inputs]:
                usable, failure = False, "An input changed during the operation"
            if evidence is not None and evidence != report_evidence_hashes(inputs):
                usable, failure = False, "Report evidence changed during the operation"
            write_json(dispatch, {"status": "verified" if usable else "unusable", "skill": skill, "operation": operation,
                                  "run_id": env["SCIMESH_RUN_ID"], "inputs": identities})
            artifacts = [file_identity(path) for path in sorted(directory.rglob("*"))
                         if path.is_file() and path != receipt_path and path.suffix != ".lock"]
            receipt = {"skill": skill, "operation": operation, "stage": self.stage, "candidate_or_query": name,
                       "fingerprint": fingerprint, "skill_sha256": version, "inputs": identities,
                       "artifacts": artifacts, "usable": usable, "failure": failure,
                       "execution_status": execution_status}
            receipts.append(file_identity(write_json(receipt_path, receipt)))
            return result if usable else None

    def literature(self):
        return self.search_literature(self.brief.get("reference_formulas", []), LITERATURE_SEARCH_BUDGET,
                                      topic=self.brief["query"])

    def literature_formulas(self):
        formulas = self.dependency("data")["formulas"]
        return self.search_literature(formulas, FORMULA_SEARCH_BUDGET)

    def search_literature(self, formulas, budget, *, topic=None):
        configured_formulas = {formula_key(formula): formula for formula in LITERATURE_TERMS}
        targets = {}
        for formula in formulas:
            key = formula_key(formula)
            targets.setdefault(key, configured_formulas.get(key, formula.translate(SUBSCRIPTS)))
        expansions = {key: LITERATURE_TERMS[formula] for key, formula in configured_formulas.items()}
        exact_queries = {key: formula + " thermal conductivity" for key, formula in targets.items()}
        deadline = monotonic() + budget
        search_deadline = deadline - min(45, budget / 3)
        catalogues, source_results, papers_by_id = [], [], {}
        direct = {key: set() for key in targets}
        leads = {key: set() for key in targets}

        def search(query, source, kind, key=None, term_source=None, offset=0, reserve=1):
            status = {"query": query, "source": source, "records": 0, "offset": offset, "term_type": kind}
            if key is not None:
                status["formula"] = targets[key]
            if term_source:
                status["term_source"] = term_source
            index = len(source_results)
            source_results.append(status)
            remaining = search_deadline - monotonic()
            if remaining <= 0:
                status.update(status="skipped", reason="budget_exhausted")
                return status
            args = ["--query", query, "--sources", source, "--limit", "10"]
            if offset:
                args.extend(("--offset", str(offset)))
            found = self.call("literature-search", "search-papers", args,
                              name=f"search-{index}-{source}", expected="papers.json",
                              timeout=min(LITERATURE_QUERY_TIMEOUT, remaining / reserve))
            if found is None:
                message = read_json(self.receipts[-1]["path"])["failure"]
                reason, http_status = source_failure(message)
                status.update(status="failed", reason=reason, message=message)
                if http_status is not None:
                    status["http_status"] = http_status
                return status
            catalogue = found["data"]
            papers = read_json(catalogue)["papers"]
            coverage = found["coverage"][source]["status"]
            status.update(status="no_results" if not papers and coverage == "complete" else coverage, records=len(papers))
            entry = {"query": query, "catalogue": file_identity(catalogue), "papers": []}
            catalogues.append(entry)
            for paper in papers:
                ident = paper["paper_id"]
                if ident not in papers_by_id:
                    papers_by_id[ident] = {**paper, "sources": [], "queries": []}
                    entry["papers"].append(papers_by_id[ident])
                merged = papers_by_id[ident]
                for field in ("pdf_url", "abstract", "open_access_hint"):
                    if not merged.get(field) and paper.get(field):
                        merged[field] = paper[field]
                if source not in merged["sources"]:
                    merged["sources"].append(source)
                if query not in merged["queries"]:
                    merged["queries"].append(query)
                matches, variants = paper_mentions(paper, targets)
                for matched in matches:
                    direct[matched].add(ident)
                for variant in variants:
                    leads[variant].add(ident)
                if key is not None and kind in {"chemical_name", "mineral", "structure_family"} and key not in matches:
                    terms = re.sub(r" (?:thermal transport|thermal conductivity)$", "", query).casefold().split()
                    text = " ".join(paper.get(field) or "" for field in ("title", "abstract")).casefold()
                    if all(re.search(r"\b" + re.escape(term) + r"\b", text) for term in terms):
                        leads[key].add(ident)
            return status

        pages = {}
        pending = len(LITERATURE_SOURCES) * (len(exact_queries) + bool(topic))
        for source in LITERATURE_SOURCES:
            for key, query in exact_queries.items():
                status = search(query, source, "formula", key, reserve=pending)
                pending -= 1
                if source == "crossref":
                    pages[key] = status
            if topic:
                search(topic, source, "topic", reserve=pending)
                pending -= 1

        for index in range(3):
            for key in targets:
                terms = expansions.get(key, ())
                if not direct[key] and index < len(terms):
                    kind, query, term_source = terms[index]
                    search(query, "crossref", kind, key, term_source)
        for key, query in exact_queries.items():
            if not direct[key] and pages[key]["status"] == "truncated":
                search(query, "crossref", "formula", key, offset=10)

        # Try a direct match for each composition before spending more slots on the same one.
        eligible = [ident for ident, paper in papers_by_id.items() if paper.get("pdf_url") or paper.get("doi")]
        eligible.sort(key=lambda ident: (not bool(papers_by_id[ident].get("pdf_url")),
                                         not (papers_by_id[ident].get("doi") or "").startswith("10.48550/arxiv."),
                                         not bool(papers_by_id[ident].get("open_access_hint"))))
        selected = {}
        for key in targets:
            if any(ident in direct[key] for ident in selected):
                continue
            first = next((ident for ident in eligible if ident in direct[key]), None)
            if first:
                selected[first] = None
        first_pass = list(selected)[:LITERATURE_FULLTEXT_LIMIT]
        for index, ident in enumerate(first_pass):
            now = monotonic()
            if now >= deadline:
                break
            share = (deadline - now) / (len(first_pass) - index)
            self.download_fulltext(papers_by_id[ident], f"paper-{index}", now + share)

        for matches in direct.values():
            if any(papers_by_id[ident].get("fulltext") for ident in matches):
                continue
            next_match = next((ident for ident in eligible if ident in matches and ident not in selected), None)
            if next_match:
                selected[next_match] = None
        selected.update(dict.fromkeys(ident for ident in eligible if any(ident in matches for matches in direct.values())))
        selected.update(dict.fromkeys(ident for ident in eligible if any(ident in matches for matches in leads.values())))
        selected.update(dict.fromkeys(eligible))
        selected = [ident for ident in selected if ident not in first_pass]
        for index, ident in enumerate(selected[:LITERATURE_FULLTEXT_LIMIT - len(first_pass)], start=len(first_pass)):
            if monotonic() >= deadline:
                break
            self.download_fulltext(papers_by_id[ident], f"paper-{index}", deadline)
        formula_evidence = {formula: {"direct_papers": sorted(direct[key]), "related_papers": sorted(leads[key] - direct[key]),
                                     "fulltext_papers": sorted(ident for ident in direct[key] if papers_by_id[ident].get("fulltext"))}
                            for key, formula in targets.items()}
        return {"catalogues": catalogues, "source_results": source_results,
                "formula_evidence": formula_evidence,
                "search_complete": all(row["status"] in {"complete", "no_results"} for row in source_results),
                "date": datetime.now(timezone.utc).date().isoformat()}

    def download_fulltext(self, paper, name, deadline):
        attempts = paper["fulltext_attempts"] = []
        for option, label in (("pdf_url", "url"), ("doi", "doi")):
            if not paper.get(option):
                continue
            remaining = deadline - monotonic()
            if remaining <= 0:
                break
            downloaded = self.call("paper-analysis", "download-paper", [f"--{label}", paper[option], "--public-only"],
                                   name=f"download-{name}-{label}", timeout=min(15 if label == "url" else 30, remaining))
            attempt = {"method": label}
            attempts.append(attempt)
            if not downloaded:
                attempt.update(status="download_failed", reason=read_json(self.receipts[-1]["path"])["failure"])
                continue
            if downloaded.get("failures"):
                attempt["sources"] = downloaded["failures"]
            if not downloaded.get("file"):
                attempt["status"] = "open_copy_unavailable"
                continue
            document = downloaded["file"]
            args = ["--input", relative(document), f"--expected-title={paper.get('title') or ''}"]
            if paper.get("doi"):
                args.append(f"--expected-doi={paper['doi']}")
            remaining = deadline - monotonic()
            if remaining <= 0:
                attempt["status"] = "budget_exhausted"
                break
            extracted = self.call("paper-analysis", "extract-text", args, name=f"extract-{name}-{label}",
                                  inputs=[document], expected="papers.json", timeout=min(15, remaining))
            if extracted:
                path = workspace_path(Path(extracted["data"]).with_name("paper.txt"))
                if path.is_file():
                    paper["fulltext"] = file_identity(path)
                    attempt.update(status="verified", source=downloaded.get("source", "public_pdf"))
                    return
            attempt["status"] = "extraction_or_identity_failed"

    def data(self):
        from pymatgen.core import Composition
        started = monotonic()
        exact_deadline = started + EXACT_QUERY_BUDGET - QUERY_CLEANUP_RESERVE
        phase_deadline = started + DATA_BUDGET - QUERY_CLEANUP_RESERVE
        budgets = dict(SOURCE_BUDGETS)
        consecutive_failures = dict.fromkeys(SOURCES, 0)
        stopped = {}
        source_summary = {source: {"attempted": 0, "failed": 0, "skipped": 0, "zero_hits": 0, "incomplete": 0,
                                   "records": 0, "structures": 0, "skipped_reasons": {}} for source in SOURCES}
        mp_unavailable = None if os.getenv("MP_API_KEY") else os.getenv("SCIMESH_MP_UNAVAILABLE") or "credential_missing"
        if mp_unavailable:
            stopped["mp"] = {"reason": mp_unavailable}
            source_summary["mp"]["reason"] = mp_unavailable

        def query(source, operation, args, name, receipts):
            stats = source_summary[source]
            timeout = min(QUERY_TIMEOUT, budgets[source], exact_deadline - monotonic())
            if source not in stopped and timeout <= 5:
                stopped[source] = {"reason": "budget_exhausted"}
            if source in stopped:
                detail = stopped[source]
                reason = detail["reason"]
                skip_reason = "source_unavailable" if reason in TRANSIENT_FAILURES else reason
                reasons = stats["skipped_reasons"]
                reasons[skip_reason] = reasons.get(skip_reason, 0) + 1
                stats["skipped"] += 1
                if "reason" not in stats:
                    stats.update(detail)
                return None, {**detail, "status": "skipped", "skip_reason": skip_reason}

            stats["attempted"] += 1
            start = monotonic()
            result = self.call("materials-search", operation, [*args, "--sources", source],
                               name=name, expected="materials.json", receipts=receipts, timeout=timeout)
            budgets[source] -= monotonic() - start
            if result is None:
                reason, http_status = source_failure(read_json(receipts[-1]["path"])["failure"])
            else:
                # A structure download can fail even when the query has usable records.
                download_failures = (source_failure(item.get("message") or item.get("reason") or "")
                                     for item in result.get("warnings", []))
                reason, http_status = next((failure for failure in download_failures
                                            if failure[0] in TRANSIENT_FAILURES
                                            or (source == "mp" and failure[0] == "access_denied")), (None, None))
            if reason is None:
                consecutive_failures[source] = 0
                return result, None

            stats["failed"] += 1
            detail = {"reason": reason}
            if http_status is not None:
                detail["http_status"] = http_status
            else:
                stats.pop("http_status", None)
            stats.update(detail)
            consecutive_failures[source] = consecutive_failures[source] + 1 if reason in TRANSIENT_FAILURES else 0
            if (source == "mp" and reason == "access_denied") or consecutive_failures[source] >= 2:
                stopped[source] = detail
            return result, detail if result is not None else {**detail, "status": "failed"}

        formulas = list(self.brief["formulas"])
        database_formulas = set()
        database_candidates = []
        if not formulas:
            result, _ = query("mp", "discover-materials",
                              ["--elements", *self.brief["required_elements"], "--limit", "10"],
                              "discover-materials", self.receipts)
            discovered = (result or {}).get("candidates", [])
            formulas = [row["formula"] for row in discovered if row.get("formula")]
            database_formulas.update(row["formula"] for row in discovered if row.get("formula"))
            database_candidates.extend(discovered)
        formulas = list(dict.fromkeys(Composition(value, strict=True).reduced_formula for value in formulas))
        database_formulas.update(formulas)
        required, excluded = set(self.brief["required_elements"]), set(self.brief.get("excluded_elements", []))
        formulas = [value for value in formulas if required <= {element.symbol for element in Composition(value).elements}
                    and not excluded.intersection(element.symbol for element in Composition(value).elements)]
        formulas = formulas[:self.brief["generated_limit"]]
        all_formulas = list(dict.fromkeys(Composition(value, strict=True).reduced_formula for value in
                            [*formulas, *self.brief.get("reference_formulas", [])]))
        def search(source, index):
            receipts = []
            result, gap = query(source, "search-materials", ["--formula", all_formulas[index], "--limit", "100"],
                                f"query-{index}-{source}", receipts)
            return result, gap, receipts

        # Keep one lookup per source in flight and schedule the earliest pending formula first.
        pending = {source: deque(range(len(all_formulas))) if source != "jarvis" else deque() for source in SOURCES}
        running, outcomes = {}, {}
        with ThreadPoolExecutor(max_workers=4) as pool:
            while running or any(pending.values()):
                active = {source for source, _ in running.values()}
                ready = sorted((source for source in SOURCES if pending[source] and source not in active),
                               key=lambda source: pending[source][0])
                for source in ready[:4 - len(running)]:
                    index = pending[source].popleft()
                    running[pool.submit(search, source, index)] = source, index
                completed, _ = wait(running, return_when=FIRST_COMPLETED)
                for future in completed:
                    source, index = running.pop(future)
                    result, gap, receipts = future.result()
                    report = read_json(result["data"]) if result else {}
                    outcomes[index, source] = result, gap, receipts, report
                    if source == "mc3d" and not any(row.get("cif") for row in report.get("records", [])):
                        pending["jarvis"].append(index)

        references, coverage = [], {}
        for index, formula in enumerate(all_formulas):
            for source in SOURCES:
                if (index, source) not in outcomes:
                    continue
                result, gap, receipts, report = outcomes[index, source]
                self.receipts.extend(receipts)
                source_coverage = report.get("coverage", {}).get(source, {"status": "failed"})
                if gap:
                    source_coverage = {**source_coverage, **gap}
                coverage.setdefault(formula, {})[source] = source_coverage
                stats = source_summary[source]
                if result and source_coverage["status"] != "complete":
                    stats["incomplete"] += 1
                records = report.get("records", [])
                if records:
                    database_formulas.add(formula)
                if source_coverage["status"] == "complete" and not records:
                    stats["zero_hits"] += 1
                stats["records"] += len(records)
                for row in records:
                    try:
                        composition = Composition(row.get("formula"), strict=True)
                    except (TypeError, ValueError):
                        composition = None
                    if composition:
                        database_formulas.add(composition.reduced_formula)
                        database_candidates.append({"formula": composition.reduced_formula, "source": source,
                                                    "source_id": row.get("source_id"),
                                                    "url": row.get("url"), "structure": row.get("cif")})
                    link = {"url": row["url"]} if row.get("url") else {}
                    document = Path(result["data"]).parent / row["cif"] if row.get("cif") else None
                    if document is not None:
                        stats["structures"] += 1
                        if link:
                            stats.setdefault("url", link["url"])
                        references.append({"formula": formula, "source": source, "id": row["source_id"],
                                           "structure": file_identity(document), **link})
        systems = sorted({chemical_system(formula) for formula in formulas})
        mp_stop = stopped.get("mp", {}).get("reason")
        if mp_stop == "access_denied":
            mp_unavailable = mp_stop
        phase_references = {"-".join(system): self.search_reference_phases(system, mp_unavailable, phase_deadline)
                            for system in systems}
        phase_coverage = {system: ("missing_structures" if query["coverage"] == "complete" and query.get("missing_structure_count")
                                   else query["coverage"]) for system, query in phase_references.items()}
        for query in phase_references.values():
            database_formulas.update(query.get("formulas", []))
            database_formulas.update(row.get("formula") for row in query.get("references", []) if row.get("formula"))
        database_formulas.discard(None)
        return {"formulas": formulas, "coverage": coverage, "phase_coverage": phase_coverage,
                "references": references, "phase_references": phase_references, "source_summary": source_summary,
                "known_formulas": sorted({Composition(value, strict=True).reduced_formula for value in database_formulas}),
                "formula_mode": "user_specified" if self.brief["formulas"] else "element_discovery",
                "database_candidates": database_candidates,
                "needs_candidate_formulas": not formulas and not self.brief["formulas"]}

    def search_reference_phases(self, system, mp_unavailable, deadline):
        empty = {"coverage": "missing", "references": [], "formulas": []}
        if mp_unavailable:
            return {**empty, "reason": mp_unavailable}
        timeout = min(PHASE_QUERY_TIMEOUT, deadline - monotonic())
        if timeout <= 5:
            return {**empty, "reason": "budget_exhausted"}
        name = "competing-phases-" + "-".join(system)
        outcome = self.call("materials-search", "search-materials",
                            ["--chemical-system", *system, "--include-structures", "--limit", "500", "--sources", "mp"],
                            name=name, expected="materials.json", timeout=timeout)
        if not outcome:
            reason, http_status = source_failure(read_json(self.receipts[-1]["path"])["failure"])
            return {**empty, "reason": reason, **({"http_status": http_status} if http_status is not None else {})}
        report = read_json(outcome["data"])
        references, missing = [], []
        for row in report["records"]:
            if row.get("cif"):
                structure = file_identity(Path(outcome["data"]).parent / row["cif"])
                references.append({"formula": row["formula"], "source": "mp", "id": row["source_id"], "structure": structure})
            else:
                missing.append(row.get("formula"))
        result = {"coverage": report["coverage"], "formulas": report["formulas"], "references": references,
                  "missing_structures": sorted({value for value in missing if value}),
                  "missing_structure_count": len(missing), "query": file_identity(outcome["data"])}
        if failed := next((page for page in report["pages"] if page["status"] == "failed"), None):
            reason, http_status = source_failure(failed["reason"])
            result["reason"] = reason
            if http_status is not None:
                result["http_status"] = http_status
        elif report["coverage"] != "complete":
            result["reason"] = report["coverage"]
        return result

    def novelty(self, row, stage, data, survey, peers):
        comparison = [item for item in data["references"] if item["formula"] == row["formula"]]
        comparison.extend(survey.get("references", []))
        if stage == "relaxed":
            comparison.extend(item for item in data.get("relaxed_references", []) if item["formula"] == row["formula"])
        comparison.extend({"source": "generated", "id": item["candidate_id"], "structure":
                           item["relaxed_structure"] if stage == "relaxed" else item["structure"]} for item in peers)
        structure = row["structure"] if stage == "original" else row["relaxed_structure"]
        literature = survey["coverage"]
        if "fulltext_formulas" in survey and not any(formula_key(row["formula"]) == formula_key(formula)
                                                      for formula in survey["fulltext_formulas"]):
            literature = {**literature, "status": "incomplete"}
        coverage = dict(data["coverage"].get(row["formula"], {}), literature=literature)
        manifest = self.record(f"{row['candidate_id']}-{stage}-novelty.json", {
            "stage": stage, "candidate_id": row["candidate_id"], "structure": structure, "coverage": coverage,
            "comparisons": comparison})
        result = self.call("materials-novelty", "check-novelty", ["--manifest", manifest],
                           name=f"{row['candidate_id']}-{stage}-novelty", expected="novelty.json",
                           inputs=[manifest, structure["path"], *[item["structure"]["path"] for item in comparison]])
        row[f"{stage}_novelty"] = (result or {}).get("novelty")
        if not result:
            row["failure"] = f"{stage} novelty check unavailable"
        elif result["novelty_status"] == "equivalent":
            row["failure"] = f"{stage} structure matches a known structure or generated peer"
        return bool(result and result["novelty_status"] != "equivalent")

    def generate(self):
        data = self.dependency("data")
        topic, formulas = self.dependency("literature"), self.dependency("literature-formulas")
        paper_catalogues = [*topic["catalogues"], *formulas["catalogues"]]
        review = self.expert_review("literature-review", "literature-review.json")
        paper_ids = {paper["paper_id"] for catalogue in paper_catalogues for paper in catalogue["papers"]}
        conclusions = {row["paper_id"]: row for row in review.get("papers", [])}
        refs = []
        for item in review.get("structures", []):
            if item["paper_id"] in paper_ids:
                refs.append({"source": "literature", "id": item["paper_id"], "structure": file_identity(item["path"])})
        covered = (topic["search_complete"] and formulas["search_complete"] and set(conclusions) == paper_ids
                   and review.get("status") == "complete" and
                   all(row.get("status") == "resolved" for row in conclusions.values()))
        survey = {"coverage": {"status": "complete" if covered else "incomplete", "date": formulas["date"],
                              "queries": [row["query"] for row in paper_catalogues], "paper_count": len(paper_ids)},
                  "references": refs}
        if "formula_evidence" in formulas:
            survey["fulltext_formulas"] = [formula for formula, evidence in formulas["formula_evidence"].items()
                                           if evidence["fulltext_papers"]]
        rows, accepted, generation_gaps, formula_checks = [], [], [], []
        formulas = data["formulas"]
        formula_rationale, formula_evidence = {}, {}
        rationale_by_formula, evidence_by_formula = {}, {}
        formula_status = {}
        if not self.brief["formulas"]:
            from pymatgen.core import Composition

            data_review = self.expert_review("data-review", "data-review.json")
            formulas = []
            formula_rationale = data_review.get("rationale", {})
            formula_evidence = data_review.get("evidence", {})
            proposed = []
            required = set(self.brief["required_elements"])
            excluded = set(self.brief.get("excluded_elements", []))
            for value in data_review.get("formulas", []):
                try:
                    composition = Composition(value, strict=True)
                    formula = composition.reduced_formula
                except (TypeError, ValueError):
                    formula_checks.append({"formula": value, "status": "invalid"})
                    continue
                if formula in proposed:
                    continue
                elements = {element.symbol for element in composition.elements}
                if not required <= elements or excluded & elements:
                    formula_checks.append({"formula": formula, "status": "violates_element_constraints"})
                    continue
                rationale = formula_rationale.get(value, formula_rationale.get(formula))
                evidence = formula_evidence.get(value, formula_evidence.get(formula))
                if not isinstance(rationale, str) or not rationale.strip() or not isinstance(evidence, list) or not evidence:
                    formula_checks.append({"formula": formula, "status": "missing_rationale_or_evidence"})
                    continue
                proposed.append(formula)
                rationale_by_formula[formula] = rationale
                evidence_by_formula[formula] = evidence
            known = {Composition(value, strict=True).reduced_formula for value in data.get("known_formulas", [])}
            proposal_budget = min(30, self.brief["generated_limit"] * 3)
            if len(proposed) > proposal_budget:
                formula_checks.append({"status": "proposal_budget_exhausted", "limit": proposal_budget,
                                       "omitted": len(proposed) - proposal_budget})
            for formula in proposed[:proposal_budget]:
                if formula in known:
                    formula_checks.append({"formula": formula, "status": "known_in_database"})
                    continue
                check = self.check_formula_novelty(formula)
                formula_checks.append(check)
                if check["status"] == "novel_to_database":
                    formulas.append(formula)
                    formula_status[formula] = "novel_to_database"
                    data.setdefault("coverage", {})[formula] = {
                        source: {"status": "complete" if status == "no_match" else status}
                        for source, status in check["sources"].items()
                    }
                    if len(formulas) >= self.brief["generated_limit"]:
                        break
            formulas = list(dict.fromkeys(formulas))
        else:
            formulas = list(dict.fromkeys(formulas))
            formula_status = {formula: "user_specified" for formula in formulas}
        if not formulas:
            generation_gaps.append("novel_formulas_unavailable" if not self.brief["formulas"] else "candidate_formulas_unavailable")
        for index, formula in enumerate(formulas):
            count, extra = divmod(self.brief["generated_limit"], len(formulas))
            known = [item["structure"] for item in data["references"] if item["formula"] == formula]
            known_manifest = self.record(f"known-structures-{index}.json", known)
            result = self.call("crystal-generation", "generate-crystals",
                               ["--formula", formula, "--num-samples", str(count + (index < extra)), "--seed", str(index + 1),
                                "--known-manifest", known_manifest],
                               name=f"generate-{index}", inputs=[known_manifest, *[ref["path"] for ref in known]],
                               expected="generation.json")
            generation_receipt = self.receipts[-1]
            if result is None or result.get("status") == "partial":
                generation_gaps.append(formula)
            for row in (result or {}).get("structures", []):
                row["generation_receipt"] = generation_receipt
                row["formula"] = formula
                row["formula_novelty_status"] = formula_status.get(formula, "user_specified")
                row["formula_rationale"] = rationale_by_formula.get(formula)
                row["formula_evidence"] = evidence_by_formula.get(formula, [])
                rows.append(row)
                checked = self.call("crystal-generation", "validate-cif", ["--input", row["structure"]["path"]],
                                    name=f"{row['candidate_id']}-validate", inputs=[row["structure"]["path"]])
                if not checked:
                    row["failure"] = "CIF validation failed"
                elif self.novelty(row, "original", data, survey, accepted):
                    accepted.append(row)
        if not accepted:
            generation_gaps.append("no_valid_generated_structure")
        return {"candidates": rows, "survey": survey, "generation_gaps": generation_gaps,
                "formula_checks": formula_checks}

    def check_formula_novelty(self, formula):
        """Require complete exact-formula coverage before calling a formula new."""
        statuses = {}
        known = False
        incomplete = False
        for source in SOURCES:
            outcome = self.call("materials-search", "search-materials",
                                ["--formula", formula, "--limit", "1", "--sources", source],
                                name=f"formula-check-{formula}-{source}", expected="materials.json")
            if not outcome:
                statuses[source] = "incomplete"
                incomplete = True
                continue
            report = read_json(outcome["data"])
            coverage = report.get("coverage", {}).get(source, {})
            if report.get("records"):
                statuses[source] = "known"
                known = True
            elif coverage.get("status") != "complete":
                statuses[source] = "incomplete"
                incomplete = True
            else:
                statuses[source] = "no_match"
        status = "known_in_database" if known else "incomplete" if incomplete else "novel_to_database"
        return {"formula": formula, "status": status, "sources": statuses}

    def relaxation(self, row, pressure=0):
        structure = row["structure"]["path"]
        result = self.call("structure-optimization", "relax-structure",
                           ["--input", structure, "--fmax", "0.03", "--max-steps", "500", "--relax-cell",
                            "--pressure-gpa", str(pressure)], name=f"{row['candidate_id']}-relax-{pressure}",
                           inputs=[structure], expected="relaxation.json")
        if not result or result.get("converged") is not True:
            return None
        return {"relaxed_structure": result["structure_identity"],
                "relaxation": file_identity(Path(result["structure"]).parent / "relaxation.json")}

    def relax(self):
        data, generation = self.dependency("data"), self.dependency("generate")
        rows = generation["candidates"]
        systems = {"-".join(chemical_system(row["formula"])) for row in rows if not row.get("failure")}
        pool = {system: query for system, query in data.get("phase_references", {}).items() if system in systems}
        known_limit = self.brief["known_limit"]
        phase_limit = self.brief.get("phase_reference_limit", known_limit)
        selected, planned = select_references(pool, max(known_limit, phase_limit))
        phase_references = selected[:phase_limit]
        pressure = self.brief.get("pressure_GPa", 0)
        for row in selected:
            result = self.relaxation(row)
            if result:
                row.update(result, zero_pressure_relaxation=result["relaxation"])
                if pressure:
                    pressured = self.relaxation(row, pressure)
                    if pressured:
                        row.update(pressured)
                    else:
                        row["pressure_failure"] = "Reference relaxation at the requested pressure unavailable"
            else:
                row["failure"] = "Reference relaxation unavailable"
        data["relaxed_references"] = [dict(row, structure=row["relaxed_structure"]) for row in selected
                                      if row.get("relaxed_structure")]
        accepted = []
        for row in rows:
            if row.get("failure"):
                continue
            result = self.relaxation(row)
            if not result:
                row["failure"] = "MatterSim relaxation did not converge"
                continue
            row.update(result, zero_pressure_relaxation=result["relaxation"])
            if pressure:
                result = self.relaxation(row, pressure)
                if not result:
                    row["failure"] = "MatterSim relaxation at the requested pressure did not converge"
                    continue
                row.update(result)
            if self.novelty(row, "relaxed", data, generation["survey"], accepted):
                accepted.append(row)
        return {"candidates": rows, "references": selected[:known_limit], "phase_references": phase_references,
                "generation_gaps": generation.get("generation_gaps", []), "reference_groups": planned,
                "formula_checks": generation.get("formula_checks", []),
                "known_formulas": data.get("known_formulas", []), "formula_mode": data.get("formula_mode")}

    def stability(self):
        relaxation = self.dependency("relax")
        data = self.dependency("data")
        rows, references = relaxation["candidates"], relaxation["references"]
        selected = {ref["candidate_id"]: ref for ref in relaxation.get("phase_references", references)}
        operations = ["calculate-hull", "calculate-free-energy-hull"] if self.brief.get("finite_temperature") else ["calculate-hull"]
        for row in rows:
            if row.get("failure"):
                if row["failure"].startswith("MatterSim relaxation"):
                    assessments = {"hull": {"status": "not_assessed", "gaps": [{"reason": "candidate_relaxation_unavailable"}]}}
                    if self.brief.get("finite_temperature"):
                        assessments["free_energy_hull"] = assessments["hull"]
                    row["hull_assessments"] = assessments
                continue
            path = row["relaxed_structure"]["path"]
            result = self.call("phonon-analysis", "calculate-phonon", ["--input", path],
                               name=f"{row['candidate_id']}-phonon", inputs=[path], expected="phonon.json")
            if result and -0.05 <= result["min_frequency_THz"] < 0:
                result = self.call("phonon-analysis", "calculate-phonon",
                                   ["--input", path, "--supercell", "3", "3", "3", "--amplitude", "0.005"],
                                   name=f"{row['candidate_id']}-phonon-refined", inputs=[path], expected="phonon.json")
            if result:
                row["phonon"] = file_identity(Path(result["csv"]).parent / "phonon.json")
            system = chemical_system(row["formula"])
            system_id = "-".join(system)
            query = data.get("phase_references", {}).get(system_id)
            planned = relaxation.get("reference_groups", {}).get(system_id)
            for operation in operations:
                finite = operation == "calculate-free-energy-hull"
                kind = "free_energy_hull" if finite else "hull"
                relaxation_key = "relaxation" if finite else "zero_pressure_relaxation"
                phases, gaps = assess_references(system, query, planned, selected, finite_temperature=finite)
                if not row.get(relaxation_key):
                    gaps.append({"reason": "candidate_relaxation_unavailable"})
                if gaps:
                    row.setdefault("hull_assessments", {})[kind] = {"status": "not_assessed", "gaps": gaps}
                    continue
                manifest = {"candidate": {"id": row["candidate_id"], "formula": row["formula"],
                                          "relaxation": row[relaxation_key]},
                            "references": phases, "reference_coverage": "complete", "reference_query": query["query"],
                            "temperature_K": self.brief["temperature_K"], "pressure_GPa": self.brief.get("pressure_GPa", 0)}
                file = self.record(f"{row['candidate_id']}-{operation}.json", manifest)
                inputs = [file, manifest["reference_query"]["path"], manifest["candidate"]["relaxation"]["path"],
                          *[reference["relaxation"]["path"] for reference in manifest["references"]]]
                outcome = self.call("phase-stability", operation, ["--manifest", file],
                                    name=f"{row['candidate_id']}-{operation}", inputs=inputs, expected="stability.json")
                if outcome:
                    row[kind] = outcome["stability"]
                else:
                    row.setdefault("hull_assessments", {})[kind] = {"status": "not_assessed",
                                                                    "gaps": [{"reason": "calculation_failed"}]}
        return {"candidates": rows, "references": references, "phase_references": list(selected.values()),
                "generation_gaps": relaxation.get("generation_gaps", []),
                "formula_checks": relaxation.get("formula_checks", []),
                "known_formulas": data.get("known_formulas", []), "formula_mode": data.get("formula_mode")}

    def conductivity(self):
        from screening import research_evidence, evidence_failure, target_distance
        document = self.dependency("stability")
        rows = document["candidates"]
        eligible = []
        for row in rows:
            try:
                research_evidence(row, self.brief)
            except (OSError, ValueError, TypeError, KeyError, StopIteration) as error:
                row["transport_status"] = {"status": "not_eligible", "reason": evidence_failure(error)}
            else:
                eligible.append(row)
        if self.brief["temperature_K"] == 300:
            comparisons = [ref for ref in document["references"] if ref.get("relaxed_structure")]
            for row in [*eligible, *comparisons]:
                path = row["relaxed_structure"]["path"]
                result = self.call("thermal-conductivity", "predict-conductivity", ["--input", path, "--method", "both"],
                                   name=f"{row['candidate_id']}-predict", inputs=[path], expected="thermal_conductivity.json")
                if result:
                    row["prediction"] = file_identity(result["data"])
                    row["screening_value"] = next((value["thermal_conductivity_W_mK"] for value in result["results"]
                                                   if value["method"] == "kappa_p"), None)
                if row.get("screening_value") is None:
                    row["failure"] = "Required AI4Kappa screening unavailable"
                    if row in eligible:
                        row["transport_status"] = {"status": "not_eligible", "reason": row["failure"]}
            eligible = sorted((row for row in eligible if not row.get("failure")), key=lambda row: (
                target_distance(self.brief["target"], row["screening_value"]), row["candidate_id"]))
        limit = self.brief["transport_limit"]
        for row in eligible[limit:]:
            row["transport_budget_exhausted"] = True
            row["transport_status"] = {"status": "budget_exhausted", "reason": "Candidate was outside the approved transport budget"}
        timeout = self.brief.get("transport_timeout_seconds", TRANSPORT_TIMEOUT_SECONDS)
        for row in eligible[:limit]:
            path = row["relaxed_structure"]["path"]
            result = self.call("thermal-conductivity", "calculate-transport",
                               ["--input", path, "--temperature", str(self.brief["temperature_K"]),
                                "--timeout-seconds", str(timeout)],
                               name=f"{row['candidate_id']}-transport", inputs=[path], expected="transport.json",
                               timeout=timeout + TRANSPORT_LAUNCH_GRACE_SECONDS)
            if result:
                row["transport"] = result["transport"]
                if read_json(result["transport"]["path"]).get("converged") is True:
                    row["transport_status"] = {"status": "converged"}
                else:
                    row["transport_status"] = {"status": "not_converged", "reason": "Phono3py mesh or supercell convergence did not pass"}
            else:
                receipt = read_json(self.receipts[-1]["path"])
                status = receipt["execution_status"]
                row["transport_status"] = {"status": status if status in {"blocked", "timed_out"} else "failed",
                                           "reason": receipt["failure"] or "Phono3py transport did not produce a verified result"}
        return document

    def compare(self):
        data = self.dependency("conductivity")
        manifest = self.record("manifest.json", {"schema_version": 2, **self.brief, **data})
        artifact = None
        for operation, filename in (("check-results", "checks.json"), ("rank-candidates", "screening.json")):
            if not self.call("thermal-screening", operation, ["--manifest", manifest], inputs=[manifest], expected=filename):
                raise ValueError(f"Required screening operation failed: {operation}")
            receipt = read_json(self.receipts[-1]["path"])
            artifact = next(ref for ref in receipt["artifacts"] if ref["path"].endswith("/" + filename))
        return {"screening": artifact, "shortlist": read_json(artifact["path"])["shortlist"]}

    def experiment(self):
        plans = self.root / "experiment-drafts.json"
        entry = self.context["nodes"]["experiment-expert"]
        for ref in entry["artifacts"]:
            if ref["path"] == relative(plans) and file_identity(plans)["sha256"] == ref["sha256"]:
                valid = {row["candidate_id"] for row in self.dependency("compare")["shortlist"]}
                checked = {}
                for row in read_json(plans)["plans"]:
                    if row["candidate_id"] not in valid or row["candidate_id"] in checked:
                        continue
                    args = [row["plan"], row["evidence"]]
                    result = self.call("synthesis-planning", "check-plan", ["--plan", args[0], "--evidence", args[1]],
                                       name=row["candidate_id"], inputs=args, expected="checked-plan.json")
                    if result:
                        receipt = read_json(self.receipts[-1]["path"])
                        checked[row["candidate_id"]] = next(ref["path"] for ref in receipt["artifacts"]
                                                             if ref["path"].endswith("/checked-plan.json"))
                return {"plans": list(checked.values()), "missing": sorted(valid - checked.keys())}
        return {"plans": []}

    def report(self):
        screening = self.dependency("compare")["screening"]["path"]
        experiment = self.context["nodes"].get("experiment", {})
        plans = self.dependency("experiment")["plans"] if experiment.get("status") == "complete" else []
        literature = []
        for stage in ("literature", "literature-formulas"):
            if stage in self.context["nodes"]:
                self.dependency(stage)
                literature.append(relative(self.root / stage / "summary.json"))
        review = relative(self.root / "literature-review.json")
        review_refs = self.context["nodes"].get("literature-review", {}).get("artifacts", [])
        review = next((ref["path"] for ref in review_refs if ref["path"] == review
                       and file_identity(review)["sha256"] == ref["sha256"]), None)
        language = self.brief.get("report_language") or ("zh" if re.search(r"[\u3400-\u9fff]", self.brief["query"]) else "en")
        result = self.call("research-report", "compose-research-report",
                           ["--screening", screening, "--language", language, *(["--plans", *plans] if plans else []),
                            *(["--literature", *literature] if literature else []),
                            *(["--literature-review", review] if review else []),
                            *(["--bundle"] if self.brief.get("report_archive") else []),
                            *(["--experiment-requested"] if self.brief.get("experiment") else [])],
                           inputs=[screening, *plans, *literature, *([review] if review else [])], expected="report.json")
        if not result:
            raise ValueError("The required report operation failed")
        return result


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("stage", choices=OPERATIONS)
    parser.add_argument("workflow_key")
    args = parser.parse_args()
    if not re.fullmatch(r"thermal-[a-f0-9]{24}", args.workflow_key):
        raise ValueError("Invalid thermal workflow key")
    root = workspace_path(Path("results/research") / args.workflow_key, output=True)
    stage = Stage(args.stage, json.load(sys.stdin), root)
    with operation_lock(workspace_path(stage.output / "stage.lock", output=True)):
        if (root / "cancelled").is_file():
            raise RuntimeError("Thermal research was cancelled")
        result = getattr(stage, args.stage.replace("-", "_"))()
        result["skill_receipts"] = stage.receipts
        stage.record("summary.json", result)
        # Only small values are needed by conditions and the workflow status view.
        output = {"stage": args.stage, "summary": file_identity(stage.output / "summary.json"),
                  "has_candidates": bool(result.get("shortlist")), "skill_receipts": len(stage.receipts)}
        if args.stage == "data":
            output.update(source_summary=result["source_summary"], phase_coverage=result["phase_coverage"],
                          needs_candidate_formulas=result["needs_candidate_formulas"])
        print(json.dumps(output))


if __name__ == "__main__":
    try:
        main()
    except OperationBusy:
        raise SystemExit(BUSY_EXIT)
    except (OSError, ValueError, KeyError, TypeError, RuntimeError) as error:
        print(redact(str(error)), file=sys.stderr)
        raise SystemExit(1)
