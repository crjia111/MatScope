"""Compose an auditable report from checked screening and preparation artifacts."""
from pathlib import Path
import csv
import math
from common import execute, output_parser, read_json, file_identity, workspace_path
from thermal_publish import deliver


def phonon_rows(index, selected):
    if index is None:
        return {}, True
    if index.get("schema_version") != 1 or not isinstance(index.get("analyses"), list):
        raise ValueError("Phonon analysis index must use schema_version 1")
    selected_by_id = {row["candidate_id"]: row for row in selected}
    result = {}
    for item in index["analyses"]:
        candidate = item.get("candidate_id")
        artifact = item.get("artifact")
        if candidate not in selected_by_id or candidate in result:
            raise ValueError("Phonon analyses must reference selected candidates at most once")
        if not isinstance(artifact, dict) or file_identity(artifact["path"]) != artifact:
            raise ValueError("Phonon artifact hash is missing or changed")
        document = read_json(artifact["path"])
        if document.get("schema_version") != 1 or document.get("status") != "completed":
            raise ValueError("Phonon artifact is not a completed schema version 1 result")
        if document.get("input_identity") != selected_by_id[candidate].get("relaxed_structure"):
            raise ValueError("Phonon input does not match the selected relaxed structure")
        if document.get("frequency_unit", "THz") != "THz":
            raise ValueError("Phonon frequency unit must be THz")
        csv_artifact = document.get("csv_identity")
        plot_artifact = document.get("plot_identity")
        if not isinstance(csv_artifact, dict) or file_identity(csv_artifact["path"]) != csv_artifact:
            raise ValueError("Phonon dispersion CSV hash is missing or changed")
        if not isinstance(plot_artifact, dict) or file_identity(plot_artifact["path"]) != plot_artifact:
            raise ValueError("Phonon dispersion plot hash is missing or changed")
        rows = []
        with workspace_path(csv_artifact["path"]).open(newline="", encoding="utf-8-sig") as stream:
            for raw in csv.DictReader(stream):
                try:
                    row = {"frequency_THz": float(raw["frequency_THz"]),
                           "q": tuple(float(raw[key]) for key in ("q_x", "q_y", "q_z")),
                           "distance": float(raw["distance"]), "mode": int(raw["mode"]),
                           "segment": int(raw["segment"])}
                except (KeyError, TypeError, ValueError) as exc:
                    raise ValueError("Phonon dispersion CSV contains an invalid row") from exc
                if not math.isfinite(row["frequency_THz"]) or any(
                    not math.isfinite(value) for value in (*row["q"], row["distance"])
                ):
                    raise ValueError("Phonon dispersion contains a nonfinite value")
                rows.append(row)
        if not rows:
            raise ValueError("Phonon dispersion contains no frequency rows")
        negative = sorted((row for row in rows if row["frequency_THz"] < 0),
                          key=lambda row: row["frequency_THz"])
        result[candidate] = {"artifact": artifact, "csv": csv_artifact, "plot": plot_artifact,
                             "frequency_unit": document.get("frequency_unit", "THz"),
                             "minimum_THz": min(row["frequency_THz"] for row in rows),
                             "negative_count": len(negative), "negative_samples": negative[:8]}
    return result, set(selected_by_id) - set(result) != set()


