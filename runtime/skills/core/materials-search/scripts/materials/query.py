from .cif_export import export_cif
from .providers import aflow, cod, materials_project, oqmd
from .providers.optimade import jarvis, mc3d

PROVIDERS = {"cod": cod, "oqmd": oqmd, "aflow": aflow, "mp": materials_project, "mc3d": mc3d, "jarvis": jarvis}
IDENTIFIERS = {"cod": "file", "oqmd": "entry_id", "aflow": "auid", "mp": "material_id", "mc3d": "id", "jarvis": "id"}


def collect(formula, sources, limit, directory):
    records, warnings, failures, coverage = [], [], [], {}
    for source in dict.fromkeys(sources):
        provider = PROVIDERS[source]
        try:
            if hasattr(provider, "query_with_coverage"):
                entries, exhausted, page_error = provider.query_with_coverage(formula, limit + 1)
            else:
                entries = provider.query(formula, limit + 1)
                exhausted, page_error = True, None
        except Exception as exc:
            failures.append({"source": source, "message": str(exc)})
            coverage[source] = {"status": "failed", "records": 0}
            continue
        coverage[source] = {"status": "complete" if exhausted and len(entries) <= limit else "truncated",
                            "records": min(limit, len(entries))}
        if page_error:
            warnings.append({"source": source, "message": str(page_error)})
        entries = entries[:limit]
        if source == "aflow":
            provider.load_structures(entries)
        for index, entry in enumerate(entries, 1):
            identifier = str(entry[IDENTIFIERS[source]])
            result = {
                "source": source, "source_id": identifier,
                "metadata": {key: value for key, value in entry.items()
                             if key not in {"attributes", "structure", "sites", "positions_fractional"}},
            }
            file = directory / f"{source}-{index:03d}.cif"
            try:
                if hasattr(provider, "record_url"):
                    result["url"] = provider.record_url(entry)
                export_cif(source, provider, entry, formula, file)
                result["cif"] = file.relative_to(directory.parent).as_posix()
            except Exception as exc:
                warnings.append({"source": source, "source_id": identifier, "message": str(exc)})
                if coverage[source]["status"] == "complete":
                    coverage[source]["status"] = "missing_structures"
            records.append(result)
        coverage[source]["structures"] = sum(row["source"] == source and "cif" in row for row in records)
    return records, failures, warnings, coverage
