"""Run approved, fixed skill operations for a thermal research workflow stage."""
import argparse
from contextlib import contextmanager
import hashlib
from importlib.metadata import distributions
import json
import os
from pathlib import Path
import re
import subprocess
import sys
from datetime import datetime, timezone

from common import PROJECT_ROOT, file_identity, read_json, redact, workspace_path, write_json

CORE = Path(__file__).resolve().parents[2]
SOURCES = ("cod", "mp", "oqmd", "aflow")
OPERATIONS = {
    "literature": {"literature-search": {"search-papers"}, "paper-analysis": {"download-paper", "extract-text"}},
    "data": {"materials-search": {"search-materials", "discover-materials"}},
    "generate": {"crystal-generation": {"generate-crystals", "validate-cif"}, "materials-novelty": {"check-novelty"}},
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

    def call(self, skill, operation, args, *, name="", inputs=(), expected=None):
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
                        self.receipts.append(file_identity(receipt_path))
                        return read_json(directory / "result.json") if record["usable"] else None
                except (OSError, ValueError, TypeError, KeyError):
                    pass
            env = dict(os.environ, SCIMESH_OUTPUT_DIR=str(directory), SCIMESH_WORKFLOW_ID=self.root.name,
                       SCIMESH_TASK_ID=f"{self.stage}-{name or operation}", SCIMESH_RUN_ID=fingerprint[:24],
                       PYTHONUTF8="1", PYTHONDONTWRITEBYTECODE="1")
            runner = skill_root / "scripts/runtime.py"
            result_path, execution_path = directory / "result.json", directory / "execution.json"
            # An earlier process may have terminated without a validated receipt.
            for path in (result_path, execution_path):
                path.unlink(missing_ok=True)
            directory.mkdir(parents=True, exist_ok=True)
            dispatch = directory / "dispatch.json"
            write_json(dispatch, {"status": "running", "skill": skill, "operation": operation,
                                  "run_id": env["SCIMESH_RUN_ID"], "inputs": identities})
            try:
                completed = subprocess.run([sys.executable, "-B", str(runner), "run", operation, *args],
                                           cwd=PROJECT_ROOT, env=env, capture_output=True,
                                           text=True, encoding="utf-8", errors="replace", timeout=1900)
                execution = read_json(execution_path) if execution_path.is_file() else {}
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
                failure = "" if usable else redact((execution.get("reason") or result.get("error") or completed.stderr)[-1800:])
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
                       "artifacts": artifacts, "usable": usable, "failure": failure}
            self.receipts.append(file_identity(write_json(receipt_path, receipt)))
            return result if usable else None

    def literature(self):
        return self.search_literature([self.brief["query"]])

    def literature_formulas(self):
        formulas = self.dependency("data")["formulas"]
        return self.search_literature([f"{formula} crystal structure polymorph" for formula in formulas])

    def search_literature(self, queries):
        catalogues, complete = [], True
        for index, query in enumerate(dict.fromkeys(queries)):
            found = self.call("literature-search", "search-papers",
                              ["--query", query, "--sources", "arxiv", "semantic_scholar", "--limit", "20"],
                              name=f"search-{index}", expected="papers.json")
            if found is None:
                complete = False
                continue
            catalogue = found.get("data") or found.get("papers_file")
            if not catalogue:
                # The catalogue filename is fixed by the registered operation.
                receipt = read_json(self.receipts[-1]["path"])
                catalogue = next(ref["path"] for ref in receipt["artifacts"] if ref["path"].endswith("/papers.json"))
            papers = read_json(catalogue).get("papers", [])
            if found.get("status") == "partial" or any(item.get("status") != "complete"
                                                        for item in found.get("coverage", {}).values()):
                complete = False
            for paper_index, paper in enumerate(papers):
                if not paper.get("pdf_url"):
                    continue
                name = f"paper-{index}-{paper_index}"
                downloaded = self.call("paper-analysis", "download-paper", ["--url", paper["pdf_url"], "--public-only"],
                                       name=f"download-{name}", expected="paper.pdf")
                if downloaded:
                    text = self.call("paper-analysis", "extract-text", ["--input", relative(downloaded["file"])],
                                     name=f"extract-{name}", inputs=[downloaded["file"]], expected="papers.json")
                    if text:
                        paper["fulltext"] = file_identity(Path(text["data"]).parent / "paper.txt")
            catalogues.append({"query": query, "catalogue": file_identity(catalogue), "papers": papers})
        return {"catalogues": catalogues, "search_complete": complete,
                "date": datetime.now(timezone.utc).date().isoformat()}

    def data(self):
        from pymatgen.core import Composition
        formulas = list(self.brief["formulas"])
        if not formulas:
            result = self.call("materials-search", "discover-materials",
                               ["--elements", *self.brief["required_elements"], "--sources", "mp", "--limit", "10"],
                               expected="materials.json")
            formulas = [row["formula"] for row in (result or {}).get("candidates", []) if row.get("formula")]
        formulas = list(dict.fromkeys(Composition(value, strict=True).reduced_formula for value in formulas))
        required, excluded = set(self.brief["required_elements"]), set(self.brief.get("excluded_elements", []))
        formulas = [value for value in formulas if required <= {element.symbol for element in Composition(value).elements}
                    and not excluded.intersection(element.symbol for element in Composition(value).elements)]
        formulas = formulas[:self.brief["generated_limit"]]
        endpoints = [element.symbol for value in formulas for element in Composition(value).elements]
        systems = sorted({tuple(sorted(element.symbol for element in Composition(value).elements)) for value in formulas})
        phase_coverage, competitors = {}, []
        for index, system in enumerate(systems):
            outcome = self.call("materials-search", "search-materials",
                                ["--chemical-system", *system, "--sources", "mp", "--limit", "100"],
                                name=f"competing-phases-{index}", expected="materials.json")
            phase_coverage["-".join(system)] = (outcome or {}).get("coverage", "missing")
            competitors.extend((outcome or {}).get("formulas", []))
        all_formulas = list(dict.fromkeys(Composition(value, strict=True).reduced_formula for value in
                            [*formulas, *endpoints, *self.brief.get("reference_formulas", []), *competitors]))
        references, coverage = [], {}
        for index, formula in enumerate(all_formulas):
            for source in SOURCES:
                result = self.call("materials-search", "search-materials",
                                   ["--formula", formula, "--sources", source, "--limit", "100"],
                                   name=f"query-{index}-{source}", expected="materials.json")
                report = read_json(result["data"]) if result else {}
                coverage.setdefault(formula, {})[source] = report.get("coverage", {}).get(source, {"status": "failed"})
                for row in report.get("records", []):
                    document = Path(result["data"]).parent / row["cif"] if row.get("cif") else None
                    if document is not None:
                        references.append({"formula": formula, "source": source, "id": row["source_id"],
                                           "structure": file_identity(document)})
        return {"formulas": formulas, "coverage": coverage, "phase_coverage": phase_coverage, "references": references}

    def novelty(self, row, stage, data, survey, peers):
        comparison = [item for item in data["references"] if item["formula"] == row["formula"]]
        comparison.extend(survey.get("references", []))
        if stage == "relaxed":
            comparison.extend(item for item in data.get("relaxed_references", []) if item["formula"] == row["formula"])
        comparison.extend({"source": "generated", "id": item["candidate_id"], "structure":
                           item["relaxed_structure"] if stage == "relaxed" else item["structure"]} for item in peers)
        structure = row["structure"] if stage == "original" else row["relaxed_structure"]
        coverage = dict(data["coverage"].get(row["formula"], {}), literature=survey["coverage"])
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
        data_review = self.expert_review("data-review", "data-review.json")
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
        rows, accepted, generation_gaps = [], [], []
        formulas = data["formulas"]
        if not self.brief["formulas"]:
            from pymatgen.core import Composition
            selected = {Composition(value, strict=True).reduced_formula for value in data_review["formulas"]}
            formulas = [formula for formula in formulas if formula in selected]
        if not formulas:
            generation_gaps.append("candidate_formulas_unavailable")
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
                rows.append(row)
                checked = self.call("crystal-generation", "validate-cif", ["--input", row["structure"]["path"]],
                                    name=f"{row['candidate_id']}-validate", inputs=[row["structure"]["path"]])
                if not checked:
                    row["failure"] = "CIF validation failed"
                elif self.novelty(row, "original", data, survey, accepted):
                    accepted.append(row)
        return {"candidates": rows, "survey": survey, "generation_gaps": generation_gaps}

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
        from pymatgen.analysis.structure_matcher import ElementComparator, StructureMatcher
        from pymatgen.core import Composition, Structure
        data, generation = self.dependency("data"), self.dependency("generate")
        references, seen, structures = [], set(), []
        matcher = StructureMatcher(comparator=ElementComparator(), attempt_supercell=True)
        ordered_pool = sorted(data["references"], key=lambda item: (len(Composition(item["formula"]).elements),
                                                                    item["formula"], item["source"], item["id"]))
        for item in ordered_pool:
            ref = item["structure"]
            if ref["sha256"] in seen:
                continue
            seen.add(ref["sha256"])
            structure = Structure.from_file(workspace_path(ref["path"]))
            if any(matcher.fit(previous, structure, symmetric=True) for previous in structures):
                continue
            structures.append(structure)
            references.append(dict(item, candidate_id="db-" + ref["sha256"][:16], origin_type="database"))
        kept = references[:self.brief["known_limit"]]
        pressure = self.brief.get("pressure_GPa", 0)
        for row in kept:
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
        data["relaxed_references"] = [dict(row, structure=row["relaxed_structure"]) for row in kept if row.get("relaxed_structure")]
        rows, accepted = generation["candidates"], []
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
        return {"candidates": rows, "references": kept, "generation_gaps": generation.get("generation_gaps", []),
                "omitted_reference_formulas": sorted({item["formula"] for item in references[len(kept):]})}

    def stability(self):
        from pymatgen.core import Composition
        relaxation = self.dependency("relax")
        data = self.dependency("data")
        rows, references = relaxation["candidates"], relaxation["references"]
        for row in rows:
            if row.get("failure"):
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
            system = set(Composition(row["formula"]).elements)
            system_id = "-".join(sorted(element.symbol for element in system))
            compatible = [ref for ref in references if set(Composition(ref["formula"]).elements) <= system]
            reference_coverage = not any(set(Composition(formula).elements) <= system
                                         for formula in relaxation["omitted_reference_formulas"])
            reference_coverage &= all(ref.get("relaxation") for ref in compatible)
            reference_coverage &= data["phase_coverage"].get(system_id) == "complete"
            reference_coverage &= all(any(coverage.get(source, {}).get("status") == "complete" for source in SOURCES)
                                      for formula, coverage in data["coverage"].items()
                                      if set(Composition(formula).elements) <= system)
            for operation in (["calculate-hull", "calculate-free-energy-hull"] if self.brief.get("finite_temperature")
                              else ["calculate-hull"]):
                finite = operation == "calculate-free-energy-hull"
                relaxation_key = "relaxation" if finite else "zero_pressure_relaxation"
                manifest = {"candidate": {"id": row["candidate_id"], "relaxation": row[relaxation_key]},
                            "references": [{"id": ref["candidate_id"], "relaxation": ref[relaxation_key]}
                                           for ref in compatible if ref.get(relaxation_key) and not (finite and ref.get("pressure_failure"))],
                            "reference_coverage": "complete" if reference_coverage and not (
                                finite and any(ref.get("pressure_failure") for ref in compatible)) else "incomplete",
                            "temperature_K": self.brief["temperature_K"], "pressure_GPa": self.brief.get("pressure_GPa", 0)}
                file = self.record(f"{row['candidate_id']}-{operation}.json", manifest)
                inputs = [file, manifest["candidate"]["relaxation"]["path"],
                          *[reference["relaxation"]["path"] for reference in manifest["references"]]]
                outcome = self.call("phase-stability", operation, ["--manifest", file],
                                    name=f"{row['candidate_id']}-{operation}", inputs=inputs, expected="stability.json")
                if outcome:
                    row["free_energy_hull" if finite else "hull"] = outcome["stability"]
        return {"candidates": rows, "references": references, "generation_gaps": relaxation.get("generation_gaps", [])}

    def conductivity(self):
        from screening import eligible_structure, target_distance
        document = self.dependency("stability")
        rows = document["candidates"]
        eligible = [row for row in rows if eligible_structure(row, self.brief)]
        if self.brief["temperature_K"] == 300:
            for row in [*eligible, *[ref for ref in document["references"] if ref.get("relaxed_structure")]]:
                path = row["relaxed_structure"]["path"]
                result = self.call("thermal-conductivity", "predict-conductivity", ["--input", path, "--method", "both"],
                                   name=f"{row['candidate_id']}-predict", inputs=[path], expected="thermal_conductivity.json")
                if result:
                    row["prediction"] = file_identity(result["data"])
                    row["screening_value"] = next((value["thermal_conductivity_W_mK"] for value in result["results"]
                                                   if value["method"] == "kappa_p"), None)
                if row.get("screening_value") is None:
                    row["failure"] = "Required AI4Kappa screening unavailable"
            eligible = sorted((row for row in eligible if not row.get("failure")), key=lambda row: (
                target_distance(self.brief["target"], row["screening_value"]), row["candidate_id"]))
        limit = self.brief["transport_limit"]
        for row in eligible[limit:]:
            row["transport_budget_exhausted"] = True
        for row in eligible[:limit]:
            path = row["relaxed_structure"]["path"]
            result = self.call("thermal-conductivity", "calculate-transport",
                               ["--input", path, "--temperature", str(self.brief["temperature_K"])],
                               name=f"{row['candidate_id']}-transport", inputs=[path], expected="transport.json")
            if result:
                row["transport"] = result["transport"]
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
        print(json.dumps({"stage": args.stage, "summary": file_identity(stage.output / "summary.json"),
                          "has_candidates": bool(result.get("shortlist")), "skill_receipts": len(stage.receipts)}))


if __name__ == "__main__":
    try:
        main()
    except OperationBusy:
        raise SystemExit(BUSY_EXIT)
    except (OSError, ValueError, KeyError, TypeError, RuntimeError) as error:
        print(redact(str(error)), file=sys.stderr)
        raise SystemExit(1)
