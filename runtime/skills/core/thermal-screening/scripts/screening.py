"""Deterministic checks and target matching for 300 K lattice predictions."""
import math
import re
from pathlib import Path

from common import file_identity, read_json, workspace_path


def finite(value, *, positive=False):
    return (not isinstance(value, bool) and isinstance(value, (int, float))
            and math.isfinite(value) and (not positive or value > 0))


def target_spec(manifest):
    if manifest.get("unit", "W/(m K)") not in {"W/(m K)", "W/(m\u00b7K)", "W/m/K"}:
        raise ValueError("Normalize the target to W/(m K) and record any conversion before screening")
    if manifest.get("temperature_K", 300) != 300 or manifest.get("property", "lattice_thermal_conductivity") != "lattice_thermal_conductivity":
        raise ValueError("This screening model supports lattice thermal conductivity at 300 K only")
    target = manifest.get("target", {})
    if target.get("kind") == "point" and finite(target.get("value"), positive=True):
        return target
    if (target.get("kind") == "range" and finite(target.get("min")) and finite(target.get("max"), positive=True)
            and 0 <= target["min"] < target["max"]):
        return target
    raise ValueError("Supply a finite positive point target or a nonnegative increasing target range")


def reference(value):
    if isinstance(value, dict):
        identity = file_identity(value["path"])
        if not value.get("sha256") or identity["sha256"] != value["sha256"]:
            raise ValueError("Artifact hash changed or was not recorded: " + value["path"])
        return workspace_path(value["path"])
    if isinstance(value, str):
        return workspace_path(value)
    raise ValueError("Missing artifact reference")


def check_candidate(candidate, required, excluded):
    original = reference(candidate.get("structure"))
    if not isinstance(candidate.get("elements"), list) or not candidate["elements"]:
        raise ValueError("Candidate elements were not recorded")
    elements = set(candidate["elements"])
    if not set(required) <= elements or set(excluded) & elements:
        raise ValueError("Candidate violates the requested element constraints")
    if candidate.get("origin_type") not in {"database", "generated"}:
        raise ValueError("Candidate origin must be database or generated")
    if candidate.get("origin_type") == "database" and not candidate.get("origins"):
        raise ValueError("Database source identifiers are missing")
    if candidate.get("origin_type") == "generated" and not candidate.get("generation"):
        raise ValueError("Generation provenance is missing")
    relaxation_path = reference(candidate.get("relaxation"))
    relaxation = read_json(relaxation_path)
    if relaxation.get("converged") is not True:
        raise ValueError("Structure relaxation did not converge")
    if relaxation.get("input_identity") != file_identity(original):
        raise ValueError("Relaxation input does not match this candidate's original structure")
    relaxed = reference(relaxation.get("structure_identity"))
    if not finite(relaxation.get("final_max_force_eV_A")) or relaxation["final_max_force_eV_A"] < 0 or not finite(relaxation.get("fmax_eV_A"), positive=True):
        raise ValueError("Relaxation force evidence is missing or nonfinite")
    if relaxation["final_max_force_eV_A"] > relaxation["fmax_eV_A"] * (1 + 1e-8):
        raise ValueError("Final force exceeds the recorded convergence threshold")
    prediction_path = reference(candidate.get("prediction"))
    prediction = read_json(prediction_path)
    if prediction.get("status") not in {"completed", "partial"}:
        raise ValueError("Prediction has no completed usable result")
    models = prediction.get("model_identities")
    if not isinstance(models, dict) or not models or any(not isinstance(item, dict) or not re.fullmatch(r"[a-f0-9]{64}", str(item.get("sha256", ""))) for item in models.values()):
        raise ValueError("Prediction model hashes are missing")
    values = {}
    for row in prediction.get("rows", []):
        if workspace_path(row["input"]) != relaxed:
            continue
        if row.get("input_identity") != file_identity(relaxed):
            raise ValueError("Prediction structure changed or differs from the converged structure")
        if row.get("temperature_K") != 300 or set(row.get("elements", [])) != elements:
            raise ValueError("Prediction temperature or elements differ from the candidate")
        if any(not finite(row.get(key), positive=True) for key in ("bulk_GPa", "shear_GPa", "thermal_conductivity_W_mK")):
            raise ValueError("Prediction contains missing or nonphysical values")
        method = row.get("method")
        if method in {"kappa_p", "kappa_mtp"}:
            if method in values:
                raise ValueError("Duplicate prediction method for one structure")
            values[method] = row["thermal_conductivity_W_mK"]
    if "kappa_p" not in values:
        raise ValueError("The default Kappa-P comparison result is missing")
    return {"predictions_W_mK": values, "relaxed_structure": file_identity(relaxed),
            "relaxation": file_identity(relaxation_path), "prediction": file_identity(prediction_path)}


