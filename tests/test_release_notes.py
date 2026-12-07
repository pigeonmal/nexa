import unittest

from scripts.release_notes import render_commit


class ReleaseNotesTests(unittest.TestCase):
    def test_commit_text_is_literal_even_when_it_contains_code_delimiters(self):
        rendered = render_commit(
            "[`abc1234`](https://example.com/commit/abc1234)",
            "Remove `@query` and @cached",
            "@memoized\n\n```nx\n@query\n```\n\n- @someone/team",
        )
        self.assertEqual(
            rendered,
            "- [`abc1234`](https://example.com/commit/abc1234)"
            " `` Remove `@query` and @cached ``\n\n"
            "  ````text\n"
            "  @memoized\n  \n  ```nx\n  @query\n  ```\n  \n  - @someone/team\n"
            "  ````\n",
        )
