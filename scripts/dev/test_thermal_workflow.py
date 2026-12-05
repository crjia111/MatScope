"""Offline contract tests; fixture predictions are not scientific calculations."""
import importlib.util
import base64
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch
from urllib.parse import parse_qs, urlsplit
from zipfile import ZipFile

CORE = Path(__file__).resolve().parents[2] / "runtime/skills/core"
HAS_PYMATGEN = importlib.util.find_spec("pymatgen") is not None
PNG = base64.b64decode("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+aIp8AAAAASUVORK5CYII=")
CIF = """data_fixture
_cell_length_a 5.2
_cell_length_b 5.2
_cell_length_c 5.4
_cell_angle_alpha 90
_cell_angle_beta 90
_cell_angle_gamma 90
_symmetry_space_group_name_H-M 'P 1'
loop_
_atom_site_label
_atom_site_type_symbol
_atom_site_fract_x
_atom_site_fract_y
_atom_site_fract_z
Si1 Si 0 0 0
O1 O 0.25 0.25 0.25
O2 O 0.75 0.75 0.75
"""


def module(skill, name):
    scripts = CORE / skill / "scripts"
    for key in ("common", "screening", "planning", "runtime_assets", "http_client",
                "report_delivery", "thermal_publish", "thermal_sections", "document_text", "phase_references"):
        sys.modules.pop(key, None)
    sys.path.insert(0, str(scripts))
    try:
        spec = importlib.util.spec_from_file_location(skill.replace("-", "_") + "_" + Path(name).stem, scripts / name)
        loaded = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(loaded)
        return loaded
    finally:
        sys.path.remove(str(scripts))