def screen(manifest, *, rank=True):
    if manifest.get("schema_version") != 1:
        raise ValueError("Unsupported candidate manifest version")
    target = target_spec(manifest)
    limit = manifest.get("recommendation_limit", 3)
    if isinstance(limit, bool) or not isinstance(limit, int) or not 1 <= limit <= 20:
        raise ValueError("recommendation_limit must be an integer from 1 to 20")
    required = manifest.get("required_elements")
    if not isinstance(required, list) or not required or any(not isinstance(value, str) for value in required):
        raise ValueError("Record the normalized required elements")
    excluded = manifest.get("excluded_elements", [])
    if set(required) & set(excluded):
        raise ValueError("A required element is also excluded")
    candidates = manifest.get("candidates")
    if not isinstance(candidates, list):
        raise ValueError("Expected a candidate array")
    identifiers = [row.get("candidate_id") for row in candidates]
    if any(not isinstance(ident, str) or not ident for ident in identifiers) or len(set(identifiers)) != len(identifiers):
        raise ValueError("Candidate IDs must be present and unique")
    accepted, unresolved = [], []
    for candidate in candidates:
        try:
            result = check_candidate(candidate, required, excluded)
            value = result["predictions_W_mK"]["kappa_p"]
            if target["kind"] == "point":
                distance = abs(value - target["value"])
                match = "nearest_prediction"
            else:
                distance = max(target["min"] - value, 0, value - target["max"])
                match = "predicted_in_range" if distance == 0 else "predicted_outside_range"
            accepted.append({"candidate_id": candidate["candidate_id"], "formula": candidate.get("formula"),
                "elements": candidate["elements"], "additional_elements": sorted(set(candidate["elements"]) - set(required)),
                "origin_type": candidate["origin_type"], "origins": candidate.get("origins", []),
                "structure": file_identity(reference(candidate["structure"])),
                "structure_version": candidate.get("structure_version"),
                "novelty_status": "unverified" if candidate["origin_type"] == "generated" else "existing_record",
                "generation": candidate.get("generation"), "experimental_structure_record": candidate.get("experimental_structure_record", False),
                "synthesis_evidence": candidate.get("synthesis_evidence", []), "measurement_evidence": candidate.get("measurement_evidence", []),
                "validation": "accepted_for_model_screening", "match": match, "distance_W_mK": distance,
                "relative_deviation": distance / target["value"] if target["kind"] == "point" else None,
                "prediction_type": "model_prediction", **result})
        except (ValueError, KeyError, TypeError, OSError) as exc:
            unresolved.append({"candidate_id": candidate["candidate_id"], "formula": candidate.get("formula"),
                               "origin_type": candidate.get("origin_type"), "generation": candidate.get("generation"),
                               "validation": "unresolved", "reason": str(exc)})
    if rank:
        accepted.sort(key=lambda row: (row["distance_W_mK"], -len(row["synthesis_evidence"]), row["candidate_id"]))
    in_range = [row for row in accepted if row["match"] == "predicted_in_range"]
    shortlist = (in_range if target["kind"] == "range" and in_range else accepted)[:limit]
    generated_alternatives = []
    if not any(row["origin_type"] == "generated" for row in shortlist):
        generated_alternatives = [row for row in accepted if row["origin_type"] == "generated"][:1]
    return {"schema_version": 1, "status": "completed" if accepted and not unresolved else "partial" if accepted else "no_usable_results",
            "target": target, "temperature_K": 300, "property": "lattice_thermal_conductivity", "unit": "W/(m K)",
            "ranking_method": "kappa_p", "candidates": accepted, "shortlist": shortlist,
            "generated_alternatives": generated_alternatives, "unresolved": unresolved,
            "range_hit_count": len(in_range) if target["kind"] == "range" else None,
            "limitations": ["Predictions do not establish experimental performance, synthesizability, thermodynamic stability, or novelty.",
                            "Kappa-MTP is a separate sensitivity estimate, not a confidence interval."]}