def checked_plans(plans, selected):
    origins = {row["candidate_id"]: row["origin_type"] for row in selected}
    by_id = {}
    for checked in plans:
        if checked.get("schema_version") != 1 or checked.get("status") not in {"completed", "partial"} or "checks" not in checked:
            raise ValueError("Preparation plans must first pass synthesis-planning checks")
        candidate = checked["plan"]["candidate_id"]
        if candidate not in origins or checked["plan"].get("origin_type") != origins[candidate]:
            raise ValueError("Preparation plan does not belong to this candidate and origin")
        if candidate in by_id:
            raise ValueError("Duplicate preparation plan for a candidate")
        for source in checked.get("source_artifacts", {}).values():
            if file_identity(source["path"]) != source:
                raise ValueError("Preparation source text changed after its check")
        for parameter in checked["plan"].get("parameters", []):
            if parameter.get("basis") not in {"published", "analogue"}:
                continue
            source = checked.get("sources", {}).get(parameter.get("evidence_id"))
            if not source or source.get("access") != "fulltext":
                raise ValueError("Preparation citation metadata is missing")
            text = workspace_path(source["content_file"]).read_text(encoding="utf-8-sig")
            excerpt = text[source["start"]:source["end"]]
            values = parameter["value"] if isinstance(parameter["value"], list) else [parameter["value"]]
            if any(str(value) not in excerpt for value in values) or parameter["unit"] not in excerpt:
                raise ValueError("Preparation parameter differs from the located source")
        by_id[candidate] = checked
    return by_id


def validate_legacy(screening, plans, reflection, phonons):
    if screening.get("schema_version") != 1 or screening.get("ranking_method") != "kappa_p":
        raise ValueError("Use the versioned thermal-screening output")
    shortlist = screening.get("shortlist", [])
    selected = [*shortlist, *screening.get("generated_alternatives", [])]
    if len({row["candidate_id"] for row in selected}) != len(selected):
        raise ValueError("Report candidates must be unique across shortlist and alternatives")
    checked_plans(plans, selected)
    phonon_by_id, missing_phonons = phonon_rows(phonons, selected)
    enriched = []
    for row in selected:
        prediction, relaxed, relaxation = (row.get(key) for key in ("prediction", "relaxed_structure", "relaxation"))
        if not all(ref and file_identity(ref["path"]) == ref for ref in (prediction, relaxed, relaxation)):
            raise ValueError("Report structure, relaxation or prediction evidence changed or is missing")
        original = row.get("structure") or read_json(relaxation["path"]).get("input_identity")
        if not original or file_identity(original["path"]) != original:
            raise ValueError("Report structure or relaxation evidence changed or is missing")
        raw = read_json(prediction["path"])
        values = {item["method"]: item["thermal_conductivity_W_mK"] for item in raw.get("rows", [])
                  if item.get("input_identity") == relaxed}
        if values != row["predictions_W_mK"]:
            raise ValueError("Report values differ from the actual prediction output")
        target, value = screening["target"], values["kappa_p"]
        if target["kind"] == "point":
            distance = abs(value - target["value"])
            match = "nearest_prediction"
        else:
            distance = max(target["min"] - value, 0, value - target["max"])
            match = "predicted_in_range" if distance == 0 else "predicted_outside_range"
        if not math.isclose(distance, row["distance_W_mK"], rel_tol=1e-10, abs_tol=1e-12) or row["match"] != match:
            raise ValueError("Report target deviation or match label differs from actual values")
        enriched.append({**row, "structure": original, "phonon": phonon_by_id.get(row["candidate_id"], {}).get("artifact")})
    for item in reflection.get("items", []):
        if not item.get("observation") or not item.get("action") or not item.get("evidence"):
            raise ValueError("Reflection items need an observation, supporting artifacts and an action")
        for artifact in item["evidence"]:
            if file_identity(artifact["path"]) != artifact:
                raise ValueError("Reflection evidence changed or is missing")
    recommendations = [row for row in enriched[:len(shortlist)]
                       if row["phonon"] and phonon_by_id[row["candidate_id"]]["negative_count"] == 0
                       and row["match"] != "predicted_outside_range"]
    return enriched, recommendations, phonon_by_id, missing_phonons


