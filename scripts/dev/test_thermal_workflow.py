"""Offline contract tests; fixture predictions are not scientific calculations."""
import importlib.util
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch

CORE = Path(__file__).resolve().parents[2] / "runtime/skills/core"


def module(skill, name):
    scripts = CORE / skill / "scripts"
    for key in ("common", "screening", "planning", "runtime_assets", "http_client"):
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
        path.write_text(json.dumps(value) if not isinstance(value, str) else value, encoding="utf8")
        return self.common.file_identity(path)

    def candidate(self, ident, value, origin="database", *, converged=True):
        original = self.put(ident + "/original.cif", "fixture original " + ident)
        relaxed = self.put(ident + "/relaxed.cif", "fixture relaxed " + ident)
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
        self.manifest["candidates"].append(record)
        return record

    def test_point_target_never_invents_a_tolerance(self):
        self.candidate("a", 4)
        result = self.checker.screen(self.manifest)
        self.assertEqual(result["shortlist"][0]["match"], "nearest_prediction")
        self.assertEqual(result["shortlist"][0]["relative_deviation"], .2)
        self.assertEqual(result["shortlist"][0]["predictions_W_mK"], {"kappa_p": 4, "kappa_mtp": 6})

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
        self.assertIn("exploratory alternative", report.compose(result, [], {"items": []}))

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
        self.assertIn("https://example.org/paper chars", report.compose(screened, [checked], {"items": []}))
        checked["plan"]["parameters"][0]["value"] = 1000
        with self.assertRaises(ValueError):
            report.compose(screened, [checked], {"items": []})

    def test_report_rechecks_actual_prediction_values_and_reflection_hashes(self):
        self.candidate("a", 4)
        screening = self.checker.screen(self.manifest)
        report = module("research-report", "compose_research_report.py")
        text = report.compose(screening, [], {"items": []})
        self.assertIn("Preparation plan is unavailable", text)
        screening["shortlist"][0]["predictions_W_mK"]["kappa_p"] = 100
        with self.assertRaises(ValueError):
            report.compose(screening, [], {"items": []})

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
        text = report.compose(screening, [], {"items": []}, index)
        self.assertIn("Imaginary frequencies sampled: 1", text)
        self.assertIn("- -0.12 THz; segment 1; q=(0.0, 0.0, 0.0)", text)
        self.assertIn("sensitivity checks", text)
        self.assertIn("no material is recommended", text)
        self.assertIn("Downgraded research lead", text)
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
        self.assertIn("no_phonon_qualified_candidate", result["incomplete_reasons"])
        self.put("phonon/dispersion.csv", "changed after indexing")
        with self.assertRaisesRegex(ValueError, "CSV hash is missing or changed"):
            report.compose(screening, [], {"items": []}, index)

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
        text = report.compose(screening, [], {"items": []}, {"schema_version": 1, "analyses": analyses})
        recommendation_section = text.split("## Final recommendation", 1)[1].split("## imaginary", 1)[0]
        self.assertIn("| 1 | clear |", recommendation_section)
        self.assertNotIn("imaginary", recommendation_section)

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
            "missing_reflection", "missing_phonon_analysis", "no_phonon_qualified_candidate", "unresolved_screening"})
        self.manifest["candidates"].pop()
        screening = self.put("screening.json", self.checker.screen(self.manifest))
        reflection = self.put("reflection.json", {"items": [{"observation": "Only one candidate was evaluated.",
                              "action": "Expand the candidate pool.", "evidence": [self.common.file_identity(screening["path"])]}]})
        selected = self.common.read_json(screening["path"])["shortlist"][0]
        dispersion = self.put("phonon/dispersion.csv",
                              "q_x,q_y,q_z,distance,mode,segment,frequency_THz\n0,0,0,0,1,0,1.25\n")
        plot = self.put("phonon/dispersion.png", "fixture plot")
        phonon = self.put("phonon/phonon.json", {
            "schema_version": 1, "status": "completed",
            "input_identity": selected["relaxed_structure"],
            "csv_identity": dispersion, "plot_identity": plot,
        })
        phonons = self.put("phonons.json", {
            "schema_version": 1,
            "analyses": [{"candidate_id": selected["candidate_id"], "artifact": phonon}],
        })
        with patch.object(sys, "argv", [*args, "--reflection", reflection["path"], "--phonons", phonons["path"]]):
            result = report.run()
            self.assertEqual(result["status"], "completed")
            self.assertEqual(result["recommendations"], ["a"])
        self.put("screening.json", {})
        with self.assertRaisesRegex(ValueError, "Reflection evidence changed"):
            report.compose(self.checker.screen(self.manifest), [self.common.read_json(checked["path"])], self.common.read_json(reflection["path"]))

    def test_report_rejects_changed_original_structure(self):
        row = self.candidate("a", 4, "generated")
        screening = self.checker.screen(self.manifest)
        report = module("research-report", "compose_research_report.py")
        text = report.compose(screening, [], {"items": []})
        self.assertIn("Generation provenance", text)
        self.assertIn("1337", text)
        # Existing version-1 screenings stored the original only in relaxation.
        del screening["shortlist"][0]["structure"]
        self.assertIn(row["structure"]["sha256"], report.compose(screening, [], {"items": []}))
        self.put("a/original.cif", "modified original")
        with self.assertRaisesRegex(ValueError, "structure or relaxation evidence changed"):
            report.compose(screening, [], {"items": []})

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
