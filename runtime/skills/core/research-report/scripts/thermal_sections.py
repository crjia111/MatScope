"""Render a thermal report using only checked scientific fields."""
import csv
from io import StringIO
import math
import re

from common import file_identity, read_json
from report_delivery import checked_bytes, clean_text, public_url


def text(value):
    return clean_text(value if value is not None else "").replace("\n", " ").replace("\r", " ").translate(
        str.maketrans({"|": r"\|", "[": r"\[", "]": r"\]", "<": "&lt;", ">": "&gt;"})
    )


def number(value, missing):
    return f"{value:.6g}" if type(value) in {int, float} and math.isfinite(value) else missing


def table(lines, headers, rows):
    lines.extend(("| " + " | ".join(headers) + " |", "| " + " | ".join(["---"] * len(headers)) + " |"))
    lines.extend("| " + " | ".join(map(str, row)) + " |" for row in rows)
    lines.append("")


def verified_json(identity):
    if file_identity(identity["path"]) != identity:
        raise ValueError("Report evidence is missing or changed")
    return read_json(identity["path"])


def png(identity):
    data = checked_bytes(identity)
    if not data.startswith(b"\x89PNG\r\n\x1a\n"):
        raise ValueError("A checked figure must be a PNG")
    return data


def structure_files(row, attachments):
    import json
    from pymatgen.core import Structure
    from pymatgen.symmetry.analyzer import SpacegroupAnalyzer

    ident = row["candidate_id"]
    if not re.fullmatch(r"[A-Za-z0-9][A-Za-z0-9_-]*", ident):
        raise ValueError("Candidate ID is unsuitable for an attachment name")
    cif = checked_bytes(row["relaxed_structure"])
    structure = Structure.from_str(cif.decode("utf-8-sig"), fmt="cif")
    data = structure.as_dict()
    if Structure.from_dict(data) != structure:
        raise ValueError("The exported JSON does not reproduce the checked CIF")
    prefix = "structures/" + ident
    attachments[prefix + ".cif"] = cif
    attachments[prefix + "_pymatgen.json"] = (
        json.dumps(data, ensure_ascii=False, indent=2, allow_nan=False) + "\n"
    ).encode("utf-8")
    analyzer = SpacegroupAnalyzer(structure)
    symmetry = analyzer.get_symmetry_dataset()
    representatives, contacts = set(), []
    for site in structure:
        if site.species_string in representatives or len(representatives) == 4:
            continue
        representatives.add(site.species_string)
        neighbors = structure.get_neighbors(site, 5)
        if neighbors:
            nearest = min(neighbors, key=lambda neighbor: neighbor.nn_distance)
            contacts.append(f"{site.species_string}–{nearest.species_string} {nearest.nn_distance:.3f} Å")
    return {"group": analyzer.get_space_group_symbol() if symmetry is not None else None,
            "wyckoff": ", ".join(dict.fromkeys(
                f"{site.species_string} {letter}" for site, letter in zip(structure, symmetry.wyckoffs)
            )) if symmetry is not None else None,
            "lattice": (*structure.lattice.abc, *structure.lattice.angles), "contacts": ", ".join(contacts)}


def phonon_summary(row, attachments, *, export):
    if not row.get("phonon"):
        return {}
    evidence = verified_json(row["phonon"])
    if evidence.get("status") != "completed" or evidence.get("input_identity") != row.get("relaxed_structure"):
        return {}
    csv_text = checked_bytes(evidence["csv_identity"]).decode("utf-8-sig")
    modes = list(csv.DictReader(StringIO(csv_text)))
    frequencies = [float(mode["frequency_THz"]) for mode in modes]
    if not frequencies or not all(math.isfinite(value) for value in frequencies):
        raise ValueError("Phonon evidence must contain finite frequencies")
    negative = [mode for mode, value in zip(modes, frequencies) if value < 0]
    result = {"count": len(negative), "sample_count": len(frequencies), "minimum": min(frequencies),
              "negative": sorted(negative, key=lambda mode: float(mode["frequency_THz"]))[:3]}
    if export and evidence.get("plot_identity"):
        name = "figures/" + row["candidate_id"] + "_phonon.png"
        attachments[name] = png(evidence["plot_identity"])
        result["figure"] = name
    return result


