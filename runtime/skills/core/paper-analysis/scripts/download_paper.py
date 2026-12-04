import argparse
from pathlib import Path
import re
from urllib.parse import urlencode
from xml.etree import ElementTree

from common import operation_output_dir, workspace_path, execute, write_bytes
from document_text import jats_body
from http_client import request


def resolve_doi(doi):
    europe = "https://www.ebi.ac.uk/europepmc/webservices/rest/"
    failures = []
    match = re.fullmatch(r"10\.48550/arxiv\.((?:\d{4}\.\d{4,5}|[a-z][a-z.-]*/\d{7})(?:v\d+)?)", doi)
    if match:
        url = "https://arxiv.org/pdf/" + match[1]
        try:
            content = request(url, raw=True, timeout=15, public_only=True)
            if not content.startswith(b"%PDF-"):
                raise ValueError("The public arXiv link did not return a PDF")
            return {"source": "arxiv", "url": url, "content": content, "suffix": ".pdf", "failures": failures}
        except (OSError, ValueError, RuntimeError) as exc:
            failures.append({"source": "arxiv", "message": str(exc)})

    def europe_pmc():
        query = urlencode({"query": f'DOI:"{doi}" AND OPEN_ACCESS:Y', "format": "json", "pageSize": 5})
        results = request(europe + "search?" + query, timeout=5, public_only=True)
        if "hitCount" not in results or results.get("errCode"):
            raise ValueError("Europe PMC returned an invalid search response")
        for item in (results.get("resultList") or {}).get("result", []):
            pmcid = item.get("pmcid") or ""
            if (item.get("doi") or "").casefold() == doi and re.fullmatch(r"PMC\d+", pmcid):
                url = europe + pmcid + "/fullTextXML"
                return url, request(url, raw=True, timeout=5, public_only=True)

    def pubmed_central():
        params = urlencode({"ids": doi, "format": "json"})
        converter = "https://pmc.ncbi.nlm.nih.gov/tools/idconv/api/v1/articles/?"
        results = request(converter + params, timeout=5, public_only=True)
        if not isinstance(results.get("records"), list):
            raise ValueError("PMC returned an invalid identifier response")
        for item in results["records"]:
            pmcid = item.get("pmcid") or ""
            if (item.get("doi") or "").casefold() != doi or not re.fullmatch(r"PMC\d+", pmcid):
                continue
            query = urlencode({"db": "pmc", "id": pmcid[3:], "retmode": "xml"})
            url = "https://eutils.ncbi.nlm.nih.gov/entrez/eutils/efetch.fcgi?" + query
            return url, request(url, raw=True, timeout=8, public_only=True)

    for source, resolve in (("europe_pmc", europe_pmc), ("pubmed_central", pubmed_central)):
        try:
            result = resolve()
            if result:
                url, content = result
                jats_body(content, doi, require_open=source == "pubmed_central")
                return {"source": source, "url": url, "content": content, "suffix": ".xml", "failures": failures}
            failures.append({"source": source, "message": "No matching open version"})
        except (OSError, ValueError, RuntimeError, ElementTree.ParseError) as exc:
            failures.append({"source": source, "message": str(exc)})

    return {"failures": failures}


def run():
    parser = argparse.ArgumentParser(description="Download a public paper from an explicit URL", allow_abbrev=False)
    source = parser.add_mutually_exclusive_group(required=True)
    source.add_argument("--url")
    source.add_argument("--doi", help="Find an open copy with the specified DOI")
    parser.add_argument("--public-only", action="store_true")
    parser.add_argument("--output", type=Path, help="Output file inside workspace results")
    args = parser.parse_args()
    if args.doi:
        doi = args.doi.strip().casefold()
        if not re.fullmatch(r"10\.\d{4,9}/[^\s\x00-\x1f<>\"\\]+", doi):
            raise ValueError("Expected a DOI")
        resolved = resolve_doi(doi)
        content = resolved.pop("content", None)
        if content is None:
            return {"status": "no_results", **resolved}
        suffix = resolved.pop("suffix")
        destination = args.output or (operation_output_dir() / ("paper" + suffix))
        if destination.suffix.lower() != suffix:
            raise ValueError(f"The resolved paper requires a {suffix} output path")
        path = write_bytes(workspace_path(destination, output=True), content)
        return {"status": "completed", "file": str(path.resolve()), "bytes": len(content), **resolved}
    destination = workspace_path(args.output or (operation_output_dir() / "paper.pdf"), output=True)
    data = request(args.url, raw=True, public_only=args.public_only)
    if destination.suffix.lower() == ".pdf" and not data.startswith(b"%PDF-"):
        raise ValueError("The URL did not return a PDF")
    path = write_bytes(destination, data)
    return {"status": "completed", "file": str(path.resolve()), "bytes": len(data)}


if __name__ == "__main__":
    raise SystemExit(execute(run))
