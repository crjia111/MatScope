import ssl
import unittest
from unittest.mock import patch
from urllib.error import URLError

import http_client


class HttpClientTlsTests(unittest.TestCase):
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
