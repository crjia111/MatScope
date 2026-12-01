from .cif_export import export_cif
from .providers import aflow, cod, materials_project, oqmd

PROVIDERS = {"cod": cod, "oqmd": oqmd, "aflow": aflow, "mp": materials_project}
IDENTIFIERS = {"cod": "file", "oqmd": "entry_id", "aflow": "auid", "mp": "material_id"}


def collect(formula, sources, limit, directory):
    records, warnings, failures, coverage = [], [], [], {}
    for source in dict.fromkeys(sources):
        provider = PROVIDERS[source]
        try:
            if source == "aflow":
                entries, exhausted = provider.query_with_coverage(formula, limit + 1)
            else:
                entries = provider.query(formula, limit + 1)
                exhausted = True
        except Exception as exc:
            failures.append({"source": source, "message": str(exc)})
            coverage[source] = {"status": "failed", "records": 0}
            continue
        coverage[source] = {"status": "complete" if exhausted and len(entries) <= limit else "truncated",
                            "records": min(limit, len(entries))}
        for index, entry in enumerate(entries[:limit], 1):
            identifier = str(entry[IDENTIFIERS[source]])
            result = {
                "source": source, "source_id": identifier,
                "metadata": {key: value for key, value in entry.items()
                             if key not in {"structure", "sites", "positions_fractional"}},
            }
            file = directory / f"{source}-{index:03d}.cif"
            try:
                export_cif(source, provider, entry, formula, file)
                result["cif"] = file.relative_to(directory.parent).as_posix()
            except Exception as exc:
                warnings.append({"source": source, "source_id": identifier, "message": str(exc)})
                if coverage[source]["status"] == "complete":
                    coverage[source]["status"] = "missing_structures"
            records.append(result)
    return records, failures, warnings, coverage