class ThermalContracts(unittest.TestCase):
    def setUp(self):
        self.temporary = tempfile.TemporaryDirectory(prefix="matscope-thermal-test-")
        self.root = Path(self.temporary.name).resolve()
        self.environment = patch.dict(os.environ, {"SCIMESH_WORKSPACE_ROOT": str(self.root)}, clear=False)
        self.environment.start()
        self.checker = module("thermal-screening", "screening.py")
        self.common = sys.modules["common"]
        self.manifest = {"schema_version": 1, "required_elements": ["Si"], "target": {"kind": "point", "value": 5}, "candidates": []}

    def tearDown(self):
        self.environment.stop()
        self.temporary.cleanup()

    def put(self, name, value):
        path = self.root / "results" / name
        path.parent.mkdir(parents=True, exist_ok=True)
        if isinstance(value, bytes):
            path.write_bytes(value)
        else:
            path.write_text(json.dumps(value) if not isinstance(value, str) else value, encoding="utf8")
        return self.common.file_identity(path)

    def candidate(self, ident, value, origin="database", *, converged=True):
        original = self.put(ident + "/original.cif", "fixture original " + ident)
        relaxed = self.put(ident + "/relaxed.cif", CIF.replace("data_fixture", f"data_{ident}"))
        relaxation = self.put(ident + "/relaxation.json", {"converged": converged, "input_identity": original,
            "structure_identity": relaxed, "fmax_eV_A": .03, "final_max_force_eV_A": .02})
        rows = [{"input": str(self.root / relaxed["path"]), "input_identity": relaxed,
                 "elements": ["Si", "O"], "temperature_K": 300, "method": method,
                 "thermal_conductivity_W_mK": value + offset, "bulk_GPa": 100, "shear_GPa": 40}
                for method, offset in (("kappa_p", 0), ("kappa_mtp", 2))]
        prediction = self.put(ident + "/prediction.json", {"status": "completed", "rows": rows,
                               "model_identities": {"fixture": {"sha256": "a" * 64}}})
        record = {"candidate_id": ident, "formula": "SiO2", "elements": ["Si", "O"], "origin_type": origin,
                  "structure": original, "relaxation": relaxation, "prediction": prediction,
                  "origins": [{"source": "fixture", "source_id": ident}], "synthesis_evidence": []}
        if origin == "generated":
            record["generation"] = {"seed": 1337, "model": "fixture"}
            record["formula_novelty_status"] = "novel_to_database"
            record["formula_rationale"] = "Fixture formula proposed from checked evidence"
            record["formula_evidence"] = [{"source": "fixture", "id": ident}]
        self.manifest["candidates"].append(record)
        return record

    def test_point_target_never_invents_a_tolerance(self):
        self.candidate("a", 4)
        result = self.checker.screen(self.manifest)
        self.assertEqual(result["shortlist"][0]["match"], "nearest_prediction")
        self.assertEqual(result["shortlist"][0]["relative_deviation"], .2)
        self.assertEqual(result["shortlist"][0]["predictions_W_mK"], {"kappa_p": 4, "kappa_mtp": 6})

    def research_fixture(self):
        row = self.candidate("generated", 4, origin="generated")
        relaxed = self.common.file_identity(self.root / "results/generated/relaxed.cif")
        relaxation = self.common.read_json(row["relaxation"]["path"])
        relaxation["model_sha256"] = "a" * 64
        row["relaxation"] = self.put("generated/relaxation.json", relaxation)
        row["relaxed_structure"] = relaxed
        generated = self.put("generation.json", {"structures": [{"candidate_id": row["candidate_id"], "structure": row["structure"]}]})
        row["generation_receipt"] = self.put("generation-receipt.json", {"skill": "crystal-generation",
            "operation": "generate-crystals", "usable": True, "artifacts": [generated]})
        coverage = {name: {"status": "complete"} for name in ("literature", "cod", "mp", "oqmd", "aflow")}
        for step, structure in (("original", row["structure"]), ("relaxed", relaxed)):
            row[f"{step}_novelty"] = self.put(f"{step}-novelty.json", {"candidate_id": row["candidate_id"],
                "stage": step, "structure": structure, "novelty_status": "no_equivalent_found",
                "coverage": coverage, "manifest": self.put(f"{step}-novelty-manifest.json", {"stage": step})})
        dispersion = self.put("dispersion.csv", "frequency_THz\n0\n1\n")
        plot = self.put("generated/dispersion.png", PNG)
        row["phonon"] = self.put("phonon.json", {"status": "completed", "input_identity": relaxed,
                                               "csv_identity": dispersion, "plot_identity": plot})
        row["hull"] = self.put("hull.json", {"candidate_id": row["candidate_id"], "temperature_K": 0,
            "pressure_GPa": 0, "stable_on_hull": True, "structure": relaxed, "model_sha256": "a" * 64,
            "energy_above_hull_eV_per_atom": 0,
            "manifest": self.put("hull-manifest.json", {}), "phases": [{"structure": relaxed, "relaxation": row["relaxation"]}]})
        transport = {"input_identity": relaxed, "method": "phono3py_rta", "temperature_K": 300,
                     "unit": "W/(m K)", "thermal_conductivity_W_mK": 5.0,
                     "model_sha256": "a" * 64, "converged": True}
        row["transport"] = self.put("transport.json", transport)
        self.manifest.update(schema_version=2, temperature_K=300)
        return row, transport

    def research_report(self, *args):
        manifest = self.put("manifest.json", self.manifest)
        screening = self.put("screening.json", dict(self.checker.screen(self.manifest), manifest=manifest))
        report = module("research-report", "compose_research_report.py")
        with patch.object(sys, "argv", ["compose_research_report.py", "--screening", screening["path"],
                                         "--out-dir", "results/report", *args]):
            return report.run()

    @unittest.skipUnless(HAS_PYMATGEN, "Pymatgen is needed to round-trip crystal structures")
    def test_report_publishes_portable_structures_figures_and_audit(self):
        from pymatgen.core import Structure

        row, _ = self.research_fixture()
        hidden = self.candidate("excluded-candidate", 99, origin="generated")
        hidden["failure"] = "original structure matches a known structure or generated peer"
        self.manifest["query"] = "筛选低热导率 SiO2"
        catalogue = self.put("papers.json", {"papers": []})
        literature = self.put("literature.json", {"search_complete": True, "catalogues": [{
            "query": "SiO2", "catalogue": catalogue, "papers": [
                {"paper_id": "paper-a", "title": "Example study", "abstract": "A fixture abstract.",
                 "url": "https://example.org/paper"},
            ],
        }]})
        args = ("--language", "zh", "--literature", literature["path"], "--bundle")
        result = self.research_report(*args)
        self.assertEqual(result["status"], "completed")
        self.assertEqual(result["recommendations"], ["generated"])
        output = self.root / "results/report"
        text = (output / "report.md").read_text(encoding="utf8")
        self.assertIn("摘要与核心结论", text)
        self.assertIn("仅摘要", text)
        self.assertIn("figures/generated_phonon.png", text)
        self.assertIn("structures/generated_pymatgen.json", text)
        for unwanted in ("实验合成与表征验证方案", "excluded-candidate", "results/", "κL(T)", str(self.root)):
            self.assertNotIn(unwanted, text)
        evidence = self.common.read_json(result["evidence_chain"]["path"])
        self.assertEqual(len(evidence["candidates"]), 2)
        self.assertEqual(evidence["papers"]["paper-a"]["abstract"], "A fixture abstract.")
        self.assertEqual(evidence["candidates"][0]["structure"], row["structure"])
        with ZipFile(output / "report.zip") as bundle:
            self.assertEqual(set(bundle.namelist()), {"report.md", "figures/generated_phonon.png",
                                                     "structures/generated.cif", "structures/generated_pymatgen.json"})
            cif = Structure.from_str(bundle.read("structures/generated.cif").decode(), fmt="cif")
            self.assertEqual(cif, Structure.from_dict(json.loads(bundle.read("structures/generated_pymatgen.json"))))
            for name in bundle.namelist():
                self.assertEqual(bundle.read(name), (output / name).read_bytes())
        self.assertEqual(result["archive"], self.research_report(*args)["archive"])
        requested = self.research_report(*args, "--experiment-requested")
        self.assertEqual(requested["status"], "partial")
        self.assertIn("实验合成与表征验证方案", (output / "report.md").read_text(encoding="utf8"))

    def test_report_distinguishes_completed_zero_hits_and_missing_evidence(self):
        row, transport = self.research_fixture()
        row["transport"] = self.put("transport.json", dict(transport, thermal_conductivity_W_mK=12))
        self.manifest["target"] = {"kind": "range", "min": 4, "max": 6}
        result = self.research_report()
        self.assertEqual(result["status"], "completed")
        self.assertEqual(result["recommendations"], [])
        text = (self.root / result["report"]["path"]).read_text(encoding="utf8")
        self.assertIn("Possible low-thermal-conductivity materials", text)
        self.assertIn("Possible material", text)
        del row["transport"]
        result = self.research_report()
        self.assertEqual(result["status"], "partial")
        self.assertIn("unresolved_screening", result["incomplete_reasons"])

    def test_report_explains_unassessed_hulls_for_unresolved_candidates(self):
        row, _ = self.research_fixture()
        del row["hull"]
        row["hull_assessments"] = {"hull": {"status": "not_assessed", "gaps": [
            {"reason": "reference_query_incomplete", "detail": "timeout"},
            {"reason": "reference_budget_exhausted", "formulas": ["Si", "SiO2"]},
        ]}}
        result = self.research_report("--language", "zh")
        self.assertEqual(result["status"], "partial")
        text = (self.root / result["report"]["path"]).read_text(encoding="utf8")
        for message in ("静态凸包 · 评估待补充", "请求超时", "参考相弛豫预算耗尽 — Si, SiO2"):
            self.assertIn(message, text)
        evidence = self.common.read_json(result["evidence_chain"]["path"])
        self.assertEqual(evidence["candidates"][0]["hull_assessments"], row["hull_assessments"])

    def test_literature_gap_allows_transport_but_leaves_candidate_exploratory(self):
        row, _ = self.research_fixture()
        for step in ("original", "relaxed"):
            file = row[f"{step}_novelty"]["path"]
            novelty = self.common.read_json(file)
            novelty["coverage"]["literature"]["status"] = "incomplete"
            novelty.update(gaps=["literature"], novelty_status="incomplete")
            row[f"{step}_novelty"] = self.put(f"{step}-novelty.json", novelty)
        transport = row.pop("transport")
        prediction = row.pop("prediction")
        workflow = module("thermal-screening", "research_workflow.py")
        brief = dict(self.manifest, transport_limit=1)
        stage = workflow.Stage("conductivity", {"inputs": {"brief": brief}}, self.root / "results/research/thermal-fixture")
        with patch.dict(sys.modules, {"screening": self.checker}), \
             patch.object(stage, "dependency", return_value={"candidates": [row], "references": []}), \
             patch.object(stage, "call", side_effect=[{"data": prediction["path"], "results": self.common.read_json(prediction["path"])["rows"]},
                                                    {"transport": transport}]) as call:
            stage.conductivity()
        self.assertEqual([item.args[1] for item in call.call_args_list], ["predict-conductivity", "calculate-transport"])
        screened = self.checker.screen(self.manifest)
        self.assertEqual(screened["shortlist"], [])
        lead, = screened["generated_alternatives"]
        self.assertEqual((lead["literature_status"], lead["thermal_conductivity_W_mK"]), ("incomplete", 5.0))
        result = self.research_report("--language", "zh")
        self.assertEqual(result["status"], "partial")
        report = (self.root / result["report"]["path"]).read_text(encoding="utf8")
        self.assertIn("可能的低热导材料", report)
        self.assertIn("局限性", report)
        self.assertIn("文献覆盖正在扩展", report)

    def test_host_transport_receipts_keep_terminal_status_and_budget(self):
        workflow = module("thermal-screening", "research_workflow.py")
        for status in ("converged", "blocked", "timed_out", "failed", "not_converged", "not_eligible"):
            with self.subTest(status=status):
                row, _ = self.research_fixture()
                row.pop("transport")
                brief = dict(self.manifest, temperature_K=350, transport_limit=1, transport_timeout_seconds=9000)
                stage = workflow.Stage("conductivity", {"inputs": {"brief": brief}}, self.root / "results" / status)
                if status == "not_eligible":
                    del row["hull"]

                def run(command, cwd, env, timeout):
                    self.assertEqual(command[-2:], ["--timeout-seconds", "9000"])
                    self.assertGreater(timeout, 9000)
                    directory = Path(env["SCIMESH_OUTPUT_DIR"])
                    successful = status in {"converged", "not_converged"}
                    workflow.write_json(directory / "execution.json", {
                        "status": "succeeded" if successful else status,
                        "run_id": env["SCIMESH_RUN_ID"], "reason": status + " fixture",
                    })
                    if successful:
                        transport = workflow.write_json(directory / "transport.json", {"converged": status == "converged"})
                        workflow.write_json(directory / "result.json", {"status": "completed",
                            "transport": self.common.file_identity(transport), "execution_context": {
                                "run_id": env["SCIMESH_RUN_ID"], "task_id": env["SCIMESH_TASK_ID"],
                                "workflow_id": env["SCIMESH_WORKFLOW_ID"],
                            }})
                    return subprocess.CompletedProcess(command, 0 if successful else 1, "", "")

                with patch.dict(sys.modules, {"screening": self.checker}), \
                     patch.object(stage, "dependency", return_value={"candidates": [row], "references": []}), \
                     patch.object(workflow, "run_bounded", side_effect=run) as launch:
                    stage.conductivity()
                self.assertEqual(row["transport_status"]["status"], status)
                self.assertEqual(launch.call_count, 0 if status == "not_eligible" else 1)
                if status == "not_eligible":
                    self.assertIn("hull", row["transport_status"]["reason"])

    def test_transport_doctor_names_missing_and_incompatible_versions(self):
        runtime = module("thermal-screening", "runtime.py")
        packages = {"mattersim": ["1.2.2", True], "phonopy": ["2.49.0", True]}
        probe = subprocess.CompletedProcess([], 0, json.dumps(packages), "")
        with patch.object(runtime.subprocess, "run", return_value=probe):
            missing = runtime.transport_dependencies(Path(sys.executable), "cpu")
        self.assertEqual(len(missing), 2)
        self.assertIn("install phono3py==3.26.0", missing[0])
        self.assertIn("requires phonopy>=2.48,<2.49", missing[1])

    def test_report_names_transport_timeout(self):
        row, _ = self.research_fixture()
        del row["transport"]
        row["transport_status"] = {"status": "timed_out", "reason": "Phono3py transport budget expired"}
        result = self.research_report("--language", "zh")
        text = (self.root / result["report"]["path"]).read_text(encoding="utf8")
        self.assertEqual(result["status"], "partial")
        self.assertIn("输运计算超时", text)

    @unittest.skipUnless(os.name == "nt", "Windows paths")
    def test_science_runner_converts_only_the_python_launch_path(self):
        runtime = module("thermal-screening", "runtime.py")
        root = Path(r"\\?\D:\Materials Research\凸包")
        self.assertEqual(runtime.project_python(root), Path(r"D:\Materials Research\凸包\.venv\Scripts\python.exe"))
        share = Path(r"\\?\UNC\server\share\Materials Research")
        self.assertEqual(runtime.project_python(share), Path(r"\\server\share\Materials Research\.venv\Scripts\python.exe"))

    def test_report_uses_only_located_literature_benchmarks(self):
        row, transport = self.research_fixture()
        row["transport"] = self.put("transport.json", dict(transport, thermal_conductivity_W_mK=12))
        self.manifest["target"] = {"kind": "range", "min": 4, "max": 6}
        passage = "We measured the lattice thermal conductivity of SiO2 as 2.0 W/(m K) at 300 K."
        paper = {"paper_id": "p", "title": "Benchmark", "url": "https://example.org/p",
                 "fulltext": self.put("paper.txt", passage)}
        catalogue = self.put("papers.json", {"papers": [paper]})
        literature = self.put("literature.json", {"search_complete": True, "catalogues": [{
            "query": "SiO2", "catalogue": catalogue, "papers": [paper],
        }], "formula_evidence": {"SiO2": {"direct_papers": ["p"]}, "AgBiSe2": {"related_papers": ["p"]}}})
        located = {"paper_id": "p", "formula": "SiO2", "property": "lattice", "evidence_type": "measured",
                   "temperature_K": 300, "conductivity_W_mK": 2, "source_unit": "W/(m K)",
                   "start": 0, "end": len(passage)}
        review = self.put("review.json", {"status": "complete", "thermal_benchmarks": [
            located, dict(located, conductivity_W_mK=20),
        ]})
        result = self.research_report("--literature", literature["path"], "--literature-review", review["path"])
        text = (self.root / result["report"]["path"]).read_text(encoding="utf8")
        self.assertIn("| SiO2 | 1 | 0 | 1 | 1 |", text)
        self.assertIn("| AgBiSe2 | 0 | 1 | 0 | 0 |", text)
        self.assertIn("| SiO2 | 300 | 2 | Measured | [1] |", text)
        self.assertNotIn("| 20 | Measured", text)
        self.assertIn("unverified_literature_benchmarks", result["incomplete_reasons"])

    def test_generic_publish_rejects_operational_content_and_packages_from_manifest(self):
        draft = self.put("draft.md", "# Research objective\n\n## Findings\n\nSee [Source](https://doi.org/10.1000/test).")
        figure = self.put("draft/figures/actual.png", PNG)
        report = module("research-report", "publish_report.py")
        args = ["publish_report.py", "--input", draft["path"], "--out-dir", "results/report"]
        with patch.object(sys, "argv", [*args, "--attachment", figure["path"]]):
            result = report.run()
        with patch.object(sys, "argv", ["publish_report.py", "--report-json", result["report_json"]["path"],
                                         "--out-dir", "results/archive"]):
            archive = report.run()
            with ZipFile(self.root / archive["archive"]["path"]) as bundle:
                self.assertEqual(set(bundle.namelist()), {"report.md", "figures/actual.png"})
            self.put("report/figures/actual.png", b"changed")
            with self.assertRaisesRegex(ValueError, "missing or changed"):
                report.run()
        for detail in ("Traceback (most recent call last):", "- run-id：`run-1`", "HTTP 429",
                       "## 9. 反思", "`calculations/phonon-summary.json`", "Used run_science_skill."):
            with self.subTest(detail=detail):
                self.put("draft.md", "# Report\n\n" + detail + "\n")
                with patch.object(sys, "argv", args), self.assertRaisesRegex(ValueError, "operational content"):
                    report.run()

    def test_literature_writer_publishes_template_with_checked_citations(self):
        papers = self.put("papers.json", {"papers": [{"paper_id": "p1", "title": "Source",
                           "abstract": "Published abstract.", "url": "https://example.org/paper"}]})
        report = module("research-report", "write_report.py")
        draft = "# Study\n\n## Objective\n\nCompare results.\n\n## Findings\n\nSee [p1].\n\n" \
                "## Evidence\n\nAbstract only.\n\n## Limitations\n\nFull text was unavailable."
        with patch.object(sys, "argv", ["write_report.py", "--papers", papers["path"], "--topic", "Study",
                                        "--language", "English", "--out-dir", "results/report"]), \
                patch.object(report, "complete", return_value=(draft, {})):
            result = report.run()
        markdown = Path(result["report"]).read_text(encoding="utf8")
        self.assertIn("See [1].", markdown)
        self.assertIn("## References\n\n1. [Source](https://example.org/paper) (abstract only)", markdown)
        self.assertEqual([entry["path"] for entry in result["delivery_files"]], ["results/report/report.md"])

    def test_research_shortlist_needs_generated_origin_novelty_and_transport(self):
        row, transport = self.research_fixture()
        known = self.candidate("known", 5)
        self.manifest["references"] = [known]
        result = self.checker.screen(self.manifest)
        self.assertEqual([item["candidate_id"] for item in result["shortlist"]], ["generated"])
        self.assertEqual([item["candidate_id"] for item in result["references"]], ["known"])
        first = row["relaxed_novelty"]
        novelty = self.common.read_json(first["path"])
        for state in ("equivalent", "incomplete"):
            row["relaxed_novelty"] = self.put("relaxed-novelty-bad.json", dict(novelty, novelty_status=state))
            self.assertEqual(self.checker.screen(self.manifest)["shortlist"], [])
        row["relaxed_novelty"] = first
        row["transport"] = self.put("unconverged-transport.json", dict(transport, converged=False))
        self.assertEqual(self.checker.screen(self.manifest)["shortlist"], [])
        row["transport"] = self.put("wrong-candidate-transport.json", dict(transport, input_identity=known["structure"]))
        self.assertEqual(self.checker.screen(self.manifest)["shortlist"], [])

    def test_auto_formula_screen_rejects_reduced_formula_already_in_database(self):
        row, _ = self.research_fixture()
        self.manifest["known_formulas"] = ["Si4O8"]
        screened = self.checker.screen(self.manifest)
        self.assertEqual(screened["shortlist"], [])
        self.assertIn("checked novel formula", screened["unresolved"][0]["reason"])

    def test_user_formula_exception_keeps_explicit_provenance(self):
        row, _ = self.research_fixture()
        row["formula_novelty_status"] = "user_specified"
        self.manifest.update(formula_mode="user_specified", formulas=["SiO2"])
        self.assertEqual([item["candidate_id"] for item in self.checker.screen(self.manifest)["shortlist"]],
                         ["generated"])

    def test_formula_novelty_requires_complete_source_checks_and_rejects_any_hit(self):
        workflow = module("thermal-screening", "research_workflow.py")
        stage = workflow.Stage("generate", {"inputs": {"brief": {}}}, self.root / "results/formula-check")
        reports = {}
        for source in workflow.SOURCES:
            status = "incomplete" if source == "cod" else "complete"
            records = [{"source_id": "existing"}] if source == "mp" else []
            reports[source] = self.put(f"formula-check/{source}.json", {
                "coverage": {source: {"status": status}}, "records": records,
            })

        def check(_skill, _operation, args, **_options):
            source = args[args.index("--sources") + 1]
            return {"data": reports[source]["path"]}

        with patch.object(stage, "call", side_effect=check):
            result = stage.check_formula_novelty("Si2C")
        self.assertEqual(result["status"], "known_in_database")
        self.assertEqual(result["sources"]["mp"], "known")

        reports["mp"] = self.put("formula-check/mp-empty.json", {
            "coverage": {"mp": {"status": "complete"}}, "records": [],
        })
        with patch.object(stage, "call", side_effect=check):
            result = stage.check_formula_novelty("Si2C")
        self.assertEqual(result["status"], "incomplete")
        self.assertEqual(result["sources"]["cod"], "incomplete")

    def test_formula_key_normalizes_reduced_and_subscript_forms(self):
        self.assertEqual(self.checker.formula_key("Si4O8"), self.checker.formula_key("SiO2"))
        self.assertEqual(self.checker.formula_key("Ag₂Sb₂"), self.checker.formula_key("AgSb"))

    def test_stage_requires_terminal_receipt_and_rechecks_artifact_hashes(self):
        workflow = module("thermal-screening", "research_workflow.py")
        root = self.root / "results/research/thermal-fixture"
        context = {"inputs": {"brief": {}}}
        stage = workflow.Stage("compare", context, root)
        attempts = 0

        def invoke(argv, *, env, **kwargs):
            nonlocal attempts
            attempts += 1
            output = Path(env["SCIMESH_OUTPUT_DIR"])
            workflow.write_json(output / "checks.json", {})
            workflow.write_json(output / "result.json", {"status": "completed", "execution_context": {
                "run_id": env["SCIMESH_RUN_ID"], "workflow_id": env["SCIMESH_WORKFLOW_ID"], "task_id": env["SCIMESH_TASK_ID"]}})
            if attempts > 1:
                workflow.write_json(output / "execution.json", {"run_id": env["SCIMESH_RUN_ID"], "status": "succeeded"})
            return subprocess.CompletedProcess(argv, 0, "", "")

        with patch.object(workflow.subprocess, "run", side_effect=invoke):
            call = lambda: stage.call("thermal-screening", "check-results", [], expected="checks.json")
            self.assertIsNone(call())
            self.assertEqual(call()["status"], "completed")
            self.assertEqual(call()["status"], "completed")
            self.assertEqual(attempts, 2)
            receipt = workflow.read_json(stage.receipts[-1]["path"])
            checks = next(ref for ref in receipt["artifacts"] if ref["path"].endswith("checks.json"))
            workflow.write_json(checks["path"], {"changed": True})
            self.assertEqual(call()["status"], "completed")
            self.assertEqual(attempts, 3)

    def test_keyless_paper_adapters_normalize_dois_and_only_offer_open_pdfs(self):
        providers = module("literature-search", "literature/providers.py")
        article = {"DOI": "10.1000/EXAMPLE", "title": ["Thermal transport"],
                   "issued": {"date-parts": [[2022]]}, "author": [{"given": "A.", "family": "Researcher"}],
                   "link": [{"URL": "https://example.org/publisher.pdf", "content-type": "application/pdf",
                             "content-version": "vor"},
                            {"URL": "https://example.org/manuscript/pdf", "content-type": "unspecified",
                             "content-version": "am"}],
                   "license": [{"URL": "https://creativecommons.org/licenses/by/4.0/", "content-version": "am",
                                "start": {"date-time": "2022-01-01T00:00:00Z"}}]}
        repository_record = {"doi": "https://doi.org/10.1000/example", "titles": [{"title": "Thermal transport"}],
                             "types": {"resourceTypeGeneral": "Preprint"}, "publicationYear": 2022,
                             "creators": [{"name": "A. Researcher"}], "contentUrl": ["https://example.org/preprint.pdf"]}
        dataset = {**repository_record, "doi": "10.1000/data", "types": {"resourceTypeGeneral": "Dataset"}}
        with patch.object(providers, "request", side_effect=[
            {"status": "ok", "message": {"items": [article]}},
            {"data": [{"attributes": repository_record}, {"attributes": dataset}]},
        ]) as request:
            crossref, = providers.crossref("AgSbTe2 thermal conductivity", 11, offset=10)
            datacite, = providers.datacite("AgSbTe2 thermal conductivity", 11)
        crossref_url, datacite_url = [urlsplit(call.args[0]) for call in request.call_args_list]
        self.assertEqual((crossref_url.hostname, datacite_url.hostname), ("api.crossref.org", "api.datacite.org"))
        self.assertEqual(parse_qs(crossref_url.query)["filter"], ["type:journal-article"])
        self.assertEqual(parse_qs(crossref_url.query)["offset"], ["10"])
        self.assertIn('"AgSbTe2" AND "thermal"', parse_qs(datacite_url.query)["query"][0])
        self.assertTrue(all(call.kwargs == {"timeout": 15} for call in request.call_args_list))
        self.assertEqual(crossref["paper_id"], datacite["paper_id"])
        self.assertEqual(crossref["pdf_url"], "https://example.org/manuscript/pdf")
        self.assertTrue(crossref["open_access_hint"])
        self.assertIsNone(datacite["pdf_url"])

    def test_first_literature_stage_keeps_keyless_coverage_and_deduplicates(self):
        workflow = module("thermal-screening", "research_workflow.py")
        stage = workflow.Stage("literature", {"inputs": {"brief": {"query": "Low thermal conductivity",
                               "reference_formulas": ["AgSbTe2", "AgSbSe2", "AgSbTe2"]}}},
                               self.root / "results/research/thermal-literature")
        topic, telluride, selenide = "Low thermal conductivity", "AgSbTe2 thermal conductivity", "AgSbSe2 thermal conductivity"
        paper = {"paper_id": "doi:10.1000/example", "doi": "10.1000/example", "title": "Thermal transport in AgSbTe2"}
        pdf = "https://example.org/public.pdf"
        responses = {
            (telluride, "crossref"): [], (selenide, "crossref"): "api.crossref.org returned HTTP 403",
            (topic, "crossref"): [paper], (telluride, "datacite"): [{**paper, "pdf_url": pdf}],
            (selenide, "datacite"): [], (topic, "datacite"): "api.datacite.org returned HTTP 429",
        }

        def call(skill, operation, args, *, name, expected=None, timeout):
            if operation == "download-paper":
                if args[0] == "--url":
                    self.assertEqual(args, ["--url", pdf, "--public-only"])
                    stage.receipts.append(self.put(f"{name}/receipt.json", {"failure": "HTTP 403"}))
                    return None
                self.assertEqual(args, ["--doi", paper["doi"], "--public-only"])
                return {"status": "no_results"}
            self.assertEqual((skill, operation, args[-1], expected),
                             ("literature-search", "search-papers", "10", "papers.json"))
            self.assertGreater(timeout, 0)
            self.assertLessEqual(timeout, 15)
            response = responses[args[1], args[3]]
            if isinstance(response, str):
                stage.receipts.append(self.put(f"{name}/receipt.json", {"failure": response}))
                return None
            catalogue = self.put(f"{name}/papers.json", {"papers": response})
            return {"data": catalogue["path"], "coverage": {args[3]: {"status": "complete"}}}

        with patch.object(stage, "call", side_effect=call) as operation:
            result = stage.literature()
        self.assertEqual([(item.args[2][1], item.args[2][3]) for item in operation.call_args_list[:-2]], list(responses))
        self.assertEqual([row["status"] for row in result["source_results"]],
                         ["no_results", "failed", "complete", "complete", "no_results", "failed"])
        self.assertEqual([row.get("http_status") for row in result["source_results"] if row["status"] == "failed"], [403, 429])
        self.assertFalse(result["search_complete"])
        retained, = [row for catalogue in result["catalogues"] for row in catalogue["papers"]]
        self.assertEqual(retained["sources"], ["crossref", "datacite"])
        self.assertEqual(retained["queries"], [topic, telluride])
        self.assertNotIn("fulltext", retained)

    def test_first_literature_stage_distinguishes_total_failure_from_exhausted_budget(self):
        workflow = module("thermal-screening", "research_workflow.py")
        stage = workflow.Stage("literature", {"inputs": {"brief": {"query": "Thermal conductivity",
                               "reference_formulas": ["AgSbSe2"]}}}, self.root / "results/research/thermal-literature")
        receipt = self.put("timeout-receipt.json", {"failure": "Query timed out"})
        stage.receipts.append(receipt)
        with patch.object(stage, "call", return_value=None) as call, \
             patch.object(workflow, "monotonic", side_effect=[0, 0, 15, 90, 90]):
            result = stage.literature()
        self.assertEqual(call.call_count, 2)
        self.assertEqual(result["catalogues"], [])
        self.assertFalse(result["search_complete"])
        self.assertEqual([(row["status"], row["reason"]) for row in result["source_results"]],
                         [("failed", "timeout")] * 2 + [("skipped", "budget_exhausted")] * 2)

    def test_first_literature_stage_prioritizes_reference_pdfs_and_checks_extracted_text(self):
        workflow = module("thermal-screening", "research_workflow.py")
        stage = workflow.Stage("literature", {"inputs": {"brief": {"query": "Low thermal conductivity",
                               "reference_formulas": ["AgSbSe2"]}}}, self.root / "results/research/thermal-literature")
        papers = [{"paper_id": f"doi:10.1000/{index}", "pdf_url": f"https://example.org/{index}.pdf",
                   "title": "Thermal conductivity of AgSbSe₂" if index == 6 else "Thermal conductivity"}
                  for index in range(7)]
        downloads = []

        def call(_skill, operation, args, *, name, **_options):
            if operation == "search-papers":
                matches = []
                if args[3] == "crossref":
                    matches = papers[-1:] if args[1].startswith("AgSbSe2") else papers[:-1]
                catalogue = self.put(f"{name}/papers.json", {"papers": matches})
                return {"data": catalogue["path"], "coverage": {args[3]: {"status": "complete"}}}
            if operation == "download-paper":
                downloads.append(args[1])
                return {"file": self.put(f"{name}/paper.pdf", "%PDF-")["path"]}
            if args[1].endswith("download-paper-0-url/paper.pdf"):
                self.put(f"{name}/paper.txt", "Verified reference text")
            return {"data": self.put(f"{name}/papers.json", {})["path"]}

        with patch.object(stage, "call", side_effect=call):
            result = stage.literature()
        self.assertTrue(result["search_complete"])
        self.assertEqual(downloads, [papers[6]["pdf_url"], *(paper["pdf_url"] for paper in papers[:4])])
        with_fulltext = [paper for catalogue in result["catalogues"] for paper in catalogue["papers"] if paper.get("fulltext")]
        self.assertEqual([paper["paper_id"] for paper in with_fulltext], [papers[6]["paper_id"]])
        summary = self.put("literature.json", result)
        report = module("research-report", "thermal_sections.py")
        _, _, report_papers = report.literature_records([summary["path"]])
        self.assertEqual(report_papers[papers[6]["paper_id"]]["fulltext"], with_fulltext[0]["fulltext"])

    def test_literature_budget_includes_fulltext(self):
        workflow = module("thermal-screening", "research_workflow.py")
        stage = workflow.Stage("literature", {"inputs": {"brief": {"query": "Thermal conductivity"}}},
                               self.root / "results/research/thermal-budget")
        paper = {"paper_id": "doi:10.1000/sample", "doi": "10.1000/sample", "title": "Thermal conductivity"}
        catalogue = self.put("budget-catalogue.json", {"papers": [paper]})
        with patch.object(stage, "call", side_effect=[
            {"data": catalogue["path"], "coverage": {"crossref": {"status": "complete"}}},
            {"data": catalogue["path"], "coverage": {"datacite": {"status": "complete"}}},
            {"file": "results/paper.xml"},
        ]) as call, patch.object(workflow, "monotonic", side_effect=[0, 0, 5, 86, 86, 90]):
            result = stage.literature()
        self.assertEqual(call.call_args.kwargs["timeout"], 4)
        self.assertEqual(call.call_count, 3)
        retained, = result["catalogues"][0]["papers"]
        self.assertEqual(retained["fulltext_attempts"], [{"method": "doi", "status": "budget_exhausted"}])
        self.assertNotIn("fulltext", retained)

    def test_formula_stage_expands_terms_uses_only_keyless_sources_and_pages_once(self):
        workflow = module("thermal-screening", "research_workflow.py")
        stage = workflow.Stage("literature-formulas", {"inputs": {"brief": {}}}, self.root / "results/research/thermal-formulas")
        formulas = ["Se₆Ag₈Sn", "AgSbTe2", "AgBiSe₂", "Ag2S"]
        rows = {
            "Ag Sn Se argyrodite thermal conductivity": [("family", "Ag Sn Se argyrodite analogue Ag8SnSe5S")],
            "silver bismuth selenide thermal transport": [("bismuth", "Silver bismuth selenide with composition Se₂AgBi")],
            "AgBiSe2 thermal conductivity": [("doped", "Ultralow thermal conductivity in Ge-doped AgBiSe2")],
            "acanthite thermal conductivity": [("mineral", "Thermal conductivity of acanthite")],
        }
        issued = []
        def call(skill, operation, args, *, name, **_options):
            if operation != "search-papers":
                self.assertEqual(args[0], "--doi")
                return {"status": "no_results"}
            query, source = args[1], args[3]
            self.assertIn(source, {"crossref", "datacite"})
            issued.append((query, source, args[7] if "--offset" in args else None))
            offset = "--offset" in args
            selected = rows.get(query, []) if source == "crossref" else []
            if offset:
                selected = [("telluride", "Thermal transport in Te₂AgSb")]
            catalogue = self.put(f"{name}/papers.json", {"papers": [
                {"paper_id": f"doi:10.1000/{key}", "doi": f"10.1000/{key}", "title": title} for key, title in selected]})
            coverage = "truncated" if source == "crossref" and query == "AgSbTe2 thermal conductivity" and not offset else "complete"
            return {"data": catalogue["path"], "coverage": {source: {"status": coverage}}}

        with patch.object(stage, "dependency", return_value={"formulas": formulas}), patch.object(stage, "call", side_effect=call):
            result = stage.literature_formulas()
        self.assertEqual([source for _, source, _ in issued[:4]], ["crossref"] * 4)
        self.assertEqual([offset for _, _, offset in issued if offset], ["10"])
        coverage = result["formula_evidence"]
        self.assertEqual(coverage["Ag8SnSe6"]["related_papers"], ["doi:10.1000/family"])
        self.assertFalse(coverage["Ag8SnSe6"]["direct_papers"])
        self.assertEqual(coverage["AgSbTe2"]["direct_papers"], ["doi:10.1000/telluride"])
        self.assertEqual(coverage["AgBiSe2"]["direct_papers"], ["doi:10.1000/bismuth"])
        self.assertEqual(coverage["AgBiSe2"]["related_papers"], ["doi:10.1000/doped"])
        self.assertEqual(coverage["Ag2S"]["direct_papers"], ["doi:10.1000/mineral"])
        self.assertTrue(next(row for row in result["source_results"] if row["term_type"] == "mineral")["term_source"])
        self.assertEqual(workflow.paper_mentions({"title": "Thermal conductivity of (CuInTe2)1−<i>x</i>(AgSbTe2)<i>x</i>"},
                                                [workflow.formula_key("AgSbTe2")]),
                         (set(), {workflow.formula_key("AgSbTe2")}))

    def test_open_article_lookup_falls_back_to_pmc_and_requires_body_with_matching_doi(self):
        downloader = module("paper-analysis", "download_paper.py")
        content = b'''<article xmlns:ali="http://www.niso.org/schemas/ali/1.0/"><front><article-meta>
        <article-id pub-id-type="doi">10.1000/sample</article-id>
        <permissions><license><ali:license_ref>https://creativecommons.org/licenses/by/4.0/</ali:license_ref>
        </license></permissions></article-meta></front>
        <body><sec><title>Results</title><p>Thermal transport</p></sec></body></article>'''
        with patch.object(downloader, "request", side_effect=[RuntimeError("HTTP 503"),
            {"records": [{"doi": "10.1000/sample", "pmcid": "PMC123"}]}, content]) as request:
            result = downloader.resolve_doi("10.1000/sample")
        self.assertEqual(result["source"], "pubmed_central")
        self.assertTrue(all(call.kwargs["public_only"] for call in request.call_args_list))
        document = module("paper-analysis", "document_text.py")
        self.assertEqual(document.extract(result["content"], ".xml"), "Results\n\nThermal transport")
        other = content.replace(b"10.1000/sample", b"10.1000/another").replace(b"Thermal transport", b"Different results")
        self.assertEqual(document.extract(b"<article-set>" + other + content + b"</article-set>", ".xml",
                                          expected_doi="10.1000/sample"), "Results\n\nThermal transport")
        for payload, doi in ((content, "10.1000/different"), (content.split(b"<body>")[0] + b"</article>", "10.1000/sample")):
            with self.assertRaises(ValueError):
                document.jats_body(payload, doi)
        with self.assertRaises(ValueError):
            document.jats_body(content.replace(b"creativecommons.org", b"example.org"), "10.1000/sample", require_open=True)
        document.verify_pdf_identity("The Effect of Thermoelectric Transport in Ag₈SnSe₆", None,
                                     "The Effect of Thermoelectric Transport in Ag8SnSe6")
        with self.assertRaises(ValueError):
            document.verify_pdf_identity("Different article", "10.1000/sample", "Thermal conductivity of Ag8SnSe6")

    def test_generation_uses_checked_target_formula_without_a_data_review(self):
        workflow = module("thermal-screening", "research_workflow.py")
        name = "research/thermal-generate"
        search = {"catalogues": [], "search_complete": True, "date": "2026-12-02", "skill_receipts": []}
        data = self.put(f"{name}/data/summary.json", {"formulas": ["Si2C"], "references": [], "skill_receipts": []})
        topic = self.put(f"{name}/literature/summary.json", search)
        formulas = self.put(f"{name}/literature-formulas/summary.json", search)
        review = self.put(f"{name}/literature-review.json", {"status": "complete", "papers": []})
        stage = workflow.Stage("generate", {"inputs": {"brief": {"formulas": ["Si2C2"], "generated_limit": 1}},
                               "nodes": {"data": {"artifacts": [data]}, "literature": {"artifacts": [topic]},
                                         "literature-formulas": {"artifacts": [formulas]},
                                         "literature-review": {"artifacts": [review]}}}, self.root / "results" / name)
        stage.receipts.append(self.put("generation-receipt.json", {}))
        with patch.object(stage, "call", return_value={"status": "complete", "structures": []}) as call:
            result = stage.generate()
        call.assert_called_once()
        self.assertEqual(call.call_args.args[2][:2], ["--formula", "Si2C"])
        self.assertEqual(result["generation_gaps"], ["no_valid_generated_structure"])

    def test_report_handles_an_omitted_or_skipped_experiment(self):
        workflow = module("thermal-screening", "research_workflow.py")
        name = "research/thermal-report"
        screening = self.put(f"{name}/screening.json", {"shortlist": []})
        compare = self.put(f"{name}/compare/summary.json", {"screening": screening, "skill_receipts": []})
        for requested in [False, True]:
            with self.subTest(requested=requested):
                nodes = {"compare": {"artifacts": [compare]}}
                if requested:
                    nodes["experiment"] = {"status": "skipped", "artifacts": []}
                stage = workflow.Stage("report", {"inputs": {"brief": {"query": "Rank SiC", "experiment": requested}},
                                       "nodes": nodes}, self.root / "results" / name)
                with patch.object(stage, "call", return_value={"status": "complete"}) as call:
                    self.assertEqual(stage.report(), {"status": "complete"})
                args = call.call_args.args[2]
                self.assertNotIn("--plans", args)
                self.assertEqual("--experiment-requested" in args, requested)

    @unittest.skipUnless(HAS_PYMATGEN, "pymatgen is needed for thermal data lookups")
    def test_data_source_limits_keep_verified_results_and_report_coverage(self):
        workflow = module("thermal-screening", "research_workflow.py")
        root = self.root / "results/research/thermal-data"
        stage = workflow.Stage("data", {"inputs": {"brief": {
            "formulas": ["SiC", "Si2C"], "required_elements": ["Si", "C"], "generated_limit": 2,
            "reference_formulas": ["Si3C", "C", "Si"],
        }}}, root)
        fixture = self.put("aflow.cif", "fixture structure")
        seen = []

        def run(command, cwd, env, timeout):
            source = command[command.index("--sources") + 1]
            formula = command[command.index("--formula") + 1]
            seen.append((source, formula, timeout))
            output = Path(env["SCIMESH_OUTPUT_DIR"])
            self.assertNotIn("MP_API", env)
            if source == "mp":
                self.assertEqual(env["MP_API_KEY"], "synthetic-credential")
            else:
                self.assertNotIn("MP_API_KEY", env)
            context = {"run_id": env["SCIMESH_RUN_ID"], "workflow_id": env["SCIMESH_WORKFLOW_ID"],
                       "task_id": env["SCIMESH_TASK_ID"]}
            if source in {"cod", "oqmd", "mp"}:
                error = {"cod": "connection timed out", "oqmd": "returned HTTP 502",
                         "mp": "returned HTTP 403 synthetic-credential"}[source]
                workflow.write_json(output / "result.json", {"status": "failed", "execution_context": context,
                                                             "failures": [{"source": source, "message": error}]})
                return subprocess.CompletedProcess(command, 1, "", "")
            coverage = "truncated" if source == "aflow" and formula == "Si2C" else "complete"
            report = {"coverage": {source: {"status": coverage, "records": 0}}, "records": []}
            if (source, formula) in {("aflow", "SiC"), ("mc3d", "SiC"), ("jarvis", "Si2C")}:
                (output / "result.cif").write_bytes((self.root / fixture["path"]).read_bytes())
                report["records"].append({"source_id": f"{source}-fixture", "cif": "result.cif"})
                report["coverage"][source]["records"] = 1
            data = workflow.write_json(output / "materials.json", report)
            workflow.write_json(output / "result.json", {"status": "completed" if report["records"] else "no_results",
                                                         "execution_context": context, "data": str(data)})
            workflow.write_json(output / "execution.json", {"run_id": env["SCIMESH_RUN_ID"], "status": "succeeded"})
            return subprocess.CompletedProcess(command, 0, "", "")

        with patch.dict(os.environ, {"MP_API_KEY": "synthetic-credential", "MP_API": "ignored-fixture"}), \
             patch.object(workflow, "run_bounded", side_effect=run):
            summary = stage.data()
        sources = summary["source_summary"]
        for source, attempts, reason in (("cod", 2, "timeout"), ("oqmd", 2, "server_error"), ("mp", 1, "access_denied")):
            self.assertEqual((sources[source]["attempted"], sources[source]["failed"], sources[source]["reason"]),
                             (attempts, attempts, reason))
            self.assertGreater(sources[source]["skipped"], 0)
        self.assertEqual(sources["mp"]["http_status"], 403)
        self.assertEqual(sources["oqmd"]["http_status"], 502)
        self.assertEqual(sources["aflow"]["zero_hits"], 3)
        self.assertEqual(sources["aflow"]["incomplete"], 1)
        self.assertEqual(sources["cod"]["skipped_reasons"], {"source_unavailable": 3})
        self.assertEqual([formula for source, formula, _ in seen if source == "aflow"], ["SiC", "Si2C", "Si3C", "C", "Si"])
        self.assertEqual([formula for source, formula, _ in seen if source == "jarvis"], ["Si2C", "Si3C", "C", "Si"])
        self.assertEqual({row["source"] for row in summary["references"]}, {"aflow", "mc3d", "jarvis"})
        self.assertEqual(summary["phase_coverage"], {"C-Si": "missing"})
        self.assertTrue(all(0 < timeout <= 30 for _, _, timeout in seen))
        self.assertNotIn("synthetic-credential", json.dumps(summary))
        for artifact in root.rglob("*"):
            if artifact.is_file():
                self.assertNotIn(b"synthetic-credential", artifact.read_bytes(), str(artifact))

    @unittest.skipUnless(HAS_PYMATGEN, "pymatgen is needed for thermal data lookups")
    def test_partial_download_failures_stop_source_and_keep_structures(self):
        workflow = module("thermal-screening", "research_workflow.py")
        root = self.root / "results/research/thermal-data"
        stage = workflow.Stage("data", {"inputs": {"brief": {
            "formulas": ["SiC"], "required_elements": ["Si", "C"], "generated_limit": 1,
            "reference_formulas": ["Si", "C"],
        }}}, root)
        fixture = self.put("partial/structure.cif", CIF)
        report = self.put("partial/materials.json", {
            "coverage": {"cod": {"status": "missing_structures"}},
            "records": [{"source_id": "cod-fixture", "cif": "structure.cif"}],
        })
        empty = self.put("empty/materials.json", {
            "coverage": {source: {"status": "complete"} for source in ("oqmd", "aflow")},
            "records": [],
        })

        def call(_skill, _operation, args, **_options):
            if args[-1] == "cod":
                return {"data": report["path"], "status": "partial",
                        "warnings": [{"message": "example.test returned HTTP 503"}]}
            return {"data": empty["path"], "status": "no_results"}

        with patch.dict(os.environ), patch.object(stage, "call", side_effect=call):
            os.environ.pop("MP_API_KEY", None)
            summary = stage.data()
        cod = summary["source_summary"]["cod"]
        self.assertEqual((cod["attempted"], cod["failed"], cod["skipped"], cod["incomplete"]), (2, 2, 1, 2))
        self.assertEqual(summary["coverage"]["SiC"]["cod"]["status"], "missing_structures")
        self.assertEqual(summary["coverage"]["SiC"]["cod"]["http_status"], 503)
        self.assertEqual([row["structure"] for row in summary["references"]], [fixture, fixture])

    @unittest.skipUnless(HAS_PYMATGEN, "pymatgen is needed for thermal data lookups")
    def test_data_does_not_load_dotenv_when_mp_connector_is_disabled(self):
        workflow = module("thermal-screening", "research_workflow.py")
        (self.root / ".env").write_text("MP_API_KEY=ignored-fixture\n", encoding="utf-8")
        root = self.root / "results/research/thermal-data"
        stage = workflow.Stage("data", {"inputs": {"brief": {
            "formulas": [], "required_elements": ["Si", "C"], "generated_limit": 2,
        }}}, root)
        with patch.dict(os.environ, {"SCIMESH_MP_UNAVAILABLE": "connector_disabled"}), patch.object(stage, "call") as call:
            os.environ.pop("MP_API_KEY", None)
            result = stage.data()
        call.assert_not_called()
        self.assertEqual(result["source_summary"]["mp"]["reason"], "connector_disabled")
        self.assertTrue(result["needs_candidate_formulas"])

    @unittest.skipUnless(HAS_PYMATGEN, "pymatgen is needed to export chemical system structures")
    def test_chemical_system_search_exports_pages_and_keeps_partial_results(self):
        from pymatgen.core import Lattice, Structure

        search = module("materials-search", "search_materials.py")
        results = sys.modules["materials.results"]
        provider = results.PROVIDERS["mp"]
        ag = Structure(Lattice.cubic(4), ["Ag"], [[0, 0, 0]]).as_dict()
        selenide = Structure(Lattice.cubic(4), ["Ag", "Se"], [[0, 0, 0], [.5, .5, .5]]).as_dict()
        entries = [{"material_id": f"mp-{i}", "formula_pretty": "Ag", "structure": ag} for i in range(25)]
        entries.extend([{"material_id": "mp-25", "formula_pretty": "AgSe", "structure": selenide},
                        {"material_id": "mp-26", "formula_pretty": "Se"}])

        def request(url, *, headers, timeout):
            self.assertEqual(headers["X-API-KEY"], "fixture-credential")
            query = parse_qs(urlsplit(url).query)
            self.assertEqual(query["chemsys"], ["Ag,Se,Ag-Se"])
            self.assertEqual(query["_sort_fields"], ["material_id"])
            start, size = int(query["_skip"][0]), int(query["_limit"][0])
            return {"data": entries[start:start + size], "meta": {"total_doc": len(entries)}}

        argv = ["search_materials.py", "--chemical-system", "Ag", "Se", "--sources", "mp",
                "--limit", "30", "--include-structures", "--out-dir", "results/competing"]
        with patch.dict(os.environ, {"MP_API_KEY": "fixture-credential"}), patch.object(sys, "argv", argv), \
             patch.object(provider, "request", side_effect=request) as fetch:
            output = search.command()
            self.assertEqual(fetch.call_count, 2)
            self.assertEqual(output["status"], "partial")
            data = self.common.read_json(output["data"])
            self.assertEqual([page["status"] for page in data["pages"]], ["more", "complete"])
            self.assertEqual(data["formulas"], ["Ag", "AgSe", "Se"])
            self.assertEqual(data["records"][25]["source_id"], "mp-25")
            cif = Path(output["data"]).parent / data["records"][25]["cif"]
            self.assertEqual(Structure.from_file(cif).composition.reduced_formula, "AgSe")
            self.assertEqual(data["warnings"][0]["source_id"], "mp-26")

        with patch.dict(os.environ, {"MP_API_KEY": "fixture-credential"}), patch.object(sys, "argv", argv), \
             patch.object(provider, "request", side_effect=[{"data": entries[:25]}, TimeoutError("request timed out")]):
            output = search.command()
        data = self.common.read_json(output["data"])
        self.assertEqual((data["coverage"], len(data["records"])), ("request_failed", 25))
        self.assertEqual([(page["offset"], page["status"]) for page in data["pages"]], [(0, "more"), (25, "failed")])
        with patch.dict(os.environ, {"MP_API_KEY": "fixture-credential"}), patch.object(provider, "request", side_effect=request):
            records, pages, coverage = provider.competing_structures(["Ag", "Se"], 25)
        self.assertEqual((len(records), coverage, pages[0]["status"]), (25, "truncated", "truncated"))

    @unittest.skipUnless(HAS_PYMATGEN, "pymatgen is needed for thermal data lookups")
    def test_phase_search_has_a_separate_deadline_for_each_system(self):
        workflow = module("thermal-screening", "research_workflow.py")
        data = self.put("competing/materials.json", {"coverage": "complete", "pages": [], "formulas": ["Ag", "Se"],
            "records": [{"formula": "Ag", "source_id": "mp-1", "cif": "Ag.cif"}, {"formula": "Se", "source_id": "mp-2"}]})
        structure = self.put("competing/Ag.cif", CIF)
        stage = workflow.Stage("data", {"inputs": {"brief": {"formulas": ["AgSe", "AgTe"], "required_elements": ["Ag"],
                               "generated_limit": 2}}}, self.root)
        attempts = []

        def call(_skill, _operation, args, *, name, timeout, receipts=None, **_options):
            if "--include-structures" in args:
                attempts.append((args[2], timeout))
                if args[2] == "Se":
                    return {"data": data["path"], "coverage": "complete"}
            (stage.receipts if receipts is None else receipts).append(self.put(f"{name}.json", {"failure": "Query timed out"}))
            return None

        with patch.dict(os.environ, {"MP_API_KEY": "fixture-credential"}), patch.object(stage, "call", side_effect=call):
            result = stage.data()
        self.assertEqual(attempts, [("Se", workflow.QUERY_TIMEOUT), ("Te", workflow.QUERY_TIMEOUT)])
        phases = result["phase_references"]
        self.assertEqual(phases["Ag-Se"]["references"][0]["structure"], structure)
        self.assertEqual(phases["Ag-Se"]["missing_structures"], ["Se"])
        self.assertEqual(phases["Ag-Te"]["reason"], "timeout")
        self.assertEqual(set(result["coverage"]), {"AgSe", "AgTe"})

    @unittest.skipUnless(HAS_PYMATGEN, "pymatgen is needed for structural phase deduplication")
    def test_relaxation_allocates_endpoints_and_compounds_before_polymorphs(self):
        from pymatgen.core import Lattice, Structure

        workflow = module("thermal-screening", "research_workflow.py")

        def phase(name, formula, species, c=4):
            crystal = Structure(Lattice.orthorhombic(4, 5, c), species, [[i / len(species), 0, 0] for i in range(len(species))])
            return {"formula": formula, "source": "mp", "id": name, "structure": self.put(f"{name}.cif", crystal.to(fmt="cif"))}

        silver = phase("ag-00", "Ag", ["Ag"])
        silver_variants = [phase(f"ag-{i:02d}", "Ag", ["Ag"], c=5 + 3 * i) for i in range(1, 12)]
        se = phase("se", "Se", ["Se"])
        te = phase("te", "Te", ["Te"])
        agse = phase("agse", "AgSe", ["Ag", "Se"])
        agte = phase("agte", "AgTe", ["Ag", "Te"])
        bulk = {"Ag-Se": {"coverage": "complete", "references": [silver, se, agse, *silver_variants]},
                "Ag-Te": {"coverage": "complete", "references": [silver, te, agte]}}
        data = {"phase_references": bulk}
        candidates = [{"formula": "AgSe", "candidate_id": "candidate-se", "failure": None},
                      {"formula": "AgTe", "candidate_id": "candidate-te", "failure": None}]
        generation = {"candidates": candidates, "survey": {}}
        stage = workflow.Stage("relax", {"inputs": {"brief": {"known_limit": 2, "phase_reference_limit": 5}}}, self.root)
        calls = []

        def relax(row):
            ident = row["candidate_id"]
            calls.append(row.get("id", ident))
            return None if row.get("id") == "se" else {"relaxation": {"path": ident}, "relaxed_structure": {"path": ident}}

        with patch.object(stage, "dependency", side_effect={"data": data, "generate": generation}.__getitem__), \
             patch.object(stage, "relaxation", side_effect=relax), patch.object(stage, "novelty", return_value=True):
            result = stage.relax()
        self.assertEqual(calls, ["ag-00", "se", "te", "agse", "agte", "candidate-se", "candidate-te"])
        self.assertEqual(len(result["references"]), 2)
        selected = {row["candidate_id"]: row for row in result["phase_references"]}
        selenium = result["reference_groups"]["Ag-Se"]
        tellurium = result["reference_groups"]["Ag-Te"]
        self.assertEqual([selenium[ident] for ident in selenium.keys() & tellurium.keys()], ["Ag"])
        _, gaps = workflow.assess_references(("Ag", "Se"), bulk["Ag-Se"], selenium, selected, finite_temperature=False)
        self.assertEqual({gap["reason"]: gap["formulas"] for gap in gaps}, {
            "reference_budget_exhausted": ["Ag"], "reference_relaxation_failed": ["Se"], "elemental_endpoints_missing": ["Se"]})
        _, gaps = workflow.assess_references(("Ag", "Te"), bulk["Ag-Te"], tellurium, selected, finite_temperature=False)
        self.assertEqual(gaps, [])

    @unittest.skipUnless(HAS_PYMATGEN, "pymatgen is needed for chemical systems")
    def test_stability_skips_only_the_unassessable_hulls(self):
        workflow = module("thermal-screening", "research_workflow.py")
        relaxation = self.put("fixture-relaxation.json", {})
        checked_query = self.put("mp-search.json", {})
        rows = [{"formula": formula, "candidate_id": ident, "relaxed_structure": relaxation,
                 "zero_pressure_relaxation": relaxation, "relaxation": relaxation}
                for formula, ident in [("AgSe", "missing"), ("AgTe", "covered")]]
        groups = {"Ag-Se": {"db-ag": "Ag", "db-se": "Se"}, "Ag-Te": {"db-ag": "Ag", "db-te": "Te"}}
        queries = {system: {"coverage": "complete", "query": checked_query} for system in groups}
        refs = [{"candidate_id": "db-ag", "zero_pressure_relaxation": relaxation, "relaxation": relaxation},
                {"candidate_id": "db-se"},
                {"candidate_id": "db-te", "zero_pressure_relaxation": relaxation, "relaxation": relaxation,
                 "pressure_failure": "Reference relaxation at the requested pressure unavailable"}]
        data = {"data": {"phase_references": queries}, "relax": {"candidates": rows, "references": refs[:1],
                "phase_references": refs, "reference_groups": groups}}
        brief = {"temperature_K": 300, "pressure_GPa": 1, "finite_temperature": True}
        stage = workflow.Stage("stability", {"inputs": {"brief": brief}}, self.root / "results" / "fixture")
        calls = []

        def call(skill, operation, args, *, name, **_options):
            if skill == "phase-stability":
                manifest = self.common.read_json(args[1])
                self.assertEqual(manifest["reference_query"], checked_query)
                self.assertEqual([ref["formula"] for ref in manifest["references"]], ["Ag", "Te"])
                calls.append((name, operation))
                return {"stability": self.put("evaluated-hull.json", {})}
            return None

        with patch.object(stage, "dependency", side_effect=data.__getitem__), patch.object(stage, "call", side_effect=call):
            result = stage.stability()
        self.assertEqual(calls, [("covered-calculate-hull", "calculate-hull")])
        missing, covered = result["candidates"]
        self.assertEqual(missing["hull_assessments"]["hull"]["status"], "not_assessed")
        self.assertTrue(covered["hull"])
        self.assertEqual(covered["hull_assessments"]["free_energy_hull"]["gaps"][0],
                         {"reason": "reference_relaxation_failed", "formulas": ["Te"]})

    @unittest.skipUnless(HAS_PYMATGEN, "pymatgen is needed for a composition hull")
    def test_static_and_finite_hulls_validate_endpoints_and_report_decomposition(self):
        from pymatgen.core import Lattice, Structure

        def phase(name, species, energy):
            structure = Structure(Lattice.cubic(4), species, [[i / len(species), 0, 0] for i in range(len(species))])
            cif = self.put(f"{name}.cif", structure.to(fmt="cif"))
            return {"id": name, "formula": structure.composition.reduced_formula,
                    "relaxation": self.put(f"{name}.json", {"converged": True, "cell_relaxed": True,
                       "fmax_eV_A": 0.03, "model_sha256": "fixture-model", "final_energy_eV": energy,
                       "structure_identity": cif})}

        candidate = phase("candidate", ["Ag", "Se"], -.6)
        silver = phase("Ag", ["Ag"], 0)
        selenium = phase("Se", ["Se"], 0)
        compound = phase("reference-compound", ["Ag", "Se"], -1)
        manifest = {"candidate": candidate, "references": [silver, selenium, compound],
                    "reference_coverage": "complete", "temperature_K": 300, "pressure_GPa": 0}
        receipt = self.put("phase-manifest.json", manifest)
        cwd = self.root / "凸包 calculation"
        cwd.mkdir()
        script = CORE / "phase-stability/scripts/calculate_hull.py"
        import_check = subprocess.run([sys.executable, "-B", "-c", "from pymatgen.analysis.phase_diagram import PhaseDiagram"],
                                      cwd=cwd, capture_output=True, encoding="utf8", timeout=30, check=False)
        self.assertEqual(import_check.returncode, 0, import_check.stderr)
        completed = subprocess.run([sys.executable, "-B", str(script), "--manifest", receipt["path"],
                                    "--out-dir", "results/hull-test"], cwd=cwd,
                                   env=dict(os.environ, SCIMESH_OPERATION="calculate-hull"),
                                   capture_output=True, encoding="utf8", timeout=30, check=False)
        self.assertEqual(completed.returncode, 0, completed.stderr)
        static = self.common.read_json("results/hull-test/stability.json")
        self.assertAlmostEqual(static["energy_above_hull_eV_per_atom"], .2)
        self.assertEqual(static["decomposition"], [{"id": "reference-compound", "amount": 1.0}])
        hull = module("phase-stability", "calculate_hull.py")
        with patch.object(hull, "pinned_model", return_value="fixture-model"), \
             patch.object(hull, "vibrational_energy", return_value=.1) as vibration:
            incomplete = dict(manifest, references=[silver, compound])
            with self.assertRaisesRegex(ValueError, "Missing elemental reference endpoints: Se"):
                hull.assess(incomplete, finite_temperature=True)
            vibration.assert_not_called()
            finite = hull.assess(manifest, finite_temperature=True)
        self.assertEqual(finite["temperature_K"], 300)
        self.assertAlmostEqual(finite["energy_above_hull_eV_per_atom"], .2)
        self.assertEqual(finite["decomposition"], static["decomposition"])

    def test_novelty_rejects_an_actual_equivalent_supercell(self):
        try:
            from pymatgen.analysis.structure_matcher import ElementComparator, StructureMatcher
            from pymatgen.core import Lattice, Structure
        except ImportError:
            self.skipTest("pymatgen is needed for the structure-equivalence check")
        novelty = module("materials-novelty", "check_novelty.py")
        known = Structure(Lattice.cubic(4.36), ["Si", "C"], [[0, 0, 0], [.25, .25, .25]])
        generated = known.copy()
        generated.make_supercell([2, 1, 1])
        manifest = {"stage": "relaxed", "candidate_id": "gen-fixture",
                    "structure": self.put("generated.cif", generated.to(fmt="cif")),
                    "comparisons": [{"source": "cod", "id": "fixture",
                                     "structure": self.put("known.cif", known.to(fmt="cif"))}],
                    "coverage": {source: {"status": "complete"} for source in novelty.SOURCES}}
        result = novelty.assess(manifest, Structure.from_file,
                                StructureMatcher(comparator=ElementComparator(), **novelty.SETTINGS))
        self.assertEqual(result["novelty_status"], "equivalent")
        self.assertEqual(result["matches"][0]["source"], "cod")

    def test_range_includes_boundaries_and_preserves_outside_candidates(self):
        self.manifest["target"] = {"kind": "range", "min": 3, "max": 5}
        for ident, value in (("below", 2), ("lower", 3), ("upper", 5), ("above", 8)):
            self.candidate(ident, value)
        result = self.checker.screen(self.manifest)
        self.assertEqual(result["range_hit_count"], 2)
        self.assertEqual({row["candidate_id"] for row in result["shortlist"]}, {"lower", "upper"})
        self.assertEqual(len(result["candidates"]), 4)

    def test_no_range_hit_is_explicit(self):
        self.manifest["target"] = {"kind": "range", "min": 3, "max": 5}
        self.candidate("outside", 8)
        result = self.checker.screen(self.manifest)
        self.assertEqual(result["range_hit_count"], 0)
        self.assertEqual(result["shortlist"][0]["match"], "predicted_outside_range")
        self.assertEqual(result["shortlist"][0]["distance_W_mK"], 3)

    def test_generated_alternative_is_not_promoted_to_a_range_hit(self):
        self.manifest["target"] = {"kind": "range", "min": 3, "max": 5}
        self.candidate("known", 4)
        self.candidate("generated", 9, "generated")
        result = self.checker.screen(self.manifest)
        self.assertEqual(result["shortlist"][0]["candidate_id"], "known")
        self.assertEqual(result["generated_alternatives"][0]["match"], "predicted_outside_range")
        report = module("research-report", "compose_research_report.py")
        selected, recommended, _, _ = report.validate_legacy(result, [], {"items": []}, None)
        self.assertEqual(selected[-1]["candidate_id"], result["generated_alternatives"][0]["candidate_id"])
        self.assertEqual(recommended, [])

    def test_generated_and_unconverged_candidates_remain_distinct(self):
        self.candidate("new", 4, "generated")
        self.candidate("failed", 5, "generated", converged=False)
        result = self.checker.screen(self.manifest)
        self.assertEqual(result["shortlist"][0]["novelty_status"], "unverified")
        self.assertEqual(result["unresolved"][0]["candidate_id"], "failed")
        self.assertEqual(result["unresolved"][0]["origin_type"], "generated")
        self.assertEqual(result["unresolved"][0]["generation"]["seed"], 1337)

    def test_stale_original_and_relaxed_hashes_are_rejected(self):
        row = self.candidate("stale", 4)
        (self.root / row["structure"]["path"]).write_text("changed", encoding="utf8")
        result = self.checker.screen(self.manifest)
        self.assertFalse(result["shortlist"])
        self.assertIn("hash changed", result["unresolved"][0]["reason"])

    def test_missing_prediction_and_wrong_elements_are_not_zero(self):
        row = self.candidate("missing", 4)
        del row["prediction"]
        self.candidate("excluded", 5)
        self.manifest["excluded_elements"] = ["O"]
        result = self.checker.screen(self.manifest)
        self.assertEqual(len(result["unresolved"]), 2)
        self.assertFalse(result["shortlist"])

    def test_nonfinite_and_unsupported_targets(self):
        for target in ({"kind": "point", "value": float("nan")}, {"kind": "point", "value": True},
                       {"kind": "point", "value": 0}, {"kind": "range", "min": 5, "max": 3}):
            self.manifest["target"] = target
            with self.assertRaises(ValueError):
                self.checker.screen(self.manifest)
        self.manifest["target"] = {"kind": "point", "value": 5}
        self.manifest["temperature_K"] = 600
        with self.assertRaises(ValueError):
            self.checker.screen(self.manifest)
        self.manifest["temperature_K"] = 300
        self.manifest["unit"] = "W/(cm K)"
        with self.assertRaises(ValueError):
            self.checker.screen(self.manifest)

    def test_output_boundary_and_explicit_directory(self):
        with patch.object(sys, "argv", ["rank_candidates.py", "--out-dir", "results/task-b"]):
            self.assertEqual(self.common.operation_output_dir(), self.root / "results/task-b")
        with self.assertRaises(ValueError):
            self.common.write_text(self.root / "outside-results.txt", "invalid")
        with self.assertRaises(ValueError):
            self.common.workspace_path(self.root.parent / "outside.txt")

    def test_nested_result_link_cannot_escape_workspace(self):
        self.candidate("safe", 4)
        self.manifest["candidates"][0]["prediction"] = str(self.root.parent / "foreign.json")
        self.assertFalse(self.checker.screen(self.manifest)["shortlist"])

    def test_preparation_parameters_need_full_text_and_correct_passage(self):
        planning = module("synthesis-planning", "planning.py")
        text = "Sinter the sample at 900 K."
        source = self.put("paper.txt", text)
        evidence = {"schema_version": 1, "sources": [{"evidence_id": "p1", "paper_id": "doi:fixture", "url": "https://example.org/paper",
                    "access": "fulltext", "content_file": source["path"], "start": 0, "end": len(text), "candidate_id": "a"}]}
        plan = {"schema_version": 1, "candidate_id": "a", "origin_type": "database", "route_basis": "published",
                "parameters": [{"name": "temperature", "value": 900, "unit": "K", "basis": "published", "evidence_id": "p1"}],
                **{key: ["fixture"] for key in ("precursors", "steps", "equipment", "verification", "decision_criteria")}}
        self.assertEqual(planning.check_plan(plan, evidence)["status"], "completed")
        evidence["sources"][0]["access"] = "abstract"
        with self.assertRaises(ValueError):
            planning.check_plan(plan, evidence)
        evidence["sources"][0]["access"] = "fulltext"
        plan["parameters"][0]["value"] = 1000
        with self.assertRaises(ValueError):
            planning.check_plan(plan, evidence)

    def test_generated_preparation_cannot_claim_a_direct_published_route(self):
        planning = module("synthesis-planning", "planning.py")
        plan = {"schema_version": 1, "candidate_id": "new", "origin_type": "generated", "route_basis": "published"}
        with self.assertRaises(ValueError):
            planning.check_plan(plan, {"schema_version": 1, "sources": []})
        plan["route_basis"] = "hypothesis"
        result = planning.check_plan(plan, {"schema_version": 1, "sources": []})
        self.assertEqual(result["status"], "partial")
        self.assertIn("candidate_specific_synthesis_requires_validation", result["unresolved"])

    def test_preparation_citations_survive_reporting_and_tampering_is_detected(self):
        self.candidate("a", 4)
        screened = self.checker.screen(self.manifest)
        planning = module("synthesis-planning", "planning.py")
        text = "A published fixture temperature is 900 K."
        source = self.put("paper.txt", text)
        evidence = {"schema_version": 1, "sources": [{"evidence_id": "paper-1", "paper_id": "doi:fixture", "url": "https://example.org/paper",
                    "access": "fulltext", "candidate_id": "a", "content_file": source["path"], "start": 0, "end": len(text)}]}
        plan = {"schema_version": 1, "candidate_id": "a", "origin_type": "database", "route_basis": "published",
                "parameters": [{"name": "temperature", "value": 900, "unit": "K", "basis": "published", "evidence_id": "paper-1"}],
                **{key: ["fixture"] for key in ("precursors", "steps", "equipment", "verification", "decision_criteria")}}
        checked = planning.check_plan(plan, evidence)
        report = module("research-report", "compose_research_report.py")
        self.assertEqual(report.checked_plans([checked], screened["shortlist"])["a"]["sources"]["paper-1"]["url"],
                         "https://example.org/paper")
        checked["plan"]["parameters"][0]["value"] = 1000
        with self.assertRaises(ValueError):
            report.validate_legacy(screened, [checked], {"items": []}, None)

    def test_report_rechecks_actual_prediction_values_and_reflection_hashes(self):
        self.candidate("a", 4)
        screening = self.checker.screen(self.manifest)
        report = module("research-report", "compose_research_report.py")
        report.validate_legacy(screening, [], {"items": []}, None)
        screening["shortlist"][0]["predictions_W_mK"]["kappa_p"] = 100
        with self.assertRaises(ValueError):
            report.validate_legacy(screening, [], {"items": []}, None)

    def test_report_lists_imaginary_modes_and_q_path_locations(self):
        self.candidate("a", 4)
        screening = self.checker.screen(self.manifest)
        selected = screening["shortlist"][0]
        dispersion = self.put("phonon/dispersion.csv",
                              "q_x,q_y,q_z,distance,mode,segment,frequency_THz\n"
                              "0,0,0,0,1,1,-0.12\n0.5,0,0,0.5,2,1,0.3\n")
        plot = self.put("phonon/dispersion.png", "fixture plot")
        phonon = self.put("phonon/phonon.json", {
            "schema_version": 1, "status": "completed",
            "input_identity": selected["relaxed_structure"],
            "frequency_unit": "THz", "csv_identity": dispersion, "plot_identity": plot,
        })
        index = {"schema_version": 1,
                 "analyses": [{"candidate_id": "a", "artifact": phonon}]}
        report = module("research-report", "compose_research_report.py")
        screening_artifact = self.put("screening.json", screening)
        reflection = self.put("reflection.json", {"items": [{"observation": "Imaginary mode detected.",
                               "action": "Rerun with changed phonon settings.",
                               "evidence": [screening_artifact]}]})
        phonons_artifact = self.put("phonons.json", index)
        with patch.object(sys, "argv", ["compose_research_report.py", "--screening", screening_artifact["path"],
                                         "--reflection", reflection["path"], "--phonons", phonons_artifact["path"],
                                         "--out-dir", "results/negative-phonon-report"]):
            result = report.run()
        self.assertEqual(result["recommendations"], [])
        self.assertEqual(result["downgraded_candidates"], ["a"])
        self.assertEqual(result["status"], "completed")
        text = (self.root / result["report"]["path"]).read_text(encoding="utf8")
        self.assertIn("1 negative frequencies", text)
        self.assertIn("-0.12 THz, q = (0, 0, 0)", text)
        self.assertIn("Possible low-thermal-conductivity materials", text)
        self.assertIn("Possible material", text)
        self.assertLess(text.index("Limitations"), text.index("1 negative frequencies"))
        self.put("phonon/dispersion.csv", "changed after indexing")
        with self.assertRaisesRegex(ValueError, "CSV hash is missing or changed"):
            report.validate_legacy(screening, [], {"items": []}, index)

    def test_final_recommendation_excludes_imaginary_candidates(self):
        self.candidate("imaginary", 4)
        self.candidate("clear", 4.1)
        screening = self.checker.screen(self.manifest)
        analyses = []
        for candidate, frequency in (("imaginary", -0.08), ("clear", 0.05)):
            row = next(item for item in screening["shortlist"] if item["candidate_id"] == candidate)
            dispersion = self.put(candidate + "/phonon.csv",
                "q_x,q_y,q_z,distance,mode,segment,frequency_THz\n"
                f"0,0,0,0,1,1,{frequency}\n")
            plot = self.put(candidate + "/phonon.png", "fixture plot")
            artifact = self.put(candidate + "/phonon.json", {
                "schema_version": 1, "status": "completed", "input_identity": row["relaxed_structure"],
                "csv_identity": dispersion, "plot_identity": plot,
            })
            analyses.append({"candidate_id": candidate, "artifact": artifact})
        report = module("research-report", "compose_research_report.py")
        _, recommendations, _, _ = report.validate_legacy(
            screening, [], {"items": []}, {"schema_version": 1, "analyses": analyses})
        self.assertEqual([row["candidate_id"] for row in recommendations], ["clear"])

    def test_checkpoint_detects_changed_inputs_and_reuses_unchanged_artifacts(self):
        workflow = module("thermal-screening", "workflow.py")
        artifact = self.put("result.txt", "original")
        document = {"schema_version": 1, "workflow_id": "fixture", "tasks": {"compute": {"status": "complete", "inputs": [], "artifacts": [artifact]}}}
        self.assertTrue(workflow.inspect(document)["tasks"][0]["reusable"])
        (self.root / artifact["path"]).write_text("changed", encoding="utf8")
        self.assertFalse(workflow.inspect(document)["tasks"][0]["reusable"])

    def test_task_cannot_start_before_its_dependency_settles(self):
        workflow = module("thermal-screening", "workflow.py")
        state = self.put("workflow.json", {"schema_version": 1, "workflow_id": "fixture", "tasks": {"discovery": {"status": "running"}}})
        update = self.put("task.json", {"task_id": "simulation", "agent": "materials-simulation", "status": "running", "depends_on": ["discovery"]})
        with patch.object(sys, "argv", ["workflow.py", "--action", "update-task", "--workflow", state["path"], "--input", update["path"]]):
            with self.assertRaisesRegex(ValueError, "dependency has not settled"):
                workflow.run()

    def test_dependency_edits_invalidate_all_descendants_and_block_new_work(self):
        workflow = module("thermal-screening", "workflow.py")
        source = self.put("source.txt", "first source")
        computed = self.put("computed.txt", "unchanged calculation")
        report = self.put("report.txt", "unchanged report")
        tasks = {"source": {"status": "complete", "inputs": [], "artifacts": [source]}}
        tasks["compute"] = {"agent": "materials-simulation", "status": "complete", "artifacts": [computed],
                            "depends_on": ["source"], "dependency_signatures": {"source": workflow.dependency_signature(tasks["source"])}}
        tasks["report"] = {"agent": "research-synthesizer", "status": "complete", "artifacts": [report],
                           "depends_on": ["compute"], "dependency_signatures": {"compute": workflow.dependency_signature(tasks["compute"])}}
        document = {"schema_version": 1, "workflow_id": "fixture", "tasks": tasks}
        self.assertTrue(all(row["reusable"] for row in workflow.inspect(document)["tasks"]))
        self.put("source.txt", "changed source")
        inspected = workflow.inspect(document)["tasks"]
        self.assertTrue(all(not row["reusable"] for row in inspected))
        self.assertEqual(inspected[2]["dependency_problems"][0]["reason"], "dependency_evidence_stale")
        state = self.put("stale-workflow.json", document)
        update = self.put("stale-task.json", {"task_id": "plan", "agent": "experiment-planner", "status": "running", "depends_on": ["compute"]})
        with patch.object(sys, "argv", ["workflow.py", "--action", "update-task", "--workflow", state["path"], "--input", update["path"]]):
            with self.assertRaisesRegex(ValueError, "stale evidence"):
                workflow.run()
        # Refreshing the source's own hash still leaves old dependents stale.
        tasks["source"]["artifacts"] = [self.common.file_identity(source["path"])]
        self.assertFalse(workflow.inspect(document)["tasks"][1]["reusable"])

    def test_checkpoint_records_dependency_snapshot_and_rejects_cycles(self):
        workflow = module("thermal-screening", "workflow.py")
        source = self.put("source.txt", "source")
        state = self.put("workflow.json", {"schema_version": 1, "workflow_id": "fixture", "tasks": {
            "source": {"status": "complete", "inputs": [], "artifacts": [source]}}})
        update = self.put("task.json", {"task_id": "simulation", "agent": "materials-simulation", "status": "running", "depends_on": ["source"]})
        with patch.object(sys, "argv", ["workflow.py", "--action", "update-task", "--workflow", state["path"], "--input", update["path"]]):
            result = workflow.run()
        self.assertIn("source", result["task"]["dependency_signatures"])
        update = self.put("task.json", {"task_id": "source", "agent": "materials-data", "status": "pending", "depends_on": ["simulation"]})
        with patch.object(sys, "argv", ["workflow.py", "--action", "update-task", "--workflow", state["path"], "--input", update["path"]]):
            with self.assertRaisesRegex(ValueError, "cycle"):
                workflow.run()
        self.assertEqual(self.common.read_json(state["path"])["tasks"]["source"]["status"], "complete")

    def test_report_completion_requires_reflection_and_settled_screening(self):
        self.candidate("a", 4)
        self.candidate("failed", 5, converged=False)
        screening = self.put("screening.json", self.checker.screen(self.manifest))
        planning = module("synthesis-planning", "planning.py")
        text = "Sinter at 900 K."
        source = self.put("paper.txt", text)
        evidence = {"schema_version": 1, "sources": [{"evidence_id": "p1", "paper_id": "fixture", "url": "https://example.org/paper",
                    "access": "fulltext", "content_file": source["path"], "start": 0, "end": len(text), "candidate_id": "a"}]}
        plan = {"schema_version": 1, "candidate_id": "a", "origin_type": "database", "route_basis": "published",
                "parameters": [{"name": "temperature", "value": 900, "unit": "K", "basis": "published", "evidence_id": "p1"}],
                **{key: ["fixture"] for key in ("precursors", "steps", "equipment", "verification", "decision_criteria")}}
        checked = self.put("checked-plan.json", planning.check_plan(plan, evidence))
        report = module("research-report", "compose_research_report.py")
        args = ["compose_research_report.py", "--screening", screening["path"], "--plans", checked["path"], "--out-dir", "results/report"]
        with patch.object(sys, "argv", args):
            result = report.run()
        self.assertEqual(result["status"], "partial")
        self.assertEqual(set(result["incomplete_reasons"]), {
            "missing_reflection", "missing_phonon_analysis", "unresolved_screening"})
        self.manifest["candidates"].pop()
        screening = self.put("screening.json", self.checker.screen(self.manifest))
        reflection = self.put("reflection.json", {"items": [{"observation": "Only one candidate was evaluated.",
                              "action": "Expand the candidate pool.", "evidence": [self.common.file_identity(screening["path"])]}]})
        selected = self.common.read_json(screening["path"])["shortlist"][0]
        dispersion = self.put("phonon/dispersion.csv",
                              "q_x,q_y,q_z,distance,mode,segment,frequency_THz\n0,0,0,0,1,0,1.25\n")
        plot = self.put("phonon/dispersion.png", PNG)
        phonon = self.put("phonon/phonon.json", {
            "schema_version": 1, "status": "completed",
            "input_identity": selected["relaxed_structure"],
            "csv_identity": dispersion, "plot_identity": plot,
        })
        phonons = self.put("phonons.json", {
            "schema_version": 1,
            "analyses": [{"candidate_id": selected["candidate_id"], "artifact": phonon}],
        })
        selected = report.validate_legacy(self.common.read_json(screening["path"]), [self.common.read_json(checked["path"])],
            self.common.read_json(reflection["path"]), self.common.read_json(phonons["path"]))[1]
        self.assertEqual([row["candidate_id"] for row in selected], ["a"])
        if HAS_PYMATGEN:
            with patch.object(sys, "argv", [*args, "--reflection", reflection["path"], "--phonons", phonons["path"]]):
                result = report.run()
            self.assertEqual(result["status"], "completed")
            self.assertEqual(result["recommendations"], ["a"])
        self.put("screening.json", {})
        with self.assertRaisesRegex(ValueError, "Reflection evidence changed"):
            report.validate_legacy(self.checker.screen(self.manifest), [self.common.read_json(checked["path"])],
                                   self.common.read_json(reflection["path"]), None)

    def test_report_rejects_changed_original_structure(self):
        row = self.candidate("a", 4, "generated")
        screening = self.checker.screen(self.manifest)
        report = module("research-report", "compose_research_report.py")
        selected = report.validate_legacy(screening, [], {"items": []}, None)[0]
        self.assertEqual(selected[0]["generation"]["seed"], 1337)
        # Existing version-1 screenings stored the original only in relaxation.
        del screening["shortlist"][0]["structure"]
        selected = report.validate_legacy(screening, [], {"items": []}, None)[0]
        self.assertEqual(selected[0]["structure"], row["structure"])
        self.put("a/original.cif", "modified original")
        with self.assertRaisesRegex(ValueError, "structure or relaxation evidence changed"):
            report.validate_legacy(screening, [], {"items": []}, None)

    def test_materials_project_element_query_keeps_additional_elements_possible(self):
        provider = module("materials-search", "materials/providers/materials_project.py")
        with patch.dict(os.environ, {"MP_API_KEY": "synthetic-test-only"}), patch.object(provider, "request", return_value={"data": []}) as request:
            provider.query_elements(["Si", "Ge"], ["Pb"], 30)
        from urllib.parse import parse_qs, urlsplit
        query = parse_qs(urlsplit(request.call_args.args[0]).query)
        self.assertEqual(query["elements"], ["Si,Ge"])
        self.assertEqual(query["exclude_elements"], ["Pb"])
        self.assertNotIn("formula", query)

    def test_cli_writes_only_the_assigned_output_directory(self):
        self.candidate("a", 4)
        manifest = self.put("manifest.json", self.manifest)
        script = CORE / "thermal-screening/scripts/rank_candidates.py"
        result = subprocess.run([sys.executable, "-B", str(script), "--manifest", str(self.root / manifest["path"]),
                                 "--out-dir", "results/assigned-task"], cwd=self.root, capture_output=True, text=True)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertTrue((self.root / "results/assigned-task/screening.json").is_file())
        self.assertFalse((self.root / "results/research/rank_candidates").exists())


if __name__ == "__main__":
    unittest.main()