def literature_records(paths):
    searches, catalogues, papers = [], [], {}
    for path in paths:
        summary = read_json(path)
        searches.append({"summary": file_identity(path), "complete": bool(summary.get("search_complete")),
                         "date": summary.get("date"), "formula_evidence": summary.get("formula_evidence", {})})
        for catalogue in summary["catalogues"]:
            catalogues.append({"query": clean_text(catalogue["query"]),
                               "catalogue": catalogue["catalogue"],
                               "search_complete": bool(summary.get("search_complete")),
                               "date": summary.get("date")})
            checked_bytes(catalogue["catalogue"])
            for item in catalogue.get("papers", []):
                ident = item["paper_id"]
                record = papers.setdefault(ident, {})
                for field in ("title", "authors", "year", "venue", "doi", "abstract"):
                    if item.get(field):
                        record[field] = clean_text(item[field])
                record["url"] = public_url(item.get("doi_url") or item.get("url"))
                if item.get("fulltext"):
                    if file_identity(item["fulltext"]["path"]) != item["fulltext"]:
                        raise ValueError("Literature full text changed after collection")
                    record["fulltext"] = item["fulltext"]
                for field in ("sources", "queries"):
                    if item.get(field):
                        record[field] = list(dict.fromkeys([*record.get(field, []), *item[field]]))
    return searches, catalogues, papers


def literature_benchmarks(review, papers):
    def reported_number(value):
        literal = format(value, "g")
        padding = "0*" if "." in literal else r"(?:\.0+)?"
        return r"(?<![\d.+-])" + re.escape(literal) + padding

    matches, rejected = [], 0
    entries = review.get("thermal_benchmarks", [])
    if not isinstance(entries, list):
        return [], 1
    for entry in entries:
        if not isinstance(entry, dict) or not isinstance(entry.get("paper_id"), str):
            rejected += 1
            continue
        paper = papers.get(entry.get("paper_id"), {})
        start, end = entry.get("start"), entry.get("end")
        values = (entry.get("temperature_K"), entry.get("conductivity_W_mK"))
        unit = entry.get("source_unit")
        if (not paper.get("fulltext") or not isinstance(entry.get("formula"), str) or not entry["formula"]
                or entry.get("evidence_type") not in ("measured", "calculated")
                or entry.get("property") != "lattice"
                or unit not in ("W/(m K)", "W/mK", "W/m K", "W m−1 K−1", "W m-1 K-1", "W m⁻¹ K⁻¹",
                                "W·m−1 K−1", "W·m−1·K−1")
                or not all(type(value) in {int, float} and math.isfinite(value) and value > 0 for value in values)
                or type(start) is not int or type(end) is not int or not 0 <= start < end <= start + 1500):
            rejected += 1
            continue
        fulltext = checked_bytes(paper["fulltext"]).decode("utf-8-sig")
        passage = fulltext[start:end]
        if (end > len(fulltext) or entry["formula"] not in passage
                or not re.search(r"lattice thermal conductivity|\bκ\s*_?L\b|晶格热导率", passage, re.I)
                or not re.search(reported_number(values[0]) + r"\s*K\b", passage)
                or not re.search(reported_number(values[1]) + r"\s*" + re.escape(unit), passage)):
            rejected += 1
            continue
        matches.append({key: entry[key] for key in (
            "paper_id", "formula", "evidence_type", "property", "temperature_K",
            "conductivity_W_mK", "source_unit", "start", "end"
        )})
    return matches, rejected


