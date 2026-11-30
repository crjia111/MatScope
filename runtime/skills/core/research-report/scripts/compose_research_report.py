"""Compose an auditable report from checked screening and preparation artifacts."""
from pathlib import Path
import csv
import math
from common import execute, output_parser, read_json, write_json, write_text, file_identity, workspace_path


def cell(value):
    return str(value if value is not None else "unknown").replace("|", "\\|").replace("\n", " ")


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


def compose(screening, plans, reflection, phonons=None):
    if screening.get("schema_version") != 1 or screening.get("ranking_method") != "kappa_p":
        raise ValueError("Use the versioned thermal-screening output")
    shortlist = screening.get("shortlist", [])
    alternatives = screening.get("generated_alternatives", [])
    selected = [*shortlist, *alternatives]
    phonon_by_id, missing_phonons = phonon_rows(phonons, selected)
    recommendations = [row for row in shortlist
                       if row["candidate_id"] in phonon_by_id
                       and phonon_by_id[row["candidate_id"]]["negative_count"] == 0]
    downgraded = [row for row in selected if row not in recommendations]
    selected_ids = [row["candidate_id"] for row in selected]
    originals = {}
    if len(set(selected_ids)) != len(selected_ids):
        raise ValueError("Report candidates must be unique across shortlist and alternatives")
    by_id = {}
    for checked in plans:
        if checked.get("schema_version") != 1 or checked.get("status") not in {"completed", "partial"} or "checks" not in checked:
            raise ValueError("Preparation plans must first pass synthesis-planning checks")
        candidate = checked["plan"]["candidate_id"]
        if candidate not in selected_ids:
            raise ValueError("Preparation plan does not belong to a selected candidate")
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
    lines = ["# Materials recommendation and preparation report", "",
             "Property: model-predicted lattice thermal conductivity at 300 K. Ranking method: Kappa-P.",
             "Kappa-MTP is reported separately as a sensitivity estimate. Predictions do not establish experimental performance or novelty.",
             "", "Target: " + cell(screening["target"]), "",
             "## Screening comparison", "",
             "| Candidate | Formula | Origin | Kappa-P, W/(m K) | Kappa-MTP, W/(m K) | Target deviation | Match | Preparation basis |",
             "| --- | --- | --- | --- | --- | --- | --- | --- |"]
    for row in selected:
        prediction = row.get("prediction")
        structure = row.get("relaxed_structure")
        if not prediction or not structure or file_identity(prediction["path"]) != prediction or file_identity(structure["path"]) != structure:
            raise ValueError("Report candidate evidence changed or is missing")
        relaxation = row.get("relaxation")
        if not relaxation or file_identity(relaxation["path"]) != relaxation:
            raise ValueError("Report structure or relaxation evidence changed or is missing")
        # Earlier v1 screening files retain the original in relaxation.json.
        original = row.get("structure") or read_json(relaxation["path"]).get("input_identity")
        if not original or file_identity(original["path"]) != original:
            raise ValueError("Report structure or relaxation evidence changed or is missing")
        originals[row["candidate_id"]] = original
        raw = read_json(prediction["path"])
        values = {item["method"]: item["thermal_conductivity_W_mK"] for item in raw.get("rows", [])
                  if item.get("input_identity") == structure}
        if values != row["predictions_W_mK"]:
            raise ValueError("Report values differ from the actual prediction output")
        target = screening["target"]
        value = values["kappa_p"]
        if target["kind"] == "point":
            distance = abs(value - target["value"])
            match = "nearest_prediction"
        else:
            distance = max(target["min"] - value, 0, value - target["max"])
            match = "predicted_in_range" if distance == 0 else "predicted_outside_range"
        if not math.isclose(distance, row["distance_W_mK"], rel_tol=1e-10, abs_tol=1e-12) or row["match"] != match:
            raise ValueError("Report target deviation or match label differs from actual values")
        checked = by_id.get(row["candidate_id"])
        basis = checked["plan"]["route_basis"] if checked else "missing"
        values = row["predictions_W_mK"]
        fields = [row["candidate_id"], row.get("formula"), row["origin_type"], values["kappa_p"],
                  values.get("kappa_mtp"), row["distance_W_mK"], row["match"], basis]
        lines.append("| " + " | ".join(cell(value) for value in fields) + " |")
    if alternatives:
        lines += ["", "The additional generated candidate is an exploratory alternative outside the primary shortlist. Its target deviation and preparation uncertainty remain explicit."]
    if not shortlist:
        lines += ["", "No candidate has usable target-screening evidence. Existing source evidence and unresolved tasks should be retained."]
    if screening["target"]["kind"] == "range" and screening.get("range_hit_count") == 0:
        lines += ["", "No prediction falls inside the requested range; any listed candidates are the nearest out-of-range alternatives."]
    lines += ["", "## Final recommendation", ""]
    if recommendations:
        lines += ["Only candidates with zero negative frequencies in the supplied sampled harmonic dispersion are eligible. This is a sampled-path gate, not a proof of full dynamical or thermodynamic stability.", "",
                  "| Rank | Candidate | Formula | Kappa-P, W/(m K) | Target deviation | Phonon minimum (THz) |", "| --- | --- | --- | --- | --- | --- |"]
        for rank, row in enumerate(recommendations, 1):
            phonon = phonon_by_id[row["candidate_id"]]
            lines.append("| " + " | ".join(cell(value) for value in (
                rank, row["candidate_id"], row.get("formula"), row["predictions_W_mK"]["kappa_p"],
                row["distance_W_mK"], phonon["minimum_THz"])) + " |")
    else:
        lines += ["No candidate passes the zero-imaginary-frequency requirement; no material is recommended."]
        if selected:
            fallback = selected[0]
            fallback_phonon = phonon_by_id.get(fallback["candidate_id"])
            if not fallback_phonon:
                status = "has no verified phonon result"
            elif fallback_phonon["negative_count"]:
                status = "has sampled imaginary modes"
            else:
                status = "passes the phonon gate but is outside the primary shortlist"
            lines += ["", "Downgraded research lead (not a recommendation): " + cell(fallback["candidate_id"]) +
                      " (" + cell(fallback.get("formula")) + "), the highest-ranked screening candidate; it " + status + "."]
        lines.append("Resolve the phonon result or screen additional candidates before making a material recommendation.")
    for row in selected:
        lines += ["", "## " + cell(row["candidate_id"]), "",
                  "Original structure: " + cell(originals[row["candidate_id"]]),
                  "Structure version: " + cell(row.get("structure_version")),
                  "Additional elements: " + cell(row.get("additional_elements", [])),
                  "Structure evidence: " + cell(row["relaxed_structure"]),
                  "Relaxation evidence: " + cell(row["relaxation"]),
                  "Prediction evidence: " + cell(row["prediction"]),
                  "Source records: " + cell(row.get("origins", [])),
                  "Generation provenance: " + cell(row.get("generation")),
                  "Novelty status: " + cell(row.get("novelty_status")),
                  "Synthesis evidence: " + cell(row.get("synthesis_evidence", [])),
                  "Measurement evidence: " + cell(row.get("measurement_evidence", []))]
        phonon = phonon_by_id.get(row["candidate_id"])
        if row in recommendations:
            lines.append("Final recommendation eligibility: eligible; no negative frequencies in the supplied sampled harmonic dispersion.")
        elif phonon and phonon["negative_count"]:
            lines.append("Final recommendation eligibility: downgraded; sampled imaginary frequencies were found.")
        elif phonon:
            lines.append("Final recommendation eligibility: phonon gate passed, but this exploratory alternative is not promoted into the primary shortlist.")
        else:
            lines.append("Final recommendation eligibility: unresolved; phonon evidence is missing.")
        if phonon:
            lines += ["Phonon analysis: " + cell(phonon["artifact"]),
                      "Phonon dispersion: " + cell(phonon["csv"]),
                      "Phonon minimum frequency: " + cell(phonon["minimum_THz"]) + " " + cell(phonon["frequency_unit"]),
                      "Imaginary frequencies sampled: " + cell(phonon["negative_count"])]
            if phonon["negative_count"]:
                lines.append("Most negative sampled modes (up to 8; full values and locations are in the dispersion CSV):")
                for mode in phonon["negative_samples"]:
                    lines.append("- " + cell(mode["frequency_THz"]) + " " + cell(phonon["frequency_unit"]) +
                                 "; segment " + cell(mode["segment"]) + "; q=" + cell(mode["q"]) +
                                 "; distance " + cell(mode["distance"]) + "; mode " + cell(mode["mode"]))
                lines.append("Interpretation: sampled negative modes require sensitivity checks with changed supercell or displacement amplitude; they do not alone establish thermodynamic instability.")
            else:
                lines.append("No negative frequencies were found on the sampled harmonic path; this does not establish stability at all wavevectors or temperatures.")
        else:
            lines.append("Phonon analysis: not supplied; imaginary-frequency status is unresolved.")
        checked = by_id.get(row["candidate_id"])
        if not checked:
            lines += ["", "Preparation plan is unavailable; synthesizability has not been established."]
            continue
        plan = checked["plan"]
        if plan["origin_type"] != row["origin_type"]:
            raise ValueError("Preparation origin differs from the candidate record")
        lines += ["", "Preparation basis: " + cell(plan["route_basis"]), "",
                  "| Parameter | Value | Unit | Basis | Evidence |", "| --- | --- | --- | --- | --- |"]
        for parameter in plan.get("parameters", []):
            source = checked.get("sources", {}).get(parameter.get("evidence_id"))
            citation = (f"{source['paper_id']} {source['url']} chars {source['start']}:{source['end']}" if source else parameter.get("evidence_id"))
            lines.append("| " + " | ".join(cell(parameter.get(key)) for key in ("name", "value", "unit", "basis")) + " | " + cell(citation) + " |")
        for field in ("precursors", "steps", "equipment", "verification", "decision_criteria", "limitations"):
            lines += ["", field.replace("_", " ").capitalize() + ": " + cell(plan.get(field, []))]
        lines += ["", "Unresolved preparation conditions: " + cell(checked.get("unresolved", []))]
    lines += ["", "## Unresolved candidates", ""]
    for row in screening.get("unresolved", []):
        lines.append("- " + cell(row["candidate_id"]) + " (" + cell(row.get("formula")) + ", "
                     + cell(row.get("origin_type")) + "): " + cell(row["reason"]))
        if row.get("generation"):
            lines.append("  Generation provenance: " + cell(row["generation"]))
    lines += ["", "## Reflection", ""]
    for item in reflection.get("items", []):
        if not item.get("observation") or not item.get("action") or not item.get("evidence"):
            raise ValueError("Reflection items need an observation, supporting artifacts and an action")
        for artifact in item["evidence"]:
            if file_identity(artifact["path"]) != artifact:
                raise ValueError("Reflection evidence changed or is missing")
        lines += ["- " + cell(item["observation"]) + " Next action: " + cell(item["action"]) + " Evidence: " + cell(item["evidence"])]
    if not reflection.get("items"):
        lines.append("No evidence-backed reflection items were supplied.")
    lines += ["", "Reflection proposes improvements for primary-agent review; it does not update shared memory or certify scientific correctness."]
    return "\n".join(lines) + "\n"


