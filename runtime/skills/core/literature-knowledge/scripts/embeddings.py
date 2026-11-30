"""Generate embeddings through Google's remote embedding API."""
import math
import os

from http_client import request

DEFAULT_MODEL = "gemini-embedding-001"


def configuration():
    key = os.getenv("GOOGLE_API_KEY")
    if not key:
        raise RuntimeError("Configure GOOGLE_API_KEY for Google embedding")
    return "google", os.getenv("GOOGLE_EMBEDDING_MODEL", DEFAULT_MODEL), key, ""


def embedded(config, texts, *, query=False):
    provider, model, key, _ = config
    if provider != "google":
        raise RuntimeError("Only Google's remote embedding backend is supported")
    url = "https://generativelanguage.googleapis.com/v1beta/models/" + model + ":batchEmbedContents"
    task_type = "RETRIEVAL_QUERY" if query else "RETRIEVAL_DOCUMENT"
    body = {
        "requests": [
            {
                "model": "models/" + model,
                "content": {"parts": [{"text": text}]},
                "taskType": task_type,
            }
            for text in texts
        ]
    }
    data = request(url, body, {"x-goog-api-key": key}, timeout=120)
    vectors = [row["values"] for row in data["embeddings"]]
    if len(vectors) != len(texts) or not all(
        vector and all(math.isfinite(x) for x in vector) for vector in vectors
    ):
        raise ValueError("Google embedding service returned invalid vectors")
    return vectors
