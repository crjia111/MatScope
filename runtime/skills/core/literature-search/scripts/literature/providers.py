"""Queries and metadata normalization for supported paper sources."""
from datetime import date
import hashlib
from html import unescape
import os
import re
from urllib.parse import quote, urlencode, urlsplit
from xml.etree import ElementTree as ET

from http_client import request


def arxiv(query, limit):
    params = {"max_results": limit, "sortBy": "relevance"}
    if query.startswith("id:"):
        params["id_list"] = query[3:]
    else:
        params["search_query"] = query if ":" in query else f'all:{query.replace(chr(34), " ")}'
    root = ET.fromstring(request("https://export.arxiv.org/api/query?" + urlencode(params), raw=True))
    ns = "{http://www.w3.org/2005/Atom}"
    papers = []
    for item in root.findall(ns + "entry"):
        identifier = item.findtext(ns + "id").split("/abs/")[-1]
        title = " ".join(item.findtext(ns + "title", "").split())
        if identifier.startswith("http") or title == "Error":
            raise RuntimeError(item.findtext(ns + "summary", "arXiv returned an error"))
        papers.append({
            "paper_id": identifier, "title": title,
            "authors": [person.findtext(ns + "name") for person in item.findall(ns + "author")],
            "abstract": item.findtext(ns + "summary", "").strip(),
            "published": item.findtext(ns + "published"),
            "url": "https://arxiv.org/abs/" + identifier,
            "pdf_url": "https://arxiv.org/pdf/" + identifier, "source": "arxiv",
        })
    return papers


def semantic_scholar(query, limit):
    fields = "title,abstract,authors,year,url,externalIds,openAccessPdf"
    params = urlencode({"query": query, "limit": limit, "fields": fields})
    key = os.getenv("SEMANTIC_SCHOLAR_API_KEY")
    payload = request("https://api.semanticscholar.org/graph/v1/paper/search?" + params,
                      headers={"x-api-key": key} if key else None)
    return [{
        "paper_id": row["paperId"], "title": row["title"], "abstract": row.get("abstract"),
        "authors": [person["name"] for person in row.get("authors", [])],
        "year": row.get("year"), "doi": (row.get("externalIds") or {}).get("DOI"),
        "url": row.get("url"), "pdf_url": (row.get("openAccessPdf") or {}).get("url"),
        "source": "semantic_scholar",
    } for row in payload.get("data", [])]


def doi_record(doi, title, source, **metadata):
    doi = re.sub(r"^(?:https?://(?:dx\.)?doi\.org/|doi:\s*)", "", doi.strip(), flags=re.I).casefold()
    return {"paper_id": f"doi:{doi}", "doi": doi, "title": title, "source": source,
            "url": "https://doi.org/" + quote(doi), **metadata}


def open_license(value):
    uri = urlsplit(value or "")
    return (uri.scheme in {"https", "http"} and uri.hostname in {"creativecommons.org", "www.creativecommons.org"}
            and uri.path.startswith(("/licenses/", "/publicdomain/zero/", "/publicdomain/mark/")))


def public_pdf(value, media_type=None):
    uri = urlsplit(value or "")
    return (uri.scheme == "https" and uri.hostname and not (uri.username or uri.password)
            and (media_type == "application/pdf" or uri.path.lower().rstrip("/").endswith((".pdf", "/pdf"))))


def crossref(query, limit, offset=0):
    params = urlencode({"query.bibliographic": query, "filter": "type:journal-article", "rows": limit,
                        "offset": offset, "select": "DOI,title,author,issued,container-title,license,link,abstract"})
    payload = request("https://api.crossref.org/works?" + params, timeout=15)
    items = (payload.get("message") or {}).get("items")
    if payload.get("status") != "ok" or not isinstance(items, list):
        raise ValueError("Crossref returned an invalid works list")
    papers = []
    for row in items:
        title = next(iter(row.get("title") or []), "")
        if not row.get("DOI") or not title.strip():
            continue
        years = (row.get("issued") or {}).get("date-parts") or [[]]
        versions = {license["content-version"] for license in row.get("license") or []
                    if license.get("content-version") and open_license(license.get("URL"))
                    and "0001-01-01" <= (license.get("start") or {}).get("date-time", "")[:10]
                    <= date.today().isoformat()}
        pdf = next((link["URL"] for link in row.get("link") or []
                    if link.get("content-version") in versions and public_pdf(link.get("URL"), link.get("content-type"))), None)
        papers.append(doi_record(row["DOI"], title.strip(), "crossref", year=next(iter(years[0]), None),
                                 authors=[author.get("name") or " ".join(filter(None, (author.get("given"), author.get("family"))))
                                          for author in row.get("author") or []],
                                 venue=next(iter(row.get("container-title") or []), None),
                                 abstract=unescape(re.sub(r"<[^>]*>", "", row.get("abstract") or "")),
                                 pdf_url=pdf, open_access_hint=bool(versions)))
    return papers


def datacite(query, limit):
    # Quote keywords so user's punctuation and operators cannot change the work-type filter.
    keywords = " AND ".join(f'"{term}"' for term in re.findall(r"[^\W_]+", query))
    if not keywords:
        raise ValueError("DataCite search requires at least one keyword")
    types = ("JournalArticle", "Preprint", "Report", "Dissertation", "ConferencePaper")
    params = urlencode({"query": f"({keywords}) AND types.resourceTypeGeneral:({' OR '.join(types)})",
                        "page[size]": limit})
    payload = request("https://api.datacite.org/dois?" + params, timeout=15)
    if not isinstance(payload.get("data"), list) or payload.get("errors"):
        raise ValueError("DataCite returned an invalid works list")
    papers = []
    for entry in payload["data"]:
        row = entry.get("attributes") or {}
        title = next((item["title"] for item in row.get("titles") or [] if item.get("title")), "")
        if not row.get("doi") or not title.strip() or (row.get("types") or {}).get("resourceTypeGeneral") not in types:
            continue
        licensed = any(open_license(rights.get("rightsUri")) for rights in row.get("rightsList") or [])
        pdf = next((url for url in row.get("contentUrl") or [] if public_pdf(url)), None) if licensed else None
        papers.append(doi_record(row["doi"], title.strip(), "datacite", year=row.get("publicationYear"),
                                 authors=[item["name"] for item in row.get("creators") or [] if item.get("name")],
                                 abstract=next((item.get("description") for item in row.get("descriptions") or []
                                                if item.get("descriptionType") == "Abstract"), None),
                                 pdf_url=pdf, open_access_hint=licensed))
    return papers


def tavily(query, limit, topic):
    key = os.getenv("TAVILY_API_KEY")
    if not key:
        raise RuntimeError("Set TAVILY_API_KEY for Tavily search")
    payload = request("https://api.tavily.com/search",
                      {"query": query, "max_results": min(limit, 20),
                       "topic": "general" if topic == "academic" else topic},
                      {"Authorization": f"Bearer {key}"})
    return [{
        "paper_id": hashlib.sha256(row["url"].encode()).hexdigest()[:24],
        "title": row.get("title", ""), "abstract": row.get("content", ""),
        "url": row["url"], "published": row.get("published_date"), "source": "tavily",
        "evidence": "web_excerpt",
    } for row in payload.get("results", [])]