def run():
    parser = output_parser(__doc__)
    parser.add_argument("--screening", type=Path, required=True)
    parser.add_argument("--plans", type=Path, nargs="+", default=[])
    parser.add_argument("--reflection", type=Path)
    parser.add_argument("--phonons", type=Path,
                        help="Versioned index mapping candidate IDs to checked phonon.json artifacts")
    args = parser.parse_args()
    screening = read_json(args.screening)
    plans = [read_json(path) for path in args.plans]
    reflection = read_json(args.reflection) if args.reflection else {"items": []}
    phonons = read_json(args.phonons) if args.phonons else None
    text = compose(screening, plans, reflection, phonons)
    selected = [*screening.get("shortlist", []), *screening.get("generated_alternatives", [])]
    phonon_by_id, missing_phonons = phonon_rows(phonons, selected)
    recommendations = [row for row in screening.get("shortlist", [])
                       if row["candidate_id"] in phonon_by_id
                       and phonon_by_id[row["candidate_id"]]["negative_count"] == 0]
    downgraded = [row for row in selected if row not in recommendations]
    report = write_text(args.out_dir / "report.md", text)
    inputs = [file_identity(path) for path in [args.screening, *args.plans,
              *([args.reflection] if args.reflection else []), *([args.phonons] if args.phonons else [])]]
    missing = sorted({row["candidate_id"] for row in [*screening["shortlist"], *screening.get("generated_alternatives", [])]} - {plan["plan"]["candidate_id"] for plan in plans})
    incomplete = []
    if missing:
        incomplete.append("missing_preparation_plans")
    if any(plan["status"] == "partial" for plan in plans):
        incomplete.append("unresolved_preparation_conditions")
    if screening.get("status") != "completed" or screening.get("unresolved") or not screening["shortlist"]:
        incomplete.append("unresolved_screening")
    if not reflection.get("items"):
        incomplete.append("missing_reflection")
    if missing_phonons:
        incomplete.append("missing_phonon_analysis")
    if selected and not recommendations:
        incomplete.append("no_phonon_qualified_candidate")
    result = {"schema_version": 1, "status": "partial" if incomplete else "completed",
              "report": file_identity(report), "inputs": inputs, "missing_preparation_plans": missing,
              "incomplete_reasons": incomplete,
              "recommendation_rule": "zero_negative_frequencies_in_sampled_harmonic_dispersion",
              "recommendations": [row["candidate_id"] for row in recommendations],
              "downgraded_candidates": [row["candidate_id"] for row in downgraded],
              "downgrade_reasons": {
                  row["candidate_id"]: ("sampled_imaginary_modes" if row["candidate_id"] in phonon_by_id
                                        else "missing_phonon_analysis")
                  for row in downgraded
              },
              "reflection": reflection, "limitations": screening.get("limitations", [])}
    write_json(args.out_dir / "report.json", result)
    return result


if __name__ == "__main__":
    raise SystemExit(execute(run))
