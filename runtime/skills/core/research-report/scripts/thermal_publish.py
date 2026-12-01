"""Assemble the user report and the internal scientific audit record."""
from common import read_json
from report_delivery import clean_text, publish
from thermal_sections import literature_benchmarks, literature_records, render, verified_json


def evidence_value(value):
    if isinstance(value, list):
        return [evidence_value(item) for item in value]
    if isinstance(value, dict):
        return {key: evidence_value(item) for key, item in value.items()
                if key.casefold() not in {"stdout", "stderr", "error", "logs", "traceback", "prompt", "reasoning",
                                          "secret", "api_key", "token", "password", "command", "command_line"}}
    return clean_text(value) if isinstance(value, str) else value


def candidate_audit(row):
    fields = ("candidate_id", "formula", "origin_type", "validation", "reason", "failure", "elements",
              "structure", "relaxed_structure", "relaxation", "zero_pressure_relaxation",
              "generation", "generation_receipt", "original_novelty", "relaxed_novelty",
              "phonon", "hull", "free_energy_hull", "transport", "prediction", "match",
              "distance_W_mK", "thermal_conductivity_W_mK", "predictions_W_mK")
    data = {key: row[key] for key in fields if row.get(key) is not None}
    details = {
        "relaxation": ("converged", "software", "fmax_eV_A", "final_max_force_eV_A", "final_energy_eV", "model_sha256"),
        "phonon": ("csv_identity", "plot_identity", "software", "frequency_unit", "supercell", "amplitude",
                   "amplitude_A", "min_frequency_THz", "frequency_values", "model_sha256"),
        "hull": ("method", "temperature_K", "pressure_GPa", "energy_above_hull_eV_per_atom", "phases",
                 "decomposition", "model_sha256"),
        "transport": ("method", "temperature_K", "unit", "software", "converged", "model_sha256",
                      "mesh_relative_difference", "supercell_relative_difference", "convergence_tolerance",
                      "conductivity_tensor_W_mK", "thermal_conductivity_W_mK", "calculations"),
    }
    for key, fields in {**details, "free_energy_hull": details["hull"]}.items():
        if ref := row.get(key):
            try:
                doc = verified_json(ref)
            except (OSError, ValueError, KeyError):
                data[key] = {"status": "unverified"}
            else:
                data[key + "_details"] = {field: doc[field] for field in fields if field in doc}
    return evidence_value(data)


def deliver(args, screening, manifest, recommendations, leads, plans, result):
    searches, catalogues, papers = literature_records(args.literature)
    gaps = result.setdefault("incomplete_reasons", [])
    if any(not row["complete"] for row in searches):
        gaps.append("limited_literature_coverage")
    review = read_json(args.literature_review) if args.literature_review else {}
    if args.literature_review and review.get("status") != "complete":
        gaps.append("unresolved_literature_review")
    benchmarks, rejected = literature_benchmarks(review, papers)
    if rejected:
        gaps.append("unverified_literature_benchmarks")
    if gaps:
        result["status"] = "partial"
    rows = {row["candidate_id"]: dict(row) for row in manifest.get("candidates", [])}
    for row in [*screening.get("candidates", []), *screening.get("unresolved", []), *recommendations, *leads]:
        rows.setdefault(row["candidate_id"], {}).update({key: value for key, value in row.items() if value is not None})
    evidence = {
        "inputs": result["inputs"], "status": result["status"], "recommendations": result["recommendations"],
        "ranking_method": screening["ranking_method"], "target": screening["target"],
        "temperature_K": screening["temperature_K"], "pressure_GPa": manifest.get("pressure_GPa", 0),
        "literature_searches": searches, "catalogues": catalogues, "papers": evidence_value(papers),
        "literature_benchmarks": evidence_value(benchmarks),
        "candidates": [candidate_audit(row) for row in rows.values()],
        "database_references": evidence_value(screening.get("references", [])),
        "experimental_plans": evidence_value(plans), "incomplete_reasons": gaps,
        "reflection": evidence_value(result.get("reflection", {})),
    }
    report, attachments = render(screening, manifest, recommendations, leads, plans, papers, benchmarks,
                                 language=args.language or manifest.get("report_language", "en"),
                                 experiment=args.experiment_requested, incomplete=gaps)
    return publish(args.out_dir, report, result, evidence, attachments, bundle=args.bundle)
