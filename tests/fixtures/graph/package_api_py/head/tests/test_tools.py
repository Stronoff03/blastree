from pkg.tools import slugify


class TestTools:
    def test_slugify(self):
        assert slugify("A") == "a"
