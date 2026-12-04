"""Extract text from input or retrieved documents."""
from html.parser import HTMLParser
from io import BytesIO
from pathlib import Path
import re
import unicodedata
from urllib.parse import urlsplit
from xml.etree import ElementTree


class HtmlText(HTMLParser):
    def __init__(self):
        super().__init__()
        self.hidden = 0
        self.parts = []

    def handle_starttag(self, tag, attrs):
        if tag in {"script", "style"}:
            self.hidden += 1

    def handle_endtag(self, tag):
        if tag in {"script", "style"}:
            self.hidden = max(0, self.hidden - 1)

    def handle_data(self, data):
        if not self.hidden and data.strip():
            self.parts.append(data.strip())


def jats_body(content, expected_doi=None, *, require_open=False):
    if b"<!ENTITY" in content:
        raise ValueError("Unexpected entity declaration in article XML")
    root = ElementTree.fromstring(content)
    for element in root.iter():
        element.tag = element.tag.split("}")[-1]
    articles = [root] if root.tag == "article" else list(root.findall("article"))
    for article in articles:
        dois = {item.text.strip().casefold() for item in article.findall("./front/article-meta/article-id")
                if item.get("pub-id-type") == "doi" and item.text}
        body = article.find("body")
        if body is not None and (expected_doi is None or expected_doi in dois):
            if require_open:
                licenses = article.findall("./front/article-meta/permissions/license")
                for license in licenses:
                    urls = [element.get("{http://www.w3.org/1999/xlink}href", "") for element in license.iter()]
                    urls.extend(ref.text.strip() for ref in license.findall("license_ref") if ref.text)
                    for url in urls:
                        link = urlsplit(url)
                        if (link.scheme in {"https", "http"}
                                and link.hostname in {"creativecommons.org", "www.creativecommons.org"}
                                and link.path.startswith(("/licenses/", "/publicdomain/"))):
                            return body
                raise ValueError("Article XML does not declare a supported open license")
            return body
    raise ValueError("Article XML has no body matching the requested DOI")


def verify_pdf_identity(text, doi, title):
    # Only use the opening of the PDF to avoid matching another work in its bibliography.
    opening = text[:2500]
    if doi and re.search(r"(?<![\w/])" + re.escape(doi) + r"(?![\w./-])", opening, re.I):
        return
    arxiv = doi.removeprefix("10.48550/arxiv.") if doi and doi.startswith("10.48550/arxiv.") else ""
    if arxiv and re.search(r"arxiv:\s*" + re.escape(arxiv) + r"(?:v\d+)?(?![\d.])", opening, re.I):
        return
    parser = HtmlText()
    parser.feed(title or "")

    def normalized(value):
        return re.sub(r"\W+", "", unicodedata.normalize("NFKC", value).casefold())
    expected = normalized("".join(parser.parts))
    if len(expected) < 20 or expected not in normalized(opening):
        raise ValueError("PDF identity could not be confirmed from its opening text")


def extract(content, suffix, *, expected_doi=None):
    if suffix == ".pdf" or content.startswith(b"%PDF-"):
        from pypdf import PdfReader

        reader = PdfReader(BytesIO(content))
        pages = [page.extract_text() or "" for page in reader.pages]
        return "\n\n".join(pages)
    if suffix == ".docx":
        from docx import Document

        return "\n".join(p.text for p in Document(BytesIO(content)).paragraphs)
    if suffix == ".xml":
        def paragraphs(node):
            if node.tag == "tr":
                yield " | ".join("".join(cell.itertext()).strip() for cell in node)
            elif node.tag in {"p", "title"}:
                yield "".join(node.itertext()).strip()
            else:
                for child in node:
                    yield from paragraphs(child)
        return "\n\n".join(filter(None, paragraphs(jats_body(content, expected_doi))))
    value = content.decode("utf-8-sig")
    if suffix in {".html", ".htm"}:
        parser = HtmlText()
        parser.feed(value)
        return "\n".join(parser.parts)
    if suffix not in {".txt", ".md", ".csv"}:
        raise ValueError(f"Unsupported document type: {suffix}")
    return value


def read_document(path: Path, *, expected_doi=None):
    from common import workspace_path
    path = workspace_path(path)
    return extract(path.read_bytes(), path.suffix.lower(), expected_doi=expected_doi)
