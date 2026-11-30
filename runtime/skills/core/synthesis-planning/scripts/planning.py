"""Check preparation proposals against located, accessible source text."""
from common import workspace_path, file_identity
from urllib.parse import urlsplit


def source_text(source):
    if source.get("access") != "fulltext" or not source.get("paper_id") or not source.get("url"):
        raise ValueError("Published parameters need a full-text paper ID and resolvable source URL")
    url = urlsplit(source["url"])
    if url.scheme not in {"http", "https"} or not url.hostname or url.username or url.password:
        raise ValueError("Use a source URL without embedded credentials")
    text = workspace_path(source["content_file"]).read_text(encoding="utf-8-sig")
    start, end = source.get("start"), source.get("end")
    if isinstance(start, bool) or isinstance(end, bool) or not isinstance(start, int) or not isinstance(end, int) or not 0 <= start < end <= len(text):
        raise ValueError("Record actual Unicode character offsets for the supporting passage")
    excerpt = text[start:end]
    if source.get("quote") is not None and source["quote"] != excerpt:
        raise ValueError("Quoted evidence differs from the source text")
    return excerpt


def check_plan(plan, evidence):
    if plan.get("schema_version") != 1 or evidence.get("schema_version") != 1:
        raise ValueError("Unsupported preparation plan or evidence version")
    if not plan.get("candidate_id") or plan.get("origin_type") not in {"database", "generated"}:
        raise ValueError("Preparation plan must identify an existing or generated candidate")
    if plan.get("route_basis") not in {"published", "analogue", "hypothesis"}:
        raise ValueError("Distinguish a published route, an analogue route and a hypothesis")
    if plan["origin_type"] == "generated" and plan["route_basis"] == "published":
        raise ValueError("A generated structure has no established direct preparation route; cite analogues or describe a hypothesis")
    sources = {row["evidence_id"]: row for row in evidence.get("sources", [])}
    if len(sources) != len(evidence.get("sources", [])):
        raise ValueError("Evidence IDs must be unique")
    findings, unresolved, source_artifacts, located_sources = [], [], {}, {}
    if not plan.get("parameters"):
        unresolved.append("parameters")
    for index, parameter in enumerate(plan.get("parameters", [])):
        basis = parameter.get("basis")
        if basis == "unresolved":
            unresolved.append(parameter.get("name", str(index)))
            continue
        if basis not in {"published", "analogue", "proposed"}:
            raise ValueError("Every parameter must distinguish published, analogue, proposed or unresolved")
        if basis in {"published", "analogue"}:
            source = sources.get(parameter.get("evidence_id"))
            if source is None:
                raise ValueError("Parameter names an unknown evidence ID")
            excerpt = source_text(source)
            source_artifacts[source["evidence_id"]] = file_identity(source["content_file"])
            located_sources[source["evidence_id"]] = {key: source.get(key) for key in
                ("paper_id", "url", "access", "content_file", "start", "end", "candidate_id")}
            if basis == "published" and (plan["origin_type"] == "generated" or source.get("candidate_id") != plan["candidate_id"]):
                raise ValueError("Direct published parameters must refer to this exact candidate")
            values = parameter.get("value")
            values = values if isinstance(values, list) else [values]
            if any(value is None or str(value) not in excerpt for value in values) or not parameter.get("unit") or parameter["unit"] not in excerpt:
                raise ValueError("Parameter value or source unit cannot be located in the cited passage")
            findings.append({"parameter": parameter.get("name"), "evidence_id": parameter["evidence_id"],
                             "basis": basis, "value": parameter.get("value"), "unit": parameter.get("unit"),
                             "check": "value_and_unit_located"})
        elif not parameter.get("rationale"):
            raise ValueError("Proposed parameters require an explicit rationale and must not imply measurement")
    for field in ("precursors", "steps", "equipment", "verification", "decision_criteria"):
        if not plan.get(field):
            unresolved.append(field)
    if plan["route_basis"] == "published" and not any(item["basis"] == "published" for item in findings):
        raise ValueError("A published route needs direct full-text parameter evidence")
    if plan["route_basis"] in {"analogue", "hypothesis"}:
        unresolved.append("candidate_specific_synthesis_requires_validation")
    return {"schema_version": 1, "status": "partial" if unresolved else "completed", "plan": plan,
            "checks": findings, "unresolved": unresolved, "source_artifacts": source_artifacts, "sources": located_sources,
            "limitations": ["Checks verify source locations and recorded values, not chemical feasibility or safe facility operation.",
                            "All preparation steps and expected outcomes remain proposals."]}
