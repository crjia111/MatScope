import io
import os
import ssl
import unittest
from unittest.mock import MagicMock, patch
from urllib.error import HTTPError, URLError

import http_client


class HttpClientTlsTests(unittest.TestCase):
    def test_query_retries_transient_http_errors_once_but_does_not_retry_access_denied(self):
        url = "https://materials.example/query"
        transient = http_client.RemoteHttpError("materials.example", HTTPError(url, 502, "error", None, None))
        denied = http_client.RemoteHttpError("materials.example", HTTPError(url, 403, "error", None, None))
        with patch.object(http_client, "sleep"), \
             patch.object(http_client, "request", side_effect=[transient, {"data": []}, denied]) as fetch:
            self.assertEqual(http_client.query_request(url), {"data": []})
            with self.assertRaisesRegex(RuntimeError, "403"):
                http_client.query_request(url)
            self.assertEqual(fetch.call_count, 3)

    def test_tls_and_curl_fallbacks_share_the_query_deadline(self):
        handshake_error = URLError(ssl.SSLError("handshake failure"))
        with patch.dict(os.environ, {"SCIMESH_QUERY_DEADLINE": "30"}), \
             patch.object(http_client, "monotonic", side_effect=[0, 25, 30]), \
             patch.object(http_client.urllib.request, "urlopen", side_effect=handshake_error) as open_url, \
             patch.object(http_client, "_read_curl") as curl:
            with self.assertRaisesRegex(TimeoutError, "deadline"):
                http_client.request("https://materials.example/query")
        self.assertEqual([call.kwargs["timeout"] for call in open_url.call_args_list], [30, 5])
        curl.assert_not_called()

    def test_get_credentials_are_passed_to_curl_via_stdin(self):
        process = MagicMock()
        process.stdout = io.BytesIO(b"{}")
        process.wait.return_value = 0
        with patch.object(http_client.shutil, "which", return_value="curl"), \
             patch.object(http_client.tempfile, "TemporaryFile", return_value=io.BytesIO()), \
             patch.object(http_client.subprocess, "Popen", return_value=process) as start:
            result = http_client._read_curl("https://materials.example/query", None,
                                            {"X-API-KEY": "synthetic-credential"}, 5, 100)
        self.assertEqual(result, b"{}")
        self.assertNotIn("synthetic-credential", " ".join(start.call_args.args[0]))
        process.stdin.write.assert_called_once_with(b"X-API-KEY: synthetic-credential\n")

    def test_retries_tls_handshake_with_tls_12(self):
        class Response:
            def __enter__(self):
                return self

            def __exit__(self, *_):
                return False

            def read(self, _limit):
                return b'{"data": []}'

        with patch.object(http_client.urllib.request, "urlopen", side_effect=[
            URLError(ssl.SSLError("handshake failure")), Response(),
        ]) as open_url:
            result = http_client.request("https://materials.example/query")

        self.assertEqual(result, {"data": []})
        context = open_url.call_args_list[1].kwargs["context"]
        self.assertEqual(context.minimum_version, ssl.TLSVersion.TLSv1_2)
        self.assertEqual(context.maximum_version, ssl.TLSVersion.TLSv1_2)
        self.assertTrue(context.verify_mode == ssl.CERT_REQUIRED)

    def test_uses_curl_after_python_tls_and_tls12_fail(self):
        handshake_error = URLError(ssl.SSLError("handshake failure"))
        with patch.object(http_client.urllib.request, "urlopen", side_effect=[
            handshake_error, handshake_error,
        ]), patch.object(http_client, "_read_curl", return_value=b'{"data": []}') as curl:
            result = http_client.request("https://materials.example/query", headers={"X-API-KEY": "secret"})

        self.assertEqual(result, {"data": []})
        self.assertEqual(curl.call_args.args[0], "https://materials.example/query")
        self.assertEqual(curl.call_args.args[2]["X-API-KEY"], "secret")


if __name__ == "__main__":
    unittest.main()