def render(screening, brief, recommendations, leads, plans, papers, benchmarks, *, language, experiment, incomplete,
           formula_coverage=None):
    def t(english, chinese):
        return chinese if language == "zh" else english

    unknown = t("Insufficient evidence", "证据不足")
    uncalculated = t("Not calculated", "未计算")
    missing = t("No verified evidence was supplied for this item.", "此项缺少经核验的证据。")
    attachments, references, reference_index = {}, [], {}
    lines = []

    def section(english, chinese):
        lines.extend(("", "## " + t(english, chinese), ""))

    def cite(ident, label, url="", access=""):
        if ident not in reference_index:
            reference_index[ident] = len(references) + 1
            label = text(label or ident)
            target = public_url(url)
            if target and not re.search(r"[\s()<>]", target):
                label = f"[{label}]({target})"
            references.append(f"{len(references) + 1}. {label}" + (f" ({access})" if access else ""))
        return f"[{reference_index[ident]}]"

    temperature = number(screening.get("temperature_K"), unknown)
    pressure = number(brief.get("pressure_GPa", 0), unknown)
    target = screening["target"]
    goal = (f"{target['min']}–{target['max']}" if target["kind"] == "range" else str(target["value"]))
    if target.get("tolerance") is not None:
        goal += f" ± {target['tolerance']}"
    conditions = t(f"Target κL {goal} W/(m K) at {temperature} K and {pressure} GPa.",
                   f"晶格热导率目标为 {goal} W/(m K)，温度 {temperature} K，压力 {pressure} GPa。")
    point_only = target["kind"] == "point" and target.get("tolerance") is None
    calculated = screening["ranking_method"] == "phono3py_rta"
    method = t("MatterSim–Phono3py (RTA), calculated", "MatterSim–Phono3py（RTA）计算") if calculated else t(
        "Kappa-P model prediction", "Kappa-P 模型预测")
    empty = t("No candidate qualifies for a formal recommendation.", "暂无符合条件的推荐。")
    title = t("Lattice thermal conductivity research report", "低热导率材料筛选与评估研究报告")
    system = ", ".join(brief.get("formulas") or brief.get("required_elements") or [])
    lines.append("# " + title + (f" — {text(system)}" if system else ""))
    section("Summary and key findings", "摘要与核心结论")
    if brief.get("query"):
        lines.append(t("Research objective and search scope", "研究目标与检索范围") + " — " + text(brief["query"]))
    if brief.get("excluded_elements"):
        lines.append(t("Excluded elements", "排除元素") + " — " + text(", ".join(brief["excluded_elements"])))
    lines.extend((conditions, t("Report status — partial.", "报告状态为部分完成。") if incomplete else
                  t("Report status — complete.", "报告已完成。"), ""))
    if point_only:
        lines.extend((t("A point target without a tolerance is ranked by distance from the target.",
                        "目标为单点且未指定容差，按与目标值的距离排序。"), ""))
    structures, phonons, hulls = {}, {}, {}
    for row in recommendations:
        ident = row["candidate_id"]
        structures[ident] = structure_files(row, attachments)
        phonons[ident] = phonon_summary(row, attachments, export=True)
        hulls[ident] = [verified_json(row[key]) for key in ("hull", "free_energy_hull") if row.get(key)]

    def conductivity(row):
        return number(row.get("thermal_conductivity_W_mK", row.get("predictions_W_mK", {}).get("kappa_p")), uncalculated)

    def hull_value(hull):
        value = number(hull.get("energy_above_hull_eV_per_atom"), unknown)
        return f"{value} ({number(hull.get('temperature_K'), unknown)} K, {number(hull.get('pressure_GPa'), unknown)} GPa)"

    if recommendations:
        table(lines, t(("Rank", "Formula (ID)", "Space group", f"κL at {temperature} K, W/(m K)", "Above hull, eV/atom",
                        "Sampled imaginary modes", "Low-κ mechanism"),
                       ("排名", "化学式（编号）", "空间群", f"{temperature} K 晶格热导率（W/(m K)）", "凸包能量（eV/atom）",
                        "采样虚频数", "低热导机制")),
              ((rank, f"{text(row.get('formula'))} ({text(ident)})", structures[ident]["group"] or unknown,
                f"{conductivity(row)} ({method})",
                " / ".join(hull_value(item) for item in hulls[ident]) or uncalculated,
                phonons[ident].get("count", uncalculated), unknown)
               for rank, row in enumerate(recommendations, 1) for ident in [row["candidate_id"]]))
    else:
        lines.append(empty)

    section("Literature and inverse design strategy", "文献调研与逆向设计策略")
    if formula_coverage:
        table(lines, t(("Target composition", "Direct matches", "Related leads", "Full texts", "Verified κL benchmarks"),
                       ("目标化学式", "直接匹配", "近缘线索", "已获取全文", "已核实晶格热导率基准")),
              ((text(formula), len(row["direct_papers"]), len(row["related_papers"]), len(row["fulltext_papers"]),
                row["verified_benchmarks"]) for formula, row in formula_coverage.items()))
    comparable = [row for row in benchmarks if row["temperature_K"] == screening["temperature_K"]]
    if comparable:
        rows = []
        for row in comparable[:5]:
            ident = row["paper_id"]
            paper = papers[ident]
            link = paper.get("url") or ("https://doi.org/" + paper["doi"] if paper.get("doi") else "")
            source = cite(("paper", ident), paper.get("title") or ident, link, t("full text", "全文"))
            method_label = t("Measured", "实验测量") if row["evidence_type"] == "measured" else t("Calculated", "数值计算")
            rows.append((text(row["formula"]), number(row["temperature_K"], unknown),
                         number(row["conductivity_W_mK"], unknown), method_label, source))
        table(lines, t(("Published material", "Temperature (K)", "κL (W/(m K))", "Evidence type", "Source"),
                       ("文献基准材料", "温度（K）", "晶格热导率（W/(m K)）", "证据类型", "来源")), rows)
        lines.append(t("Benchmarks share the requested temperature. Phase, pressure and method need separate comparison.",
                       "基准与目标温度一致，物相、压力和方法需结合原文比较。"))
    else:
        lines.append(t("A source-verified conductivity benchmark at the target temperature was unavailable.",
                       "缺少目标温度下可核对的文献热导率基准。"))
    if papers:
        # The full search catalogue belongs to the evidence chain.
        for ident, paper in list(papers.items())[:5]:
            access = (t("full text available", "已获取全文") if paper.get("fulltext") else
                      t("abstract only", "仅摘要") if paper.get("abstract") else t("bibliographic record", "仅书目信息"))
            link = paper.get("url") or ("https://doi.org/" + paper["doi"] if paper.get("doi") else "")
            label = " · ".join(filter(None, (paper.get("title") or ident, paper.get("year"))))
            lines.append(f"- {text(label)} {cite(('paper', ident), label, link, access)}")
    else:
        lines.append(missing)
    lines.append(t("The workflow compares candidate structures and ranks the validated conductivity against the requested target.",
                   "工作流比较候选晶体结构，并按经核验的热导率与目标的距离排序。"))
    if calculated:
        lines.append(t("Formal screening uses recorded novelty checks, sampled harmonic modes, phase stability, and converged transport.",
                       "正式筛选依据已记录的结构查重、采样谐波声子、相稳定性和已收敛的热输运计算。"))

    section("Candidate screening and crystal structure", "候选材料筛选与晶体结构")
    candidates = screening.get("candidates", [])
    unresolved = screening.get("unresolved", [])
    total = len(candidates) + (0 if calculated else len(unresolved))
    lines.append(t(f"Screened {total} candidates, with {len(recommendations)} formal recommendations.",
                   f"筛选候选 {total} 个，形成正式推荐 {len(recommendations)} 个。"))
    if calculated:
        lines.append(t("Generated structures form the candidate pool. Retrieved database structures serve as comparisons.",
                       "生成结构组成候选池，检索到的数据库结构用于比较。"))
    for row in recommendations:
        ident = row["candidate_id"]
        structure = structures[ident]
        lengths = ", ".join(f"{value:.6g}" for value in structure["lattice"][:3])
        angles = ", ".join(f"{value:.6g}" for value in structure["lattice"][3:])
        origin = t("generated", "生成") if row.get("origin_type") == "generated" else t("database", "数据库")
        lines.append(f"- **{text(row.get('formula'))} ({ident})** ({origin}) — "
                     f"a, b, c = {lengths} Å. α, β, γ = {angles}°. "
                     f"Wyckoff — {text(structure['wyckoff']) or unknown}. "
                     + t("Representative nearest contacts", "代表位点的最近邻接触") + f" — {structure['contacts'] or unknown}. "
                     f"[CIF](structures/{ident}.cif) · [Pymatgen JSON](structures/{ident}_pymatgen.json)")

    section("Thermodynamic and dynamical stability", "热力学与动力学稳定性")
    lines.append(t("The harmonic dispersion check covers the sampled path at the calculated structure.",
                   "谐波声子检查的适用范围为所计算结构的采样路径。"))
    if not recommendations and not leads:
        lines.append(missing)
    database = {row.get("candidate_id"): row for row in screening.get("references", [])}
    for row in [*recommendations, *leads]:
        ident = row["candidate_id"]
        lines.extend(("", "### " + text(row.get("formula") or ident) + " (" + text(ident) + ")", ""))
        for hull in hulls.get(ident, []):
            phases = []
            for phase in hull.get("phases", [])[1:]:
                ref = database.get(phase.get("id"), {})
                if ref.get("source") and ref.get("id"):
                    source = f"{ref['source']} {ref['id']}"
                    phases.append(cite(("database", source), source))
                elif phase.get("id"):
                    phases.append(text(phase["id"]))
            lines.append(t("Energy above the hull (eV/atom)", "凸包能量（eV/atom）") + " — " + hull_value(hull) + ". "
                         + t("Competing phases", "竞争相") + " — " + (", ".join(phases) or unknown) + ".")
        phonon = phonons[ident] if ident in phonons else phonon_summary(row, attachments, export=False)
        if not phonon:
            lines.append(t("Sampled harmonic dispersion was unavailable.", "采样谐波声子色散证据不足。"))
            continue
        count, minimum = phonon["count"], number(phonon["minimum"], unknown)
        lines.append(t(f"{count} imaginary frequencies among {phonon['sample_count']} sampled modes. Minimum {minimum} THz.",
                       f"在采样路径的 {phonon['sample_count']} 个频率值中检出 {count} 个虚频。最低值为 {minimum} THz。"))
        for mode in phonon["negative"]:
            q = ", ".join(text(mode.get(key)) for key in ("q_x", "q_y", "q_z") if mode.get(key) is not None)
            lines.append(f"- {text(mode['frequency_THz'])} THz" + (f", q = ({q})" if q else ""))
        if count:
            lines.append(t("Near-zero modes require a sensitivity check before interpretation.",
                           "接近零频的虚频需要经敏感性检查后再解释。"))
        if figure := phonon.get("figure"):
            caption = t(f"{ident} harmonic phonon dispersion along the sampled path",
                        f"{ident} 的采样路径谐波声子色散")
            lines.extend(("", f"![{caption}]({figure})", "", caption + "."))

    hull_gaps = {
        "reference_query_incomplete": t("Competing phase search incomplete", "竞争相检索不完整"),
        "reference_structures_missing": t("Reference structures missing", "缺少参考相结构"),
        "reference_selection_missing": t("Reference selection unavailable", "缺少参考相筛选记录"),
        "reference_budget_exhausted": t("Reference relaxation budget exhausted", "参考相弛豫预算耗尽"),
        "reference_relaxation_failed": t("Reference relaxation unavailable", "参考相弛豫未完成"),
        "elemental_endpoints_missing": t("Elemental endpoints missing", "缺少单质端点"),
        "candidate_relaxation_unavailable": t("Candidate relaxation unavailable", "候选弛豫未完成"),
        "calculation_failed": t("Calculation failed", "计算失败"),
    }
    query_gaps = {
        "truncated": t("result limit reached", "达到检索条数上限"),
        "timeout": t("request timed out", "请求超时"),
        "server_error": t("provider server error", "数据源服务端错误"),
        "network": t("network error", "网络错误"),
        "rate_limit": t("provider rate limit reached", "数据源限流"),
        "access_denied": t("provider access denied", "数据源拒绝访问"),
        "connector_missing": t("connector is unconfigured", "未配置数据源连接器"),
        "connector_disabled": t("connector is disabled", "数据源连接器已停用"),
        "connector_not_allowed": t("connector is unavailable to this project", "当前项目无法使用数据源连接器"),
        "credential_missing": t("provider credential unavailable", "数据源凭据不可用"),
        "credential_unavailable": t("provider credential unavailable", "数据源凭据不可用"),
        "credential_unconfigured": t("provider credential unconfigured", "未配置数据源凭据"),
        "search_unavailable": t("search evidence unavailable", "缺少检索记录"),
        "query_failed": t("request failed", "请求失败"),
    }
    for row in screening.get("candidates", []):
        for kind, assessment in (row.get("hull_assessments") or {}).items():
            label = t("Static hull", "静态凸包") if kind == "hull" else t("Free-energy hull", "自由能凸包")
            reasons = []
            for gap in assessment["gaps"]:
                reason = hull_gaps.get(gap["reason"], text(gap["reason"]))
                if detail := gap.get("detail"):
                    reason += " (" + query_gaps.get(detail, text(detail))
                    if status := gap.get("http_status"):
                        reason += f", HTTP {status}"
                    reason += ")"
                if formulas := gap.get("formulas"):
                    reason += " — " + ", ".join(text(formula) for formula in formulas)
                reasons.append(reason)
            lines.append(f"- {text(row['formula'])} ({text(row['candidate_id'])}) · {label} · "
                         + t("Not assessed", "未评估") + " — " + " · ".join(reasons) + ".")

    section("Thermal transport and physical mechanism", "热输运性质与低热导率物理机制")
    transport_labels = {
        "blocked": t("Transport prerequisites unavailable", "输运依赖或模型不可用"),
        "timed_out": t("Transport time budget exceeded", "输运计算超时"),
        "failed": t("Transport calculation failed", "输运计算失败"),
        "not_converged": t("Transport convergence check failed", "输运未通过收敛检查"),
    }
    for row in candidates:
        transport = row.get("transport_status") or {}
        if label := transport_labels.get(transport.get("status")):
            lines.append(f"- {text(row['formula'])} ({text(row['candidate_id'])}) · {label}.")
    comparison = [*recommendations, *[row for row in leads if conductivity(row) != uncalculated]]
    if comparison:
        values = []
        for row in comparison:
            ident = text(row["candidate_id"])
            values.append((ident, temperature, conductivity(row), method))
            if (sensitivity := row.get("predictions_W_mK", {}).get("kappa_mtp")) is not None:
                values.append((ident, temperature, number(sensitivity, unknown),
                               t("Kappa-MTP sensitivity prediction", "Kappa-MTP 敏感性预测")))
        table(lines, t(("Candidate", "Temperature (K)", "κL (W/(m K))", "Method"),
                       ("候选", "温度（K）", "κL（W/(m K)）", "方法")), values)
    lines.append(t("Candidate-specific transport mechanism and experimental measurements require additional evidence.",
                   "候选材料的热输运机制及实验测量值目前证据不足。"))

    section("Comparison and recommendation", "候选材料综合对比与推荐决策")
    if not recommendations:
        lines.append(empty)
    for index, row in enumerate(recommendations):
        label = t("Primary candidate", "首选") if index == 0 else t("Backup candidate", "备选")
        lines.append(f"- **{label}** — {text(row.get('formula'))} ({text(row['candidate_id'])}). "
                     + t("Target distance", "与目标的距离") + f" {number(row.get('distance_W_mK'), unknown)} W/(m K).")
    for row in leads:
        label = t("Conditional lead", "条件性线索")
        if row.get("literature_status") == "incomplete":
            label = t("Exploratory result", "探索结果")
            reason = t("Literature evidence is incomplete. Novelty remains unverified.", "文献证据不足，新颖性待核实。")
        elif row.get("validation") == "conditional" or row.get("match") == "predicted_outside_range":
            reason = t("Conductivity is outside the target.", "热导率超出目标范围。")
        elif not row.get("phonon"):
            reason = t("Verified sampled phonon evidence is missing.", "缺少经核验的声子色散结果。")
        else:
            reason = t("The candidate did not pass formal selection.", "该候选未通过正式遴选。")
        lines.append(label + f" — {text(row.get('formula'))} ({text(row['candidate_id'])}). " + reason)
    lines.append(t("Cost, environmental impact and synthesizability require separate supporting evidence.",
                   "成本、环境影响和合成可行性需要独立证据。"))
    gap_labels = {
        "unresolved_screening": t("Some required candidate checks lack usable evidence.", "部分候选缺少可用于判断的筛选证据。"),
        "missing_reflection": t("The legacy workflow has no verified reflection.", "旧版流程缺少已核验的复盘记录。"),
        "missing_phonon_analysis": t("Some selected candidates lack checked phonon results.", "部分入围候选缺少已核验的声子结果。"),
        "limited_literature_coverage": t("Literature search coverage is incomplete.", "文献检索覆盖不完整。"),
        "unresolved_literature_review": t("The literature review has unresolved findings.", "文献复核仍有待确认的结果。"),
        "unverified_literature_benchmarks": t("Some literature benchmarks could not be verified in full text.", "部分文献基准未能在全文中核实。"),
        "missing_preparation_plans": t("Requested preparation plans are missing.", "缺少用户请求的制备方案。"),
        "unresolved_preparation_conditions": t("The requested preparation conditions remain provisional.", "请求的制备条件仍待验证。"),
    }
    lines.extend("- " + gap_labels[gap] for gap in incomplete if gap in gap_labels)

    if experiment:
        section("Experimental synthesis and characterization", "实验合成与表征验证方案")
        plan_by_id = {item["plan"]["candidate_id"]: item for item in plans}
        bases = {"published": t("Published for the candidate", "同体系已发表"), "analogue": t("Analogue", "类似材料"),
                 "hypothesis": t("Proposed for validation", "待验证建议"), "proposed": t("Proposed", "建议"),
                 "unresolved": unknown}
        if not recommendations:
            lines.append(t("Experimental planning requires a recommended candidate.", "正式推荐为空，实验验证方案暂缺。"))
        for row in recommendations:
            ident = row["candidate_id"]
            checked = plan_by_id.get(ident)
            lines.append(f"### {text(ident)}")
            if not checked:
                lines.append(missing)
                continue
            plan = checked["plan"]
            lines.append(bases[plan["route_basis"]])
            if checked.get("unresolved"):
                lines.append(t("Candidate-specific conditions or supporting evidence are incomplete.",
                               "候选特异的实验条件或支持证据尚不完整。"))
            for field, label in (("precursors", t("Precursors", "前驱体")), ("steps", t("Synthesis", "合成路线")),
                                 ("verification", t("Characterization", "表征验证"))):
                if plan.get(field):
                    lines.extend(f"- {label} — {text(item)}" for item in plan[field])
            for parameter in plan.get("parameters", []):
                basis = parameter["basis"]
                source = checked.get("sources", {}).get(parameter.get("evidence_id"))
                citation = (" " + cite(("paper", source["paper_id"]), source["paper_id"], source.get("url"),
                                       t("full text", "全文"))) if source else ""
                value = unknown if basis == "unresolved" else text(parameter.get("value")) + " " + text(parameter.get("unit"))
                lines.append(f"- {text(parameter.get('name'))} — {value} ({bases[basis]}).{citation}")

    section("References", "参考文献")
    lines.extend(references or [t("No verified references were supplied.", "本次报告暂无可核对的引用。")])
    return "\n".join(lines), attachments