def compose_legacy(args, screening, plans, result):
    reflection = read_json(args.reflection) if args.reflection else {"items": []}
    phonons = read_json(args.phonons) if args.phonons else None
    selected, recommendations, phonon_by_id, missing_phonons = validate_legacy(screening, plans, reflection, phonons)
    downgraded = [row for row in selected if row not in recommendations]
    missing, incomplete = preparation_gaps(args, recommendations, plans)
    if screening.get("status") != "completed":
        incomplete.append("unresolved_screening")
    if not reflection.get("items"):
        incomplete.append("missing_reflection")
    if missing_phonons and selected:
        incomplete.append("missing_phonon_analysis")
    result.update(status="partial" if incomplete else "completed",
                  missing_preparation_plans=missing, incomplete_reasons=incomplete,
                  recommendations=[row["candidate_id"] for row in recommendations],
                  recommendation_rule="zero_negative_frequencies_in_sampled_harmonic_dispersion",
                  downgraded_candidates=[row["candidate_id"] for row in downgraded],
                  downgrade_reasons={row["candidate_id"]: legacy_downgrade(row, phonon_by_id) for row in downgraded},
                  reflection=reflection)
    return deliver(args, screening, {"candidates": selected}, recommendations, downgraded[:1], plans, result)


def legacy_downgrade(row, phonons):
    if not row["phonon"]:
        return "missing_phonon_analysis"
    if phonons[row["candidate_id"]]["negative_count"]:
        return "sampled_imaginary_modes"
    return "outside_target" if row["match"] == "predicted_outside_range" else "exploratory_alternative"


def preparation_gaps(args, recommendations, plans):
    if not args.experiment_requested:
        return [], []
    by_id = {item["plan"]["candidate_id"]: item for item in plans}
    missing = sorted({row["candidate_id"] for row in recommendations} - by_id.keys())
    incomplete = ["missing_preparation_plans"] if missing else []
    if any(by_id.get(row["candidate_id"], {}).get("status") == "partial" for row in recommendations):
        incomplete.append("unresolved_preparation_conditions")
    return missing, incomplete


def compose_research(args, screening, plans, result):
    import sys
    sys.path.append(str(Path(__file__).resolve().parents[2] / "thermal-screening" / "scripts"))
    from screening import reference, screen

    manifest = read_json(reference(screening["manifest"]))
    result["inputs"].append(screening["manifest"])
    validated = screen(manifest)
    if any(screening.get(key) != validated[key] for key in (
        "shortlist", "candidates", "references", "temperature_K", "target", "generated_alternatives",
        "formula_mode", "known_formulas", "formula_checks", "generation_gaps"
    )):
        raise ValueError("The screening document differs from the validated candidate manifest")
    recommendations = validated["shortlist"]
    checked_plans(plans, recommendations)
    missing, incomplete = preparation_gaps(args, recommendations, plans)
    if validated.get("evidence_gap_ids") or manifest.get("generation_gaps"):
        incomplete.append("unresolved_screening")
    result.update(status="partial" if incomplete else "completed",
                  recommendations=[row["candidate_id"] for row in recommendations],
                  missing_preparation_plans=missing, incomplete_reasons=incomplete,
                  limitations=validated["limitations"])
    return deliver(args, validated, manifest, recommendations, validated["generated_alternatives"], plans, result)


def run():
    parser = output_parser(__doc__)
    parser.add_argument("--screening", type=Path, required=True)
    parser.add_argument("--plans", type=Path, nargs="+", default=[])
    parser.add_argument("--reflection", type=Path)
    parser.add_argument("--experiment-requested", action="store_true")
    parser.add_argument("--phonons", type=Path)
    parser.add_argument("--language", choices=("en", "zh"))
    parser.add_argument("--bundle", action="store_true")
    parser.add_argument("--literature", type=Path, nargs="+", default=[])
    parser.add_argument("--literature-review", type=Path)
    args = parser.parse_args()
    screening = read_json(args.screening)
    paths = [args.screening, *args.plans, *args.literature,
             *(path for path in (args.reflection, args.phonons, args.literature_review) if path)]
    result = {"schema_version": screening.get("schema_version"), "inputs": [file_identity(path) for path in paths],
              "limitations": screening.get("limitations", [])}
    plans = [read_json(path) for path in args.plans]
    if screening.get("schema_version") == 2:
        return compose_research(args, screening, plans, result)
    return compose_legacy(args, screening, plans, result)


if __name__ == "__main__":
    raise SystemExit(execute(run))
