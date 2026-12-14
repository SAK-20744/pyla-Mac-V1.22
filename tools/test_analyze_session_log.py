import unittest
from analyze_session_log import analyze

class LogTests(unittest.TestCase):
    def test_newest_first_json(self):
        result = analyze("""[
            {"time":"2026-01-02T12:00:00.8","message":"rank-1","run":"two"},
            {"time":"2026-01-02T12:00:00.1","message":"Match in progress","run":"two"},
            {"time":"2026-01-01T12:00:00.2","message":"win","run":"one"}
        ]""")
        self.assertEqual(result["completed_matches"], 2)
        self.assertEqual(result["transitions"], [
            {"from": "Match in progress", "to": "rank-1", "count": 1}
        ])

    def test_empty(self):
        self.assertEqual(analyze("")["events"], 0)

    def test_rank_and_errors(self):
        result = analyze("23:00:00\ntrio-rank-1\n23:00:01\nCannot read trophies. Check settings.")
        self.assertEqual(result["rank_results"], {"trio-rank-1": 1})
        self.assertEqual(result["completed_matches"], 1)
        self.assertEqual(result["trophy_read_errors"], 1)

    def test_chatter(self):
        result = analyze("23:00:00\nLocating player\n23:00:00\nMatch in progress\n" * 2)
        self.assertEqual(result["busy_seconds"], {"23:00:00": 4})
        self.assertEqual(result["recognition_statuses"]["Locating player"], 2)
        self.assertEqual(result["transitions"][0]["count"], 2)

if __name__ == "__main__":
    unittest.main()
